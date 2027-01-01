use glam::DVec3;
use hp_app::AppState;
use hp_editor::{EditError, ObjRef, Owner, SelectOp};
use hp_geom::Aabb;
use hp_geom::layout::{Board, Layout, Opening, Room};
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, MAX_NAME, R, args, bounds_json, edit, material_name, material_warning, v3};

const MAX_ROOMS: usize = 64;
const MAX_OPENINGS: usize = 256;
/// The Source engine compiles nothing beyond this.
const WORLD: f64 = 16_384.0;
const SKY: &str = "tools/toolsskybox";
const DOOR_MODEL: &str = "models/props_doors/door01_dynamic.mdl";
/// The leaf of the door models of the game: the origin is on the hinge, at half the height.
const LEAF: [f64; 2] = [48.0, 108.0];

fn board(description: &str) -> Value {
    let mut b = object(
        json!({ "material": string("Material."), "size": number("Width of the board.", 1.0, 64.0), "depth": number("How far it stands out.", 0.5, 32.0) }),
        &["material"],
    );
    b["description"] = json!(description);
    b
}

domain! { "layout";
    build_layout: Edit, "Build a floor plan",
        "Build whole rooms at once, sealed and exact: give each room as the box of air inside it (leave a wall \
        thickness, 16 by default, between two rooms) and the openings between rooms. Walls, floors and ceilings are \
        made around the air without gap or overlap, each face with the material of the room it shows, textures \
        starting on the floor of the room, nodraw outside; walls between two rooms are shared. kind door hangs a \
        working prop_door_rotating, doorway and window are open (glass is yours to add), full opens the whole \
        shared wall, hatch goes through a floor. Overlapping rooms open into each other (L and T shapes). Everything \
        is one undo step and one group; boards are func_detail. The answer gives the exact box of every opening. \
        dry_run checks the plan without building.",
        {
            "rooms": {
                "type": "array", "minItems": 1, "maxItems": MAX_ROOMS,
                "items": object(json!({
                    "name": string("Name used by the openings."),
                    "min": vec3("Lowest corner of the air."), "max": vec3("Highest corner of the air."),
                    "floor": string("Material."), "walls": string("Material."),
                    "ceiling": string("Material, or sky for an outdoor room."),
                    "chamfer": number("Cut the vertical corners by this length.", 0.0, 512.0),
                    "trims": boolean("false: no baseboard and no crown here."),
                }), &["name", "min", "max"]),
                "description": "The rooms.",
            },
            "openings": {
                "type": "array", "maxItems": MAX_OPENINGS,
                "items": object(json!({
                    "between": strings("The two rooms.", 2),
                    "kind": choice("Default doorway. Sizes: door 48x108, double_door 96x108, doorway 64x112, window 64x48 at 40 from the floor, hatch 96x96.", &["door", "double_door", "doorway", "window", "full", "hatch"]),
                    "at": json!({ "description": "World coordinate of the middle along the wall ([x, y] for a hatch). Default: the middle of the shared wall." }),
                    "width": number("Width (along x for a hatch).", 1.0, 8192.0),
                    "height": number("Height (along y for a hatch).", 1.0, 8192.0),
                    "sill": number("Height of the lower edge above the higher floor.", 0.0, 8192.0),
                    "arch": boolean("Round the top."),
                    "frame": boolean("false: no frame."),
                }), &["between"]),
                "description": "The openings.",
            },
            "floor": string("Floor material of the rooms that give none."),
            "walls": string("Wall material of the rooms that give none (default: the current material)."),
            "ceiling": string("Ceiling material of the rooms that give none."),
            "reveal": string("Material inside the openings (default: the frame material, else the walls)."),
            "frame": board("Frame around every opening but full and hatch, both sides (size 6, depth 2)."),
            "baseboard": board("Board at the foot of the walls (size 6, depth 1)."),
            "crown": board("Board under the ceiling (size 6, depth 3), not under a sky."),
            "wall": number("Wall thickness (default 16).", 1.0, 512.0),
            "texture_scale": number("Texture scale (default 0.25).", 0.01, 16.0),
            "door_model": string("Door leaf, 48x108 (default models/props_doors/door01_dynamic.mdl)."),
            "dry_run": boolean("Check the plan and return the boxes without building."),
        }, ["rooms"];
}

