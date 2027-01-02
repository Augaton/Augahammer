//! Where a player can go: the box of the player is moved over the map from the spawns, step by step, as the engine
//! moves it. Tells the steps that are too high, the pits without a way out, the spawns in an object, the doors that
//! open on a fall, the doors and the lifts that lock one in.

use std::cell::{LazyCell, OnceCell};
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use glam::DVec3;
use hp_app::state::AppState;
use hp_editor::{IdBuildHasher, ObjRef, Owner, SolidNode};
use hp_geom::{Aabb, SweepHit, SweepHull};

use super::gates::{Behind, Gate, Gates};
use super::place_world::{entity_obj, is_water, model_shape, non_solid_class};
use super::spots::Spot;

const GRID: f64 = 16.0;
/// Half of the width of the player. A hair less, so that it slides along the walls.
pub(super) const HALF: f64 = 15.95;
pub(super) const STAND: f64 = 71.9;
pub(super) const CROUCH: f64 = 35.9;
/// The highest step the engine climbs, and the highest edge a crouched jump reaches.
const STEP: f64 = 18.0;
const JUMP: f64 = 60.0;
/// The highest edge one jumps on where there is no room to stand: the legs are already drawn up.
const LOW_JUMP: f64 = 32.0;
/// A way out that succeeds less often at the first try is told.
const ODDS: f64 = 0.6;
/// The flattest normal a player stands on.
const FLOOR: f64 = 0.7;
const DEEP: f64 = 32_768.0;
/// A large map is left unfinished rather than waited for.
pub(super) const TIME: Duration = Duration::from_secs(3);
/// A fall behind a door worth a word.
const DROP: f64 = 64.0;
/// After so many bounces between two rocks, one is stuck there.
const SLIDES: u32 = 48;
/// Higher than that is no step that somebody built too high, it is a ledge to jump on.
const LEDGE: f64 = 32.0;
/// How many places of the grid the tread of a step is deep, at most.
const TREAD: i32 = 3;
/// Width of the blocks of the index of the obstacles.
const CELL: f64 = 64.0;

/// Brush entities that leave the way: doors open, platforms go.
const MOVING: [&str; 13] = [
    "func_door",
    "func_door_rotating",
    "func_movelinear",
    "func_tracktrain",
    "func_tanktrain",
    "func_train",
    "func_plat",
    "func_breakable",
    "func_breakable_surf",
    "func_physbox",
    "func_button",
    "func_rot_button",
    "func_illusionary",
];
/// Of these, the ones that carry a player.
pub(super) const LIFTS: [&str; 7] =
    ["func_door", "func_movelinear", "func_tracktrain", "func_tanktrain", "func_train", "func_plat", "func_ladder"];

type Cell = (i32, i32);
type Block = (i32, i32, i32);

enum Shape<'a> {
    /// Made when something comes near.
    Brush(&'a SolidNode, OnceCell<SweepHull>),
    Triangle([DVec3; 3]),
}

struct Obstacle<'a> {
    of: ObjRef,
    bounds: Aabb,
    shape: Shape<'a>,
}

pub(super) struct Map<'a> {
    /// The brushes that stop a player, and how low each goes.
    walls: HashMap<u32, f64, IdBuildHasher>,
    /// What stops a player: these brushes, the triangles of the displacements and of the collision of the props.
    obstacles: Vec<Obstacle<'a>>,
    /// The ones of each block, and those too large to be put in every block they fill.
    near: HashMap<Block, Vec<u32>, IdBuildHasher>,
    large: Vec<u32>,
    /// Water: who is there can swim up to the top.
    water: Vec<Aabb>,
    /// Ladders and lifts, with the id of the lift: who stands there can go up to the top, and get off on the way.
    up: Vec<(Aabb, Option<u32>)>,
    /// Teleports, and what goes from one place to another, with its id: who stands there can go there.
    jumps: Vec<(Aabb, DVec3, Option<u32>)>,
    /// Where the teleports lead to.
    arrivals: Vec<(u32, DVec3)>,
    /// Who stands there dies, and comes back at a spawn.
    deadly: Vec<Aabb>,
    /// The bounds of the brush entities.
    pub(super) boxes: HashMap<u32, Aabb>,
}

/// Whether a lift or a door carries somebody. A door is too thin for that.
pub(super) fn platform(class: &str, b: Aabb) -> bool {
    let (wide, high) = (b.size().truncate().min_element(), b.size().z);
    let leaf = wide < HALF || wide <= 48.0 && wide < high / 2.0;
    !leaf || !(class.starts_with("func_door") || class == "func_movelinear")
}

fn key(v: &hp_vmf::Entity, name: &str) -> Option<DVec3> {
    v.get(name).and_then(hp_vmf::parse_vec3).filter(|p| p.is_finite())
}

impl<'a> Map<'a> {
    fn new(state: &'a AppState) -> Self {
        let scene = state.doc.scene();
        let mut map = Map {
            walls: HashMap::default(),
            obstacles: Vec::new(),
            near: HashMap::default(),
            large: Vec::new(),
            water: Vec::new(),
            up: Vec::new(),
            jumps: Vec::new(),
            arrivals: Vec::new(),
            deadly: Vec::new(),
            boxes: HashMap::new(),
        };
        for (id, n) in scene.solids() {
            let class = match n.owner {
                Owner::World => String::new(),
                Owner::Entity(e) => {
                    scene.entity(e).map_or_else(String::new, |e| e.entity.classname.to_ascii_lowercase())
                }
            };
            let water = is_water(n);
            if !water
                && solid(n)
                && !MOVING.contains(&class.as_str())
                && class != "func_ladder"
                && !non_solid_class(&class)
            {
                if n.has_disp() {
                    map.add_displacements(n);
                } else {
                    map.walls.insert(*id, n.geom.aabb.min.z);
                    map.add(ObjRef::Solid(*id), n.geom.aabb, Shape::Brush(n, OnceCell::new()));
                }
            }
            if water {
                map.water.push(n.bounds);
            } else if n.solid.sides.iter().any(|s| s.material.eq_ignore_ascii_case("tools/toolsinvisibleladder")) {
                map.up.push((aside(n.bounds, 32.0), None));
            }
            if let Owner::Entity(e) = n.owner {
                let b = map.boxes.entry(e).or_insert(Aabb::EMPTY);
                *b = b.union(&n.bounds);
            }
        }
        let named: HashMap<&str, &hp_vmf::Entity> =
            scene.entities().values().filter_map(|n| Some((n.entity.get("targetname")?, &n.entity))).collect();
        let fs = state.assets.fs().cloned();
        for (id, n) in scene.entities() {
            let (e, class) = (&n.entity, n.entity.classname.to_ascii_lowercase());
            if let Some(b) = map.boxes.get(id).copied() {
                if LIFTS.contains(&class.as_str()) {
                    let (from, to) = stops(e, b, &named);
                    let way = to.center() - from.center();
                    if !platform(&class, b) {
                        continue;
                    }
                    if way.z.abs() >= way.truncate().length() {
                        map.up.push((aside(from.union(&to), 48.0), (class != "func_ladder").then_some(*id)));
                    } else {
                        map.cross(*id, from, to);
                        map.cross(*id, to, from);
                    }
                } else if class == "trigger_hurt" {
                    map.deadly.push(b);
                } else if class == "trigger_teleport" {
                    let to = e.get("target").and_then(|t| named.get(t));
                    if let Some((id, to)) = to.and_then(|to| Some((to.id, key(to, "origin")?))) {
                        map.jumps.push((b.expand(HALF), to, None));
                        map.arrivals.push((id, to));
                    }
                }
            } else if class == "func_useableladder" {
                if let (Some(a), Some(b)) = (key(e, "point0"), key(e, "point1")) {
                    map.up.push((aside(Aabb::new(a, b), 48.0), None));
                }
            } else if (class == "prop_static" || class.starts_with("prop_dynamic")) && e.get("solid") != Some("0") {
                for m in entity_obj(state, *id, false).iter().flat_map(|o| &o.models) {
                    let path = hp_shape::shape_key(&m.path, m.pose.as_deref());
                    // Without collision, one walks through it.
                    let Ok(shape) = model_shape(fs.as_ref(), &path, m.body) else { continue };
                    for piece in &shape.collision {
                        for i in 0..piece.tris.len() {
                            let tri = piece.tri(i).map(|p| m.matrix.transform_point3(p));
                            map.add(ObjRef::Entity(*id), Aabb::from_points(tri), Shape::Triangle(tri));
                        }
                    }
                }
            }
        }
        map
    }

