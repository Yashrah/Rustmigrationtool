//! Python analyzer. It reproduces `apps/discovery/engine` (the reference
//! engine built on CPython's `ast`) on top of tree-sitter.

mod cst;
mod routes;
mod unparse;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use sha2::{Digest, Sha256};
use tree_sitter::{Node, Parser, Tree};

use crate::report::{Analysis, FileRole, Hazard, Member, Skipped, SourceFile, Unit};
use crate::{fs, text};
use cst::{Def, as_assign, as_call, as_def, dotted, last_part, line, named, text_of, unparen};

const TEST_DIR_NAMES: &[&str] = &["tests", "test"];
const TEST_FILE_NAMES: &[&str] = &["tests.py", "conftest.py"];
const UTIL_STEMS: &[&str] = &["utils", "util", "helpers", "helper", "coreutils", "common", "tools"];
pub(crate) const FRAMEWORK_ROOTS: &[&str] = &[
    "django",
    "wagtail",
    "flask",
    "fastapi",
    "starlette",
    "rest_framework",
    "celery",
    "sqlalchemy",
    "modelcluster",
    "treebeard",
    "taggit",
];
const OUTPUT_MODULES: &[&str] = &["logging", "warnings"];
const FILESYSTEM_MODULES: &[&str] = &["os", "pathlib", "shutil", "tempfile", "glob"];
const NETWORK_MODULES: &[&str] = &[
    "socket",
    "http",
    "requests",
    "httpx",
    "aiohttp",
    "ftplib",
    "smtplib",
    "ssl",
    "websockets",
    "grpc",
    "boto3",
    "botocore",
    "urllib.request",
];
const PROCESS_MODULES: &[&str] = &["subprocess", "multiprocessing", "threading", "signal", "concurrent", "asyncio"];
const DATABASE_MODULES: &[&str] = &["sqlite3", "psycopg", "psycopg2", "pymysql", "redis", "pymongo"];
const NONDETERMINISTIC_ROOTS: &[&str] = &["random", "secrets"];
const DYNAMIC_BUILTINS: &[&str] =
    &["getattr", "setattr", "delattr", "eval", "exec", "__import__", "globals", "locals", "vars"];
const NONDETERMINISTIC_CALLS: &[&str] =
    &["time.time", "time.monotonic", "time.perf_counter", "time.sleep", "uuid.uuid1", "uuid.uuid4", "os.urandom"];
const NONDETERMINISTIC_SUFFIXES: &[&str] = &[".now", ".utcnow", ".today"];
const ESCAPE_CALL_NAMES: &[&str] = &["escape", "conditional_escape", "format_html", "mark_safe"];
const WHITESPACE_CALL_NAMES: &[&str] = &["split", "strip", "lstrip", "rstrip", "splitlines"];

fn module_in(path: &str, names: &[&str]) -> bool {
    names.iter().any(|name| path == *name || path.strip_prefix(name).is_some_and(|rest| rest.starts_with('.')))
}

#[derive(Clone, PartialEq)]
pub(crate) enum BindingKind {
    Import,
    Unit,
    Local,
}

#[derive(Clone)]
pub(crate) struct Binding {
    pub kind: BindingKind,
    pub paths: Vec<String>,
    pub unit_name: String,
}

impl Binding {
    fn import(paths: Vec<String>) -> Self {
        Binding { kind: BindingKind::Import, paths, unit_name: String::new() }
    }

    fn local() -> Self {
        Binding { kind: BindingKind::Local, paths: Vec::new(), unit_name: String::new() }
    }
}

pub(crate) type Namespace = HashMap<String, Binding>;

pub(crate) struct PyFile {
    pub path: String,
    pub source: String,
    pub tree: Tree,
    pub is_test: bool,
    pub is_migration: bool,
    pub module: String,
    pub ns: Namespace,
    pub imported: HashSet<String>,
}

impl PyFile {
    pub fn body(&self) -> Vec<Node<'_>> {
        named(self.tree.root_node())
    }
}

fn is_test_file(parts: &[&str]) -> bool {
    if parts.iter().any(|part| TEST_DIR_NAMES.contains(part)) {
        return true;
    }
    let name = parts.last().copied().unwrap_or("");
    name.starts_with("test_") || name.ends_with("_test.py") || TEST_FILE_NAMES.contains(&name)
}

