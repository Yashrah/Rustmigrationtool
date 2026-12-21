//! The language-neutral half of Discovery: what an analyzer hands over, and
//! how that becomes the discovery document and the details document.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Map, Value, json};

pub const SCHEMA_VERSION: &str = "0.1";

#[derive(Clone, Copy, PartialEq)]
pub enum FileRole {
    Source,
    Test,
    Migration,
}

pub struct SourceFile {
    pub path: String,
    pub lines: usize,
    pub role: FileRole,
    /// Indexes into `Analysis::units`, in source order.
    pub units: Vec<usize>,
}

pub struct Member {
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub signature: String,
}

pub struct Hazard {
    pub kind: String,
    pub line: usize,
    pub note: String,
}

pub struct Unit {
    pub id: String,
    pub is_class: bool,
    pub name: String,
    pub file: String,
    pub start_line: usize,
    pub end_line: usize,
    pub signature: String,
    pub doc: Option<String>,
    pub members: Vec<Member>,
    pub depends_on: Vec<String>,
    pub imports: Vec<String>,
    pub effects: Vec<String>,
    pub raises: Vec<String>,
    pub hazards: Vec<Hazard>,
    pub sha256: String,
    /// The analyzer saw a data-model base class.
    pub is_model: bool,
}

pub struct Route {
    pub framework: String,
    pub kind: String,
    pub pattern: Option<String>,
    pub methods: Option<Vec<String>>,
    pub name: Option<String>,
    pub handler: Option<String>,
    pub handler_id: Option<String>,
    pub file: String,
    pub line: usize,
    /// Extra keys some route kinds carry, e.g. page-type template and fields.
    pub extra: Vec<(String, Value)>,
}

pub struct Skipped {
    pub file: String,
    pub reason: String,
}

pub struct Analysis {
    pub language: &'static str,
    pub files: Vec<SourceFile>,
    pub units: Vec<Unit>,
    pub routes: Vec<Route>,
    pub skipped: Vec<Skipped>,
    /// (unit id, `<test file>::<qualname>`) pairs.
    pub coverage: Vec<(String, String)>,
    /// Framework names seen in files that declare routes.
    pub route_frameworks: BTreeSet<String>,
    /// File stems that mark every unit inside as a util.
    pub util_stems: &'static [&'static str],
}

pub struct Meta {
    pub repo_url: Option<String>,
    pub commit: Option<String>,
    pub generated_at: String,
}

