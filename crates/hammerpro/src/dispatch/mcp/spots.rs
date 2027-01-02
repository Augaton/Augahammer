//! Where a player can stand in the map: samples of the floors, with what is above them. The views and the review of
//! the map start from here.

use std::collections::HashMap;

use glam::{DVec2, DVec3};
use hp_app::AppState;
use hp_app::foliage::is_tool_material;
use hp_editor::sky::SkyRoom;
use hp_editor::{FaceRef, Hit, ObjRef, Owner, PickOptions, SolidNode};
use hp_geom::{Aabb, DispMesh, Ray};

use super::place_world::non_solid_class;
use super::tools::{Args, R, args};

pub(super) const EYE: f64 = 64.0;
pub(super) const PLAYER: f64 = 72.0;
const CELL: f64 = 512.0;
const FAR: f64 = 65_536.0;
/// Floor area of a large room.
const LARGE: f64 = 512.0 * 512.0;
/// Tool materials that stop the eye.
const OPAQUE_TOOLS: [&str; 6] =
    ["toolsnodraw", "toolsskybox", "toolsskybox2d", "toolsblack", "toolsblack_noportal", "toolsskyfog"];

/// The box of the region argument.
pub(super) fn region_arg(a: &Args<'_>) -> R<Option<Aabb>> {
    let Some(v) = a.get("region") else { return Ok(None) };
    let r = args(v, &["min", "max"]).map_err(|e| format!("region: {e}"))?;
    let (min, max) = (r.vec3("min")?, r.vec3("max")?);
    if min.cmpgt(max).any() {
        return Err("region: min must be the lowest corner and max the highest".to_owned());
    }
    Ok(Some(Aabb::new(min, max)))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
    pub(super) floor: DVec3,
    /// Free height above the floor.
    pub(super) height: f64,
    pub(super) sky: bool,
    /// Floor area this sample stands for.
    pub(super) area: f64,
    /// Natural ground: a displacement.
    pub(super) terrain: bool,
}

impl Spot {
    pub(super) fn eye(&self) -> DVec3 {
        self.floor + DVec3::Z * EYE.min(self.height - 8.0)
    }
}

pub(super) fn is_sky(material: &str) -> bool {
    material.trim().to_ascii_lowercase().starts_with("tools/toolsskybox")
}

/// Tool materials the game does not draw.
pub(super) fn unseen(material: &str) -> bool {
    see_through(material) || material.trim().eq_ignore_ascii_case("tools/toolsnodraw")
}

fn see_through(material: &str) -> bool {
    is_tool_material(material) && {
        let m = material.trim().to_ascii_lowercase();
        !OPAQUE_TOOLS.iter().any(|t| m.strip_prefix("tools/") == Some(t))
    }
}

/// The first solid along a ray, triggers, hints and other invisible brushes left out.
pub(super) fn hit(state: &AppState, from: DVec3, dir: DVec3, max: f64) -> Option<Hit> {
    let scene = state.doc.scene();
    let solid = |o: ObjRef| match o {
        ObjRef::Solid(id) => scene.solid(id).is_some_and(|n| is_wall(scene, n)),
        ObjRef::Entity(_) => false,
    };
    let opts = PickOptions {
        include_entities: false,
        max_distance: max,
        filter: Some(&solid),
        face_hidden: Some(&see_through),
        ..Default::default()
    };
    state.doc.pick_ray(&Ray::new(from, dir), &opts, &|_| None)
}

fn is_wall(scene: &hp_editor::Scene, n: &SolidNode) -> bool {
    match n.owner {
        Owner::World => true,
        Owner::Entity(e) => scene.entity(e).is_some_and(|e| !non_solid_class(&e.entity.classname)),
    }
}

pub(super) fn material_at(state: &AppState, h: &Hit) -> Option<String> {
    let ObjRef::Solid(id) = h.obj else { return None };
    state.doc.face_side(FaceRef::new(id, h.face?)).map(|s| s.material.clone())
}

