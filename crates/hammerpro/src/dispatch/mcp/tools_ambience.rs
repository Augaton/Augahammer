//! The sound of a place in one call: the ambience where the whole room hears it, and the noise of what stands there.

use glam::DVec3;
use hp_app::AppState;
use hp_editor::{EditError, ObjRef, SelectOp};
use hp_geom::Aabb;
use hp_mcp::protocol::ToolResult;
use hp_soundscape::library::{FlatKind, Library};
use hp_soundscape::rules::decide;
use hp_soundscape::script::wave_path;
use hp_ui_lab::soundscape::world;
use serde_json::{Value, json};

use super::semantic::*;
use super::spots;
use super::tools::{Args, MAX_NAME, R, args, edit};
use super::tools_entities::{check_name, new_keyvalues};

const MAX_SOURCES: usize = 32;
/// Soundscapes one room may take before the rest of it is left to the one heard last.
const MAX_PLACES: usize = 4;
/// Enough places to judge where a room hears something, few enough to answer at once.
const EARS: usize = 120;
const TRIES: usize = 24;

/// Soundscapes the games have, the best first: no numbered position to fill, no fight and no alarm in them.
const MOODS: [(&str, &[&str]); 18] = [
    ("quiet", &["general.concrete_quiet", "ep2_silo.concreteroom", "train.brickroom"]),
    ("office", &["nuke.inside", "GenericIndoor"]),
    ("laboratory", &["prodigy.computers", "eli_01_lower_corridor_1"]),
    ("machines", &["ep2_industrial.garage", "assault.industrial2", "util_industrial"]),
    ("generator", &["coast.combine_controlroom_ambience", "assault.industrial4"]),
    ("garage", &["assault.inside", "ep2_industrial.garage"]),
    ("hall", &["ep2_silo.concretehall", "traintunnel"]),
    ("old_house", &["chateau.indoor", "ep2_radiotower.basement"]),
    ("tunnel", &["tunnel_dry", "militia.tunneltone", "inferno.crawltunnel"]),
    ("sewer", &["general_dripping_tunnel", "tunnel_wet"]),
    ("cave", &["d1_town.cavetunnel", "d1_town.watercave"]),
    ("shaft", &["eli_01_elevator_1", "ep2_mines.elevator_shaft"]),
    ("yard", &["nuke.outside", "ep2_whiteforest.training", "d1_town.street"]),
    ("street", &["assault.outside", "d1_trainstation.city"]),
    ("windy", &["train.outside", "office.outdoorsa", "d1_town.street"]),
    ("forest", &["militia.outside", "ep2_forest.small_river"]),
    ("river", &["canals_river_calm", "river_calm"]),
    ("sea", &["coast.general_shoreline", "port.outside"]),
];
const MOOD_NAMES: [&str; MOODS.len()] = names(&MOODS);

