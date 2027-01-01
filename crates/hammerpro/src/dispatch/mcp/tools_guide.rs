use hp_app::AppState;
use hp_mcp::protocol::ToolResult;

use super::semantic::*;
use super::tools::{Args, R};

const TOPICS: [(&str, &str); 14] = [
    ("start", include_str!("guide/start.md")),
    ("scale", include_str!("guide/scale.md")),
    ("layout", include_str!("guide/layout.md")),
    ("materials", include_str!("guide/materials.md")),
    ("lighting", include_str!("guide/lighting.md")),
    ("detail", include_str!("guide/detail.md")),
    ("outdoor", include_str!("guide/outdoor.md")),
    ("sound", include_str!("guide/sound.md")),
    ("gameplay", include_str!("guide/gameplay.md")),
    ("mechanisms", include_str!("guide/mechanisms.md")),
    ("optimization", include_str!("guide/optimization.md")),
    ("styles", include_str!("guide/styles.md")),
    ("facility", include_str!("guide/facility.md")),
    ("cave", include_str!("guide/cave.md")),
];

domain! { "help";
    mapping_guide: Read, "Mapping guide",
        "How to make a map that looks made by an experienced mapper: the order of the work (start, the default), and \
        short topics with exact sizes (how big a door or a corridor should be), light values, colors, materials, \
        models and habits. Read start before you \
        build anything, then each topic when you reach it.",
        { "topic": choice("Topic (default start).", &TOPICS.map(|t| t.0)) }, [];
}

/// The names between backticks: tools, and assets when they hold a slash.
fn quoted(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

fn mapping_guide(state: &mut AppState, a: &Args<'_>) -> R<ToolResult> {
    let topic = a.opt_enum("topic", &TOPICS.map(|t| t.0))?.unwrap_or_else(|| TOPICS[0].0.to_owned());
    let (_, text) = TOPICS.iter().find(|t| t.0 == topic).ok_or("no such topic")?;
    let mut out = text.trim_end().to_owned();
    let known = |name: &str| {
        let list = if name.ends_with(".mdl") { state.assets.models() } else { state.assets.materials() };
        list.is_empty() || list.iter().any(|e| e.name.eq_ignore_ascii_case(name))
    };
    let absent: Vec<&str> = quoted(text).filter(|n| n.contains('/') && !known(n)).collect();
    if !absent.is_empty() {
        out += &format!("\n\nNot in the content mounted here, choose something else: {}", absent.join(", "));
    }
    if topic == TOPICS[0].0 {
        out += &format!("\n\nTopics: {}", TOPICS.map(|t| t.0).join(", "));
    }
    Ok(ToolResult::text(out))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::semantic_tests::{call, err};
    use super::*;

    #[test]
    fn the_guide_only_names_tools_that_exist() {
        for (topic, text) in TOPICS {
            assert!(text.len() < 5000, "{topic} is too long: {}", text.len());
            for name in quoted(text).filter(|n| !n.contains('/')) {
                assert!(super::super::tools::all_specs().any(|t| t.name == name), "{topic}: no tool {name}");
            }
        }
    }

    #[test]
    fn topics_are_served_one_at_a_time() {
        let mut s = hp_app::testing::test_state();
        let start = call(&mut s, "mapping_guide", json!({})).first_text().to_owned();
        assert!(start.contains("build_layout") && start.ends_with("cave"), "{start}");
        let light = call(&mut s, "mapping_guide", json!({ "topic": "lighting" })).first_text().to_owned();
        assert!(light.contains("_quadratic_attn") && !light.contains("Topics:"));
        assert!(err(&mut s, "mapping_guide", json!({ "topic": "cooking" })).contains("topic"));
    }
}
