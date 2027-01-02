use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DVec2, DVec3};
use hp_app::AppState;
use hp_app::state::ThumbState;
use hp_app::view::{Camera3d, ViewKind};
use hp_editor::optimize::SolidIndex;
use hp_editor::{ObjRef, SolidNode};
use hp_geom::Aabb;
use hp_mcp::protocol::ToolResult;
use hp_shape::{Image, contact_sheet, mark_yaw};
use serde_json::{Value, json};

use super::automation::UiOp;
use super::semantic::*;
use super::spots;
use super::tools::{Args, MAX_NAME, Outcome, R, Worker, args, asset_matches, encode_picture, render_image, v3};

const MAX_VIEWS: usize = 12;
const MAX_ASSETS: usize = 40;
const LABEL: u32 = 14;
const LOADING: &str = ", some textures or models are still loading: look again in a moment";

domain! { "seeing";
    look_around: Read, "Look around",
        "One picture with numbered views of the map, as the game shows it. Without arguments: the plan from above \
        and views from places a player can stand. points: your own places (the best direction is found), views: exact \
        cameras, region: one room. in_brush in the answer: the camera is inside a wall. set_render_mode chooses \
        textured, lit, or baked (the real light after bake_lighting).",
        {
            "count": integer("Automatic views (default 4).", 1, MAX_VIEWS as i64),
            "region": region(""),
            "points": { "type": "array", "items": vec3("Eye."), "maxItems": MAX_VIEWS },
            "views": {
                "type": "array", "maxItems": MAX_VIEWS,
                "items": object(json!({ "position": vec3("Eye."), "look_at": vec3("Middle of the view, else yaw and pitch."), "yaw": number("Degrees, 0 is +X, 90 is +Y.", -360.0, 360.0), "pitch": number("Degrees, up is positive.", -90.0, 90.0) }), &["position"]),
            },
            "plan": boolean("Add the plan (default: only with automatic views)."),
            "width": integer("Width of the picture (default 1024).", 256, 2048),
            "columns": integer("Views per row (default 2).", 1, 6),
        }, [];
    what_is_at: Read, "What a picture shows at a point",
        "Which object, face, material or model a point of a picture shows, with its exact position: to correct what \
        you see without searching for it. Give the camera of the view as look_around lists it; without position it \
        is the 3D view of the window, as screenshot_view shows it.",
        {
            "points": { "type": "array", "items": vec2("Point as fractions of the view: 0 0 is top left, 1 1 bottom right."), "minItems": 1, "maxItems": 32, "description": "Points of the picture, inside one view." },
            "position": vec3("Eye of the view."), "look_at": vec3("Point in the middle of the view, instead of yaw and pitch."),
            "yaw": number("Degrees.", -360.0, 360.0), "pitch": number("Degrees, up is positive.", -90.0, 90.0),
            "aspect": number("Width divided by height of the view (default 1.6 with position, else 16/9).", 0.2, 5.0),
        }, ["points"];
    browse_assets: Read, "Look at materials or models",
        "One picture with many numbered materials or models, to see them before choosing instead of guessing from the \
        name: pictures of the textures, or 3D pictures of the models with their size and the side of their front in the \
        answer. query keeps the \
        names that hold every word (or a pattern with * and ?), names shows exactly these.",
        {
            "kind": choice("", &["materials", "models"]),
            "query": string("Words of the name, like \"concrete floor\", or a pattern."),
            "names": strings("Exact names instead of a query.", MAX_ASSETS),
            "offset": offset(),
            "limit": integer("How many (default 20).", 1, MAX_ASSETS as i64),
        }, ["kind"];
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shot {
    kind: ViewKind,
    camera: Camera3d,
    plan: Option<(DVec2, f64)>,
    caption: String,
    json: Value,
}

/// The yaw and the pitch a camera is given, or those toward its look_at.
fn direction(c: &Args<'_>, from: DVec3) -> R<(f64, f64)> {
    Ok(match c.opt_vec3("look_at")? {
        Some(at) if at.distance(from) > 0.1 => {
            let d = (at - from).normalize();
            (d.y.atan2(d.x).to_degrees(), d.z.asin().to_degrees())
        }
        _ => (c.opt_f64("yaw", -360.0, 360.0)?.unwrap_or(0.0), c.opt_f64("pitch", -90.0, 90.0)?.unwrap_or(0.0)),
    })
}

fn shot(position: DVec3, yaw: f64, pitch: f64) -> Shot {
    // The camera is the one the answer gives, so that what_is_at finds the same points.
    let (pos, yaw, pitch) = (position.round(), (yaw * 10.0).round() / 10.0, (pitch * 10.0).round() / 10.0);
    Shot {
        kind: ViewKind::Perspective,
        camera: Camera3d { pos, yaw_deg: yaw, pitch_deg: pitch, ..Default::default() },
        plan: None,
        caption: format!("{} YAW {yaw:.0}", hp_vmf::fmt_vec3(pos)),
        json: json!({ "position": v3(pos), "yaw": yaw, "pitch": pitch }),
    }
}

/// A brush the game does not draw: a trigger, a clip, a hint.
fn is_unseen(n: &SolidNode) -> bool {
    n.solid.sides.iter().all(|s| spots::unseen(&s.material))
}

fn what_is_at(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    use hp_ui_viewports::params::{RenderConfig, view_info};
    let own = a.opt_vec3("position")?;
    let mut cameras = state.cameras;
    if let Some(pos) = own {
        let camera = shot(pos, 0.0, 0.0).camera;
        let (yaw, pitch) = direction(a, camera.pos)?;
        cameras.cam3d = shot(pos, yaw, pitch).camera;
    } else if ["yaw", "pitch", "look_at"].iter().any(|k| a.get(k).is_some()) {
        return Err("yaw, pitch and look_at need position".to_owned());
    }
    let aspect = a.opt_f64("aspect", 0.2, 5.0)?.unwrap_or(if own.is_some() { 1.6 } else { 16.0 / 9.0 });
    let list = a.get("points").and_then(Value::as_array).filter(|l| (1..=32).contains(&l.len()));
    let mut points = Vec::new();
    for p in list.ok_or("points must be a list of 1 to 32 [x, y]")? {
        let at = |i: usize| p.get(i).and_then(Value::as_f64).filter(|v| (0.0..=1.0).contains(v));
        match (at(0), at(1), p.as_array().map(Vec::len)) {
            (Some(x), Some(y), Some(2)) => points.push(egui::pos2((x * aspect * 1000.0) as f32, (y * 1000.0) as f32)),
            _ => return Err("points must be [x, y] with fractions from 0 to 1".to_owned()),
        }
    }
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(aspect as f32 * 1000.0, 1000.0));
    let view = view_info(0, ViewKind::Perspective, rect, &cameras, &RenderConfig::from_state(state), 1.0);
    let mesh = super::tools_place::exact_ray(state);
    // look_around does not draw what only the editor shows: do not answer it either.
    let scene = state.doc.scene();
    let drawn = |o: ObjRef| match o {
        ObjRef::Solid(id) => scene.solid(id).is_some_and(|n| !is_unseen(n)),
        ObjRef::Entity(id) => {
            scene.entity(id).is_some_and(|n| super::place_world::model_of(state, &n.entity).is_some())
        }
    };
    let mut opts = hp_editor::PickOptions { entity_ray: Some(&mesh), ..Default::default() };
    if own.is_some() {
        opts.filter = Some(&drawn);
        opts.face_hidden = Some(&spots::unseen);
    }
    let bounds = super::tools_place::exact_bounds_fn(state, true);
    let seen: Vec<Value> = points
        .into_iter()
        .map(|p| {
            let (from, dir) = view.ray(p);
            let hit = state.doc.pick_ray(&hp_geom::Ray::new(from, dir), &opts, &bounds);
            super::tools_instances::hit_json(state, hit)
        })
        .collect();
    Ok(ToolResult::json(json!({ "points": seen })))
}