/// Class, place and key values.
type NewEntity = (&'static str, DVec3, Vec<(String, String)>);

type Noise = (&'static str, &'static [&'static str], f64, f64);
/// What makes a noise: waves that loop, the best first, then the volume and the radius that suit it.
const NOISES: [Noise; 15] = [
    (
        "neon",
        &["machines/fluorescent_hum_1.wav", "machines/power_transformer_loop_1.wav", "machines/transformer_loop.wav"],
        2.0,
        256.0,
    ),
    ("transformer", &["machines/transformer_loop.wav", "machines/power_transformer_loop_2.wav"], 4.0, 512.0),
    ("fan", &["tones/fan2_loop.wav", "machines/city_ventpump_loop1.wav"], 4.0, 512.0),
    ("air_conditioner", &["machines/air_conditioner_loop_1.wav", "machines/city_ventpump_loop1.wav"], 4.0, 512.0),
    ("generator", &["levels/canals/generator_ambience_loop1.wav", "machines/diesel_engine_idle1.wav"], 7.0, 1024.0),
    ("machine", &["machines/electric_machine.wav", "machines/machine3.wav"], 5.0, 768.0),
    ("pump", &["machines/pump_loop_1.wav", "machines/city_ventpump_loop1.wav"], 5.0, 640.0),
    ("computer", &["levels/labs/equipment_beep_loop1.wav", "machines/combine_terminal_loop1.wav"], 2.0, 320.0),
    ("clock", &["machines/ticktock.wav"], 3.0, 320.0),
    ("fire", &["fire/fire_small_loop1.wav", "fire/fire_med_loop1.wav"], 6.0, 512.0),
    ("water", &["water/water_flow_loop1.wav", "water/lake_water.wav"], 5.0, 768.0),
    ("drip", &["water/drip_loop1.wav"], 4.0, 512.0),
    ("steam", &["gas/steam_loop1.wav"], 4.0, 448.0),
    ("wind", &["wind/wind_rooftop1.wav", "wind/wind1.wav"], 5.0, 1250.0),
    ("electricity", &["energy/electric_loop.wav"], 4.0, 448.0),
];
const NOISE_NAMES: [&str; NOISES.len()] = {
    let mut out = [""; NOISES.len()];
    let mut i = 0;
    while i < out.len() {
        out[i] = NOISES[i].0;
        i += 1;
    }
    out
};

const fn names<const N: usize>(list: &[(&'static str, &'static [&'static str]); N]) -> [&'static str; N] {
    let mut out = [""; N];
    let mut i = 0;
    while i < N {
        out[i] = list[i].0;
        i += 1;
    }
    out
}

domain! { "ambience";
    add_ambience: Edit, "Give a room its sound",
        "The sound of a place in one call. region is the inside of a room (min and max, like those of build_layout), \
        or a part of the outside: it gets an ambience of the game, a mood or your own soundscape, put where its \
        whole floor hears it, with a second one where a corner hides the first. sources are the noises of what \
        stands there: neon, fan, generator, computer, fire... each at its place, with waves that loop. heard is the \
        share of the floor where that ambience plays. Nothing to pack: the sounds are those of the game. Call it \
        once per kind of place: the last ambience heard goes on until another takes over.",
        {
            "region": region("Inside of the room, for the ambience."),
            "mood": choice("Ambience of the place. quiet: bare concrete, corridor. windy: roof, snow, mountain.", &MOOD_NAMES),
            "soundscape": string("Name of a soundscape instead of mood (list_soundscapes)."),
            "radius": number("Radius of the ambience (default: as far as the floor it must cover).", 64.0, 36000.0),
            "sources": { "type": "array", "minItems": 1, "maxItems": MAX_SOURCES, "description": "What makes a noise.",
                "items": object(json!({
                    "at": vec3("Its place."),
                    "kind": choice("What it is.", &NOISE_NAMES),
                    "sound": string("Your own wave under sound/, or a game sound, instead of kind."),
                    "volume": number("1 to 10 (default: that of the kind, 5 for your own).", 0.1, 10.0),
                    "radius": number("How far it is heard (default: that of the kind, 512 for your own).", 32.0, 8192.0),
                }), &["at"]) },
            "name": string("Name of the sources, only when something switches them."),
        }, [];
}

/// Whether the game has every wave that a soundscape plays without end.
fn complete(state: &AppState, library: &Library, name: &str) -> bool {
    let flat = library.flatten(name);
    let Some(fs) = state.assets.fs() else { return true };
    let mut loops = flat.sounds.iter().filter(|s| s.kind == FlatKind::Looping).flat_map(|s| &s.waves);
    flat.missing.is_empty() && loops.all(|w| wave_path(w).is_some_and(|p| fs.exists(&p)))
}

fn soundscape(state: &AppState, a: &Args<'_>, notes: &mut Vec<String>) -> R<Option<String>> {
    let mood = a.opt_enum("mood", &MOOD_NAMES)?;
    let own = a.opt_str("soundscape", MAX_NAME)?.map(str::trim).filter(|s| !s.is_empty());
    if mood.is_none() && own.is_none() {
        return Ok(None);
    }
    let library = super::tools_soundscape::library(state);
    let unread = library.is_empty();
    if unread {
        notes.push("the soundscapes of the game cannot be read (no game folder): the name is not checked".to_owned());
    }
    let Some(mood) = mood else {
        let name = own.unwrap_or_default();
        if let Some(e) = library.get(name) {
            return Ok(Some(e.block.name.trim().to_owned()));
        }
        if unread {
            return Ok(Some(name.to_owned()));
        }
        let words: Vec<String> = name.to_ascii_lowercase().split(['.', '_', ' ']).map(str::to_owned).collect();
        let close = library.entries().map(|e| e.block.name.trim());
        let close: Vec<&str> =
            close.filter(|n| words.iter().any(|w| w.len() > 3 && n.to_ascii_lowercase().contains(w))).take(8).collect();
        let close = if close.is_empty() { String::new() } else { format!("; close names: {}", close.join(", ")) };
        return Err(format!("no soundscape is named \"{name}\" (list_soundscapes, or a mood){close}"));
    };
    if own.is_some() {
        return Err("give mood or soundscape, not both".to_owned());
    }
    let list = MOODS.iter().find(|m| m.0 == mood).map_or(&[][..], |m| m.1);
    if unread {
        return Ok(list.first().map(|n| (*n).to_owned()));
    }
    let found = list.iter().find(|n| library.get(n).is_some() && complete(state, &library, n));
    found.map(|n| Some((*n).to_owned())).ok_or_else(|| {
        format!("this game has no ambience for {mood}: list_soundscapes gives its own, edit_soundscape makes one")
    })
}

/// Where the ambience of a room goes, with its radius, so that its floor hears it.
fn places(state: &AppState, region: Aabb, ears: &[spots::Spot]) -> Vec<(DVec3, f64)> {
    let sight = world::sight_fn(state);
    let over = |s: &spots::Spot| s.floor + DVec3::Z * (s.height - 24.0).clamp(40.0, 128.0);
    let center = region.center();
    let middle = ears.iter().map(|s| over(s).z).fold(f64::MAX, f64::min);
    let tries = ears.iter().step_by(ears.len().div_ceil(TRIES)).map(over);
    // The middle of the room first, then the places nearest to it: the radius stays short.
    let mut tries: Vec<DVec3> = tries.chain([center.with_z(middle)]).collect();
    tries.sort_by(|a, b| a.distance(center).total_cmp(&b.distance(center)));
    let seen: Vec<Vec<bool>> =
        tries.iter().map(|p| ears.iter().map(|s| sight(*p, s.eye())).collect::<Vec<_>>()).collect();
    let mut left = vec![true; ears.len()];
    let mut chosen: Vec<usize> = Vec::new();
    while chosen.len() < MAX_PLACES {
        let gain = |i: usize| left.iter().zip(&seen[i]).filter(|(l, s)| **l && **s).count();
        let Some(best) = (0..tries.len()).rev().max_by_key(|i| gain(*i)) else { break };
        // A nook is not worth one more entity.
        if gain(best) * 20 < ears.len().max(20) {
            break;
        }
        for (l, s) in left.iter_mut().zip(&seen[best]) {
            *l &= !s;
        }
        chosen.push(best);
    }
    let mut reach = vec![0.0_f64; chosen.len()];
    for (e, s) in ears.iter().enumerate() {
        let far = |c: usize| tries[chosen[c]].distance(s.eye());
        let near = (0..chosen.len()).filter(|c| seen[chosen[*c]][e]).min_by(|a, b| far(*a).total_cmp(&far(*b)));
        if let Some(c) = near {
            reach[c] = reach[c].max(far(c));
        }
    }
    // The floor goes on a little after its last place.
    chosen.iter().zip(reach).map(|(c, r)| (tries[*c].round(), ((r + 64.0) / 16.0).ceil() * 16.0)).collect()
}

struct Source {
    at: DVec3,
    message: String,
    volume: f64,
    radius: f64,
}

fn sources(state: &AppState, a: &Args<'_>, notes: &mut Vec<String>) -> R<Vec<Source>> {
    let Some(v) = a.get("sources") else { return Ok(Vec::new()) };
    let list = v.as_array().filter(|l| !l.is_empty() && l.len() <= MAX_SOURCES);
    let list = list.ok_or_else(|| format!("sources must be a list of 1 to {MAX_SOURCES}"))?;
    let mut game = None;
    let mut one = |v: &Value| -> R<Source> {
        let s = args(v, &["at", "kind", "sound", "volume", "radius"])?;
        let at = s.vec3("at")?;
        let kind = s.opt_enum("kind", &NOISE_NAMES)?;
        let own = s.opt_str("sound", MAX_NAME)?.map(str::trim).filter(|s| !s.is_empty());
        let has = |wave: &str| state.assets.fs().is_none_or(|fs| wave_path(wave).is_some_and(|p| fs.exists(&p)));
        let (message, volume, radius) = match (kind, own) {
            (Some(kind), None) => {
                let (_, waves, volume, radius) =
                    NOISES.iter().find(|n| n.0 == kind).ok_or_else(|| format!("no kind {kind}"))?;
                let wave = waves.iter().map(|w| format!("ambient/{w}")).find(|w| has(w));
                let wave = wave.ok_or_else(|| {
                    format!("this game has no sound for {kind}: search_sounds, then give sound instead")
                })?;
                (wave, *volume, *radius)
            }
            (None, Some(name)) => {
                let name = name.replace('\\', "/");
                let name = name.strip_prefix("sound/").unwrap_or(&name).to_owned();
                let sounds = game.get_or_insert_with(|| world::game_sounds(state));
                let wave = world::ambient_wave(&name, sounds);
                if let Some(fs) = state.assets.fs() {
                    let wave = wave.filter(|w| fs.exists(w));
                    let wave = wave.ok_or_else(|| format!("no sound is named \"{name}\" (search_sounds finds one)"))?;
                    let once = fs.read(&wave).is_some_and(|b| hp_audio::wav_loop_start(&b).is_none());
                    if once {
                        notes.push(format!("{name} does not loop: it plays once when the map starts"));
                    }
                }
                (name, 5.0, 512.0)
            }
            _ => return Err("give kind, or sound".to_owned()),
        };
        Ok(Source {
            at,
            message,
            volume: s.opt_f64("volume", 0.1, 10.0)?.unwrap_or(volume),
            radius: s.opt_f64("radius", 32.0, 8192.0)?.unwrap_or(radius),
        })
    };
    let all = list.iter().enumerate().map(|(i, v)| one(v).map_err(|e| format!("sources[{i}]: {e}")));
    let all = all.collect::<R<Vec<_>>>()?;
    let walled = all.iter().enumerate().filter(|(_, s)| world::start_solid(state, s.at));
    let walled: Vec<String> = walled.map(|(i, _)| i.to_string()).collect();
    if !walled.is_empty() {
        notes.push(format!("sources {} are inside a brush: a wall muffles them", walled.join(", ")));
    }
    Ok(all)
}

fn add_ambience(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let mut notes = Vec::new();
    let region = spots::region_arg(a)?;
    let name = a.opt_str("name", MAX_NAME)?.unwrap_or("").trim().to_owned();
    check_name(&name)?;
    let radius = a.opt_f64("radius", 64.0, 36000.0)?;
    let scape = soundscape(state, a, &mut notes)?;
    let noises = sources(state, a, &mut notes)?;
    let room = match (scape, region) {
        (Some(s), Some(r)) => Some((s, r)),
        (Some(_), None) => return Err("give the region that gets this ambience".to_owned()),
        (None, Some(_)) => return Err("give the mood of this region, or a soundscape".to_owned()),
        (None, None) if noises.is_empty() => return Err("give region with mood, or sources, or both".to_owned()),
        (None, None) => None,
    };
    world::refresh_props(state);
    let ears = room.as_ref().map_or_else(Vec::new, |(_, r)| spots::walkable(state, Some(*r), EARS));
    let mut entities: Vec<NewEntity> = Vec::new();
    let num = |v: f64| format!("{}", (v * 100.0).round() / 100.0);
    if let Some((scape, region)) = &room {
        if ears.is_empty() {
            return Err("nobody can stand in this region: it is the inside of a room, its floor included".to_owned());
        }
        let before = world::collect_emitters(state);
        let inside = |o: [f64; 3]| region.contains_point(DVec3::from_array(o));
        let before: Vec<u32> = before.iter().filter(|e| inside(e.origin)).map(|e| e.id).collect();
        if !before.is_empty() {
            notes.push(format!(
                "{before:?} already play here and the nearest one wins: delete them if this replaces them"
            ));
        }
        for (at, reach) in places(state, *region, &ears) {
            let kv =
                vec![("soundscape".to_owned(), scape.clone()), ("radius".to_owned(), num(radius.unwrap_or(reach)))];
            entities.push(("env_soundscape", at, new_keyvalues(state, "env_soundscape", kv)));
        }
    }
    let scapes = entities.len();
    for s in &noises {
        let mut kv = vec![
            ("message".to_owned(), s.message.clone()),
            ("health".to_owned(), num(s.volume)),
            ("radius".to_owned(), num(s.radius)),
            // Heard from its place, from the start of the map, without end.
            ("spawnflags".to_owned(), "0".to_owned()),
        ];
        if !name.is_empty() {
            kv.push(("targetname".to_owned(), name.clone()));
        }
        entities.push((world::AMBIENT_CLASS, s.at, new_keyvalues(state, world::AMBIENT_CLASS, kv)));
    }
    let ids = edit(state, "add_ambience", |doc| {
        let made = entities.iter().map(|(class, at, kv)| doc.create_point_entity(class, *at, kv));
        let ids = made.collect::<Result<Vec<u32>, EditError>>()?;
        let all: Vec<ObjRef> = ids.iter().map(|id| ObjRef::Entity(*id)).collect();
        doc.select(&all, SelectOp::Replace);
        Ok::<_, EditError>(ids)
    })?;
    let (scape_ids, source_ids) = ids.split_at(scapes);
    let mut out = json!({});
    if let Some((scape, _)) = &room {
        let emitters = world::collect_emitters(state);
        let sight = world::sight_fn(state);
        let see =
            |e: &hp_soundscape::rules::Emitter, to: [f64; 3]| sight(DVec3::from_array(e.origin), DVec3::from_array(to));
        let heard = ears.iter().filter(|s| {
            let active = decide(&emitters, s.eye().to_array(), None, see).active;
            active.is_some_and(|i| scape_ids.contains(&emitters[i].id))
        });
        let heard = heard.count() as f64 / ears.len() as f64;
        out["soundscape"] = json!(scape);
        out["soundscape_ids"] = json!(scape_ids);
        out["heard"] = json!((heard * 100.0).round() / 100.0);
        if heard < 0.9 {
            notes.push(
                "the rest keeps the ambience heard before it: another call for that part, or a radius".to_owned(),
            );
        }
    }
    if !noises.is_empty() {
        let list = source_ids.iter().zip(&noises).map(|(id, s)| json!({ "id": id, "sound": s.message }));
        out["sources"] = json!(list.collect::<Vec<_>>());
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

    /// A game folder with some soundscapes and waves, the second of which plays once.
    fn game(name: &str) -> (std::path::PathBuf, AppState) {
        let dir = std::env::temp_dir().join(format!("hp_mcp_ambience_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |rel: &str, bytes: &[u8]| {
            let p = dir.join("garrysmod").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        write("gameinfo.txt", b"GameInfo { FileSystem { SearchPaths { game garrysmod } } }");
        write("scripts/soundscapes_manifest.txt", b"soundscapes_manifest { file scripts/soundscapes_a.txt }");
        let scape =
            |name: &str, wave: &str| format!("\"{name}\" {{ dsp 1 playlooping {{ volume 0.2 wave {wave} }} }}\n");
        // The first choice for an office lacks its wave.
        let scapes = [("nuke.inside", "gone.wav"), ("GenericIndoor", "room.wav"), ("my.lab_room", "room.wav")];
        write("scripts/soundscapes_a.txt", scapes.map(|(n, w)| scape(n, w)).concat().as_bytes());
        let mut wave =
            hp_audio::Sound { rate: 8000, channels: 1, samples: vec![0.0; 800], looped: true, loop_start: 0 };
        for w in ["room.wav", "ambient/machines/transformer_loop.wav", "ambient/fire/fire_med_loop1.wav"] {
            write(&format!("sound/{w}"), &hp_audio::encode_wav(&wave));
        }
        wave.looped = false;
        write("sound/once.wav", &hp_audio::encode_wav(&wave));
        let mut s = hp_app::testing::test_state();
        let opts = hp_fs::MountOptions { mount_workshop: false, mount_cfg: false, ..Default::default() };
        let fs = hp_fs::GameFs::for_gmod(&dir, &opts).unwrap();
        s.assets = Box::new(hp_app::testing::MockAssets::with_fs(fs));
        (dir, s)
    }

    /// Two rooms of 512 joined by a door, far from the sample map.
    fn rooms(s: &mut AppState) {
        let room = |name: &str, x: i32| json!({ "name": name, "min": [x, 0, 0], "max": [x + 512, 512, 128], "floor": "custom/f", "walls": "custom/w" });
        let door = json!([{ "between": ["a", "b"], "kind": "door" }]);
        ok(s, "build_layout", json!({ "rooms": [room("a", 4000), room("b", 4528)], "openings": door }));
    }

    fn key(s: &AppState, id: &Value, key: &str) -> String {
        let id = id.as_u64().unwrap() as u32;
        s.doc.scene().entity(id).unwrap().entity.get(key).unwrap_or("").to_owned()
    }

    #[test]
    fn a_room_gets_its_ambience_and_its_noises() {
        let (dir, mut s) = game("room");
        rooms(&mut s);
        let before = s.doc.history_len().0;
        let a = json!({ "min": [4000, 0, 0], "max": [4512, 512, 128] });
        let ask = json!({ "region": a, "mood": "office", "sources": [
            { "kind": "neon", "at": [4100, 100, 120] },
            { "kind": "fire", "at": [4300, 300, 8], "volume": 3, "radius": 700 },
            { "sound": "sound/once.wav", "at": [4200, 200, 8] },
        ] });
        let r = ok(&mut s, "add_ambience", ask);
        assert_eq!((s.doc.history_len().0, s.doc.undo_label()), (before + 1, Some("MCP: add_ambience")));
        // The game has no wave for the first choice: the next one plays.
        assert_eq!((&r["soundscape"], &r["heard"]), (&json!("GenericIndoor"), &json!(1.0)), "{r}");
        assert_eq!(r["soundscape_ids"].as_array().unwrap().len(), 1, "one is enough for a plain room: {r}");
        let scape = &r["soundscape_ids"][0];
        let radius: f64 = key(&s, scape, "radius").parse().unwrap();
        assert!((300.0..560.0).contains(&radius), "{radius}");
        let (neon, fire, once) = (&r["sources"][0]["id"], &r["sources"][1]["id"], &r["sources"][2]["id"]);
        assert_eq!(key(&s, neon, "message"), "ambient/machines/transformer_loop.wav");
        assert_eq!((key(&s, neon, "health"), key(&s, neon, "spawnflags")), ("2".to_owned(), "0".to_owned()));
        assert_eq!(key(&s, fire, "message"), "ambient/fire/fire_med_loop1.wav");
        assert_eq!((key(&s, fire, "health"), key(&s, fire, "radius")), ("3".to_owned(), "700".to_owned()));
        assert_eq!(key(&s, once, "message"), "once.wav");
        assert!(r["notes"].to_string().contains("once.wav does not loop"), "{r}");
        // The other room takes its own, and a second call says what is already there.
        let b = json!({ "min": [4528, 0, 0], "max": [5040, 512, 128] });
        let r = ok(&mut s, "add_ambience", json!({ "region": b, "soundscape": "MY.lab_room" }));
        assert_eq!((&r["soundscape"], r.get("notes")), (&json!("my.lab_room"), None), "{r}");
        assert!(r["heard"].as_f64().unwrap() > 0.9, "{r}");
        let r = ok(&mut s, "add_ambience", json!({ "region": a, "mood": "office" }));
        assert!(r["notes"][0].as_str().unwrap().contains("already play here"), "{r}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_corner_takes_a_second_place() {
        let mut s = hp_app::testing::test_state();
        // A wall cuts the room in two, but for a passage at its end.
        let room = json!({ "name": "l", "min": [4000, 0, 0], "max": [5024, 1024, 128], "floor": "custom/f" });
        ok(&mut s, "build_layout", json!({ "rooms": [room] }));
        ok(&mut s, "create_brush", json!({ "min": [4000, 500, 0], "max": [4900, 524, 128], "material": "custom/w" }));
        let region = json!({ "min": [4000, 0, 0], "max": [5024, 1024, 128] });
        let r = ok(&mut s, "add_ambience", json!({ "region": region, "mood": "quiet" }));
        assert!(r["soundscape_ids"].as_array().unwrap().len() >= 2, "{r}");
        assert!(r["heard"].as_f64().unwrap() > 0.9, "{r}");
        assert!(r["notes"][0].as_str().unwrap().contains("not checked"), "no game folder here: {r}");
        for id in r["soundscape_ids"].as_array().unwrap() {
            let n = s.doc.scene().entity(id.as_u64().unwrap() as u32).unwrap();
            assert!(!world::start_solid(&s, n.entity.origin().unwrap()));
        }
    }

    #[test]
    fn what_the_game_does_not_have_is_refused() {
        let (dir, mut s) = game("bad");
        rooms(&mut s);
        let a = json!({ "min": [4000, 0, 0], "max": [4512, 512, 128] });
        let mut no = |v: Value, needle: &str| {
            let e = err(&mut s, "add_ambience", v);
            assert!(e.contains(needle), "{needle}: {e}");
        };
        no(json!({}), "region with mood");
        no(json!({ "region": a }), "mood of this region");
        no(json!({ "mood": "office" }), "give the region");
        no(json!({ "region": a, "mood": "office", "soundscape": "my.lab_room" }), "not both");
        no(json!({ "region": a, "mood": "forest" }), "no ambience for forest");
        no(json!({ "region": a, "soundscape": "lab.main_room" }), "my.lab_room");
        no(json!({ "region": { "min": [9000, 0, 0], "max": [9100, 100, 100] }, "mood": "office" }), "nobody can stand");
        no(
            json!({ "sources": [{ "kind": "clock", "at": [0, 0, 0] }] }),
            "sources[0]: this game has no sound for clock",
        );
        no(json!({ "sources": [{ "sound": "gone.wav", "at": [0, 0, 0] }] }), "no sound is named");
        no(json!({ "sources": [{ "at": [0, 0, 0] }] }), "kind, or sound");
        let _ = std::fs::remove_dir_all(dir);
    }
}
