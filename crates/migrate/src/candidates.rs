//! Which units are worth porting: code with no side effects whose whole
//! dependency closure is also free of them, ranked by measured CPU time when
//! the report has a profile and by structure otherwise.

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

pub struct Candidate {
    pub id: String,
    pub kind: String,
    pub lines: u64,
    /// The unit and every unit in the repo it needs, in dependency order.
    pub closure: Vec<String>,
    pub closure_lines: u64,
    pub used_by: u64,
    pub tests: usize,
    pub hazards: BTreeSet<String>,
    /// Share of profiled self time spent in the closure, when measured.
    pub measured_pct: Option<f64>,
    /// Why its inputs or results may not be expressible as plain data, which
    /// the parity check needs.
    pub cautions: BTreeSet<&'static str>,
    pub score: f64,
}

pub struct Units<'a> {
    by_id: HashMap<&'a str, &'a Value>,
    order: Vec<&'a str>,
}

fn strings<'a>(unit: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    unit[key].as_array().into_iter().flatten().filter_map(Value::as_str)
}

impl<'a> Units<'a> {
    pub fn new(details: &'a Value) -> Self {
        let units: Vec<&Value> = details["units"].as_array().into_iter().flatten().collect();
        let order: Vec<&str> = units.iter().filter_map(|u| u["id"].as_str()).collect();
        let by_id = units.iter().filter_map(|u| Some((u["id"].as_str()?, *u))).collect();
        Units { by_id, order }
    }

    pub fn get(&self, id: &str) -> Option<&'a Value> {
        self.by_id.get(id).copied()
    }

    /// Ids matching `name`: the full id, or its part after `::`.
    pub fn find(&self, name: &str) -> Vec<&'a str> {
        if self.by_id.contains_key(name) {
            return self.order.iter().copied().filter(|id| *id == name).collect();
        }
        self.order.iter().copied().filter(|id| id.rsplit("::").next() == Some(name)).collect()
    }

    /// `id` and all it depends on inside the repo, dependencies first.
    pub fn closure(&self, id: &str) -> Vec<String> {
        fn visit<'a>(units: &Units<'a>, id: &'a str, seen: &mut BTreeSet<&'a str>, out: &mut Vec<String>) {
            if !seen.insert(id) {
                return;
            }
            if let Some(unit) = units.get(id) {
                for dep in strings(unit, "dependsOn") {
                    visit(units, dep, seen, out);
                }
                out.push(id.to_string());
            }
        }
        let mut out = Vec::new();
        if let Some((id, _)) = self.by_id.get_key_value(id) {
            visit(self, id, &mut BTreeSet::new(), &mut out);
        }
        out
    }
}

/// Python standard-library modules that compute on plain values.
const PLAIN_MODULES: &[&str] = &[
    "__future__",
    "abc",
    "base64",
    "binascii",
    "bisect",
    "cmath",
    "collections",
    "colorsys",
    "copy",
    "dataclasses",
    "decimal",
    "difflib",
    "enum",
    "fractions",
    "functools",
    "hashlib",
    "heapq",
    "html",
    "itertools",
    "json",
    "math",
    "numbers",
    "operator",
    "re",
    "statistics",
    "string",
    "struct",
    "textwrap",
    "types",
    "typing",
    "typing_extensions",
    "unicodedata",
    "zlib",
];

/// Signs, from a unit's own description, that it takes or returns something
/// other than plain data (numbers, text, lists, maps).
fn cautions(unit: &Value, python: bool) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    let signature = unit["signature"].as_str().unwrap_or("");
    let words: Vec<String> = signature
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let has = |names: &[&str]| words.iter().any(|w| names.contains(&w.as_str()));
    if signature.contains("*args") || signature.contains("**") || signature.contains("...") {
        out.insert("open-ended arguments");
    }
    if has(&["fn", "func", "callback", "callbacks", "cb", "handler", "callable", "next"])
        || signature.contains("=>") && signature.matches("=>").count() > 1
    {
        out.insert("takes a function");
    }
    if has(&["request", "req", "response", "app", "ctx", "queryset"]) {
        out.insert("takes a framework object");
    }
    if has(&["unknown", "any", "object"]) {
        out.insert("untyped values");
    }
    if has(&["date", "datetime", "timedelta"]) || strings_of(unit, "hazards").any(|kind| kind == "date_time") {
        out.insert("dates");
    }
    if unit["kind"] == "class" {
        let name = unit["name"].as_str().unwrap_or("");
        if has(&["extends", "error", "exception"]) || name.ends_with("Error") || name.ends_with("Exception") {
            out.insert("class with a base class");
        }
    }
    if python && strings(unit, "imports").any(|module| !PLAIN_MODULES.contains(&module)) {
        out.insert("uses other packages");
    }
    out
}

fn strings_of<'a>(unit: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    unit[key].as_array().into_iter().flatten().filter_map(|item| item["kind"].as_str())
}

/// Effects that do not stop a unit from being ported as a plain function.
const HARMLESS: &[&str] = &[];