fn look_around(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let region = spots::region_arg(a)?;
    let width = a.opt_u64("width", 256, 2048)?.unwrap_or(1024) as u32;
    let columns = a.opt_u64("columns", 1, 6)?;
    let count = a.opt_u64("count", 1, MAX_VIEWS as u64)?.unwrap_or(4) as usize;
    let list = |key: &str| a.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let (points, views) = (list("points"), list("views"));
    if points.len() + views.len() > MAX_VIEWS {
        return Err(format!("at most {MAX_VIEWS} views at a time"));
    }
    let mut shots = Vec::new();
    for v in &views {
        let c = args(v, &["position", "look_at", "yaw", "pitch"]).map_err(|e| format!("views: {e}"))?;
        let from = c.vec3("position")?;
        let (yaw, pitch) = direction(&c, from)?;
        shots.push(shot(from, yaw, pitch));
    }
    for p in &points {
        let one = json!({ "p": p });
        let look = spots::best_look(state, args(&one, &["p"])?.vec3("p")?);
        shots.push(shot(look.from, look.yaw, -6.0));
    }
    let automatic = shots.is_empty();
    if !automatic {
        let brushes = SolidIndex::new(&state.doc, true);
        for s in &mut shots {
            if let Some(id) = brushes.contains(s.camera.pos) {
                s.json["in_brush"] = json!(id);
            }
        }
    }
    let found = if automatic { spots::walkable(state, region, 600) } else { Vec::new() };
    shots.extend(spots::spread(state, &found, count).into_iter().map(|l| shot(l.from, l.yaw, -6.0)));
    let plan = a.opt_bool("plan")?.unwrap_or(automatic);
    let pictures = (shots.len() + usize::from(plan)).max(1) as u32;
    let columns = columns.map_or(2, |c| c as u32).min(pictures);
    let cell = (width / columns - 2, (width / columns - 2) * 5 / 8);
    if plan {
        let b = region.or_else(|| {
            let all = found.iter().flat_map(|s| [s.floor - DVec3::splat(96.0), s.floor + DVec3::splat(96.0)]);
            let b = if found.is_empty() { state.doc.stats().bounds? } else { Aabb::from_points(all) };
            (!b.is_empty()).then_some(b)
        });
        if let Some(b) = b {
            let size = b.size();
            let zoom = (f64::from(cell.0) / size.x.max(64.0)).min(f64::from(cell.1) / size.y.max(64.0)) * 0.94;
            let center = (b.min + b.max) / 2.0;
            shots.insert(0, Shot {
                kind: ViewKind::Top,
                plan: Some((center.truncate(), zoom)),
                caption: "FROM ABOVE".to_owned(),
                json: json!({ "from_above": { "center": [center.x.round(), center.y.round()], "units_across": (f64::from(cell.0) / zoom).round() } }),
                camera: Camera3d::default(),
            });
        }
    }
    if shots.is_empty() {
        return Err("nothing to look at: no floor a player can stand on (give views)".to_owned());
    }
    picture(state, Picture::Sheet { shots, columns, cell })
}

