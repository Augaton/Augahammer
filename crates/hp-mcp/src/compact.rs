//! The short face of the server: a few common tools, a search over all the others, calls in groups and
//! answers without waste. An AI pays for every character it reads, and the full tool list alone is 170,000 tokens.

use serde_json::{Map, Value, json};

use crate::protocol::{Content, ToolResult};
use crate::tools::{ToolKind, ToolSpec};

/// Tools listed with their arguments. The others are reached through `find_tools`.
pub const DIRECT: &[&str] = &[
    "get_map_info",
    "list_entities",
    "get_entity",
    "create_entity",
    "set_entity_keyvalues",
    "create_brush",
    "apply_material",
    "move_objects",
    "delete_objects",
    "search_materials",
    "search_models",
    "screenshot_view",
    "undo",
    "mapping_guide",
    "browse_assets",
    "look_around",
    "review_map",
    "list_instances",
    "use_instance",
];

pub const MAX_CALLS: usize = 50;
/// With `each`, one call of a group runs several times.
pub const MAX_RUNS: usize = 200;
pub const DEFAULT_CHARS: usize = 24_000;
const MIN_CHARS: usize = 1_000;
const MAX_CHARS: usize = 400_000;
const FOUND: usize = 8;
const MAX_FOUND: usize = 40;
const MAX_NAMES: usize = 10;
/// A few descriptions are long pages: the start tells enough for a call.
const MAX_DESCRIPTION: usize = 1200;
/// Above this length the notes of the arguments are cut too: a tool with eighty options is a book.
const MAX_ARGUMENTS: usize = 6000;
const SHORT_NOTE: usize = 90;

pub type Catalog = [(&'static str, ToolSpec)];

const CALL_NOTE: &str = "Each call is {tool, args, each?, fields?}. each: [{...}, ...] repeats the call with each item \
    put over args, and answers a list: ten places for a prop is one call. A string \"$1.id\" in args takes id from \
    the answer of call 1 (\"$2.ids.0\": first of ids in call 2). fields keeps only these paths of the answer, as \
    [\"count\", \"entities.id\"]; cols and rows (same: what every row has) is a list of objects for them. Stops at \
    the first error.";

/// What is shown of an answer that has none of the fields asked for.
const WRONG_FIELDS_CHARS: usize = 800;
/// `arguments` is the word of MCP itself: a client may write it for `args`.
const CALL_KEYS: [&str; 5] = ["tool", "args", "arguments", "each", "fields"];

fn run_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "calls": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_CALLS,
                "items": {
                    "type": "object",
                    "properties": {
                        "tool": { "type": "string" },
                        "args": { "type": "object" },
                        "each": { "type": "array", "items": { "type": "object" } },
                        "fields": { "type": "array", "items": { "type": "string" } },
                    },
                    "required": ["tool"],
                },
            },
            "max_chars": {
                "type": "integer",
                "minimum": MIN_CHARS,
                "maximum": MAX_CHARS,
                "description": format!("Longest answer (default {DEFAULT_CHARS}); longer lists are cut and say so."),
            },
        },
        "required": ["calls"],
    })
}

/// The tool list of the short mode.
pub fn definitions(catalog: &Catalog) -> Vec<Value> {
    let mut out = vec![
        json!({
            "name": "find_tools",
            "description": format!(
                "Search the {} tools of the editor by words (\"displacement noise\", \"lighting preview\"). names gives \
                 the arguments of the tools you want to call; without arguments: the categories.",
                catalog.len()
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "category": { "type": "string" },
                    "names": { "type": "array", "items": { "type": "string" }, "maxItems": MAX_NAMES },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_FOUND },
                    "full": { "type": "boolean" },
                },
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "run_read",
            "description": format!("Call one or more tools that only read. {CALL_NOTE}"),
            "inputSchema": run_schema(),
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "run_edit",
            "description": format!("Call one or more tools of any kind, in order. {CALL_NOTE}"),
            "inputSchema": run_schema(),
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "openWorldHint": false },
        }),
    ];
    out.extend(DIRECT.iter().filter_map(|n| find(catalog, n)).map(|(_, t)| {
        let mut schema = (t.schema)();
        slim(&mut schema);
        let mut annotations = json!({ "readOnlyHint": t.kind == ToolKind::Read, "openWorldHint": false });
        if t.kind != ToolKind::Read {
            annotations["destructiveHint"] = json!(matches!(t.kind, ToolKind::Destructive | ToolKind::Outside));
        }
        json!({ "name": t.name, "description": t.description, "inputSchema": schema, "annotations": annotations })
    }));
    out
}

/// Drops the parts of a schema that tell nothing: the tools check their arguments themselves.
fn slim(schema: &mut Value) {
    match schema {
        Value::Object(m) => {
            m.retain(|k, v| match k.as_str() {
                "additionalProperties" => *v != Value::Bool(false),
                "required" => v.as_array().is_none_or(|a| !a.is_empty()),
                "description" => v != "",
                "minimum" | "maximum" => !v.is_number(),
                "maxItems" => v.as_u64().is_none_or(|n| n < 1000),
                _ => true,
            });
            m.values_mut().for_each(slim);
        }
        Value::Array(a) => a.iter_mut().for_each(slim),
        _ => {}
    }
}

pub fn find<'a>(catalog: &'a Catalog, name: &str) -> Option<&'a (&'static str, ToolSpec)> {
    catalog.iter().find(|(_, t)| t.name == name)
}

fn kind(t: &ToolSpec) -> &'static str {
    match t.kind {
        ToolKind::Read => "read",
        ToolKind::Edit => "edit",
        ToolKind::Destructive => "edit, can remove things",
        ToolKind::Editor => "changes the editor",
        ToolKind::Outside => "acts outside the map",
    }
}

/// The singular of a word, near enough to compare "brushes" with "brush" and "entities" with "entity".
fn stem(word: &str) -> String {
    if let Some(w) = word.strip_suffix("ies").filter(|w| w.len() > 1) {
        return format!("{w}y");
    }
    let plural = ["shes", "ches", "xes", "sses"].iter().any(|e| word.ends_with(e));
    let cut = if plural { 2 } else { usize::from(word.len() > 3 && word.ends_with('s') && !word.ends_with("ss")) };
    word[..word.len() - cut].to_owned()
}

const SMALL_WORDS: &[&str] = &[
    "the", "an", "on", "in", "of", "to", "with", "and", "or", "at", "for", "by", "from", "into", "it", "is", "my",
    "all",
];

fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let text = text.to_lowercase();
    for w in text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1 && !SMALL_WORDS.contains(w)) {
        let w = stem(w);
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// Where a word of the text is `word`, or starts with it, which is worth half: water is not a watermark. A short one
/// must be the whole word: a car is not a carve.
fn word_at(text: &str, word: &str) -> Option<(usize, f64)> {
    let starts = |i: &usize| !text[..*i].chars().next_back().is_some_and(char::is_alphanumeric);
    let whole = |i: &usize| text[*i..].split(|c: char| !c.is_alphanumeric()).next().is_some_and(|w| stem(w) == word);
    let found: Vec<usize> = text.match_indices(word).map(|(i, _)| i).filter(starts).collect();
    let exact = found.iter().copied().find(whole).map(|i| (i, 1.0));
    exact.or_else(|| found.first().filter(|_| word.len() > 3).map(|i| (*i, 0.5)))
}

fn holds(text: &str, word: &str) -> bool {
    word.len() > 3 && text.contains(word) || word_at(text, word).is_some()
}

fn match_score(word: &str, category: &str, t: &ToolSpec, args: &str, choices: &str) -> f64 {
    let parts = t.name.split('_').count() as f64;
    let named = if t.name.split('_').any(|p| stem(p) == word) {
        10.0 + 4.0 / parts
    } else if holds(&t.name.replace('_', " "), word) {
        6.0
    } else if holds(&t.title.to_lowercase(), word) || holds(category, word) {
        5.0
    } else if let Some((_, whole)) = word_at(args, word) {
        3.0 * whole
    } else {
        word_at(choices, word).map_or(0.0, |(_, whole)| 2.0 * whole)
    };
    // The first sentence tells what a tool is for, the rest is details.
    let described = match word_at(&t.description.to_lowercase(), word) {
        Some((i, whole)) if i < 160 => 3.0 * whole,
        Some((_, whole)) => 1.5 * whole,
        None => 0.0,
    };
    named + described
}

/// The tools that fit the words best. A word found in few tools weighs more than a common one.
pub fn search<'a>(catalog: &'a Catalog, query: &str, limit: usize) -> Vec<&'a (&'static str, ToolSpec)> {
    let args: Vec<(String, String)> = catalog
        .iter()
        .map(|(_, t)| {
            let schema = (t.schema)();
            (arg_names(&schema).join(" ").replace('_', " "), choices(&schema).join(" ").replace('_', " "))
        })
        .collect();
    let mut total = vec![0.0f64; catalog.len()];
    for word in words(query) {
        let scores: Vec<f64> =
            catalog.iter().zip(&args).map(|((c, t), (a, e))| match_score(&word, c, t, a, e)).collect();
        let hits = scores.iter().filter(|s| **s > 0.0).count().max(1);
        let weight = (1.0 + catalog.len() as f64 / hits as f64).ln();
        for (t, s) in total.iter_mut().zip(&scores) {
            *t += s * weight;
        }
    }
    let mut order: Vec<usize> = (0..catalog.len()).filter(|i| total[*i] > 0.0).collect();
    order.sort_by(|a, b| total[*b].total_cmp(&total[*a]).then(a.cmp(b)));
    order.into_iter().take(limit).map(|i| &catalog[i]).collect()
}

fn arg_names(schema: &Value) -> Vec<String> {
    schema.get("properties").and_then(Value::as_object).map(|p| p.keys().cloned().collect()).unwrap_or_default()
}

/// The words that the arguments take, those of their own fields too: kinds, modes, shapes.
fn choices(schema: &Value) -> Vec<&str> {
    match schema {
        Value::Object(all) => all
            .iter()
            .flat_map(|(k, v)| match v.as_array().filter(|_| k == "enum") {
                Some(list) => list.iter().filter_map(Value::as_str).collect(),
                None => choices(v),
            })
            .collect(),
        Value::Array(all) => all.iter().flat_map(choices).collect(),
        _ => Vec::new(),
    }
}

fn is_required(schema: &Value, name: &str) -> bool {
    schema.get("required").and_then(Value::as_array).is_some_and(|r| r.iter().any(|v| v == name))
}

fn number(v: &Value) -> String {
    v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e15).map_or_else(|| v.to_string(), |f| (f as i64).to_string())
}

fn type_text(s: &Value, depth: u32) -> String {
    if let Some(e) = s.get("enum").and_then(Value::as_array) {
        return e.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect::<Vec<_>>().join("|");
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(any) = s.get(key).and_then(Value::as_array) {
            return any.iter().map(|v| type_text(v, depth)).collect::<Vec<_>>().join(" or ");
        }
    }
    let range = |name: &str| match (s.get("minimum"), s.get("maximum")) {
        (Some(a), Some(b)) if b.as_f64().is_some_and(|b| b < 1e9) => format!("{name} {}..{}", number(a), number(b)),
        _ => name.to_owned(),
    };
    match s.get("type").and_then(Value::as_str) {
        Some("integer") => range("int"),
        Some("number") => range("num"),
        Some("boolean") => "bool".to_owned(),
        Some("string") => "str".to_owned(),
        Some("array") => {
            let item = s.get("items").map_or_else(|| "any".to_owned(), |i| type_text(i, depth));
            match (s.get("minItems").and_then(Value::as_u64), s.get("maxItems").and_then(Value::as_u64)) {
                (Some(a), Some(b)) if a == b => format!("[{item}; {a}]"),
                _ => format!("[{item}]"),
            }
        }
        Some("object") => match s.get("properties").and_then(Value::as_object) {
            Some(p) if depth > 0 => {
                let args: Vec<String> = p.iter().map(|(k, v)| arg_text(s, k, v, depth - 1)).collect();
                format!("{{{}}}", args.join(", "))
            }
            Some(_) => "object".to_owned(),
            None => match s.get("additionalProperties").filter(|a| a.is_object()) {
                Some(a) => format!("{{key: {}}}", type_text(a, depth)),
                None => "object".to_owned(),
            },
        },
        _ => "any".to_owned(),
    }
}

fn arg_text(owner: &Value, name: &str, schema: &Value, depth: u32) -> String {
    format!("{name}{}: {}", if is_required(owner, name) { "*" } else { "" }, type_text(schema, depth))
}

