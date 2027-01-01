//! What a map needs and the game does not have: clean surfaces, signs, and objects made of brushes.

use std::collections::HashMap;

use glam::{DVec2, DVec3};
use hp_app::AppState;
use hp_editor::{EditError, ObjRef, SelectOp};
use hp_geom::parts::{self, Lattice, Look, MAX_PARTS, Part, Railing};
use hp_geom::{Aabb, build_solid, fit_texture};
use hp_mcp::protocol::ToolResult;
use hp_shader::{BakeOptions, Graph, ImageCache, ImageLoader, RgbaImage};
use hp_vmf::Side;
use serde_json::{Map, Value, json};

use super::semantic::*;
use super::sign::{Band, Line, Rgb, SYMBOLS, Sign, draw};
use super::tools::{
    ApplyFn, Args, MAX_NAME, Outcome, R, Worker, args, bounds_json, check_class, edit, material_name, material_warning,
};
use super::tools_shader::bake_target;

const MAX_OBJECT_PARTS: usize = 256;
const MAX_COPIES: usize = 256;
const SURFACE_IDS: &[&str] = &[
    "cast_concrete",
    "smooth_concrete",
    "wall_panels",
    "resin_floor",
    "ceiling_tiles",
    "tread_plate",
    "painted_metal",
    "hazard_stripes",
];
const STYLES: [&str; 7] = ["plain", "dark", "info", "warning", "danger", "exit", "screen"];
const BANDS: [&str; 4] = ["left", "right", "top", "bottom"];
const KINDS: [&str; 11] =
    ["box", "beam", "cylinder", "hull", "railing", "lattice", "desk", "cabinet", "table", "shelf", "glass_case"];
const WAYS: [(&str, DVec3); 6] = [
    ("front", DVec3::X),
    ("back", DVec3::NEG_X),
    ("left", DVec3::Y),
    ("right", DVec3::NEG_Y),
    ("top", DVec3::Z),
    ("bottom", DVec3::NEG_Z),
];

