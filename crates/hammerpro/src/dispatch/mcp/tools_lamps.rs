//! Lamps with their light: a room is lit in one call, with the strength that its height asks for.

use glam::{DVec2, DVec3};
use hp_app::AppState;
use hp_editor::{EditError, ObjRef, SelectOp};
use hp_geom::parts::{Look, Part};
use hp_mcp::protocol::ToolResult;
use hp_vmf::Side;
use serde_json::json;

use super::semantic::*;
use super::spots;
use super::tools::{Args, MAX_NAME, R, args, edit, material_name};
use super::tools_entities::{check_name, new_keyvalues};
use super::tools_make::{brushes, known, object_look, opt_rgb};

const KINDS: [&str; 4] = ["panel", "tube", "round", "wall"];
const MAX_LAMPS: usize = 64;
/// Colors that lamps have, close to white.
const COLORS: [(&str, [u8; 3]); 6] = [
    ("warm", [255, 216, 160]),
    ("neutral", [255, 240, 220]),
    ("cool", [220, 240, 255]),
    ("lab", [200, 232, 245]),
    ("night", [120, 150, 200]),
    ("emergency", [255, 60, 40]),
];
/// What glows without lighting the map: the other materials of lights/ are lights for the compiler too.
const GLOW: &str = "lights/white";
/// The lamp hangs by its frame: how far its glass is from the ceiling.
const DEEP: f64 = 3.0;
/// How far in front of its glass the light starts.
const AHEAD: f64 = 9.0;

domain! { "lamps";
    hang_lamps: Edit, "Hang lamps and light a room",
        "Light a room in one call: lamps in regular rows on its ceiling, each a glowing panel in a frame with its light \
        entities, as strong as the height asks for. region is the inside of the room (min and max, like those of \
        build_layout); or at gives the places one by one, under a ceiling, or on a wall for the kind wall. level 1 is \
        a well lit room: 0.4 to 0.6 for a corridor or a store, 1.5 for a laboratory or an operating room. Call it \
        once per room with its own color and level, so that places differ, then bake_lighting and look_around.",
        {
            "region": region("Inside of the room to light."),
            "at": { "type": "array", "minItems": 1, "maxItems": MAX_LAMPS, "items": vec3("Place."),
                "description": "Places instead of region: points under a ceiling, or the middle of the back of a wall lamp." },
            "kind": choice("panel: 48x24 (default). tube: 64x8. round: 24 across. wall: a lamp on a wall, 8x24.", &KINDS),
            "yaw": number("Where a wall lamp looks, or the long side of the ceiling lamps (default: that of the room).", -360.0, 360.0),
            "size": vec2("[length, width] of the lamps."),
            "spacing": number("Longest distance between two lamps (default: one and a half times the height).", 32.0, 2048.0),
            "level": number("How bright, 1 for a well lit room (default 1).", 0.05, 10.0),
            "color": string("warm, neutral (default), cool, lab, night, emergency, or \"255 240 220\"."),
            "glass": string("Material that glows (default lights/white, which does not light the map by itself)."),
            "material": string("Material of the frames (default: the current material)."),
            "name": string("Name of the lights, only when something switches them: each name costs lightmaps."),
        }, [];
}

fn color(a: &Args<'_>) -> R<[u8; 3]> {
    let named = a.opt_str("color", 32)?.map_or(Some("neutral"), |c| Some(c.trim()).filter(|c| !c.contains(' ')));
    match named.and_then(|n| COLORS.iter().find(|c| c.0.eq_ignore_ascii_case(n))) {
        Some(c) => Ok(c.1),
        None => opt_rgb(a, "color")
            .map_err(|e| format!("{e}, or a name: {}", COLORS.map(|c| c.0).join(", ")))?
            .ok_or_else(|| "color is empty".to_owned()),
    }
}

/// Where lamps go in a row of some length, on whole units, so that the walls are half a step away.
fn row(from: f64, to: f64, step: f64) -> Vec<f64> {
    let n = ((to - from) / step).ceil().clamp(1.0, MAX_LAMPS as f64 + 1.0);
    (0..n as usize).map(|i| (from + (to - from) * (i as f64 + 0.5) / n).round()).collect()
}

