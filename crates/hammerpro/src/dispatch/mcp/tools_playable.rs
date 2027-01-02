//! Whether the map can be played: where a player gets stuck, and whether the places that matter are reached.

use hp_app::AppState;
use hp_editor::ObjRef;
use hp_mcp::protocol::ToolResult;
use serde_json::{Value, json};

use super::semantic::*;
use super::spots::{self, Spot};
use super::tools::{Args, R, v3};
use super::tools_edit::points_arg;
use super::tools_review::{PLACES, Row, Rows, apart, percent, row};
use super::walk::{Place, Shut, Walk, walk};

const POINTS: usize = 50;

domain! { "seeing";
    check_playability: Read, "Check playability",
        "Whether the player can reach every place and gets stuck nowhere (softlocks): walks the map from the spawns \
        as the engine moves a player, and presses the buttons met on the way. Tells the pits without a way back \
        with their lowest edge (climb; a jump makes 60), the places left only with jumps that mostly fail \
        (hard_jumps; odds: how often a player who aims well gets out at the first try), the doors that close behind \
        the player with no button inside, the lifts nobody can call back, the places a door keeps closed, spawns \
        and teleports in an object, steps too high, doors over a fall. points: whether the player gets to each of \
        them, and back. Faster than review_map: after every change of doors, lifts, stairs or terrain.",
        { "points": json!({
            "type": "array", "maxItems": POINTS, "items": vec3(""),
            "description": "Places the player must reach, on their floor: way is walk, jump (only with a jump), \
                closed (behind a door that stays closed) or none. back is false in a trap.",
        }) }, [];
}

fn side(p: &Place) -> String {
    let side = p.area.sqrt();
    format!("{side:.0} x {side:.0}")
}