/// One line: `create_pipe(points*: [[num; 3]], sides: int 5..48)`. A star marks a required argument.
pub fn signature(t: &ToolSpec) -> String {
    let schema = (t.schema)();
    let args: Vec<String> = schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|p| p.iter().map(|(k, v)| arg_text(&schema, k, v, 1)).collect())
        .unwrap_or_default();
    format!("{}({})", t.name, args.join(", "))
}

fn describe_args(out: &mut String, schema: &Value, indent: usize, max_note: usize) {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else { return };
    for (name, s) in props {
        let inner = if s.get("type") == Some(&json!("array")) { s.get("items").unwrap_or(s) } else { s };
        let nested = indent < 3 && inner.get("properties").is_some();
        let text = arg_text(schema, name, s, u32::from(!nested));
        let note = cut_text(s.get("description").and_then(Value::as_str).unwrap_or(""), max_note);
        let sep = if note.is_empty() { "" } else { " - " };
        out.push_str(&format!("{}{text}{sep}{note}\n", "  ".repeat(indent + 1)));
        if nested {
            describe_args(out, inner, indent + 1, max_note);
        }
    }
}

fn describe(category: &str, t: &ToolSpec, full: bool) -> String {
    let long = !full && t.description.chars().count() > MAX_DESCRIPTION;
    let text = if long { cut_text(t.description, MAX_DESCRIPTION) } else { t.description.to_owned() };
    let schema = (t.schema)();
    let mut args = String::new();
    describe_args(&mut args, &schema, 0, usize::MAX);
    let many = !full && args.len() > MAX_ARGUMENTS;
    if many {
        args.clear();
        describe_args(&mut args, &schema, 0, SHORT_NOTE);
    }
    let more = if long || many { " [cut: full true gives all]" } else { "" };
    let mut out = format!("{} [{}; {category}] {text}{more}\n{args}", t.name, kind(t));
    if let Some(example) = crate::examples::of(t.name) {
        out.push_str(&format!("  Example: {example}\n"));
    }
    out
}

fn cut_text(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}...", text[..i].trim_end()),
        None => text.to_owned(),
    }
}

fn summary(category: &str, t: &ToolSpec) -> String {
    let schema = (t.schema)();
    let args: Vec<String> =
        arg_names(&schema).into_iter().map(|a| if is_required(&schema, &a) { format!("{a}*") } else { a }).collect();
    format!(
        "{} [{}; {category}] {} Args: {}\n",
        t.name,
        kind(t),
        cut_text(t.description, 160),
        if args.is_empty() { "none".to_owned() } else { cut_text(&args.join(", "), 160) }
    )
}

pub fn find_tools(catalog: &Catalog, args: &Value) -> ToolResult {
    let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let full = args.get("full").and_then(Value::as_bool).unwrap_or(false);
    if let Some(names) = args.get("names").and_then(Value::as_array).filter(|n| !n.is_empty()) {
        let mut out = String::new();
        for name in names.iter().filter_map(Value::as_str).take(MAX_NAMES) {
            match find(catalog, name.trim()) {
                Some((c, t)) => out.push_str(&describe(c, t, full)),
                None => out.push_str(&format!("{}\n", unknown(catalog, name))),
            }
        }
        return ToolResult::text(format!("* = required\n{}", out.trim_end()));
    }
    let limit = args.get("limit").and_then(Value::as_u64).map_or(FOUND, |n| (n as usize).clamp(1, MAX_FOUND));
    let category = text("category").map(str::to_lowercase);
    if let Some(query) = text("query") {
        if let Some((c, t)) = find(catalog, query) {
            return ToolResult::text(format!("* = required\n{}", describe(c, t, full).trim_end()));
        }
        let pool = if category.is_some() { catalog.len() } else { limit };
        let found: String = search(catalog, query, pool)
            .into_iter()
            .filter(|(c, _)| category.as_deref().is_none_or(|w| w == *c))
            .take(limit)
            .map(|(c, t)| summary(c, t))
            .collect();
        return if found.is_empty() {
            ToolResult::text(format!("Nothing found for \"{query}\". {}", categories(catalog)))
        } else {
            ToolResult::text(format!("* = required. names: [...] gives types and details.\n{}", found.trim_end()))
        };
    }
    if let Some(category) = category {
        let names: Vec<&str> = catalog.iter().filter(|(c, _)| *c == category).map(|(_, t)| t.name).collect();
        return if names.is_empty() {
            ToolResult::error(format!("find_tools: no category \"{category}\". {}", categories(catalog)))
        } else {
            ToolResult::text(format!("{category}: {}", names.join(", ")))
        };
    }
    ToolResult::text(categories(catalog))
}

fn categories(catalog: &Catalog) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for (c, _) in catalog {
        match counts.iter_mut().find(|(n, _)| n == c) {
            Some((_, n)) => *n += 1,
            None => counts.push((c, 1)),
        }
    }
    let list: Vec<String> = counts.iter().map(|(c, n)| format!("{c} ({n})")).collect();
    format!("Categories: {}", list.join(", "))
}

fn unknown(catalog: &Catalog, name: &str) -> String {
    if ["run_read", "run_edit"].contains(&name) {
        return format!("{name} is called directly, not in a group");
    }
    let close: Vec<&str> = search(catalog, name, 5).into_iter().map(|(_, t)| t.name).collect();
    let hint =
        if close.is_empty() { "search with find_tools".to_owned() } else { format!("close: {}", close.join(", ")) };
    format!("no tool \"{name}\" ({hint})")
}

/// Tools that change the map only when this argument asks for it.
pub const ON_REQUEST: &[(&str, &str)] = &[
    ("audit_lights", "fix"),
    ("check_areaportals", "fix"),
    ("find_floating_objects", "fix"),
    ("optimize_map", "apply"),
    ("suggest_areaportals", "apply"),
    ("suggest_cubemaps", "apply"),
    ("suggest_func_detail", "apply"),
    ("suggest_hint_brushes", "apply"),
];

/// Whether a tool changes nothing with these arguments. Anything else than a plain no is taken for a yes.
fn only_reads(spec: &ToolSpec, args: &Value) -> bool {
    let no = |v: &Value| v.is_null() || *v == json!(false) || *v == json!("none");
    let asks = |key: &str| args.get(key).is_some_and(|v| !no(v));
    spec.kind == ToolKind::Read || ON_REQUEST.iter().any(|(tool, key)| *tool == spec.name && !asks(key))
}