/// A picture of the map, taken once its textures and models are loaded.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Picture {
    View { kind: ViewKind, w: u32, h: u32 },
    Sheet { shots: Vec<Shot>, columns: u32, cell: (u32, u32) },
}

pub(super) fn picture(state: &AppState, picture: Picture) -> R<Outcome> {
    if state.gfx.is_none() {
        return Err("the 3D renderer is not ready yet".to_owned());
    }
    Ok(Outcome::Ui(UiOp::Picture(picture)))
}

/// Asks for what the map shows now, so that `pending_work` counts it.
pub(super) fn request_content(state: &mut AppState) {
    let opts = state.scene_options();
    let AppState { assets, doc, gfx, .. } = state;
    if let Some(gfx) = gfx {
        assets.refresh_sky();
        assets.sync_scene(doc, gfx, &opts);
    }
}

/// Whether all that the map shows is loaded. Asked twice: the textures of the sky tell which others it needs.
pub(super) fn content_ready(state: &mut AppState) -> bool {
    (0..2).all(|_| {
        request_content(state);
        state.assets.pending_work() == 0
    })
}

fn shot_image(state: &mut AppState, s: &Shot, cell: (u32, u32)) -> R<(Image, String)> {
    let mut cameras = state.cameras;
    cameras.cam3d = s.camera;
    if let Some((center, zoom)) = s.plan {
        (cameras.top.center, cameras.top.zoom) = (center, zoom);
    }
    let (width, height, rgba) = render_image(state, s.kind, &cameras, cell.0, cell.1)?;
    Ok((Image { width, height, rgba }, s.caption.clone()))
}

