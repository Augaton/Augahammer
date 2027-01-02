use glam::DVec3;
use hp_app::AppState;
use hp_editor::{EditError, ObjRef, Owner, SelectOp};
use hp_geom::Aabb;
use hp_geom::cave::{Cave, CaveRock, Mound};
use hp_geom::layout::{Board, Layout, Opening, Outside, Pit, Room};
use hp_mcp::protocol::ToolResult;
use hp_tools_mesh::terrain::generate::{GenOptions, new_terrain};
use hp_tools_mesh::terrain::{Hole, TileSetup, create};
use serde_json::{Value, json};

use super::semantic::*;
use super::tools::{Args, MAX_NAME, R, args, bounds_json, edit, material_name, material_warning, undo_label, v3};

const MAX_ROOMS: usize = 64;
const MAX_OPENINGS: usize = 256;
/// The Source engine compiles nothing beyond this.
const WORLD: f64 = 16_384.0;
const SKY: &str = "tools/toolsskybox";
const NODRAW: &str = "tools/toolsnodraw";
const OUTSIDE: &str = "outside";
const SIDES: [&str; 4] = ["-x", "+x", "-y", "+y"];
/// Rock is large and matt: coarse light saves a lot of memory.
const ROCK_LIGHTMAP: i32 = 32;
const DOOR_MODEL: &str = "models/props_c17/door01_left.mdl";
/// The leaf of the door models of the game: the origin is on the hinge, at half the height.
const LEAF: [f64; 2] = [48.0, 108.0];

fn with_text(mut schema: Value, description: &str) -> Value {
    schema["description"] = json!(description);
    schema
}

fn board(description: &str) -> Value {
    let b = object(
        json!({ "material": string("Material."), "size": number("Width of the board.", 1.0, 64.0), "depth": number("How far it stands out.", 0.5, 32.0) }),
        &["material"],
    );
    with_text(b, description)
}