/// Dotted module name relative to the nearest non-package ancestor.
fn module_name(repo: &Path, file: &Path) -> String {
    let mut base = file.parent().unwrap_or(repo);
    while base != repo && base.join("__init__.py").exists() {
        base = base.parent().unwrap_or(repo);
    }
    let rel = file.strip_prefix(base).unwrap_or(file).to_string_lossy().replace(std::path::MAIN_SEPARATOR, ".");
    rel.strip_suffix(".py").unwrap_or(&rel).to_owned()
}

fn package_of(module: &str) -> &str {
    module.rsplit_once('.').map_or("", |(package, _)| package)
}

/// Bindings and imported dotted paths one import statement contributes.
fn import_bindings(stmt: Node, src: &str, package: &str) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let mut bindings = Vec::new();
    let mut imported = Vec::new();
    let mut cursor = stmt.walk();
    let names: Vec<Node> = stmt.children_by_field_name("name", &mut cursor).collect();
    let split = |node: Node| -> (String, Option<String>) {
        if node.kind() == "aliased_import" {
            let name = node.child_by_field_name("name").map(|n| cst::dotted_name_text(n, src)).unwrap_or_default();
            (name, node.child_by_field_name("alias").map(|a| text_of(a, src).to_owned()))
        } else {
            (cst::dotted_name_text(node, src), None)
        }
    };
    match stmt.kind() {
        "import_statement" => {
            for node in names {
                let (name, alias) = split(node);
                let parts: Vec<&str> = name.split('.').collect();
                for end in 1..=parts.len() {
                    imported.push(parts[..end].join("."));
                }
                match alias {
                    Some(alias) => bindings.push((alias, vec![name.clone()])),
                    None => bindings.push((parts[0].to_owned(), vec![parts[0].to_owned()])),
                }
            }
        }
        "import_from_statement" | "future_import_statement" => {
            let mut module = String::new();
            let mut level = 0;
            if stmt.kind() == "future_import_statement" {
                module = "__future__".to_owned();
            } else if let Some(from) = stmt.child_by_field_name("module_name") {
                if from.kind() == "relative_import" {
                    for part in named(from) {
                        match part.kind() {
                            "import_prefix" => level = text_of(part, src).matches('.').count(),
                            _ => module = cst::dotted_name_text(part, src),
                        }
                    }
                } else {
                    module = cst::dotted_name_text(from, src);
                }
            }
            if level > 0 {
                let mut base: Vec<&str> = if package.is_empty() { Vec::new() } else { package.split('.').collect() };
                base.truncate(base.len().saturating_sub(level - 1));
                if !module.is_empty() {
                    base.extend(module.split('.'));
                }
                module = base.join(".");
            }
            imported.push(module.clone());
            for node in names {
                let (name, alias) = split(node);
                let path = if module.is_empty() { name.clone() } else { format!("{module}.{name}") };
                imported.push(path.clone());
                bindings.push((alias.unwrap_or(name), vec![path]));
            }
        }
        _ => {}
    }
    (bindings, imported)
}

fn is_import(stmt: Node) -> bool {
    matches!(stmt.kind(), "import_statement" | "import_from_statement" | "future_import_statement")
}

fn assigned_names<'a>(assign: &cst::Assign<'a>, src: &'a str) -> Vec<&'a str> {
    let mut names = Vec::new();
    for target in &assign.targets {
        cst::target_names(*target, src, &mut names);
    }
    names
}

/// Resolved import paths behind a Name/Attribute chain.
pub(crate) fn resolve<'n>(raw: &str, ns: &'n Namespace) -> (Vec<String>, Option<&'n Binding>) {
    let (base, rest) = raw.split_once('.').map_or((raw, ""), |(base, rest)| (base, rest));
    match ns.get(base) {
        Some(binding) if binding.kind == BindingKind::Import => {
            let suffix = if rest.is_empty() { String::new() } else { format!(".{rest}") };
            (binding.paths.iter().map(|path| format!("{path}{suffix}")).collect(), Some(binding))
        }
        other => (Vec::new(), other),
    }
}