fn inside_outline(outline: &[DVec3], p: DVec2) -> bool {
    let mut sign = 0.0;
    (0..outline.len()).all(|i| {
        let (a, b) = (outline[i].truncate(), outline[(i + 1) % outline.len()].truncate());
        let c = (b - a).perp_dot(p - a);
        let ok = c * sign >= 0.0;
        if c != 0.0 {
            sign = c;
        }
        ok
    })
}

/// The 3D skyboxes of the map, which nobody walks in. A sky_camera left among the rooms does not make them one.
pub(super) fn sky_rooms(state: &AppState) -> Vec<SkyRoom> {
    let entities = state.doc.scene().entities();
    let start = |id: &u32| {
        entities.get(id).is_some_and(|n| n.entity.classname.to_ascii_lowercase().starts_with("info_player_"))
    };
    hp_editor::sky::sky_cameras(&state.doc)
        .iter()
        .filter_map(|c| hp_editor::sky::find_sky_room(&state.doc, c.origin))
        .filter(|r| !r.entities.iter().any(start))
        .collect()
}

fn flat_area(outline: &[DVec3]) -> f64 {
    let n = outline.len();
    (0..n).map(|i| outline[i].truncate().perp_dot(outline[(i + 1) % n].truncate())).sum::<f64>().abs() / 2.0
}

/// At most about `max` places to stand, spread evenly over the floors, out of the 3D skybox unless a region is given.
/// A large ground has wider steps than the rooms: it must not take all the places.
pub(super) fn walkable(state: &AppState, region: Option<Aabb>, max: usize) -> Vec<Spot> {
    let scene = state.doc.scene();
    let mut solids: Vec<&SolidNode> = Vec::new();
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let cell = |v: f64| (v / CELL).floor() as i64;
    for (_, n) in scene.solids() {
        if !n.geom.valid || !is_wall(scene, n) || n.disp.iter().any(Option::is_some) {
            continue;
        }
        for x in cell(n.bounds.min.x)..=cell(n.bounds.max.x) {
            for y in cell(n.bounds.min.y)..=cell(n.bounds.max.y) {
                cells.entry((x, y)).or_default().push(solids.len());
            }
        }
        solids.push(n);
    }
    let buried = |p: DVec3| {
        cells.get(&(cell(p.x), cell(p.y))).into_iter().flatten().any(|i| {
            let n = solids[*i];
            n.bounds.contains_point(p) && n.geom.faces.iter().all(|f| f.plane.normal.dot(p) < f.plane.dist - 0.01)
        })
    };
    let skies = if region.is_none() { sky_rooms(state) } else { Vec::new() };
    let floors: Vec<(&hp_geom::FaceGeom, Option<&DispMesh>)> = scene
        .solids()
        .iter()
        .filter(|(id, n)| n.geom.valid && is_wall(scene, n) && !skies.iter().any(|r| r.solids.contains(*id)))
        .flat_map(|(_, n)| n.geom.faces.iter().map(move |f| (n, f)))
        .filter(|(n, f)| {
            f.plane.normal.z > 0.7 && n.solid.sides.get(f.side_index).is_some_and(|s| !is_tool_material(&s.material))
        })
        .map(|(n, f)| (f, n.disp_mesh(f.side_index).map(|m| &**m)))
        .collect();
    // Only the part of a floor that is in the region counts: a room of a large map is seen as well as the whole map.
    let area = |f: &hp_geom::FaceGeom| {
        let b = Aabb::from_points(f.vertices.iter().copied());
        let part = region.map_or(1.0, |r| {
            let (own, both) = (b.size(), b.max.min(r.max + DVec3::ONE) - b.min.max(r.min - DVec3::ONE));
            if both.min_element() < 0.0 { 0.0 } else { (both.x * both.y / (own.x * own.y).max(1.0)).min(1.0) }
        });
        flat_area(&f.vertices) * part
    };
    let total: f64 = floors.iter().map(|(f, _)| area(f).min(LARGE)).sum();
    let usual = (total / max.max(1) as f64).sqrt().clamp(32.0, 4096.0);
    let mut out = Vec::new();
    for (f, disp) in floors {
        let b = Aabb::from_points(f.vertices.iter().copied());
        let step = usual * (area(f) / LARGE).max(1.0).sqrt();
        let range = |a: usize| ((b.min[a] / step - 0.5).ceil() as i64, (b.max[a] / step - 0.5).floor() as i64);
        let ((x0, x1), (y0, y1)) = (range(0), range(1));
        for x in x0..=x1 {
            for y in y0..=y1 {
                let p = DVec2::new((x as f64 + 0.5) * step, (y as f64 + 0.5) * step);
                if !inside_outline(&f.vertices, p) {
                    continue;
                }
                let n = f.plane.normal;
                let mut floor = p.extend((f.plane.dist - n.x * p.x - n.y * p.y) / n.z);
                if let Some(mesh) = disp {
                    let down = Ray::new(floor.with_z(mesh.aabb.max.z + 1.0), DVec3::NEG_Z);
                    let Some(t) = hp_geom::ray_disp(&down, mesh) else { continue };
                    floor = down.at(t);
                }
                if region.is_some_and(|r| !r.expand(1.0).contains_point(floor)) || buried(floor + DVec3::Z * 2.0) {
                    continue;
                }
                // Nothing above: the outside of the map.
                let Some(above) = hit(state, floor + DVec3::Z * 2.0, DVec3::Z, FAR) else { continue };
                // A slab under a terrain: nobody stands below the ground.
                if under_a_terrain(scene, &above) {
                    continue;
                }
                let height = above.point.z - floor.z;
                if height < PLAYER {
                    continue;
                }
                if on_a_ledge(state, floor, &buried) {
                    continue;
                }
                let sky = material_at(state, &above).is_some_and(|m| is_sky(&m));
                out.push(Spot { floor, height, sky, area: step * step, terrain: disp.is_some() });
            }
        }
    }
    out
}