/// A lamp around the origin, whose glass looks at +x, `size.x` along y and `size.y` along z.
fn lamp(size: DVec2, round: bool, l: &Look) -> R<Vec<Part>> {
    let (y, z) = (size.x / 2.0, size.y / 2.0);
    let edge = 1.5;
    if round {
        let bad = |e: hp_geom::GeomError| e.to_string();
        let disc =
            |to: f64, r: f64, m: &str| hp_geom::parts::cylinder(DVec3::ZERO, DVec3::X * to, [r, r], 16, m).map_err(bad);
        // The glass stands out of its frame: two cylinders cannot be cut into each other.
        let base = disc(DEEP - 1.0, y, &l.main)?;
        let glass =
            hp_geom::parts::cylinder(DVec3::X * (DEEP - 1.0), DVec3::X * DEEP, [y - edge, y - edge], 16, &l.main)
                .map_err(bad)?;
        return Ok(vec![base, glass.skin(DVec3::X, &l.glass, false)]);
    }
    let side = |min: [f64; 2], max: [f64; 2]| {
        Part::block(DVec3::new(0.0, min[0], min[1]), DVec3::new(DEEP + 1.0, max[0], max[1]), &l.main)
    };
    Ok(vec![
        Part::block(DVec3::new(0.0, -y, -z), DVec3::new(DEEP, y, z), &l.main).skin(DVec3::X, &l.glass, false),
        side([-y - edge, -z - edge], [-y, z + edge]),
        side([y, -z - edge], [y + edge, z + edge]),
        side([-y, -z - edge], [y, -z]),
        side([-y, z], [y, z + edge]),
    ])
}

/// Turns a lamp that looks at +x so that it looks down, its length along +y.
fn looking_down(parts: &mut [Part]) {
    for p in parts {
        for v in p.points.iter_mut().chain(p.skins.iter_mut().map(|s| &mut s.towards)) {
            *v = DVec3::new(v.z, v.y, -v.x);
        }
    }
}

/// The ceiling above a place, when a lamp of this half size lies flat on it.
fn ceiling(state: &AppState, from: DVec3, corners: [DVec2; 4], max: f64) -> Option<f64> {
    // A place may be given at the height of the ceiling itself.
    let from = from - DVec3::Z * 2.0;
    let up = |at: DVec3| spots::hit(state, at, DVec3::Z, max).filter(|h| h.normal.z < -0.99 && h.t > 1.0);
    let h = up(from)?;
    if spots::material_at(state, &h).is_some_and(|m| spots::is_sky(&m)) {
        return None;
    }
    let z = h.point.z;
    corners.iter().all(|c| up(from + c.extend(0.0)).is_some_and(|h| (h.point.z - z).abs() < 0.5)).then_some(z)
}