/// The arguments of every run of a call: `args` alone, or with those of each item of `each` put over them.
fn runs_of(call: &Value) -> Result<Vec<Value>, &'static str> {
    let given = |keys: &[&str]| keys.iter().find_map(|k| call.get(*k)).filter(|v| !v.is_null());
    let args = match given(&["args", "arguments"]) {
        None => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(_) => return Err("args must be an object"),
    };
    let Some(each) = given(&["each"]) else { return Ok(vec![Value::Object(args)]) };
    let wrong = "each must be a list of objects, the arguments that change from one run to the next";
    let items = each.as_array().filter(|a| !a.is_empty()).ok_or(wrong)?;
    let run = |item: &Value| {
        let mut all = args.clone();
        all.extend(item.as_object().ok_or(wrong)?.clone());
        Ok(Value::Object(all))
    };
    items.iter().map(run).collect()
}

const FIND_TOOLS: &str = "find_tools";

/// A call of a group, checked.
struct Planned<'a> {
    /// None: find_tools, which is no tool of the window.
    spec: Option<&'a ToolSpec>,
    runs: Vec<Value>,
    /// Its answer is a list, whatever its length.
    each: bool,
    fields: Vec<String>,
}

/// Runs the calls of `run_read` and `run_edit`. `call` reaches the window.
pub fn run(
    catalog: &Catalog,
    name: &str,
    arguments: &Value,
    mut call: impl FnMut(&'static str, Value) -> ToolResult,
) -> ToolResult {
    let read_only = name == "run_read";
    let Some(calls) = arguments.get("calls").and_then(Value::as_array).filter(|c| !c.is_empty()) else {
        return ToolResult::error(format!("{name}: calls must be a list of {{tool, args}}"));
    };
    if calls.len() > MAX_CALLS {
        return ToolResult::error(format!("{name}: at most {MAX_CALLS} calls at a time (got {})", calls.len()));
    }
    let mut plan = Vec::with_capacity(calls.len());
    for (i, c) in calls.iter().enumerate() {
        let n = i + 1;
        let Some(tool) = c.get("tool").and_then(Value::as_str) else {
            return ToolResult::error(format!("{name}: call {n} has no tool"));
        };
        let spec = find(catalog, tool).map(|(_, spec)| spec);
        if spec.is_none() && tool != FIND_TOOLS {
            return ToolResult::error(format!("{name}: call {n}: {}", unknown(catalog, tool)));
        }
        if let Some(k) = c.as_object().and_then(|o| o.keys().find(|k| !CALL_KEYS.contains(&k.as_str()))) {
            return ToolResult::error(format!(
                "{name}: call {n}: unknown key {k:?} (a call is {{tool, args, each, fields}})"
            ));
        }
        let runs = match runs_of(c) {
            Ok(runs) => runs,
            Err(e) => return ToolResult::error(format!("{name}: call {n}: {e}")),
        };
        if read_only && spec.is_some_and(|s| !runs.iter().all(|args| only_reads(s, args))) {
            return ToolResult::error(format!("{name}: call {n}: {tool} does not only read, use run_edit"));
        }
        let fields: Vec<String> = match c.get("fields") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Some(_) => return ToolResult::error(format!("{name}: call {n}: fields must be a list of paths")),
        };
        plan.push(Planned { spec, runs, each: c.get("each").is_some_and(|e| !e.is_null()), fields });
    }
    let runs: usize = plan.iter().map(|p| p.runs.len()).sum();
    if runs > MAX_RUNS {
        return ToolResult::error(format!("{name}: at most {MAX_RUNS} runs at a time with each (got {runs})"));
    }
    let max = arguments
        .get("max_chars")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_CHARS, |n| (n as usize).clamp(MIN_CHARS, MAX_CHARS));
    let share = (max / plan.len()).max(MIN_CHARS);
    let alone = plan.len() == 1;
    let total = plan.len();
    let mut answers: Vec<Value> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut images: Vec<Content> = Vec::new();
    for (i, Planned { spec, runs, each, fields }) in plan.into_iter().enumerate() {
        let tool = spec.map_or(FIND_TOOLS, |s| s.name);
        let label = |state: &str| if alone { String::new() } else { format!("{} {tool}{state}: ", i + 1) };
        let (mut done, of) = (Vec::new(), runs.len());
        for mut args in runs {
            let result = match fill(&mut args, &answers) {
                Ok(()) if spec.is_none() => find_tools(catalog, &args),
                Ok(()) => call(tool, args),
                Err(e) => ToolResult::error(format!("{tool}: {e}")),
            };
            if result.is_error {
                let item = if each { format!("item {} of {of} of each: ", done.len() + 1) } else { String::new() };
                if !done.is_empty() {
                    lines.push(format!("{}{}", label(""), answer_text(Value::Array(done), &fields, share)));
                }
                let left = total - i - 1;
                let rest = if left > 0 { format!("\n{left} more calls were not run.") } else { String::new() };
                let usage = spec.map_or_else(|| tool.to_owned(), |s| cut_text(&signature(s), 600));
                let example = crate::examples::of(tool).map_or_else(String::new, |e| format!("\nExample: {e}"));
                let why = result.first_text();
                lines.push(format!("{}{item}{why}\nUsage: {usage}{example}{rest}", label(" failed")));
                let mut out = ToolResult::error(lines.join("\n"));
                out.content.extend(images);
                return out;
            }
            images.extend(result.content.iter().filter(|c| matches!(c, Content::Image { .. })).cloned());
            done.push(value_of(&result));
        }
        let answer = if each { Value::Array(done) } else { done.remove(0) };
        lines.push(format!("{}{}", label(""), answer_text(answer.clone(), &fields, share)));
        answers.push(answer);
    }
    let mut out = ToolResult::text(lines.join("\n"));
    out.content.extend(images);
    out
}

fn value_of(result: &ToolResult) -> Value {
    result
        .structured
        .clone()
        .or_else(|| serde_json::from_str(result.first_text()).ok())
        .unwrap_or_else(|| Value::String(result.first_text().to_owned()))
}

/// The short form of an answer of the window: once, not twice, and within the default length.
pub fn shorten(result: ToolResult) -> ToolResult {
    if result.is_error {
        return ToolResult { structured: None, ..result };
    }
    let text = answer_text(value_of(&result), &[], DEFAULT_CHARS);
    let mut content = vec![Content::Text(text)];
    content.extend(result.content.into_iter().filter(|c| matches!(c, Content::Image { .. })));
    ToolResult { content, structured: None, is_error: false }
}

