//! Things that work in the game: sliding doors, lifts, shuttles on a track and buttons, with their logic and sounds.
//! The wiring was checked in the engine, where a func_tracktrain with a velocitytype other than 0 never leaves the end
//! of its track backward, and the input Reverse does not help.

use glam::{DVec2, DVec3};
use hp_app::AppState;
use hp_editor::{EditError, ObjRef, SelectOp};
use hp_geom::parts::{self, Look, Part, Railing};
use hp_geom::{Aabb, GeomError};
use hp_mcp::protocol::ToolResult;
use hp_vmf::{Connection, fmt_vec3};
use serde_json::{Value, json};

use super::place_world::{non_solid_class, solid_obj};
use super::semantic::*;
use super::spots;
use super::tools::{Args, MAX_NAME, R, args, edit, material_name};
use super::tools_entities::{check_name, new_keyvalues};
use super::tools_make::{brushes, known, object_look, parts_list};
use super::tools_place::obj_in_box;

const KINDS: [&str; 4] = ["sliding_door", "lift", "shuttle", "button"];
const OPENS: [&str; 5] = ["sides", "left", "right", "up", "down"];
const OPEN_BY: [&str; 4] = ["near", "use", "button", "none"];
const MAX_STOPS: usize = 16;
const MAX_POINTS: usize = 128;
const MAX_BUTTONS: usize = 32;
/// Thickness of the platform of a lift or of a shuttle that has no parts of its own.
const DECK: f64 = 4.0;
/// What a standing player needs.
const HEAD: f64 = 72.0;
/// A push button of the base content with a red light on its plate. The red lamps of lights/ would light the whole room.
const PUSH: &str = "props/doorbutton002a";

domain! { "mechanisms";
    build_mechanism: Edit, "Build a working mechanism",
        "Build something that works in the game as soon as the map is compiled: brushes, buttons, sounds and logic in \
        one call. sliding_door closes an opening (at: middle of the opening on the floor, yaw: the way through it) \
        with one or two leaves that go into the wall, and opens when somebody comes near, by use, or by buttons. \
        lift (elevator) is a platform that stops at the heights of stops, with one button per floor on board and call buttons on \
        the landings; doors ({} is enough) adds sliding doors in the openings of every landing, so that nobody falls \
        in the shaft: closed while the lift is away. shuttle carries people along points and back: cable car, train, \
        ferry, moving platform; its button on board sends it to the other end. button \
        is a wall button that fires targets. Lifts and shuttles get a platform with railings, or your own parts (like \
        those of build_object, around the origin, front at +x) for a cabin. The answer gives the names to use in \
        other outputs, and the solids that stand in the way.",
        {
            "kind": choice("What to build.", &KINDS),
            "name": string("Name of its entities, the start of the names of its logic (default: kind and a number)."),
            "at": vec3("sliding_door: middle of the opening on the floor. lift: middle of the platform, on the lowest floor. button: middle of its back, on the wall. Not for a shuttle."),
            "yaw": number("Where the front looks: 0 is +x, 90 +y (default 0; a shuttle looks along its track). People enter a lift by the front.", -360.0, 360.0),
            "width": number("Width of the opening (default 112).", 16.0, 2048.0),
            "height": number("Height of the opening (default 112).", 16.0, 2048.0),
            "depth": number("Thickness of the leaves (default 6): less than the wall.", 1.0, 256.0),
            "opens": choice("Way of the leaves: two to the sides (default), or one.", &OPENS),
            "open_by": choice("near: when a player comes (default). use: the use key. button: buttons beside it, or those of buttons. none: only by the outputs of other entities.", &OPEN_BY),
            "stops": {
                "type": "array", "minItems": 2, "maxItems": MAX_STOPS, "items": { "type": "number" },
                "description": "Heights (z) of the floors of a lift; the lowest is that of at.",
            },
            "points": {
                "type": "array", "minItems": 2, "maxItems": MAX_POINTS, "items": vec3("Point."),
                "description": "Track of a shuttle: the floor of the platform passes there. It stops at both ends.",
            },
            "turns": boolean("A shuttle turns with its track (default false: it keeps its direction)."),
            "size": vec2("Platform: [depth, width] (default [96, 96])."),
            "parts": {
                "type": "array", "maxItems": 256, "items": { "type": "object" },
                "description": "Parts of the moving body instead of the platform, like those of build_object; people stand at z 0.",
            },
            "post": vec2("Place of the post with the buttons on board, from the middle of the platform: [forward, left]. Default: on the left, at the front of a lift, in the middle of a shuttle. Move it out of the way in."),
            "doors": object(json!({
                "width": number("Width of the opening (default: that of the platform).", 16.0, 2048.0),
                "height": number("Height of the opening (default 112).", 16.0, 2048.0),
                "distance": number("From the middle of the platform to that of the wall with the openings (default: half the platform and 16: 8 free, and a wall of 16).", 1.0, 4096.0),
                "depth": number("Thickness of the leaves (default 6).", 1.0, 256.0),
                "opens": choice("Way of the leaves (default sides).", &OPENS),
            }), &[]),
            "pit": boolean("The lift goes down into a pit 4 deep, flush with the lowest floor (default false: it stands on this floor, a step of 4)."),
            "buttons": {
                "type": "array", "maxItems": MAX_BUTTONS,
                "items": object(json!({
                    "at": vec3("Middle of its back, on the wall; 48 above the floor is right."),
                    "yaw": number("Where it looks.", -360.0, 360.0),
                    "stop": integer("Stop of a lift or end of a shuttle (0 or 1) it calls to, from 0 (default: the nearest).", 0, 15),
                }), &["at"]),
                "description": "Buttons on the walls: they open a door, or call a lift or a shuttle.",
            },
            "targets": {
                "type": "array", "maxItems": MAX_BUTTONS,
                "items": object(json!({
                    "target": string("Name of the entity."), "input": string("Input, like Open, Trigger or Toggle."),
                    "parameter": string("Parameter."), "delay": number("Seconds.", 0.0, 3600.0),
                }), &["target", "input"]),
                "description": "What kind button does when pressed.",
            },
            "automatic": boolean("A lift or a shuttle goes from one end to the other without buttons (default false)."),
            "speed": number("Units per second (default: door 100, lift 120, shuttle 200).", 1.0, 4000.0),
            "wait": number("Seconds a door stays open (default 1 near, else 4; -1: until it is used again), or that an automatic one waits at each end (default 4).", -1.0, 3600.0),
            "sounds": boolean("Sounds of Half-Life 2 (default true)."),
            "material": string("Main material (default: the current material)."),
            "accent": string("Stripe of a door, railings (default: the main one). A door of a see-through material stays plain."),
            "dark": string("Frames and housings (default: the main one)."),
            "button_material": string("Material of the buttons (default: a plate with a red light). Most of lights/ would light the room."),
            "texture_scale": number("Texture scale (default 0.25).", 0.01, 16.0),
        }, ["kind"];
}

/// One entity to make. Without parts it is a point.
struct Item {
    role: String,
    class: &'static str,
    parts: Vec<Part>,
    at: DVec3,
    yaw: f64,
    /// The pivot of a brush entity that needs one.
    origin: Option<DVec3>,
    keyvalues: Vec<(String, String)>,
    outputs: Vec<Connection>,
}

struct Plan {
    name: String,
    look: Look,
    /// The main material is a grille or a glass: its leaves have no stripe and no plate.
    see_through: bool,
    button: String,
    sounds: bool,
    items: Vec<Item>,
    /// What the moving body passes through, from the floor of the platform up.
    sweep: Vec<Aabb>,
    out: serde_json::Map<String, Value>,
    notes: Vec<String>,
}

fn bad(e: GeomError) -> String {
    e.to_string()
}

fn out(output: &str, target: &str, input: &str, param: &str, delay: f64) -> Connection {
    Connection {
        output: output.to_owned(),
        target: target.to_owned(),
        input: input.to_owned(),
        param: param.to_owned(),
        delay: delay as f32,
        ..Default::default()
    }
}