pub(super) fn draw(state: &mut AppState, picture: Picture) -> R<ToolResult> {
    request_content(state);
    let loading = state.assets.pending_work() > 0;
    let (shots, columns, cell) = match picture {
        Picture::View { kind, w, h } => {
            let cameras = state.cameras;
            let (w, h, rgba) = render_image(state, kind, &cameras, w, h)?;
            let label = match kind {
                ViewKind::Top => "top",
                ViewKind::Front => "front",
                ViewKind::Side => "side",
                _ => "3d",
            };
            let mut text = format!("{label} view, {w}x{h} pixels, map {}", state.map_title());
            if loading {
                text.push_str(LOADING);
            }
            return Ok(ToolResult::picture(&encode_picture(w, h, rgba)?, text));
        }
        Picture::Sheet { shots, columns, cell } => (shots, columns, cell),
    };
    // The map alone, as in the game: no selection marks, no icons, no invisible brushes.
    let mut left_out = state.assets.editor_marks();
    let solids = state.doc.scene().solids().iter();
    // The picture of the sky takes the place of the sky brushes: lit and baked views open their sky faces, and the
    // other faces would show through.
    let render = &state.settings.render;
    let sky = render.sky_preview || (render.skybox_3d && state.runtime.render.sky_camera.is_some());
    let only_sky =
        |n: &SolidNode| n.solid.sides.iter().all(|s| spots::is_sky(&s.material) || spots::unseen(&s.material));
    left_out.extend(solids.filter(|(_, n)| is_unseen(n) || sky && only_sky(n)).map(|(id, _)| *id));
    let flags = state.gfx.as_mut().map(|g| g.renderer.hide_for_picture(&left_out));
    // The player view draws what the player sees from where they stand: these pictures look from elsewhere.
    state.assets.ignore_player_sight(state.runtime.lab.player.active);
    let cells = shots.iter().map(|s| shot_image(state, s, cell)).collect::<R<Vec<_>>>();
    if let (Some(gfx), Some(flags)) = (&mut state.gfx, flags) {
        gfx.renderer.restore_flags(flags);
    }
    state.assets.ignore_player_sight(false);
    let sheet = contact_sheet(&cells?, columns);
    let views: Vec<Value> = shots
        .into_iter()
        .enumerate()
        .map(|(i, mut s)| {
            s.json["view"] = json!(i + 1);
            s.json
        })
        .collect();
    let mut answer = json!({ "views": views });
    if loading {
        answer["note"] = json!(LOADING.trim_start_matches([',', ' ']));
    }
    Ok(ToolResult::picture(&encode_picture(sheet.width, sheet.height, sheet.rgba)?, answer.to_string()))
}