fn whole(what: &str, v: DVec3) -> R<DVec3> {
    if (v - v.round()).abs().max_element() > 1e-6 {
        return Err(format!("{what}: use whole units (got {})", hp_vmf::fmt_vec3(v)));
    }
    Ok(v.round())
}

fn surface(a: &Args<'_>, key: &str) -> R<Option<String>> {
    a.opt_str(key, MAX_NAME)?
        .map(|m| if m.trim().eq_ignore_ascii_case("sky") { Ok(SKY.to_owned()) } else { material_name(m) })
        .transpose()
}

fn board_arg(a: &Args<'_>, key: &str, size: f64, depth: f64) -> R<Option<Board>> {
    let Some(v) = a.get(key) else { return Ok(None) };
    let b = args(v, &["material", "size", "depth"]).map_err(|e| format!("{key}: {e}"))?;
    Ok(Some(Board {
        material: material_name(b.str("material", MAX_NAME)?).map_err(|e| format!("{key}: {e}"))?,
        size: b.opt_f64("size", 1.0, 64.0)?.unwrap_or(size),
        depth: b.opt_f64("depth", 0.5, 32.0)?.unwrap_or(depth),
    }))
}

fn list<'a>(a: &Args<'a>, key: &str, max: usize) -> R<&'a [Value]> {
    match a.map.get(key).filter(|v| !v.is_null()) {
        None => Ok(&[]),
        Some(Value::Array(l)) if l.len() <= max => Ok(l),
        Some(_) => Err(format!("{key} must be a list of at most {max} items")),
    }
}

struct Cut {
    between: [String; 2],
    kind: String,
}

struct Plan {
    names: Vec<String>,
    layout: Layout,
    cuts: Vec<Cut>,
    notes: Vec<String>,
}

fn rooms(state: &AppState, a: &Args<'_>) -> R<(Vec<String>, Vec<Room>)> {
    let base = [surface(a, "floor")?, surface(a, "walls")?, surface(a, "ceiling")?];
    let walls = base[1].clone().unwrap_or_else(|| state.current_material.clone());
    let or_walls = |own: Option<String>, i: usize, w: &str| own.or_else(|| base[i].clone()).unwrap_or(w.to_owned());
    let (baseboard, crown) = (board_arg(a, "baseboard", 6.0, 1.0)?, board_arg(a, "crown", 6.0, 3.0)?);
    let (mut names, mut out) = (Vec::new(), Vec::new());
    for (i, v) in list(a, "rooms", MAX_ROOMS)?.iter().enumerate() {
        let at = |e: String| format!("rooms[{i}]: {e}");
        let r = args(v, &["name", "min", "max", "floor", "walls", "ceiling", "chamfer", "trims"]).map_err(at)?;
        let name = r.str("name", 64).map_err(at)?.trim().to_owned();
        let at = |e: String| format!("room \"{name}\": {e}");
        if name.is_empty() || names.contains(&name) {
            return Err(at("every room needs its own name".to_owned()));
        }
        let air = Aabb::new(
            whole("min", r.vec3("min").map_err(at)?).map_err(at)?,
            whole("max", r.vec3("max").map_err(at)?).map_err(at)?,
        );
        let size = air.size();
        if size.min_element() < 8.0 {
            return Err(at(format!("the box is {} units: at least 8 on every axis", hp_vmf::fmt_vec3(size))));
        }
        let own = surface(&r, "walls").map_err(at)?.unwrap_or_else(|| walls.clone());
        let ceiling = or_walls(surface(&r, "ceiling").map_err(at)?, 2, &own);
        let chamfer = r.opt_f64("chamfer", 0.0, 512.0).map_err(at)?.unwrap_or(0.0).round();
        if chamfer * 2.0 > size.x.min(size.y) - 8.0 {
            return Err(at(format!("a chamfer of {chamfer} leaves no wall")));
        }
        let trims = r.opt_bool("trims").map_err(at)?.unwrap_or(true);
        out.push(Room {
            air,
            floor: or_walls(surface(&r, "floor").map_err(at)?, 0, &own),
            chamfer,
            baseboard: baseboard.clone().filter(|b| trims && b.size < size.z),
            crown: crown.clone().filter(|b| trims && ceiling != SKY && b.size < size.z),
            walls: own,
            ceiling,
        });
        names.push(name);
    }
    if out.is_empty() {
        return Err("rooms is empty".to_owned());
    }
    Ok((names, out))
}