fn kv(list: &[(&str, String)]) -> Vec<(String, String)> {
    list.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
}

fn short(v: f64) -> String {
    // Adding zero takes the sign of -0 away.
    format!("{}", (v * 1e6).round() / 1e6 + 0.0)
}

fn block(x: [f64; 2], y: [f64; 2], z: [f64; 2], material: &str) -> Part {
    Part::block(DVec3::new(x[0], y[0], z[0]), DVec3::new(x[1], y[1], z[1]), material)
}

fn turned(v: DVec3, yaw: f64) -> DVec3 {
    glam::DMat3::from_rotation_z(yaw.to_radians()) * v
}

impl Plan {
    fn sound(&mut self, state: &AppState, file: &str) -> String {
        if !self.sounds {
            return String::new();
        }
        if state.assets.fs().is_some_and(|fs| !fs.exists(&format!("sound/{file}"))) {
            self.notes.push(format!("the sound {file} is not in the game content: none was set"));
            return String::new();
        }
        file.to_owned()
    }

    fn logic(&mut self, role: &str, class: &'static str, at: DVec3, more: &[(&str, String)], outputs: Vec<Connection>) {
        let name = format!("{}_{role}", self.name);
        let mut keyvalues = kv(&[("targetname", name)]);
        keyvalues.extend(kv(more));
        let (parts, yaw) = (Vec::new(), 0.0);
        self.items.push(Item { role: role.to_owned(), class, parts, at, yaw, origin: None, keyvalues, outputs });
    }

    /// A wall button whose back stands at `at`. On a moving body its housing belongs to the body.
    fn button(&mut self, at: DVec3, yaw: f64, parent: Option<&str>, outputs: Vec<Connection>) -> R<()> {
        let n = 1 + self.items.iter().filter(|i| i.class == "func_button").count();
        if parent.is_none() {
            let parts = vec![
                block([0.0, 2.0], [-5.0, 5.0], [-7.0, 7.0], &self.look.dark),
                block([2.0, 2.5], [-4.0, 4.0], [-6.0, 6.0], &self.look.main),
            ];
            let role = format!("housing {n}");
            self.items.push(Item {
                role,
                class: "func_detail",
                parts,
                at,
                yaw,
                origin: None,
                keyvalues: vec![],
                outputs: vec![],
            });
        }
        let out = if parent.is_some() { 0.0 } else { 2.5 };
        let cap = if self.button == PUSH {
            // Its texture is the whole plate, twice as high as wide.
            let [w, h] = if parent.is_some() { [1.25, 2.5] } else { [2.5, 5.0] };
            block([out, out + 1.5], [-w, w], [-h, h], &self.look.dark).skin(DVec3::X, PUSH, true)
        } else {
            parts::cylinder(DVec3::X * out, DVec3::X * (out + 1.5), [2.5, 2.5], 12, &self.button).map_err(bad)?
        };
        let mut keyvalues = kv(&[
            ("targetname", format!("{}_button_{n}", self.name)),
            // It does not move, and answers the use key.
            ("spawnflags", "1025".to_owned()),
            ("wait", "1".to_owned()),
            ("sounds", if self.sounds { "9" } else { "0" }.to_owned()),
            ("movedir", format!("0 {} 0", short((yaw + 180.0).rem_euclid(360.0)))),
            ("speed", "5".to_owned()),
        ]);
        if let Some(p) = parent {
            keyvalues.extend(kv(&[("parentname", p.to_owned())]));
        }
        let origin = Some(at + turned(DVec3::X * (out + 0.75), yaw));
        self.items.push(Item {
            role: format!("button {n}"),
            class: "func_button",
            parts: vec![cap],
            at,
            yaw,
            origin,
            keyvalues,
            outputs,
        });
        Ok(())
    }

    /// The floor of a platform with its edge, from `z` up to `z + DECK`.
    fn deck(&self, size: DVec2, z: f64) -> Vec<Part> {
        let (d, w, e) = (size.x / 2.0, size.y / 2.0, 2.0);
        let (top, l) = ([z, z + DECK], &self.look);
        vec![
            block([-d + e, d - e], [-w + e, w - e], top, &l.main),
            block([-d, -d + e], [-w, w], top, &l.dark),
            block([d - e, d], [-w, w], top, &l.dark),
            block([-d + e, d - e], [-w, -w + e], top, &l.dark),
            block([-d + e, d - e], [w - e, w], top, &l.dark),
        ]
    }

    fn rail(&self, path: &[DVec3]) -> R<Vec<Part>> {
        let r = Railing {
            height: 40.0,
            spacing: 64.0,
            bar: 2.0,
            rails: 2,
            toe: 4.0,
            material: self.look.accent.clone(),
            toe_material: self.look.dark.clone(),
        };
        parts::railing(path, &r).map_err(bad)
    }
}

struct Press {
    at: DVec3,
    yaw: f64,
    stop: Option<usize>,
}

fn presses(a: &Args<'_>) -> R<Vec<Press>> {
    let Some(v) = a.get("buttons") else { return Ok(Vec::new()) };
    let list = v.as_array().filter(|l| l.len() <= MAX_BUTTONS);
    let list = list.ok_or_else(|| format!("buttons must be a list of at most {MAX_BUTTONS}"))?;
    list.iter()
        .enumerate()
        .map(|(i, v)| {
            let one = || -> R<Press> {
                let b = args(v, &["at", "yaw", "stop"])?;
                let stop = b.opt_u64("stop", 0, MAX_STOPS as u64 - 1)?.map(|s| s as usize);
                Ok(Press { at: b.vec3("at")?, yaw: b.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0), stop })
            };
            one().map_err(|e| format!("buttons[{i}]: {e}"))
        })
        .collect()
}

/// The place of a button beside an opening, on the right hand of who looks at it, on each face of the wall.
fn beside(state: &AppState, at: DVec3, yaw: f64, half: f64) -> Vec<Press> {
    [1.0, -1.0]
        .into_iter()
        .filter_map(|s| {
            let from = at + turned(DVec3::new(s * 64.0, s * (half + 24.0), 48.0), yaw);
            let dir = turned(DVec3::X * -s, yaw);
            let h = spots::hit(state, from, dir, 128.0).filter(|h| h.normal.dot(dir) < -0.99 && h.t > 1.0)?;
            Some(Press { at: h.point, yaw: if s > 0.0 { yaw } else { yaw + 180.0 }, stop: None })
        })
        .collect()
}

fn leaf(l: &Look, depth: f64, (y0, y1): (f64, f64), h: f64, stripe: Option<f64>) -> Vec<Part> {
    let t = depth / 2.0;
    let out = t + 0.5;
    let mut all = vec![block([-t, t], [y0, y1], [0.0, h], &l.main)];
    // The stripe is on the edge that leads.
    let (mut lo, mut hi) = (y0, y1);
    match stripe {
        Some(y) if y1 - y0 >= 16.0 => {
            let edge = if y > (y0 + y1) / 2.0 { [y - 4.0, y] } else { [y, y + 4.0] };
            all.push(block([-out, out], edge, [0.0, h], &l.accent));
            if edge[0] > (y0 + y1) / 2.0 { hi = edge[0] - 2.0 } else { lo = edge[1] + 2.0 }
        }
        None if h >= 32.0 => all.push(block([-out, out], [y0, y1], [0.0, 4.0], &l.accent)),
        _ => {}
    }
    if hi - lo >= 12.0 && h >= 48.0 {
        for z in [[6.0, 14.0], [(h * 0.42).round(), (h * 0.42).round() + 8.0], [h - 14.0, h - 6.0]] {
            all.push(block([-out, out], [lo + 2.0, hi - 2.0], z, &l.dark));
        }
    }
    all
}

/// A door in an opening, in one or two leaves.
struct Leaves<'a> {
    name: String,
    what: String,
    at: DVec3,
    yaw: f64,
    /// Width, height and thickness.
    size: [f64; 3],
    opens: &'a str,
    speed: f64,
    wait: f64,
    flags: u32,
    /// The leaf that is used takes the other one with it.
    together: bool,
    /// It is open when the game starts.
    open: bool,
}