fn file_namespace(root: Node, src: &str, package: &str) -> (Namespace, HashSet<String>) {
    let mut ns = Namespace::new();
    let mut imported = HashSet::new();
    for stmt in named(root) {
        if is_import(stmt) {
            let (bindings, paths) = import_bindings(stmt, src, package);
            for (name, paths) in bindings {
                ns.insert(name, Binding::import(paths));
            }
            imported.extend(paths);
        } else if let Some(def) = as_def(stmt) {
            let name = def.name(src).to_owned();
            ns.insert(name.clone(), Binding { kind: BindingKind::Unit, paths: Vec::new(), unit_name: name });
        } else if let Some(assign) = as_assign(stmt) {
            let names: BTreeSet<&str> = assigned_names(&assign, src).into_iter().collect();
            let mut bound: Option<Vec<String>> = None;
            if !assign.augmented && names.len() == 1 {
                let value = assign.value.map(|value| match as_call(value) {
                    Some(call) => call.func,
                    None => unparen(value),
                });
                if let Some(raw) = value.and_then(|value| dotted(value, src)) {
                    let (resolved, _) = resolve(&raw, &ns);
                    if !resolved.is_empty() {
                        bound = Some(resolved);
                    }
                }
            }
            for name in names {
                let binding = bound.clone().map_or_else(Binding::local, Binding::import);
                ns.insert(name.to_owned(), binding);
            }
        }
    }
    (ns, imported)
}

/// File namespace plus the names the unit binds locally.
fn unit_namespace(outer: Node, src: &str, package: &str, file_ns: &Namespace) -> Namespace {
    let mut ns = file_ns.clone();
    for stmt in cst::walk_statements(outer) {
        if is_import(stmt) {
            for (name, paths) in import_bindings(stmt, src, package).0 {
                ns.insert(name, Binding::import(paths));
            }
        } else if let Some(def) = as_def(stmt) {
            ns.insert(def.name(src).to_owned(), Binding::local());
        } else if let Some(assign) = as_assign(stmt) {
            for name in assigned_names(&assign, src) {
                ns.insert(name.to_owned(), Binding::local());
            }
        }
    }
    ns
}

pub(crate) fn internal_target<'p>(path: &'p str, internal: &HashSet<String>) -> Option<(&'p str, &'p str)> {
    let mut end = path.len();
    loop {
        if internal.contains(&path[..end]) {
            return Some((&path[..end], path[end..].trim_start_matches('.')));
        }
        end = path[..end].rfind('.')?;
    }
}

/// Calls `emit` with the dotted text of every `ast.Attribute` and every
/// `ast.Name` in load context under `node`.
fn each_reference(node: Node, src: &str, store: bool, emit: &mut dyn FnMut(&str)) {
    let field = |name: &str| node.child_by_field_name(name);
    let rest = |nodes: Vec<Node>, emit: &mut dyn FnMut(&str)| {
        for child in nodes {
            each_reference(child, src, false, emit);
        }
    };
    match node.kind() {
        "identifier" => {
            if !store {
                emit(text_of(node, src));
            }
        }
        "attribute" => {
            if let Some(raw) = dotted(node, src) {
                emit(&raw);
            }
            if let Some(object) = field("object") {
                each_reference(object, src, false, emit);
            }
        }
        "member_type" => {
            if let Some(raw) = dotted(node, src) {
                emit(&raw);
            }
            rest(named(node).into_iter().take(1).collect(), emit);
        }
        "keyword_argument" => rest(field("value").into_iter().collect(), emit),
        "import_statement"
        | "import_from_statement"
        | "future_import_statement"
        | "global_statement"
        | "nonlocal_statement"
        | "comment"
        | "dotted_name" => {}
        "function_definition" | "class_definition" => {
            let name = field("name").map(|n| n.id());
            rest(named(node).into_iter().filter(|c| Some(c.id()) != name).collect(), emit);
        }
        "parameters" | "lambda_parameters" => {
            for child in named(node) {
                match child.kind() {
                    "default_parameter" => rest(child.child_by_field_name("value").into_iter().collect(), emit),
                    "typed_parameter" | "typed_default_parameter" => {
                        let mut parts: Vec<Node> = child.child_by_field_name("type").into_iter().collect();
                        parts.extend(child.child_by_field_name("value"));
                        rest(parts, emit);
                    }
                    _ => {}
                }
            }
        }
        "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause" => {
            let left = field("left").map(|n| n.id());
            for child in named(node) {
                each_reference(child, src, Some(child.id()) == left, emit);
            }
        }
        "named_expression" => {
            rest(field("value").into_iter().collect(), emit);
        }
        "as_pattern" => {
            let alias = field("alias").map(|n| n.id());
            for child in named(node) {
                each_reference(child, src, Some(child.id()) == alias, emit);
            }
        }
        "delete_statement" => {
            for child in named(node) {
                each_reference(child, src, true, emit);
            }
        }
        "pattern_list"
        | "tuple_pattern"
        | "list_pattern"
        | "list_splat_pattern"
        | "tuple"
        | "list"
        | "parenthesized_expression"
        | "expression_list"
        | "as_pattern_target"
        | "list_splat"
            if store =>
        {
            for child in named(node) {
                each_reference(child, src, true, emit);
            }
        }
        "case_clause" => {
            for child in named(node) {
                if child.kind() == "case_pattern" {
                    pattern_references(child, src, emit);
                } else {
                    each_reference(child, src, false, emit);
                }
            }
        }
        _ => rest(named(node), emit),
    }
}