/// What stops or keeps the player. Gives what was walked.
pub(super) fn ways(w: &Walk, places: &[Spot], out: &mut Rows) -> String {
    if !w.blocked.is_empty() {
        let what = format!("{} spawns start inside an object: the player is stuck", w.blocked.len());
        let todo = "move the spawn or the object: 32 x 32 x 72 must be free";
        let objects = w.blocked.iter().flat_map(|(id, _, o)| [ObjRef::Entity(*id), *o]);
        out.fix.push(row("spawn_blocked", 95.0, what, todo).at(w.blocked.iter().map(|b| b.1)).objects(objects));
    }
    if !w.arrivals.is_empty() {
        let what = format!("{} teleports lead into an object: the player is stuck there", w.arrivals.len());
        let todo = "move the destination or the object: 32 x 32 x 72 must be free above it";
        let objects = w.arrivals.iter().flat_map(|(id, _, o)| [ObjRef::Entity(*id), *o]);
        out.fix.push(row("teleport_blocked", 94.0, what, todo).at(w.arrivals.iter().map(|b| b.1)).objects(objects));
    }
    for (lift, code, weight, what, todo) in [
        (
            false,
            "locked_in",
            90.0,
            "places close behind the player: the door shuts by itself and nothing there opens it",
            "put a button or a trigger on that side too, let the use key open the door (flag 256), or keep it open \
             (wait -1); right only for a cell",
        ),
        (
            true,
            "lift_not_called",
            89.0,
            "places are left only with a lift that nothing there calls: one is stuck when it went away",
            "put a call button on every landing, and at the bottom of the shaft (build_mechanism makes them)",
        ),
    ] {
        let list: Vec<&Shut> = w.locked.iter().filter(|s| s.lift == lift).collect();
        if let Some(largest) = list.first() {
            let what = format!("{} {what} (the largest: {})", list.len(), side(&largest.place));
            let doors = list.iter().flat_map(|s| s.gates.iter().chain(&s.openers)).map(|id| ObjRef::Entity(*id));
            out.fix.push(row(code, weight, what, todo).at(list.iter().map(|s| s.place.at)).objects(doors));
        }
    }
    if let Some(largest) = w.closed.first() {
        let what = format!(
            "{} places stay closed: nothing opens their door, or only what is behind it (the largest: {})",
            w.closed.len(),
            side(&largest.place)
        );
        let todo = "connect a button in front of the door, unlock it, or leave it if a script opens it";
        let doors = w.closed.iter().flat_map(|s| s.gates.iter().chain(&s.openers)).map(|id| ObjRef::Entity(*id));
        out.improve
            .push(row("door_never_opens", 53.0, what, todo).at(w.closed.iter().map(|s| s.place.at)).objects(doors));
    }
    if let Some((largest, _)) = w.hard.first() {
        let worst = w.hard.iter().map(|h| h.1).fold(1.0, f64::min) * 100.0;
        let what = format!(
            "{} places are left only with jumps that mostly fail: a player who aims well gets out {worst:.0} times of \
             100 at the first try (the largest: {})",
            w.hard.len(),
            side(largest)
        );
        let todo = "make the opening over the jump 64 wide, add a step or a ladder, or close the way in; \
                    check_playability gives the worst jump of each";
        out.fix.push(row("hard_way_back", 87.5, what, todo).at(w.hard.iter().map(|h| h.0.at)));
    }
    let mut add = |code: &str, weight: f64, list: &[Place], what: &str, todo: &str| {
        if let Some(largest) = list.first() {
            let size = if largest.area > 0.0 { format!(" (the largest: {})", side(largest)) } else { String::new() };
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
        "add stairs, a ladder, a lift or a trigger_teleport, close the way in, or a trigger_hurt that kills at the \
         bottom; check_playability gives the lowest edge of each",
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

/// One line for each place nobody leaves.
fn traps(w: &Walk) -> Vec<Value> {
    let pits = w.pits.iter().map(|p| ("pit", p, None));
    let pits = pits.chain(w.hard.iter().map(|(p, odds)| ("hard_jumps", p, Some(odds))));
    let pits = pits.map(|(why, p, odds)| {
        let (foot, top, climb) = p.out.map_or((Value::Null, Value::Null, Value::Null), |o| {
            (v3(o.foot.round()), v3(o.top.round()), json!((o.climb * 10.0).round() / 10.0))
        });
        json!({ "at": v3(p.at.round()), "size": side(p), "why": why, "falls_from": p.from.map(|f| v3(f.round())),
            "edge_foot": foot, "edge_top": top, "climb": climb, "odds": odds.map(|o| (o * 100.0).round() / 100.0),
            "doors": [], "openers": [] })
    });
    let shut = w.locked.iter().map(|s| {
        json!({ "at": v3(s.place.at.round()), "size": side(&s.place), "why": if s.lift { "lift" } else { "door" },
            "falls_from": null, "edge_foot": null, "edge_top": null, "climb": null, "odds": null,
            "doors": s.gates, "openers": s.openers })
    });
    pits.chain(shut).take(20).collect()
}

fn check_playability(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let points = if a.get("points").is_some() { points_arg(a, "points", 1, POINTS)? } else { Vec::new() };
    let places = spots::walkable(state, None, PLACES);
    let w = walk(state, &places, &points);
    let mut out = Rows::default();
    let walked = ways(&w, &places, &mut out);
    let mut rows = out.fix;
    rows.append(&mut out.improve);
    rows.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    let points: Vec<Value> = w.points.iter().map(|p| json!({ "at": v3(p.at), "way": p.way, "back": p.back })).collect();
    let mut r = json!({
        "problems": rows.iter().map(Row::json).collect::<Vec<_>>(),
        "traps": traps(&w),
        "walked": walked,
        "ground": w.area.round(),
    });
    if !points.is_empty() {
        r["points"] = json!(points);
    }
    Ok(ToolResult::json(r))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::super::semantic_tests::{err, ok};
    use super::*;

    /// Two rooms with a passage of 64 x 112 at x 512 to 528, y 160 to 224, and a spawn.
    fn rooms(second: i32, start: [i32; 3]) -> AppState {
        let mut s = hp_app::testing::test_state();
        let plan = json!({
            "rooms": [
                { "name": "one", "min": [0, 0, 0], "max": [512, 384, 256] },
                { "name": "two", "min": [528, 0, second], "max": [1040, 384, 256] },
            ],
            "openings": [{ "between": ["one", "two"], "kind": "doorway", "at": 192, "width": 64, "height": 112 }],
        });
        ok(&mut s, "build_layout", plan);
        let all: Vec<u32> = s.doc.scene().entities().keys().copied().collect();
        ok(&mut s, "delete_objects", json!({ "ids": all }));
        spawn(&mut s, start);
        s
    }

    fn spawn(s: &mut AppState, at: [i32; 3]) -> Value {
        ok(s, "create_entity", json!({ "classname": "info_player_start", "origin": at }))["id"].clone()
    }

    fn block(s: &mut AppState, class: &str, min: [i32; 3], max: [i32; 3], keys: Value) -> Value {
        let ask =
            json!({ "min": min, "max": max, "material": "custom/metal", "entity_class": class, "keyvalues": keys });
        ok(s, "create_brush", ask)["entity_id"].clone()
    }

    /// A button at this place that sends Open to what is called `name`.
    fn button(s: &mut AppState, at: [i32; 3], name: &str, parent: &str) -> Value {
        let max = at.map(|v| v + 4);
        let id = block(s, "func_button", at, max, json!({ "spawnflags": "1025", "parentname": parent }));
        let wire = json!({ "ids": [id], "output": "OnPressed", "target": name, "input": "Toggle" });
        ok(s, "add_connection", wire);
        id
    }

    fn codes(r: &Value) -> Vec<&str> {
        r["problems"].as_array().unwrap().iter().filter_map(|p| p["code"].as_str()).collect()
    }

    fn check(s: &mut AppState, points: Value) -> Value {
        ok(s, "check_playability", json!({ "points": points }))
    }

    #[test]
    fn a_door_that_shuts_behind_the_player_is_told() {
        let there = json!([[800, 192, 0], [64, 300, 0]]);
        for (keys, inside, told) in [
            (json!({ "wait": "3" }), false, true),
            (json!({ "wait": "3" }), true, false),
            (json!({ "wait": "-1" }), false, false),
            (json!({ "wait": "3", "spawnflags": "256" }), false, false),
            (json!({ "wait": "3", "spawnflags": "2304" }), false, true),
        ] {
            let mut s = rooms(0, [64, 64, 4]);
            let mut keys = keys;
            keys["targetname"] = json!("gate");
            let door = block(&mut s, "func_door", [518, 160, 0], [522, 224, 112], keys.clone());
            let front = button(&mut s, [506, 240, 48], "gate", "");
            if inside {
                button(&mut s, [530, 240, 48], "gate", "");
            }
            let r = check(&mut s, there.clone());
            assert_eq!(codes(&r).contains(&"locked_in"), told, "{keys} {inside}: {r}");
            assert_eq!(r["points"][0]["way"], "walk", "{r}");
            assert_eq!(r["points"][0]["back"], json!(!told), "{r}");
            assert_eq!(r["points"][1]["back"], json!(true), "{r}");
            if told {
                let t = &r["traps"][0];
                assert_eq!((&t["why"], &t["doors"], &t["openers"]), (&json!("door"), &json!([door]), &json!([front])));
                assert!(t["at"][0].as_f64().unwrap() > 510.0, "{t}");
            }
        }
    }

    #[test]
    fn nobody_is_locked_in_the_doorway_itself() {
        let mut s = rooms(0, [64, 64, 4]);
        // A door across the whole second room, with a button on each side.
        block(&mut s, "func_door", [800, 0, 0], [804, 384, 256], json!({ "targetname": "gate", "wait": "3" }));
        button(&mut s, [760, 2, 48], "gate", "");
        button(&mut s, [840, 2, 48], "gate", "");
        let r = check(&mut s, json!([[800, 192, 0], [1000, 192, 0]]));
        assert_eq!((codes(&r).len(), &r["points"][1]["back"]), (0, &json!(true)), "{r}");
    }

    #[test]
    fn a_door_whose_button_is_behind_it_stays_closed() {
        let mut s = rooms(0, [64, 64, 4]);
        block(&mut s, "func_door", [518, 160, 0], [522, 224, 112], json!({ "targetname": "gate", "wait": "3" }));
        let behind = button(&mut s, [530, 240, 48], "gate", "");
        let r = check(&mut s, json!([[800, 192, 0]]));
        assert_eq!(codes(&r), ["door_never_opens"], "{r}");
        assert!(r["problems"][0]["entity_ids"].as_array().unwrap().contains(&behind), "{r}");
        assert_eq!((&r["points"][0]["way"], &r["points"][0]["back"]), (&json!("closed"), &json!(false)), "{r}");

        // A trigger around the door opens it from both sides, through a relay.
        let relay = json!({ "classname": "logic_relay", "origin": [0, 0, 64], "keyvalues": { "targetname": "relay" } });
        let relay = ok(&mut s, "create_entity", relay)["id"].clone();
        let wire = json!({ "ids": [relay], "output": "OnTrigger", "target": "gate", "input": "Open" });
        ok(&mut s, "add_connection", wire);
        let near = block(&mut s, "trigger_multiple", [440, 160, 0], [600, 224, 80], json!({ "spawnflags": "1" }));
        let wire = json!({ "ids": [near], "output": "OnStartTouch", "target": "relay", "input": "Trigger" });
        ok(&mut s, "add_connection", wire);
        let r = check(&mut s, json!([[800, 192, 0]]));
        assert_eq!((codes(&r).len(), &r["points"][0]["back"]), (0, &json!(true)), "{r}");
    }

    #[test]
    fn a_lift_that_nobody_calls_from_below_is_told() {
        let mut s = rooms(128, [700, 64, 132]);
        let keys = json!({ "targetname": "lift", "movedir": "90 0 0", "movedistance": "128" });
        block(&mut s, "func_movelinear", [432, 144, 120], [508, 240, 128], keys);
        button(&mut s, [440, 146, 170], "lift", "lift");
        button(&mut s, [530, 240, 170], "lift", "");
        let r = check(&mut s, json!([[200, 192, 0]]));
        assert_eq!(codes(&r), ["lift_not_called"], "{r}");
        assert_eq!((&r["traps"][0]["why"], &r["points"][0]["back"]), (&json!("lift"), &json!(false)), "{r}");
        button(&mut s, [506, 260, 48], "lift", "");
        let r = check(&mut s, json!([[200, 192, 0]]));
        assert_eq!((codes(&r).len(), &r["points"][0]["back"]), (0, &json!(true)), "{r}");
    }

    #[test]
    fn a_pit_is_told_with_its_lowest_edge() {
        let mut s = rooms(128, [700, 64, 132]);
        let r = check(&mut s, json!([[200, 192, 0], [900, 300, 128], [3000, 0, 0]]));
        assert_eq!(codes(&r), ["no_way_back"], "{r}");
        let t = &r["traps"][0];
        assert!(t["why"] == "pit" && (128.0..=136.0).contains(&t["climb"].as_f64().unwrap()), "{t}");
        assert!(t["edge_top"][2] == 128.0 && t["edge_foot"][2] == 0.0 && t["falls_from"][2] == 128.0, "{t}");
        let ways: Vec<(&str, bool)> = r["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["way"].as_str().unwrap(), p["back"].as_bool().unwrap()))
            .collect();
        assert_eq!(ways, [("walk", false), ("walk", true), ("none", false)], "{r}");
        assert!(err(&mut s, "check_playability", json!({ "points": [[1, 2]] })).contains("points"));
    }

    #[test]
    fn a_hole_just_wide_enough_to_fall_in_is_told() {
        let mut s = rooms(96, [700, 64, 100]);
        for (min, max) in [
            ([0, 0, 0], [200, 384, 96]),
            ([248, 0, 0], [512, 384, 96]),
            ([200, 0, 0], [248, 168, 96]),
            ([200, 216, 0], [248, 384, 96]),
        ] {
            ok(&mut s, "create_brush", json!({ "min": min, "max": max, "material": "custom/metal" }));
        }
        let r = check(&mut s, json!([[224, 192, 0], [100, 192, 96]]));
        assert_eq!((codes(&r), r["traps"].as_array().unwrap().len()), (vec!["no_way_back"], 1), "{r}");
        let climb = r["traps"][0]["climb"].as_f64().unwrap();
        assert!((96.0..=104.0).contains(&climb), "{r}");
        assert_eq!((&r["points"][0]["back"], &r["points"][1]["back"]), (&json!(false), &json!(true)), "{r}");
    }

    #[test]
    fn a_way_back_through_a_narrow_window_is_told_and_through_a_wide_one_is_not() {
        for (side, told) in [(24, true), (0, false)] {
            // The passage is 40 over the floor of the first room, 40 or 64 wide.
            let mut s = rooms(40, [700, 64, 44]);
            if side > 0 {
                let jamb = json!({ "min": [512, 160, 40], "max": [528, 160 + side, 152], "material": "custom/metal" });
                ok(&mut s, "create_brush", jamb);
            }
            let r = check(&mut s, json!([[64, 64, 0], [900, 300, 40]]));
            assert_eq!(codes(&r).contains(&"hard_way_back"), told, "{side}: {r}");
            assert_eq!((&r["points"][0]["back"], &r["points"][1]["back"]), (&json!(!told), &json!(true)), "{r}");
            if told {
                let t = &r["traps"][0];
                let here = (&t["why"], &t["climb"], &t["edge_foot"][2], &t["edge_top"][2]);
                assert_eq!(here, (&json!("hard_jumps"), &json!(40.0), &json!(0.0), &json!(40.0)), "{t}");
            }
        }
    }

    #[test]
    fn a_way_back_with_many_jumps_is_told_when_each_of_them_may_fail() {
        // Two crates lead out of the first room: three jumps of 40, each through a window 48 wide or not.
        for (windows, told) in [(1, false), (3, true)] {
            let mut s = rooms(120, [700, 64, 124]);
            for (x, top) in [(384, 40), (448, 80)] {
                let stair = json!({ "min": [x, 0, 0], "max": [x + 64, 384, top], "material": "custom/metal" });
                ok(&mut s, "create_brush", stair);
            }
            for (x, low, high) in [(384, 40, 256), (448, 80, 256), (512, 120, 232)].into_iter().take(windows) {
                for (south, north) in [(if x == 512 { 160 } else { 0 }, 168), (216, if x == 512 { 224 } else { 384 })] {
                    let jamb =
                        json!({ "min": [x, south, low], "max": [x + 8, north, high], "material": "custom/metal" });
                    ok(&mut s, "create_brush", jamb);
                }
            }
            let r = check(&mut s, json!([[64, 64, 0], [900, 300, 120]]));
            assert_eq!(codes(&r).contains(&"hard_way_back"), told, "{windows}: {r}");
            assert_eq!((&r["points"][0]["back"], &r["points"][1]["back"]), (&json!(!told), &json!(true)), "{r}");
        }
    }

    #[test]
    fn nobody_jumps_high_where_there_is_no_room_to_stand() {
        for (ceiling, way) in [(71, "none"), (80, "jump")] {
            let mut s = rooms(34, [64, 64, 4]);
            let slab = json!({ "min": [128, 0, ceiling], "max": [512, 384, ceiling + 16], "material": "custom/metal" });
            ok(&mut s, "create_brush", slab);
            let r = check(&mut s, json!([[400, 192, 0], [800, 192, 34]]));
            let ways = [&r["points"][0]["way"], &r["points"][1]["way"]];
            assert_eq!(ways, [&json!("walk"), &json!(way)], "{ceiling}: {r}");
        }
    }

    #[test]
    fn a_player_crawls_through_a_low_opening() {
        // The passage is 40 high: crouched, and no step higher. Then the same with a sill to jump on.
        for (sill, way) in [(0, "walk"), (32, "jump")] {
            let mut s = rooms(0, [64, 64, 4]);
            for (low, high) in [(0, sill), (sill + 40, 112)] {
                if low < high {
                    let wall = json!({ "min": [512, 160, low], "max": [528, 224, high], "material": "custom/metal" });
                    ok(&mut s, "create_brush", wall);
                }
            }
            let r = check(&mut s, json!([[800, 192, 0]]));
            assert_eq!((&r["points"][0]["way"], &r["points"][0]["back"]), (&json!(way), &json!(true)), "{r}");
        }
    }

    #[test]
    fn a_closed_spawn_room_and_a_cell_apart_are_no_pits() {
        let mut s = rooms(0, [64, 64, 100]);
        // A ledge of 128 x 128 in the corner of the first room, where the player starts.
        ok(&mut s, "create_brush", json!({ "min": [0, 0, 0], "max": [128, 128, 96], "material": "custom/metal" }));
        let r = check(&mut s, json!([[800, 192, 0]]));
        assert_eq!((codes(&r).len(), &r["points"][0]["back"]), (0, &json!(true)), "{r}");
    }

    #[test]
    fn a_teleport_into_an_object_is_told() {
        let mut s = rooms(0, [64, 64, 4]);
        let to = json!({ "classname": "info_teleport_destination", "origin": [800, 300, 0], "keyvalues": { "targetname": "there" } });
        let to = ok(&mut s, "create_entity", to)["id"].clone();
        block(
            &mut s,
            "trigger_teleport",
            [300, 300, 0],
            [364, 364, 64],
            json!({ "spawnflags": "1", "target": "there" }),
        );
        assert!(codes(&check(&mut s, json!([[64, 64, 0]]))).is_empty());
        ok(&mut s, "create_brush", json!({ "min": [780, 280, 0], "max": [820, 320, 40], "material": "custom/metal" }));
        let r = check(&mut s, json!([[64, 64, 0]]));
        assert_eq!(codes(&r), ["teleport_blocked"], "{r}");
        assert!(r["problems"][0]["entity_ids"].as_array().unwrap().contains(&to), "{r}");
    }
}