/// Adds the leaves of a door and gives how far they go.
fn leaves(state: &AppState, p: &mut Plan, d: &Leaves<'_>) -> f64 {
    let [w, h, depth] = d.size;
    let half = w / 2.0;
    let leaf = |span: (f64, f64), stripe: Option<f64>| {
        let mut parts = leaf(&p.look, depth, span, h, stripe);
        if p.see_through {
            parts.truncate(1);
        }
        parts
    };
    // Left is +y for who looks along the front.
    let all: Vec<(Vec<Part>, DVec3, f64)> = match d.opens {
        "left" => vec![(leaf((-half, half), Some(-half)), DVec3::Y, w)],
        "right" => vec![(leaf((-half, half), Some(half)), DVec3::NEG_Y, w)],
        "up" => vec![(leaf((-half, half), None), DVec3::Z, h)],
        "down" => vec![(leaf((-half, half), None), DVec3::NEG_Z, h)],
        _ => vec![(leaf((0.0, half), Some(0.0)), DVec3::Y, half), (leaf((-half, 0.0), Some(0.0)), DVec3::NEG_Y, half)],
    };
    let (go, stop) = (p.sound(state, "doors/doormove2.wav"), p.sound(state, "doors/door_metal_medium_close1.wav"));
    let pair = all.len() > 1;
    let mut travel = 0.0;
    for (i, (parts, way, length)) in all.into_iter().enumerate() {
        let lip = (length * 0.1).min(4.0);
        let dir = match way.z {
            z if z > 0.5 => "-90 0 0".to_owned(),
            z if z < -0.5 => "90 0 0".to_owned(),
            _ => format!("0 {} 0", short((d.yaw + way.y * 90.0).rem_euclid(360.0))),
        };
        let mut keyvalues = kv(&[
            ("targetname", d.name.clone()),
            ("movedir", dir),
            ("speed", short(d.speed)),
            ("lip", short(lip)),
            ("wait", short(d.wait)),
            ("spawnflags", d.flags.to_string()),
            ("forceclosed", "0".to_owned()),
            ("dmg", "0".to_owned()),
            ("noise1", go.clone()),
            ("noise2", stop.clone()),
        ]);
        if d.open {
            keyvalues.extend(kv(&[("spawnpos", "1".to_owned())]));
        }
        let mut outputs = Vec::new();
        if pair && d.together {
            outputs.push(out("OnOpen", &d.name, "Open", "", 0.0));
            outputs.push(out("OnClose", &d.name, "Close", "", 0.0));
        }
        let middle = parts
            .iter()
            .flat_map(|p| &p.points)
            .fold(Aabb::EMPTY, |b, q| Aabb::from_points([b.min.min(*q), b.max.max(*q)]));
        let origin = Some(d.at + turned(middle.center(), d.yaw));
        travel = length - lip;
        p.items.push(Item {
            role: format!("{} {}", d.what, i + 1),
            class: "func_door",
            parts,
            at: d.at,
            yaw: d.yaw,
            origin,
            keyvalues,
            outputs,
        });
    }
    travel
}

fn sliding_door(state: &AppState, p: &mut Plan, a: &Args<'_>) -> R<()> {
    let (at, yaw) = (a.vec3("at")?, a.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0));
    let (w, h) =
        (a.opt_f64("width", 16.0, 2048.0)?.unwrap_or(112.0), a.opt_f64("height", 16.0, 2048.0)?.unwrap_or(112.0));
    let depth = a.opt_f64("depth", 1.0, 256.0)?.unwrap_or(6.0);
    let opens = a.opt_enum("opens", &OPENS)?.unwrap_or_else(|| "sides".to_owned());
    let by = a.opt_enum("open_by", &OPEN_BY)?.unwrap_or_else(|| "near".to_owned());
    let wait = a.opt_f64("wait", -1.0, 3600.0)?.unwrap_or(if by == "near" { 1.0 } else { 4.0 });
    let near = by == "near";
    if near && wait < 0.0 {
        return Err("a door that opens when somebody is near closes behind them: wait is 0 or more".to_owned());
    }
    let speed = a.opt_f64("speed", 1.0, 4000.0)?.unwrap_or(100.0);
    let mut press = presses(a)?;
    if by == "button" && press.is_empty() {
        press = beside(state, at, yaw, w / 2.0);
        if press.len() < 2 {
            p.notes.push("no wall was found beside the opening for a button on each side: give buttons".to_owned());
        }
    }
    let half = w / 2.0;
    let name = p.name.clone();
    let mut flags = 0;
    if by == "use" {
        flags |= 256;
    }
    if wait < 0.0 {
        flags |= 32;
    }
    let door = Leaves {
        name: name.clone(),
        what: "leaf".to_owned(),
        at,
        yaw,
        size: [w, h, depth],
        opens: &opens,
        speed,
        // Near a door, its trigger closes it.
        wait: if near { -1.0 } else { wait },
        flags,
        together: by == "use",
        open: false,
    };
    let travel = leaves(state, p, &door);
    p.out.insert("travel".to_owned(), json!(travel));
    p.out.insert("seconds_to_open".to_owned(), json!((travel / speed * 100.0).round() / 100.0));
    if near {
        let zone = block([-80.0, 80.0], [-half + 2.0, half - 2.0], [0.0, h.min(96.0)], "tools/toolstrigger");
        let keyvalues =
            kv(&[("targetname", format!("{name}_near")), ("spawnflags", "1".to_owned()), ("wait", "0.5".to_owned())]);
        // OnTrigger comes again and again while somebody stands there: the door opens again if it was closing.
        let outputs = vec![out("OnTrigger", &name, "Open", "", 0.0), out("OnEndTouchAll", &name, "Close", "", wait)];
        let origin = Some(at + DVec3::Z * (h.min(96.0) / 2.0));
        p.items.push(Item {
            role: "zone".to_owned(),
            class: "trigger_multiple",
            parts: vec![zone],
            at,
            yaw,
            origin,
            keyvalues,
            outputs,
        });
    }
    for b in &press {
        let input = if wait < 0.0 { "Toggle" } else { "Open" };
        p.button(b.at, b.yaw, None, vec![out("OnPressed", &name, input, "", 0.0)])?;
    }
    p.out.insert(
        "inputs".to_owned(),
        json!({ "open": format!("{name},Open"), "close": format!("{name},Close"), "lock": format!("{name},Lock") }),
    );
    Ok(())
}

fn size_of(a: &Args<'_>) -> R<DVec2> {
    Ok(opt_vec2(a, "size", 32.0, 4096.0)?.unwrap_or(DVec2::splat(96.0)))
}

/// The moving body, where people stand on it, and the place and direction of the post with its buttons.
fn body(p: &Plan, a: &Args<'_>, lift: bool, post: f64) -> R<(Vec<Part>, f64, DVec3, f64)> {
    let size = size_of(a)?;
    let (d, w) = (size.x / 2.0, size.y / 2.0);
    let own = a.get("parts").is_some();
    let floor = if own || !lift { 0.0 } else { DECK };
    let mut all = if own { parts_list(a, "parts", &p.look)? } else { p.deck(size, floor - DECK) };
    let rail = |x: f64, y: f64| DVec3::new(x * (d - 2.0), y * (w - 2.0), floor);
    if !own && lift {
        all.extend(p.rail(&[rail(1.0, -1.0), rail(-1.0, -1.0), rail(-1.0, 1.0), rail(1.0, 1.0)])?);
    } else if !own {
        all.extend(p.rail(&[rail(-1.0, 1.0), rail(1.0, 1.0)])?);
        all.extend(p.rail(&[rail(-1.0, -1.0), rail(1.0, -1.0)])?);
    }
    // The post stands inside, on the left: at the front of a lift, in the middle of a shuttle.
    let own_place = opt_vec2(a, "post", -4096.0, 4096.0)?;
    let (x, y) = own_place.map_or(if lift { (d - 8.0, w - 9.0) } else { (0.0, w - 9.0) }, |p| (p.x, p.y));
    if post > 0.0 {
        all.push(block([x - 3.0, x + 3.0], [y - 4.0, y + 4.0], [floor, floor + post], &p.look.dark));
    }
    // Its buttons look at who stands in the middle.
    let along = own_place.map_or(lift, |p| p.x.abs() / d > p.y.abs() / w);
    let (face, yaw) = match (along, x < 0.0, y < 0.0) {
        (true, false, _) => (DVec3::new(x - 3.0, y, floor), 180.0),
        (true, true, _) => (DVec3::new(x + 3.0, y, floor), 0.0),
        (false, _, false) => (DVec3::new(x, y - 4.0, floor), 270.0),
        (false, _, true) => (DVec3::new(x, y + 4.0, floor), 90.0),
    };
    Ok((all, floor, face, yaw))
}