domain! { "surfaces and built objects";
    create_surface: Edit, "Create a clean surface",
        "Make a clean, realistic material without any image: cast_concrete (plates with tie holes), smooth_concrete \
        (small pieces), wall_panels, resin_floor, ceiling_tiles, tread_plate, painted_metal, hazard_stripes. It tiles, \
        with a normal map where there is relief and light reflections where they belong. Written in a custom texture \
        folder with its shader graph (name.hpshader), so it can be changed later. At texture scale 0.25 a texture of \
        1024 pixels covers 256 units: columns and rows are the plates in these 256 units. Make a small family for a \
        whole map (one wall, one floor, one ceiling, one dark tone, one accent color) and use it everywhere.",
        {
            "kind": choice("Kind of surface.", SURFACE_IDS),
            "name": string("Name of the material (letters, digits, _ and -)."),
            "folder": integer("Custom texture folder index (list_asset_sources). Default: the first enabled one.", 0, 255),
            "subfolder": string("Subfolder inside it, like the name of the map."),
            "color": string("Color, \"158 160 160\" or \"#9ea0a0\" (default: that of the kind)."),
            "columns": integer("Plates across the texture (default: by kind).", 1, 64),
            "rows": integer("Plates down the texture (default: by kind).", 1, 64),
            "staggered": boolean("Shift every second row by half a plate (default false)."),
            "reflection": number("Strength of the reflections, 0 for none (default: by kind). They need env_cubemap entities.", 0.0, 1.0),
            "surface_prop": string("$surfaceprop, the sound of steps (default: by kind)."),
            "size": integer("Side of the texture in pixels (default 1024).", 64, 2048),
            "seed": integer("Another seed gives other clouds (default 1).", 0, 9999),
            "overwrite": boolean("Replace existing files (default false)."),
        }, ["kind", "name"];
    create_sign: Edit, "Create a sign",
        "Draw a sign and hang it on a wall: a board with one or more lines of text in any language, a style, a symbol, \
        a band. The text is centered and takes the size that fits; lines choose their own sizes. Without at, only the \
        material is made. style sets the colors: plain (white), dark, info (blue), warning (yellow), danger (red), \
        exit (green), screen (dark and shining by itself, for a monitor). Name rooms and directions this way: a place \
        with readable signs looks real. Letters of 5 to 8 units read well at 256 units, a door sign is about 96x20.",
        {
            "name": string("Name of the material (letters, digits, _ and -)."),
            "text": string("Lines separated by a line break: the first one is bold, the next ones smaller."),
            "lines": {
                "type": "array", "maxItems": 12,
                "items": object(json!({
                    "text": string("Text."), "size": number("Height of a capital letter in units.", 0.5, 512.0),
                    "color": string("Color, \"255 255 255\"."), "bold": boolean("Bold (default: the first line)."),
                }), &["text"]),
                "description": "Lines with their own size and color (instead of text).",
            },
            "style": choice("Colors (default plain).", &STYLES),
            "width": number("Width of the board (default 96).", 4.0, 2048.0),
            "height": number("Height of the board (default 24).", 4.0, 2048.0),
            "background": string("Color of the board (default: the style)."),
            "color": string("Color of the text and of the symbol (default: the style)."),
            "symbol": choice("Symbol beside the text (default none).", &SYMBOLS),
            "band": choice("Side with a band.", &BANDS),
            "band_color": string("Color of the band (default 232 176 18)."),
            "band_striped": boolean("Warning stripes on the band (default false)."),
            "border": number("Width of a line around the board (default 0).", 0.0, 32.0),
            "align": choice("Alignment of the text (default center).", &["left", "center", "right"]),
            "at": vec3("Middle of the back of the board, on the surface of the wall."),
            "yaw": number("Where the front looks: 0 is +x, 90 +y, 180 -x, 270 -y (default 0).", -360.0, 360.0),
            "depth": number("Thickness of the board (default 1).", 0.25, 64.0),
            "edge": string("Material of its sides and back (default tools/toolsblack)."),
            "folder": integer("Custom texture folder index (list_asset_sources). Default: the first enabled one.", 0, 255),
            "subfolder": string("Subfolder inside it, like the name of the map."),
            "overwrite": boolean("Replace existing files (default false)."),
        }, ["name"];
    build_object: Edit, "Build an object from parts",
        "Build one object out of many small brushes in one call, and place any number of copies: machines, gates, \
        frames, footbridges, pylons, furniture. Parts are given around the origin of the object, whose front looks at \
        +x; at and yaw then place it, each copy being one func_detail (or entity_class). Kinds: box (min, max), beam \
        (from, to, size [width, height], roll), cylinder (from, to, radius, radius_end, sides), hull (points, a convex \
        shape), railing (points on the floor, height 40, spacing 64, bar 2, rails 2, toe 4), lattice (from, to, width, \
        width_end, bar 6, brace 3, bays, crossed: masts and girders), and furniture that stands on its origin with its \
        back at x 0: desk (size, count screens), cabinet (size, count doors: lockers, racks), table (size; low, it is a \
        bench), shelf (size, count boards), glass_case (size). size is [depth, width, height]. front is the picture of \
        a door or a screen. faces gives one side its own material, fit shows the whole picture. Slanted bars are exact: \
        no need to rotate anything afterwards.",
        {
            "parts": {
                "type": "array", "minItems": 1, "maxItems": MAX_OBJECT_PARTS,
                "items": object(json!({
                    "kind": choice("Kind of part.", &KINDS),
                    "at": vec3("Moves the part inside the object."), "yaw": number("Turns it (default 0).", -360.0, 360.0),
                    "min": vec3("Corner of a box."), "max": vec3("Other corner."),
                    "from": vec3("One end."), "to": vec3("Other end."),
                    "points": json!({ "type": "array", "maxItems": 256, "description": "Points." }),
                    "size": json!({ "type": "array", "description": "[width, height] of a beam, [depth, width, height] of furniture." }),
                    "roll": number("Turns a beam around its length.", -360.0, 360.0),
                    "radius": number("Radius (default 4).", 0.25, 4096.0), "radius_end": number("At the other end (default: the same), 0 for a point.", 0.0, 4096.0),
                    "sides": integer("Sides of a cylinder (default 12).", 3, 64),
                    "height": number("Height of a railing.", 4.0, 512.0), "spacing": number("Longest distance between posts.", 4.0, 4096.0),
                    "bar": number("Thickness of the main bars.", 0.25, 256.0), "rails": integer("Rails, the hand rail included.", 1, 16),
                    "toe": number("Height of the board at the floor, 0 for none.", 0.0, 64.0),
                    "width": number("Width of a lattice (default 64).", 1.0, 4096.0), "width_end": number("At the other end (default: the same).", 1.0, 4096.0),
                    "brace": number("Thickness of the braces.", 0.25, 128.0), "bays": integer("Panels along a lattice (default: square ones).", 1, 64),
                    "crossed": boolean("Two braces per panel (default false)."),
                    "count": integer("Screens, doors or boards.", 0, 64),
                    "material": string("Material (default: that of the object)."), "accent": string("Thin lines and boards at the floor."),
                    "dark": string("Feet, frames and handles."), "glass": string("Glass."), "front": string("Picture of a door or a screen."),
                    "faces": json!({ "type": "object", "description": "Materials by side: front, back, left, right, top, bottom, each a name or {material, fit}." }),
                }), &["kind"]),
                "description": "The parts.",
            },
            "at": vec3("Where the object stands (default [0, 0, 0])."),
            "yaw": number("Where its front looks (default 0, +x).", -360.0, 360.0),
            "copies": {
                "type": "array", "maxItems": MAX_COPIES,
                "items": object(json!({ "at": vec3("Place."), "yaw": number("Where its front looks.", -360.0, 360.0) }), &["at"]),
                "description": "Places of several copies (instead of at and yaw).",
            },
            "material": string("Main material (default: the current material)."),
            "accent": string("Accent material (default: the main one)."),
            "dark": string("Dark material (default: the main one)."),
            "glass": string("Glass (default: the main one)."),
            "texture_scale": number("Texture scale (default 0.25).", 0.01, 16.0),
            "entity_class": string("Brush entity to make (default func_detail; func_brush for glass and what moves)."),
            "keyvalues": keyvalues("Its keyvalues."),
            "dry_run": boolean("Only give the sizes and the number of brushes."),
        }, ["parts"];
}

fn rgb(text: &str) -> R<Rgb> {
    let t = text.trim();
    let wrong = || format!("\"{text}\" is not a color: use \"158 160 160\" or \"#9ea0a0\"");
    if let Some(h) = t.strip_prefix('#') {
        let n = u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6).ok_or_else(wrong)?;
        return Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8]);
    }
    let parts: Vec<u8> = t.split([' ', ',']).filter(|p| !p.is_empty()).map_while(|p| p.parse().ok()).collect();
    if t.split([' ', ',']).filter(|p| !p.is_empty()).count() != 3 {
        return Err(wrong());
    }
    parts.try_into().map_err(|_| wrong())
}

pub(super) fn opt_rgb(a: &Args<'_>, key: &str) -> R<Option<Rgb>> {
    a.opt_str(key, 32)?.map(|c| rgb(c).map_err(|e| format!("{key}: {e}"))).transpose()
}

