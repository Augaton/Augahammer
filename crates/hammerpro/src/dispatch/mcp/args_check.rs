//! What an AI cannot see by itself in the arguments of a call: a wrong value that the tool has no use for, and a
//! right one that it did not look at.

use std::cell::RefCell;
use std::collections::HashSet;

use serde_json::{Value, json};

use super::place_feedback::add_field;
use super::tools::{Outcome, R, all_specs};

thread_local! {
    static READ: RefCell<HashSet<String>> = RefCell::default();
}

/// Called by `Args` each time a tool looks at an argument.
pub(super) fn read(key: &str) {
    READ.with_borrow_mut(|r| {
        if !r.contains(key) {
            r.insert(key.to_owned());
        }
    });
}

pub(super) fn start() {
    READ.with_borrow_mut(HashSet::clear);
}

/// Names the arguments that changed nothing, in the answer of a call that worked.
pub(super) fn finish(args: &Value, mut outcome: Outcome) -> Outcome {
    if let Outcome::Done(r) = &mut outcome
        && !r.is_error
        && let Some(map) = args.as_object()
    {
        let given = map.iter().filter(|(_, v)| !v.is_null()).map(|(k, _)| k.as_str());
        let ignored: Vec<&str> = READ.with_borrow(|read| given.filter(|k| !read.contains(*k)).collect());
        if !ignored.is_empty() {
            add_field(r, "ignored_arguments", json!(ignored));
        }
    }
    outcome
}

/// The first argument that does not have the type, the range or the choices of the schema. The tool itself checks the
/// ones it uses, and what is inside lists and objects.
pub(super) fn wrong(name: &str, args: &Value) -> R<()> {
    let (Some(spec), Some(given)) = (all_specs().find(|s| s.name == name), args.as_object()) else { return Ok(()) };
    if given.is_empty() {
        return Ok(());
    }
    let schema = (spec.schema)();
    given.iter().filter(|(_, v)| !v.is_null()).try_for_each(|(k, v)| fits(k, &schema["properties"][k.as_str()], v))
}

fn fits(key: &str, schema: &Value, v: &Value) -> R<()> {
    if let Some(choices) = schema["enum"].as_array() {
        let word = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        let choices: Vec<String> =
            choices.iter().map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_owned)).collect();
        let known = choices.iter().any(|c| c.eq_ignore_ascii_case(word.trim()));
        return if known { Ok(()) } else { Err(format!("{key} must be one of: {}", choices.join(", "))) };
    }
    let kind = schema["type"].as_str().unwrap_or_default();
    let (ok, what) = match kind {
        "boolean" => (v.is_boolean(), "true or false"),
        "string" => (v.is_string(), "a string"),
        "array" => (v.is_array(), "an array"),
        "object" => (v.is_object(), "an object"),
        "integer" | "number" => {
            let n = v.as_f64().filter(|n| n.is_finite() && (kind == "number" || n.fract() == 0.0));
            let (min, max) = (schema["minimum"].as_f64(), schema["maximum"].as_f64());
            let inside = n.is_some_and(|n| min.is_none_or(|m| n >= m) && max.is_none_or(|m| n <= m));
            let article = if kind == "integer" { "an integer" } else { "a number" };
            return match (inside, min, max) {
                (true, ..) => Ok(()),
                (_, Some(_), Some(_)) => {
                    Err(format!("{key} must be {article} from {} to {}", schema["minimum"], schema["maximum"]))
                }
                _ => Err(format!("{key} must be {article}")),
            };
        }
        _ => return Ok(()),
    };
    if ok { Ok(()) } else { Err(format!("{key} must be {what}")) }
}

#[cfg(test)]
mod tests {
    use super::super::semantic_tests::{err, ok};
    use super::*;

    #[test]
    fn an_argument_without_use_is_named() {
        let mut s = hp_app::testing::test_state();
        let r = ok(&mut s, "array_duplicate", json!({ "ids": [3], "count": 2, "offset": [0, 64, 0], "gap": 8 }));
        assert_eq!(r["ignored_arguments"], json!(["gap"]), "{r}");
        let r = ok(&mut s, "array_duplicate", json!({ "ids": [3], "count": 2, "offset": [0, 64, 0], "gap": null }));
        assert!(r.get("ignored_arguments").is_none(), "{r}");
    }

    #[test]
    fn a_wrong_argument_is_refused_even_without_use() {
        let mut s = hp_app::testing::test_state();
        for (gap, needle) in [(json!("x"), "gap must be a number from"), (json!(1e9), "gap must be a number from")] {
            let e = err(&mut s, "array_duplicate", json!({ "ids": [3], "offset": [0, 64, 0], "gap": gap }));
            assert!(e.contains(needle), "{e}");
        }
        for (schema, good, bad) in [
            (json!({ "type": "integer", "minimum": 1, "maximum": 5 }), json!(5.0), json!(1.5)),
            (json!({ "type": "integer" }), json!(-7), json!("7")),
            (json!({ "enum": ["auto", "3"] }), json!(3), json!("4")),
            (json!({ "type": "boolean" }), json!(false), json!(0)),
            (json!({ "type": "array" }), json!([]), json!({})),
            (json!({ "type": ["object", "null"] }), json!(1), Value::Null),
        ] {
            assert!(fits("k", &schema, &good).is_ok(), "{schema}");
            assert!(bad.is_null() || fits("k", &schema, &bad).is_err(), "{schema}");
        }
    }
}