fn emit_prefixes(node: Node, src: &str, emit: &mut dyn FnMut(&str)) {
    let parts: Vec<&str> = named(node).iter().map(|part| text_of(*part, src)).collect();
    for end in 1..=parts.len() {
        emit(&parts[..end].join("."));
    }
}

/// References inside a `case` pattern, where a bare name is a capture.
fn pattern_references(node: Node, src: &str, emit: &mut dyn FnMut(&str)) {
    match node.kind() {
        "identifier" | "comment" => {}
        "dotted_name" => {
            if named(node).len() > 1 {
                emit_prefixes(node, src, emit);
            }
        }
        "class_pattern" => {
            for (index, child) in named(node).into_iter().enumerate() {
                if index == 0 && child.kind() == "dotted_name" {
                    emit_prefixes(child, src, emit);
                } else {
                    pattern_references(child, src, emit);
                }
            }
        }
        _ => {
            for child in named(node) {
                pattern_references(child, src, emit);
            }
        }
    }
}

#[derive(Default)]
struct References {
    deps: HashSet<(String, String)>,
    external_roots: BTreeSet<String>,
    modules: HashSet<String>,
}

fn collect_references(
    node: Node,
    src: &str,
    ns: &Namespace,
    imported: &HashSet<String>,
    internal: &HashSet<String>,
    module: &str,
) -> References {
    let mut refs = References::default();
    let mut seen: HashSet<String> = HashSet::new();
    each_reference(node, src, false, &mut |raw: &str| {
        if !seen.insert(raw.to_owned()) {
            return;
        }
        let (resolved, binding) = resolve(raw, ns);
        if let Some(binding) = binding.filter(|b| b.kind == BindingKind::Unit) {
            refs.deps.insert((module.to_owned(), binding.unit_name.clone()));
            return;
        }
        for path in resolved {
            match internal_target(&path, internal) {
                Some((target, rest)) => {
                    if !rest.is_empty() {
                        let name = rest.split('.').next().unwrap_or(rest);
                        refs.deps.insert((target.to_owned(), name.to_owned()));
                    }
                }
                None => {
                    refs.external_roots.insert(path.split('.').next().unwrap_or("").to_owned());
                    for import in imported {
                        if path == *import
                            || path.strip_prefix(import.as_str()).is_some_and(|rest| rest.starts_with('.'))
                        {
                            refs.modules.insert(import.clone());
                        }
                    }
                }
            }
        }
    });
    refs
}

fn call_parts<'a>(node: Node<'a>, src: &str) -> Option<(cst::Call<'a>, Option<String>)> {
    if node.kind() != "call" {
        return None;
    }
    let call = as_call(node)?;
    let raw = dotted(call.func, src);
    Some((call, raw))
}