fn browse_assets(state: &mut AppState, a: &Args<'_>) -> R<Outcome> {
    let models = match a.opt_enum("kind", &["materials", "models"])?.as_deref() {
        Some("models") => true,
        Some(_) => false,
        None => return Err("kind is required".to_owned()),
    };
    let limit = a.opt_u64("limit", 1, MAX_ASSETS as u64)?.unwrap_or(20) as usize;
    let skip = a.opt_u64("offset", 0, u64::from(u32::MAX))?.unwrap_or(0) as usize;
    let asked = a.strings("names", MAX_ASSETS)?;
    let given = !asked.is_empty();
    let clean = |n: &str| n.trim().replace('\\', "/").to_ascii_lowercase();
    let (names, total) = if !given {
        let query = clean(a.opt_str("query", MAX_NAME)?.ok_or("give query or names")?);
        let list = if models { state.assets.models() } else { state.assets.materials() };
        let pieces = query.contains("gib") || query.contains("chunk") || query.contains("damage");
        let kept = |n: &&String| asset_matches(&query, n) && (pieces || !(models && is_piece(n)));
        let hits: Vec<&String> = list.iter().map(|e| &e.name).filter(kept).collect();
        (hits.iter().skip(skip).take(limit).map(|n| (*n).clone()).collect(), hits.len())
    } else {
        let names: Vec<String> = asked.iter().map(|n| clean(n)).collect();
        let n = names.len();
        (names, n)
    };
    if names.is_empty() {
        return Err(format!("nothing found among {total} names: try fewer words"));
    }
    let fs = state.assets.fs().cloned().ok_or("the game content is not loaded")?;
    if models {
        return Ok(Outcome::Ui(UiOp::Models { names, total }));
    }
    Ok(Worker::spawn("browse_assets", move || {
        let mut rows = Vec::new();
        let mut cells: Vec<(Image, String)> = Vec::new();
        for name in &names {
            let material = fs.material(name);
            let texture = material.as_ref().and_then(|m| m.base_texture());
            let loaded = texture.and_then(|t| fs.load_texture(&t, Some(160)).ok());
            // Water has no texture: its fog tells its colour.
            let fog = material
                .as_ref()
                .filter(|_| loaded.is_none())
                .and_then(|m| hp_vmt::parse_vec3(m.get("$fogcolor")?))
                .map(|c| c.map(|v| (v * 255.0).round() as u8));
            // A material whose texture is missing would be purple in the game: it is not a choice.
            if loaded.is_none() && fog.is_none() && !given {
                continue;
            }
            let (img, what) = match (loaded, fog) {
                (Some(t), _) => {
                    let size = format!("{}x{}", t.original_width, t.original_height);
                    (square(Image { width: t.width, height: t.height, rgba: t.rgba }, 160), size)
                }
                (None, Some(c)) => (flat(160, c), format!("water, color of its depth {} {} {}", c[0], c[1], c[2])),
                (None, None) if material.is_some() => (blank(160), "no picture".to_owned()),
                (None, None) => (blank(160), "NOT IN THE GAME".to_owned()),
            };
            rows.push(json!([cells.len() + 1, name, what]));
            cells.push((img, tail(name)));
        }
        if cells.is_empty() {
            return ToolResult::error("browse_assets: these materials have no texture in the game content");
        }
        sheet_result(&cells, &rows, &["texture"], None, total)
    }))
}

/// Broken pieces of a model, spawned by the game when it breaks: "_gib1", "_chunk01a", "_damage_02", "_p3b".
fn is_piece(name: &str) -> bool {
    let last = tail(name);
    let part = last.rsplit("_p").next().filter(|p| p.len() < last.len());
    let numbered = part.is_some_and(|p| {
        p.starts_with(|c: char| c.is_ascii_digit()) && p.trim_start_matches(|c: char| c.is_ascii_digit()).len() < 2
    });
    numbered || ["_gib", "chunk", "_damage_"].iter().any(|w| last.contains(w))
}

fn tail(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).trim_end_matches(".mdl").to_owned()
}

fn blank(side: u32) -> Image {
    flat(side, [70, 40, 40])
}

fn flat(side: u32, [r, g, b]: [u8; 3]) -> Image {
    Image { width: side, height: side, rgba: [r, g, b, 255].repeat((side * side) as usize) }
}

/// Fits a picture in a square of this side, keeping its shape.
fn square(img: Image, side: u32) -> Image {
    let scale = f64::from(side) / f64::from(img.width.max(img.height).max(1));
    let (w, h) = (
        ((f64::from(img.width) * scale).round() as u32).max(1),
        ((f64::from(img.height) * scale).round() as u32).max(1),
    );
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = ((y * img.height / h) * img.width + x * img.width / w) as usize * 4;
            rgba.extend_from_slice(img.rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 255]));
        }
    }
    Image { width: w, height: h, rgba }
}