/// The folder that gets the textures: the one asked for, else the first one in use.
fn folder(state: &AppState, a: &Args<'_>) -> R<usize> {
    if let Some(i) = a.opt_u64("folder", 0, 255)? {
        return Ok(i as usize);
    }
    state.settings.game.custom_texture_dirs.iter().position(|d| d.enabled).ok_or_else(|| {
        "no custom texture folder: the user adds one in Options, Game content (a folder named materials)".to_owned()
    })
}

fn stem(a: &Args<'_>) -> R<String> {
    let name = hp_shader::sanitize_stem(a.str("name", 64)?);
    if name.is_empty() { Err("name must contain letters or digits".to_owned()) } else { Ok(name) }
}

/// A picture that is already in memory.
struct Picture(RgbaImage);

impl ImageLoader for Picture {
    fn load(&self, _: &str, max_dim: u32) -> Result<RgbaImage, String> {
        Ok(hp_shader::downscale_to_fit(self.0.clone(), max_dim))
    }
}

fn create_surface(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let kind = a.opt_enum("kind", SURFACE_IDS)?.ok_or("kind is required")?;
    let info = hp_shader::surface_info(&kind).ok_or("unknown kind")?;
    let mut spec = info.spec();
    if let Some(c) = opt_rgb(a, "color")? {
        spec.color = c;
    }
    for (slot, key) in spec.plates.iter_mut().zip(["columns", "rows"]) {
        if let Some(n) = a.opt_u64(key, 1, 64)? {
            if *slot == 0 {
                return Err(format!("{key}: {kind} has no plates"));
            }
            *slot = n as u32;
        }
    }
    spec.staggered = a.opt_bool("staggered")?.unwrap_or(false);
    spec.seed = a.opt_u64("seed", 0, 9999)?.unwrap_or(1) as u32;
    let size = (a.opt_u64("size", 64, 2048)?.unwrap_or(1024) as u32).next_power_of_two();
    let reflection = a.opt_f64("reflection", 0.0, 1.0)?.unwrap_or(f64::from(info.reflection));
    let (name, index) = (stem(a)?, folder(state, a)?);
    let (dest, prefix, surface_prop) = bake_target(state, a, index)?;
    let mut graph = hp_shader::surface(&kind, &spec).ok_or("the surface could not be made")?;
    (graph.settings.width, graph.settings.height) = (size, size);
    let mut params = Vec::new();
    if reflection > 0.0 {
        let tint = format!("[{reflection:.3} {reflection:.3} {reflection:.3}]");
        for (k, v) in [("$envmap", "env_cubemap"), ("$envmaptint", tint.as_str()), ("$envmapcontrast", "0.5")] {
            params.push((k.to_owned(), v.to_owned()));
        }
    }
    let opts = BakeOptions {
        dest_dir: dest.clone(),
        prefix,
        stem: name.clone(),
        surface_prop: surface_prop.or_else(|| Some(info.surface_prop.to_owned())),
        unlit: false,
        params,
        overwrite: a.opt_bool("overwrite")?.unwrap_or(false),
        width: size,
        height: size,
    };
    let covers = f64::from(size) * 0.25;
    Ok(Worker::spawn_then("create_surface", move || {
        let fail = |e: String| (ToolResult::error(format!("create_surface: {e}")), None);
        let none = Picture(RgbaImage { width: 1, height: 1, pixels: vec![255; 4] });
        let report = match hp_shader::bake(&graph, &none, &ImageCache::new(), &opts) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        let file = dest.join(format!("{name}.{}", hp_shader::EXTENSION));
        if let Err(e) = hp_shader::save_file(&file, &graph) {
            return fail(e);
        }
        let Some((material, _)) = report.material else { return fail("no material was written".to_owned()) };
        let mut out = json!({
            "material": material,
            "textures": report.files.iter().map(|f| f.texture.clone()).collect::<Vec<_>>(),
            "covers": covers,
            "graph_file": file.display().to_string(),
        });
        if spec.plates[0] > 0 {
            out["plate"] = json!([covers / f64::from(spec.plates[0]), covers / f64::from(spec.plates[1])]);
        }
        (ToolResult::json(out), Some(mounted(Some(material))))
    }))
}

/// Makes the new files known; the material becomes the current one.
fn mounted(material: Option<String>) -> ApplyFn {
    Box::new(move |state: &mut AppState| {
        if let Some(m) = &material {
            state.use_material(m);
        }
        state.assets.remount(&state.settings);
        None
    })
}

fn sign_lines(a: &Args<'_>, color: Rgb, height: f64) -> R<Vec<Line>> {
    let mut out = Vec::new();
    match (a.opt_str("text", 1024)?, a.get("lines")) {
        (Some(_), Some(_)) => return Err("give text or lines, not both".to_owned()),
        (Some(t), None) => {
            let texts: Vec<&str> = t.lines().map(str::trim).filter(|l| !l.is_empty()).take(12).collect();
            let rest = texts.len().saturating_sub(1) as f64;
            let first = (height * 0.62 / (1.0 + rest * 1.05)).max(0.5);
            out.extend(texts.iter().enumerate().map(|(i, t)| Line {
                text: (*t).to_owned(),
                size: if i == 0 { first } else { first * 0.6 },
                color,
                bold: i == 0,
            }));
        }
        (None, Some(Value::Array(l))) => {
            for (i, v) in l.iter().enumerate() {
                let at = |e: String| format!("lines[{i}]: {e}");
                let l2 = args(v, &["text", "size", "color", "bold"]).map_err(at)?;
                out.push(Line {
                    text: l2.str("text", 256).map_err(at)?.to_owned(),
                    size: l2.opt_f64("size", 0.5, 512.0).map_err(at)?.unwrap_or(height * 0.5 / l.len() as f64),
                    color: opt_rgb(&l2, "color").map_err(at)?.unwrap_or(color),
                    bold: l2.opt_bool("bold").map_err(at)?.unwrap_or(i == 0),
                });
            }
        }
        (None, Some(_)) => return Err("lines must be a list".to_owned()),
        (None, None) => {}
    }
    Ok(out)
}