fn compute_effects(outer: Node, src: &str, ns: &Namespace, refs: &References) -> Vec<String> {
    let mut effects: BTreeSet<String> = BTreeSet::new();
    for module in &refs.modules {
        for (names, effect) in [
            (OUTPUT_MODULES, "output"),
            (FILESYSTEM_MODULES, "filesystem"),
            (NETWORK_MODULES, "network"),
            (PROCESS_MODULES, "process"),
            (DATABASE_MODULES, "database"),
        ] {
            if module_in(module, names) {
                effects.insert(effect.to_owned());
            }
        }
        let root = module.split('.').next().unwrap_or("");
        if NONDETERMINISTIC_ROOTS.contains(&root) {
            effects.insert("nondeterministic".to_owned());
        }
        if FRAMEWORK_ROOTS.contains(&root) {
            effects.insert(format!("framework:{root}"));
        }
    }
    cst::descend(outer, &mut |node| match node.kind() {
        "await" => {
            effects.insert("async".to_owned());
        }
        "function_definition" | "for_statement" | "with_statement" if cst::is_async(node) => {
            effects.insert("async".to_owned());
        }
        "global_statement" | "nonlocal_statement" => {
            effects.insert("global-state".to_owned());
        }
        "call" => {
            let Some((_, Some(raw))) = call_parts(node, src) else { return };
            let base = raw.split('.').next().unwrap_or("");
            let binding = ns.get(base);
            if binding.is_none() {
                if base == "print" {
                    effects.insert("output".to_owned());
                } else if base == "open" {
                    effects.insert("filesystem".to_owned());
                } else if DYNAMIC_BUILTINS.contains(&base) {
                    effects.insert("dynamic".to_owned());
                }
            }
            let mut names = vec![raw.clone()];
            if let Some(binding) = binding.filter(|b| b.kind == BindingKind::Import) {
                let rest = &raw[base.len()..];
                names.extend(binding.paths.iter().map(|path| format!("{path}{rest}")));
            }
            if names.iter().any(|name| {
                NONDETERMINISTIC_CALLS.contains(&name.as_str())
                    || NONDETERMINISTIC_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
            }) {
                effects.insert("nondeterministic".to_owned());
            }
        }
        _ => {}
    });
    effects.into_iter().collect()
}

fn hazard_note(kind: &str) -> &'static str {
    match kind {
        "round_half_even" => "Python's round() rounds half to even; Rust's f64::round rounds half away from zero.",
        "percent_format" => "Python's % string formatting has no direct equivalent in Rust; use format! or a crate.",
        "modulo_sign" => "Python's % result takes the divisor's sign; Rust's % takes the dividend's sign.",
        "floor_division" => {
            "Python's // rounds toward negative infinity; Rust's integer division truncates toward zero."
        }
        "big_int" => "Python integers are unbounded; Rust integers are fixed-width and can overflow.",
        "whitespace_split" => {
            "Python's no-argument split/strip treat all Unicode whitespace; Rust's equivalents differ per method."
        }
        "json_format" => "Python's json.dumps formatting (spaces, ordering) differs from Rust's serde_json defaults.",
        "float_format" => "Python's f-string float formatting differs from Rust's Display/LowerExp formatting.",
        "hash_random" => "Python's hash() is randomized per process; Rust hashes are stable but hasher-dependent.",
        "html_escape" => "Django's HTML escaping marks strings safe; Rust escapes at the template layer instead.",
        _ => "",
    }
}

fn regex_note(pattern: Option<&str>) -> &'static str {
    let lookaround =
        pattern.is_some_and(|p| ["(?=", "(?!", "(?<", "\\1", "\\2"].iter().any(|marker| p.contains(marker)));
    if lookaround {
        "This pattern uses a lookaround or backreference, which Rust's regex crate does not support."
    } else {
        "Python's re syntax does not map one-to-one onto Rust's regex crate."
    }
}

/// True when the f-string holds a format spec with a float conversion.
fn has_float_format(node: Node, src: &str) -> bool {
    let parts = if node.kind() == "concatenated_string" { named(node) } else { vec![node] };
    for part in parts {
        for interpolation in named(part).into_iter().filter(|c| c.kind() == "interpolation") {
            let Some(spec) = interpolation.child_by_field_name("format_specifier") else { continue };
            let mut constant = String::new();
            let mut at = spec.start_byte();
            for nested in named(spec).into_iter().filter(|c| matches!(c.kind(), "interpolation" | "format_expression"))
            {
                constant.push_str(&src[at..nested.start_byte()]);
                at = nested.end_byte();
            }
            constant.push_str(&src[at..spec.end_byte()]);
            if constant.chars().any(|c| "feg%".contains(c)) {
                return true;
            }
        }
    }
    false
}

