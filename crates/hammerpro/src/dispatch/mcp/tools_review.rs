use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{DVec3, Vec3A};
use hp_app::AppState;
use hp_app::foliage::is_tool_material;
use hp_app::runtime::helpers::class_keys::lasting_prop_class;
use hp_editor::optimize::lights::{lamp_model, light_material_by_name, only_glows};
use hp_editor::{FaceRef, ObjRef, Owner, Severity};
use hp_geom::Aabb;
use hp_light::lights::{LightSet, collect};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::place_world::non_solid_class;
use super::semantic::*;
use super::spots::{self, PLAYER, Spot, is_sky};
use super::tools::{Args, R, v3};
use super::walk;
use crate::dispatch::health::optimize as engine;

const PLACES: usize = 300;
const RAYS: usize = 24;
/// Direct light on the floor under which a place looks black, on the 0 to 255 scale of the lightmaps.
const DARK: f64 = 4.0;
/// Twice full white: brighter lightmaps are cut there without HDR.
const BURNT: f64 = 510.0;
/// How far a glowing face lights the floor, which is not measured: no place is called dark up to there.
const GLOW_REACH: f64 = 384.0;
const EMPTY: f64 = 256.0;
const BARE: f64 = 384.0;
const SLOT: f64 = 64.0;
const SHOWN: usize = 8;

domain! { "seeing";
    review_map: Read, "Review the map",
        "Reads the map like an experienced mapper: problems and leaks, stuck spawns, steps too high, pits without a way back, nodraw or dev textures in sight, stretched \
        textures, dark, burnt or evenly lit places, lights without a lamp, bare walls, empty floors, low ceilings, \
        narrow gaps, one material everywhere, copies turned the same way, missing sun, fog, sounds, cubemaps; with \
        the places, the ids and what to do. After each stage: do what fix says, choose in improve what serves the \
        map, then look_around at the points given.",
        {
            "region": region("Only review this box (one room)."),
            "limit": integer("Most rows per list (default 20).", 1, 100),
            "ignore": strings("Codes to leave out.", 50),
            "ignore_ids": ids("Objects that are right as they are."),
        }, [];
}

struct Row {
    code: String,
    weight: f64,
    what: String,
    todo: String,
    at: Vec<DVec3>,
    entities: Vec<u32>,
    solids: Vec<u32>,
}

#[derive(Default)]
struct Rows {
    fix: Vec<Row>,
    improve: Vec<Row>,
}

fn row(code: &str, weight: f64, what: String, todo: &str) -> Row {
    let (code, todo) = (code.to_owned(), todo.to_owned());
    Row { code, weight, what, todo, at: Vec::new(), entities: Vec::new(), solids: Vec::new() }
}

impl Row {
    fn at(mut self, at: impl IntoIterator<Item = DVec3>) -> Self {
        self.at = at.into_iter().take(4).collect();
        self
    }

    fn objects(mut self, refs: impl IntoIterator<Item = ObjRef>) -> Self {
        for r in refs {
            let list = if matches!(r, ObjRef::Solid(_)) { &mut self.solids } else { &mut self.entities };
            if list.len() < SHOWN && !list.contains(&r.id()) {
                list.push(r.id());
            }
        }
        self
    }

    fn json(&self) -> Value {
        let at: Vec<Value> = self.at.iter().map(|p| v3(p.round())).collect();
        json!({ "code": self.code, "what": self.what, "do": self.todo, "at": at, "entity_ids": self.entities, "solid_ids": self.solids })
    }
}

/// What the eyes of the player meet, from every place, in every direction.
#[derive(Default)]
struct Seen {
    rays: usize,
    faces: HashMap<FaceRef, Face>,
    far: f64,
    /// Materials whose texture does not follow the faces: none of them is stretched.
    seamless: HashSet<String>,
}

struct Face {
    hits: usize,
    from: DVec3,
    material: String,
    normal: DVec3,
    /// Natural ground or rock: one material over all of it is what one expects.
    terrain: bool,
}

fn directions(n: usize) -> impl Iterator<Item = DVec3> {
    // The golden spiral: evenly spread over the sphere.
    let turn = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..n).map(move |i| {
        let z = 1.0 - (i as f64 + 0.5) * 2.0 / n as f64;
        let (s, c) = (i as f64 * turn).sin_cos();
        let r = (1.0 - z * z).sqrt();
        DVec3::new(c * r, s * r, z)
    })
}

fn look(state: &AppState, places: &[Spot]) -> Seen {
    let mut seen = Seen::default();
    for (i, s) in places.iter().enumerate() {
        let eye = s.eye();
        let turn = glam::DQuat::from_rotation_z(i as f64);
        for d in directions(RAYS) {
            let Some(h) = spots::hit(state, eye, turn * d, 65_536.0) else { continue };
            let (ObjRef::Solid(solid), Some(side), Some(material)) = (h.obj, h.face, spots::material_at(state, &h))
            else {
                continue;
            };
            seen.rays += 1;
            seen.far = seen.far.max(h.t);
            let (face, normal) = (FaceRef::new(solid, side), h.normal);
            seen.faces.entry(face).and_modify(|f| f.hits += 1).or_insert_with(|| Face {
                hits: 1,
                from: eye,
                material: material.trim().to_ascii_lowercase(),
                normal,
                terrain: state.doc.face_side(face).is_some_and(|s| s.disp.is_some()),
            });
        }
    }
    seen
}

impl Seen {
    fn share(&self, keep: impl Fn(&Face) -> bool) -> f64 {
        let n: usize = self.faces.values().filter(|f| keep(f)).map(|f| f.hits).sum();
        n as f64 * 100.0 / self.rays.max(1) as f64
    }

    /// The faces kept, the most seen first.
    fn sorted(&self, keep: impl Fn(&Face) -> bool) -> Vec<(FaceRef, &Face)> {
        let mut v: Vec<_> = self.faces.iter().filter(|(_, f)| keep(f)).map(|(r, f)| (*r, f)).collect();
        v.sort_by_key(|(r, f)| (std::cmp::Reverse(f.hits), r.solid, r.side));
        v
    }
}

fn places(faces: &[(FaceRef, &Face)]) -> Vec<DVec3> {
    apart(faces.iter().map(|(_, f)| f.from), 256.0, 3)
}

/// The first points of a list that are far from each other.
fn apart(points: impl IntoIterator<Item = DVec3>, distance: f64, max: usize) -> Vec<DVec3> {
    let mut out: Vec<DVec3> = Vec::new();
    for p in points {
        if out.len() < max && out.iter().all(|o| o.distance(p) >= distance) {
            out.push(p);
        }
    }
    out
}

fn solids_of(faces: &[(FaceRef, &Face)]) -> Vec<ObjRef> {
    faces.iter().map(|(r, _)| ObjRef::Solid(r.solid)).collect()
}

fn percent(part: f64, all: f64) -> f64 {
    if all > 0.0 { (part * 100.0 / all).round() } else { 0.0 }
}

fn median(sorted: &[f64], at: f64) -> f64 {
    sorted.get(((sorted.len().max(1) - 1) as f64 * at).round() as usize).copied().unwrap_or(0.0)
}

/// Made for tests. The screens, water and glass that Half-Life 2 keeps in the same folder are not.
fn is_dev(m: &str) -> bool {
    const REAL: [&str; 6] = ["monitor", "screen", "water", "glass", "overlay", "sprite"];
    (m.starts_with("dev/") || m.starts_with("debug/") || m.starts_with("hammerpro/"))
        && !REAL.iter().any(|w| m.contains(w))
}

