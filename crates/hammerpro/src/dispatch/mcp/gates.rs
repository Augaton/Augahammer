//! Doors that only a button, a trigger or an event opens, and lifts that something calls: whether a player gets past
//! them, and back. A door that opens with the use key or by touching it stops nobody and is not one of them.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use glam::DVec3;
use hp_app::state::AppState;
use hp_geom::{Aabb, Ray};
use hp_vmf::Entity;

use super::walk::{CROUCH, Graph, HALF, LIFTS, Map, STAND, TIME, Way, platform};

/// How far the use key reaches from the eyes, and how high the eyes are.
const REACH: f64 = 82.0;
const EYES: f64 = 64.0;

const DOORS: [&str; 4] = ["func_door", "func_door_rotating", "prop_door_rotating", "func_movelinear"];
/// What only passes on what it is told.
const LOGIC: [&str; 9] = [
    "logic_relay",
    "logic_branch",
    "logic_branch_listener",
    "logic_case",
    "logic_compare",
    "logic_multicompare",
    "math_counter",
    "math_remap",
    "multi_manager",
];

/// Flags of the doors.
const USE: u32 = 256;
const TOUCH: u32 = 1024;
const LOCKED: u32 = 2048;
const IGNORES_USE: u32 = 32_768;

/// What a player uses or touches to open a door or to call a lift.
struct Opener {
    id: u32,
    bounds: Aabb,
    touch: bool,
    /// On the lift itself: gone when the lift is.
    aboard: bool,
}

pub(super) struct Gate {
    pub(super) id: u32,
    /// The middle of the closed leaf. None: a lift.
    leaf: Option<Aabb>,
    /// It does not close by itself.
    stays: bool,
    by: Vec<Opener>,
}

impl Gate {
    pub(super) fn is_lift(&self) -> bool {
        self.leaf.is_none()
    }

    pub(super) fn openers(&self) -> impl Iterator<Item = u32> {
        self.by.iter().map(|o| o.id)
    }
}

fn flags(e: &Entity) -> u32 {
    e.get("spawnflags").and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

fn number(e: &Entity, key: &str) -> Option<f64> {
    e.get(key).and_then(|v| v.trim().parse().ok())
}

/// Whether the player opens it with the use key or by touching it.
fn by_hand(class: &str, e: &Entity) -> bool {
    let f = flags(e);
    match class {
        "prop_door_rotating" => f & (LOCKED | IGNORES_USE) == 0,
        "func_door" | "func_door_rotating" => f & LOCKED == 0 && f & (USE | TOUCH) != 0,
        _ => false,
    }
}

/// Whether this input opens the door, or lets the player open it.
fn opens(class: &str, e: &Entity, input: &str) -> bool {
    match input {
        "open" | "toggle" | "use" | "openawayfrom" | "setposition" => true,
        "unlock" => class == "prop_door_rotating" || flags(e) & (USE | TOUCH) != 0,
        _ => false,
    }
}

/// What tells what in the map.
struct Wires<'a> {
    state: &'a AppState,
    named: HashMap<String, Vec<u32>>,
    /// The inputs of each entity, and who sends them.
    into: HashMap<u32, Vec<(u32, String)>>,
}

impl<'a> Wires<'a> {
    fn new(state: &'a AppState) -> Self {
        let mut wires = Self { state, named: HashMap::new(), into: HashMap::new() };
        let all = state.doc.scene().entities();
        for (id, n) in all {
            if let Some(name) = n.entity.get("targetname").filter(|n| !n.is_empty()) {
                wires.named.entry(name.to_ascii_lowercase()).or_default().push(*id);
            }
        }
        for (id, n) in all {
            for c in &n.entity.connections {
                let target = c.target.trim().to_ascii_lowercase();
                let to: Vec<u32> = if target == "!self" {
                    vec![*id]
                } else if let Some(ids) = wires.named.get(&target) {
                    ids.clone()
                } else {
                    // A pattern, or the name of a class.
                    all.iter()
                        .filter(|(_, n)| {
                            let name = n.entity.get("targetname").filter(|_| target.contains('*'));
                            hp_editor::glob_match(&target, name.unwrap_or(&n.entity.classname))
                        })
                        .map(|(id, _)| *id)
                        .collect()
                };
                for t in to {
                    wires.into.entry(t).or_default().push((*id, c.input.trim().to_ascii_lowercase()));
                }
            }
        }
        wires
    }