fn extent(parts: &[Part], yaw: f64) -> Aabb {
    Aabb::from_points(parts.iter().flat_map(|p| &p.points).map(|q| turned(*q, yaw)))
}

/// The closest of some places, none too far from it.
fn nearest(places: &[DVec3], to: DVec3) -> usize {
    let d = |i: &usize| places[*i].distance_squared(to);
    (0..places.len()).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap_or(0)
}

fn lift(state: &AppState, p: &mut Plan, a: &Args<'_>) -> R<()> {
    let (at, yaw) = (a.vec3("at")?, a.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0));
    let list = a.get("stops").and_then(Value::as_array).filter(|l| (2..=MAX_STOPS).contains(&l.len()));
    let list = list.ok_or_else(|| format!("stops must be a list of 2 to {MAX_STOPS} heights"))?;
    let mut stops: Vec<f64> = list
        .iter()
        .map(|v| v.as_f64().filter(|z| z.abs() <= 32768.0).ok_or_else(|| "stops must be heights (z)".to_owned()))
        .collect::<R<_>>()?;
    stops.sort_by(f64::total_cmp);
    if stops.windows(2).any(|w| w[1] - w[0] < 16.0) {
        return Err("two stops are less than 16 apart".to_owned());
    }
    if (stops[0] - at.z).abs() > 0.5 {
        return Err(format!("the lowest stop is {} and at is at {}: at is on the lowest floor", stops[0], at.z));
    }
    let auto = a.opt_bool("automatic")?.unwrap_or(false);
    let speed = a.opt_f64("speed", 1.0, 4000.0)?.unwrap_or(120.0);
    let wait = a.opt_f64("wait", -1.0, 3600.0)?.unwrap_or(4.0).max(0.0);
    let post = if auto { 0.0 } else { 48.0 + 6.0 * (stops.len() as f64 - 1.0) };
    let (parts, floor, panel, turn) = body(p, a, true, post)?;
    // The platform stands on the lowest floor, and is flush with the others.
    let pit = a.opt_bool("pit")?.unwrap_or(false);
    let heights: Vec<f64> =
        stops.iter().enumerate().map(|(i, z)| if i == 0 && !pit { *z } else { z - floor }).collect();
    let travel = heights[heights.len() - 1] - heights[0];
    let start = at.with_z(heights[0]);
    let share = |i: usize| short((heights[i] - heights[0]) / travel);
    let name = p.name.clone();
    let sounds = [p.sound(state, "plats/elevator_move_loop1.wav"), p.sound(state, "plats/elevator_large_stop1.wav")];
    let keyvalues = kv(&[
        ("targetname", name.clone()),
        ("movedir", "-90 0 0".to_owned()),
        ("movedistance", short(travel)),
        ("startposition", "0".to_owned()),
        ("speed", short(speed)),
        ("blockdamage", "0".to_owned()),
        ("startsound", sounds[0].clone()),
        ("stopsound", sounds[1].clone()),
    ]);
    let size = extent(&parts, yaw);
    let door = |i: usize| format!("{name}_door_{}", i + 1);
    let to = |i: usize| format!("{name}_to_{}", i + 1);
    // An automatic lift only stops at both ends.
    let served: Vec<usize> = if auto { vec![0, stops.len() - 1] } else { (0..stops.len()).collect() };
    // Seconds a landing door takes, when there are some.
    let mut doors = None;
    if let Some(v) = a.get("doors") {
        let d = args(v, &["width", "height", "distance", "depth", "opens"]).map_err(|e| format!("doors: {e}"))?;
        let get = |k: &str, or: f64| d.opt_f64(k, 1.0, 4096.0).map(|n| n.unwrap_or(or));
        let size = [get("width", size_of(a)?.y)?, get("height", 112.0)?, get("depth", 6.0)?];
        let distance = get("distance", size_of(a)?.x / 2.0 + 16.0)?;
        let opens = d.opt_enum("opens", &OPENS)?.unwrap_or_else(|| "sides".to_owned());
        let speed = 100.0;
        for &i in &served {
            let at = at.with_z(stops[i]) + turned(DVec3::X * distance, yaw);
            let open = i == 0;
            let leaf = Leaves {
                name: door(i),
                what: format!("landing door {} leaf", i + 1),
                at,
                yaw,
                size,
                opens: &opens,
                speed,
                wait: -1.0,
                flags: 0,
                together: false,
                open,
            };
            doors = Some(leaves(state, p, &leaf) / speed);
        }
        p.out.insert("landing_doors".to_owned(), json!(served.iter().map(|i| door(*i)).collect::<Vec<_>>()));
    }
    let call = |i: usize| match doors {
        None => out("OnPressed", &name, "SetPosition", &share(i), 0.0),
        Some(_) => out("OnPressed", &to(i), "Trigger", "", 0.0),
    };
    let outputs = match (auto, doors) {
        (false, _) => Vec::new(),
        (true, None) => {
            vec![out("OnFullyOpen", &name, "Close", "", wait), out("OnFullyClosed", &name, "Open", "", wait)]
        }
        // It leaves once its doors are closed.
        (true, Some(s)) => [("OnFullyOpen", stops.len() - 1, "Close"), ("OnFullyClosed", 0, "Open")]
            .into_iter()
            .flat_map(|(arrived, i, leave)| {
                vec![
                    out(arrived, &door(i), "Open", "", 0.0),
                    out(arrived, &door(i), "Close", "", wait),
                    out(arrived, &name, leave, "", wait + s),
                ]
            })
            .collect(),
    };
    let top = heights[heights.len() - 1] + size.max.z.max(floor + HEAD);
    p.sweep.push(Aabb::new((start + size.min).with_z(heights[0] + size.min.z), (start + size.max).with_z(top)));
    p.items.push(Item {
        role: "platform".to_owned(),
        class: "func_movelinear",
        parts,
        at: start,
        yaw,
        origin: Some(start),
        keyvalues,
        outputs,
    });
    if auto {
        p.logic(
            "auto",
            "logic_auto",
            start + DVec3::Z * (HEAD + 24.0),
            &[("spawnflags", "0".to_owned())],
            match doors {
                None => vec![out("OnMapSpawn", &name, "Open", "", wait.max(1.0))],
                Some(s) => vec![
                    out("OnMapSpawn", &door(0), "Close", "", wait.max(1.0)),
                    out("OnMapSpawn", &name, "Open", "", wait.max(1.0) + s),
                ],
            },
        );
    } else {
        if let Some(s) = doors {
            for i in 0..stops.len() {
                let mut all = Vec::new();
                for j in (0..stops.len()).filter(|j| *j != i) {
                    all.push(out("OnTrigger", &to(j), "CancelPending", "", 0.0));
                    all.push(out("OnTrigger", &door(j), "Close", "", 0.0));
                }
                all.push(out("OnTrigger", &name, "SetPosition", &share(i), s));
                // Nothing tells that it stops between both ends: the door waits for the longest way there.
                let far = heights.iter().map(|h| (h - heights[i]).abs()).fold(0.0, f64::max);
                all.push(out("OnTrigger", &door(i), "Open", "", ((s + far / speed + 0.2) * 100.0).round() / 100.0));
                let over = start + DVec3::Z * (HEAD + 24.0 + 12.0 * i as f64);
                p.logic(&format!("to_{}", i + 1), "logic_relay", over, &[("spawnflags", "2".to_owned())], all);
            }
        }
        // The button of the highest floor is the highest one.
        for i in 0..stops.len() {
            let on = panel + DVec3::Z * (42.0 + 6.0 * i as f64);
            p.button(start + turned(on, yaw), yaw + turn, Some(&name), vec![call(i)])?;
        }
    }
    let places: Vec<DVec3> = stops.iter().map(|z| at.with_z(z + 48.0)).collect();
    let press = presses(a)?;
    let mut called = vec![false; stops.len()];
    for (i, b) in press.iter().enumerate() {
        let s = b.stop.unwrap_or_else(|| nearest(&places, DVec3::new(at.x, at.y, b.at.z)));
        if s >= stops.len() {
            return Err(format!("buttons[{i}]: stop goes from 0 to {}", stops.len() - 1));
        }
        called[s] = true;
        p.button(b.at, b.yaw, None, vec![call(s)])?;
    }
    let missing: Vec<String> = (0..stops.len()).filter(|i| !called[*i]).map(|i| short(stops[i])).collect();
    if !auto && !missing.is_empty() {
        p.notes.push(format!(
            "no call button at z {}: who stands there cannot call the lift (buttons)",
            missing.join(", ")
        ));
    }
    let calls: Vec<Value> = (0..stops.len())
        .map(|i| match call(i) {
            c if c.param.is_empty() => json!({ "z": stops[i], "call": format!("{},{}", c.target, c.input) }),
            c => json!({ "z": stops[i], "call": format!("{},{},{}", c.target, c.input, c.param) }),
        })
        .collect();
    p.out.insert("stops".to_owned(), json!(calls));
    p.out.insert("seconds_end_to_end".to_owned(), json!((travel / speed * 10.0).round() / 10.0));
    Ok(())
}