fn stem(file: &str) -> &str {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn dir_node(path: &str, dirs: &BTreeMap<String, (BTreeSet<String>, Vec<Value>)>) -> Value {
    let (subdirs, modules) = &dirs[path];
    let mut children: Vec<Value> = subdirs.iter().map(|sub| dir_node(sub, dirs)).collect();
    children.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let mut modules = modules.clone();
    modules.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    children.extend(modules);
    let lines: u64 = children.iter().filter_map(|c| c["lines"].as_u64()).sum();
    json!({
        "name": if path.is_empty() { "." } else { path.rsplit('/').next().unwrap_or(path) },
        "path": path,
        "kind": "dir",
        "lines": lines,
        "children": children,
    })
}

/// Builds `(discovery document, details document)`.
pub fn assemble(mut analysis: Analysis, meta: &Meta) -> (Value, Value) {
    // Source order within a file must survive the sort by id.
    let mut order: Vec<usize> = (0..analysis.units.len()).collect();
    order.sort_by(|a, b| analysis.units[*a].id.cmp(&analysis.units[*b].id));
    let mut position = vec![0; order.len()];
    for (new, old) in order.iter().enumerate() {
        position[*old] = new;
    }
    let mut slots: Vec<Option<Unit>> = analysis.units.drain(..).map(Some).collect();
    let units: Vec<Unit> = order.iter().filter_map(|old| slots[*old].take()).collect();
    for file in &mut analysis.files {
        for index in &mut file.units {
            *index = position[*index];
        }
    }

    // Two definitions of one name share an id; the later one answers for it.
    let by_id: HashMap<&str, usize> = units.iter().enumerate().map(|(i, u)| (u.id.as_str(), i)).collect();

    let mut used_by = vec![0u64; units.len()];
    for unit in &units {
        for dep in &unit.depends_on {
            if let Some(index) = by_id.get(dep.as_str()) {
                used_by[*index] += 1;
            }
        }
    }

    let mut tests: Vec<BTreeSet<String>> = vec![BTreeSet::new(); units.len()];
    for (unit_id, entry) in analysis.coverage {
        if let Some(index) = by_id.get(unit_id.as_str()) {
            tests[*index].insert(entry);
        }
    }
    let tests: Vec<Vec<String>> = tests.into_iter().map(|set| set.into_iter().take(20).collect()).collect();

    let mut utils: Vec<(u64, &str, &str, &str)> = Vec::new();
    let mut util_ids: BTreeSet<&str> = BTreeSet::new();
    for (index, unit) in units.iter().enumerate() {
        let why = if analysis.util_stems.contains(&stem(&unit.file)) {
            "module-name"
        } else if !unit.is_class && unit.effects.is_empty() && used_by[index] >= 1 {
            "pure-function"
        } else {
            continue;
        };
        util_ids.insert(&unit.id);
        utils.push((used_by[index], &unit.id, &unit.file, why));
    }
    utils.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));

    let mut routes = analysis.routes;
    routes.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    let routed: BTreeSet<&str> = routes.iter().filter_map(|r| r.handler_id.as_deref()).collect();
    let page_types: BTreeSet<&str> =
        routes.iter().filter(|r| r.kind == "page-type").filter_map(|r| r.handler_id.as_deref()).collect();
    let role = |unit: &Unit| {
        if page_types.contains(unit.id.as_str()) {
            "page-type"
        } else if routed.contains(unit.id.as_str()) {
            "route-handler"
        } else if unit.is_model {
            "model"
        } else if util_ids.contains(unit.id.as_str()) {
            "util"
        } else {
            "other"
        }
    };

    let mut dirs: BTreeMap<String, (BTreeSet<String>, Vec<Value>)> = BTreeMap::new();
    dirs.insert(String::new(), Default::default());
    for file in &analysis.files {
        let mut node = Map::new();
        node.insert("name".into(), json!(file.path.rsplit('/').next().unwrap_or(&file.path)));
        node.insert("path".into(), json!(file.path));
        node.insert("kind".into(), json!("module"));
        node.insert("lines".into(), json!(file.lines));
        let mut children: Vec<Value> = Vec::new();
        for index in &file.units {
            let unit = &units[*index];
            let shared = by_id[unit.id.as_str()];
            let methods: Vec<Value> = if unit.is_class {
                unit.members
                    .iter()
                    .map(|m| {
                        json!({
                            "name": m.name,
                            "path": file.path,
                            "kind": "method",
                            "lines": m.end_line - m.start_line + 1,
                            "children": [],
                            "startLine": m.start_line,
                            "endLine": m.end_line,
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let mut child = Map::new();
            child.insert("name".into(), json!(unit.name));
            child.insert("path".into(), json!(file.path));
            child.insert("kind".into(), json!(if unit.is_class { "class" } else { "function" }));
            child.insert("lines".into(), json!(unit.end_line - unit.start_line + 1));
            child.insert("children".into(), json!(methods));
            child.insert("id".into(), json!(unit.id));
            child.insert("startLine".into(), json!(unit.start_line));
            child.insert("endLine".into(), json!(unit.end_line));
            child.insert("dependsOn".into(), json!(units[shared].depends_on));
            if !tests[shared].is_empty() {
                child.insert("tests".into(), json!(tests[shared]));
            }
            if !units[shared].hazards.is_empty() {
                let kinds: BTreeSet<&str> = units[shared].hazards.iter().map(|h| h.kind.as_str()).collect();
                child.insert("hazards".into(), json!(kinds));
            }
            children.push(Value::Object(child));
        }
        children.sort_by_key(|c| c["startLine"].as_u64());
        node.insert("children".into(), json!(children));
        match file.role {
            FileRole::Test => node.insert("role".into(), json!("test")),
            FileRole::Migration => node.insert("role".into(), json!("migration")),
            FileRole::Source => None,
        };
        let parts: Vec<&str> = file.path.split('/').collect();
        let mut path = String::new();
        for part in &parts[..parts.len() - 1] {
            let parent = path.clone();
            path = if path.is_empty() { (*part).to_owned() } else { format!("{path}/{part}") };
            dirs.entry(path.clone()).or_default();
            if let Some(entry) = dirs.get_mut(&parent) {
                entry.0.insert(path.clone());
            }
        }
        if let Some(entry) = dirs.get_mut(&path) {
            entry.1.push(Value::Object(node));
        }
    }
    let hierarchy = dir_node("", &dirs);

    let mut frameworks = analysis.route_frameworks;
    for unit in &units {
        for effect in &unit.effects {
            if let Some(name) = effect.strip_prefix("framework:") {
                frameworks.insert(name.to_owned());
            }
        }
    }

    let route_values: Vec<Value> = routes
        .iter()
        .map(|r| {
            let mut route = Map::new();
            route.insert("framework".into(), json!(r.framework));
            route.insert("kind".into(), json!(r.kind));
            route.insert("pattern".into(), json!(r.pattern));
            route.insert("methods".into(), json!(r.methods));
            route.insert("name".into(), json!(r.name));
            route.insert("handler".into(), json!(r.handler));
            route.insert("handlerId".into(), json!(r.handler_id));
            route.insert("file".into(), json!(r.file));
            route.insert("line".into(), json!(r.line));
            for (key, value) in &r.extra {
                route.insert(key.clone(), value.clone());
            }
            Value::Object(route)
        })
        .collect();

    let mut skipped = analysis.skipped;
    skipped.sort_by(|a, b| a.file.cmp(&b.file));
    let source = json!({"repoUrl": meta.repo_url, "commit": meta.commit});
    let document = json!({
        "schemaVersion": SCHEMA_VERSION,
        "generatedAt": meta.generated_at,
        "source": source,
        "summary": {
            "language": analysis.language,
            "files": analysis.files.len(),
            "lines": analysis.files.iter().map(|f| f.lines).sum::<usize>(),
            "routes": routes.len(),
            "utils": utils.len(),
            "frameworks": frameworks,
        },
        "hierarchy": hierarchy,
        "routes": route_values,
        "utils": utils.iter().map(|(count, id, file, why)| json!({
            "id": id, "file": file, "why": why, "usedBy": count,
        })).collect::<Vec<_>>(),
        "skippedFiles": skipped.iter().map(|s| json!({"file": s.file, "reason": s.reason})).collect::<Vec<_>>(),
        "profile": null,
    });

    let unit_values: Vec<Value> = units
        .iter()
        .enumerate()
        .map(|(index, unit)| {
            json!({
                "id": unit.id,
                "kind": if unit.is_class { "class" } else { "function" },
                "name": unit.name,
                "file": unit.file,
                "startLine": unit.start_line,
                "endLine": unit.end_line,
                "lines": unit.end_line - unit.start_line + 1,
                "signature": unit.signature,
                "doc": unit.doc,
                "members": unit.members.iter().map(|m| json!({
                    "name": m.name,
                    "startLine": m.start_line,
                    "endLine": m.end_line,
                    "signature": m.signature,
                })).collect::<Vec<_>>(),
                "dependsOn": unit.depends_on,
                "usedBy": used_by[index],
                "imports": unit.imports,
                "effects": unit.effects,
                "raises": unit.raises,
                "hazards": unit.hazards.iter().map(|h| json!({
                    "kind": h.kind, "line": h.line, "note": h.note,
                })).collect::<Vec<_>>(),
                "tests": tests[index],
                "role": role(unit),
                "sha256": unit.sha256,
            })
        })
        .collect();
    let details = json!({
        "schemaVersion": SCHEMA_VERSION,
        "generatedAt": meta.generated_at,
        "source": source,
        "units": unit_values,
    });
    (document, details)
}