    fn entity(&self, id: u32) -> Option<(&'a Entity, String)> {
        let e = &self.state.doc.scene().entity(id)?.entity;
        Some((e, e.classname.to_ascii_lowercase()))
    }

    /// What the player uses or touches so that `id` gets one of these inputs. None: the game does it alone, or
    /// something that is not known here (a script, a character, a timer).
    fn openers(&self, id: u32, lift: bool, wanted: &dyn Fn(&str) -> bool, seen: &mut HashSet<u32>) -> Option<Vec<u32>> {
        let mut out = Vec::new();
        for (from, input) in self.into.get(&id).into_iter().flatten() {
            if !wanted(input) || !seen.insert(*from) {
                continue;
            }
            let (e, class) = self.entity(*from)?;
            // Clients, or everything.
            let touched = class.starts_with("trigger_") && flags(e) & (1 | 64) != 0;
            if class.ends_with("button") || touched || by_hand(&class, e) {
                out.push(*from);
            } else if DOORS.contains(&class.as_str()) {
                out.extend(self.openers(*from, lift, &|i| opens(&class, e, i), seen)?);
            } else if LOGIC.contains(&class.as_str()) && self.into.contains_key(from) {
                let told = |i: &str| {
                    let quiet = ["enable", "disable", "cancelpending", "enablerefire", "kill"];
                    !quiet.contains(&i) && !(i == "toggle" && class == "logic_relay")
                };
                out.extend(self.openers(*from, lift, &told, seen)?);
            } else if class != "logic_auto" || !lift {
                return None;
            }
        }
        Some(out)
    }

    /// Whether `id` goes along with the entity of this name.
    fn aboard(&self, mut id: u32, lift: &str) -> bool {
        for _ in 0..4 {
            let Some(parent) = self.entity(id).and_then(|(e, _)| e.get("parentname")) else { return false };
            if parent.eq_ignore_ascii_case(lift) {
                return true;
            }
            let Some(next) = self.named.get(&parent.to_ascii_lowercase()).and_then(|l| l.first()) else {
                return false;
            };
            id = *next;
        }
        false
    }
}

/// The doors that do not open by hand, and the lifts that something calls.
fn find(state: &AppState, map: &Map<'_>) -> Vec<Gate> {
    let wires = Wires::new(state);
    let bounds = |id: u32, e: &Entity| map.boxes.get(&id).copied().or_else(|| state.entity_bounds(e));
    let mut out = Vec::new();
    for (id, n) in state.doc.scene().entities() {
        let (e, class) = (&n.entity, n.entity.classname.to_ascii_lowercase());
        let door = DOORS.contains(&class.as_str());
        let lift = LIFTS.contains(&class.as_str()) && class != "func_ladder" && class != "func_plat";
        let Some(b) = bounds(*id, e).filter(|_| door || lift) else { continue };
        let lift = lift && platform(&class, b);
        let f = flags(e);
        let through = match class.as_str() {
            "func_movelinear" => f & 8 != 0 || number(e, "startposition").is_some_and(|p| p > 0.0),
            "prop_door_rotating" => f & 1 != 0 || number(e, "spawnpos").is_some_and(|p| p != 0.0),
            _ => f & (1 | 4 | 8) != 0 || number(e, "spawnpos").is_some_and(|p| p != 0.0),
        };
        if !lift && (through || by_hand(&class, e)) {
            continue;
        }
        let moves = |i: &str| !["stop", "lock", "kill", "setspeedreal"].contains(&i);
        let wanted = |i: &str| if lift { moves(i) } else { opens(&class, e, i) };
        let Some(by) = wires.openers(*id, lift, &wanted, &mut HashSet::new()) else { continue };
        // A train that nothing starts is moved by something that is not known here.
        if lift && by.is_empty() && class.contains("train") {
            continue;
        }
        let name = e.get("targetname").filter(|n| !n.is_empty());
        let mut by: Vec<Opener> = by
            .into_iter()
            .filter_map(|o| {
                let (e, class) = wires.entity(o)?;
                let aboard = lift && name.is_some_and(|n| wires.aboard(o, n));
                Some(Opener { id: o, bounds: bounds(o, e)?, touch: class.starts_with("trigger_"), aboard })
            })
            .collect();
        if lift && by_hand(&class, e) {
            by.push(Opener { id: *id, bounds: b.expand(2.0), touch: f & TOUCH != 0, aboard: true });
        }
        let stays = match class.as_str() {
            "prop_door_rotating" => number(e, "returndelay").is_none_or(|w| w < 0.0),
            "func_movelinear" => true,
            _ => f & 32 != 0 || number(e, "wait").is_some_and(|w| w < 0.0),
        };
        // The handles of a door stand out of it: only its middle counts.
        let leaf = (!lift).then(|| {
            let size = b.size();
            let thin = (0..3).min_by(|a, c| size[*a].total_cmp(&size[*c])).unwrap_or(0);
            let mut l = b.expand(-1.0);
            (l.min[thin], l.max[thin]) = (b.center()[thin] - 1.0, b.center()[thin] + 1.0);
            l
        });
        out.push(Gate { id: *id, leaf, stays: stays && !lift, by });
    }
    out.sort_by_key(|g| g.id);
    out
}