/// The box of an opening between two rooms, the low room first.
fn place(a: &Args<'_>, kind: &str, names: &[String], rooms: &[Room], pair: [usize; 2]) -> R<([usize; 2], usize, Aabb)> {
    let [p, q] = pair.map(|i| rooms[i].air);
    let gap = |i: usize| p.min[i].max(q.min[i]) - p.max[i].min(q.max[i]);
    let hatch = kind == "hatch";
    let shared = |i: usize| (0..3).filter(|j| *j != i).all(|j| gap(j) < 0.0);
    let Some(axis) = (if hatch { vec![2] } else { vec![0, 1] }).into_iter().find(|i| gap(*i) > 0.0 && shared(*i))
    else {
        let [x, y, z] = [gap(0), gap(1), gap(2)];
        return Err(if x < 0.0 && y < 0.0 && z < 0.0 {
            "the rooms overlap, they are already open into each other".to_owned()
        } else if hatch {
            "a hatch needs one room above the other".to_owned()
        } else if x <= 0.0 && y <= 0.0 && z <= 0.0 {
            "the rooms touch: leave a wall thickness between them".to_owned()
        } else {
            format!(
                "the rooms do not face each other across a wall (distance on x {x}, y {y}, z {z}; one of x and y must be above 0, the rest below)"
            )
        });
    };
    let order = if p.min[axis] < q.min[axis] { pair } else { [pair[1], pair[0]] };
    let (low, high) = (&rooms[order[0]], &rooms[order[1]]);
    let mut lo = low.air.min.max(high.air.min);
    let mut hi = low.air.max.min(high.air.max);
    (lo[axis], hi[axis]) = (low.air.max[axis], high.air.min[axis]);
    // The cut corners of a room are not a wall one can open.
    let across: &[usize] = if hatch { &[0, 1] } else { &[1 - axis] };
    for j in across {
        for r in [low, high] {
            lo[*j] = lo[*j].max(r.air.min[*j] + r.chamfer);
            hi[*j] = hi[*j].min(r.air.max[*j] - r.chamfer);
        }
    }
    let (w, h, s) = match kind {
        "door" => (LEAF[0], LEAF[1], 0.0),
        "double_door" => (LEAF[0] * 2.0, LEAF[1], 0.0),
        "window" => (64.0, 48.0, 40.0),
        "hatch" => (96.0, 96.0, 0.0),
        "full" => (hi[across[0]] - lo[across[0]], hi.z - lo.z, 0.0),
        _ => (64.0, 112.0, 0.0),
    };
    let width = a.opt_f64("width", 1.0, 8192.0)?.unwrap_or(w).round();
    let height = a.opt_f64("height", 1.0, 8192.0)?.unwrap_or(h).round();
    let sill = a.opt_f64("sill", 0.0, 8192.0)?.unwrap_or(s).round();
    let at: Vec<Option<f64>> = match a.get("at") {
        None => vec![None; 2],
        Some(Value::Number(n)) if !hatch => vec![n.as_f64()],
        Some(Value::Array(l)) if hatch && l.len() == 2 => l.iter().map(Value::as_f64).collect(),
        Some(_) => return Err(format!("at must be {}", if hatch { "[x, y]" } else { "one number" })),
    };
    let names = format!("{} and {}", names[order[0]], names[order[1]]);
    for (k, j) in across.iter().enumerate() {
        let (from, to) = (lo[*j], hi[*j]);
        let size = if k == 0 { width } else { height };
        let axis_name = ["x", "y"][*j];
        if size > to - from {
            return Err(format!("{size} wide does not fit: {names} share {axis_name} {from} to {to}"));
        }
        let start = match at[k] {
            Some(c) => (c - size / 2.0).round(),
            None => {
                let c = (from + to - size) / 2.0;
                let on_grid = (c / 8.0).round() * 8.0;
                if on_grid >= from && on_grid + size <= to { on_grid } else { c.floor().max(from) }
            }
        };
        if start < from || start + size > to {
            let (a, b) = (from + size / 2.0, to - size / 2.0);
            return Err(format!("at {axis_name} {} it leaves the shared wall: use {a} to {b}", start + size / 2.0));
        }
        (lo[*j], hi[*j]) = (start, start + size);
    }
    if !hatch {
        let (floor, ceiling) = (lo.z, hi.z);
        lo.z = floor + sill;
        if kind != "full" || a.get("height").is_some() {
            hi.z = lo.z + height;
        }
        if hi.z > ceiling || hi.z - lo.z < 1.0 {
            return Err(format!(
                "a height of {height} with a sill of {sill} does not fit: {names} share z {floor} to {ceiling}"
            ));
        }
    }
    Ok((order, axis, Aabb::new(lo, hi)))
}