/// World units one texel covers along each texture axis, measured on the face itself.
fn texel_size(side: &hp_vmf::Side, normal: DVec3) -> [f64; 2] {
    [&side.uaxis, &side.vaxis].map(|a| {
        let on_face = a.axis - normal * a.axis.dot(normal);
        a.scale.abs() / on_face.length().max(1e-3)
    })
}

fn textures(state: &AppState, seen: &Seen, out: &mut Rows) {
    let nodraw = seen.sorted(|f| f.material.starts_with("tools/toolsnodraw"));
    if !nodraw.is_empty() {
        let what =
            format!("{} faces with nodraw are seen from inside: holes or smeared views in the game", nodraw.len());
        let r = row("nodraw_seen", 90.0, what, "apply_material on these solids, only to the faces one sees");
        out.fix.push(r.at(places(&nodraw)).objects(solids_of(&nodraw)));
    }
    let dev = seen.sorted(|f| is_dev(&f.material));
    let share = seen.share(|f| is_dev(&f.material));
    if !dev.is_empty() {
        let share_text = if share < 1.0 { "less than 1".to_owned() } else { format!("{share:.0}") };
        let what = format!("{share_text}% of what a player sees has a dev texture");
        let r = row(
            "dev_textures",
            50.0 + share / 4.0,
            what,
            "browse_assets to choose, replace_materials to change them all at once",
        );
        out.fix.push(r.at(places(&dev)).objects(solids_of(&dev)));
    }
    let bad = |r: &FaceRef, f: &Face| -> Option<f64> {
        if is_tool_material(&f.material) || seen.seamless.contains(&f.material) {
            return None;
        }
        let [u, v] = texel_size(state.doc.face_side(*r)?, f.normal);
        let ratio = u.max(v) / u.min(v).max(1e-6);
        (ratio > 2.0 || u.max(v) >= 1.0).then_some(ratio)
    };
    let mut stretched: Vec<(FaceRef, &Face)> = seen.sorted(|_| true);
    stretched.retain(|(r, f)| bad(r, f).is_some());
    if !stretched.is_empty() {
        let what = format!("{} faces show a stretched or blurred texture (0.25 is the usual scale)", stretched.len());
        let r = row(
            "stretched_textures",
            60.0,
            what,
            "set_face_texture with scale 0.25 and align face, or fit_texture for a picture",
        );
        out.fix.push(r.at(places(&stretched)).objects(solids_of(&stretched)));
    }
    for (code, name, keep) in [
        ("one_wall_material", "walls", (|n: DVec3| n.z.abs() < 0.7) as fn(DVec3) -> bool),
        ("one_floor_material", "floors", |n: DVec3| n.z >= 0.7),
    ] {
        let mut by: HashMap<&str, (usize, usize)> = HashMap::new();
        for f in seen.faces.values().filter(|f| keep(f.normal) && !f.terrain && !is_tool_material(&f.material)) {
            let e = by.entry(&f.material).or_default();
            (e.0, e.1) = (e.0 + f.hits, e.1 + 1);
        }
        let all: usize = by.values().map(|v| v.0).sum();
        let Some((m, (hits, faces))) = by.into_iter().max_by_key(|(m, v)| (v.0, std::cmp::Reverse(*m))) else {
            continue;
        };
        let share = percent(hits as f64, all as f64);
        if share >= 75.0 && faces >= 8 {
            let what = format!("{share:.0}% of the {name} one sees use {m}");
            let todo = "give each kind of room its own material of the same family, and break long surfaces with \
                 trims, columns, a lower band or overlays";
            out.improve.push(row(code, share / 2.0, what, todo));
        }
    }
}

/// Things that dress a room: props, details, overlays and the small brushes of the world.
fn things(state: &AppState, region: Option<Aabb>) -> Vec<Aabb> {
    let scene = state.doc.scene();
    let solids = scene.solids().iter().filter_map(|(_, n)| {
        let small = n.bounds.size().truncate().max_element() <= 256.0;
        let kept = match n.owner {
            Owner::World => small,
            Owner::Entity(e) => scene.entity(e).is_some_and(|e| !non_solid_class(&e.entity.classname)),
        };
        kept.then_some(n.bounds)
    });
    let entities = scene.entities().iter().filter_map(|(_, n)| {
        let class = n.entity.classname.to_ascii_lowercase();
        if class.starts_with("prop_") {
            return state.assets.entity_bounds(&n.entity);
        }
        let flat = class.starts_with("info_overlay") || class == "infodecal" || class == "func_instance";
        flat.then(|| n.entity.origin().map(|o| Aabb::new(o - DVec3::splat(32.0), o + DVec3::splat(32.0)))).flatten()
    });
    let near = |b: &Aabb| !b.is_empty() && region.is_none_or(|r| r.expand(EMPTY).intersects(b));
    solids.chain(entities).filter(near).collect()
}

/// Longest part of a wall with nothing on it or in front of it, with its middle.
fn bare_run(outline: &[DVec3], normal: DVec3, things: &[Aabb]) -> Option<(f64, DVec3)> {
    let along = DVec3::Z.cross(normal).try_normalize()?;
    let b = Aabb::from_points(outline.iter().copied());
    let on = |f: fn(f64, f64) -> f64, start: f64| outline.iter().map(|p| p.dot(along)).fold(start, f);
    let (from, to) = (on(f64::min, f64::INFINITY), on(f64::max, f64::NEG_INFINITY));
    if to - from < BARE || b.size().z < 96.0 {
        return None;
    }
    let base = outline[0] - along * outline[0].dot(along);
    let near = b.expand(SLOT);
    let close: Vec<&Aabb> = things.iter().filter(|t| t.size().z > 24.0 && t.intersects(&near)).collect();
    let n = ((to - from) / SLOT) as usize;
    let width = (to - from) / n as f64;
    let (mut best, mut run) = ((0, 0), 0);
    for i in 0..n {
        let a = base + along * (from + width * i as f64) + normal;
        let mut slot = Aabb::from_points([a, a + along * width, a + normal * SLOT]);
        (slot.min.z, slot.max.z) = (b.min.z, b.max.z);
        run = if close.iter().any(|t| t.intersects(&slot)) { 0 } else { run + 1 };
        if run > best.0 {
            best = (run, i + 1);
        }
    }
    let middle = base + along * (from + width * (best.1 as f64 - best.0 as f64 / 2.0));
    let length = width * best.0 as f64;
    (length >= BARE).then(|| (length, middle.truncate().extend((b.min.z + b.max.z) / 2.0)))
}

/// Whether a player does not pass between two surfaces that face each other. The corner of a room is no gap.
fn squeezed(state: &AppState, floor: DVec3) -> bool {
    let p = floor + DVec3::Z * (PLAYER / 2.0);
    (0..4).any(|i| {
        let (y, x) = (f64::from(i) * std::f64::consts::FRAC_PI_4).sin_cos();
        let free = |d: DVec3| spots::hit(state, p, d, 34.0);
        let d = DVec3::new(x, y, 0.0);
        free(d).zip(free(-d)).is_some_and(|(a, b)| a.t + b.t < 32.5 && a.normal.dot(b.normal) < -0.7)
    })
}