/// Whether who goes from `a` to `b` goes through this leaf: up, across, down. Who stands in the doorway keeps it open.
fn crosses(leaf: &Aabb, a: DVec3, b: DVec3) -> bool {
    let z = a.z.max(b.z);
    let body = |p: DVec3| Aabb::new(p - DVec3::new(HALF, HALF, 0.0), p + DVec3::new(HALF, HALF, CROUCH));
    let (up, over) = (a.with_z(z), b.with_z(z));
    !body(a).intersects(leaf)
        && [(a, up), (up, over), (over, b)].iter().any(|(p, q)| body(*p).union(&body(*q)).intersects(leaf))
}

/// A part of the map that doors or lifts close.
pub(super) struct Behind {
    pub(super) nodes: Vec<u32>,
    /// Their places in `Gates::list`.
    pub(super) gates: Vec<usize>,
}

pub(super) struct Gates {
    pub(super) list: Vec<Gate>,
    /// The ways that go through gates.
    ways: HashMap<(u32, u32), Vec<usize>>,
    /// The gates that open from a place, and whether what opens them is aboard.
    from: HashMap<u32, Vec<(usize, bool)>>,
}

struct Reached {
    seen: Vec<bool>,
    list: Vec<u32>,
    /// It led to one of the places asked for.
    home: bool,
    /// The ways left at each gate that stayed closed.
    waiting: Vec<Vec<(u32, u32)>>,
}

impl Gates {
    pub(super) fn new(state: &AppState, map: &Map<'_>, g: &Graph) -> Self {
        let list = find(state, map);
        let mut out = Gates { list, ways: HashMap::new(), from: HashMap::new() };
        let leaves: Vec<Aabb> = out.list.iter().filter_map(|g| g.leaf).collect();
        let sees = |eye: DVec3, o: &Opener| {
            let to = eye.clamp(o.bounds.min, o.bounds.max);
            let way = to - eye;
            let closed = |l: &Aabb| l.ray_intersect(&Ray { origin: eye, dir: way }).is_some_and(|t| t < 1.0);
            way.length() <= REACH && map.sees(eye, to) && !leaves.iter().any(closed)
        };
        for (k, gate) in out.list.iter().enumerate() {
            if let Some(leaf) = &gate.leaf {
                let around = leaf.expand(STAND + 32.0);
                for (i, n) in g.nodes.iter().enumerate().filter(|(_, n)| around.contains_point(n.at)) {
                    for (t, _) in &n.to {
                        let to = g.nodes[*t as usize].at;
                        // Who is carried or sent far away goes through no door.
                        if to.truncate().distance(n.at.truncate()) < 64.0 && crosses(leaf, n.at, to) {
                            out.ways.entry((i as u32, *t)).or_default().push(k);
                        }
                    }
                }
            }
            for o in &gate.by {
                let around = o.bounds.expand(REACH + EYES);
                for (i, n) in g.nodes.iter().enumerate().filter(|(_, n)| around.contains_point(n.at)) {
                    let body = Aabb::new(n.at - DVec3::new(HALF, HALF, 0.0), n.at + DVec3::new(HALF, HALF, STAND));
                    let used = if o.touch { body.intersects(&o.bounds) } else { sees(n.at + DVec3::Z * EYES, o) };
                    if used {
                        out.from.entry(i as u32).or_default().push((k, o.aboard));
                    }
                }
            }
        }
        let lifts: HashMap<u32, usize> =
            out.list.iter().enumerate().filter(|(_, g)| g.is_lift()).map(|(k, g)| (g.id, k)).collect();
        for (i, n) in g.nodes.iter().enumerate() {
            for (t, way) in &n.to {
                if let Way::Ride(lift) = way
                    && let Some(k) = lifts.get(lift)
                {
                    out.ways.entry((i as u32, *t)).or_default().push(*k);
                }
            }
        }
        out
    }

