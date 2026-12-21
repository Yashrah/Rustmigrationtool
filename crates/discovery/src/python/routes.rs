//! Route extraction: Django urlpatterns, decorator endpoints, Wagtail pages.

use std::collections::{HashMap, HashSet};

use serde_json::json;
use tree_sitter::Node;

use super::cst::{self, Def, as_assign, as_call, as_def, dotted, last_part, line, text_of, unparen};
use super::{BindingKind, FRAMEWORK_ROOTS, PyFile, internal_target, resolve};
use crate::report::Route;

const URL_FUNCTIONS: &[&str] = &["path", "re_path", "url"];
const ROUTE_ATTRS: &[&str] = &["route", "get", "post", "put", "patch", "delete"];
const ROUTE_FRAMEWORKS: &[&str] = &["fastapi", "flask", "starlette"];
const PAGE_BASE_NAMES: &[&str] = &["Page"];
const RICH_FIELD_CALLS: &[&str] = &["StreamField", "RichTextField"];

type ClassInfo<'a> = HashMap<(String, String), (Def<'a>, &'a PyFile)>;

/// True when any base, following in-repo inheritance, is named Page.
fn leads_to_page(
    class: &Def,
    file: &PyFile,
    internal: &HashSet<String>,
    class_info: &ClassInfo,
    visiting: &mut HashSet<(String, String)>,
) -> bool {
    for base in class.bases() {
        let Some(name) = dotted(base, &file.source) else { continue };
        if PAGE_BASE_NAMES.contains(&last_part(&name)) {
            return true;
        }
        let (resolved, binding) = resolve(&name, &file.ns);
        let mut candidates: Vec<(String, String)> = Vec::new();
        if let Some(binding) = binding.filter(|b| b.kind == BindingKind::Unit) {
            candidates.push((file.module.clone(), binding.unit_name.clone()));
        }
        for path in &resolved {
            if let Some((module, rest)) = internal_target(path, internal).filter(|(_, rest)| !rest.is_empty()) {
                candidates.push((module.to_owned(), rest.split('.').next().unwrap_or(rest).to_owned()));
            }
        }
        for key in candidates {
            if visiting.contains(&key) {
                continue;
            }
            let Some((node, owner)) = class_info.get(&key) else { continue };
            visiting.insert(key);
            if leads_to_page(node, owner, internal, class_info, visiting) {
                return true;
            }
        }
    }
    false
}

/// `template` value and StreamField/RichTextField attribute names.
fn class_extras(class: &Def, src: &str) -> (Option<String>, Vec<String>) {
    let mut template = None;
    let mut fields = Vec::new();
    for stmt in class.body() {
        let Some(assign) = as_assign(stmt).filter(|a| !a.annotated && !a.augmented) else { continue };
        let Some(value) = assign.value else { continue };
        for target in &assign.targets {
            let target = unparen(*target);
            if target.kind() != "identifier" {
                continue;
            }
            let name = text_of(target, src);
            if name == "template"
                && let Some(text) = cst::const_str(value, src)
            {
                template = Some(text);
            }
            if let Some(called) = as_call(value).and_then(|call| dotted(call.func, src))
                && RICH_FIELD_CALLS.contains(&last_part(&called))
            {
                fields.push(name.to_owned());
            }
        }
    }
    fields.sort();
    (template, fields)
}

fn source_text(node: Node, src: &str) -> String {
    text_of(unparen(node), src).to_owned()
}

fn is_name(node: Node, src: &str, name: &str) -> bool {
    let node = unparen(node);
    node.kind() == "identifier" && text_of(node, src) == name
}

/// Elements added to `urlpatterns` anywhere in the file.
fn urlpattern_elements<'a>(root: Node<'a>, src: &'a str) -> Vec<Node<'a>> {
    let mut elements = Vec::new();
    for stmt in cst::walk_statements(root) {
        if let Some(assign) = as_assign(stmt) {
            let named_target = assign.targets.iter().any(|t| is_name(*t, src, "urlpatterns"));
            if let Some(value) = assign.value.filter(|v| named_target && !assign.annotated && cst::is_sequence(*v)) {
                elements.extend(cst::elements(value));
            }
        } else if let Some(call) = cst::as_expr_statement(stmt).and_then(as_call) {
            if call.func.kind() != "attribute" {
                continue;
            }
            let on_patterns = call.func.child_by_field_name("object").is_some_and(|o| is_name(o, src, "urlpatterns"));
            let attr = call.func.child_by_field_name("attribute").map(|a| text_of(a, src));
            let (Some(first), true) = (call.args.first(), on_patterns) else { continue };
            match attr {
                Some("append") => elements.push(*first),
                Some("extend") if cst::is_sequence(*first) => elements.extend(cst::elements(*first)),
                _ => {}
            }
        }
    }
    elements
}