fn create_sign(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let style = a.opt_enum("style", &STYLES)?.unwrap_or_else(|| "plain".to_owned());
    let (back, front): (Rgb, Rgb) = match style.as_str() {
        "dark" => ([30, 34, 40], [236, 240, 244]),
        "info" => ([22, 74, 140], [244, 247, 250]),
        "warning" => ([236, 180, 24], [24, 25, 28]),
        "danger" => ([176, 26, 30], [250, 246, 244]),
        "exit" => ([18, 112, 66], [244, 250, 246]),
        "screen" => ([10, 20, 30], [120, 215, 250]),
        _ => ([232, 235, 236], [34, 38, 44]),
    };
    let color = opt_rgb(a, "color")?.unwrap_or(front);
    let size = [a.opt_f64("width", 4.0, 2048.0)?.unwrap_or(96.0), a.opt_f64("height", 4.0, 2048.0)?.unwrap_or(24.0)];
    let band = match a.opt_enum("band", &BANDS)? {
        Some(b) => Some(Band {
            side: BANDS.iter().position(|x| *x == b).unwrap_or(0),
            size: size[0].min(size[1]) * 0.2,
            color: opt_rgb(a, "band_color")?.unwrap_or([232, 176, 18]),
            striped: a.opt_bool("band_striped")?.unwrap_or(false),
        }),
        None if a.get("band_color").is_some() || a.get("band_striped").is_some() => {
            return Err("band is needed: the side of the band".to_owned());
        }
        None => None,
    };
    let symbol = a.opt_enum("symbol", &SYMBOLS)?.unwrap_or_else(|| "none".to_owned());
    let sign = Sign {
        size,
        background: opt_rgb(a, "background")?.unwrap_or(back),
        border: a.opt_f64("border", 0.0, 32.0)?.filter(|b| *b > 0.0).map(|b| (b, color)),
        band,
        symbol: SYMBOLS.iter().find(|s| **s == symbol).copied().unwrap_or("none"),
        symbol_color: color,
        lines: sign_lines(a, color, size[1])?,
        align: match a.opt_enum("align", &["left", "center", "right"])?.as_deref() {
            Some("left") => -1,
            Some("right") => 1,
            _ => 0,
        },
    };
    if sign.lines.is_empty() && sign.symbol == "none" {
        return Err("a sign needs text, lines or a symbol".to_owned());
    }
    let (at, yaw) = (a.opt_vec3("at")?, a.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0));
    let depth = a.opt_f64("depth", 0.25, 64.0)?.unwrap_or(1.0);
    let edge = material_name(a.opt_str("edge", MAX_NAME)?.unwrap_or("tools/toolsblack"))?;
    let (name, index) = (stem(a)?, folder(state, a)?);
    let (dest, prefix, _) = bake_target(state, a, index)?;
    // Eight pixels per unit, at most 1024 in all.
    let px = (1024.0 / size[0].max(size[1])).min(8.0);
    let (picture, shrink) = draw(&sign, px);
    let [w, h] = [picture.width, picture.height].map(|v| v.next_power_of_two().clamp(16, 1024));
    let mut graph: Graph = hp_shader::preset("blank", "sign").ok_or("the sign could not be written")?;
    (graph.settings.width, graph.settings.height) = (w, h);
    let opts = BakeOptions {
        dest_dir: dest,
        prefix,
        stem: name,
        surface_prop: Some("metal".to_owned()),
        unlit: style == "screen",
        params: Vec::new(),
        overwrite: a.opt_bool("overwrite")?.unwrap_or(false),
        width: w,
        height: h,
    };
    let report = hp_shader::bake(&graph, &Picture(picture), &ImageCache::new(), &opts)?;
    let (material, _) = report.material.ok_or("no material was written")?;
    let mut out = json!({ "material": material, "pixels": [w, h] });
    // Text without sizes simply fits; sizes that were asked for and not kept are worth a word.
    if shrink < 0.999 && a.get("lines").is_some() {
        out["text_scale"] = json!((shrink * 100.0).round() / 100.0);
        out["note"] =
            json!("The text was too large for the board and shrank: make the board larger or the text shorter.");
    }
    if let Some(at) = at {
        let half = DVec2::new(size[0], size[1]) / 2.0;
        let board = Part::block(DVec3::new(0.0, -half.x, -half.y), DVec3::new(depth, half.x, half.y), &edge).skin(
            DVec3::X,
            &material,
            true,
        );
        let (ids, bounds) =
            place(state, "create_sign", &[board], &[(at, yaw)], 0.25, ("func_detail", &[]), &|_| Some((w, h)))?;
        out["entity_id"] = json!(ids[0]);
        out["bounds"] = bounds_json(bounds.first().copied());
    }
    mounted(None)(state);
    Ok(ToolResult::json(out))
}

/// The size in pixels of a material whose whole picture goes on a face.
pub(super) type Sizes<'a> = &'a dyn Fn(&str) -> Option<(u32, u32)>;