fn hang_lamps(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let kind = a.opt_enum("kind", &KINDS)?.unwrap_or_else(|| "panel".to_owned());
    let wall = kind == "wall";
    let size = opt_vec2(a, "size", 2.0, 1024.0)?.unwrap_or(match kind.as_str() {
        "tube" => DVec2::new(64.0, 8.0),
        "round" => DVec2::splat(24.0),
        "wall" => DVec2::new(8.0, 24.0),
        _ => DVec2::new(48.0, 24.0),
    });
    let level = a.opt_f64("level", 0.05, 10.0)?.unwrap_or(1.0);
    let rgb = color(a)?;
    let yaw = a.opt_f64("yaw", -360.0, 360.0)?;
    let name = a.opt_str("name", MAX_NAME)?.unwrap_or("").trim().to_owned();
    check_name(&name)?;
    let mut look = object_look(state, a)?;
    look.glass = match a.opt_str("glass", MAX_NAME)? {
        Some(m) => material_name(m)?,
        None => GLOW.to_owned(),
    };
    let region = spots::region_arg(a)?;
    let places: Option<Vec<DVec3>> = match a.get("at") {
        None => None,
        Some(v) => {
            let list = v.as_array().filter(|l| !l.is_empty() && l.len() <= MAX_LAMPS);
            let list = list.ok_or_else(|| format!("at must be a list of 1 to {MAX_LAMPS} places"))?;
            Some(list.iter().map(|p| args(&json!({ "at": p }), &["at"])?.vec3("at")).collect::<R<_>>()?)
        }
    };
    // Lamps closer to each other than usual each give less.
    let mut share = 1.0;
    let (places, along) = match (places, region) {
        (Some(_), Some(_)) | (None, None) => return Err("give region, or at".to_owned()),
        (None, Some(_)) if wall => return Err("a wall lamp takes at and yaw, not region".to_owned()),
        (Some(p), None) => (p, yaw.unwrap_or(0.0)),
        (None, Some(r)) => {
            let s = r.size();
            let along = yaw.unwrap_or(if s.y > s.x { 90.0 } else { 0.0 });
            let step = a.opt_f64("spacing", 32.0, 2048.0)?.unwrap_or((s.z * 1.5).clamp(96.0, 512.0));
            let eye = r.min.z + (s.z / 2.0).min(64.0);
            let (xs, ys) = (row(r.min.x, r.max.x, step), row(r.min.y, r.max.y, step));
            if xs.len() * ys.len() > MAX_LAMPS {
                return Err(format!(
                    "{} lamps are too many for one call ({MAX_LAMPS} at most): a larger spacing, or a smaller region",
                    xs.len() * ys.len()
                ));
            }
            share = (s.x * s.y / (xs.len() * ys.len()) as f64 / (s.z * 1.5).powi(2)).min(1.0);
            (xs.iter().flat_map(|x| ys.iter().map(move |y| DVec3::new(*x, *y, eye))).collect(), along)
        }
    };
    let mut body = lamp(size, kind == "round", &look)?;
    // The length of a ceiling lamp lies along yaw.
    let turn = if wall { along } else { along - 90.0 };
    let half = size / 2.0 + 1.5;
    if !wall {
        looking_down(&mut body);
    }
    let corners = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
        .map(|(x, y)| DVec2::from_angle(turn.to_radians()).rotate(DVec2::new(half.y * x, half.x * y)));
    let (sizes, mut notes) = known(state, &body.iter().collect::<Vec<_>>());
    let pixels = |m: &str| sizes.get(m).copied();
    let max_height = region.map_or(8192.0, |r| r.size().z + 64.0);
    let (mut skipped, mut next) = (Vec::new(), state.doc.peek_next_side_id());
    let mut lamps: Vec<(Vec<Vec<Side>>, DVec3)> = Vec::new();
    // The floor under all of them: a table under one lamp does not make it weaker than the others.
    let mut floor = region.map_or(f64::MAX, |r| r.min.z);
    for at in places {
        let spot = if wall { Some(at) } else { ceiling(state, at, corners, max_height).map(|z| at.with_z(z)) };
        let Some(spot) = spot else {
            skipped.push(at);
            continue;
        };
        if let Some(h) = spots::hit(state, spot - DVec3::Z * (DEEP + AHEAD), DVec3::NEG_Z, 8192.0) {
            floor = floor.min(h.point.z);
        }
        lamps.push((brushes(state, &body, (spot, turn), 0.25, &pixels, &mut next)?.0, spot));
    }
    if lamps.is_empty() {
        let other = if region.is_some() { "give at" } else { "give places under a flat ceiling, or kind wall" };
        return Err(format!("no place has a flat ceiling above it: a beam, a slope or the sky is there; {other}"));
    }
    let text = |brightness: f64| format!("{} {} {} {}", rgb[0], rgb[1], rgb[2], brightness.round().max(1.0));
    let set = |extra: &[(&str, String)]| -> Vec<(String, String)> {
        let named = (!name.is_empty()).then(|| ("targetname".to_owned(), name.clone()));
        let fade = ("_quadratic_attn".to_owned(), "1".to_owned());
        extra.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).chain([fade]).chain(named).collect()
    };
    let front = DVec2::from_angle(along.to_radians()).extend(0.0);
    let mut ready = Vec::with_capacity(lamps.len());
    for (solids, spot) in lamps {
        // The light that the floor gets falls with the square of the height.
        let height = if floor > spot.z { 128.0 } else { spot.z - floor };
        let far = (height / 224.0).powi(2) * share;
        let mut lights = Vec::new();
        if wall {
            let at = spot + front * (DEEP + AHEAD);
            lights.push((at, new_keyvalues(state, "light", set(&[("_light", text(110.0 * level))])), "light"));
        } else {
            // A cone for the pool on the floor, and a weaker one all around for the walls and the ceiling.
            let at = spot - DVec3::Z * (DEEP + AHEAD);
            let cone = set(&[
                ("_light", text(1080.0 * far * level)),
                ("angles", "-90 0 0".to_owned()),
                ("pitch", "-90".to_owned()),
                ("_inner_cone", "40".to_owned()),
                ("_cone", "80".to_owned()),
            ]);
            lights.push((at, new_keyvalues(state, "light_spot", cone), "light_spot"));
            let around = set(&[("_light", text(130.0 * far * level))]);
            // Lower under a high ceiling, which it would burn white around the lamp.
            let below = spot - DVec3::Z * (height / 8.0).clamp(16.0, 48.0);
            lights.push((below, new_keyvalues(state, "light", around), "light"));
        }
        ready.push((solids, lights));
    }
    let count = ready.len();
    let (lamp_ids, light_ids, group) = edit(state, "hang_lamps", |doc| {
        let (mut bodies, mut lights) = (Vec::new(), Vec::new());
        for (solids, entities) in ready {
            bodies.push(doc.create_brush_entity("func_detail", &[], solids)?);
            for (at, kv, class) in entities {
                lights.push(doc.create_point_entity(class, at, &kv)?);
            }
        }
        let all: Vec<ObjRef> = bodies.iter().chain(&lights).map(|id| ObjRef::Entity(*id)).collect();
        let group = doc.group(&all)?;
        doc.select(&all, SelectOp::Replace);
        Ok::<_, EditError>((bodies, lights, group))
    })?;
    let mut out = json!({ "lamps": count, "lamp_ids": lamp_ids, "light_ids": light_ids, "group_id": group });
    if !skipped.is_empty() {
        out["skipped"] = json!(skipped.iter().map(|p| super::tools_place::p3(*p)).collect::<Vec<_>>());
        notes.push("skipped places have no flat ceiling above them (a beam, a slope, a hole, the sky)".to_owned());
    }
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    Ok(ToolResult::json(out))
}