    /// Who stands beside the first box can go to the sides of the second one, on its floor or on its top.
    fn cross(&mut self, id: u32, from: Aabb, to: Aabb) {
        for side in DIRS {
            let out = to.center() + side * (to.size() / 2.0 + DVec3::splat(20.0));
            let levels = [to.min.z + 10.0, to.max.z + 2.0];
            self.jumps.extend(levels.map(|z| (aside(from, 48.0), out.with_z(z), Some(id))));
        }
    }

    fn add(&mut self, of: ObjRef, bounds: Aabb, shape: Shape<'a>) {
        const MOST: f64 = 4096.0;
        let i = self.obstacles.len() as u32;
        if (bounds.size() / CELL + 1.0).element_product() > MOST {
            self.large.push(i);
        } else {
            for c in blocks(&bounds) {
                self.near.entry(c).or_default().push(i);
            }
        }
        self.obstacles.push(Obstacle { of, bounds, shape });
    }

    fn add_displacements(&mut self, n: &SolidNode) {
        for (side, mesh) in n.solid.sides.iter().zip(&n.disp) {
            let Some(mesh) =
                mesh.as_ref().filter(|_| side.disp.as_ref().is_some_and(|d| d.flags & hp_geom::DISP_FLAG_NO_HULL == 0))
            else {
                continue;
            };
            for t in mesh.indices.chunks_exact(3) {
                if let [Some(a), Some(b), Some(c)] = [t[0], t[1], t[2]].map(|i| mesh.positions.get(i as usize)) {
                    let tri = [*a, *b, *c];
                    self.add(ObjRef::Solid(n.solid.id), Aabb::from_points(tri), Shape::Triangle(tri));
                }
            }
        }
    }

    /// Moves the box of a player whose feet are at `from`. The feet of the answer are where it stops.
    fn sweep(&self, from: DVec3, to: DVec3, height: f64) -> (DVec3, Option<(ObjRef, SweepHit)>) {
        let (half, middle) = (DVec3::new(HALF, HALF, height / 2.0), DVec3::Z * (height / 2.0));
        let hit = self.trace(from + middle, to + middle, half);
        let t = hit.as_ref().map_or(1.0, |(_, h)| h.fraction);
        // Not quite against it, or the next move would start inside.
        let back = if hit.is_some() { 0.03 / from.distance(to).max(0.03) } else { 0.0 };
        (from + (to - from) * (t - back).max(0.0), hit)
    }

    /// Whether nothing hides a button from the eyes. What it is fixed on may stand before its middle.
    pub(super) fn sees(&self, eye: DVec3, to: DVec3) -> bool {
        let hit = self.trace(eye, to, DVec3::splat(0.5));
        hit.is_none_or(|(_, h)| (1.0 - h.fraction) * eye.distance(to) < 6.0)
    }

    /// The first thing a box meets whose middle goes from `a` to `b`.
    fn trace(&self, a: DVec3, b: DVec3, half: DVec3) -> Option<(ObjRef, SweepHit)> {
        let reach = half + DVec3::splat(1e-6);
        let along = |to: DVec3| Aabb::new(a.min(to) - reach, a.max(to) + reach);
        let mut swept = along(b);
        let mut hit: Option<(ObjRef, SweepHit)> = None;
        let near = blocks(&swept).filter_map(|c| self.near.get(&c)).flatten();
        for o in near.chain(&self.large).map(|i| &self.obstacles[*i as usize]) {
            if !o.bounds.intersects(&swept) {
                continue;
            }
            let h = match &o.shape {
                Shape::Brush(n, hull) => hull.get_or_init(|| SweepHull::new(&n.geom)).trace(a, b, half),
                Shape::Triangle(tri) => hp_geom::sweep_box_triangle(a, b, half, *tri),
            };
            if let Some(h) = h.filter(|h| hit.as_ref().is_none_or(|(_, best)| h.fraction < best.fraction)) {
                // Nothing behind it can stop the player first.
                swept = along(a + (b - a) * h.fraction);
                hit = Some((o.of, h));
            }
        }
        hit
    }

    /// How often the jump from `at` to `to` succeeds when a player aims at the best place around `at` and stands up to
    /// some units beside it. In the game itself such a player gets 9 times of 10 through a window 64 wide, 6 through
    /// 48, 5 through 40, 4 through 36. Walls keep the player in place; edges and low ceilings do not.
    fn odds(&self, at: DVec3, to: DVec3) -> f64 {
        const FINE: f64 = 4.0;
        /// The best place is half a cell of the grid away at most, the player twice that from it.
        const NEAR: i32 = (GRID / 2.0 / FINE) as i32;
        const FAR: i32 = NEAR * 2;
        const SIDE: i32 = NEAR + FAR;
        const AIM: f64 = 8.0;
        let (rise, across) = (DVec3::Z * (to.z - at.z + 1.0), (to - at).with_z(0.0));
        // Nothing near the head all the way: no need to look closer.
        let wide = DVec3::new(HALF * 2.0, HALF * 2.0, CROUCH / 2.0);
        let middle = at - across.normalize_or_zero() * HALF + DVec3::Z * (CROUCH / 2.0);
        let (low, high) = (middle + DVec3::Z * STEP, middle + rise.max(DVec3::Z * STEP));
        if self.trace(low, high, wide).is_none() && self.trace(high, high + across, wide).is_none() {
            return 1.0;
        }
        // Whether the jump succeeds from there. None: a wall is there.
        let works = |x: i32, y: i32| {
            let aside = at + DVec3::new(f64::from(x), f64::from(y), 0.0) * FINE;
            let (over, None) = self.sweep(at, aside, CROUCH) else { return None };
            let (foot, floor) = self.sweep(over, over - DVec3::Z * STEP, CROUCH);
            let up = DVec3::Z * (to.z - foot.z + 1.0).max(0.0);
            let stands = || self.sweep(foot, foot + DVec3::Z * 0.1, STAND).1.is_none();
            if floor.is_none_or(|(_, h)| h.start_solid || h.normal.z < FLOOR) || up.z > LOW_JUMP && !stands() {
                return Some(false);
            }
            let (top, head) = self.sweep(foot, foot + up, CROUCH);
            let landed = || self.land(self.sweep(top, top + across, CROUCH).0, CROUCH);
            Some(head.is_none() && landed().is_some_and(|p| p.z > to.z - STEP))
        };
        let square = |by: i32| (-by..=by).flat_map(move |x| (-by..=by).map(move |y| (x, y)));
        let all: Vec<Option<bool>> = square(SIDE).map(|(x, y)| works(x, y)).collect();
        let place = |x: i32, y: i32| all[((x + SIDE) * (SIDE * 2 + 1) + y + SIDE) as usize];
        let share = |x: i32, y: i32| {
            let (mut good, mut sum) = (0.0, 0.0);
            for (a, b) in square(FAR) {
                if let Some(works) = place(x + a, y + b) {
                    let often = (-f64::from(a * a + b * b) * FINE * FINE / (2.0 * AIM * AIM)).exp();
                    sum += often;
                    good += if works { often } else { 0.0 };
                }
            }
            good / sum
        };
        square(NEAR).filter(|(x, y)| place(*x, *y) == Some(true)).map(|(x, y)| share(x, y)).fold(0.0, f64::max)
    }