/// The brushes of some parts at their place, and what they fill. `next` gives the ids of their sides.
pub(super) fn brushes(
    state: &AppState,
    parts: &[Part],
    (at, yaw): (DVec3, f64),
    scale: f64,
    size: Sizes<'_>,
    next: &mut u32,
) -> R<(Vec<Vec<Side>>, Aabb)> {
    let lightmap = match state.settings.edit.default_lightmap_scale {
        l if l > 0 => l,
        _ => 16,
    };
    let mut solids: Vec<Vec<Side>> = Vec::with_capacity(parts.len());
    let mut all = Aabb::EMPTY;
    for p in parts {
        let p = p.placed(at, yaw);
        let mut id = || {
            let id = *next;
            *next = next.saturating_add(1);
            id
        };
        let (mut sides, fitted) = p.sides(yaw, scale, lightmap, &mut id).map_err(|e| e.to_string())?;
        let geom = build_solid(&sides);
        for i in fitted {
            if let (Some(f), Some((w, h))) = (geom.face_for_side(i), size(&sides[i].material)) {
                fit_texture(&mut sides[i], &f.vertices, w, h, 1.0, 1.0);
            }
        }
        all = geom.vertices().fold(all, |b, v| Aabb::from_points([b.min.min(v), b.max.max(v)]));
        solids.push(sides);
    }
    Ok((solids, all))
}

/// Makes one entity per place, selected, in one undo step.
fn place(
    state: &mut AppState,
    tool: &str,
    parts: &[Part],
    places: &[(DVec3, f64)],
    scale: f64,
    (class, keyvalues): (&str, &[(String, String)]),
    size: Sizes<'_>,
) -> R<(Vec<u32>, Vec<Aabb>)> {
    let mut next = state.doc.peek_next_side_id();
    let built = places.iter().map(|p| brushes(state, parts, *p, scale, size, &mut next)).collect::<R<Vec<_>>>()?;
    let (objects, bounds): (Vec<_>, Vec<_>) = built.into_iter().unzip();
    let ids = edit(state, tool, |doc| {
        let ids: Vec<u32> = objects
            .into_iter()
            .map(|solids| doc.create_brush_entity(class, keyvalues, solids))
            .collect::<Result<_, EditError>>()?;
        let objs: Vec<ObjRef> = ids.iter().map(|id| ObjRef::Entity(*id)).collect();
        doc.select(&objs, SelectOp::Replace);
        Ok::<_, EditError>(ids)
    })?;
    Ok((ids, bounds))
}

/// What is known of the materials of some parts: the size of the pictures shown whole, and a word on each that misses.
pub(super) fn known(state: &mut AppState, parts: &[&Part]) -> (HashMap<String, (u32, u32)>, Vec<String>) {
    let mut names: Vec<String> =
        parts.iter().flat_map(|p| p.skins.iter().map(|s| &s.material).chain([&p.material])).cloned().collect();
    names.sort_unstable();
    names.dedup();
    let mut notes: Vec<String> = names.iter().filter_map(|m| material_warning(state, m)).collect();
    let mut sizes = HashMap::new();
    for s in parts.iter().flat_map(|p| &p.skins).filter(|s| s.fit) {
        if sizes.contains_key(&s.material) {
            continue;
        }
        let info = state.assets.material_info_now(&s.material).filter(|i| i.width > 0 && i.height > 0);
        if info.is_none() {
            notes.push(format!("the size of {} is not known yet: use fit_texture on its faces later", s.material));
        }
        sizes.insert(s.material.clone(), info.map_or((512, 512), |i| (i.width, i.height)));
    }
    (sizes, notes)
}

/// The materials of an object: those asked for, over the current one.
pub(super) fn object_look(state: &AppState, a: &Args<'_>) -> R<Look> {
    let main = match a.opt_str("material", MAX_NAME)? {
        Some(m) => material_name(m)?,
        None => state.current_material.clone(),
    };
    look(a, &Look { accent: main.clone(), dark: main.clone(), glass: main.clone(), front: None, main })
}

/// A list of parts as build_object takes them.
pub(super) fn parts_list(a: &Args<'_>, key: &str, base: &Look) -> R<Vec<Part>> {
    let list = a.get(key).and_then(Value::as_array).filter(|l| !l.is_empty() && l.len() <= MAX_OBJECT_PARTS);
    let list = list.ok_or_else(|| format!("{key} must be a list of 1 to {MAX_OBJECT_PARTS} parts"))?;
    let mut all = Vec::new();
    for (i, v) in list.iter().enumerate() {
        all.extend(part(v, base).map_err(|e| format!("{key}[{i}]: {e}"))?);
    }
    Ok(all)
}

fn points(v: &Args<'_>, least: usize) -> R<Vec<DVec3>> {
    let list = v.get("points").and_then(Value::as_array).filter(|l| l.len() >= least && l.len() <= 256);
    let list = list.ok_or_else(|| format!("points must be a list of {least} to 256 points"))?;
    list.iter()
        .map(|p| {
            let one = json!({ "p": p });
            args(&one, &["p"])?.vec3("p")
        })
        .collect()
}

fn look(v: &Args<'_>, base: &Look) -> R<Look> {
    let get = |key: &str, or: &str| -> R<String> {
        v.opt_str(key, MAX_NAME)?.map_or_else(|| Ok(or.to_owned()), material_name)
    };
    let main = get("material", &base.main)?;
    // A part with its own main material does not take the main one of the object for the rest.
    let rest = |own: &str| if *own == base.main { main.clone() } else { own.to_owned() };
    Ok(Look {
        accent: get("accent", &rest(&base.accent))?,
        dark: get("dark", &rest(&base.dark))?,
        glass: get("glass", &rest(&base.glass))?,
        front: v.opt_str("front", MAX_NAME)?.map(material_name).transpose()?,
        main,
    })
}