/// Whether a ray going up met the back of a displacement: a ground, or the rock of a cave.
fn under_a_terrain(scene: &hp_editor::Scene, above: &Hit) -> bool {
    let (ObjRef::Solid(id), Some(side)) = (above.obj, above.face) else { return false };
    scene.solid(id).and_then(|n| n.disp_mesh(side)).is_some_and(|mesh| {
        let away = |p: &DVec3| p.distance_squared(above.point);
        let nearest = mesh.positions.iter().zip(&mesh.normals).min_by(|a, b| away(a.0).total_cmp(&away(b.0)));
        nearest.is_some_and(|(_, normal)| normal.z > 0.0)
    })
}

/// The top of a trim, a cornice or a low wall: too narrow to walk on, with a fall on a side.
fn on_a_ledge(state: &AppState, floor: DVec3, buried: &dyn Fn(DVec3) -> bool) -> bool {
    const WIDE: f64 = 40.0;
    const STEP: f64 = 18.0;
    // How far the floor goes on, and whether it ends with a fall.
    let run = |side: DVec3| {
        let under = |d: f64| {
            let p = floor + side * d + DVec3::Z * STEP;
            if buried(p) { Some(false) } else { hit(state, p, DVec3::NEG_Z, STEP + PLAYER).map(|_| true) }
        };
        if under(WIDE) == Some(true) {
            return (WIDE, false);
        }
        let mut d = 8.0;
        while d < WIDE && under(d) == Some(true) {
            d += 8.0;
        }
        (d - 8.0, under(d).is_none())
    };
    [DVec3::X, DVec3::Y].into_iter().any(|axis| {
        let (ahead, fall_ahead) = run(axis);
        if ahead >= WIDE {
            return false;
        }
        let (behind, fall_behind) = run(-axis);
        ahead + behind < WIDE && (fall_ahead || fall_behind)
    })
}

pub(super) struct Look {
    pub(super) from: DVec3,
    pub(super) yaw: f64,
    /// Mean free distance in the view.
    pub(super) depth: f64,
}