#[cfg(test)]
mod tests {
    use super::super::semantic_tests::{err, ok};
    use super::*;
    use serde_json::Value;

    /// A room of 512 by 256, 128 high, far from the sample map.
    fn room(s: &mut AppState) -> Value {
        let (min, max) = (json!([4000, 0, 0]), json!([4512, 256, 128]));
        let rooms = json!([{ "name": "lab", "min": min, "max": max, "floor": "custom/f", "walls": "custom/w" }]);
        ok(s, "build_layout", json!({ "rooms": rooms }));
        json!({ "min": min, "max": max })
    }

    fn lights(s: &AppState, r: &Value) -> Vec<hp_vmf::Entity> {
        let ids = r["light_ids"].as_array().unwrap();
        ids.iter().map(|i| s.doc.scene().entity(i.as_u64().unwrap() as u32).unwrap().entity.clone()).collect()
    }

    #[test]
    fn a_room_is_lit_from_its_ceiling() {
        let mut s = hp_app::testing::test_state();
        let inside = room(&mut s);
        let before = s.doc.history_len().0;
        let r = ok(&mut s, "hang_lamps", json!({ "region": inside, "color": "cool", "material": "custom/w" }));
        assert_eq!((s.doc.history_len().0, s.doc.undo_label()), (before + 1, Some("MCP: hang_lamps")));
        // One every 192 at most: three along the room, two across it.
        assert_eq!((&r["lamps"], r.get("skipped")), (&json!(6), None), "{r}");
        let all = lights(&s, &r);
        let (cone, around) = (&all[0], &all[1]);
        // Half a step from the walls, 12 under the ceiling, weaker than under a ceiling at 224 and than lamps farther apart.
        assert_eq!((cone.get("origin"), cone.get("_light")), (Some("4085 64 116"), Some("220 240 255 209")));
        assert_eq!((cone.get("angles"), cone.get("_cone")), (Some("-90 0 0"), Some("80")));
        assert_eq!((around.classname.as_str(), around.get("_light")), ("light", Some("220 240 255 25")));
        assert!(all.iter().all(|e| e.get("_quadratic_attn") == Some("1") && e.get("targetname").is_none()));
        // The glass looks down, 3 under the ceiling, and its length goes along the room.
        let scene = s.doc.scene();
        let lamp = r["lamp_ids"][0].as_u64().unwrap() as u32;
        let mut glass = Vec::new();
        for id in scene.entity_solid_ids(lamp) {
            let n = scene.solid(id).unwrap();
            for f in &n.geom.faces {
                if n.solid.sides[f.side_index].material.eq_ignore_ascii_case(GLOW) {
                    glass.push((f.normal(), f.center(), scene.solid_bounds(id).unwrap().size()));
                }
            }
        }
        assert_eq!(glass.len(), 1);
        let (normal, center, size) = glass[0];
        assert!(normal.z < -0.99 && (center.z - 125.0).abs() < 0.01, "{normal} {center}");
        assert!((size - DVec3::new(48.0, 24.0, 3.0)).length() < 0.01, "{size}");
    }