fn compute_hazards(outer: Node, src: &str, ns: &Namespace) -> Vec<Hazard> {
    let mut hazards: Vec<Hazard> = Vec::new();
    let mut add = |kind: &str, at: Node, note: Option<&str>| {
        hazards.push(Hazard {
            kind: kind.to_owned(),
            line: line(at),
            note: note.unwrap_or_else(|| hazard_note(kind)).to_owned(),
        });
    };
    let arithmetic = |operator: &str, percent: &'static str| match operator.trim_end_matches('=') {
        "%" => Some(percent),
        "//" => Some("floor_division"),
        "**" | "<<" => Some("big_int"),
        _ => None,
    };
    cst::descend(outer, &mut |node| match node.kind() {
        "call" => {
            let Some((call, raw)) = call_parts(node, src) else { return };
            if call.func.kind() == "attribute"
                && call.args.is_empty()
                && call
                    .func
                    .child_by_field_name("attribute")
                    .is_some_and(|attr| WHITESPACE_CALL_NAMES.contains(&text_of(attr, src)))
            {
                add("whitespace_split", node, None);
            }
            let Some(raw) = raw else { return };
            let binding = ns.get(raw.split('.').next().unwrap_or(""));
            if binding.is_none() {
                match raw.as_str() {
                    "round" => add("round_half_even", node, None),
                    "hash" => add("hash_random", node, None),
                    _ => {}
                }
            }
            let (resolved, _) = resolve(&raw, ns);
            if resolved.iter().any(|name| name == "json.dumps" || name == "json.dump") {
                add("json_format", node, None);
            }
            if resolved.iter().any(|name| name.starts_with("re.")) {
                let pattern = call.args.first().and_then(|arg| cst::const_str(*arg, src));
                add("regex", node, Some(regex_note(pattern.as_deref())));
            }
            if ESCAPE_CALL_NAMES.contains(&last_part(&raw)) {
                add("html_escape", node, None);
            }
        }
        "binary_operator" => {
            let operator = node.child_by_field_name("operator").map(|o| text_of(o, src)).unwrap_or("");
            let formats = node.child_by_field_name("left").is_some_and(|left| cst::const_str(left, src).is_some());
            if let Some(kind) = arithmetic(operator, if formats { "percent_format" } else { "modulo_sign" }) {
                add(kind, node, None);
            }
        }
        "augmented_assignment" => {
            let operator = node.child_by_field_name("operator").map(|o| text_of(o, src)).unwrap_or("");
            if let Some(kind) = arithmetic(operator, "modulo_sign") {
                add(kind, node, None);
            }
        }
        "string" | "concatenated_string" => {
            let nested = node.parent().is_some_and(|p| p.kind() == "concatenated_string");
            if !nested && cst::is_joined_str(node, src) && has_float_format(node, src) {
                add("float_format", node, None);
            }
        }
        _ => {}
    });
    hazards.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.kind.cmp(&b.kind)));
    hazards
}

fn compute_raises(outer: Node, src: &str) -> Vec<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    cst::descend(outer, &mut |node| {
        if node.kind() != "raise_statement" {
            return;
        }
        let cause = node.child_by_field_name("cause").map(|c| c.id());
        let Some(raised) = named(node).into_iter().find(|c| Some(c.id()) != cause) else { return };
        let target = as_call(raised).map_or_else(|| unparen(raised), |call| call.func);
        if let Some(name) = dotted(target, src) {
            names.insert(last_part(&name).to_owned());
        }
    });
    names.into_iter().collect()
}

/// The def/class header without its trailing colon.
fn signature(def: &Def, src: &str) -> String {
    let segment = def.text(src);
    let first = text::py_strip(segment.split('\n').next().unwrap_or(""));
    if let Some(head) = first.strip_suffix(':') {
        return text::py_strip_end(head).to_owned();
    }
    let name = def.name(src);
    if def.is_class() {
        let mut parts: Vec<String> = Vec::new();
        if let Some(arguments) = def.node.child_by_field_name("superclasses") {
            parts.extend(def.bases().iter().map(|base| unparse::expression(*base, src)));
            for child in named(arguments) {
                match child.kind() {
                    "keyword_argument" => {
                        let key = child.child_by_field_name("name").map(|n| text_of(n, src)).unwrap_or("");
                        let value = child.child_by_field_name("value").map(|v| unparse::expression(v, src));
                        parts.push(format!("{key}={}", value.unwrap_or_default()));
                    }
                    "dictionary_splat" => {
                        let value = named(child).first().map(|v| unparse::expression(*v, src));
                        parts.push(format!("None={}", value.unwrap_or_default()));
                    }
                    _ => {}
                }
            }
        }
        if parts.is_empty() { format!("class {name}") } else { format!("class {name}({})", parts.join(", ")) }
    } else {
        let keyword = if cst::is_async(def.node) { "async def" } else { "def" };
        let parameters =
            def.node.child_by_field_name("parameters").map(|p| unparse::parameters(p, src)).unwrap_or_default();
        let mut signature = format!("{keyword} {name}({parameters})");
        if let Some(returns) = def.node.child_by_field_name("return_type") {
            signature.push_str(" -> ");
            signature.push_str(&unparse::expression(returns, src));
        }
        signature
    }
}