    /// Where a player who is in the air at `from` lands. One slides down what is too steep to stand on.
    fn land(&self, from: DVec3, height: f64) -> Option<DVec3> {
        let (mut at, mut by, mut slides) = (from, STEP * 3.0, 0);
        while from.z - at.z < DEEP {
            let (p, hit) = self.sweep(at, at - DVec3::Z * by, height);
            by = 512.0;
            match hit {
                None => at = p,
                Some((_, h)) if h.start_solid => return None,
                Some((_, h)) if h.normal.z >= FLOOR => return Some(p),
                Some((_, h)) => {
                    slides += 1;
                    let aside = self.sweep(p, p + h.normal.with_z(0.0).normalize_or_zero() * (GRID / 2.0), height).0;
                    if slides > SLIDES || aside.distance(p) < 1.0 {
                        return None;
                    }
                    (at, by) = (aside, STEP * 3.0);
                }
            }
        }
        None
    }

    /// Goes across from `top`, as high as the feet were lifted, and down. The error is what stops the player.
    fn step(&self, top: DVec3, across: DVec3, height: f64) -> Result<Option<DVec3>, (ObjRef, SweepHit)> {
        let (over, hit) = self.sweep(top, top + across, height);
        match hit {
            Some(stop) => Err(stop),
            None => Ok(self.land(over, height)),
        }
    }
}

fn aside(b: Aabb, by: f64) -> Aabb {
    let by = DVec3::new(by, by, 8.0);
    Aabb::new(b.min - by, b.max + by)
}

fn solid(n: &SolidNode) -> bool {
    n.geom.valid && n.solid.sides.iter().any(|s| !hp_ui_viewports::player::non_solid_material(&s.material))
}

/// The two ends of the way of a brush entity: of its track if it has one.
fn stops(e: &hp_vmf::Entity, b: Aabb, named: &HashMap<&str, &hp_vmf::Entity>) -> (Aabb, Aabb) {
    let (mut track, mut seen, mut next) = (Vec::new(), HashSet::new(), e.get("target"));
    while let Some((name, point)) = next.and_then(|t| Some((t, named.get(t)?)))
        && seen.insert(name)
    {
        track.extend(key(point, "origin"));
        next = point.get("target");
    }
    match (track.first(), track.last()) {
        (Some(a), Some(z)) if track.len() > 1 => {
            let own = key(e, "origin").unwrap_or(b.center());
            let moved = |by: DVec3| Aabb::new(b.min + by, b.max + by);
            (moved(*a - own), moved(*z - own))
        }
        _ => (b, travel(e, b)),
    }
}

/// Where a door or a platform goes to.
fn travel(e: &hp_vmf::Entity, b: Aabb) -> Aabb {
    let Some(angles) = key(e, "movedir") else { return b };
    let dir = hp_geom::angles_to_quat(angles) * DVec3::X;
    let number = |k: &str| e.get(k).and_then(|v| v.trim().parse::<f64>().ok());
    let way = number("MoveDistance")
        .or_else(|| number("movedistance"))
        .unwrap_or_else(|| b.size().dot(dir.abs()) - number("lip").unwrap_or(0.0));
    Aabb::new(b.min + dir * way, b.max + dir * way)
}