fn part(v: &Value, base: &Look) -> R<Vec<Part>> {
    const COMMON: [&str; 9] = ["kind", "at", "yaw", "material", "accent", "dark", "glass", "front", "faces"];
    let kind = v.get("kind").and_then(Value::as_str).filter(|k| KINDS.contains(k));
    let kind = kind.ok_or_else(|| format!("kind must be one of {}", KINDS.join(", ")))?;
    let own: &[&str] = match kind {
        "box" => &["min", "max"],
        "beam" => &["from", "to", "size", "roll"],
        "cylinder" => &["from", "to", "radius", "radius_end", "sides"],
        "hull" => &["points"],
        "railing" => &["points", "height", "spacing", "bar", "rails", "toe"],
        "lattice" => &["from", "to", "width", "width_end", "bar", "brace", "bays", "crossed"],
        "table" | "glass_case" => &["size"],
        _ => &["size", "count"],
    };
    let keys: Vec<&str> = COMMON.iter().chain(own).copied().collect();
    let a = args(v, &keys).map_err(|e| format!("{kind}: {e}"))?;
    let l = look(&a, base)?;
    let size3 = |or: [f64; 3]| -> R<DVec3> {
        let s = a.opt_vec3("size")?.unwrap_or(DVec3::from_array(or));
        if s.min_element() <= 0.0 { Err("size is [depth, width, height], all above 0".to_owned()) } else { Ok(s) }
    };
    let count = |or: u64| a.opt_u64("count", 0, 64).map(|n| n.unwrap_or(or) as u32);
    let bad = |e: hp_geom::GeomError| e.to_string();
    let mut out = match kind {
        "box" => {
            let (p, q) = (a.vec3("min")?, a.vec3("max")?);
            if (q - p).abs().min_element() < 0.25 {
                return Err("the box is thinner than 0.25 units".to_owned());
            }
            vec![Part::block(p, q, &l.main)]
        }
        "beam" => {
            let s = opt_vec2(&a, "size", 0.25, 8192.0)?.unwrap_or(DVec2::splat(4.0));
            let roll = a.opt_f64("roll", -360.0, 360.0)?.unwrap_or(0.0);
            vec![parts::beam(a.vec3("from")?, a.vec3("to")?, s.x, s.y, roll, &l.main).map_err(bad)?]
        }
        "cylinder" => {
            let r = a.opt_f64("radius", 0.25, 4096.0)?.unwrap_or(4.0);
            let end = a.opt_f64("radius_end", 0.0, 4096.0)?.unwrap_or(r);
            let sides = a.opt_u64("sides", 3, 64)?.unwrap_or(12) as u32;
            vec![parts::cylinder(a.vec3("from")?, a.vec3("to")?, [r, end], sides, &l.main).map_err(bad)?]
        }
        "hull" => vec![Part::new(points(&a, 4)?, &l.main)],
        "railing" => {
            let r = Railing {
                height: a.opt_f64("height", 4.0, 512.0)?.unwrap_or(40.0),
                spacing: a.opt_f64("spacing", 4.0, 4096.0)?.unwrap_or(64.0),
                bar: a.opt_f64("bar", 0.25, 256.0)?.unwrap_or(2.0),
                rails: a.opt_u64("rails", 1, 16)?.unwrap_or(2) as u32,
                toe: a.opt_f64("toe", 0.0, 64.0)?.unwrap_or(4.0),
                material: l.main.clone(),
                toe_material: l.accent.clone(),
            };
            parts::railing(&points(&a, 2)?, &r).map_err(bad)?
        }
        "lattice" => {
            let (from, to) = (a.vec3("from")?, a.vec3("to")?);
            let w = a.opt_f64("width", 1.0, 4096.0)?.unwrap_or(64.0);
            let end = a.opt_f64("width_end", 1.0, 4096.0)?.unwrap_or(w);
            let square = (from.distance(to) / ((w + end) / 2.0)).round().clamp(1.0, 64.0) as u64;
            let lattice = Lattice {
                widths: [w, end],
                bar: a.opt_f64("bar", 0.25, 256.0)?.unwrap_or(6.0),
                brace: a.opt_f64("brace", 0.25, 128.0)?.unwrap_or(3.0),
                bays: a.opt_u64("bays", 1, 64)?.unwrap_or(square) as u32,
                crossed: a.opt_bool("crossed")?.unwrap_or(false),
                material: l.main.clone(),
            };
            parts::lattice(from, to, &lattice).map_err(bad)?
        }
        "desk" => parts::desk(size3([30.0, 72.0, 32.0])?, count(1)?, &l).map_err(bad)?,
        "cabinet" => parts::cabinet(size3([20.0, 64.0, 80.0])?, count(4)?, &l).map_err(bad)?,
        "shelf" => parts::shelf(size3([16.0, 64.0, 80.0])?, count(5)?, &l).map_err(bad)?,
        "glass_case" => parts::glass_case(size3([48.0, 48.0, 72.0])?, &l).map_err(bad)?,
        _ => parts::table(size3([30.0, 72.0, 32.0])?, &l).map_err(bad)?,
    };
    if let Some(f) = a.get("faces") {
        let f = f.as_object().ok_or("faces must be an object")?;
        skins(f, &mut out)?;
    }
    let (at, yaw) = (a.opt_vec3("at")?.unwrap_or(DVec3::ZERO), a.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0));
    Ok(out.iter().map(|p| p.placed(at, yaw)).collect())
}

fn skins(faces: &Map<String, Value>, parts: &mut [Part]) -> R<()> {
    for (side, v) in faces {
        let way = WAYS
            .iter()
            .find(|w| w.0 == side)
            .ok_or_else(|| format!("faces: no side \"{side}\" (front, back, left, right, top, bottom)"))?;
        let (material, fit) = match v {
            Value::String(m) => (material_name(m)?, false),
            _ => {
                let o = args(v, &["material", "fit"]).map_err(|e| format!("faces.{side}: {e}"))?;
                (material_name(o.str("material", MAX_NAME)?)?, o.opt_bool("fit")?.unwrap_or(false))
            }
        };
        for p in parts.iter_mut() {
            *p = p.clone().skin(way.1, &material, fit);
        }
    }
    Ok(())
}