fn space(state: &AppState, places: &[Spot], seen: &Seen, region: Option<Aabb>, out: &mut Rows) -> f64 {
    let things = things(state, region);
    let away = |s: &Spot| {
        let p = s.floor + DVec3::Z * 16.0;
        let level = |t: &&Aabb| t.max.z > s.floor.z + 8.0 && t.min.z < s.floor.z + 160.0;
        things.iter().filter(level).map(|t| (p.clamp(t.min, t.max) - p).truncate().length()).fold(4096.0, f64::min)
    };
    // Hills and fields are empty by nature, and the outside has wider spaces than the rooms.
    let floors = || places.iter().filter(|s| !s.terrain);
    let far = |(d, s): &(f64, &Spot)| *d > if s.sky { EMPTY * 2.0 } else { EMPTY };
    let mut empty: Vec<(f64, &Spot)> = floors().map(|s| (away(s), s)).filter(far).collect();
    empty.sort_by(|a, b| b.0.total_cmp(&a.0));
    let share = percent(empty.iter().map(|(_, s)| s.area).sum(), floors().map(|s| s.area).sum());
    if share >= 25.0 {
        let what = format!(
            "{share:.0}% of the floor has no prop, detail or small brush within {EMPTY} units ({} outside)",
            EMPTY * 2.0
        );
        let todo = "make the room smaller, or give it a use: a group of props that tells what is done here, a change of \
             level, a floor border";
        let r = row("empty_floors", 20.0 + share / 2.0, what, todo);
        out.improve.push(r.at(apart(empty.iter().map(|(_, s)| s.eye()), EMPTY * 2.0, 4)));
    }
    let mut bare: Vec<(f64, DVec3, u32)> = Vec::new();
    for (r, f) in seen.sorted(|f| f.normal.z.abs() < 0.3 && !f.terrain && !is_tool_material(&f.material)) {
        let Some(n) = state.doc.scene().solid(r.solid) else { continue };
        let Some(g) = n.geom.faces.iter().find(|g| g.side_index == r.side) else { continue };
        if let Some((length, at)) = bare_run(&g.vertices, f.normal, &things) {
            bare.push((length, at + f.normal * 128.0, r.solid));
        }
    }
    bare.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
    if let Some((longest, ..)) = bare.first() {
        let what = format!("{} walls stay bare over {BARE} units or more (longest {longest:.0})", bare.len());
        let todo = "break them every 128 to 256 units: columns, pipes, windows, shelves, posters, a change of material";
        let r = row("bare_walls", 35.0, what, todo);
        let solids = bare.iter().map(|b| ObjRef::Solid(b.2));
        out.improve.push(r.at(apart(bare.iter().map(|b| b.1), 128.0, 4)).objects(solids));
    }
    let total: f64 = places.iter().map(|s| s.area).sum();
    let low: Vec<&Spot> = places.iter().filter(|s| s.height < 96.0).collect();
    let share = percent(low.iter().map(|s| s.area).sum(), total);
    // Less than that is the lintel of a door or the underside of a shelf.
    if share >= 1.0 {
        let what = format!("ceiling under 96 units over {share:.0}% of the floor: it feels like crawling");
        let r = row(
            "low_ceilings",
            40.0,
            what,
            "128 suits a normal room, 112 a corridor; keep less for ducts and hiding places",
        );
        out.improve.push(r.at(apart(low.iter().map(|s| s.eye()), 256.0, 4)));
    }
    let narrow: Vec<DVec3> = places.iter().filter(|s| squeezed(state, s.floor)).map(Spot::eye).collect();
    if !narrow.is_empty() {
        let todo = "a player is 32 wide: open to 48 or more, or close the gap";
        let what = format!("{} places between brushes are too narrow for the player", narrow.len());
        out.improve.push(row("narrow_gaps", 30.0, what, todo).at(apart(narrow, 128.0, 4)));
    }
    let one = |v: fn(&Spot) -> f64| places.iter().all(|s| (v(s) - v(&places[0])).abs() < 8.0);
    if total > 1024.0 * 1024.0 && one(|s| s.floor.z) && one(|s| s.height) {
        let what = "every floor is at the same level under the same ceiling height".to_owned();
        let todo = "raise or lower a part (steps of 8 to 16, ramps), and change the height of the ceilings with the importance of the rooms";
        out.improve.push(row("flat_space", 45.0, what, todo));
    }
    share
}

fn luminance(c: Vec3A) -> f64 {
    f64::from(c.dot(Vec3A::new(0.2126, 0.7152, 0.0722)))
}

/// Direct light on the floor, on the 0 to 255 scale of the lightmaps; the light that bounces is left out.
fn light_at(state: &AppState, set: &LightSet, s: &Spot) -> f64 {
    let p = s.floor + DVec3::Z * 2.0;
    let mut sum = Vec3A::ZERO;
    for l in &set.lights {
        let Some((c, dir, dist)) = l.incident(p.as_vec3a(), Vec3A::Z) else { continue };
        if c.max_element() > 0.2 && spots::hit(state, p, dir.as_dvec3(), f64::from(dist) - 4.0).is_none() {
            sum += c;
        }
    }
    if let Some(sun) = set.sky.sun.filter(|sun| sun.dir.z < 0.0) {
        let up = -sun.dir.as_dvec3();
        let out = spots::hit(state, p, up, 65_536.0)
            .is_none_or(|h| spots::material_at(state, &h).is_some_and(|m| is_sky(&m)));
        if out {
            sum += sun.intensity * -sun.dir.z;
        }
    }
    if s.sky {
        sum += set.sky.ambient * 0.7;
    }
    luminance(sum)
}

/// Red, green and blue of a light as they are typed, 1 for the strongest.
fn tint(e: &hp_vmf::Entity) -> Option<[f64; 3]> {
    let v: Vec<f64> = e.get("_light")?.split_ascii_whitespace().take(3).filter_map(|p| p.parse().ok()).collect();
    let top = v.iter().copied().fold(0.0, f64::max);
    (v.len() == 3 && top > 0.0).then(|| [v[0] / top, v[1] / top, v[2] / top])
}

