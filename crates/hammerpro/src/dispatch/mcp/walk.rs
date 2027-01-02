//! Where a player can go: the box of the player is moved over the map from the spawns, step by step, as the engine
//! moves it. Tells the steps that are too high, the pits without a way out, the spawns in an object, the doors that
//! open on a fall.

use std::cell::{LazyCell, OnceCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use glam::DVec3;
use hp_app::state::AppState;
use hp_editor::{IdBuildHasher, ObjRef, Owner, SolidNode};
use hp_geom::{Aabb, SweepHit, SweepHull};

use super::place_world::{entity_obj, is_water, model_shape, non_solid_class};
use super::spots::Spot;

const GRID: f64 = 16.0;
/// Half of the width of the player. A hair less, so that it slides along the walls.
const HALF: f64 = 15.95;
const STAND: f64 = 71.9;
const CROUCH: f64 = 35.9;
/// The highest step the engine climbs, and the highest edge a crouched jump reaches.
const STEP: f64 = 18.0;
const JUMP: f64 = 60.0;
/// The flattest normal a player stands on.
const FLOOR: f64 = 0.7;
const DEEP: f64 = 32_768.0;
/// A large map is left unfinished rather than waited for.
const TIME: Duration = Duration::from_secs(3);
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
const LIFTS: [&str; 7] =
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

struct Map<'a> {
    /// The brushes that stop a player.
    walls: HashSet<u32, IdBuildHasher>,
    /// What stops a player: these brushes, the triangles of the displacements and of the collision of the props.
    obstacles: Vec<Obstacle<'a>>,
    /// The ones of each block, and those too large to be put in every block they fill.
    near: HashMap<Block, Vec<u32>, IdBuildHasher>,
    large: Vec<u32>,
    /// Water: who is there can swim up to the top.
    water: Vec<Aabb>,
    /// Ladders and lifts: who stands there can go up to the top, and get off on the way.
    up: Vec<Aabb>,
    /// Teleports, and what goes from one place to another: who stands there can go there.
    jumps: Vec<(Aabb, DVec3)>,
    /// Who stands there dies, and comes back at a spawn.
    deadly: Vec<Aabb>,
}

fn key(v: &hp_vmf::Entity, name: &str) -> Option<DVec3> {
    v.get(name).and_then(hp_vmf::parse_vec3).filter(|p| p.is_finite())
}