fn shuttle(state: &AppState, p: &mut Plan, a: &Args<'_>) -> R<()> {
    let list = a.get("points").and_then(Value::as_array).filter(|l| (2..=MAX_POINTS).contains(&l.len()));
    let list = list.ok_or_else(|| format!("points must be a list of 2 to {MAX_POINTS} points"))?;
    let points: Vec<DVec3> = list.iter().map(|v| args(&json!({ "p": v }), &["p"])?.vec3("p")).collect::<R<_>>()?;
    if points.windows(2).any(|w| w[0].distance(w[1]) < 16.0) {
        return Err("two points that follow are less than 16 apart".to_owned());
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    let turns = a.opt_bool("turns")?.unwrap_or(false);
    let along = (last - first).truncate();
    let ahead = if along.length() > 1.0 { along.y.atan2(along.x).to_degrees().round() } else { 0.0 };
    let yaw = match a.opt_f64("yaw", -360.0, 360.0)? {
        Some(_) if turns => return Err("a shuttle that turns looks along its track: leave yaw out".to_owned()),
        // The game turns it along the track from there.
        None if turns => 0.0,
        y => y.unwrap_or(ahead),
    };
    let auto = a.opt_bool("automatic")?.unwrap_or(false);
    let speed = a.opt_f64("speed", 1.0, 4000.0)?.unwrap_or(200.0);
    let wait = a.opt_f64("wait", -1.0, 3600.0)?.unwrap_or(4.0).max(0.0);
    let (parts, _, panel, turn) = body(p, a, false, if auto { 0.0 } else { 48.0 })?;
    let name = p.name.clone();
    let way = |r: &str| format!("{name}_{r}");
    let size = extent(&parts, yaw);
    for w in points.windows(2) {
        let n = (w[0].distance(w[1]) / 32.0).ceil().clamp(1.0, 64.0);
        for i in 0..=n as usize {
            let at = w[0].lerp(w[1], i as f64 / n);
            p.sweep.push(Aabb::new(at + size.min, at + size.max.max(DVec3::new(size.max.x, size.max.y, HEAD))));
        }
    }
    let sounds = [
        p.sound(state, "ambient/machines/train_idle.wav"),
        p.sound(state, "plats/tram_hit1.wav"),
        p.sound(state, "plats/tram_hit4.wav"),
    ];
    let keyvalues = kv(&[
        ("targetname", name.clone()),
        ("target", way("track_1")),
        ("startspeed", short(speed)),
        ("speed", "0".to_owned()),
        // With any other type it never comes back from the last point.
        ("velocitytype", "0".to_owned()),
        ("orientationtype", if turns { "1" } else { "0" }.to_owned()),
        ("wheels", "50".to_owned()),
        ("height", "0".to_owned()),
        ("bank", "0".to_owned()),
        ("dmg", "0".to_owned()),
        // Players do not drive it, and do not block it.
        ("spawnflags", if turns { "514" } else { "530" }.to_owned()),
        ("volume", "8".to_owned()),
        ("MoveSound", sounds[0].clone()),
        ("StartSound", sounds[1].clone()),
        ("StopSound", sounds[2].clone()),
        ("MoveSoundMinPitch", "70".to_owned()),
        ("MoveSoundMaxPitch", "100".to_owned()),
    ]);
    p.items.push(Item {
        role: "body".to_owned(),
        class: "func_tracktrain",
        parts,
        at: first,
        yaw,
        origin: Some(first),
        keyvalues,
        outputs: vec![],
    });
    for (i, q) in points.iter().enumerate() {
        let n = i + 1;
        let mut more = vec![("orientationtype", if turns { "1" } else { "0" }.to_owned())];
        if n < points.len() {
            more.push(("target", way(&format!("track_{}", n + 1))));
        }
        let outputs = match n {
            1 => vec![out("OnPass", &way("at_first"), "Trigger", "", 0.0)],
            _ if n == points.len() => vec![out("OnPass", &way("at_last"), "Trigger", "", 0.0)],
            _ => Vec::new(),
        };
        p.logic(&format!("track_{n}"), "path_track", *q, &more, outputs);
    }
    // At an end, only the departure for the other one is enabled; on the way, only the arrival.
    let over = |k: f64| first + DVec3::Z * (HEAD + 24.0 + 12.0 * k);
    for (k, (to, from, input)) in
        [("last", "first", "StartForward"), ("first", "last", "StartBackward")].into_iter().enumerate()
    {
        let (go, at, back) = (way(&format!("go_{to}")), way(&format!("at_{to}")), way(&format!("go_{from}")));
        let relay = |off: bool| [("StartDisabled", i32::from(off).to_string()), ("spawnflags", "2".to_owned())];
        p.logic(
            &format!("go_{to}"),
            "logic_relay",
            over(k as f64),
            &relay(to == "first"),
            vec![
                out("OnTrigger", &go, "Disable", "", 0.0),
                out("OnTrigger", &at, "Enable", "", 0.0),
                out("OnTrigger", &name, input, "", 1.0),
            ],
        );
        let mut arrive = vec![
            out("OnTrigger", &name, "Stop", "", 0.0),
            out("OnTrigger", &at, "Disable", "", 0.0),
            out("OnTrigger", &back, "Enable", "", 1.0),
        ];
        if auto {
            arrive.push(out("OnTrigger", &back, "Trigger", "", wait.max(1.1)));
        }
        p.logic(&format!("at_{to}"), "logic_relay", over(k as f64 + 2.0), &relay(true), arrive);
    }
    let go = |end: usize| way(if end == 0 { "go_first" } else { "go_last" });
    if auto {
        p.logic(
            "auto",
            "logic_auto",
            over(4.0),
            &[("spawnflags", "0".to_owned())],
            vec![out("OnMapSpawn", &go(1), "Trigger", "", wait.max(1.0))],
        );
    } else {
        let on = first + turned(panel + DVec3::Z * 42.0, yaw);
        let both = [1, 0].map(|e| out("OnPressed", &go(e), "Trigger", "", 0.0)).to_vec();
        p.button(on, yaw + turn, Some(&name), both)?;
    }
    let press = presses(a)?;
    let mut called = [false; 2];
    for (i, b) in press.iter().enumerate() {
        let end = b.stop.unwrap_or_else(|| nearest(&[first, last], b.at));
        if end > 1 {
            return Err(format!("buttons[{i}]: stop is 0 (first point) or 1 (last point)"));
        }
        called[end] = true;
        p.button(b.at, b.yaw, None, vec![out("OnPressed", &go(end), "Trigger", "", 0.0)])?;
    }
    if !auto && called != [true; 2] {
        p.notes.push("without a call button at each end, who stays behind cannot call it back (buttons)".to_owned());
    }
    let length: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    p.out.insert("seconds_end_to_end".to_owned(), json!((length / speed * 10.0).round() / 10.0));
    p.out.insert("goes_below_points".to_owned(), json!((-size.min.z).max(0.0)));
    let names = json!({ "send_to_last": format!("{},Trigger", go(1)), "send_to_first": format!("{},Trigger", go(0)),
        "on_arrival": [way("at_first"), way("at_last")], "parentname": name });
    p.out.insert("inputs".to_owned(), names);
    Ok(())
}

fn single_button(p: &mut Plan, a: &Args<'_>) -> R<()> {
    let (at, yaw) = (a.vec3("at")?, a.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0));
    let list = a.get("targets").and_then(Value::as_array).filter(|l| !l.is_empty() && l.len() <= MAX_BUTTONS);
    let list = list.ok_or("a button needs targets: what it does when pressed")?;
    let mut outputs = Vec::new();
    for (i, v) in list.iter().enumerate() {
        let one = || -> R<Connection> {
            let t = args(v, &["target", "input", "parameter", "delay"])?;
            let text = |k: &str| -> R<String> {
                let s = t.opt_str(k, MAX_NAME)?.unwrap_or("").trim().to_owned();
                check_name(&s).map(|()| s)
            };
            let c = out(
                "OnPressed",
                &text("target")?,
                &text("input")?,
                &text("parameter")?,
                t.opt_f64("delay", 0.0, 3600.0)?.unwrap_or(0.0),
            );
            if c.target.is_empty() || c.input.is_empty() {
                Err("target and input are needed".to_owned())
            } else {
                Ok(c)
            }
        };
        outputs.push(one().map_err(|e| format!("targets[{i}]: {e}"))?);
    }
    p.button(at, yaw, None, outputs)
}