fn plan(state: &AppState, a: &Args<'_>) -> R<Plan> {
    let (names, rooms) = rooms(state, a)?;
    let frame = board_arg(a, "frame", 6.0, 2.0)?;
    let reveal = surface(a, "reveal")?;
    let (mut openings, mut cuts): (Vec<Opening>, Vec<Cut>) = (Vec::new(), Vec::new());
    const KINDS: [&str; 6] = ["door", "double_door", "doorway", "window", "full", "hatch"];
    for (i, v) in list(a, "openings", MAX_OPENINGS)?.iter().enumerate() {
        let at = |e: String| format!("openings[{i}]: {e}");
        let keys = ["between", "kind", "at", "width", "height", "sill", "arch", "frame"];
        let o = args(v, &keys).map_err(at)?;
        let between = o.strings("between", 2).map_err(at)?;
        let mut pair = [0; 2];
        if between.len() != 2 || between[0].trim() == between[1].trim() {
            return Err(at("between must name two rooms".to_owned()));
        }
        for (slot, name) in pair.iter_mut().zip(&between) {
            *slot = names
                .iter()
                .position(|n| n == name.trim())
                .ok_or_else(|| at(format!("no room \"{name}\" (rooms: {})", names.join(", "))))?;
        }
        let at = |e: String| format!("openings[{i}] ({} - {}): {e}", between[0], between[1]);
        let kind = o.opt_enum("kind", &KINDS).map_err(at)?.unwrap_or_else(|| "doorway".to_owned());
        let (order, axis, air) = place(&o, &kind, &names, &rooms, pair).map_err(at)?;
        if let Some(k) = openings.iter().position(|x| x.air.intersects(&air)) {
            return Err(at(format!("it touches openings[{k}]: move one with at")));
        }
        let framed = axis < 2 && kind != "full" && o.opt_bool("frame").map_err(at)?.unwrap_or(true);
        let frame = frame.clone().filter(|_| framed);
        let reveal = reveal
            .clone()
            .or_else(|| frame.as_ref().map(|f| f.material.clone()))
            .unwrap_or_else(|| rooms[order[0]].walls.clone());
        let arch = axis < 2 && o.opt_bool("arch").map_err(at)?.unwrap_or(false);
        if arch && kind.ends_with("door") {
            return Err(at("a door leaf is square: use kind doorway with arch".to_owned()));
        }
        openings.push(Opening { rooms: order, axis, air, arch, reveal, frame });
        cuts.push(Cut { between: order.map(|r| names[r].clone()), kind });
    }
    let wall = a.opt_f64("wall", 1.0, 512.0)?.unwrap_or(16.0).round();
    for (n, r) in names.iter().zip(&rooms) {
        if r.air.min.min_element() - wall < -WORLD || r.air.max.max_element() + wall > WORLD {
            return Err(format!("room \"{n}\" leaves the world: the walls included, stay within {WORLD} units"));
        }
    }
    let tex_scale = a.opt_f64("texture_scale", 0.01, 16.0)?.unwrap_or(0.25);
    let mut notes = Vec::new();
    unreachable(&names, &rooms, &openings, &mut notes);
    Ok(Plan { names, layout: Layout { rooms, openings, wall, tex_scale }, cuts, notes })
}

/// Tells which rooms nobody can walk into from the first one.
fn unreachable(names: &[String], rooms: &[Room], openings: &[Opening], notes: &mut Vec<String>) {
    let mut seen = vec![false; rooms.len()];
    let mut next = vec![0];
    while let Some(i) = next.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        next.extend((0..rooms.len()).filter(|j| {
            !seen[*j]
                && (rooms[i].air.intersects(&rooms[*j].air)
                    || openings.iter().any(|o| o.rooms == [i, *j] || o.rooms == [*j, i]))
        }));
    }
    let lost: Vec<&str> = names.iter().zip(&seen).filter(|(_, s)| !**s).map(|(n, _)| n.as_str()).collect();
    if !lost.is_empty() {
        notes.push(format!("no opening leads from {} to: {}", names[0], lost.join(", ")));
    }
}