fn lighting(state: &AppState, places: &[Spot], outdoor: bool, region: Option<Aabb>, out: &mut Rows) -> Value {
    let scene = state.doc.scene();
    let set = collect(scene.entities().iter().map(|(_, n)| &n.entity), 1.0);
    let inside = |e: &hp_vmf::Entity| region.is_none_or(|r| e.origin().is_some_and(|o| r.contains_point(o)));
    let lights: Vec<(u32, &hp_vmf::Entity)> = scene
        .entities()
        .iter()
        .map(|(id, n)| (*id, &n.entity))
        .filter(|(_, e)| matches!(e.classname.as_str(), "light" | "light_spot") && inside(e))
        .collect();
    let lights_up = |m: &str| light_material_by_name(m) && !only_glows(m);
    let glow: Vec<DVec3> = scene
        .solids()
        .iter()
        .flat_map(|(_, n)| n.geom.faces.iter().map(move |f| (f, &n.solid.sides)))
        .filter(|(f, sides)| sides.get(f.side_index).is_some_and(|s| lights_up(&s.material)))
        .map(|(f, _)| f.center())
        .collect();
    let glowing = !glow.is_empty();
    if set.lights.is_empty() && set.sky == Default::default() {
        if !glowing {
            let todo = "create_entity light near a lamp prop (light_ceiling models), light_environment for an open sky";
            out.fix.push(row(
                "no_light",
                95.0,
                "the map has no light: the game shows it flat, without shadows".to_owned(),
                todo,
            ));
        }
        return json!(null);
    }
    let forever: Vec<u32> = lights
        .iter()
        .filter(|(_, e)| {
            let zero = |k: &str| e.get(k).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0) <= 0.0;
            zero("_quadratic_attn") && zero("_linear_attn") && zero("_fifty_percent_distance")
        })
        .map(|(id, _)| *id)
        .collect();
    if !forever.is_empty() {
        let what = format!("{} lights never fade: they light the whole map at full strength", forever.len());
        let r = row("light_without_falloff", 92.0, what, "set_entity_keyvalues with _quadratic_attn 1");
        let at = forever.iter().filter_map(|id| scene.entity(*id)?.entity.origin()).collect::<Vec<_>>();
        out.fix.push(r.at(at).objects(forever.into_iter().map(ObjRef::Entity)));
    }
    let level = |s: &Spot| {
        let lit = glow.iter().any(|g| g.distance(s.eye()) < GLOW_REACH);
        light_at(state, &set, s).max(if lit { DARK } else { 0.0 })
    };
    let levels: Vec<(f64, &Spot)> = places.iter().map(|s| (level(s), s)).collect();
    let mut sorted: Vec<f64> = levels.iter().map(|l| l.0).collect();
    sorted.sort_by(f64::total_cmp);
    let area = |of: &dyn Fn(f64, &Spot) -> bool| levels.iter().filter(|l| of(l.0, l.1)).map(|l| l.1.area).sum::<f64>();
    let burnt = percent(area(&|l, _| l > BURNT), area(&|_, _| true));
    // The ground around a building is large and has the sun: with it, a black room would count for nothing.
    let [roofed, open] =
        [false, true].map(|sky| percent(area(&|l, s| s.sky == sky && l < DARK), area(&|_, s| s.sky == sky)));
    let (dark, place) = if roofed >= open { (roofed, "under a roof") } else { (open, "under the sky") };
    let spots_of = |f: &dyn Fn(f64) -> bool| apart(levels.iter().filter(|l| f(l.0)).map(|l| l.1.eye()), 384.0, 4);
    if dark >= 5.0 {
        let what = format!("{dark:.0}% of the floor {place} gets almost no direct light");
        let todo = "add a lamp with its light where a player must go, or a dim light (brightness 30 to 80) to keep the \
             shapes readable; leave black only what hides on purpose";
        let r = row("dark_places", 40.0 + dark / 2.0, what, todo).at(spots_of(&|l| l < DARK));
        if dark >= 40.0 { out.fix.push(r) } else { out.improve.push(r) }
    }
    if burnt >= 5.0 {
        let what = format!("{burnt:.0}% of the floor is burnt out: more than twice full white");
        let r = row(
            "burnt_places",
            55.0,
            what,
            "lower the brightness, or raise the lamp: the light falls with the square of the distance",
        );
        out.improve.push(r.at(spots_of(&|l| l > BURNT)));
    }
    let (low, high) = (median(&sorted, 0.1), median(&sorted, 0.9));
    if lights.len() >= 4 && !outdoor && dark < 5.0 && high < low.max(0.5) * 2.5 {
        let what = format!("the light is even everywhere ({low:.0} to {high:.0} on the floors): nothing draws the eye");
        let todo = "choose one or two places that matter, light them two to four times more, and dim the rest";
        out.improve.push(row("even_light", 50.0, what, todo));
    }
    let tints: Vec<[f64; 3]> = lights.iter().filter_map(|(_, e)| tint(e)).collect();
    let far = |a: &[f64; 3], b: &[f64; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f64::max);
    if tints.len() >= 4 && tints.iter().all(|t| far(t, &tints[0]) < 0.06) {
        let what = format!("the {} lights all have the same color", tints.len());
        let todo = "oppose two temperatures: warm lamps (255 216 160) where people live, cold ones (200 225 255) in technical places or from outside";
        out.improve.push(row("one_light_color", 38.0, what, todo));
    }
    let loud = tints.iter().filter(|t| t.iter().copied().fold(1.0, f64::min) < 0.3).count();
    if loud >= 3 && loud * 2 > tints.len() {
        let what = format!("{loud} of the {} lights have a saturated color: it hides the materials", tints.len());
        out.improve.push(row(
            "loud_colors",
            36.0,
            what,
            "keep the lamps close to white with a light tint, strong colors for one accent",
        ));
    }
    json!({
        "floor_light": { "darkest_tenth": low.round(), "middle": median(&sorted, 0.5).round(), "brightest_tenth": high.round() },
        "dark_percent": { "under_a_roof": roofed, "under_the_sky": open },
        "burnt_percent": burnt,
        "lights": lights.len(),
        "note": if glowing { "255 is full white; direct light only, glowing materials are not counted" } else { "255 is full white; direct light only" },
    })
}

/// The findings of the light audit, one row per kind.
fn lamps(state: &AppState, region: Option<Aabb>, wanted: &[u32], out: &mut Rows) {
    let audit = engine::light_audit(state);
    let mut by: BTreeMap<&str, Vec<&hp_editor::optimize::Finding>> = BTreeMap::new();
    for f in audit.findings.iter().filter(|f| !f.objects.iter().any(|o| wanted.contains(&o.id()))) {
        if region.is_none_or(|r| f.points.iter().any(|p| r.contains_point(*p))) {
            by.entry(f.code).or_default().push(f);
        }
    }
    for (code, list) in by {
        let first = list[0];
        let more = if list.len() > 1 { format!(" ({} more like this)", list.len() - 1) } else { String::new() };
        let todo = if list.iter().any(|f| f.fix.is_some()) { "audit_lights with fix true" } else { "see the message" };
        let r = row(code, 30.0 + first.score.min(200.0) / 5.0, format!("{}{more}", first.message), todo)
            .at(apart(list.iter().flat_map(|f| f.points.first().copied()), 1.0, 4))
            .objects(list.iter().flat_map(|f| f.objects.iter().copied()));
        if matches!(first.impact, hp_editor::optimize::Impact::Low) { out.improve.push(r) } else { out.fix.push(r) }
    }
}

fn problems(state: &mut AppState, region: Option<Aabb>, out: &mut Rows) {
    let (list, _) = super::tools_health::current_problems(state);
    let mut by: BTreeMap<&str, Vec<&hp_editor::Problem>> = BTreeMap::new();
    let bounds = |o: &ObjRef| match o {
        ObjRef::Solid(id) => state.doc.scene().solid(*id).map(|n| n.bounds),
        ObjRef::Entity(id) => state.doc.scene().entity(*id)?.entity.origin().map(|o| Aabb::new(o, o)),
    };
    for p in list.iter().filter(|p| p.severity != Severity::Info) {
        if region.is_none_or(|r| p.objects.iter().filter_map(bounds).any(|b| r.intersects(&b))) {
            by.entry(p.code).or_default().push(p);
        }
    }
    for (code, list) in by {
        let first = list[0];
        let more = if list.len() > 1 { format!(" ({} more like this)", list.len() - 1) } else { String::new() };
        let fixable = list.iter().any(|p| p.fixable);
        let todo = if fixable {
            format!("fix_problems with codes [\"{code}\"]")
        } else {
            format!("get_problems with code {code}")
        };
        let weight = if first.severity == Severity::Error { 100.0 } else { 65.0 };
        let refs: Vec<ObjRef> = list.iter().flat_map(|p| p.objects.iter().copied()).collect();
        let at = apart(refs.iter().filter_map(bounds).map(|b| (b.min + b.max) / 2.0), 1.0, 3);
        out.fix.push(row(code, weight, format!("{}{more}", first.message), &todo).at(at).objects(refs));
    }
}