/// The yaw that shows the most of the place, from as far back as the walls allow.
pub(super) fn best_look(state: &AppState, eye: DVec3) -> Look {
    const N: usize = 16;
    let dir = |i: usize| {
        let (s, c) = (i as f64 * std::f64::consts::TAU / N as f64).sin_cos();
        DVec3::new(c, s, 0.0)
    };
    let free: Vec<f64> = (0..N).map(|i| hit(state, eye, dir(i), 1536.0).map_or(1536.0, |h| h.t)).collect();
    let view = |i: usize| (0..5).map(|k| free[(i + N + k - 2) % N]).sum::<f64>() / 5.0;
    let best = (0..N).max_by(|a, b| view(*a).total_cmp(&view(*b))).unwrap_or(0);
    let back = (free[(best + N / 2) % N] - 24.0).clamp(0.0, 384.0);
    Look { from: eye - dir(best) * back, yaw: best as f64 * 360.0 / N as f64, depth: view(best) }
}

/// The view from outside toward the nearest room.
fn toward_a_room(state: &AppState, eye: DVec3, rooms: &[&Spot]) -> Look {
    let way = |s: &Spot| (s.eye() - eye).truncate();
    let near = rooms.iter().map(|s| way(s)).min_by(|a, b| a.length().total_cmp(&b.length())).unwrap_or(DVec2::X);
    let dir = near.normalize_or(DVec2::X);
    let free = hit(state, eye, dir.extend(0.0), 1536.0).map_or(1536.0, |h| h.t);
    // Close enough for the building to fill the picture, and far enough to see it whole.
    let depth = if (256.0..1536.0).contains(&near.length()) { free.min(1024.0) } else { 32.0 };
    Look { from: eye, yaw: dir.y.atan2(dir.x).to_degrees().rem_euclid(360.0), depth }
}

/// Far apart places that together show the map, the most open first. With rooms and an outside, half of the views are
/// in the rooms and the others look at them from outside: the outside is so large that it would take them all.
pub(super) fn spread(state: &AppState, spots: &[Spot], count: usize) -> Vec<Look> {
    struct Place {
        at: DVec3,
        look: Look,
        start: bool,
        sky: bool,
    }
    let start = |s: &Spot| {
        state.doc.scene().entities().iter().any(|(_, e)| {
            e.entity.classname.to_ascii_lowercase().starts_with("info_player")
                && e.entity.origin().is_some_and(|o| o.distance(s.floor) < 128.0)
        })
    };
    let (outside, rooms): (Vec<&Spot>, Vec<&Spot>) = spots.iter().partition(|s| s.sky);
    let both = !outside.is_empty() && !rooms.is_empty();
    // Looking everywhere costs time: judge an even choice of the places.
    let some = |list: &[&Spot]| -> Vec<Place> {
        let step = (list.len() / if both { 80 } else { 160 }).max(1);
        let place = |s: &&Spot| {
            let look = if both && s.sky { toward_a_room(state, s.eye(), &rooms) } else { best_look(state, s.eye()) };
            Place { at: s.floor, look, start: start(s), sky: s.sky }
        };
        list.iter().step_by(step).map(place).collect()
    };
    let mut places = some(&rooms);
    places.extend(some(&outside));
    let mut chosen: Vec<usize> = Vec::new();
    while chosen.len() < count.min(places.len()) {
        let sky = chosen.len() % 2 == 1;
        let score = |i: usize| {
            let p = &places[i];
            let apart = chosen.iter().map(|c| places[*c].at.distance(p.at)).fold(4096.0, f64::min);
            let turn = if both && p.sky != sky { 0.0 } else { 1.0 };
            let fit = apart * p.look.depth.max(32.0) * if p.start { 2.0 } else { 1.0 };
            if chosen.contains(&i) { -1.0 } else { fit * turn }
        };
        let Some(next) = (0..places.len()).max_by(|a, b| score(*a).total_cmp(&score(*b))) else { break };
        chosen.push(next);
    }
    let mut looks: Vec<Option<Look>> = places.into_iter().map(|p| Some(p.look)).collect();
    chosen.into_iter().filter_map(|i| looks[i].take()).collect()
}