fn answer_text(value: Value, fields: &[String], mut max: usize) -> String {
    let mut note = String::new();
    let value = if fields.is_empty() || value.is_string() {
        value
    } else {
        let paths: Vec<Vec<&str>> = fields.iter().map(|f| f.split('.').collect()).collect();
        let slices: Vec<&[&str]> = paths.iter().map(Vec::as_slice).collect();
        let mut kept = pick(&value, &slices);
        // Many answers leave out what they have nothing to say about: only a path that stops halfway, or an answer
        // without any of the fields, is a mistake.
        let nothing = !paths.iter().any(|p| reaches(&value, p));
        let halfway = |p: &[&str]| !reaches(&value, p) && reaches(&value, &p[..1]);
        if let Some((wrong, _)) = fields.iter().zip(&paths).find(|(_, p)| nothing || halfway(p)) {
            note = format!("\n[no field \"{wrong}\", the answer has: {}]", paths_of(&value).join(", "));
        }
        // The call was carried out: what it made must not be lost for a wrong name.
        if nothing {
            max = max.min(WRONG_FIELDS_CHARS);
            kept = value;
        }
        kept
    };
    fit(tidy(value), max) + &note
}

/// Whether a path names something: an empty list holds any path.
fn reaches(value: &Value, path: &[&str]) -> bool {
    let Some((first, rest)) = path.split_first() else { return true };
    match value {
        Value::Array(a) => a.is_empty() || a.iter().any(|v| reaches(v, path)),
        Value::Object(o) => o.get(*first).is_some_and(|v| reaches(v, rest)),
        _ => false,
    }
}

/// The fields of an answer, and those of the objects in its lists.
fn paths_of(value: &Value) -> Vec<String> {
    fn first(v: &Value) -> Option<&Map<String, Value>> {
        v.as_object().or_else(|| v.as_array()?.first()?.as_object())
    }
    let Some(o) = first(value) else { return Vec::new() };
    let below = |k: &String, v: &Value| -> Vec<String> {
        match v.as_array().and_then(|_| first(v)) {
            Some(inner) => inner
                .iter()
                .flat_map(|(x, y)| match y.as_object().filter(|m| !m.is_empty()) {
                    Some(m) => m.keys().map(|z| format!("{k}.{x}.{z}")).collect(),
                    None => vec![format!("{k}.{x}")],
                })
                .collect(),
            None => vec![k.clone()],
        }
    };
    o.iter().flat_map(|(k, v)| below(k, v)).take(60).collect()
}