fn build_object(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let base = object_look(state, a)?;
    let all = parts_list(a, "parts", &base)?;
    let places = match a.get("copies") {
        Some(_) if a.get("at").is_some() || a.get("yaw").is_some() => {
            return Err("give copies, or at and yaw".to_owned());
        }
        Some(Value::Array(l)) if !l.is_empty() && l.len() <= MAX_COPIES => l
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let c = args(v, &["at", "yaw"]).map_err(|e| format!("copies[{i}]: {e}"))?;
                Ok((c.vec3("at")?, c.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0)))
            })
            .collect::<R<Vec<_>>>()?,
        Some(_) => return Err(format!("copies must be a list of 1 to {MAX_COPIES} places")),
        None => vec![(a.opt_vec3("at")?.unwrap_or(DVec3::ZERO), a.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0))],
    };
    if all.len() * places.len() > MAX_PARTS {
        return Err(format!("{} brushes, at most {MAX_PARTS}: fewer copies or parts", all.len() * places.len()));
    }
    let class = a.opt_str("entity_class", MAX_NAME)?.unwrap_or("func_detail").trim().to_owned();
    check_class(&class)?;
    let keyvalues = a.keyvalues("keyvalues")?;
    let scale = a.opt_f64("texture_scale", 0.01, 16.0)?.unwrap_or(0.25);
    let (sizes, notes) = known(state, &all.iter().collect::<Vec<_>>());
    let extent =
        all.iter().flat_map(|p| &p.points).fold(Aabb::EMPTY, |b, p| Aabb::from_points([b.min.min(*p), b.max.max(*p)]));
    let mut out = json!({ "brushes_each": all.len(), "size": super::tools::v3(extent.size()) });
    if a.opt_bool("dry_run")?.unwrap_or(false) {
        out["dry_run"] = json!(true);
    } else {
        let size = |m: &str| sizes.get(m).copied();
        let (ids, bounds) = place(state, "build_object", &all, &places, scale, (&class, &keyvalues), &size)?;
        out["objects"] =
            ids.iter().zip(&bounds).map(|(id, b)| json!({ "id": id, "bounds": bounds_json(Some(*b)) })).collect();
    }
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    Ok(ToolResult::json(out))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hp_app::settings::CustomDirSetting;

    use super::super::semantic_tests::{err, ok};
    use super::*;

    /// A state with a custom texture folder of its own.
    fn state_in(name: &str) -> (AppState, PathBuf) {
        let root = std::env::var_os("HP_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = root.join("hammerpro-mcp-make").join(name).join("materials");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let mut s = hp_app::testing::test_state();
        s.settings.game.custom_texture_dirs = vec![
            CustomDirSetting { path: dir.join("off"), enabled: false, ..Default::default() },
            CustomDirSetting { path: dir.clone(), prefix: String::new(), enabled: true, ..Default::default() },
        ];
        (s, dir)
    }

    fn side<'a>(s: &'a AppState, entity: u64, material: &str) -> Vec<&'a Side> {
        let solids = s.doc.scene().entity_solid_ids(entity as u32);
        solids
            .iter()
            .flat_map(|id| &s.doc.scene().solid(*id).unwrap().solid.sides)
            .filter(|f| f.material == material)
            .collect()
    }

    #[test]
    fn surface_ids_match_the_engine() {
        let engine: Vec<&str> = hp_shader::SURFACES.iter().map(|s| s.id).collect();
        assert_eq!(SURFACE_IDS, engine.as_slice());
    }

    #[test]
    fn a_surface_is_written_with_its_relief_and_its_reflections() {
        let (mut s, dir) = state_in("surface");
        let ask = json!({ "kind": "resin_floor", "name": "Floor A", "subfolder": "site", "color": "#405060", "size": 128, "columns": 2, "rows": 1 });
        let r = ok(&mut s, "create_surface", ask.clone());
        assert_eq!((r["material"].as_str(), r["covers"].as_f64()), (Some("site/floor_a"), Some(32.0)));
        assert_eq!(r["plate"], json!([16.0, 32.0]));
        for f in ["floor_a.vtf", "floor_a_normal.vtf", "floor_a.vmt", "floor_a.hpshader"] {
            assert!(dir.join("site").join(f).is_file(), "{f}");
        }
        let vmt = std::fs::read_to_string(dir.join("site/floor_a.vmt")).unwrap();
        let m = hp_vmt::parse(&vmt).unwrap();
        assert_eq!(m.surface_prop(), Some("tile"));
        assert!(vmt.contains("$envmaptint") && vmt.contains("$bumpmap"), "{vmt}");
        assert_eq!(s.current_material, "site/floor_a");
        assert!(err(&mut s, "create_surface", ask).contains("already exists"));
        let plain = json!({ "kind": "tread_plate", "name": "x", "columns": 3 });
        assert!(err(&mut s, "create_surface", plain).contains("no plates"));
        assert!(
            err(&mut s, "create_surface", json!({ "kind": "painted_metal", "name": "x", "color": "blue" }))
                .contains("not a color")
        );
        assert!(
            err(&mut s, "create_surface", json!({ "kind": "painted_metal", "name": "x", "folder": 0 }))
                .contains("disabled")
        );
        assert!(
            err(&mut s, "create_surface", json!({ "kind": "painted_metal", "name": "x", "subfolder": "../up" })).len()
                > 5
        );
        s.settings.game.custom_texture_dirs.clear();
        assert!(
            err(&mut s, "create_surface", json!({ "kind": "painted_metal", "name": "x" }))
                .contains("custom texture folder")
        );
    }

    #[test]
    fn a_sign_hangs_on_its_wall_and_reads_the_right_way() {
        let (mut s, dir) = state_in("sign");
        let r = ok(
            &mut s,
            "create_sign",
            json!({ "name": "s_lab", "text": "LABORATOIRE\nAccès réservé", "style": "info", "symbol": "arrow_right",
                "width": 128, "height": 32, "at": [100, 200, 90], "yaw": 180 }),
        );
        assert_eq!((r["material"].as_str(), &r["pixels"]), (Some("s_lab"), &json!([1024, 256])));
        assert!(dir.join("s_lab.vtf").is_file());
        assert_eq!(r["bounds"], json!({ "min": [99.0, 136.0, 74.0], "max": [100.0, 264.0, 106.0] }));
        let faces = side(&s, r["entity_id"].as_u64().unwrap(), "s_lab");
        let [f] = faces.as_slice() else { panic!("one face shows the picture") };
        // It looks at -x: the reader faces +x and has -y on the right.
        assert!(f.normal().x < -0.99 && f.uaxis.axis.y < -0.99 && f.vaxis.axis.z < -0.99, "{f:?}");
        assert!((f.uaxis.scale - 0.125).abs() < 1e-9 && (f.vaxis.scale - 0.125).abs() < 1e-9, "{f:?}");
        assert_eq!(s.doc.undo_label(), Some("MCP: create_sign"));

        let before = s.doc.stats().solids;
        let long = json!({ "name": "s2", "style": "screen", "lines": [{ "text": "A text that is far too long", "size": 20 }] });
        let r = ok(&mut s, "create_sign", long);
        assert!(r["text_scale"].as_f64().unwrap() < 0.9 && r.get("entity_id").is_none(), "{r}");
        assert_eq!(s.doc.stats().solids, before, "no board without a place");
        assert!(std::fs::read_to_string(dir.join("s2.vmt")).unwrap().to_ascii_lowercase().contains("unlitgeneric"));
        assert!(err(&mut s, "create_sign", json!({ "name": "s3" })).contains("needs text"));
        assert!(
            err(&mut s, "create_sign", json!({ "name": "s3", "text": "A", "band_striped": true }))
                .contains("band is needed")
        );
    }

    #[test]
    fn an_object_is_built_and_copied_in_one_step() {
        let mut s = hp_app::testing::test_state();
        let before = (s.doc.history_len().0, s.doc.stats().solids);
        let parts = json!([
            { "kind": "desk", "size": [30, 96, 32], "count": 2, "front": "custom/screen" },
            { "kind": "railing", "points": [[60, -48, 0], [60, 48, 0]], "material": "custom/orange" },
            { "kind": "beam", "from": [0, 0, 40], "to": [60, 0, 100], "size": [4, 6] },
            { "kind": "box", "min": [0, 0, 100], "max": [8, 8, 104], "faces": { "front": { "material": "custom/plate", "fit": true }, "top": "custom/top" } },
        ]);
        let ask = json!({ "parts": parts, "material": "custom/white", "dark": "custom/dark",
            "copies": [{ "at": [0, 0, 0] }, { "at": [500, 0, 16], "yaw": 90 }] });
        let mut dry = ask.clone();
        dry["dry_run"] = json!(true);
        let d = ok(&mut s, "build_object", dry);
        assert_eq!(s.doc.history_len().0, before.0);
        let r = ok(&mut s, "build_object", ask.clone());
        assert_eq!((s.doc.history_len().0, s.doc.undo_label()), (before.0 + 1, Some("MCP: build_object")));
        let each = r["brushes_each"].as_u64().unwrap() as usize;
        assert_eq!((d["brushes_each"].as_u64().unwrap() as usize, &d["size"]), (each, &r["size"]));
        assert_eq!(s.doc.stats().solids, before.1 + each * 2);
        let objects = r["objects"].as_array().unwrap();
        // Turned by 90 degrees, the front of the second one looks at +y.
        let second = objects[1]["id"].as_u64().unwrap();
        let screens = side(&s, second, "custom/screen");
        assert!(screens.len() == 2 && screens.iter().all(|f| f.normal().y > 0.99), "{screens:?}");
        assert_eq!(side(&s, second, "custom/top").len(), 1);
        assert!(!side(&s, second, "custom/orange").is_empty() && !side(&s, second, "custom/dark").is_empty());
        let b = &objects[1]["bounds"];
        assert_eq!(b["min"][2], json!(16.0), "stands on its floor: {b}");

        let one = |p: Value| json!({ "parts": [p] });
        assert!(err(&mut s, "build_object", one(json!({ "kind": "chair" }))).contains("kind must be one of"));
        assert!(
            err(&mut s, "build_object", one(json!({ "kind": "box", "min": [0, 0, 0], "max": [1, 1, 1], "radius": 4 })))
                .contains("parts[0]: box")
        );
        assert!(
            err(&mut s, "build_object", one(json!({ "kind": "beam", "from": [0, 0, 0], "to": [0, 0, 0] })))
                .contains("same place")
        );
        assert!(
            err(&mut s, "build_object", one(json!({ "kind": "hull", "points": [[0, 0, 0]] }))).contains("4 to 256")
        );
        let mut both = ask;
        both["at"] = json!([0, 0, 0]);
        assert!(err(&mut s, "build_object", both).contains("copies, or at"));
        ok(&mut s, "undo", json!({}));
        assert_eq!(s.doc.stats().solids, before.1);
    }
}
