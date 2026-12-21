//! Route extraction: Express-style `app.get("/path", handler)` calls and
//! Next.js file routes.

use tree_sitter::Node;

use super::facts::FRAMEWORKS;
use super::{Binding, Repo, string_value};
use crate::report::Route;
use crate::syntax::{descend, line, named, text_of};

const VERBS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options", "all"];
const NEXT_METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const ROUTER_FRAMEWORKS: &[&str] = &["express", "fastify", "hono", "koa", "@hapi/hapi"];

/// URL pattern of a Next.js route file, e.g. `app/api/users/[id]/route.ts`.
fn next_pattern(path: &str) -> Option<(String, bool)> {
    let stem = path.rsplit_once('.')?.0;
    let parts: Vec<&str> = stem.split('/').collect();
    let url = |parts: &[&str]| {
        let kept: Vec<&str> = parts.iter().copied().filter(|p| !(p.starts_with('(') && p.ends_with(')'))).collect();
        format!("/{}", kept.join("/"))
    };
    if let Some(at) = parts.iter().position(|p| *p == "app")
        && parts.last() == Some(&"route")
    {
        return Some((url(&parts[at + 1..parts.len() - 1]), true));
    }
    let at = parts.windows(2).position(|pair| pair == ["pages", "api"])?;
    let mut rest = &parts[at + 1..];
    if rest.last() == Some(&"index") {
        rest = &rest[..rest.len() - 1];
    }
    Some((url(rest), false))
}

pub(crate) fn find_routes(repo: &Repo, index: usize) -> Vec<Route> {
    let file = &repo.files[index];
    let scope = &repo.scopes[index];
    let src = file.source.as_str();
    let route = |framework: &str, at: usize| Route {
        framework: framework.to_owned(),
        kind: "endpoint".to_owned(),
        pattern: None,
        methods: None,
        name: None,
        handler: None,
        handler_id: None,
        file: file.path.clone(),
        line: at,
        extra: Vec::new(),
    };
    let mut routes = Vec::new();

    let imported = |name: &str| {
        scope.ns.values().any(|binding| match binding {
            Binding::Named(spec, _) | Binding::Default(spec) | Binding::Namespace(spec) | Binding::Required(spec) => {
                spec == name || spec.starts_with(&format!("{name}/"))
            }
            _ => false,
        })
    };
    let framework =
        ROUTER_FRAMEWORKS.iter().copied().find(|name| FRAMEWORKS.contains(name) && imported(name)).unwrap_or("express");
    descend(file.tree.root_node(), &mut |node: Node| {
        if node.kind() != "call_expression" {
            return;
        }
        let Some(callee) = node.child_by_field_name("function").filter(|f| f.kind() == "member_expression") else {
            return;
        };
        let verb = callee.child_by_field_name("property").map(|p| text_of(p, src)).unwrap_or("");
        let arguments = node.child_by_field_name("arguments").map(named).unwrap_or_default();
        let pattern = arguments.first().and_then(|first| string_value(*first, src));
        let (true, Some(pattern), Some(handler)) = (VERBS.contains(&verb), pattern, arguments.last()) else { return };
        if arguments.len() < 2 || !(pattern.starts_with('/') || pattern == "*") {
            return;
        }
        let mut found = route(framework, line(node));
        found.pattern = Some(pattern);
        found.methods = Some(vec![if verb == "all" { "*".to_owned() } else { verb.to_uppercase() }]);
        if matches!(handler.kind(), "identifier" | "member_expression") {
            let raw = text_of(*handler, src);
            found.handler = Some(raw.to_owned());
            found.handler_id = repo.unit_id(index, raw);
        }
        routes.push(found);
    });

    if let Some((pattern, app_router)) = next_pattern(&file.path) {
        for def in &scope.defs {
            let method = NEXT_METHODS.contains(&def.name.as_str());
            if app_router != method || (!app_router && def.name != "default" && !is_default(repo, index, &def.name)) {
                continue;
            }
            let mut found = route("next", line(def.outer));
            found.pattern = Some(pattern.clone());
            found.methods = method.then(|| vec![def.name.clone()]);
            found.handler = Some(def.name.clone());
            found.handler_id = Some(format!("{}::{}", file.path, def.name));
            routes.push(found);
        }
    }
    routes
}

fn is_default(repo: &Repo, index: usize, name: &str) -> bool {
    repo.exported(index, "default", 0).is_some_and(|(file, unit)| file == index && unit == name)
}