fn copies(state: &AppState, region: Option<Aabb>, out: &mut Rows) {
    const LINED_UP: [&str; 12] =
        ["fence", "rail", "window", "door", "pipe", "wall", "pillar", "column", "beam", "duct", "track", "wire"];
    let mut by: BTreeMap<String, Vec<(u32, i64, DVec3)>> = BTreeMap::new();
    for (id, n) in state.doc.scene().entities() {
        let e = &n.entity;
        let (Some(model), Some(at)) = (e.get("model"), e.origin()) else { continue };
        let model = model.trim().to_ascii_lowercase();
        if !e.classname.starts_with("prop_") || lamp_model(&model) || LINED_UP.iter().any(|w| model.contains(w)) {
            continue;
        }
        if region.is_none_or(|r| r.contains_point(at)) {
            let yaw = e.angles().map_or(0, |a| a.y.round() as i64).rem_euclid(360);
            by.entry(model).or_default().push((*id, yaw, at));
        }
    }
    for (model, list) in by {
        if list.len() >= 5 && list.iter().all(|c| c.1 == list[0].1) {
            let what = format!("{} copies of {model} all turned the same way", list.len());
            let todo = "turn them by a few degrees and move some off the line (random_rotate_objects), or use a variant of the model";
            let r = row("same_copies", 25.0, what, todo).at(apart(list.iter().map(|c| c.2), 128.0, 3));
            out.improve.push(r.objects(list.iter().map(|c| ObjRef::Entity(c.0))));
        }
    }
}

/// Whether the game has no picture for a sky: it has the six sides, for plain or for HDR light.
fn sky_missing(name: &str, mut picture: impl FnMut(&str) -> bool) -> bool {
    let whole = |set: &str, picture: &mut dyn FnMut(&str) -> bool| {
        ["up", "ft", "rt"].iter().all(|side| picture(&format!("skybox/{name}{set}{side}")))
    };
    !name.eq_ignore_ascii_case("painted") && !whole("", &mut picture) && !whole("_hdr", &mut picture)
}

/// A sky without its pictures: the game draws a checkerboard, or the compiler takes another sky.
fn sky(state: &mut AppState, out: &mut Rows) {
    let name = state.doc.scene().world().get("skyname").unwrap_or_default().trim().to_owned();
    if state.assets.status() != hp_app::state::AssetStatus::Ready {
        return;
    }
    let picture = |m: &str| state.assets.material_info_now(m).is_some_and(|i| !i.missing && i.width > 0);
    if name.is_empty() || sky_missing(&name, picture) {
        let what = if name.is_empty() {
            "the map has no skyname".to_owned()
        } else {
            format!("the sky {name} is not in the game content, or misses its pictures")
        };
        let todo =
            "set_map_properties with a skyname that search_materials skybox/ finds, without its last two letters";
        out.fix.push(row("sky_missing", 80.0, what, todo));
    }
}

/// Static props whose model the compiler takes only for another class: the map loses them without a word in the editor.
fn deleted_props(state: &AppState, region: Option<Aabb>, out: &mut Rows) {
    let allowed = |(flag, choice): (&String, &hp_app::settings::FlagChoiceSetting)| {
        choice.on && flag.eq_ignore_ascii_case("-allowdynamicpropsasstatic")
    };
    if !state.settings.compile.bsp_flag_choices.iter().any(allowed) {
        out.fix.extend(deleted_rows(state, region, |model| lasting_prop_class(state.assets.fs(), model)));
    }
}

fn deleted_rows(state: &AppState, region: Option<Aabb>, class_of: impl Fn(&str) -> Option<&'static str>) -> Vec<Row> {
    let mut models: HashMap<String, Option<&'static str>> = HashMap::new();
    let mut lost: BTreeMap<&'static str, Vec<(u32, DVec3)>> = BTreeMap::new();
    for (id, n) in state.doc.scene().entities() {
        let e = &n.entity;
        let Some(model) = e.get("model").filter(|_| e.classname.eq_ignore_ascii_case("prop_static")) else { continue };
        let class = *models.entry(model.trim().to_ascii_lowercase()).or_insert_with_key(|m| class_of(m));
        let at = e.origin().unwrap_or_default();
        if let Some(class) = class.filter(|c| *c != "prop_static" && region.is_none_or(|r| r.contains_point(at))) {
            lost.entry(class).or_default().push((*id, at));
        }
    }
    let rows = lost.into_iter().map(|(class, props)| {
        let what =
            format!("{} prop_static are deleted when the map is compiled: their models need {class}", props.len());
        row("deleted_props", 90.0, what, &format!("set_entity_class with {class}"))
            .at(props.iter().map(|(_, at)| *at))
            .objects(props.iter().map(|(id, _)| ObjRef::Entity(*id)))
    });
    rows.collect()
}

/// What a finished map has and this one lacks.
fn missing(state: &AppState, outdoor: bool, far: f64, out: &mut Rows) {
    let scene = state.doc.scene();
    let first = |names: &[&str]| {
        scene.entities().iter().find(|(_, n)| {
            let c = n.entity.classname.to_ascii_lowercase();
            names.iter().any(|w| c == *w || w.strip_suffix('*').is_some_and(|p| c.starts_with(p)))
        })
    };
    let mut lack = |names: &[&str], code: &str, weight: f64, what: &str, todo: &str| {
        if first(names).is_none() {
            out.improve.push(row(code, weight, what.to_owned(), todo));
        }
    };
    lack(
        &["env_soundscape*", "ambient_generic"],
        "silent",
        28.0,
        "the map is silent",
        "add_ambience, one call per kind of place (mapping_guide sound)",
    );
    lack(
        &["env_cubemap"],
        "no_cubemaps",
        26.0,
        "no env_cubemap: metal, glass and tiles reflect nothing",
        "suggest_cubemaps with apply true",
    );
    if outdoor {
        lack(
            &["sky_camera"],
            "no_skybox_3d",
            24.0,
            "the sky has no 3D skybox: the map ends at its walls",
            "mapping_guide outdoor",
        );
        if far > 2048.0 {
            lack(
                &["env_fog_controller"],
                "no_fog",
                22.0,
                "long views without fog look flat",
                "env_fog_controller with a color taken from the sky (mapping_guide outdoor)",
            );
        }
        lack(
            &["env_sun"],
            "no_sun_disc",
            18.0,
            "no env_sun: the sky has a light and no sun",
            "env_sun with the yaw and pitch of the light_environment",
        );
    }
    let unknown = super::tools_soundscape::unknown_soundscapes(state);
    if let Some((_, name)) = unknown.first() {
        let more = if unknown.len() > 1 { format!(" ({} more like this)", unknown.len() - 1) } else { String::new() };
        let what = format!("no soundscape is named \"{name}\": the game stays silent there{more}");
        let ids = unknown.iter().map(|(id, _)| ObjRef::Entity(*id));
        out.fix
            .push(row("unknown_soundscape", 60.0, what, "list_soundscapes with search gives the names").objects(ids));
    }
    let sun = first(&["light_environment"]).map(|(id, n)| (*id, &n.entity));
    let disc = first(&["env_sun"]).map(|(id, n)| (*id, &n.entity));
    if let (Some((_, a)), Some((id, b))) = (sun, disc) {
        let angle = hp_light::lights::light_normal(a).angle_between(hp_light::lights::light_normal(b)).to_degrees();
        if angle > 10.0 && b.get("use_angles").is_some_and(|v| v.trim() == "1") {
            let what = format!(
                "env_sun is {angle:.0} degrees away from the light of light_environment: the shadows do not match the sun"
            );
            out.fix.push(
                row("sun_mismatch", 55.0, what, "give env_sun the angles and pitch of light_environment")
                    .objects([ObjRef::Entity(id)]),
            );
        }
    }
    if let Some((_, a)) = sun {
        out.fix.extend(shadow_mismatch(state, a));
    }
}