/// The solids that stand where the body passes.
fn in_the_way(state: &AppState, sweep: &[Aabb]) -> Vec<u32> {
    let boxes: Vec<Aabb> = sweep
        .iter()
        .map(|b| Aabb::new(b.min + DVec3::splat(0.5), b.max - DVec3::splat(0.5)))
        .filter(|b| b.min.cmplt(b.max).all())
        .collect();
    let all = boxes.iter().fold(Aabb::EMPTY, |a, b| Aabb::from_points([a.min.min(b.min), a.max.max(b.max)]));
    let scene = state.doc.scene();
    let over = |a: &Aabb, b: &Aabb| a.min.cmplt(b.max).all() && b.min.cmplt(a.max).all();
    let solid = |id: &u32| {
        scene.solid(*id).is_some_and(|n| match n.owner {
            hp_editor::Owner::World => true,
            hp_editor::Owner::Entity(e) => scene.entity(e).is_some_and(|e| !non_solid_class(&e.entity.classname)),
        })
    };
    let mut ids: Vec<u32> = scene
        .solids()
        .keys()
        .copied()
        .filter(|id| {
            let Some(b) = scene.solid_bounds(*id).filter(|b| over(b, &all)) else { return false };
            solid(id) && boxes.iter().any(|x| over(&b, x) && obj_in_box(state, solid_obj(state, *id, false), x, false))
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn free_name(state: &AppState, a: &Args<'_>, kind: &str) -> R<String> {
    let taken = |n: &str| {
        let under = format!("{n}_");
        state.doc.scene().entities().values().any(|e| {
            e.entity.get("targetname").is_some_and(|t| {
                t.eq_ignore_ascii_case(n) || t.get(..under.len()).is_some_and(|s| s.eq_ignore_ascii_case(&under))
            })
        })
    };
    if let Some(n) = a.opt_str("name", 64)? {
        let n = n.trim();
        check_name(n)?;
        if n.is_empty() || n.starts_with('!') || n.contains('*') {
            return Err("name must be a plain name".to_owned());
        }
        return if taken(n) { Err(format!("the name {n} is taken by other entities")) } else { Ok(n.to_owned()) };
    }
    (1..10_000).map(|i| format!("{kind}_{i}")).find(|n| !taken(n)).ok_or_else(|| "no free name".to_owned())
}

/// The arguments that a kind takes; a wrong one is an idea that would be lost without a word.
fn own_keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "sliding_door" => &["at", "yaw", "width", "height", "depth", "opens", "open_by", "buttons", "speed", "wait"],
        "lift" => {
            &["at", "yaw", "stops", "size", "parts", "post", "pit", "doors", "buttons", "automatic", "speed", "wait"]
        }
        "shuttle" => &["yaw", "points", "turns", "size", "parts", "post", "buttons", "automatic", "speed", "wait"],
        _ => &["at", "yaw", "targets"],
    }
}

fn build_mechanism(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let kind = a.opt_enum("kind", &KINDS)?.ok_or("kind is required")?;
    let own = own_keys(&kind);
    for k in KINDS.iter().flat_map(|k| own_keys(k)) {
        if a.get(k).is_some() && !own.contains(k) {
            return Err(format!("{k} is not for a {kind}, which takes {}", own.join(", ")));
        }
    }
    let look = object_look(state, a)?;
    let button = match a.opt_str("button_material", MAX_NAME)? {
        Some(m) => material_name(m)?,
        None if state.assets.materials().iter().any(|m| m.name.eq_ignore_ascii_case(PUSH)) => PUSH.to_owned(),
        None => look.accent.clone(),
    };
    let scale = a.opt_f64("texture_scale", 0.01, 16.0)?.unwrap_or(0.25);
    let see_through = state.assets.material_info_now(&look.main).is_some_and(|i| i.shows_alpha);
    let mut p = Plan {
        name: free_name(state, a, &kind)?,
        look,
        see_through,
        button,
        sounds: a.opt_bool("sounds")?.unwrap_or(true),
        items: Vec::new(),
        sweep: Vec::new(),
        out: serde_json::Map::new(),
        notes: Vec::new(),
    };
    match kind.as_str() {
        "sliding_door" => sliding_door(state, &mut p, a)?,
        "lift" => lift(state, &mut p, a)?,
        "shuttle" => shuttle(state, &mut p, a)?,
        _ => single_button(&mut p, a)?,
    }
    let way = in_the_way(state, &p.sweep);
    let (sizes, missing) = known(state, &p.items.iter().flat_map(|i| &i.parts).collect::<Vec<_>>());
    p.notes.extend(missing);
    let size = |m: &str| sizes.get(m).copied();
    let mut next = state.doc.peek_next_side_id();
    let mut ready = Vec::with_capacity(p.items.len());
    for mut i in std::mem::take(&mut p.items) {
        let solids = brushes(state, &i.parts, (i.at, i.yaw), scale, &size, &mut next)?.0;
        if !solids.is_empty()
            && let Some(o) = i.origin
        {
            // A turned place carries the rounding of its sine.
            i.keyvalues.push(("origin".to_owned(), fmt_vec3((o * 1000.0).round() / 1000.0)));
        }
        let origin = i.keyvalues.iter().find(|(k, _)| k == "origin").cloned();
        // The defaults of the class come first, but not its origin.
        let mut kv = new_keyvalues(state, i.class, std::mem::take(&mut i.keyvalues));
        kv.retain(|(k, _)| !k.eq_ignore_ascii_case("origin"));
        kv.extend(origin);
        ready.push((i, kv, solids));
    }
    let (ids, group) = edit(state, "build_mechanism", |doc| {
        let mut ids = Vec::with_capacity(ready.len());
        for (i, kv, solids) in &mut ready {
            let id = if solids.is_empty() {
                doc.create_point_entity(i.class, i.at, kv)?
            } else {
                doc.create_brush_entity(i.class, kv, std::mem::take(solids))?
            };
            if !i.outputs.is_empty() {
                doc.set_connections(id, std::mem::take(&mut i.outputs))?;
            }
            ids.push(id);
        }
        let objs: Vec<ObjRef> = ids.iter().map(|id| ObjRef::Entity(*id)).collect();
        let group = doc.group(&objs)?;
        doc.select(&objs, SelectOp::Replace);
        Ok::<_, EditError>((ids, group))
    })?;
    // The track and the logic are found by their names: only what one sees or presses is listed.
    let list: Vec<Value> = ids
        .iter()
        .zip(&ready)
        .filter(|(_, (i, _, _))| !i.parts.is_empty() && i.class != "func_detail")
        .map(|(id, (i, _, _))| json!({ "id": id, "class": i.class, "what": i.role }))
        .collect();
    let mut out = json!({ "name": p.name, "group_id": group, "entities": list });
    if let Some(o) = out.as_object_mut() {
        o.append(&mut p.out);
    }
    if !way.is_empty() {
        out["in_the_way"] = json!(way.iter().take(50).collect::<Vec<_>>());
        p.notes.push("the solids of in_the_way stand where it moves: cut an opening, or move it".to_owned());
    }
    if !p.notes.is_empty() {
        out["notes"] = json!(p.notes);
    }
    Ok(ToolResult::json(out))
}

#[cfg(test)]
mod tests {
    use super::super::semantic_tests::{err, ok};
    use super::*;

    fn named<'a>(s: &'a AppState, name: &str) -> Vec<&'a hp_vmf::Entity> {
        let scene = s.doc.scene();
        scene.entities().values().map(|n| &n.entity).filter(|e| e.get("targetname") == Some(name)).collect()
    }

    fn wires(e: &hp_vmf::Entity) -> Vec<String> {
        e.connections.iter().map(|c| format!("{} {},{},{},{}", c.output, c.target, c.input, c.param, c.delay)).collect()
    }

    /// A wall across x 4000 with an opening, 16 thick, far from the sample map.
    fn wall(s: &mut AppState) {
        let boxes = json!([
            { "min": [3992, -400, 0], "max": [4008, -56, 200] }, { "min": [3992, 56, 0], "max": [4008, 400, 200] },
            { "min": [3992, -56, 112], "max": [4008, 56, 200] }, { "min": [3600, -400, -16], "max": [4400, 400, 0] },
        ]);
        for b in boxes.as_array().unwrap() {
            ok(s, "create_brush", json!({ "min": b["min"], "max": b["max"], "material": "custom/wall" }));
        }
    }

    #[test]
    fn a_door_opens_to_both_sides_for_who_comes_near() {
        let mut s = hp_app::testing::test_state();
        wall(&mut s);
        let before = s.doc.history_len().0;
        let r = ok(
            &mut s,
            "build_mechanism",
            json!({ "kind": "sliding_door", "at": [4000, 0, 0], "accent": "custom/stripe" }),
        );
        assert_eq!((s.doc.history_len().0, s.doc.undo_label()), (before + 1, Some("MCP: build_mechanism")));
        assert_eq!((&r["name"], &r["travel"]), (&json!("sliding_door_1"), &json!(52.0)));
        let leaves = named(&s, "sliding_door_1");
        let mut way: Vec<_> = leaves.iter().map(|e| (e.get("movedir"), e.get("origin"))).collect();
        way.sort_unstable();
        // Each leaf goes to its own side, by its width less the lip.
        assert_eq!(way, [(Some("0 270 0"), Some("4000 -28 56")), (Some("0 90 0"), Some("4000 28 56"))]);
        assert!(leaves.iter().all(|e| e.get("lip") == Some("4") && e.get("wait") == Some("-1")));
        let zone = named(&s, "sliding_door_1_near");
        assert_eq!(wires(zone[0]), ["OnTrigger sliding_door_1,Open,,0", "OnEndTouchAll sliding_door_1,Close,,1"]);

        // By buttons: one on each face of the wall, on the right hand of who comes.
        let r = ok(
            &mut s,
            "build_mechanism",
            json!({ "kind": "sliding_door", "at": [4000, 0, 0], "open_by": "button", "opens": "up", "wait": -1, "name": "gate" }),
        );
        assert!(r.get("notes").is_none(), "{r}");
        assert_eq!(named(&s, "gate")[0].get("movedir"), Some("-90 0 0"));
        let at = |n: &str| named(&s, n)[0].get("origin").and_then(hp_vmf::parse_vec3).unwrap();
        let (a, b) = (at("gate_button_1"), at("gate_button_2"));
        assert!(
            a.distance(DVec3::new(4011.25, 80.0, 48.0)) < 0.01 && b.distance(DVec3::new(3988.75, -80.0, 48.0)) < 0.01,
            "{a} {b}"
        );
        assert_eq!(wires(named(&s, "gate_button_1")[0]), ["OnPressed gate,Toggle,,0"]);

        assert!(
            err(&mut s, "build_mechanism", json!({ "kind": "sliding_door", "at": [0, 0, 0], "name": "gate" }))
                .contains("is taken")
        );
        assert!(
            err(&mut s, "build_mechanism", json!({ "kind": "sliding_door", "at": [0, 0, 0], "stops": [0, 100] }))
                .contains("stops is not for a sliding_door")
        );
        ok(&mut s, "undo", json!({}));
        assert!(named(&s, "gate").is_empty() && named(&s, "gate_button_1").is_empty(), "one step back takes all of it");
    }

    #[test]
    fn a_lift_goes_to_each_floor_and_tells_what_stands_in_its_way() {
        let mut s = hp_app::testing::test_state();
        let ask = json!({ "kind": "lift", "at": [4000, 0, 0], "stops": [256, 0, 128], "yaw": 90,
            "buttons": [{ "at": [4080, 60, 48] }, { "at": [4080, 60, 304] }] });
        let r = ok(&mut s, "build_mechanism", ask.clone());
        let lift = named(&s, "lift_1")[0];
        // It stands on the lowest floor and is flush with the highest one: its floor is 4 thick.
        assert_eq!((lift.get("movedistance"), lift.get("origin")), (Some("252"), Some("4000 0 0")));
        assert_eq!(r["stops"][1]["call"], json!("lift_1,SetPosition,0.492063"));
        assert!(r["notes"][0].as_str().unwrap().contains("no call button at z 128"), "{r}");
        // Three on board, then the two calls, each to its own floor.
        let to: Vec<String> = (1..=5).map(|i| wires(named(&s, &format!("lift_1_button_{i}"))[0]).remove(0)).collect();
        let share = |v: &str| format!("OnPressed lift_1,SetPosition,{v},0");
        assert_eq!(to, [share("0"), share("0.492063"), share("1"), share("0"), share("1")]);
        assert_eq!(named(&s, "lift_1_button_1")[0].get("parentname"), Some("lift_1"));
        assert_eq!(named(&s, "lift_1_button_4")[0].get("parentname"), None);
        assert!(r.get("in_the_way").is_none(), "{r}");

        // A floor of the second storey without an opening.
        let slab = ok(
            &mut s,
            "create_brush",
            json!({ "min": [5000, -200, 112], "max": [5400, 200, 128], "material": "custom/wall" }),
        );
        let r = ok(
            &mut s,
            "build_mechanism",
            json!({ "kind": "lift", "at": [5200, 0, 0], "stops": [0, 128], "automatic": true }),
        );
        assert_eq!(r["in_the_way"], slab["solid_ids"], "{r} {slab}");
        assert_eq!(wires(named(&s, "lift_2")[0]), ["OnFullyOpen lift_2,Close,,4", "OnFullyClosed lift_2,Open,,4"]);
        assert!(named(&s, "lift_2_button_1").is_empty());

        let mut wrong = ask.clone();
        wrong["at"] = json!([4000, 0, 64]);
        assert!(err(&mut s, "build_mechanism", wrong).contains("at is on the lowest floor"));
        let mut wrong = ask;
        wrong["buttons"] = json!([{ "at": [0, 0, 0], "stop": 3 }]);
        assert!(err(&mut s, "build_mechanism", wrong).contains("stop goes from 0 to 2"));
    }

    #[test]
    fn the_landing_doors_of_a_lift_open_where_it_is() {
        let mut s = hp_app::testing::test_state();
        let ask = json!({ "kind": "lift", "name": "up", "at": [4000, 0, 0], "stops": [0, 120, 360], "yaw": 180,
            "doors": {}, "post": [-40, 0], "buttons": [{ "at": [3930, 80, 168] }] });
        let r = ok(&mut s, "build_mechanism", ask.clone());
        assert_eq!(r["landing_doors"], json!(["up_door_1", "up_door_2", "up_door_3"]));
        assert_eq!(r["stops"][1], json!({ "z": 120.0, "call": "up_to_2,Trigger" }));
        // The platform is 96 deep: 8 free in front of it, then the wall of 16.
        let leaves = named(&s, "up_door_2");
        assert!(leaves.iter().all(|e| e.get("origin").is_some_and(|o| o.starts_with("3936 ") && o.ends_with(" 176"))));
        assert_eq!(leaves.len(), 2);
        // The lift waits below: this door alone starts open.
        let open = |n: &str| named(&s, n).iter().all(|e| e.get("spawnpos") == Some("1"));
        assert!(open("up_door_1") && !open("up_door_2") && !open("up_door_3"));
        // The leaves need 0.44 s, and the longest way to the second floor comes from the third: 244 units at 120.
        assert_eq!(
            wires(named(&s, "up_to_2")[0]),
            [
                "OnTrigger up_to_1,CancelPending,,0",
                "OnTrigger up_door_1,Close,,0",
                "OnTrigger up_to_3,CancelPending,,0",
                "OnTrigger up_door_3,Close,,0",
                "OnTrigger up,SetPosition,0.325843,0.44",
                "OnTrigger up_door_2,Open,,2.64",
            ]
        );
        for (button, relay) in [(1, 1), (2, 2), (3, 3), (4, 2)] {
            let b = named(&s, &format!("up_button_{button}"))[0];
            assert_eq!(wires(b), [format!("OnPressed up_to_{relay},Trigger,,0")]);
        }
        // The post is at the back, and its buttons look at who stands in the middle: to the front, at -x.
        assert_eq!(named(&s, "up_button_1")[0].get("movedir"), Some("0 0 0"));

        let r = ok(
            &mut s,
            "build_mechanism",
            json!({ "kind": "lift", "name": "auto", "at": [5000, 0, 0], "stops": [0, 120, 360], "doors": { "width": 64 },
                "automatic": true }),
        );
        assert_eq!(r["landing_doors"], json!(["auto_door_1", "auto_door_3"]), "it does not stop at the second floor");
        assert_eq!(
            wires(named(&s, "auto")[0]),
            [
                "OnFullyOpen auto_door_3,Open,,0",
                "OnFullyOpen auto_door_3,Close,,4",
                "OnFullyOpen auto,Close,,4.288",
                "OnFullyClosed auto_door_1,Open,,0",
                "OnFullyClosed auto_door_1,Close,,4",
                "OnFullyClosed auto,Open,,4.288",
            ]
        );
        let mut wrong = ask;
        (wrong["name"], wrong["doors"]) = (json!("other"), json!({ "wide": 4 }));
        assert!(err(&mut s, "build_mechanism", wrong).contains("doors: "));
    }

    #[test]
    fn a_shuttle_comes_back() {
        let mut s = hp_app::testing::test_state();
        let r = ok(
            &mut s,
            "build_mechanism",
            json!({ "kind": "shuttle", "name": "car", "points": [[4000, 0, 64], [4000, 500, 32], [4000, 1000, 64]],
            "parts": [{ "kind": "box", "min": [-60, -40, -4], "max": [60, 40, 0], "faces": { "front": "custom/front" } }] }),
        );
        assert_eq!(r["seconds_end_to_end"], json!(5.0));
        assert!(r["notes"][0].as_str().unwrap().contains("call button at each end"), "{r}");
        let car = named(&s, "car")[0];
        assert_eq!((car.get("target"), car.get("origin")), (Some("car_track_1"), Some("4000 0 64")));
        // The front looks along the track, at +y.
        let id = r["entities"][0]["id"].as_u64().unwrap() as u32;
        let scene = s.doc.scene();
        let front = scene
            .entity_solid_ids(id)
            .iter()
            .flat_map(|i| &scene.solid(*i).unwrap().solid.sides)
            .find(|f| f.material == "custom/front");
        assert!(front.unwrap().normal().y > 0.99);
        assert_eq!(car.get("velocitytype"), Some("0"), "with another one the engine never lets it come back");
        // The node where it starts again may fire once more as it leaves: nothing but the arrival relay hears it, and
        // that one is off until the shuttle comes back to it.
        assert_eq!(wires(named(&s, "car_track_3")[0]), ["OnPass car_at_last,Trigger,,0"]);
        assert!(named(&s, "car_track_2")[0].connections.is_empty());
        for (end, other, input) in [("last", "first", "StartForward"), ("first", "last", "StartBackward")] {
            let (go, at) = (named(&s, &format!("car_go_{end}"))[0], named(&s, &format!("car_at_{end}"))[0]);
            assert_eq!(
                (go.get("StartDisabled"), at.get("StartDisabled")),
                (Some(if end == "last" { "0" } else { "1" }), Some("1"))
            );
            assert_eq!(
                wires(go),
                [
                    format!("OnTrigger car_go_{end},Disable,,0"),
                    format!("OnTrigger car_at_{end},Enable,,0"),
                    format!("OnTrigger car,{input},,1")
                ]
            );
            assert_eq!(
                wires(at),
                [
                    "OnTrigger car,Stop,,0".to_owned(),
                    format!("OnTrigger car_at_{end},Disable,,0"),
                    format!("OnTrigger car_go_{other},Enable,,1")
                ]
            );
        }
        assert_eq!(
            wires(named(&s, "car_button_1")[0]),
            ["OnPressed car_go_last,Trigger,,0", "OnPressed car_go_first,Trigger,,0"]
        );
        let short = json!({ "kind": "shuttle", "points": [[0, 0, 0], [0, 0, 8]] });
        assert!(err(&mut s, "build_mechanism", short).contains("less than 16"));
        let both = json!({ "kind": "shuttle", "points": [[0, 0, 0], [0, 100, 0]], "turns": true, "yaw": 90 });
        assert!(err(&mut s, "build_mechanism", both).contains("leave yaw out"));
    }

    #[test]
    fn a_button_does_what_it_is_asked() {
        let mut s = hp_app::testing::test_state();
        ok(
            &mut s,
            "build_mechanism",
            json!({ "kind": "button", "name": "alarm", "at": [4000, 0, 48], "yaw": 180, "sounds": false,
            "targets": [{ "target": "siren", "input": "PlaySound" }, { "target": "lamps", "input": "SetPattern", "parameter": "amamam", "delay": 0.5 }] }),
        );
        let b = named(&s, "alarm_button_1")[0];
        assert_eq!(wires(b), ["OnPressed siren,PlaySound,,0", "OnPressed lamps,SetPattern,amamam,0.5"]);
        assert_eq!((b.get("sounds"), b.get("origin")), (Some("0"), Some("3996.75 0 48")));
        assert!(err(&mut s, "build_mechanism", json!({ "kind": "button", "at": [0, 0, 0] })).contains("needs targets"));
        let comma = json!({ "kind": "button", "at": [0, 0, 0], "targets": [{ "target": "a,b", "input": "Open" }] });
        assert!(err(&mut s, "build_mechanism", comma).contains("targets[0]"));
    }
}