/// Django/Flask-style/Wagtail routes declared in one file.
pub(crate) fn find_routes(
    file: &PyFile,
    internal: &HashSet<String>,
    units_index: &HashMap<(String, String), String>,
    class_info: &ClassInfo,
) -> Vec<Route> {
    let src = file.source.as_str();
    let mut routes = Vec::new();
    let route = |framework: &str, kind: &str, at: usize| Route {
        framework: framework.to_owned(),
        kind: kind.to_owned(),
        pattern: None,
        methods: None,
        name: None,
        handler: None,
        handler_id: None,
        file: file.path.clone(),
        line: at,
        extra: Vec::new(),
    };

    let resolve_unit = |expr: Node| -> Option<String> {
        let raw = dotted(expr, src)?;
        let (resolved, binding) = resolve(&raw, &file.ns);
        if let Some(binding) = binding.filter(|b| b.kind == BindingKind::Unit) {
            return units_index.get(&(file.module.clone(), binding.unit_name.clone())).cloned();
        }
        resolved.iter().find_map(|path| {
            let (module, rest) = internal_target(path, internal)?;
            let name = rest.split('.').next().filter(|name| !name.is_empty())?;
            units_index.get(&(module.to_owned(), name.to_owned())).cloned()
        })
    };

    for element in urlpattern_elements(file.tree.root_node(), src) {
        let Some(call) = as_call(element) else { continue };
        let Some(called) = dotted(call.func, src) else { continue };
        if !URL_FUNCTIONS.contains(&last_part(&called)) {
            continue;
        }
        let mut found = route("django", "url", line(call.node));
        found.pattern =
            call.args.first().map(|first| cst::const_str(*first, src).unwrap_or_else(|| source_text(*first, src)));
        found.name = cst::keyword_args(call.arguments, src)
            .into_iter()
            .filter(|(key, _)| *key == "name")
            .filter_map(|(_, value)| cst::const_str(value, src))
            .next_back();
        if let Some(target) = call.args.get(1) {
            let include = as_call(*target)
                .filter(|inner| dotted(inner.func, src).is_some_and(|name| last_part(&name) == "include"));
            match include {
                Some(inner) => {
                    found.kind = "include".to_owned();
                    found.handler = inner.args.first().map(|first| source_text(*first, src));
                }
                None => {
                    found.handler = Some(source_text(*target, src));
                    found.handler_id = resolve_unit(*target);
                }
            }
        }
        routes.push(found);
    }

    let file_roots: HashSet<&str> = file.imported.iter().map(|i| i.split('.').next().unwrap_or("")).collect();
    let framework = ROUTE_FRAMEWORKS
        .iter()
        .copied()
        .find(|fw| file_roots.contains(fw) && FRAMEWORK_ROOTS.contains(fw))
        .unwrap_or("flask");
    let top_level: Vec<Def> = file.body().into_iter().filter_map(as_def).collect();
    for def in top_level.iter().filter(|def| !def.is_class()) {
        for decorator in def.decorators() {
            let Some(call) = as_call(decorator).filter(|call| call.func.kind() == "attribute") else { continue };
            let Some(attr) = call.func.child_by_field_name("attribute").map(|a| text_of(a, src)) else { continue };
            if !ROUTE_ATTRS.contains(&attr) {
                continue;
            }
            let Some(pattern) = call.args.first().and_then(|first| cst::const_str(*first, src)) else { continue };
            let mut methods = vec![attr.to_uppercase()];
            if attr == "route" {
                methods = vec!["GET".to_owned()];
                for (key, value) in cst::keyword_args(call.arguments, src) {
                    if key == "methods" && matches!(unparen(value).kind(), "list" | "tuple") {
                        methods = cst::elements(value)
                            .into_iter()
                            .filter_map(|e| cst::const_str(e, src).or_else(|| constant_text(e, src)))
                            .collect();
                    }
                }
            }
            let mut found = route(framework, "endpoint", line(call.node));
            found.pattern = Some(pattern);
            found.methods = Some(methods);
            found.handler = Some(def.name(src).to_owned());
            found.handler_id = Some(format!("{}::{}", file.path, def.name(src)));
            routes.push(found);
        }
    }

    for def in top_level.iter().filter(|def| def.is_class()) {
        if !leads_to_page(def, file, internal, class_info, &mut HashSet::new()) {
            continue;
        }
        let (template, fields) = class_extras(def, src);
        let mut found = route("wagtail", "page-type", def.start_line());
        found.handler = Some(def.name(src).to_owned());
        found.handler_id = Some(format!("{}::{}", file.path, def.name(src)));
        found.extra = vec![("template".to_owned(), json!(template)), ("fields".to_owned(), json!(fields))];
        routes.push(found);
    }
    routes
}

/// `str(value)` of a constant that is not a string.
fn constant_text(node: Node, src: &str) -> Option<String> {
    let node = unparen(node);
    match node.kind() {
        "integer" | "float" | "none" | "true" | "false" => Some(text_of(node, src).to_owned()),
        "string" | "concatenated_string" => cst::const_bytes(node, src).map(|b| crate::text::py_repr_bytes(&b)),
        _ => None,
    }
}