fn pick(value: &Value, paths: &[&[&str]]) -> Value {
    if paths.iter().any(|p| p.is_empty()) {
        return value.clone();
    }
    match value {
        Value::Array(a) => Value::Array(a.iter().map(|v| pick(v, paths)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .filter_map(|(k, v)| {
                    let rest: Vec<&[&str]> = paths.iter().filter(|p| p[0] == k).map(|p| &p[1..]).collect();
                    (!rest.is_empty()).then(|| (k.clone(), pick(v, &rest)))
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Replaces every argument that is exactly `$<call>.<path>` by that part of an earlier answer.
fn fill(value: &mut Value, answers: &[Value]) -> Result<(), String> {
    match value {
        Value::Array(a) => a.iter_mut().try_for_each(|v| fill(v, answers)),
        Value::Object(o) => o.values_mut().try_for_each(|v| fill(v, answers)),
        Value::String(s) => {
            let Some((n, path)) = reference(s) else { return Ok(()) };
            let found =
                answers.get(n.wrapping_sub(1)).ok_or_else(|| format!("{s}: call {n} is not before this one"))?;
            *value = part(found, &path).ok_or_else(|| format!("{s}: the answer of call {n} has no such part"))?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// What a path names. In a list, a number is one item and a name is that part of every item.
fn part(value: &Value, path: &[&str]) -> Option<Value> {
    let Some((first, rest)) = path.split_first() else { return Some(value.clone()) };
    let Value::Array(items) = value else { return part(value.get(first)?, rest) };
    if let Ok(i) = first.parse::<usize>() {
        return part(items.get(i)?, rest);
    }
    let all: Vec<Value> = items.iter().filter_map(|v| part(v, path)).collect();
    (!all.is_empty()).then_some(Value::Array(all))
}

fn reference(text: &str) -> Option<(usize, Vec<&str>)> {
    let mut parts = text.strip_prefix('$')?.split('.');
    let n = parts.next().filter(|p| p.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()?;
    let path: Vec<&str> = parts.collect();
    let plain = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    path.iter().all(plain).then_some((n, path))
}

/// Numbers without rounding noise, and lists of similar objects as one header and rows.
fn tidy(value: Value) -> Value {
    match value {
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            let r = (f * 1e6).round() / 1e6;
            if f.abs() < 1e-9 {
                json!(0)
            } else if f.abs() < 1e-3 || f.abs() >= 1e9 {
                Value::Number(n)
            } else if r.fract() == 0.0 {
                json!(r as i64)
            } else {
                json!(r)
            }
        }
        Value::Array(a) => table(a.into_iter().map(tidy).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, tidy(v))).collect()),
        other => other,
    }
}

const TABLE_ROWS: usize = 4;

fn table(items: Vec<Value>) -> Value {
    if items.len() < TABLE_ROWS || !items.iter().all(Value::is_object) {
        return Value::Array(items);
    }
    let mut cols: Vec<String> = Vec::new();
    for k in items.iter().filter_map(Value::as_object).flat_map(Map::keys) {
        if !cols.contains(k) {
            cols.push(k.clone());
        }
    }
    let same = items.iter().filter_map(Value::as_object).map(Map::len).sum::<usize>();
    if cols.len() * items.len() > same * 2 {
        return Value::Array(items);
    }
    let mut rows: Vec<Vec<Value>> = items
        .into_iter()
        .map(|mut v| cols.iter().map(|c| v.get_mut(c).map_or(Value::Null, Value::take)).collect())
        .collect();
    flatten(&mut cols, &mut rows);
    let same: Vec<bool> = (0..cols.len()).map(|i| rows.iter().all(|r| r[i] == rows[0][i])).collect();
    if same.iter().all(|s| *s == same[0]) {
        return json!({ "cols": cols, "rows": rows });
    }
    let pick = |list: Vec<Value>, kept: bool| list.into_iter().zip(&same).filter(move |(_, s)| **s == kept);
    let shared = cols.iter().cloned().zip(rows[0].clone()).zip(&same).filter(|(_, s)| **s).map(|(x, _)| x);
    let shared: Map<String, Value> = shared.collect();
    let rows: Vec<Vec<Value>> = rows.into_iter().map(|r| pick(r, false).map(|(v, _)| v).collect()).collect();
    let cols: Vec<&String> = cols.iter().zip(&same).filter(|(_, s)| !**s).map(|(c, _)| c).collect();
    json!({ "same": shared, "cols": cols, "rows": rows })
}

/// A column of objects that all have the same keys becomes a column per key: `bounds.max`, `bounds.min`.
fn flatten(cols: &mut Vec<String>, rows: &mut [Vec<Value>]) {
    let mut i = 0;
    while i < cols.len() {
        let keys: Vec<String> = rows[0][i].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        let alike = |v: &Value| v.as_object().is_some_and(|o| o.keys().eq(&keys));
        if keys.is_empty() || keys.iter().any(|k| k == "rows") || !rows.iter().all(|r| alike(&r[i])) {
            i += 1;
            continue;
        }
        for row in rows.iter_mut() {
            let mut cell = row[i].take();
            row.splice(i..=i, keys.iter().map(|k| cell[k].take()));
        }
        let name = cols[i].clone();
        cols.splice(i..=i, keys.iter().map(|k| format!("{name}.{k}")));
    }
}

/// The text of a value in at most about `max` characters: the longest list or text is cut first.
fn fit(mut value: Value, max: usize) -> String {
    if let Value::String(s) = &value {
        let total = s.chars().count();
        return if total > max {
            format!("{}\n[cut: {max} of {total} characters; ask for less, or raise max_chars]", cut_text(s, max))
        } else {
            s.clone()
        };
    }
    let mut cuts: Vec<(String, usize)> = Vec::new();
    let mut text = value.to_string();
    for _ in 0..64 {
        if text.len() <= max {
            break;
        }
        let ratio = max as f64 / text.len() as f64 * 0.95;
        let Some((path, before)) = cut_longest(&mut value, ratio) else { break };
        if !cuts.iter().any(|(p, _)| *p == path) {
            cuts.push((path, before));
        }
        text = value.to_string();
    }
    if cuts.is_empty() {
        return text;
    }
    let list: Vec<String> = cuts.iter().map(|(p, n)| format!("{p} had {n}")).collect();
    format!("{text}\n[cut: {}; use fields, a filter, limit and offset, or max_chars]", list.join(", "))
}

fn cut_longest(value: &mut Value, ratio: f64) -> Option<(String, usize)> {
    let keep = |n: usize| ((n as f64 * ratio) as usize).clamp(1, n - 1);
    match value {
        Value::Array(a) if a.len() >= TABLE_ROWS => {
            let n = a.len();
            a.truncate(keep(n));
            Some((String::new(), n))
        }
        Value::Array(a) => {
            let (i, v) = a.iter_mut().enumerate().max_by_key(|(_, v)| v.to_string().len())?;
            cut_longest(v, ratio).map(|(p, n)| (join(&i.to_string(), &p), n))
        }
        Value::Object(o) => {
            let (k, v) = o.iter_mut().max_by_key(|(_, v)| v.to_string().len())?;
            cut_longest(v, ratio).map(|(p, n)| (join(k, &p), n))
        }
        Value::String(s) if s.len() > 200 => {
            let n = s.chars().count();
            *s = cut_text(s, keep(n));
            Some((String::new(), n))
        }
        _ => None,
    }
}

fn join(head: &str, tail: &str) -> String {
    if tail.is_empty() { head.to_owned() } else { format!("{head}.{tail}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<(&'static str, ToolSpec)> {
        let window = crate::tools::EDITOR_TOOLS.iter().map(|t| ("map", *t));
        window.chain(crate::tools::BRIDGE_TOOLS.iter().map(|t| ("windows", *t))).collect()
    }

    fn text(r: &ToolResult) -> &str {
        r.first_text()
    }

    #[test]
    fn the_short_list_is_short_and_calls_by_group() {
        let list = definitions(&catalog());
        let size = serde_json::to_string(&list).unwrap().len();
        assert!(size < 16_000, "{size} characters");
        let read = list.iter().find(|t| t["name"] == "run_read").unwrap();
        assert_eq!(read["annotations"]["readOnlyHint"], true);
        let edit = list.iter().find(|t| t["name"] == "run_edit").unwrap();
        assert_eq!(edit["annotations"]["destructiveHint"], true);
    }

    #[test]
    fn the_search_finds_and_explains() {
        let c = catalog();
        assert_eq!(search(&c, "create a brush", 1)[0].1.name, "create_brush");
        assert_eq!(search(&c, "screenshots", 1)[0].1.name, "screenshot_view");
        assert_eq!(search(&c, "list the entities", 1)[0].1.name, "list_entities");
        assert_eq!(
            (word_at("a watermark", "water"), word_at("watermark, water", "water")),
            (Some((2, 0.5)), Some((11, 1.0)))
        );
        assert_eq!((word_at("carve", "car"), word_at("the underwater", "water")), (None, None));
        let doc = find_tools(&c, &json!({ "names": ["create_brush", "creat_brush"] }));
        assert!(text(&doc).contains("min*: [num; 3]"), "{}", text(&doc));
        assert!(text(&doc).contains("Example: {\"min\":["), "{}", text(&doc));
        assert!(text(&doc).contains("no tool \"creat_brush\" (close: create_brush"), "{}", text(&doc));
        assert!(text(&find_tools(&c, &json!({}))).contains("map (27)"));
        assert!(find_tools(&c, &json!({ "category": "nope" })).is_error);

        let mut many = *find(&c, "undo").map(|(_, t)| t).unwrap();
        many.schema = || {
            let props: Map<String, Value> = (0..80)
                .map(|i| {
                    (format!("option_{i}"), json!({ "type": "boolean", "description": "what it does ".repeat(20) }))
                })
                .collect();
            json!({ "type": "object", "properties": props })
        };
        let wide = [("map", many)];
        let short = find_tools(&wide, &json!({ "names": ["undo"] }));
        assert!(text(&short).contains("option_79") && text(&short).contains("full true"), "{}", text(&short));
        let whole = find_tools(&wide, &json!({ "names": ["undo"], "full": true }));
        assert!(text(&short).len() * 2 < text(&whole).len() && !text(&whole).contains("..."));

        let mut long = *find(&c, "undo").map(|(_, t)| t).unwrap();
        long.description = Box::leak("word ".repeat(1000).into_boxed_str());
        let c = [("map", long)];
        let short = find_tools(&c, &json!({ "names": ["undo"] }));
        assert!(text(&short).len() < 1500 && text(&short).contains("full true"), "{}", text(&short));
        assert!(text(&find_tools(&c, &json!({ "names": ["undo"], "full": true }))).len() > 4900);
    }

    #[test]
    fn calls_use_earlier_answers() {
        let c = catalog();
        let calls = json!({ "calls": [
            { "tool": "create_entity", "args": { "classname": "light" } },
            { "tool": "move_objects", "args": { "ids": ["$1.id"], "delta": "$1.list.1" } },
        ]});
        let mut seen = Vec::new();
        let r = run(&c, "run_edit", &calls, |name, args| {
            seen.push((name, args));
            ToolResult::json(json!({ "id": 7, "list": [[1, 2, 3], [4, 5, 6]] }))
        });
        assert!(!r.is_error, "{}", text(&r));
        assert_eq!(seen[1], ("move_objects", json!({ "ids": [7], "delta": [4, 5, 6] })));
        assert!(text(&r).starts_with("1 create_entity: {") && text(&r).contains("\n2 move_objects: {"));
    }

    #[test]
    fn each_repeats_a_call() {
        let c = catalog();
        let place = |x: i64| json!({ "origin": [x, 0, 0] });
        let calls = json!({ "calls": [
            { "tool": "create_entity", "args": { "classname": "light", "origin": [0, 0, 0] },
              "each": [place(1), place(2), place(3), { "classname": "info_target" }] },
            { "tool": "move_objects", "args": { "ids": "$1.id", "offset": "$1.1.origin" } },
        ]});
        let mut seen = Vec::new();
        let r = run(&c, "run_edit", &calls, |_, args| {
            seen.push(args.clone());
            ToolResult::json(json!({ "id": seen.len(), "origin": args["origin"] }))
        });
        assert!(!r.is_error, "{}", text(&r));
        assert_eq!(seen[1], json!({ "classname": "light", "origin": [2, 0, 0] }), "the item goes over args");
        assert_eq!(seen[3], json!({ "classname": "info_target", "origin": [0, 0, 0] }));
        assert_eq!(seen[4], json!({ "ids": [1, 2, 3, 4], "offset": [2, 0, 0] }), "a name in a list: of every item");
        let table = r#"1 create_entity: {"cols":["id","origin"],"rows":[[1,[1,0,0]],[2,[2,0,0]]"#;
        assert!(text(&r).starts_with(table), "the keys come once: {}", text(&r));

        let mut count = 0;
        let r = run(&c, "run_edit", &calls, |_, _| {
            count += 1;
            if count < 3 { ToolResult::json(json!({ "id": count })) } else { ToolResult::error("no room") }
        });
        let t = text(&r);
        assert!(r.is_error && count == 3, "{t}");
        assert!(t.starts_with(r#"1 create_entity: [{"id":1},{"id":2}]"#), "what was made is told: {t}");
        assert!(t.contains("item 3 of 4 of each: no room") && t.contains("1 more calls were not run"), "{t}");

        for (each, why) in [
            (json!([]), "each must be a list"),
            (json!({ "id": 1 }), "each must be a list"),
            (json!([1]), "each must be a list"),
            (json!(vec![json!({}); MAX_RUNS + 1]), "at most 200 runs"),
        ] {
            let calls = json!({ "calls": [{ "tool": "get_entity", "args": { "id": 1 }, "each": each }] });
            let r = run(&c, "run_read", &calls, |_, _| panic!("nothing may run"));
            assert!(r.is_error && text(&r).contains(why), "{}", text(&r));
        }
        let one = json!({ "calls": [{ "tool": "get_entity", "each": [{ "id": 4 }] }] });
        assert_eq!(text(&run(&c, "run_read", &one, |_, args| ToolResult::json(args))), r#"[{"id":4}]"#);
    }

    #[test]
    fn the_search_works_in_a_group() {
        let calls = json!({ "calls": [
            { "tool": "find_tools", "args": { "names": ["undo"] } }, { "tool": "get_map_info" },
        ]});
        let r = run(&catalog(), "run_read", &calls, |name, _| {
            assert_eq!(name, "get_map_info", "the window does not know find_tools");
            ToolResult::json(json!({ "ok": true }))
        });
        assert!(!r.is_error && text(&r).starts_with("1 find_tools: ") && text(&r).contains("undo ["), "{}", text(&r));
    }

    #[test]
    fn an_error_stops_the_group_and_shows_the_usage() {
        let c = catalog();
        let calls = json!({ "calls": [
            { "tool": "get_map_info" }, { "tool": "get_entity", "args": { "id": "$3.id" } }, { "tool": "get_selection" },
        ]});
        let mut count = 0;
        let r = run(&c, "run_read", &calls, |_, _| {
            count += 1;
            ToolResult::json(json!({ "ok": true }))
        });
        assert!(r.is_error);
        assert_eq!(count, 1, "nothing runs after the error");
        let t = text(&r);
        assert!(t.contains("call 3 is not before this one") && t.contains("Usage: get_entity(id*: int"), "{t}");
        assert!(t.contains("Example: {\"id\":"), "{t}");
        assert!(t.contains("1 more calls were not run"), "{t}");
    }

    #[test]
    fn a_wrong_field_names_the_right_ones() {
        let answer = json!({ "total": 2, "list": [{ "face": { "solid": 4 }, "power": 3 }], "none": [] });
        let ask = |fields: Value| {
            let calls = json!({ "calls": [{ "tool": "get_entity", "args": {}, "fields": fields }] });
            text(&run(&catalog(), "run_read", &calls, |_, _| ToolResult::json(answer.clone()))).to_owned()
        };
        let wrong = ask(json!(["total", "list.solid"]));
        assert!(wrong.contains("no field \"list.solid\"") && wrong.contains("list.face.solid"), "{wrong}");
        assert!(wrong.contains('2'), "the other fields still come: {wrong}");
        let wrong = ask(json!(["totals"]));
        assert!(wrong.contains("no field \"totals\"") && wrong.contains("none, total]"), "{wrong}");
        assert!(wrong.contains("\"power\":3"), "the answer comes whole, the call was made: {wrong}");
        let optional = ask(json!(["total", "placement_note"]));
        assert!(optional.contains('2') && !optional.contains("no field"), "{optional}");
        let right = ask(json!(["list.face.solid", "none.anything"]));
        assert!(right.contains('4') && !right.contains("no field"), "{right}");
    }

    #[test]
    fn arguments_is_another_word_for_args() {
        let calls = json!({ "calls": [{ "tool": "get_entity", "arguments": { "id": 7 } }] });
        let r = run(&catalog(), "run_read", &calls, |_, args| ToolResult::json(args));
        assert!(!r.is_error && text(&r).contains('7'), "{}", text(&r));
    }

    #[test]
    fn a_tool_that_changes_on_request_may_read() {
        let spec = ToolSpec {
            name: "find_floating_objects",
            title: "",
            description: "",
            kind: ToolKind::Edit,
            schema: || json!({ "type": "object", "properties": { "fix": { "type": "boolean" } } }),
        };
        let run = |args: Value| {
            let calls = json!({ "calls": [{ "tool": spec.name, "args": args }] });
            run(&[("placement", spec)], "run_read", &calls, |_, _| ToolResult::text("done")).is_error
        };
        for reads in [json!({}), json!(null), json!({ "fix": false }), json!({ "fix": null })] {
            assert!(!run(reads.clone()), "{reads}");
        }
        for changes in [json!({ "fix": true }), json!({ "fix": 1 }), json!({ "fix": "$1.ok" }), json!("{\"fix\":true}")]
        {
            assert!(run(changes.clone()), "{changes}");
        }
        let calls =
            json!({ "calls": [{ "tool": spec.name, "args": { "fix": false }, "each": [{}, { "fix": true }] }] });
        let hidden = super::run(&[("placement", spec)], "run_read", &calls, |_, _| panic!("nothing may run"));
        assert!(text(&hidden).contains("use run_edit"), "{}", text(&hidden));
    }

    #[test]
    fn reading_cannot_edit() {
        let c = catalog();
        for tool in ["delete_objects", "undo", "save_map", "set_camera"] {
            let calls = json!({ "calls": [{ "tool": "get_map_info" }, { "tool": tool }] });
            let r = run(&c, "run_read", &calls, |_, _| panic!("nothing may run"));
            assert!(r.is_error && text(&r).contains("use run_edit"), "{tool}: {}", text(&r));
        }
        let many: Vec<Value> = (0..=MAX_CALLS).map(|_| json!({ "tool": "get_map_info" })).collect();
        assert!(run(&c, "run_read", &json!({ "calls": many }), |_, _| panic!("too many")).is_error);
        let odd = json!({ "calls": [{ "tool": "get_map_info", "params": {} }] });
        for bad in
            [json!({}), json!({ "calls": [] }), json!({ "calls": [{}] }), json!({ "calls": [{ "tool": "x" }] }), odd]
        {
            assert!(run(&c, "run_edit", &bad, |_, _| panic!("nothing may run")).is_error, "{bad}");
        }
    }

    #[test]
    fn answers_lose_their_weight_not_their_meaning() {
        let entities: Vec<Value> =
            (0..5).map(|i| json!({ "id": i, "class": "light", "origin": [264.000_000_000_000_06, 0.1 + 0.2, 6e-17, 0.000_12] })).collect();
        let r = shorten(ToolResult::json(json!({ "count": 5, "entities": entities })));
        assert!(r.structured.is_none());
        let v: Value = serde_json::from_str(text(&r)).unwrap();
        assert_eq!(v["entities"]["same"], json!({ "class": "light", "origin": [264, 0.3, 0, 0.000_12] }));
        assert_eq!((&v["entities"]["cols"], &v["entities"]["rows"][4]), (&json!(["id"]), &json!([4])));

        let list = |f: &dyn Fn(i64) -> Value| tidy(Value::Array((0..4).map(f).collect()));
        let boxes = list(&|i| json!({ "id": i, "box": { "min": { "x": i }, "max": 9 }, "on": { "id": 7 } }));
        assert_eq!(boxes["cols"], json!(["box.min.x", "id"]), "objects with the same keys make flat columns");
        assert_eq!((&boxes["same"], &boxes["rows"][2]), (&json!({ "box.max": 9, "on.id": 7 }), &json!([2, 2])));
        let mixed = list(&|i| if i == 0 { json!({ "a": null, "b": 1 }) } else { json!({ "a": { "x": i }, "b": 1 }) });
        assert_eq!((&mixed["cols"], &mixed["rows"][1]), (&json!(["a"]), &json!([{ "x": 1 }])));
        let twins = list(&|_| json!({ "a": 1 }));
        assert_eq!(twins, json!({ "cols": ["a"], "rows": [[1], [1], [1], [1]] }), "how many there are is not lost");

        let source = ToolResult::json(json!({ "count": 2, "entities": [{ "id": 1, "x": 0 }, { "id": 2, "x": 0 }] }));
        assert_eq!(
            answer_text(value_of(&source), &["entities.id".into()], 1000),
            r#"{"entities":[{"id":1},{"id":2}]}"#
        );
        assert!(answer_text(value_of(&source), &["nope".into()], 1000).contains("the answer has: count, entities"));
    }

    #[test]
    fn long_answers_are_cut_and_say_so() {
        let rows: Vec<Value> = (0..5000).map(|i| json!({ "id": i, "name": format!("entity number {i}") })).collect();
        let r = shorten(ToolResult::json(json!({ "total": 5000, "items": rows })));
        assert!(text(&r).len() <= DEFAULT_CHARS + 200, "{}", text(&r).len());
        assert!(text(&r).contains("[cut: items.rows had 5000"), "{}", &text(&r)[text(&r).len() - 200..]);
        let json_part = text(&r).split("\n[cut").next().unwrap();
        assert_eq!(serde_json::from_str::<Value>(json_part).unwrap()["total"], 5000, "still valid JSON");
        let long = shorten(ToolResult::text("é".repeat(DEFAULT_CHARS * 2)));
        assert!(text(&long).contains("[cut: 24000 of 48000 characters"));
        let image = shorten(ToolResult::picture(&[1, 2, 3], "3d view"));
        assert_eq!(image.content.len(), 2, "an image keeps its caption");
    }
}