/// The shadows of the props that move, which the game throws along its own direction.
fn shadow_mismatch(state: &AppState, sun: &hp_vmf::Entity) -> Option<Row> {
    let named = |n: &hp_editor::EntityNode| n.entity.classname.eq_ignore_ascii_case("shadow_control");
    let (id, _) = state.doc.scene().entities().iter().rfind(|(_, n)| named(n))?;
    let cast = DVec3::from(hp_app::runtime::shadow::preview(state)?.direction.map(f64::from));
    let light = hp_light::lights::light_normal(sun);
    let angle = cast.angle_between(light).to_degrees();
    // The pitch of its angles goes down when it is positive, the pitch key of a light when it is negative.
    let (pitch, yaw) = (-light.z.asin().to_degrees(), light.y.atan2(light.x).to_degrees());
    let what = format!("the shadows of shadow_control are {angle:.0} degrees away from the light of light_environment");
    let todo = format!("set_entity_keyvalues with angles \"{pitch:.0} {yaw:.0} 0\"");
    (angle > 20.0).then(|| row("shadow_mismatch", 50.0, what, &todo).objects([ObjRef::Entity(*id)]))
}

/// Props of normal size in the 3D skybox, which the game shows 16 times larger.
fn sky_giants(state: &AppState) -> Option<Row> {
    let scene = state.doc.scene();
    let giant = |id: &u32| {
        let e = &scene.entity(*id)?.entity;
        let model = e.get("model")?.to_ascii_lowercase();
        let scale = ["modelscale", "uniformscale"].iter().find_map(|k| e.get(k)?.trim().parse::<f64>().ok());
        let small = model.contains("skybox") || scale.is_some_and(|s| s < 0.5);
        (e.classname.to_ascii_lowercase().starts_with("prop_") && !small).then(|| (*id, e.origin().unwrap_or_default()))
    };
    let rooms = spots::sky_rooms(state);
    let mut props: Vec<(u32, DVec3)> = rooms.iter().flat_map(|r| r.entities.iter().filter_map(giant)).collect();
    props.sort_by_key(|(id, _)| *id);
    (!props.is_empty()).then(|| {
        let what =
            format!("{} props of normal size in the 3D skybox: the game shows them 16 times larger", props.len());
        let todo = "models of models/props_skybox/ or named _skybox, or prop_dynamic with modelscale 0.0625";
        row("sky_giants", 60.0, what, todo)
            .at(props.iter().map(|(_, at)| *at))
            .objects(props.iter().map(|(id, _)| ObjRef::Entity(*id)))
    })
}

/// Keeps the first of these codes that is there: they tell the same fault.
fn once(rows: &mut Vec<Row>, codes: &[&str]) {
    if let Some(first) = codes.iter().find(|c| rows.iter().any(|r| r.code == **c)) {
        rows.retain(|r| r.code == *first || !codes.contains(&r.code.as_str()));
    }
}

/// Whether a player can go everywhere, and come back. Gives what was walked.
fn ways(state: &AppState, places: &[Spot], out: &mut Rows) -> String {
    let w = walk::walk(state, places);
    if !w.blocked.is_empty() {
        let what = format!("{} spawns start inside an object: the player is stuck", w.blocked.len());
        let todo = "move the spawn or the object: 32 x 32 x 72 must be free";
        let objects = w.blocked.iter().flat_map(|(id, _, o)| [ObjRef::Entity(*id), *o]);
        out.fix.push(row("spawn_blocked", 95.0, what, todo).at(w.blocked.iter().map(|b| b.1)).objects(objects));
    }
    let mut add = |code: &str, weight: f64, list: &[walk::Place], what: &str, todo: &str| {
        if let Some(largest) = list.first() {
            let side = largest.area.sqrt();
            let size = if side > 0.0 { format!(" (the largest: {side:.0} x {side:.0})") } else { String::new() };
            let what = format!("{} {what}{size}", list.len());
            let r = row(code, weight, what, todo).at(list.iter().map(|p| p.at));
            out.fix.push(r.objects(list.iter().filter_map(|p| p.by)));
        }
    };
    add(
        "no_way_back",
        88.0,
        &w.pits,
        "places a player falls into and never leaves",
        "add stairs, a ladder, a lift or a trigger_teleport, or a trigger_hurt that kills at the bottom",
    );
    let climb = "stairs with more steps (8 to 12 high), a ramp, or a slope of tools/toolsplayerclip over the steps";
    add("steps_too_high", 87.0, &w.stairs, "stairs have steps over 18 high: a player must jump on each one", climb);
    add(
        "only_by_jumping",
        86.0,
        &w.jump,
        "places are reached only with a jump: something on the way is over 18 high",
        climb,
    );
    if let Some((_, _, most)) = w.drops.iter().max_by(|a, b| a.2.total_cmp(&b.2)) {
        let what = format!("{} doors open on a fall ({most:.0} units at most)", w.drops.len());
        let r = row("door_over_drop", 84.0, what, "add the landing that is missing, 64 deep, or remove the door");
        let doors = w.drops.iter().map(|d| ObjRef::Entity(d.0));
        out.fix.push(r.at(w.drops.iter().map(|d| d.1)).objects(doors));
    }
    let covered: f64 = places.iter().filter(|s| !s.sky && !s.terrain).map(|s| s.area).sum();
    let share = percent(w.unreached.iter().map(|p| p.area).sum(), covered);
    if share >= 2.0 {
        let what = format!("no way leads from the spawns to {share:.0}% of the covered floor");
        let todo = "open a way (door, stairs, lift), or leave it if nobody must go there";
        out.improve.push(row("unreachable_floor", 52.0, what, todo).at(apart(
            w.unreached.iter().map(|p| p.at),
            256.0,
            4,
        )));
    }
    w.unfinished.map_or_else(|| "every way from the spawns".to_owned(), |why| format!("not done: {why}"))
}

fn review_map(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let region = spots::region_arg(a)?;
    let limit = a.opt_u64("limit", 1, 100)?.unwrap_or(20) as usize;
    let (codes, wanted) = (a.strings("ignore", 50)?, a.ids("ignore_ids")?);
    let mut out = Rows::default();
    problems(state, region, &mut out);
    let places = spots::walkable(state, region, PLACES);
    if places.is_empty() {
        return Err("no floor a player can stand on (a floor needs a ceiling or a sky above, 72 units of air and a \
             material other than tools)"
            .to_owned());
    }
    let mut seen = look(state, &places);
    let materials: HashSet<String> = seen.faces.values().map(|f| f.material.clone()).collect();
    seen.seamless =
        materials.into_iter().filter(|m| state.assets.material_info_now(m).is_some_and(|i| i.seamless)).collect();
    let outdoor = seen.faces.values().any(|f| is_sky(&f.material));
    textures(state, &seen, &mut out);
    let empty = space(state, &places, &seen, region, &mut out);
    let light = lighting(state, &places, outdoor, region, &mut out);
    lamps(state, region, &wanted, &mut out);
    copies(state, region, &mut out);
    deleted_props(state, region, &mut out);
    let mut walked = "only without region".to_owned();
    if region.is_none() {
        walked = ways(state, &places, &mut out);
        out.fix.extend(sky_giants(state));
        missing(state, outdoor, seen.far, &mut out);
        if outdoor {
            sky(state, &mut out);
        }
    }
    for rows in [&mut out.fix, &mut out.improve] {
        rows.retain(|r| {
            let mut ids = r.entities.iter().chain(&r.solids).peekable();
            !codes.iter().any(|c| c.trim() == r.code) && (ids.peek().is_none() || !ids.all(|id| wanted.contains(id)))
        });
    }
    once(&mut out.fix, &["no_light", "no_light_environment", "sky_without_sun"]);
    let mut by: HashMap<&str, usize> = HashMap::new();
    for f in seen.faces.values() {
        *by.entry(&f.material).or_default() += f.hits;
    }
    let mut materials: Vec<(&str, usize)> = by.into_iter().collect();
    materials.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut heights: Vec<f64> = places.iter().map(|s| s.height).collect();
    heights.sort_by(f64::total_cmp);
    let list = |rows: &mut Vec<Row>| {
        rows.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        rows.iter().take(limit).map(Row::json).collect::<Vec<_>>()
    };
    Ok(ToolResult::json(json!({
        "fix": list(&mut out.fix),
        "improve": list(&mut out.improve),
        "total": { "fix": out.fix.len(), "improve": out.improve.len() },
        "measured": {
            "floor_area": places.iter().map(|s| s.area).sum::<f64>().round(),
            "ceiling_heights": [median(&heights, 0.0), median(&heights, 0.5), median(&heights, 1.0)],
            "empty_floor_percent": empty,
            "light": light,
            "materials_seen_percent": materials.iter().take(10).map(|(m, n)| json!([m, percent(*n as f64, seen.rays as f64)])).collect::<Vec<_>>(),
            "longest_view": seen.far.round(),
            "walked": walked,
        },
    })))
}