/// What the pictures of models say about their front.
const ARROW: &str = "yaw of the model's own front at angles 0 0 0, when its mesh tells it. Else see the picture: what \
    looks at its lower right (the arrow) is 0, lower left -90, upper left 180, upper right 90. place_object turns the \
    front with look_yaw or facing, and takes your own value in front";

fn sheet_result(
    cells: &[(Image, String)],
    rows: &[Value],
    last: &[&str],
    note: Option<&str>,
    total: usize,
) -> ToolResult {
    let columns = match cells.len() {
        0..=4 => cells.len() as u32,
        5..=12 => 4,
        13..=20 => 5,
        _ => 8,
    };
    let sheet = contact_sheet(cells, columns);
    debug_assert!(sheet.height >= LABEL);
    match encode_picture(sheet.width, sheet.height, sheet.rgba) {
        Ok(png) => {
            let cols: Vec<&str> = ["n", "name"].iter().chain(last).copied().collect();
            let mut text = json!({ "shown": { "cols": cols, "rows": rows }, "total": total });
            if let Some(note) = note {
                text["front"] = json!(note);
            }
            ToolResult::picture(&png, text.to_string())
        }
        Err(e) => ToolResult::error(format!("browse_assets: {e}")),
    }
}

/// The sizes come from the meshes: reads them while the pictures are drawn, and tells when it is done.
pub(super) fn read_sizes(state: &AppState, names: &[String]) -> Arc<AtomicBool> {
    let done = Arc::new(AtomicBool::new(false));
    let (flag, list, fs) = (done.clone(), names.to_vec(), state.assets.fs().cloned());
    let started = std::thread::Builder::new().name("mcp-model-sizes".to_owned()).spawn(move || {
        for m in &list {
            let _ = super::place_world::shown_shape(fs.as_ref(), m);
        }
        flag.store(true, Ordering::Release);
    });
    if started.is_err() {
        done.store(true, Ordering::Release);
    }
    done
}

/// Asks for the pictures of the models; true once every one is there or known to be missing.
pub(super) fn models_ready(state: &mut AppState, ctx: &egui::Context, names: &[String], sizes: &AtomicBool) -> bool {
    let waiting = names.iter().filter(|n| matches!(state.assets.model_thumbnail(ctx, n), ThumbState::Loading)).count();
    waiting == 0 && sizes.load(Ordering::Acquire)
}