domain! { "layout";
    build_layout: Edit, "Build a floor plan",
        "Build whole rooms at once, sealed and exact: give each room as the box of air inside it (leave a wall \
        thickness, 16 by default, between two rooms) and the openings between rooms. Walls, floors and ceilings are \
        made around the air without gap or overlap, each face with the material of the room it shows, textures \
        starting on the floor of the room, nodraw outside; walls between two rooms are shared. kind door hangs a \
        working prop_door_rotating, doorway and window are open (glass closes the windows), full opens the whole \
        shared wall, hatch goes through a floor. Overlapping rooms open into each other (L and T shapes). Everything \
        is one undo step and one group; boards are func_detail. The answer gives the exact box of every opening. \
        outside puts the rooms in the open air, as a building with its facades and its roof on a ground under the sky; \
        an opening between a room and \"outside\" names the side of the room; its terrain raises hills around the yard. \
        cave turns a room into a natural cavern of rock around its openings. \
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
                    "cave": with_text(
                        object(json!({
                            "material": string("Rock (default: the walls). One with $seamless_scale is not stretched on steep parts, like nature/blendrockdirt_tunnel03a."),
                            "depth": number("How far the rock comes out (default: an eighth of the smallest size).", 4.0, 2048.0),
                            "roughness": number("0 smooth, 1 jagged (default 0.5).", 0.0, 1.0),
                            "stalactites": integer("How many hang from the ceiling (default: by its area).", 0, 400),
                            "mounds": { "type": "array", "maxItems": 32, "description": "Hills on the floor, flat on top, to stand a pylon or a building on.",
                                "items": object(json!({
                                    "at": vec3("Middle of the top."), "radius": number("Of the flat top (default 96).", 8.0, 4096.0),
                                    "slope": number("Units down per unit away (default 1.5).", 0.05, 16.0),
                                }), &["at"]) },
                            "clear": { "type": "array", "maxItems": 64, "description": "Boxes the rock never enters, like the way of a cabin.",
                                "items": object(json!({ "min": vec3("Lowest corner."), "max": vec3("Highest corner.") }), &["min", "max"]) },
                            "tile": number("Width of a displacement (default: from the depth).", 32.0, 1024.0),
                            "seed": integer("Another seed makes another cave (default: a new one each call).", 0, i64::from(u32::MAX)),
                        }), &[]),
                        "Covers the room with natural rock made of displacements; its openings stay flush and free, the rooms behind them are the tunnels and buildings. {} takes the defaults.",
                    ),
                }), &["name", "min", "max"]),
                "description": "The rooms.",
            },
            "openings": {
                "type": "array", "maxItems": MAX_OPENINGS,
                "items": object(json!({
                    "between": strings("The two rooms, or a room and \"outside\".", 2),
                    "side": choice("The wall of the room that leads outside (only with \"outside\").", &SIDES),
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
            "outside": with_text(
                object(json!({
                    "min": vec3("Lowest corner of the air, on the ground."), "max": vec3("Highest corner of the air, at the sky."),
                    "ground": string("Material of the ground."), "facade": string("Material of the outer walls of the rooms."),
                    "roof": string("Material of the roofs (default: the facade)."), "walls": string("Material of the far walls (default: sky)."),
                    "terrain": with_text(
                        object(json!({
                            "yard": number("Flat ground kept around the rooms (default 256).", 0.0, 8192.0),
                            "open": { "type": "array", "items": { "type": "string", "enum": SIDES }, "maxItems": 4, "description": "Sides that stay flat up to the far wall, like the one of the street." },
                            "height": number("Height of the hills at the far walls (default 256).", 16.0, 8192.0),
                            "material": string("Material of the hills (default: the ground). A blend as ground does both: the yard shows its first layer, the second one covers the hills."),
                            "seed": integer("Another seed makes other hills (default: a new one each call).", 0, i64::from(u32::MAX)),
                        }), &[]),
                        "Hills all around the yard, made of displacements, that hide the far walls. {} takes the defaults.",
                    ),
                }), &["min", "max", "ground", "facade"]),
                "The open air around the rooms. Put their floor some units above the ground, and leave room for streets.",
            ),
            "floor": string("Floor material of the rooms that give none."),
            "walls": string("Wall material of the rooms that give none (default: the current material)."),
            "ceiling": string("Ceiling material of the rooms that give none."),
            "reveal": string("Material inside the openings (default: the frame material, else the walls)."),
            "frame": board("Frame around every opening but full and hatch, both sides (size 6, depth 2)."),
            "glass": string("Material of a thin pane in every window, like glass/glasswindow007a (default: they stay open)."),
            "baseboard": board("Board at the foot of the walls (size 6, depth 1)."),
            "crown": board("Board under the ceiling (size 6, depth 3), not under a sky."),
            "wall": number("Wall thickness (default 16).", 1.0, 512.0),
            "texture_scale": number("Texture scale (default 0.25).", 0.01, 16.0),
            "door_model": string("Door leaf, 48x108 with its hinge at the origin (default models/props_c17/door01_left.mdl)."),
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
    match a.get(key) {
        None => Ok(&[]),
        Some(Value::Array(l)) if l.len() <= max => Ok(l),
        Some(_) => Err(format!("{key} must be a list of at most {max} items")),
    }
}

struct Cut {
    between: [String; 2],
    kind: String,
}

/// The rock of a room.
struct Rock {
    room: usize,
    material: String,
    cave: Cave,
}

struct Plan {
    terrain: Option<GenOptions>,
    rocks: Vec<Rock>,
    names: Vec<String>,
    layout: Layout,
    cuts: Vec<Cut>,
    notes: Vec<String>,
}

fn air_box(r: &Args<'_>) -> R<Aabb> {
    let air = Aabb::new(whole("min", r.vec3("min")?)?, whole("max", r.vec3("max")?)?);
    let size = air.size();
    if size.min_element() < 8.0 {
        return Err(format!("the box is {} units: at least 8 on every axis", hp_vmf::fmt_vec3(size)));
    }
    Ok(air)
}

/// The hills around the yard of the rooms, and the bed they need in the ground.
fn terrain(
    t: &Args<'_>,
    air: &Aabb,
    rooms: &[Room],
    wall: f64,
    ground: &str,
    notes: &mut Vec<String>,
) -> R<(Pit, GenOptions)> {
    /// What stands between the yard and the far wall must leave room for a slope.
    const SLOPE: f64 = 128.0;
    const GRID: f64 = 16.0;
    let margin = t.opt_f64("yard", 0.0, 8192.0)?.unwrap_or(256.0) + wall;
    let open = t.strings("open", 4)?;
    if let Some(s) = open.iter().find(|s| !SIDES.contains(&s.as_str())) {
        return Err(format!("open: \"{s}\" is not a side: {}", SIDES.join(", ")));
    }
    let free = air.size().z - 64.0;
    let height = t.opt_f64("height", 16.0, 8192.0)?.unwrap_or(256.0_f64.min(free));
    if height > free || height < 16.0 {
        return Err(format!("the hills reach the sky: height up to {free}, or a higher max"));
    }
    // A cellar takes no place on the ground.
    let houses = rooms.iter().map(|r| r.air).filter(|r| r.max.z + wall > air.min.z);
    let house = houses.fold(Aabb::EMPTY, |b, r| Aabb::from_points([b.min.min(r.min), b.max.max(r.max)]));
    let (min, max) = (air.min.truncate(), air.max.truncate());
    let lo = ((house.min.truncate() - margin) / GRID).floor() * GRID;
    let hi = ((house.max.truncate() + margin) / GRID).ceil() * GRID;
    let mut yard = [lo, hi];
    for (i, side) in SIDES.iter().enumerate() {
        let (axis, up) = (i / 2, i % 2);
        let edge = [min, max][up][axis];
        let gap = (edge - yard[up][axis]) * if up == 1 { 1.0 } else { -1.0 };
        let asked = open.iter().any(|s| s == side);
        if asked || gap < SLOPE {
            yard[up][axis] = edge;
        }
        if !asked && gap < SLOPE {
            notes.push(format!(
                "no hills on the side {side}: less than {SLOPE} units between the yard and the far wall"
            ));
        }
    }
    if yard == [min, max] {
        return Err("the yard takes the whole ground: make outside larger, or yard smaller".to_owned());
    }
    let seed = t.opt_u64("seed", 0, u64::from(u32::MAX))?.unwrap_or_else(super::tools_terrain::random_seed);
    let mut hills = GenOptions::default();
    hills.params.seed = seed;
    hills.setup = TileSetup {
        size: max - min,
        origin: air.min,
        centered: false,
        tile_size: ((max - min).max_element() / 8.0).clamp(256.0, 512.0),
        h_min: (height * 0.5).round(),
        h_max: height,
        material: surface(t, "material")?.unwrap_or_else(|| ground.to_owned()),
        hole: Some(Hole { min: yard[0], max: yard[1] }),
        ..TileSetup::default()
    };
    hills.setup.validate()?;
    Ok((Pit { yard, depth: hills.setup.thickness }, hills))
}

/// The open air becomes the last room.
fn outside(
    a: &Args<'_>,
    names: &mut Vec<String>,
    rooms: &mut Vec<Room>,
    wall: f64,
    notes: &mut Vec<String>,
) -> R<Option<(Outside, Option<GenOptions>)>> {
    let Some(v) = a.get("outside") else { return Ok(None) };
    let at = |e: String| format!("outside: {e}");
    let o = args(v, &["min", "max", "ground", "facade", "roof", "walls", "terrain"]).map_err(at)?;
    let air = air_box(&o).map_err(at)?;
    for (n, r) in names.iter().zip(rooms.iter()) {
        let (b, w) = (r.air, wall);
        let fits = (0..2).all(|i| b.min[i] - w >= air.min[i] && b.max[i] + w <= air.max[i]) && b.max.z + w <= air.max.z;
        if !fits {
            return Err(at(format!(
                "room \"{n}\" with its walls ({} to {}) leaves it: make it larger",
                hp_vmf::fmt_vec3(b.min - w),
                hp_vmf::fmt_vec3(b.max + w)
            )));
        }
    }
    let needed = |key: &str| surface(&o, key).and_then(|m| m.ok_or_else(|| format!("{key} is required"))).map_err(at);
    let facade = needed("facade")?;
    let roof = surface(&o, "roof").map_err(at)?.unwrap_or_else(|| facade.clone());
    let ground = needed("ground")?;
    let hills = match o.get("terrain") {
        Some(t) => {
            let at = |e: String| at(format!("terrain: {e}"));
            let t = args(t, &["yard", "open", "height", "material", "seed"]).map_err(at)?;
            Some(terrain(&t, &air, rooms, wall, &ground, notes).map_err(at)?)
        }
        None => None,
    };
    names.push(OUTSIDE.to_owned());
    rooms.push(Room {
        air,
        floor: ground,
        walls: surface(&o, "walls").map_err(at)?.unwrap_or_else(|| SKY.to_owned()),
        ceiling: SKY.to_owned(),
        chamfer: 0.0,
        baseboard: None,
        crown: None,
    });
    let (pit, hills) = hills.unzip();
    Ok(Some((Outside { room: rooms.len() - 1, facade, roof, pit }, hills)))
}

/// The rock that covers a room. Its openings are only known later.
fn cave(c: &Args<'_>, air: Aabb, walls: &str) -> R<(String, Cave)> {
    let mut mounds = Vec::new();
    for (i, v) in list(c, "mounds", 32)?.iter().enumerate() {
        let at = |e: String| format!("mounds[{i}]: {e}");
        let m = args(v, &["at", "radius", "slope"]).map_err(at)?;
        let top = m.vec3("at").map_err(at)?;
        if top.cmplt(air.min).any() || top.cmpgt(air.max).any() {
            return Err(at("at is outside the room".to_owned()));
        }
        mounds.push(Mound {
            at: top.truncate(),
            top: top.z,
            radius: m.opt_f64("radius", 8.0, 4096.0).map_err(at)?.unwrap_or(96.0),
            slope: m.opt_f64("slope", 0.05, 16.0).map_err(at)?.unwrap_or(1.5),
        });
    }
    let mut clear = Vec::new();
    for (i, v) in list(c, "clear", 64)?.iter().enumerate() {
        let at = |e: String| format!("clear[{i}]: {e}");
        let b = args(v, &["min", "max"]).map_err(at)?;
        clear.push(Aabb::new(b.vec3("min").map_err(at)?, b.vec3("max").map_err(at)?));
    }
    let small = air.size().min_element();
    let cave = Cave {
        air,
        depth: c.opt_f64("depth", 4.0, 2048.0)?.unwrap_or((small / 8.0).round().max(4.0)),
        roughness: c.opt_f64("roughness", 0.0, 1.0)?.unwrap_or(0.5),
        stalactites: c.opt_u64("stalactites", 0, 400)?.map(|n| n as u32),
        mounds,
        open: Vec::new(),
        clear,
        tile: c.opt_f64("tile", 32.0, 1024.0)?,
        seed: c.opt_u64("seed", 0, u64::from(u32::MAX))?.unwrap_or_else(super::tools_terrain::random_seed),
    };
    Ok((surface(c, "material")?.unwrap_or_else(|| walls.to_owned()), cave))
}

fn rooms(state: &AppState, a: &Args<'_>) -> R<(Vec<String>, Vec<Room>, Vec<Rock>)> {
    let base = [surface(a, "floor")?, surface(a, "walls")?, surface(a, "ceiling")?];
    let walls = base[1].clone().unwrap_or_else(|| state.current_material.clone());
    let or_walls = |own: Option<String>, i: usize, w: &str| own.or_else(|| base[i].clone()).unwrap_or(w.to_owned());
    let (baseboard, crown) = (board_arg(a, "baseboard", 6.0, 1.0)?, board_arg(a, "crown", 6.0, 3.0)?);
    let (mut names, mut out, mut rocks) = (Vec::new(), Vec::new(), Vec::new());
    for (i, v) in list(a, "rooms", MAX_ROOMS)?.iter().enumerate() {
        let at = |e: String| format!("rooms[{i}]: {e}");
        let r =
            args(v, &["name", "min", "max", "floor", "walls", "ceiling", "chamfer", "trims", "cave"]).map_err(at)?;
        let name = r.str("name", 64).map_err(at)?.trim().to_owned();
        let at = |e: String| format!("room \"{name}\": {e}");
        if name.is_empty() || names.contains(&name) || name == OUTSIDE {
            return Err(at(format!("every room needs its own name, and \"{OUTSIDE}\" is the open air")));
        }
        let air = air_box(&r).map_err(at)?;
        let size = air.size();
        let own = surface(&r, "walls").map_err(at)?.unwrap_or_else(|| walls.clone());
        let ceiling = or_walls(surface(&r, "ceiling").map_err(at)?, 2, &own);
        let chamfer = r.opt_f64("chamfer", 0.0, 512.0).map_err(at)?.unwrap_or(0.0).round();
        if chamfer * 2.0 > size.x.min(size.y) - 8.0 {
            return Err(at(format!("a chamfer of {chamfer} leaves no wall")));
        }
        let mut trims = r.opt_bool("trims").map_err(at)?.unwrap_or(true);
        if let Some(c) = r.get("cave") {
            let at = |e: String| at(format!("cave: {e}"));
            let keys = ["material", "depth", "roughness", "stalactites", "mounds", "clear", "tile", "seed"];
            let (material, cave) = cave(&args(c, &keys).map_err(at)?, air, &own).map_err(at)?;
            if chamfer > 0.0 {
                return Err(at("the rock rounds the corners itself: no chamfer".to_owned()));
            }
            rocks.push(Rock { room: i, material, cave });
            trims = false;
        }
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
    // Nobody sees the walls behind the rock.
    for r in &rocks {
        let room = &mut out[r.room];
        for m in [&mut room.floor, &mut room.walls, &mut room.ceiling] {
            *m = NODRAW.to_owned();
        }
    }
    Ok((names, out, rocks))
}

/// The part of the open air a room sees through one of its walls: what `place` needs to open it.
fn beside(a: &Args<'_>, rooms: &[Room], room: usize, air: usize, wall: f64) -> R<Room> {
    let side = a.opt_enum("side", &SIDES)?.ok_or("side is required: the wall of the room, -x, +x, -y or +y")?;
    let (axis, up) = (usize::from(side.ends_with('y')), side.starts_with('+'));
    let (r, out) = (rooms[room].air, &rooms[air]);
    let mut b = out.air;
    b.min.z = b.min.z.max(r.min.z);
    if up {
        b.min[axis] = r.max[axis] + wall;
    } else {
        b.max[axis] = r.min[axis] - wall;
    }
    if b.min[axis] >= b.max[axis] || b.min.z >= b.max.z {
        return Err(format!("there is no open air behind the {side} wall"));
    }
    Ok(Room { air: b, ..out.clone() })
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
    let (mut names, mut rooms, mut rocks) = rooms(state, a)?;
    let wall = a.opt_f64("wall", 1.0, 512.0)?.unwrap_or(16.0).round();
    let mut notes = Vec::new();
    let (outside, terrain) = outside(a, &mut names, &mut rooms, wall, &mut notes)?.unzip();
    let frame = board_arg(a, "frame", 6.0, 2.0)?;
    let reveal = surface(a, "reveal")?;
    let glass = surface(a, "glass")?;
    let (mut openings, mut cuts): (Vec<Opening>, Vec<Cut>) = (Vec::new(), Vec::new());
    const KINDS: [&str; 6] = ["door", "double_door", "doorway", "window", "full", "hatch"];
    for (i, v) in list(a, "openings", MAX_OPENINGS)?.iter().enumerate() {
        let at = |e: String| format!("openings[{i}]: {e}");
        let keys = ["between", "side", "kind", "at", "width", "height", "sill", "arch", "frame"];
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
        let out = outside.as_ref().map(|o| o.room).filter(|r| pair.contains(r));
        let (order, axis, air) = match out {
            None if o.get("side").is_some() => return Err(at(format!("side only goes with \"{OUTSIDE}\""))),
            None => place(&o, &kind, &names, &rooms, pair).map_err(at)?,
            Some(_) if kind == "hatch" => return Err(at("a hatch goes between two rooms".to_owned())),
            Some(r) => {
                let room = if pair[0] == r { pair[1] } else { pair[0] };
                let mut near = rooms.clone();
                near[r] = beside(&o, &rooms, room, r, wall).map_err(at)?;
                let found = place(&o, &kind, &names, &near, pair).map_err(at)?;
                let mut step = found.2;
                step.min[found.1] -= 1.0;
                step.max[found.1] += 1.0;
                let hides = |(i, x): (usize, &Room)| i != room && i != r && x.air.expand(wall).intersects(&step);
                if let Some(i) = rooms.iter().enumerate().position(hides) {
                    return Err(at(format!("it opens on room \"{}\", not on the open air: move it with at", names[i])));
                }
                found
            }
        };
        if let Some(k) = openings.iter().position(|x| x.air.intersects(&air)) {
            return Err(at(format!("it touches openings[{k}]: move one with at")));
        }
        let framed = axis < 2 && kind != "full" && o.opt_bool("frame").map_err(at)?.unwrap_or(true);
        let frame = frame.clone().filter(|_| framed);
        let reveal = reveal
            .clone()
            .or_else(|| frame.as_ref().map(|f| f.material.clone()))
            .or_else(|| order.iter().map(|r| &rooms[*r].walls).find(|m| *m != NODRAW).cloned())
            .or_else(|| rocks.iter().find(|r| order.contains(&r.room)).map(|r| r.material.clone()))
            .unwrap_or_else(|| rooms[order[0]].walls.clone());
        let arch = axis < 2 && o.opt_bool("arch").map_err(at)?.unwrap_or(false);
        if arch && kind.ends_with("door") {
            return Err(at("a door leaf is square: use kind doorway with arch".to_owned()));
        }
        let glass = glass.clone().filter(|_| kind == "window");
        openings.push(Opening { rooms: order, axis, air, arch, reveal, frame, glass });
        cuts.push(Cut { between: order.map(|r| names[r].clone()), kind });
    }
    for (n, r) in names.iter().zip(&rooms) {
        if r.air.min.min_element() - wall < -WORLD || r.air.max.max_element() + wall > WORLD {
            return Err(format!("room \"{n}\" leaves the world: the walls included, stay within {WORLD} units"));
        }
    }
    for rock in &mut rocks {
        let own = openings.iter().filter(|o| o.rooms.contains(&rock.room)).map(|o| o.air);
        // A room that reaches into the cave opens its walls as well.
        let others = rooms.iter().enumerate().filter(|(i, r)| *i != rock.room && r.air.intersects(&rock.cave.air));
        rock.cave.open = own.chain(others.map(|(_, r)| r.air)).collect();
    }
    let tex_scale = a.opt_f64("texture_scale", 0.01, 16.0)?.unwrap_or(0.25);
    unreachable(&names, &rooms, &openings, outside.as_ref().map(|o| o.room), &mut notes);
    Ok(Plan {
        terrain: terrain.flatten(),
        rocks,
        names,
        layout: Layout { rooms, openings, outside, wall, tex_scale },
        cuts,
        notes,
    })
}

/// Tells which rooms nobody can walk into from the first one.
fn unreachable(names: &[String], rooms: &[Room], openings: &[Opening], air: Option<usize>, notes: &mut Vec<String>) {
    let mut seen = vec![false; rooms.len()];
    let mut next = vec![0];
    while let Some(i) = next.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        next.extend((0..rooms.len()).filter(|j| {
            !seen[*j]
                && (Some(i) != air && Some(*j) != air && rooms[i].air.intersects(&rooms[*j].air)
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
    // At yaw 0 the leaf of the doors of the game goes from -1 to 47 along y.
    let yaw = if j == 0 { 270.0 } else { 0.0 };
    let at = |v: f64| {
        let mut p = hinge;
        p[j] = v;
        p
    };
    let mut out = vec![(at(o.air.min[j] + 1.0), yaw)];
    if double {
        out.push((at(o.air.max[j] - 1.0), (yaw + 180.0) % 360.0));
    }
    out
}

fn build_layout(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut p = plan(state, a)?;
    let brushes = p.layout.build().map_err(|e| e.to_string())?;
    let mut names: Vec<&str> = [&brushes.structure, &brushes.frames, &brushes.trims, &brushes.glass]
        .into_iter()
        .flatten()
        .flatten()
        .map(|s| s.material.as_str())
        .chain(p.terrain.iter().map(|t| t.setup.material.as_str()))
        .chain(p.rocks.iter().map(|r| r.material.as_str()))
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
    let counts = json!({ "world": brushes.structure.len(), "detail": brushes.frames.len() + brushes.trims.len() + brushes.glass.len() });
    let mut door_ids = vec![Vec::new(); p.cuts.len()];
    let mut group = None;
    let hills = p.terrain.as_ref().map(|t| new_terrain(t).map(|surface| (&t.setup, surface))).transpose()?;
    let (mut tiles, mut hills_group) = (Vec::new(), None);
    let mut caves = Vec::new();
    for r in std::mem::take(&mut p.rocks) {
        let name = &p.names[r.room];
        let seed = r.cave.seed;
        caves.push((name, r.material, seed, r.cave.build().map_err(|e| format!("room \"{name}\": cave: {e}"))?));
    }
    let mut rock_groups = vec![None; caves.len()];
    if !a.opt_bool("dry_run")?.unwrap_or(false) {
        let base = super::tools_entities::fgd_defaults(state, "prop_door_rotating");
        group = Some(edit(state, "build_layout", |doc| {
            if let Some((setup, surface)) = &hills {
                tiles = create(doc, setup, surface, &undo_label("build_layout")).map_err(EditError::Invalid)?;
            }
            let solids = |ids: &[hp_editor::Id]| ids.iter().copied().map(ObjRef::Solid).collect::<Vec<_>>();
            if !tiles.is_empty() {
                hills_group = Some(doc.group(&solids(&tiles))?);
            }
            for (group, (_, material, _, rock)) in rock_groups.iter_mut().zip(&caves) {
                let ids = doc.create_cave(rock, material, ROCK_LIGHTMAP, &undo_label("build_layout"))?;
                *group = Some(doc.group(&solids(&ids))?);
            }
            let mut objs: Vec<ObjRef> =
                doc.create_solids(brushes.structure, Owner::World)?.into_iter().map(ObjRef::Solid).collect();
            for solids in [brushes.frames, brushes.trims, brushes.glass] {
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
    if let Some((t, hole)) = p.terrain.as_ref().and_then(|t| Some((t, t.setup.hole?))) {
        let yard = json!({ "min": hole.min.to_array(), "max": hole.max.to_array() });
        out["terrain"] =
            json!({ "seed": t.params.seed, "yard": yard, "displacements": tiles.len(), "group_id": hills_group });
    }
    if !caves.is_empty() {
        let one = |((name, _, seed, rock), group): (&(&String, String, u64, CaveRock), &Option<hp_editor::Id>)| json!({ "room": name, "seed": seed, "displacements": rock.tiles.len(), "tile": rock.tile, "stalactites": rock.stalactites(), "group_id": group });
        out["caves"] = caves.iter().zip(&rock_groups).map(one).collect();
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
            "glass": "custom/glass",
            "baseboard": { "material": "custom/wood" },
            "crown": { "material": "custom/wood" },
        })
    }

    #[test]
    fn the_leaves_of_a_door_fill_its_opening() {
        use glam::DVec3;
        use hp_geom::Aabb;
        for (axis, double) in [(0, false), (0, true), (1, false), (1, true)] {
            let along = 1 - axis;
            let mut air = Aabb::new(DVec3::ZERO, DVec3::new(16.0, 16.0, super::LEAF[1]));
            air.min[along] = 104.0;
            air.max[along] = 104.0 + super::LEAF[0] * if double { 2.0 } else { 1.0 };
            let (reveal, frame, glass) = (String::new(), None, None);
            let o = super::Opening { rooms: [0, 1], axis, air, arch: false, reveal, frame, glass };
            let leaves = super::leaves(&o, double);
            assert_eq!(leaves.len(), 1 + usize::from(double));
            let (mut low, mut high) = (f64::MAX, f64::MIN);
            for (hinge, yaw) in leaves {
                assert_eq!(hinge.z, 54.0);
                let yaw = yaw.to_radians();
                // Measured in the game: at yaw 0 the leaf goes from -1 to 47 along y, as high above as below its hinge.
                for p in [-1.0, 47.0].map(|d: f64| hinge + DVec3::new(-yaw.sin(), yaw.cos(), 0.0) * d) {
                    assert!((p[axis] - 8.0).abs() < 1e-6, "in the middle of the wall: {p}");
                    (low, high) = (low.min(p[along]), high.max(p[along]));
                }
            }
            assert!((low - air.min[along]).abs() < 1e-6 && (high - air.max[along]).abs() < 1e-6, "{low} {high}");
        }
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
    fn a_building_stands_outside_with_its_doors() {
        let mut s = hp_app::testing::test_state();
        let plan = json!({
            "rooms": [
                { "name": "shop", "min": [4000, 0, 4], "max": [4256, 256, 132], "walls": "custom/paper", "floor": "custom/f" },
                { "name": "back", "min": [4272, 0, 4], "max": [4400, 256, 132], "walls": "custom/paper", "floor": "custom/f" },
            ],
            "outside": { "min": [3000, -1000, 0], "max": [5400, 1200, 700], "ground": "custom/dirt", "facade": "custom/brick", "roof": "custom/tar" },
            "openings": [
                { "between": ["shop", "back"] },
                { "between": ["shop", "outside"], "side": "-y", "kind": "doorway" },
                { "between": ["outside", "back"], "side": "+x", "kind": "window" },
            ],
        });
        let r = ok(&mut s, "build_layout", plan.clone());
        assert_eq!(r["openings"][1]["box"], json!({ "min": [4096.0, -16.0, 4.0], "max": [4160.0, 0.0, 116.0] }));
        assert_eq!(r["openings"][2]["box"], json!({ "min": [4400.0, 96.0, 44.0], "max": [4416.0, 160.0, 92.0] }));
        assert!(r["notes"].to_string().matches("no opening leads").count() == 0, "{r}");
        let mut look = |from: [f64; 3], yaw: f64, pitch: f64| {
            let one = json!({ "position": from, "yaw": yaw, "pitch": pitch, "points": [[0.5, 0.5]] });
            ok(&mut s, "what_is_at", one)["points"][0]["material"].as_str().unwrap_or_default().to_ascii_lowercase()
        };
        assert_eq!(look([4050., -300., 60.], 90.0, 0.0), "custom/brick");
        assert_eq!(look([4128., -300., 60.], 90.0, 0.0), "custom/paper", "through the door");
        assert_eq!(look([4128., 100., 600.], 0.0, -89.9), "custom/tar");
        assert_eq!(look([4128., -300., 60.], 0.0, -89.9), "custom/dirt");

        let mut wrong = |path: &str, v: serde_json::Value| {
            let mut p = plan.clone();
            *p.pointer_mut(path).unwrap() = v;
            err(&mut s, "build_layout", p)
        };
        assert!(wrong("/openings/1/side", json!(null)).contains("side is required"));
        let e = wrong("/openings/1/side", json!("+x"));
        assert!(e.contains("opens on room \"back\""), "{e}");
        assert!(wrong("/outside/max", json!([4300, 1200, 700])).contains("room \"back\""));
        assert!(wrong("/rooms/1/name", json!("outside")).contains("open air"));
    }

    #[test]
    fn hills_go_around_the_yard() {
        let mut s = hp_app::testing::test_state();
        let plan = json!({
            "rooms": [{ "name": "shop", "min": [4000, 0, 4], "max": [4400, 256, 132], "walls": "custom/paper", "floor": "custom/f" }],
            "outside": {
                "min": [3000, -1000, 0], "max": [5400, 1200, 700], "ground": "custom/dirt", "facade": "custom/brick",
                "terrain": { "open": ["-y"], "height": 200, "material": "custom/hills", "seed": 3 },
            },
            "openings": [{ "between": ["shop", "outside"], "side": "-y" }],
        });
        let mut tried = plan.clone();
        tried["dry_run"] = json!(true);
        let yard = json!({ "min": [3728.0, -1000.0], "max": [4672.0, 528.0] });
        let r = ok(&mut s, "build_layout", tried);
        assert_eq!(r["terrain"], json!({ "seed": 3, "yard": yard, "displacements": 0, "group_id": null }));
        assert!(s.doc.disp_faces().is_empty());

        let before = s.doc.history_len().0;
        let r = ok(&mut s, "build_layout", plan.clone());
        assert_eq!(s.doc.history_len().0, before + 1, "one undo step");
        let tiles = r["terrain"]["displacements"].as_u64().unwrap() as usize;
        assert!(tiles > 10 && tiles == s.doc.disp_faces().len(), "{r}");
        let mut below = |x: f64, y: f64| {
            let one = json!({ "position": [x, y, 600], "yaw": 0, "pitch": -89.99, "points": [[0.5, 0.5]] });
            let r = ok(&mut s, "what_is_at", one);
            let hit = &r["points"][0];
            (hit["material"].as_str().unwrap_or_default().to_ascii_lowercase(), hit["point"][2].as_f64().unwrap())
        };
        assert_eq!(below(4200.0, -900.0), ("custom/dirt".to_owned(), 0.0), "the street stays flat");
        assert_eq!(below(3800.0, 500.0), ("custom/dirt".to_owned(), 0.0));
        for (x, y) in [(3010.0, 100.0), (5390.0, 1190.0), (4200.0, 1190.0), (3010.0, -990.0)] {
            let (material, z) = below(x, y);
            assert!(material == "custom/hills" && (90.0..=201.0).contains(&z), "{x} {y}: {material} {z}");
        }

        let with = |key: &str, v: serde_json::Value| {
            let mut p = plan.clone();
            p["outside"]["terrain"][key] = v;
            p["dry_run"] = json!(true);
            p
        };
        let (high, side, wide) = (with("height", json!(690)), with("open", json!(["up"])), with("yard", json!(500)));
        let all = with("yard", json!(3000));
        assert!(err(&mut s, "build_layout", high).contains("reach the sky"));
        assert!(err(&mut s, "build_layout", side).contains("not a side"));
        assert!(err(&mut s, "build_layout", all).contains("whole ground"));
        let r = ok(&mut s, "build_layout", wide);
        assert!(!r["notes"].to_string().contains("no hills"), "{r}");
        let mut near = plan.clone();
        near["outside"]["min"] = json!([3650, -1000, 0]);
        near["dry_run"] = json!(true);
        let notes = ok(&mut s, "build_layout", near)["notes"].to_string();
        assert!(notes.contains("no hills on the side -x"), "{notes}");
    }

    #[test]
    fn rooms_without_a_way_in_are_reported() {
        let mut s = hp_app::testing::test_state();
        let mut p = flat();
        p["openings"].as_array_mut().unwrap().truncate(1);
        let r = ok(&mut s, "build_layout", p);
        assert!(r["notes"].to_string().contains("no opening leads from hall to: yard"), "{r}");
    }

    #[test]
    fn a_cave_meets_the_rooms_that_lead_into_it() {
        let mut s = hp_app::testing::test_state();
        let plan = json!({
            "rooms": [
                { "name": "cave", "min": [0, 0, 0], "max": [2048, 1536, 1024], "walls": "custom/rock",
                  "cave": { "depth": 128, "seed": 4, "stalactites": 6, "mounds": [{ "at": [500, 400, 200] }],
                            "clear": [{ "min": [0, 700, 500], "max": [2048, 860, 760] }] } },
                { "name": "station", "min": [2064, 600, 0], "max": [2500, 1000, 200], "walls": "custom/white", "floor": "custom/floor" },
            ],
            "openings": [{ "between": ["cave", "station"], "kind": "doorway", "width": 128, "height": 128 }],
            "baseboard": { "material": "custom/board" },
        });
        let before = (s.doc.history_len().0, s.doc.stats().solids);
        let r = ok(&mut s, "build_layout", plan.clone());
        assert_eq!(s.doc.history_len().0, before.0 + 1, "one undo step");
        let cave = &r["caves"][0];
        let tiles = cave["displacements"].as_u64().unwrap() as usize;
        assert_eq!(
            (cave["room"].as_str(), cave["seed"].as_u64(), cave["stalactites"].as_u64()),
            (Some("cave"), Some(4), Some(6))
        );
        assert!(tiles > 50 && tiles == s.doc.disp_faces().len(), "{cave}");
        // One id stands for the whole rock, in ids as in solid_ids.
        let group = json!([cave["group_id"]]);
        let plants = json!({ "items": [{ "classname": "info_target" }], "count": 20, "seed": 1, "solid_ids": group, "preview": true });
        assert!(ok(&mut s, "sprinkle", plants).to_string().contains("20"));
        ok(&mut s, "delete_objects", json!({ "ids": group }));
        assert!(s.doc.disp_faces().is_empty());
        ok(&mut s, "undo", json!({}));
        // From the middle of the cave: rock all around, and the station through its opening.
        let mut look = |from: [f64; 3], yaw: f64, pitch: f64| {
            let one = json!({ "position": from, "yaw": yaw, "pitch": pitch, "points": [[0.5, 0.5]] });
            ok(&mut s, "what_is_at", one)["points"][0]["material"].as_str().unwrap_or_default().to_ascii_lowercase()
        };
        for (yaw, pitch) in [(0.0, 0.0), (90.0, 10.0), (180.0, 0.0), (270.0, -10.0), (0.0, 89.9), (0.0, -89.9)] {
            assert_eq!(look([1000.0, 780.0, 600.0], yaw, pitch), "custom/rock", "{yaw} {pitch}");
        }
        assert_eq!(look([1990.0, 800.0, 60.0], 0.0, 0.0), "custom/white", "through the doorway");
        assert_eq!(look([2200.0, 700.0, 60.0], 90.0, 0.0), "custom/white");

        let with = |key: &str, v: serde_json::Value| {
            let mut p = plan.clone();
            p["rooms"][0]["cave"][key] = v;
            p["dry_run"] = json!(true);
            p
        };
        assert!(err(&mut s, "build_layout", with("depth", json!(900))).contains("4 to 409"));
        assert!(
            err(&mut s, "build_layout", with("mounds", json!([{ "at": [500, 400, 2000] }])))
                .contains("outside the room")
        );
        assert!(err(&mut s, "build_layout", with("tile", json!(32))).contains("larger tile"));
        let mut cut = plan.clone();
        cut["rooms"][0]["chamfer"] = json!(64);
        assert!(err(&mut s, "build_layout", cut).contains("no chamfer"));
        ok(&mut s, "undo", json!({}));
        assert_eq!(s.doc.stats().solids, before.1);
    }
}