#[cfg(test)]
mod tests {
    use super::super::semantic_tests::{err, ok};
    use super::*;

    fn codes(r: &Value, list: &str) -> Vec<String> {
        r[list].as_array().unwrap().iter().map(|x| x["code"].as_str().unwrap().to_owned()).collect()
    }

    fn room(s: &mut AppState, material: &str) -> Value {
        ok(
            s,
            "build_layout",
            json!({
                "rooms": [{ "name": "hall", "min": [4000, 0, 0], "max": [5024, 1024, 128], "walls": material }],
            }),
        );
        json!({ "region": { "min": [3990, -10, -10], "max": [5034, 1034, 138] } })
    }

    #[test]
    fn a_screen_of_the_dev_folder_is_no_test_texture() {
        for m in ["dev/dev_measuregeneric01b", "dev/reflectivity_30", "debug/debugempty", "hammerpro/missing"] {
            assert!(is_dev(m), "{m}");
        }
        for m in ["dev/dev_combinemonitor_1", "dev/dev_glassfrosted01a", "dev/dev_water2", "brick/brickwall001a"] {
            assert!(!is_dev(m), "{m}");
        }
    }

    #[test]
    fn a_poor_room_is_told_what_it_lacks() {
        let mut s = hp_app::testing::test_state();
        let region = room(&mut s, "dev/dev_measuregeneric01b");
        let r = ok(&mut s, "review_map", region.clone());
        let (fix, improve) = (codes(&r, "fix"), codes(&r, "improve"));
        assert!(fix.contains(&"dev_textures".to_owned()), "{fix:?}");
        for c in ["bare_walls", "empty_floors"] {
            assert!(improve.contains(&c.to_owned()), "{c} in {improve:?}");
        }
        assert!(!improve.contains(&"low_ceilings".to_owned()) && !improve.contains(&"silent".to_owned()));
        assert_eq!(r["measured"]["ceiling_heights"], json!([128.0, 128.0, 128.0]));
        let area = r["measured"]["floor_area"].as_f64().unwrap();
        assert!((area / (1024.0 * 1024.0) - 1.0).abs() < 0.1, "{area}");
        assert!(
            err(&mut s, "review_map", json!({ "region": { "min": [9000, 0, 0], "max": [9100, 9, 9] } }))
                .contains("floor")
        );
        assert!(
            err(&mut s, "review_map", json!({ "region": { "min": [9, 0, 0], "max": [0, 9, 9] } })).contains("lowest")
        );
    }

    #[test]
    fn props_that_the_compiler_deletes_are_told() {
        let mut s = hp_app::testing::test_state();
        let mut prop = |class: &str, model: &str, x: f64| {
            let kv = [("model".to_owned(), model.to_owned())];
            s.doc.create_point_entity(class, DVec3::new(x, 0.0, 9000.0), &kv).unwrap()
        };
        let drums = [prop("prop_static", "models/Drum.mdl", 1.0), prop("prop_static", "models/drum.mdl", 2.0)];
        prop("prop_physics", "models/drum.mdl", 3.0);
        prop("prop_static", "models/desk.mdl", 4.0);
        prop("prop_static", "models/gone.mdl", 5.0);
        let fan = prop("prop_static", "models/fan.mdl", 6.0);
        let rows = super::deleted_rows(&s, None, |m| match m {
            "models/drum.mdl" => Some("prop_physics"),
            "models/fan.mdl" => Some("prop_dynamic"),
            "models/desk.mdl" => Some("prop_static"),
            _ => None,
        });
        assert_eq!(rows.len(), 2);
        assert_eq!((&rows[0].entities[..], &rows[0].todo[..]), (&[fan][..], "set_entity_class with prop_dynamic"));
        assert!(rows[1].entities == drums && rows[1].what.starts_with("2 prop_static"), "{}", rows[1].what);
    }

    #[test]
    fn a_sky_without_its_pictures_is_told() {
        let game = |m: &str| m.starts_with("skybox/day") || m.starts_with("skybox/dusk_hdr") || m == "skybox/halfup";
        for (name, missing) in [("day", false), ("dusk", false), ("painted", false), ("half", true), ("black", true)] {
            assert_eq!(sky_missing(name, game), missing, "{name}");
        }
    }

    #[test]
    fn the_rock_of_a_cave_is_no_bare_wall() {
        let mut s = hp_app::testing::test_state();
        let plan = json!({ "rooms": [{ "name": "cave", "min": [4000, 0, 0], "max": [6048, 1536, 1024],
            "walls": "custom/rock", "cave": { "seed": 2, "depth": 128 } }] });
        ok(&mut s, "build_layout", plan);
        let r = ok(&mut s, "review_map", json!({ "region": { "min": [4000, 0, 0], "max": [6048, 1536, 1024] } }));
        let told = r.to_string();
        for code in ["bare_walls", "one_wall_material", "one_floor_material", "nodraw_seen"] {
            assert!(!told.contains(code), "{code}: {told}");
        }
    }

    #[test]
    fn light_is_measured_on_the_floor() {
        let mut s = hp_app::testing::test_state();
        let region = room(&mut s, "custom/wall");
        let at = |s: &AppState, x: f64| {
            let lit = collect(s.doc.scene().entities().iter().map(|(_, n)| &n.entity), 1.0);
            let near = |p: &Spot| p.floor.truncate().distance(glam::DVec2::new(x, 512.0));
            let all = spots::walkable(s, spots::region_arg(&Args { map: region.as_object().unwrap() }).unwrap(), 4000);
            let spot = all.into_iter().min_by(|a, b| near(a).total_cmp(&near(b))).unwrap();
            light_at(s, &lit, &spot)
        };
        assert!(at(&s, 4512.0) < DARK);
        let kv = |falloff: &str| {
            vec![
                ("_light".to_owned(), "255 255 255 200".to_owned()),
                ("_quadratic_attn".to_owned(), falloff.to_owned()),
            ]
        };
        s.doc.create_point_entity("light", DVec3::new(4512.0, 512.0, 102.0), &kv("1")).unwrap();
        let under = at(&s, 4512.0);
        assert!((150.0..=205.0).contains(&under), "200 at 100 units: {under}");
        assert!(at(&s, 4012.0) < under / 50.0);
        assert!(!codes(&ok(&mut s, "review_map", region.clone()), "fix").contains(&"light_without_falloff".to_owned()));
        s.doc.create_point_entity("light", DVec3::new(4100.0, 512.0, 100.0), &kv("0")).unwrap();
        let r = ok(&mut s, "review_map", region.clone());
        assert!(codes(&r, "fix").contains(&"light_without_falloff".to_owned()), "{r}");
    }