/// The hinge and the angle of the leaves that close a door.
fn leaves(o: &Opening, double: bool) -> Vec<(DVec3, f64)> {
    let j = 1 - o.axis;
    let mut hinge = (o.air.min + o.air.max) / 2.0;
    hinge.z = o.air.min.z + LEAF[1] / 2.0;
    let yaw = if j == 0 { 0.0 } else { 90.0 };
    let at = |v: f64| {
        let mut p = hinge;
        p[j] = v;
        p
    };
    let mut out = vec![(at(o.air.min[j]), yaw)];
    if double {
        out.push((at(o.air.max[j]), yaw + 180.0));
    }
    out
}

fn build_layout(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut p = plan(state, a)?;
    let brushes = p.layout.build().map_err(|e| e.to_string())?;
    let mut names: Vec<&str> = [&brushes.structure, &brushes.frames, &brushes.trims]
        .into_iter()
        .flatten()
        .flatten()
        .map(|s| s.material.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    p.notes.extend(names.iter().filter_map(|m| material_warning(state, m)));
    let model = match a.opt_str("door_model", MAX_NAME)? {
        Some(m) => m.trim().replace('\\', "/").to_ascii_lowercase(),
        None => DOOR_MODEL.to_owned(),
    };
    let mut doors: Vec<(usize, DVec3, f64)> = Vec::new();
    for (i, (o, c)) in p.layout.openings.iter().zip(&p.cuts).enumerate() {
        let double = c.kind == "double_door";
        if !double && c.kind != "door" {
            continue;
        }
        let size = o.air.size();
        if size[1 - o.axis] != LEAF[0] * if double { 2.0 } else { 1.0 } || size.z != LEAF[1] {
            p.notes.push(format!("openings[{i}] has no door leaf: the model only closes {} x {}", LEAF[0], LEAF[1]));
            continue;
        }
        doors.extend(leaves(o, double).into_iter().map(|(at, yaw)| (i, at, yaw)));
    }
    let known = state.assets.models().iter().any(|m| m.name.eq_ignore_ascii_case(&model));
    if !doors.is_empty() && state.assets.status() == hp_app::state::AssetStatus::Ready && !known {
        p.notes.push(format!("no door was hung: the model {model} is not in the game content (search_models)"));
        doors.clear();
    }
    let counts = json!({ "world": brushes.structure.len(), "detail": brushes.frames.len() + brushes.trims.len() });
    let mut door_ids = vec![Vec::new(); p.cuts.len()];
    let mut group = None;
    if !a.opt_bool("dry_run")?.unwrap_or(false) {
        let base = super::tools_entities::fgd_defaults(state, "prop_door_rotating");
        group = Some(edit(state, "build_layout", |doc| {
            let mut objs: Vec<ObjRef> =
                doc.create_solids(brushes.structure, Owner::World)?.into_iter().map(ObjRef::Solid).collect();
            for solids in [brushes.frames, brushes.trims] {
                if !solids.is_empty() {
                    objs.push(ObjRef::Entity(doc.create_brush_entity("func_detail", &[], solids)?));
                }
            }
            for (i, at, yaw) in &doors {
                let mut kv = base.clone();
                for (k, v) in [("model", model.clone()), ("angles", format!("0 {yaw} 0")), ("hardware", "1".to_owned())]
                {
                    kv.retain(|(x, _)| !x.eq_ignore_ascii_case(k));
                    kv.push((k.to_owned(), v));
                }
                let id = doc.create_point_entity("prop_door_rotating", *at, &kv)?;
                door_ids[*i].push(id);
                objs.push(ObjRef::Entity(id));
            }
            let group = doc.group(&objs)?;
            doc.select(&objs, SelectOp::Replace);
            Ok::<_, EditError>(group)
        })?);
    }
    let rooms: Vec<Value> = p
        .names
        .iter()
        .zip(&p.layout.rooms)
        .map(|(n, r)| json!({ "name": n, "size": v3(r.air.size()), "center": v3((r.air.min + r.air.max) / 2.0) }))
        .collect();
    let openings: Vec<Value> = p
        .cuts
        .iter()
        .zip(&p.layout.openings)
        .zip(&door_ids)
        .map(|((c, o), ids)| {
            let mut v = json!({ "between": c.between, "kind": c.kind, "box": bounds_json(Some(o.air)) });
            if !ids.is_empty() {
                v["door_ids"] = json!(ids);
            }
            v
        })
        .collect();
    let mut out = json!({ "brushes": counts, "rooms": rooms, "openings": openings });
    match group {
        Some(g) => out["group_id"] = json!(g),
        None => out["dry_run"] = json!(true),
    }
    if !p.notes.is_empty() {
        out["notes"] = json!(p.notes);
    }
    Ok(ToolResult::json(out))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{err, ok};

    fn flat() -> serde_json::Value {
        json!({
            "rooms": [
                { "name": "hall", "min": [0, 0, 0], "max": [384, 256, 144], "chamfer": 32 },
                { "name": "office", "min": [400, 0, 0], "max": [656, 256, 128], "walls": "custom/office" },
                { "name": "yard", "min": [0, 272, 0], "max": [656, 700, 400], "ceiling": "sky" },
            ],
            "openings": [
                { "between": ["office", "hall"], "kind": "door" },
                { "between": ["hall", "yard"], "arch": true },
                { "between": ["office", "yard"], "kind": "window", "at": 528 },
            ],
            "frame": { "material": "custom/frame" },
            "baseboard": { "material": "custom/wood" },
            "crown": { "material": "custom/wood" },
        })
    }

    #[test]
    fn a_plan_becomes_a_sealed_group_in_one_undo_step() {
        let mut s = hp_app::testing::test_state();
        let before = s.doc.stats().solids;
        let dry = {
            let mut p = flat();
            p["dry_run"] = json!(true);
            ok(&mut s, "build_layout", p)
        };
        assert_eq!((s.doc.stats().solids, dry["dry_run"].as_bool()), (before, Some(true)));
        let r = ok(&mut s, "build_layout", flat());
        assert_eq!(r["openings"], json!(dry["openings"]).clone(), "doors are only listed when hung");
        assert_eq!(r["openings"][0]["box"], json!({ "min": [384.0, 104.0, 0.0], "max": [400.0, 152.0, 108.0] }));
        assert_eq!(r["openings"][0]["between"], json!(["hall", "office"]), "the low side first");
        assert_eq!(r["openings"][2]["box"], json!({ "min": [496.0, 256.0, 40.0], "max": [560.0, 272.0, 88.0] }));
        let made = r["brushes"]["world"].as_u64().unwrap() + r["brushes"]["detail"].as_u64().unwrap();
        assert_eq!(s.doc.stats().solids, before + made as usize);
        assert_eq!(s.doc.undo_label(), Some("MCP: build_layout"));
        assert!(r["group_id"].as_u64().is_some());
        ok(&mut s, "undo", json!({}));
        assert_eq!(s.doc.stats().solids, before);
    }

    #[test]
    fn mistakes_are_explained_with_what_would_fit() {
        let mut s = hp_app::testing::test_state();
        let mut wrong = |path: &str, v: serde_json::Value| {
            let mut p = flat();
            *p.pointer_mut(path).unwrap() = v;
            err(&mut s, "build_layout", p)
        };
        let e = wrong("/openings/2/at", json!(20));
        assert!(e.contains("use 432 to 624"), "{e}");
        assert!(wrong("/openings/0/between", json!(["hall", "attic"])).contains("rooms: hall, office, yard"));
        let e = wrong("/openings/1", json!({ "between": ["hall", "yard"], "height": 300 }));
        assert!(e.contains("share z 0 to 144"), "{e}");
        assert!(wrong("/openings/0/kind", json!("hatch")).contains("above the other"));
        assert!(wrong("/rooms/1/min", json!([384, 0, 0])).contains("touch"));
        assert!(wrong("/rooms/1/min", json!([400.5, 0, 0])).contains("whole units"));
        assert!(wrong("/rooms/2/max", json!([656, 700, 16380])).contains("world"));
        assert!(wrong("/rooms/1/name", json!("hall")).contains("own name"));
    }

    #[test]
    fn rooms_without_a_way_in_are_reported() {
        let mut s = hp_app::testing::test_state();
        let mut p = flat();
        p["openings"].as_array_mut().unwrap().truncate(1);
        let r = ok(&mut s, "build_layout", p);
        assert!(r["notes"].to_string().contains("no opening leads from hall to: yard"), "{r}");
    }
}