pub(super) fn models_sheet(state: &mut AppState, names: &[String], total: usize) -> ToolResult {
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let shape = super::place_world::shown_shape(state.assets.fs(), name).ok();
        let size = shape.as_deref().map(|s| s.render.bounds()).filter(|b| !b.is_empty()).map(|b| b.size().round());
        let front = shape.as_deref().and_then(hp_shape::front).map(|f| f.yaw);
        rows.push(json!([i + 1, name, size.map_or(json!("no model"), v3), front]));
        let img = match (&state.gfx, state.assets.model_thumbnail_pixels(name)) {
            (Some(gfx), Some(t)) => gfx.renderer.read_texture_rgba8(&t).ok(),
            _ => None,
        };
        let img = img.map_or_else(|| blank(160), |(width, height, rgba)| mark_yaw(Image { width, height, rgba }));
        let caption = size.map_or_else(|| tail(name), |s| format!("{} {}X{}X{}", tail(name), s.x, s.y, s.z));
        cells.push((img, caption));
    }
    sheet_result(&cells, &rows, &["size", "front"], Some(ARROW), total)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{call, err, ok};
    use super::*;

    #[test]
    fn places_to_stand_are_inside_the_rooms() {
        let mut s = hp_app::testing::test_state();
        let r = ok(
            &mut s,
            "build_layout",
            json!({
                "rooms": [
                    { "name": "a", "min": [4000, 0, 0], "max": [4512, 512, 128], "floor": "custom/f" },
                    { "name": "b", "min": [4528, 0, 64], "max": [4784, 512, 400], "floor": "custom/f", "ceiling": "sky" },
                    { "name": "low", "min": [4000, 600, 0], "max": [4256, 800, 60], "floor": "custom/f" },
                ],
                "openings": [{ "between": ["a", "b"], "kind": "full" }],
            }),
        );
        assert!(r["group_id"].is_u64());
        let region = Aabb::new(DVec3::new(3900., -100., -100.), DVec3::new(4900., 900., 500.));
        // A cornice nobody walks on, and a gallery along the wall in front of it.
        ok(&mut s, "create_brush", json!({ "min": [4528, 0, 200], "max": [4784, 20, 216], "material": "custom/f" }));
        ok(&mut s, "create_brush", json!({ "min": [4528, 448, 200], "max": [4784, 512, 216], "material": "custom/f" }));
        let mut spots = spots::walkable(&s, Some(region), 4000);
        let up: Vec<f64> = spots.iter().filter(|p| p.floor.z == 216.0).map(|p| p.floor.y).collect();
        assert!(!up.is_empty() && up.iter().all(|y| *y > 448.0), "{up:?}");
        spots.retain(|p| p.floor.z != 216.0 && (20.0..448.0).contains(&p.floor.y));
        assert!(spots.len() > 100, "{}", spots.len());
        for p in &spots {
            let (x, y) = (p.floor.x, p.floor.y);
            assert!((0.0..=512.0).contains(&y), "{:?} is in the low room or in a wall", p.floor);
            let (z, height, sky) = if x < 4512.0 { (0.0, 128.0, false) } else { (64.0, 336.0, true) };
            // The threshold between the rooms belongs to the higher floor.
            if !(4512.0..=4528.0).contains(&x) {
                assert_eq!((p.floor.z, p.height, p.sky), (z, height, sky), "{:?}", p.floor);
            }
        }
        // The ground of a raised terrain is its surface, under a ceiling too, and not the slab below it.
        for z in [-48, 0, 400] {
            let (min, max) = ([6000, 0, z], [6256, 256, z + 16]);
            ok(&mut s, "create_brush", json!({ "min": min, "max": max, "material": "custom/f" }));
        }
        let hill = Aabb::new(DVec3::new(6000., 0., -60.), DVec3::new(6256., 256., 399.));
        let low = |p: &Aabb| p.min.x == 6000.0 && p.min.z == 0.0;
        let (solid, node) = s.doc.scene().solids().iter().find(|(_, n)| low(&n.bounds)).unwrap();
        let side = node.geom.faces.iter().find(|f| f.plane.normal.z > 0.9).unwrap().side_index;
        let face = json!([{ "solid": solid, "side": side }]);
        ok(&mut s, "create_displacements", json!({ "faces": face }));
        let brush = json!({ "mode": "set", "centers": [[6128, 128, 16]], "radius": 1000, "amount": 100, "falloff": "constant" });
        ok(&mut s, "paint_displacement", brush);
        let heights: Vec<f64> = spots::walkable(&s, Some(hill), 100).iter().map(|p| p.floor.z).collect();
        assert!(!heights.is_empty() && heights.iter().all(|z| *z > 100.0), "{heights:?}");
        let look = spots::best_look(&s, DVec3::new(4100., 256., 64.));
        assert_eq!(look.yaw, 0.0, "along the room, not at the wall behind");
        assert!(look.from.x < 4040.0, "stepped back: {}", look.from);
        let seen = spots::spread(&s, &spots, 3);
        assert_eq!(seen.len(), 3);
        assert!(seen[0].from.distance(seen[1].from) > 128.0);
    }

    #[test]
    fn automatic_views_show_the_rooms_and_the_building() {
        let mut s = hp_app::testing::test_state();
        let plan = json!({
            "rooms": [{ "name": "shop", "min": [4000, 0, 4], "max": [4512, 384, 148], "floor": "custom/f" }],
            "outside": { "min": [2000, -1800, 0], "max": [6400, 2200, 900], "ground": "custom/dirt", "facade": "custom/brick" },
            "openings": [{ "between": ["shop", "outside"], "side": "-y", "kind": "doorway" }],
        });
        ok(&mut s, "build_layout", plan);
        let region = Aabb::new(DVec3::new(2000., -1800., -50.), DVec3::new(6400., 2200., 900.));
        let spots = spots::walkable(&s, Some(region), 600);
        let looks = spots::spread(&s, &spots, 4);
        let shop = Aabb::new(DVec3::new(3984., -16., 0.), DVec3::new(4528., 400., 200.));
        let (inside, outside): (Vec<_>, Vec<_>) = looks.iter().partition(|l| shop.contains_point(l.from));
        assert_eq!((inside.len(), outside.len()), (2, 2));
        for l in outside {
            let (sin, cos) = l.yaw.to_radians().sin_cos();
            let h = spots::hit(&s, l.from, DVec3::new(cos, sin, 0.0), 1600.0).expect("something ahead");
            assert!(h.t >= 200.0 && shop.contains_point(h.point), "{} sees {} at {}", l.from, h.point, h.t);
        }
    }

    #[test]
    fn requests_are_checked() {
        let mut s = hp_app::testing::test_state();
        assert!(err(&mut s, "browse_assets", json!({ "kind": "materials" })).contains("query"));
        assert!(err(&mut s, "browse_assets", json!({ "kind": "sounds" })).contains("kind"));
        assert!(err(&mut s, "browse_assets", json!({ "kind": "models", "query": "zz qq" })).contains("nothing found"));
        let many = json!({ "points": vec![[0, 0, 0]; 13] });
        assert!(err(&mut s, "look_around", many).contains("at most"));
        assert!(call(&mut s, "look_around", json!({ "points": [[0, 0, 64]] })).first_text().contains("renderer"));
    }

    #[test]
    fn a_point_of_a_picture_names_its_object() {
        let mut s = hp_app::testing::test_state();
        ok(
            &mut s,
            "build_layout",
            json!({
                "rooms": [{ "name": "a", "min": [4000, 0, 0], "max": [4512, 512, 256], "floor": "custom/f", "walls": "custom/w" }],
            }),
        );
        // In the way of the view, but the game does not show them.
        ok(&mut s, "create_entity", json!({ "classname": "light", "origin": [4256, 400, 128] }));
        let clip = json!({ "min": [4200, 420, 0], "max": [4300, 430, 200], "material": "tools/toolsclip" });
        ok(&mut s, "create_brush", clip);
        let camera =
            json!({ "position": [4256, 256, 128], "yaw": 90, "points": [[0.5, 0.5], [0.5, 0.99], [0.01, 0.5]] });
        let r = ok(&mut s, "what_is_at", camera);
        assert_eq!(r["points"][0]["material"], "custom/w");
        let y = r["points"][0]["point"][1].as_f64().unwrap();
        assert!((y - 512.0).abs() < 0.01, "{y}");
        assert_eq!(r["points"][1]["material"], "custom/f", "the bottom of the picture is the floor");
        assert!(r["points"][2]["point"][0].as_f64().unwrap() < 4256.0, "left of a view to the north is west: {r}");
        assert!(r["points"][0]["face"]["solid"].is_u64());
        assert!(err(&mut s, "what_is_at", json!({ "points": [[2, 0]] })).contains("0 to 1"));
        assert!(err(&mut s, "what_is_at", json!({ "points": [[0, 0]], "yaw": 3 })).contains("position"));
    }

    #[test]
    fn broken_pieces_are_left_out() {
        for n in ["a/crate_gib1.mdl", "a/chair_chunk01a.mdl", "a/box_p1.mdl", "a/case_p10b.mdl", "a/pot_damage_01.mdl"]
        {
            assert!(is_piece(n), "{n}");
        }
        for n in ["a/light_post.mdl", "a/door_pair.mdl", "a/table_p.mdl", "a/shelf_2.mdl", "a/box_part2.mdl"] {
            assert!(!is_piece(n), "{n}");
        }
    }

    #[test]
    fn pictures_fit_their_cell() {
        let img = Image { width: 2, height: 1, rgba: vec![1, 1, 1, 255, 9, 9, 9, 255] };
        let s = square(img, 4);
        assert_eq!((s.width, s.height), (4, 2));
        assert_eq!((s.rgba[0], s.rgba[4], s.rgba[8], s.rgba[12]), (1, 1, 9, 9));
    }
}