    #[test]
    fn a_black_room_is_told_in_a_large_lit_place() {
        let mut s = hp_app::testing::test_state();
        let plan = json!({
            "rooms": [{ "name": "cellar", "min": [4000, 0, 4], "max": [4192, 192, 132], "walls": "custom/wall" }],
            "outside": { "min": [3000, -1000, 0], "max": [5400, 1200, 700], "ground": "custom/dirt", "facade": "custom/brick" },
        });
        ok(&mut s, "build_layout", plan);
        let sun = [("_light", "255 255 255 200"), ("_ambient", "120 140 160 80"), ("pitch", "-60")];
        let sun = sun.map(|(k, v)| (k.to_owned(), v.to_owned()));
        s.doc.create_point_entity("light_environment", DVec3::new(4500.0, 500.0, 300.0), &sun).unwrap();
        let all = json!({ "region": { "min": [2990, -1010, -10], "max": [5410, 1210, 710] } });
        let r = ok(&mut s, "review_map", all.clone());
        let row = r["fix"].as_array().unwrap().iter().find(|x| x["code"] == "dark_places").expect("dark_places");
        assert!(row["what"].as_str().unwrap().starts_with("100% of the floor under a roof"), "{row}");
        assert!((4000.0..4192.0).contains(&row["at"][0][0].as_f64().unwrap()), "{row}");
        // A glowing face lights the places around it, and only these.
        for (x, dark) in [(3100, true), (4020, false)] {
            let lamp = json!({ "min": [x, 20, 40], "max": [x + 8, 28, 48], "material": "lights/white002" });
            ok(&mut s, "create_brush", lamp);
            let found = codes(&ok(&mut s, "review_map", all.clone()), "fix").contains(&"dark_places".to_owned());
            assert_eq!(found, dark, "lamp at {x}");
        }
        assert!(s.doc.undo() && s.doc.undo());
        let lamp = [("_light", "255 255 255 200"), ("_quadratic_attn", "1")].map(|(k, v)| (k.to_owned(), v.to_owned()));
        s.doc.create_point_entity("light", DVec3::new(4096.0, 96.0, 110.0), &lamp).unwrap();
        assert!(!codes(&ok(&mut s, "review_map", all), "fix").contains(&"dark_places".to_owned()));
    }

    #[test]
    fn a_corner_is_not_a_narrow_gap() {
        let mut s = hp_app::testing::test_state();
        room(&mut s, "custom/wall");
        let at = |s: &AppState, x: f64, y: f64| squeezed(s, DVec3::new(x, y, 0.0));
        assert!(!at(&s, 4003.0, 18.0) && !at(&s, 4003.0, 512.0));
        ok(
            &mut s,
            "create_brush",
            json!({ "min": [4024, 400, 0], "max": [4040, 600, 128], "material": "custom/wall" }),
        );
        assert!(at(&s, 4012.0, 512.0), "24 units behind a column");
    }

    #[test]
    fn shadows_that_leave_the_sun_are_told() {
        let mut s = hp_app::testing::test_state();
        let kv = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
        };
        let sun = kv(&[("angles", "-50 120 0"), ("pitch", "-50")]);
        let sun = s.doc.create_point_entity("light_environment", DVec3::ZERO, &sun).unwrap();
        let rows = |s: &AppState| super::shadow_mismatch(s, &s.doc.scene().entity(sun).unwrap().entity);
        assert!(rows(&s).is_none(), "no shadow_control");
        let wrong = s.doc.create_point_entity("shadow_control", DVec3::ZERO, &kv(&[("angles", "-50 120 0")])).unwrap();
        let r = rows(&s).expect("they go up");
        assert_eq!((&r.entities[..], &r.todo[..]), (&[wrong][..], "set_entity_keyvalues with angles \"50 120 0\""));
        assert!(s.doc.undo());
        s.doc.create_point_entity("shadow_control", DVec3::ZERO, &kv(&[("angles", "50 120 0")])).unwrap();
        assert!(rows(&s).is_none());
    }

    #[test]
    fn the_sky_room_is_no_place_and_its_props_are_small() {
        let mut s = hp_app::testing::test_state();
        let walk = |s: &AppState| spots::walkable(s, None, PLACES).len();
        room(&mut s, "concrete/concretefloor001a");
        let before = walk(&s);
        let sky = json!({ "min": [8000, 0, 0], "max": [8512, 512, 256], "material": "tools/toolsskybox",
            "floor_material": "nature/grassfloor002a" });
        ok(&mut s, "create_room", sky);
        assert!(walk(&s) > before);
        let mut put = |class: &str, model: &str, more: &[(&str, &str)]| {
            let list =
                [("model", model)].into_iter().chain(more.iter().copied()).map(|(k, v)| (k.to_owned(), v.to_owned()));
            s.doc.create_point_entity(class, DVec3::new(8256.0, 256.0, 64.0), &list.collect::<Vec<_>>()).unwrap()
        };
        put("sky_camera", "", &[]);
        let giant = put("prop_static", "models/props_c17/oildrum001.mdl", &[]);
        put("prop_static", "models/props_skybox/coast01.mdl", &[]);
        put("prop_dynamic", "models/props_c17/oildrum001.mdl", &[("modelscale", "0.0625")]);
        assert_eq!(walk(&s), before, "nobody walks in the sky");
        assert_eq!(super::sky_giants(&s).expect("a giant").entities, [giant]);
        s.doc.create_point_entity("info_player_start", DVec3::new(8300.0, 256.0, 1.0), &[]).unwrap();
        assert!(super::sky_giants(&s).is_none(), "a room with players is no sky");
    }

    #[test]
    fn a_missing_sun_is_told_once() {
        let codes = ["no_light", "no_light_environment", "sky_without_sun"];
        let mut rows: Vec<Row> = ["other", codes[2], codes[1]].map(|c| row(c, 1.0, String::new(), "")).into();
        once(&mut rows, &codes);
        assert_eq!(rows.iter().map(|r| r.code.as_str()).collect::<Vec<_>>(), ["other", "no_light_environment"]);
        once(&mut rows, &["not_there"]);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn bare_walls_and_stretched_textures_are_measured() {
        let wall = [[0., 0., 0.], [1024., 0., 0.], [1024., 0., 128.], [0., 0., 128.]].map(DVec3::from_array);
        let (length, at) = bare_run(&wall, DVec3::NEG_Y, &[]).unwrap();
        assert_eq!((length, at), (1024.0, DVec3::new(512.0, 0.0, 64.0)));
        let shelf = Aabb::new(DVec3::new(256., -40., 0.), DVec3::new(320., 0., 80.));
        let (length, at) = bare_run(&wall, DVec3::NEG_Y, &[shelf]).unwrap();
        assert!((576.0..=704.0).contains(&length) && at.x > 600.0, "{length} {at}");
        let board = Aabb::new(DVec3::new(0., -1., 0.), DVec3::new(1024., 0., 6.));
        assert_eq!(bare_run(&wall, DVec3::NEG_Y, &[board]).unwrap().0, 1024.0, "a baseboard does not dress a wall");
        assert!(bare_run(&wall[..].iter().map(|p| *p * 0.3).collect::<Vec<_>>(), DVec3::NEG_Y, &[]).is_none());

        let mut side = hp_vmf::Side::default();
        assert_eq!(texel_size(&side, DVec3::Z), [0.25, 0.25]);
        side.vaxis.axis = DVec3::NEG_Z;
        let slope = DVec3::new(0.0, 0.6, 0.8);
        let [u, v] = texel_size(&side, slope);
        assert!((u - 0.25).abs() < 1e-9 && (v - 0.25 / 0.6).abs() < 1e-9);
    }
}