    #[test]
    fn a_lamp_needs_a_flat_ceiling() {
        let mut s = hp_app::testing::test_state();
        let inside = room(&mut s);
        ok(&mut s, "create_brush", json!({ "min": [4052, 0, 112], "max": [4068, 256, 128], "material": "custom/w" }));
        let r = ok(&mut s, "hang_lamps", json!({ "region": inside, "kind": "round" }));
        assert_eq!((&r["lamps"], r.get("skipped")), (&json!(6), None), "the beam is beside them: {r}");
        let r = ok(&mut s, "hang_lamps", json!({ "at": [[4060, 64, 40], [4300, 64, 40]], "name": "two" }));
        assert_eq!((&r["lamps"], r["skipped"].as_array().unwrap().len()), (&json!(1), 1), "{r}");
        assert!(lights(&s, &r).iter().all(|e| e.get("targetname") == Some("two")));
        // A table under one lamp changes nothing for it.
        ok(&mut s, "create_brush", json!({ "min": [4280, 170, 0], "max": [4320, 210, 40], "material": "custom/w" }));
        let r = ok(&mut s, "hang_lamps", json!({ "at": [[4300, 190, 60], [4460, 190, 60]] }));
        let all = lights(&s, &r);
        assert_eq!((all[0].get("_light"), all[0].get("_light")), (Some("255 240 220 353"), all[2].get("_light")));
        // Outside of the room there is no ceiling at all.
        assert!(err(&mut s, "hang_lamps", json!({ "at": [[9000, 0, 0]] })).contains("flat ceiling"));
    }

    #[test]
    fn a_wall_lamp_shines_away_from_its_wall() {
        let mut s = hp_app::testing::test_state();
        room(&mut s);
        let ask = json!({ "kind": "wall", "at": [[4000, 128, 80]], "yaw": 0, "level": 2, "color": "255 200 150" });
        let r = ok(&mut s, "hang_lamps", ask);
        let all = lights(&s, &r);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].get("origin"), all[0].get("_light")), (Some("4012 128 80"), Some("255 200 150 220")));
        let whole = json!({ "min": [4000, 0, 0], "max": [4512, 256, 128] });
        assert!(err(&mut s, "hang_lamps", json!({ "kind": "wall", "region": whole })).contains("takes at and yaw"));
        assert!(err(&mut s, "hang_lamps", json!({ "region": whole, "spacing": 32 })).contains("too many"));
        assert!(err(&mut s, "hang_lamps", json!({ "region": whole, "color": "pinkish" })).contains("emergency"));
        assert!(err(&mut s, "hang_lamps", json!({})).contains("region, or at"));
    }
}