pub fn rank(discovery: &Value, details: &Value) -> Vec<Candidate> {
    let units = Units::new(details);
    let profiled: HashMap<&str, f64> = discovery["profile"]["units"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| Some((u["id"].as_str()?, u["selfMs"].as_f64()?)))
        .collect();
    let profiled_total: f64 = discovery["profile"]["byModule"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| Some(m["selfMs"].as_f64()? * 100.0 / m["pct"].as_f64().filter(|p| *p > 0.0)?))
        .fold(0.0, f64::max);

    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for id in &units.order {
        // A name defined more than once in a file is listed once.
        if !seen.insert(*id) {
            continue;
        }
        let unit = units.get(id).unwrap();
        let kind = unit["kind"].as_str().unwrap_or("");
        let lines = unit["lines"].as_u64().unwrap_or(0);
        if !matches!(kind, "function" | "class") || lines < 4 {
            continue;
        }
        let closure = units.closure(id);
        let members: Vec<&Value> = closure.iter().filter_map(|id| units.get(id)).collect();
        if members.iter().any(|u| strings(u, "effects").any(|e| !HARMLESS.contains(&e))) {
            continue;
        }
        let closure_lines: u64 = members.iter().filter_map(|u| u["lines"].as_u64()).sum();
        let used_by =
            unit["usedBy"].as_u64().unwrap_or_else(|| unit["usedBy"].as_array().map_or(0, |a| a.len() as u64));
        let tests = strings(unit, "tests").count();
        let hazards: BTreeSet<String> = members
            .iter()
            .flat_map(|u| u["hazards"].as_array().into_iter().flatten())
            .filter_map(|h| Some(h["kind"].as_str()?.to_string()))
            .collect();
        let measured_ms: f64 = closure.iter().filter_map(|id| profiled.get(id.as_str())).sum();
        let measured_pct = (profiled_total > 0.0 && measured_ms > 0.0).then(|| measured_ms * 100.0 / profiled_total);

        // Without a profile: prefer code that is called from many places, is
        // covered by tests (they become parity cases) and has enough logic to
        // be worth it, and penalize closures too large for one task.
        let mut score =
            (1.0 + used_by as f64).ln() * 2.0 + (tests.min(8) as f64) * 0.75 + (closure_lines.min(400) as f64).ln()
                - (closure_lines.saturating_sub(400) as f64) / 200.0
                - (closure.len().saturating_sub(8) as f64) * 0.5;
        let python = id.split("::").next().is_some_and(|file| file.ends_with(".py"));
        let mut cautions = cautions(unit, python);
        if python && members.iter().any(|u| strings(u, "imports").any(|module| !PLAIN_MODULES.contains(&module))) {
            cautions.insert("uses other packages");
        }
        if members.iter().any(|u| strings_of(u, "hazards").any(|kind| kind == "date_time")) {
            cautions.insert("dates");
        }
        score -= 3.0 * cautions.len() as f64;
        if let Some(pct) = measured_pct {
            score += 20.0 + pct * 10.0;
        }
        out.push(Candidate {
            id: id.to_string(),
            kind: kind.to_string(),
            lines,
            closure,
            closure_lines,
            used_by,
            tests,
            hazards,
            measured_pct,
            cautions,
            score,
        });
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    out
}

pub fn to_json(candidates: &[Candidate]) -> Value {
    candidates
        .iter()
        .map(|c| {
            serde_json::json!({
                "id": c.id,
                "kind": c.kind,
                "lines": c.lines,
                "closure": c.closure,
                "closureLines": c.closure_lines,
                "usedBy": c.used_by,
                "tests": c.tests,
                "hazards": c.hazards,
                "measuredPct": c.measured_pct,
                "cautions": c.cautions,
                "score": (c.score * 100.0).round() / 100.0,
            })
        })
        .collect()
}

pub fn table(candidates: &[Candidate], limit: usize) -> String {
    let mut out = format!(
        "{:>3}  {:<64} {:>5} {:>5} {:>6} {:>5}  {}\n",
        "#", "unit", "lines", "deps", "usedBy", "tests", "hazards; cautions"
    );
    for (index, c) in candidates.iter().take(limit).enumerate() {
        let measured = c.measured_pct.map(|p| format!("  [{p:.1}% of profiled CPU]")).unwrap_or_default();
        out.push_str(&format!(
            "{:>3}  {:<64} {:>5} {:>5} {:>6} {:>5}  {}{}{}\n",
            index + 1,
            c.id,
            c.closure_lines,
            c.closure.len() - 1,
            c.used_by,
            c.tests,
            c.hazards.iter().cloned().collect::<Vec<_>>().join(","),
            if c.cautions.is_empty() {
                String::new()
            } else {
                format!("; {}", c.cautions.iter().copied().collect::<Vec<_>>().join(", "))
            },
            measured,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn units_that_do_not_take_plain_data_are_flagged() {
        let plain = json!({"kind": "function", "signature": "exports.compileETag = function(val)", "imports": []});
        assert!(cautions(&plain, false).is_empty());
        let decorator = json!({"kind": "function", "signature": "def register(hook_name, fn=None, order=0)"});
        assert_eq!(cautions(&decorator, true), BTreeSet::from(["takes a function"]));
        let error =
            json!({"kind": "class", "name": "HTTPException", "signature": "export class HTTPException extends Error"});
        assert_eq!(cautions(&error, false), BTreeSet::from(["class with a base class"]));
        let dotenv = json!({"kind": "function", "signature": "def load_dotenv(path=None) -> bool", "imports": ["click", "math"]});
        assert_eq!(cautions(&dotenv, true), BTreeSet::from(["uses other packages"]));
    }
}