fn blocks(b: &Aabb) -> impl Iterator<Item = Block> + use<> {
    let c = |v: DVec3| (v / CELL).floor().as_ivec3();
    let (a, b) = (c(b.min), c(b.max));
    (a.x..=b.x).flat_map(move |x| (a.y..=b.y).flat_map(move |y| (a.z..=b.z).map(move |z| (x, y, z))))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Way {
    Walk,
    /// With this lift.
    Ride(u32),
    /// Only with a jump, over this object.
    Jump(Option<ObjRef>),
}

pub(super) struct Node {
    pub(super) at: DVec3,
    pub(super) to: Vec<(u32, Way)>,
    /// A wall or an edge is near the node it was reached from: its ways count even between the places of the wide grid.
    fine: bool,
    /// It was left without its ways along the wide grid.
    partial: bool,
}

#[derive(Default)]
pub(super) struct Graph {
    pub(super) nodes: Vec<Node>,
    by: HashMap<Cell, Vec<u32>, IdBuildHasher>,
}

impl Graph {
    fn cell(p: DVec3) -> Cell {
        ((p.x / GRID).round() as i32, (p.y / GRID).round() as i32)
    }

    fn find(&self, p: DVec3, near: f64) -> Option<u32> {
        let list = self.by.get(&Self::cell(p))?;
        list.iter().copied().find(|i| (self.nodes[*i as usize].at.z - p.z).abs() < near)
    }

    fn node(&mut self, p: DVec3) -> u32 {
        self.find(p, 2.0).unwrap_or_else(|| {
            let i = self.nodes.len() as u32;
            self.nodes.push(Node { at: p, to: Vec::new(), fine: false, partial: false });
            self.by.entry(Self::cell(p)).or_default().push(i);
            i
        })
    }

    /// The nodes that `from` leads to.
    fn reach(&self, from: &[u32], next: impl Fn(u32) -> Vec<u32>) -> Vec<bool> {
        let mut seen = vec![false; self.nodes.len()];
        let mut todo = from.to_vec();
        while let Some(i) = todo.pop() {
            if !std::mem::replace(&mut seen[i as usize], true) {
                todo.extend(next(i));
            }
        }
        seen
    }

    /// Whether only a jump leads from one node to the other.
    fn leaps(&self, from: u32, to: u32) -> bool {
        self.nodes[from as usize].to.iter().filter(|t| t.0 == to).all(|t| matches!(t.1, Way::Jump(_)))
    }

    /// Floor area of these nodes, each standing for the ground around it that no other one covers.
    fn area(&self, of: &[u32]) -> f64 {
        let cells: HashSet<(i32, i32, i32)> = of
            .iter()
            .map(|i| {
                let p = self.nodes[*i as usize].at;
                let c = |v: f64| (v / (GRID * 2.0)).floor() as i32;
                (c(p.x), c(p.y), c(p.z))
            })
            .collect();
        cells.len() as f64 * GRID * GRID * 4.0
    }

    /// Where the ways into each node come from.
    fn sources(&self) -> Vec<Vec<u32>> {
        let mut from: Vec<Vec<u32>> = vec![Vec::new(); self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate() {
            for (t, _) in &n.to {
                from[*t as usize].push(i as u32);
            }
        }
        from
    }

    /// The largest ground whose places all lead to each other.
    fn ground(&self, next: impl Fn(u32) -> Vec<u32>, prev: impl Fn(u32) -> Vec<u32>) -> Vec<u32> {
        let n = self.nodes.len();
        let (mut seen, mut order) = (vec![false; n], Vec::with_capacity(n));
        for i in 0..n as u32 {
            if std::mem::replace(&mut seen[i as usize], true) {
                continue;
            }
            let mut path = vec![(i, next(i))];
            while let Some((at, left)) = path.last_mut() {
                match left.pop() {
                    Some(t) if !std::mem::replace(&mut seen[t as usize], true) => path.push((t, next(t))),
                    Some(_) => {}
                    None => {
                        order.push(*at);
                        path.pop();
                    }
                }
            }
        }
        // All were seen: now the ones that are left.
        let mut best = Vec::new();
        for i in order.into_iter().rev() {
            let (mut set, mut todo) = (Vec::new(), vec![i]);
            while let Some(i) = todo.pop() {
                if std::mem::replace(&mut seen[i as usize], false) {
                    set.push(i);
                    todo.extend(prev(i));
                }
            }
            if set.len() > best.len() {
                best = set;
            }
        }
        best
    }

    /// The places that lead home, along the ways that are `open`. Home is the spawns and where one dies, and the main
    /// ground too when it is much larger than what leads back to the spawns: a closed spawn room is no fault.
    fn home(&self, from: &[Vec<u32>], seeds: &[u32], open: impl Fn(u32, u32) -> bool) -> Vec<bool> {
        let prev = |i: u32| from[i as usize].iter().copied().filter(|s| open(*s, i)).collect::<Vec<_>>();
        let next = |i: u32| self.nodes[i as usize].to.iter().map(|t| t.0).filter(|t| open(i, *t)).collect();
        let back = self.reach(seeds, prev);
        let ground = self.ground(next, prev);
        let leading: Vec<u32> = (0..self.nodes.len() as u32).filter(|i| back[*i as usize]).collect();
        if ground.first().is_none_or(|i| back[*i as usize]) || self.area(&ground) < 4.0 * self.area(&leading) {
            return back;
        }
        self.reach(&[seeds, &ground].concat(), prev)
    }

    /// The nodes of a set, each connected piece apart.
    fn pieces(&self, from: &[Vec<u32>], of: &[bool]) -> Vec<Vec<u32>> {
        let mut left = of.to_vec();
        let mut out = Vec::new();
        for i in 0..self.nodes.len() as u32 {
            if !left[i as usize] {
                continue;
            }
            let (mut piece, mut todo) = (Vec::new(), vec![i]);
            while let Some(i) = todo.pop() {
                if std::mem::replace(&mut left[i as usize], false) {
                    piece.push(i);
                    todo.extend(self.nodes[i as usize].to.iter().map(|t| t.0));
                    todo.extend(&from[i as usize]);
                }
            }
            out.push(piece);
        }
        out
    }
}

/// How often a player gets home from each place at the first try, along the easiest way.
struct Easiest<'a> {
    map: &'a Map<'a>,
    graph: &'a Graph,
    /// 0 where nothing is known.
    odds: Vec<f64>,
    next: Vec<u32>,
    /// The jumps that were looked at.
    jumps: HashMap<(u32, u32), f64>,
}

impl<'a> Easiest<'a> {
    fn new(map: &'a Map<'a>, graph: &'a Graph) -> Self {
        let n = graph.nodes.len();
        Self { map, graph, odds: vec![0.0; n], next: vec![u32::MAX; n], jumps: HashMap::new() }
    }

    /// How often one gets from a place to the next one.
    fn jump(&mut self, from: u32, to: u32) -> f64 {
        if !self.graph.leaps(from, to) {
            return 1.0;
        }
        let full = self.jumps.len() >= LOOKS;
        let at = |i: u32| self.graph.nodes[i as usize].at;
        let look = || if full { 1.0 } else { self.map.odds(at(from), at(to)) };
        *self.jumps.entry((from, to)).or_insert_with(look)
    }

    /// From home backwards, the surest places first.
    fn search(&mut self, from: &[Vec<u32>], home: &[bool]) {
        // Odds as whole numbers: they have an order.
        const FULL: f64 = 1e9;
        let mut todo: BinaryHeap<(u64, u32)> =
            (0..home.len() as u32).filter(|i| home[*i as usize]).map(|i| (FULL as u64, i)).collect();
        todo.iter().for_each(|(_, i)| self.odds[*i as usize] = 1.0);
        let mut done = vec![false; home.len()];
        while let Some((_, i)) = todo.pop() {
            if std::mem::replace(&mut done[i as usize], true) {
                continue;
            }
            for s in &from[i as usize] {
                if done[*s as usize] || self.odds[*s as usize] >= self.odds[i as usize] {
                    continue;
                }
                let odds = self.odds[i as usize] * self.jump(*s, i);
                if odds > self.odds[*s as usize] {
                    (self.odds[*s as usize], self.next[*s as usize]) = (odds, i);
                    todo.push(((odds * FULL) as u64, *s));
                }
            }
        }
    }

    /// The jump that fails most often on the way home from there.
    fn hardest(&mut self, mut i: u32) -> Option<(u32, u32)> {
        let mut worst: Option<(f64, u32, u32)> = None;
        while let Some(t) = Some(self.next[i as usize]).filter(|t| *t != u32::MAX) {
            let odds = self.jump(i, t);
            if odds < worst.map_or(1.0, |w| w.0) {
                worst = Some((odds, i, t));
            }
            i = t;
        }
        worst.map(|(_, i, t)| (i, t))
    }
}

/// A place and how large it is.
#[derive(Debug)]
pub(super) struct Place {
    pub(super) at: DVec3,
    pub(super) area: f64,
    /// What stands in the way.
    pub(super) by: Option<ObjRef>,
    /// Where one comes from into a place without a way back.
    pub(super) from: Option<DVec3>,
    pub(super) out: Option<Exit>,
}

/// The lowest edge around a place without a way back.
#[derive(Clone, Copy, Debug)]
pub(super) struct Exit {
    pub(super) foot: DVec3,
    /// The nearest ground with a way back.
    pub(super) top: DVec3,
    /// How high one has to be lifted to go from one to the other.
    pub(super) climb: f64,
}

/// A place that doors or lifts close.
#[derive(Debug)]
pub(super) struct Shut {
    pub(super) place: Place,
    pub(super) gates: Vec<u32>,
    /// What opens them, which is not there.
    pub(super) openers: Vec<u32>,
    pub(super) lift: bool,
}

/// Whether the player gets to a point that was asked for.
#[derive(Debug)]
pub(super) struct Point {
    pub(super) at: DVec3,
    pub(super) way: &'static str,
    pub(super) back: bool,
}

#[derive(Debug, Default)]
pub(super) struct Walk {
    /// Spawns in an object, with the object.
    pub(super) blocked: Vec<(u32, DVec3, ObjRef)>,
    /// The same for where the teleports lead to.
    pub(super) arrivals: Vec<(u32, DVec3, ObjRef)>,
    /// Stairs whose steps are too high: their first step.
    pub(super) stairs: Vec<Place>,
    /// Places one only enters with a jump, by another way than these stairs.
    pub(super) jump: Vec<Place>,
    /// Places one falls into and never leaves.
    pub(super) pits: Vec<Place>,
    /// Places one only leaves with jumps that mostly fail, and how often all of them succeed at the first try.
    pub(super) hard: Vec<(Place, f64)>,
    /// Covered floors that no spawn leads to.
    pub(super) unreached: Vec<Place>,
    /// Doors with a fall behind them: the door, the place, the height.
    pub(super) drops: Vec<(u32, DVec3, f64)>,
    /// Places one gets into and never out of: what opens the door or calls the lift is not there.
    pub(super) locked: Vec<Shut>,
    /// Places nobody gets into: nothing opens the door, or only from behind it.
    pub(super) closed: Vec<Shut>,
    pub(super) points: Vec<Point>,
    /// Ground the spawns lead to.
    pub(super) area: f64,
    /// Why only the spawns and the doors were checked.
    pub(super) unfinished: Option<&'static str>,
}

/// The ground a place needs to be worth a word: about a small room, not the top of a table.
const ROOM: f64 = 160.0 * 160.0;
const PIT: f64 = 48.0 * 48.0;
/// The highest edge told as a way out, and how many places without a way back get one.
const EDGE: f64 = 256.0;
const EXITS: usize = 24;
/// How many jumps are looked at closely: the editor does not wait for more.
const LOOKS: usize = 500;

/// `points`: places to tell about, one by one.
pub(super) fn walk(state: &AppState, spots: &[Spot], points: &[DVec3]) -> Walk {
    let map = Map::new(state);
    let mut out = Walk::default();
    let mut starts: Vec<DVec3> = Vec::new();
    for (id, n) in state.doc.scene().entities() {
        let class = n.entity.classname.to_ascii_lowercase();
        let Some(at) = n.entity.origin().filter(|p| p.is_finite()) else { continue };
        if class.starts_with("info_player_") {
            let at = at + DVec3::Z;
            match map.sweep(at, at + DVec3::Z * 0.1, STAND).1 {
                Some((o, h)) if h.start_solid => out.blocked.push((*id, at, o)),
                _ => starts.push(at),
            }
        } else if class.starts_with("prop_door_rotating") {
            out.drops
                .extend(state.entity_bounds(&n.entity).and_then(|b| drop_behind(&map, b)).map(|(p, z)| (*id, p, z)));
        }
    }
    for (id, at) in &map.arrivals {
        let at = *at + DVec3::Z;
        if let Some((o, _)) = map.sweep(at, at + DVec3::Z * 0.1, CROUCH).1.filter(|(_, h)| h.start_solid)
            && out.arrivals.iter().all(|a| a.0 != *id)
        {
            out.arrivals.push((*id, at, o));
        }
    }
    let Some((g, first)) = explore(&map, &starts) else {
        let late = "it takes over 3 seconds: the computer is busy, try again, or the map is too large";
        out.unfinished = Some(if starts.is_empty() { "no spawn is free" } else { late });
        return out;
    };
    let forward = |jump: bool| {
        g.reach(&first, |i| {
            let to = g.nodes[i as usize].to.iter();
            to.filter(|t| jump || !matches!(t.1, Way::Jump(_))).map(|t| t.0).collect()
        })
    };
    let (walked, all) = (forward(false), forward(true));
    let from = g.sources();
    let seeds: Vec<u32> = (0..g.nodes.len() as u32)
        .filter(|i| {
            first.contains(i)
                || map.deadly.iter().any(|b| b.expand(HALF).contains_point(g.nodes[*i as usize].at + DVec3::Z))
        })
        .collect();
    let back = g.home(&from, &seeds, |_, _| true);
    let place = |p: &[u32], by: Option<ObjRef>, at: Option<DVec3>| Place {
        at: at.unwrap_or_else(|| g.nodes[p[p.len() / 2] as usize].at),
        area: g.area(p),
        by,
        from: None,
        out: None,
    };
    let set = |keep: &dyn Fn(usize) -> bool| (0..g.nodes.len()).map(keep).collect::<Vec<bool>>();
    // The places of a set, the largest first.
    let places = |of: &[bool]| {
        let mut list: Vec<(Place, Vec<u32>)> =
            g.pieces(&from, of).into_iter().map(|p| (place(&p, None, None), p)).collect();
        list.sort_by(|a, b| b.0.area.total_cmp(&a.0.area));
        list
    };
    // The ways into these places from others, and the highest fall among them.
    let into = |nodes: &[u32], home: &[bool]| -> Vec<(u32, u32)> {
        let ways = nodes.iter().flat_map(|i| from[*i as usize].iter().map(|s| (*s, *i)));
        ways.filter(|(s, _)| home[*s as usize]).collect()
    };
    let fall = |ways: &[(u32, u32)]| {
        let ends = ways.iter().map(|(s, i)| (g.nodes[*s as usize].at, g.nodes[*i as usize].at));
        ends.max_by(|a, b| (a.0.z - a.1.z).total_cmp(&(b.0.z - b.1.z))).map(|f| f.0)
    };
    let mut pits = places(&set(&|i| all[i] && !back[i]));
    for (pit, nodes) in pits.iter_mut().take(EXITS) {
        pit.from = fall(&into(nodes, &back));
        pit.out = way_out(&map, &g, nodes, &back);
    }
    out.pits = pits.into_iter().map(|p| p.0).collect();
    // Most places need no jump to get home. From the other ones, the way that succeeds most often.
    let mut easy = Easiest::new(&map, &g);
    easy.search(&from, &g.home(&from, &seeds, |a, b| !g.leaps(a, b)));
    let mut toil = vec![false; g.nodes.len()];
    let hard = set(&|i| all[i] && back[i] && (f64::MIN_POSITIVE..ODDS).contains(&easy.odds[i]));
    for (mut place, nodes) in places(&hard) {
        let ways = into(&nodes, &set(&|i| back[i] && !hard[i]));
        // Who got in by such a jump gets out the same way.
        if place.area < PIT || ways.iter().all(|(s, i)| easy.jump(*s, *i) < ODDS) {
            continue;
        }
        place.from = fall(&ways);
        let worst = nodes.iter().copied().min_by(|a, b| easy.odds[*a as usize].total_cmp(&easy.odds[*b as usize]));
        place.out = worst.and_then(|i| easy.hardest(i)).map(|(i, t)| {
            let (foot, top) = (g.nodes[i as usize].at, g.nodes[t as usize].at);
            Exit { foot, top, climb: top.z - foot.z }
        });
        nodes.iter().for_each(|i| toil[*i as usize] = true);
        out.hard.push((place, worst.map_or(0.0, |i| easy.odds[i as usize])));
    }
    let gates = Gates::new(state, &map, &g);
    let (entered, closed) = gates.enter(&g, &first);
    let near_home = g.home(&from, &seeds, |a, b| gates.free(a, b));
    let held = set(&|i| entered[i] && back[i] && !near_home[i]);
    let locked = gates.locked(&g, &from, &held, &near_home);
    let shut = |b: &Behind| {
        let list: Vec<&Gate> = b.gates.iter().map(|k| &gates.list[*k]).collect();
        let mut openers: Vec<u32> = list.iter().flat_map(|g| g.openers()).collect();
        openers.sort_unstable();
        openers.dedup();
        let (gates, lift) = (list.iter().map(|g| g.id).collect(), list.iter().any(|g| g.is_lift()));
        Shut { place: place(&b.nodes, None, None), gates, openers, lift }
    };
    out.locked = locked.iter().map(shut).collect();
    out.closed = closed.iter().map(shut).collect();
    let mut held = vec![false; g.nodes.len()];
    locked.iter().flat_map(|b| &b.nodes).for_each(|i| held[*i as usize] = true);
    out.area = g.area(&(0..g.nodes.len() as u32).filter(|i| entered[*i as usize]).collect::<Vec<_>>());
    out.points = points
        .iter()
        .map(|p| {
            let on =
                |n: &Node| (-16.0..=96.0).contains(&(p.z - n.at.z)) && n.at.truncate().distance(p.truncate()) < 48.0;
            let near = (0..g.nodes.len()).filter(|i| on(&g.nodes[*i]));
            let i = near.min_by(|a, b| g.nodes[*a].at.distance(*p).total_cmp(&g.nodes[*b].at.distance(*p)));
            let way = match i {
                None => "none",
                Some(i) if !entered[i] => "closed",
                Some(i) if !walked[i] => "jump",
                Some(_) => "walk",
            };
            Point { at: *p, way, back: i.is_some_and(|i| entered[i] && back[i] && !held[i] && !toil[i]) }
        })
        .collect();
    let around = |s: &Spot| {
        let aside = |x: i32, y: i32| s.floor + DVec3::new(f64::from(x) * GRID, f64::from(y) * GRID, 0.0);
        (-2..=2).flat_map(|x| (-2..=2).map(move |y| (x, y))).find_map(|(x, y)| g.find(aside(x, y), 24.0))
    };
    let mut covered: HashSet<u32> = HashSet::new();
    for s in spots.iter().filter(|s| !s.sky && !s.terrain) {
        match around(s) {
            Some(i) => drop(covered.insert(i)),
            None => out.unreached.push(Place { at: s.floor, area: s.area, by: None, from: None, out: None }),
        }
    }
    for p in g.pieces(&from, &set(&|i| all[i] && !walked[i])) {
        let inside: HashSet<u32> = p.iter().copied().collect();
        let room = covered.iter().any(|i| inside.contains(i));
        // The first edge that leads there. Who climbs on an object or on a ledge goes where no way was meant to be.
        let edge = g.nodes.iter().enumerate().filter(|(i, _)| walked[*i]).find_map(|(_, n)| {
            n.to.iter().find_map(|(t, way)| match way {
                Way::Jump(Some(o @ ObjRef::Solid(_)))
                    if inside.contains(t) && (room || g.nodes[*t as usize].at.z - n.at.z <= LEDGE) =>
                {
                    Some((n.at, *o))
                }
                _ => None,
            })
        });
        if let Some((at, by)) = edge {
            out.jump.push(place(&p, Some(by), Some(at)));
        }
    }
    out.stairs = flights(&map, &g);
    out.jump.retain(|p| out.stairs.iter().all(|s| s.at.distance(p.at) > 128.0));
    // A smaller hole counts when a wall too high to jump is all around it. Between rocks it is often just the grid.
    out.pits.retain(|p| p.area >= PIT || p.out.is_some_and(|o| o.climb > JUMP));
    for (list, least) in [(&mut out.pits, 0.0), (&mut out.jump, ROOM), (&mut out.unreached, 0.0)] {
        list.retain(|p| p.area >= least);
        list.sort_by(|a, b| b.area.total_cmp(&a.area));
    }
    for (list, least) in [(&mut out.locked, PIT), (&mut out.closed, ROOM)] {
        list.retain(|s| s.place.area >= least);
        list.sort_by(|a, b| b.place.area.total_cmp(&a.place.area));
    }
    out
}

/// The lowest edge over which one leaves these places.
fn way_out(map: &Map<'_>, g: &Graph, pit: &[u32], back: &[bool]) -> Option<Exit> {
    // Of each place around, the nearest one inside.
    let mut pairs: HashMap<u32, (f64, u32)> = HashMap::new();
    for i in pit {
        let p = g.nodes[*i as usize].at;
        let (x, y) = Graph::cell(p);
        for c in (-4..=4).flat_map(|a| (-4..=4).map(move |b| (x + a, y + b))) {
            for o in g.by.get(&c).into_iter().flatten().filter(|o| back[**o as usize]) {
                let far = g.nodes[*o as usize].at.distance(p);
                let best = pairs.entry(*o).or_insert((f64::INFINITY, *i));
                if far < best.0 && far < EDGE {
                    *best = (far, *i);
                }
            }
        }
    }
    let mut pairs: Vec<(f64, u32, u32)> = pairs.into_iter().map(|(o, (far, i))| (far, i, o)).collect();
    pairs.retain(|p| p.0.is_finite());
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: Option<Exit> = None;
    for (_, i, o) in pairs.into_iter().take(400) {
        let (foot, top) = (g.nodes[i as usize].at, g.nodes[o as usize].at);
        let least = best.map_or(EDGE, |b| b.climb);
        let lifts = (2..).map(|n| f64::from(n) * 8.0).take_while(|h| *h < least);
        let free = lifts.filter(|h| foot.z + h > top.z - 1.0).find(|h| {
            let (up, hit) = map.sweep(foot, foot + DVec3::Z * *h, CROUCH);
            hit.is_none() && map.sweep(up, top.with_z(up.z), CROUCH).1.is_none()
        });
        best = free.map(|climb| Exit { foot, top, climb }).or(best);
    }
    best
}

/// Stairs with steps one has to jump on, whatever other way leads up: three of them in a row, as high as each other.
/// A desk with a screen on it is no stairs.
fn flights(map: &Map<'_>, g: &Graph) -> Vec<Place> {
    let mut order: Vec<u32> = (0..g.nodes.len() as u32).collect();
    order.sort_by(|a, b| g.nodes[*a as usize].at.z.total_cmp(&g.nodes[*b as usize].at.z));
    // How many high steps lead to a node, and the first of them.
    let mut steps: HashMap<u32, (u32, DVec3, ObjRef, f64)> = HashMap::new();
    let mut out: Vec<Place> = Vec::new();
    for i in order {
        let at = g.nodes[i as usize].at;
        // The step below may have been climbed a little before, on the same tread. The lower ones are all counted.
        let below = LazyCell::new(|| {
            let aside = (-TREAD..=TREAD).flat_map(|x| (-TREAD..=TREAD).map(move |y| (x, y)));
            aside
                .filter_map(|(x, y)| g.find(at + DVec3::new(f64::from(x), f64::from(y), 0.0) * GRID, 1.0))
                .filter_map(|i| steps.get(&i).copied())
                .collect::<Vec<_>>()
        });
        let mut up = Vec::new();
        for (t, way) in &g.nodes[i as usize].to {
            let rise = g.nodes[*t as usize].at.z - at.z;
            if let Way::Jump(Some(o @ ObjRef::Solid(id))) = way
                && map.walls.contains_key(id)
                && rise <= LEDGE
            {
                let same = below.iter().filter(|s| (s.3 - rise).abs() < 1.0).max_by_key(|s| s.0);
                up.push((*t, same.map_or((1, at, *o, rise), |(n, first, by, _)| (n + 1, *first, *by, rise))));
            }
        }
        for (t, step @ (n, first, by, _)) in up {
            if steps.get(&t).is_none_or(|old| old.0 < n) {
                steps.insert(t, step);
            }
            if n == 3 && out.iter().all(|p| p.at.distance(first) > 128.0 && p.by != Some(by)) {
                out.push(Place { at: first, area: 0.0, by: Some(by), from: None, out: None });
            }
        }
    }
    out
}

/// The side of a door where the ground is far below the other one.
fn drop_behind(map: &Map<'_>, b: Aabb) -> Option<(DVec3, f64)> {
    let (size, middle) = (b.size(), b.center().with_z(b.min.z + 4.0));
    let across = if size.x < size.y { DVec3::X } else { DVec3::Y };
    let floor = |s: f64| {
        let (p, hit) = map.sweep(middle, middle + across * s * 40.0, CROUCH);
        (hit.is_none()).then(|| map.land(p, CROUCH)).flatten()
    };
    let (one, two) = (floor(1.0)?, floor(-1.0)?);
    let low = if one.z < two.z { one } else { two };
    let fall = (one.z - two.z).abs();
    let held = map.up.iter().map(|u| &u.0).chain(&map.water).any(|b| b.contains_point(low + DVec3::Z * 8.0));
    (fall > DROP && !held).then_some((low, fall))
}

const DIRS: [DVec3; 4] = [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y];

/// Every place the spawns lead to. None: there is no spawn, or the map is too large.
fn explore(map: &Map<'_>, starts: &[DVec3]) -> Option<(Graph, Vec<u32>)> {
    let since = Instant::now();
    let mut g = Graph::default();
    let on_grid = |p: DVec3| DVec3::new((p.x / GRID).round() * GRID, (p.y / GRID).round() * GRID, p.z);
    let enter = |g: &mut Graph, p: DVec3| {
        let up = map.sweep(p, p + DVec3::Z * STEP, CROUCH).0;
        let (at, hit) = map.sweep(up, on_grid(up), CROUCH);
        let at = if hit.is_some() { p } else { at };
        map.land(at, CROUCH).map(|p| g.node(p))
    };
    // Who slid is no longer on the grid.
    let node = |g: &mut Graph, p: DVec3| if p.distance(on_grid(p)) < 0.01 { Some(g.node(p)) } else { enter(g, p) };
    let first: Vec<u32> = starts.iter().filter_map(|p| enter(&mut g, *p)).collect();
    let (mut known, mut again) = (0, VecDeque::new());
    loop {
        let i = if let Some(i) = again.pop_front() {
            i
        } else if known < g.nodes.len() {
            known += 1;
            known as u32 - 1
        } else {
            break;
        };
        if i.is_multiple_of(64) && since.elapsed() > TIME {
            return None;
        }
        let (at, fine) = (g.nodes[i as usize].at, g.nodes[i as usize].fine);
        let body = at + DVec3::Z * 8.0;
        let top = |rise: f64, height: f64| map.sweep(at, at + DVec3::Z * rise, height);
        let (low, above) = top(STEP, STAND);
        let stands = !above.is_some_and(|(_, h)| h.start_solid);
        let bent = LazyCell::new(|| top(STEP, CROUCH).0);
        let (tall, low) = if stands { (STAND, low) } else { (CROUCH, *bent) };
        // Water, a ladder or a lift carries to its top, and from there one may jump.
        let highest = |list: &mut dyn Iterator<Item = &Aabb>| {
            let here = list.filter(|b| b.expand(1.0).contains_point(body));
            here.map(|b| b.max.z - at.z + 1.0).fold(0.0, f64::max)
        };
        let (swim, ride) = (highest(&mut map.water.iter()), highest(&mut map.up.iter().map(|u| &u.0)));
        let lift = swim.max(ride);
        // What a ladder or water does not reach, only the lift does.
        let free = swim.max(highest(&mut map.up.iter().filter(|u| u.1.is_none()).map(|u| &u.0))) + JUMP;
        let by = map.up.iter().filter(|u| u.0.expand(1.0).contains_point(body)).find_map(|u| u.1);
        let high = LazyCell::new(|| top(if stands { JUMP } else { LOW_JUMP }, CROUCH).0);
        // How high the feet may be to pass under what stops a player.
        let under = |by: ObjRef| match by {
            ObjRef::Solid(id) => map.walls.get(&id).map(|low| low - at.z - CROUCH - 0.1).filter(|rise| *rise >= 0.0),
            _ => None,
        };
        // One gets off a lift at every floor.
        let floors = (1..).map(|n| f64::from(n) * JUMP / 2.0).take_while(|rise| *rise < ride);
        let carried =
            LazyCell::new(|| floors.chain([lift, lift + JUMP]).map(|rise| top(rise, CROUCH).0).collect::<Vec<DVec3>>());
        // Two cells at once in the open, between the places of the wide grid. One cell in every direction where
        // something is near: a door may be between two places of the wide grid.
        let odd = |dir: DVec3| (at.dot(dir.abs()) / GRID).round() as i64 % 2 != 0;
        let level = |p: &DVec3| (p.z - at.z).abs() <= STEP;
        let first = DIRS.map(|dir| {
            let p = map.step(low, dir * if odd(dir) { GRID } else { GRID * 2.0 }, tall);
            (p, p.is_ok_and(|p| p.is_some_and(|p| level(&p))))
        });
        // The wall of a brush or an edge, and no slope, rock nor tree: these are everywhere on a terrain, and no door
        // is in them.
        let tight = first.iter().any(|(p, _)| match p {
            Err((o, h)) => map.walls.contains_key(&o.id()) && matches!(o, ObjRef::Solid(_)) && h.normal.z < FLOOR,
            Ok(None) => true,
            Ok(Some(p)) => at.z - p.z > GRID * 2.0,
        });
        let between = DIRS.iter().any(|d| odd(*d));
        let mut to: Vec<(u32, Way)> = Vec::new();
        for (dir, (first, level)) in DIRS.into_iter().zip(first) {
            // A place between those of the wide grid only leads on to the next one.
            let goes = tight || fine || odd(dir) || !between;
            if let Ok(Some(p)) = first
                && level
                && goes
            {
                to.extend(node(&mut g, p).map(|n| (n, Way::Walk)));
            }
            // Away from everything one may still ride up beside a balcony, but not swim to a shore.
            if (!goes || level && !tight) && ride == 0.0 {
                continue;
            }
            let over = |from: DVec3| map.step(from, dir * GRID, CROUCH);
            // One step, or a fall.
            let mut close = if odd(dir) { first } else { map.step(low, dir * GRID, tall) };
            if tall > CROUCH && !matches!(close, Ok(Some(_))) {
                close = match over(*bent) {
                    Err(by) if close.is_err() => Err(by),
                    Err(_) => close,
                    there => there,
                };
            }
            // Under a low lintel the feet stay near the floor.
            let crawl = |by| under(by).filter(|rise| *rise <= STEP).and_then(|rise| over(top(rise, CROUCH).0).ok()?);
            if let Some(p) = close.unwrap_or_else(|(by, _)| crawl(by)) {
                to.extend(node(&mut g, p).map(|n| (n, Way::Walk)));
            }
            if lift > 0.0 {
                for top in carried.iter() {
                    let p = map.step(*top, dir * GRID * 2.0, CROUCH).ok().flatten();
                    let p = p.filter(|p| p.z > at.z + STEP).and_then(|p| node(&mut g, p));
                    let way = by.filter(|_| top.z - at.z > free).map_or(Way::Walk, Way::Ride);
                    to.extend(p.map(|n| (n, way)));
                }
            } else if !level && !matches!(close, Ok(Some(_))) {
                let stop = first.err().or(close.err()).map(|(o, _)| o);
                // The lintel of a window may stop the highest jump and not a lower one.
                let highest = if stands { JUMP } else { LOW_JUMP };
                let lower = |by| under(by).filter(|rise| *rise > STEP && *rise < highest);
                let landed = over(*high).unwrap_or_else(|(by, _)| over(top(lower(by)?, CROUCH).0).ok()?);
                if let Some(p) = landed
                    && p.z > at.z
                {
                    to.extend(node(&mut g, p).map(|n| (n, Way::Jump(stop))));
                }
            }
        }
        for (b, there, by) in &map.jumps {
            if b.contains_point(body) {
                let way = by.map_or(Way::Walk, Way::Ride);
                to.extend(enter(&mut g, *there + DVec3::Z).map(|n| (n, way)));
            }
        }
        for (t, _) in to.iter().filter(|_| tight) {
            let n = &mut g.nodes[*t as usize];
            n.fine = true;
            if std::mem::take(&mut n.partial) {
                again.push_back(*t);
            }
        }
        let n = &mut g.nodes[i as usize];
        (n.to, n.partial) = (to, between && !tight && !fine);
    }
    (!first.is_empty()).then_some((g, first))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use glam::DVec2;
    use serde_json::json;

    use super::super::semantic_tests::ok;
    use super::*;

    /// Two rooms, the second one 128 higher, and a passage between them.
    fn floors() -> AppState {
        let mut s = hp_app::testing::test_state();
        ok(
            &mut s,
            "build_layout",
            json!({
                "rooms": [
                    { "name": "low", "min": [0, 0, 0], "max": [512, 384, 256] },
                    { "name": "high", "min": [528, 0, 128], "max": [912, 384, 256] },
                ],
                "openings": [{ "between": ["low", "high"], "kind": "doorway", "at": 192 }],
            }),
        );
        for (id, _) in
            s.doc.scene().entities().iter().map(|(i, n)| (*i, n.entity.classname.clone())).collect::<Vec<_>>()
        {
            ok(&mut s, "delete_objects", json!({ "ids": [id] }));
        }
        s
    }

    fn put(s: &mut AppState, class: &str, at: [i32; 3]) -> u32 {
        ok(s, "create_entity", json!({ "classname": class, "origin": at }))["id"].as_u64().unwrap() as u32
    }

    fn seen(s: &AppState) -> Walk {
        let w = walk(s, &super::super::spots::walkable(s, None, 300), &[]);
        assert_eq!(w.unfinished, None);
        w
    }

    fn stairs(s: &mut AppState, steps: u32) {
        let ask = json!({ "min": [320, 128, 0], "max": [512, 256, 128], "direction": "+x", "steps": steps });
        ok(s, "create_stairs", ask);
    }

    #[test]
    fn a_floor_without_stairs_is_out_of_reach_and_from_above_there_is_no_way_back() {
        let mut s = floors();
        let below = put(&mut s, "info_player_start", [64, 64, 4]);
        let w = seen(&s);
        assert!(w.blocked.is_empty() && w.pits.is_empty() && w.jump.is_empty() && w.drops.is_empty(), "{w:?}");
        let area: f64 = w.unreached.iter().map(|p| p.area).sum();
        assert!(
            !w.unreached.is_empty() && w.unreached.iter().all(|p| p.at.z == 128.0) && area > 300.0 * 300.0,
            "{w:?}"
        );

        ok(&mut s, "delete_objects", json!({ "ids": [below] }));
        put(&mut s, "info_player_start", [700, 192, 132]);
        let w = seen(&s);
        assert!(w.unreached.is_empty() && w.pits.len() == 1, "{w:?}");
        assert!(w.pits[0].at.z < 1.0 && w.pits[0].area > 400.0 * 300.0, "{w:?}");

        // Who falls there dies: nobody stays.
        ok(
            &mut s,
            "create_brush",
            json!({ "min": [0, 0, 0], "max": [512, 384, 16], "material": "tools/toolstrigger", "entity_class": "trigger_hurt" }),
        );
        assert!(seen(&s).pits.is_empty());
    }

    #[test]
    fn a_door_between_two_places_of_the_wide_grid_is_found() {
        for at in [176, 184, 192, 200] {
            let mut s = hp_app::testing::test_state();
            ok(
                &mut s,
                "build_layout",
                json!({
                    "rooms": [
                        { "name": "one", "min": [0, 0, 0], "max": [512, 384, 128] },
                        { "name": "two", "min": [528, 0, 0], "max": [912, 384, 128] },
                    ],
                    "openings": [{ "between": ["one", "two"], "kind": "doorway", "at": at }],
                }),
            );
            put(&mut s, "info_player_start", [64, 64, 4]);
            let w = seen(&s);
            assert!(w.unreached.is_empty() && w.jump.is_empty(), "{at}: {w:?}");
        }
    }

    #[test]
    fn a_slope_is_walked_on_the_wide_grid() {
        let mut s = hp_app::testing::test_state();
        ok(&mut s, "create_brush", json!({ "shape": "wedge", "min": [0, 0, 0], "max": [1024, 1024, 800] }));
        let (g, _) = explore(&Map::new(&s), &[DVec3::new(512.0, 512.0, 430.0)]).unwrap();
        let all = (1024.0 / GRID).powi(2) as usize;
        let on = Aabb::new(DVec3::ZERO, DVec3::splat(1023.0));
        let found = g.nodes.iter().filter(|n| on.contains_point(n.at)).count();
        assert!((all / 3..all * 2 / 3).contains(&found), "{found} of {all} places");
    }

    #[test]
    fn steps_over_eighteen_are_told_with_the_step() {
        for (steps, high) in [(8, false), (12, false), (6, true)] {
            let mut s = floors();
            put(&mut s, "info_player_start", [64, 64, 4]);
            stairs(&mut s, steps);
            let w = seen(&s);
            assert!(w.unreached.is_empty() && w.pits.is_empty(), "{steps}: {w:?}");
            assert_eq!((w.stairs.len(), w.jump.len()), (usize::from(high), 0), "{steps}: {w:?}");
            if high {
                assert!(matches!(w.stairs[0].by, Some(ObjRef::Solid(_))), "{w:?}");
                let r = ok(&mut s, "review_map", json!({}));
                assert!(r["fix"].to_string().contains("steps_too_high"), "{r}");
            }
        }
        // What an AI gets without a number of steps.
        let mut s = floors();
        put(&mut s, "info_player_start", [64, 64, 4]);
        let made =
            ok(&mut s, "create_brush", json!({ "shape": "stairs", "min": [64, 200, 0], "max": [192, 384, 128] }));
        assert_eq!(made["solid_ids"].as_array().unwrap().len(), 11, "{made}");
    }

    #[test]
    fn a_lift_a_ladder_or_water_leads_up() {
        for (class, material, top) in [
            ("func_movelinear", "custom/metal", 8),
            ("func_ladder", "tools/toolsinvisibleladder", 128),
            ("", "nature/water_canals", 128),
        ] {
            let mut s = floors();
            put(&mut s, "info_player_start", [700, 192, 132]);
            let mut ask = json!({ "min": [448, 160, 0], "max": [511, 224, top], "material": material });
            if !class.is_empty() {
                ask["entity_class"] = json!(class);
                ask["keyvalues"] = json!({ "movedir": "-90 0 0", "MoveDistance": "128" });
            }
            ok(&mut s, "create_brush", ask);
            let w = seen(&s);
            assert!(w.pits.is_empty(), "{class} {material}: {w:?}");
        }
    }

    #[test]
    fn a_train_carries_from_one_end_of_its_track_to_the_other() {
        let mut s = floors();
        for (name, next, at) in [("a", "b", [64, 64, 8]), ("b", "c", [200, 64, 8]), ("c", "a", [400, 320, 8])] {
            let keys = json!({ "targetname": name, "target": next });
            ok(&mut s, "create_entity", json!({ "classname": "path_track", "origin": at, "keyvalues": keys }));
        }
        let cabin = json!({
            "min": [32, 32, 4], "max": [96, 96, 12], "material": "custom/metal",
            "entity_class": "func_tracktrain", "keyvalues": { "target": "a", "origin": "64 64 8" },
        });
        ok(&mut s, "create_brush", cabin);
        let map = Map::new(&s);
        assert!(map.up.is_empty(), "nobody rides it from under its way");
        let to = |p: DVec3| map.jumps.iter().filter(|j| j.0.contains_point(p)).map(|j| j.1).collect::<Vec<_>>();
        let (first, last) = (to(DVec3::new(110.0, 64.0, 8.0)), to(DVec3::new(400.0, 260.0, 8.0)));
        assert!(!first.is_empty() && first.iter().all(|p| p.truncate().distance(DVec2::new(400.0, 320.0)) < 60.0));
        assert!(!last.is_empty() && last.iter().all(|p| p.truncate().distance(DVec2::new(64.0, 64.0)) < 60.0));
        assert!(to(DVec3::new(200.0, 64.0, 8.0)).is_empty(), "it does not stop there");
    }

    #[test]
    fn a_spawn_in_an_object_is_told() {
        let mut s = floors();
        let free = put(&mut s, "info_player_start", [64, 64, 4]);
        let stuck = put(&mut s, "info_player_start", [200, 200, 4]);
        let solid = ok(&mut s, "create_brush", json!({ "min": [210, 200, 0], "max": [260, 260, 40] }));
        let w = seen(&s);
        assert_eq!(w.blocked.len(), 1, "{w:?}");
        assert_eq!((w.blocked[0].0, w.blocked[0].2.id()), (stuck, solid["solid_ids"][0].as_u64().unwrap() as u32));
        let r = ok(&mut s, "review_map", json!({}));
        let told = r["fix"].as_array().unwrap().iter().find(|f| f["code"] == "spawn_blocked").unwrap();
        let ids = told["entity_ids"].as_array().unwrap();
        assert!(ids.contains(&json!(stuck)) && !ids.contains(&json!(free)), "{told}");
    }

    #[test]
    fn a_door_over_a_fall_is_told() {
        let mut s = floors();
        put(&mut s, "info_player_start", [700, 192, 132]);
        let map = Map::new(&s);
        // A leaf in the passage of the higher room.
        let leaf = Aabb::new(DVec3::new(518.0, 168.0, 128.0), DVec3::new(522.0, 216.0, 236.0));
        let (at, fall) = drop_behind(&map, leaf).unwrap();
        assert!((fall - 128.0).abs() < 1.0 && at.x < 512.0, "{at} {fall}");
        stairs(&mut s, 10);
        assert!(drop_behind(&Map::new(&s), leaf).is_none(), "the stairs start at the door");
    }
}