    /// Whether nothing has to be opened on this way by who already went past.
    pub(super) fn free(&self, a: u32, b: u32) -> bool {
        self.ways.get(&(a, b)).is_none_or(|l| l.iter().all(|k| self.list[*k].stays))
    }

    /// Every place one gets to, opening on the way what opens from there. `back`: what stays open is open, and what
    /// is aboard a lift left with it. Ends at the first place of `home`.
    fn reach(&self, g: &Graph, from: &[u32], back: bool, home: &[bool]) -> Reached {
        let mut open: Vec<bool> = self.list.iter().map(|g| back && g.stays).collect();
        let mut out = Reached {
            seen: vec![false; g.nodes.len()],
            list: Vec::new(),
            home: false,
            waiting: vec![Vec::new(); self.list.len()],
        };
        let mut todo = from.to_vec();
        while let Some(i) = todo.pop() {
            if std::mem::replace(&mut out.seen[i as usize], true) {
                continue;
            }
            out.list.push(i);
            if home.get(i as usize) == Some(&true) {
                out.home = true;
                break;
            }
            let mut ways: Vec<(u32, u32)> = g.nodes[i as usize].to.iter().map(|t| (i, t.0)).collect();
            for (k, aboard) in self.from.get(&i).into_iter().flatten() {
                if !(back && *aboard) && !std::mem::replace(&mut open[*k], true) {
                    ways.append(&mut out.waiting[*k]);
                }
            }
            for way in ways {
                match self.ways.get(&way).and_then(|l| l.iter().find(|k| !open[**k])) {
                    Some(k) => out.waiting[*k].push(way),
                    None => todo.push(way.1),
                }
            }
        }
        out
    }

    /// The places the spawns lead to, and the parts of the map that stay closed.
    pub(super) fn enter(&self, g: &Graph, first: &[u32]) -> (Vec<bool>, Vec<Behind>) {
        let r = self.reach(g, first, false, &[]);
        let mut out: Vec<Behind> = Vec::new();
        let mut left: Vec<bool> = r.seen.iter().map(|s| !s).collect();
        for (k, ways) in r.waiting.iter().enumerate() {
            let mut todo: Vec<u32> = ways.iter().map(|w| w.1).collect();
            let mut nodes = Vec::new();
            while let Some(i) = todo.pop() {
                if std::mem::replace(&mut left[i as usize], false) {
                    nodes.push(i);
                    todo.extend(g.nodes[i as usize].to.iter().map(|t| t.0));
                }
            }
            if !nodes.is_empty() {
                out.push(Behind { nodes, gates: vec![k] });
            }
        }
        (r.seen, out)
    }

    /// The places among `of` where one is locked in: nothing there opens the way to `home`.
    pub(super) fn locked(&self, g: &Graph, from: &[Vec<u32>], of: &[bool], home: &[bool]) -> Vec<Behind> {
        let since = Instant::now();
        let mut left = of.to_vec();
        let mut out: Vec<Behind> = Vec::new();
        for i in 0..g.nodes.len() as u32 {
            if !left[i as usize] {
                continue;
            }
            if since.elapsed() > TIME / 3 {
                break;
            }
            let r = self.reach(g, &[i], true, home);
            if r.home {
                // So does every place that leads here.
                let mut todo = vec![i];
                while let Some(i) = todo.pop() {
                    if std::mem::replace(&mut left[i as usize], false) {
                        todo.extend(from[i as usize].iter().filter(|s| self.free(**s, i)));
                    }
                }
                continue;
            }
            let gates: Vec<usize> = (0..self.list.len()).filter(|k| !r.waiting[*k].is_empty()).collect();
            let nodes: Vec<u32> =
                r.list.into_iter().filter(|i| std::mem::replace(&mut left[*i as usize], false)).collect();
            match out.iter_mut().find(|b| b.gates == gates) {
                Some(b) => b.nodes.extend(nodes),
                None => out.push(Behind { nodes, gates }),
            }
        }
        out
    }
}