fn build_unit(def: &Def, file: &PyFile) -> Unit {
    let src = file.source.as_str();
    let name = def.name(src);
    let members = if def.is_class() {
        def.body()
            .into_iter()
            .filter_map(as_def)
            .filter(|member| !member.is_class())
            .map(|member| Member {
                name: member.name(src).to_owned(),
                start_line: member.start_line(),
                end_line: member.end_line(),
                signature: signature(&member, src),
            })
            .collect()
    } else {
        Vec::new()
    };
    Unit {
        id: format!("{}::{name}", file.path),
        is_class: def.is_class(),
        name: name.to_owned(),
        file: file.path.clone(),
        start_line: def.start_line(),
        end_line: def.end_line(),
        signature: signature(def, src),
        doc: cst::docstring(def, src).map(|doc| text::doc_first_line(&doc)),
        members,
        depends_on: Vec::new(),
        imports: Vec::new(),
        effects: Vec::new(),
        raises: compute_raises(def.outer, src),
        hazards: Vec::new(),
        sha256: Sha256::digest(def.text(src).as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect(),
        is_model: false,
    }
}

fn test_coverage(
    file: &PyFile,
    internal: &HashSet<String>,
    units_index: &HashMap<(String, String), String>,
    out: &mut Vec<(String, String)>,
) {
    fn scan(
        body: Vec<Node>,
        prefix: &str,
        file: &PyFile,
        internal: &HashSet<String>,
        units_index: &HashMap<(String, String), String>,
        out: &mut Vec<(String, String)>,
    ) {
        let src = file.source.as_str();
        for def in body.into_iter().filter_map(as_def) {
            let name = def.name(src);
            if def.is_class() {
                scan(def.body(), &format!("{prefix}{name}."), file, internal, units_index, out);
            } else if name.starts_with("test") {
                let ns = unit_namespace(def.outer, src, "", &file.ns);
                let refs = collect_references(def.outer, src, &ns, &file.imported, internal, "");
                for key in refs.deps {
                    if let Some(unit_id) = units_index.get(&key) {
                        out.push((unit_id.clone(), format!("{}::{prefix}{name}", file.path)));
                    }
                }
            }
        }
    }
    scan(file.body(), "", file, internal, units_index, out);
}

pub fn analyze(repo: &Path) -> Analysis {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_python::LANGUAGE.into()).expect("the Python grammar loads");

    let mut files: Vec<PyFile> = Vec::new();
    let mut skipped: Vec<Skipped> = Vec::new();
    for path in fs::source_files(repo, &["py"], &[]) {
        let rel = fs::rel_posix(repo, &path);
        let skip = |reason: String| Skipped { file: rel.clone(), reason };
        let source = match std::fs::read(&path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(source) => text::universal_newlines(&source),
                Err(error) => {
                    skipped.push(skip(format!("UnicodeDecodeError: {error}")));
                    continue;
                }
            },
            Err(error) => {
                skipped.push(skip(format!("OSError: {error}")));
                continue;
            }
        };
        let tree = match parser.parse(&source, None) {
            Some(tree) if !tree.root_node().has_error() && !source.contains('\0') => tree,
            Some(tree) => {
                let at = crate::syntax::first_error(tree.root_node()).map_or(1, line);
                let name = rel.rsplit('/').next().unwrap_or(&rel);
                skipped.push(skip(format!("SyntaxError: invalid syntax ({name}, line {at})")));
                continue;
            }
            None => {
                skipped.push(skip("SyntaxError: could not parse".to_owned()));
                continue;
            }
        };
        let parts: Vec<&str> = rel.split('/').collect();
        let is_test = is_test_file(&parts);
        files.push(PyFile {
            is_migration: parts.contains(&"migrations"),
            module: if is_test { String::new() } else { module_name(repo, &path) },
            path: rel,
            source,
            tree,
            is_test,
            ns: Namespace::new(),
            imported: HashSet::new(),
        });
    }

    let internal: HashSet<String> = files.iter().filter(|f| !f.is_test).map(|f| f.module.clone()).collect();
    for file in &mut files {
        let (ns, imported) = file_namespace(file.tree.root_node(), &file.source, package_of(&file.module));
        file.ns = ns;
        file.imported = imported;
    }
    let ported = |file: &&PyFile| !file.is_test && !file.is_migration;

    let mut units: Vec<Unit> = Vec::new();
    let mut unit_defs: Vec<Def> = Vec::new();
    let mut file_units: Vec<Vec<usize>> = vec![Vec::new(); files.len()];
    let mut units_index: HashMap<(String, String), String> = HashMap::new();
    let mut class_info: HashMap<(String, String), (Def, &PyFile)> = HashMap::new();
    for (index, file) in files.iter().enumerate().filter(|(_, f)| ported(f)) {
        for def in file.body().into_iter().filter_map(as_def) {
            let unit = build_unit(&def, file);
            let key = (file.module.clone(), unit.name.clone());
            units_index.insert(key.clone(), unit.id.clone());
            if def.is_class() {
                class_info.insert(key, (def, file));
            }
            file_units[index].push(units.len());
            units.push(unit);
            unit_defs.push(def);
        }
    }

    let mut found_routes = Vec::new();
    for file in files.iter().filter(ported) {
        found_routes.extend(routes::find_routes(file, &internal, &units_index, &class_info));
    }

    for (index, file) in files.iter().enumerate() {
        let src = file.source.as_str();
        let package = package_of(&file.module);
        for unit_index in &file_units[index] {
            let outer = unit_defs[*unit_index].outer;
            let ns = unit_namespace(outer, src, package, &file.ns);
            let mut imported = file.imported.clone();
            for stmt in cst::walk_statements(outer).into_iter().filter(|s| is_import(*s)) {
                imported.extend(import_bindings(stmt, src, package).1);
            }
            let refs = collect_references(outer, src, &ns, &imported, &internal, &file.module);
            let unit = &mut units[*unit_index];
            let depends_on: BTreeSet<&String> =
                refs.deps.iter().filter_map(|key| units_index.get(key)).filter(|id| **id != unit.id).collect();
            unit.depends_on = depends_on.into_iter().cloned().collect();
            unit.imports = refs.external_roots.iter().cloned().collect();
            unit.effects = compute_effects(outer, src, &ns, &refs);
            unit.hazards = compute_hazards(outer, src, &ns);
            unit.is_model = class_info.get(&(file.module.clone(), unit.name.clone())).is_some_and(|(class, owner)| {
                class
                    .bases()
                    .iter()
                    .any(|base| dotted(*base, &owner.source).is_some_and(|name| name.ends_with("Model")))
            });
        }
    }

    let mut coverage = Vec::new();
    for file in files.iter().filter(|f| f.is_test) {
        test_coverage(file, &internal, &units_index, &mut coverage);
    }

    let route_files: HashSet<&str> = found_routes.iter().map(|r| r.file.as_str()).collect();
    let mut route_frameworks = BTreeSet::new();
    for file in files.iter().filter(|f| route_files.contains(f.path.as_str())) {
        for import in &file.imported {
            let root = import.split('.').next().unwrap_or("");
            if FRAMEWORK_ROOTS.contains(&root) {
                route_frameworks.insert(root.to_owned());
            }
        }
    }

    Analysis {
        language: "python",
        files: files
            .iter()
            .zip(file_units)
            .map(|(file, units)| SourceFile {
                path: file.path.clone(),
                lines: text::line_count(&file.source),
                role: if file.is_test {
                    FileRole::Test
                } else if file.is_migration {
                    FileRole::Migration
                } else {
                    FileRole::Source
                },
                units,
            })
            .collect(),
        units,
        routes: found_routes,
        skipped,
        coverage,
        route_frameworks,
        util_stems: UTIL_STEMS,
    }
}