impl<'a> Map<'a> {
    fn new(state: &'a AppState) -> Self {
        let scene = state.doc.scene();
        let mut map = Map {
            walls: HashSet::default(),
            obstacles: Vec::new(),
            near: HashMap::default(),
            large: Vec::new(),
            water: Vec::new(),
            up: Vec::new(),
            jumps: Vec::new(),
            deadly: Vec::new(),
        };
        let mut boxes: HashMap<u32, Aabb> = HashMap::new();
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
                    map.walls.insert(*id);
                    map.add(ObjRef::Solid(*id), n.geom.aabb, Shape::Brush(n, OnceCell::new()));
                }
            }
            if water {
                map.water.push(n.bounds);
            } else if n.solid.sides.iter().any(|s| s.material.eq_ignore_ascii_case("tools/toolsinvisibleladder")) {
                map.up.push(aside(n.bounds, 32.0));
            }
            if let Owner::Entity(e) = n.owner {
                let b = boxes.entry(e).or_insert(Aabb::EMPTY);
                *b = b.union(&n.bounds);
            }
        }
        let named: HashMap<&str, &hp_vmf::Entity> =
            scene.entities().values().filter_map(|n| Some((n.entity.get("targetname")?, &n.entity))).collect();
        let fs = state.assets.fs().cloned();
        for (id, n) in scene.entities() {
            let (e, class) = (&n.entity, n.entity.classname.to_ascii_lowercase());
            if let Some(b) = boxes.get(id) {
                if LIFTS.contains(&class.as_str()) {
                    let (from, to) = stops(e, *b, &named);
                    let way = to.center() - from.center();
                    // A door is too thin to carry somebody.
                    if class.starts_with("func_door") && b.size().truncate().min_element() < HALF {
                        continue;
                    }
                    if way.z.abs() >= way.truncate().length() {
                        map.up.push(aside(from.union(&to), 48.0));
                    } else {
                        map.cross(from, to);
                        map.cross(to, from);
                    }
                } else if class == "trigger_hurt" {
                    map.deadly.push(*b);
                } else if class == "trigger_teleport" {
                    let to = e.get("target").and_then(|t| named.get(t)).and_then(|to| key(to, "origin"));
                    map.jumps.extend(to.map(|to| (b.expand(HALF), to)));
                }
            } else if class == "func_useableladder" {
                if let (Some(a), Some(b)) = (key(e, "point0"), key(e, "point1")) {
                    map.up.push(aside(Aabb::new(a, b), 48.0));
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
    fn cross(&mut self, from: Aabb, to: Aabb) {
        for side in DIRS {
            let out = to.center() + side * (to.size() / 2.0 + DVec3::splat(20.0));
            let levels = [to.min.z + 10.0, to.max.z + 2.0];
            self.jumps.extend(levels.map(|z| (aside(from, 48.0), out.with_z(z))));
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
        let (a, b) = (from + middle, to + middle);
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
        let t = hit.as_ref().map_or(1.0, |(_, h)| h.fraction);
        // Not quite against it, or the next move would start inside.
        let back = if hit.is_some() { 0.03 / from.distance(to).max(0.03) } else { 0.0 };
        (from + (to - from) * (t - back).max(0.0), hit)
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
enum Way {
    Walk,
    /// Only with a jump, over this object.
    Jump(Option<ObjRef>),
}

struct Node {
    at: DVec3,
    to: Vec<(u32, Way)>,
    /// A wall or an edge is near the node it was reached from: its ways count even between the places of the wide grid.
    fine: bool,
    /// It was left without its ways along the wide grid.
    partial: bool,
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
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

/// A place and how large it is.
#[derive(Debug)]
pub(super) struct Place {
    pub(super) at: DVec3,
    pub(super) area: f64,
    /// What stands in the way.
    pub(super) by: Option<ObjRef>,
}

#[derive(Debug, Default)]
pub(super) struct Walk {
    /// Spawns in an object, with the object.
    pub(super) blocked: Vec<(u32, DVec3, ObjRef)>,
    /// Stairs whose steps are too high: their first step.
    pub(super) stairs: Vec<Place>,
    /// Places one only enters with a jump, by another way than these stairs.
    pub(super) jump: Vec<Place>,
    /// Places one falls into and never leaves.
    pub(super) pits: Vec<Place>,
    /// Covered floors that no spawn leads to.
    pub(super) unreached: Vec<Place>,
    /// Doors with a fall behind them: the door, the place, the height.
    pub(super) drops: Vec<(u32, DVec3, f64)>,
    /// Why only the spawns and the doors were checked.
    pub(super) unfinished: Option<&'static str>,
}

/// The ground a place needs to be worth a word: about a small room, not the top of a table.
const ROOM: f64 = 160.0 * 160.0;
const PIT: f64 = 48.0 * 48.0;

pub(super) fn walk(state: &AppState, spots: &[Spot]) -> Walk {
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
    let Some((g, first)) = explore(&map, &starts) else {
        out.unfinished = Some(if starts.is_empty() { "no spawn is free" } else { "the map is too large" });
        return out;
    };
    let forward = |jump: bool| {
        g.reach(&first, |i| {
            let to = g.nodes[i as usize].to.iter();
            to.filter(|t| jump || t.1 == Way::Walk).map(|t| t.0).collect()
        })
    };
    let (walked, all) = (forward(false), forward(true));
    let from = g.sources();
    let home: Vec<u32> = (0..g.nodes.len() as u32)
        .filter(|i| {
            first.contains(i)
                || map.deadly.iter().any(|b| b.expand(HALF).contains_point(g.nodes[*i as usize].at + DVec3::Z))
        })
        .collect();
    let back = g.reach(&home, |i| from[i as usize].clone());
    let place = |p: &[u32], by: Option<ObjRef>, at: Option<DVec3>| Place {
        at: at.unwrap_or_else(|| g.nodes[p[p.len() / 2] as usize].at),
        area: g.area(p),
        by,
    };
    let set = |keep: &dyn Fn(usize) -> bool| (0..g.nodes.len()).map(keep).collect::<Vec<bool>>();
    for p in g.pieces(&from, &set(&|i| all[i] && !back[i])) {
        out.pits.push(place(&p, None, None));
    }
    let around = |s: &Spot| {
        let aside = |x: i32, y: i32| s.floor + DVec3::new(f64::from(x) * GRID, f64::from(y) * GRID, 0.0);
        (-2..=2).flat_map(|x| (-2..=2).map(move |y| (x, y))).find_map(|(x, y)| g.find(aside(x, y), 24.0))
    };
    let mut covered: HashSet<u32> = HashSet::new();
    for s in spots.iter().filter(|s| !s.sky && !s.terrain) {
        match around(s) {
            Some(i) => drop(covered.insert(i)),
            None => out.unreached.push(Place { at: s.floor, area: s.area, by: None }),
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
    for (list, least) in [(&mut out.pits, PIT), (&mut out.jump, ROOM), (&mut out.unreached, 0.0)] {
        list.retain(|p| p.area >= least);
        list.sort_by(|a, b| b.area.total_cmp(&a.area));
    }
    out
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
                && map.walls.contains(id)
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
                out.push(Place { at: first, area: 0.0, by: Some(by) });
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
    let held = map.up.iter().chain(&map.water).any(|b| b.contains_point(low + DVec3::Z * 8.0));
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
        let highest = |list: &[Aabb]| {
            let here = list.iter().filter(|b| b.expand(1.0).contains_point(body));
            here.map(|b| b.max.z - at.z + 1.0).fold(0.0, f64::max)
        };
        let (swim, ride) = (highest(&map.water), highest(&map.up));
        let lift = swim.max(ride);
        let high = LazyCell::new(|| top(JUMP, CROUCH).0);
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
            Err((o, h)) => map.walls.contains(&o.id()) && matches!(o, ObjRef::Solid(_)) && h.normal.z < FLOOR,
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
            // One step, or a fall.
            let mut close = if odd(dir) { first } else { map.step(low, dir * GRID, tall) };
            if tall > CROUCH && !matches!(close, Ok(Some(_))) {
                close = map.step(*bent, dir * GRID, CROUCH).or(close);
            }
            if let Ok(Some(p)) = close {
                to.extend(node(&mut g, p).map(|n| (n, Way::Walk)));
            }
            if lift > 0.0 {
                for top in carried.iter() {
                    let p = map.step(*top, dir * GRID * 2.0, CROUCH).ok().flatten();
                    let p = p.filter(|p| p.z > at.z + STEP).and_then(|p| node(&mut g, p));
                    to.extend(p.map(|n| (n, Way::Walk)));
                }
            } else if !level
                && !matches!(close, Ok(Some(_)))
                && let Ok(Some(p)) = map.step(*high, dir * GRID, CROUCH)
                && p.z > at.z
            {
                let way = Way::Jump(first.err().or(close.err()).map(|(o, _)| o));
                to.extend(node(&mut g, p).map(|n| (n, way)));
            }
        }
        for (b, there) in &map.jumps {
            if b.contains_point(body) {
                to.extend(enter(&mut g, *there + DVec3::Z).map(|n| (n, Way::Walk)));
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
        let w = walk(s, &super::super::spots::walkable(s, None, 300));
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
        let to =
            |p: DVec3| map.jumps.iter().filter(|(from, _)| from.contains_point(p)).map(|j| j.1).collect::<Vec<_>>();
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
