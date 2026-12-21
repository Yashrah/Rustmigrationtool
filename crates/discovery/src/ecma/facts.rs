//! Effects, hazards and thrown errors of one JavaScript/TypeScript unit.

use std::collections::BTreeSet;

use tree_sitter::Node;

use super::{References, string_value};
use crate::report::Hazard;
use crate::syntax::{descend, line, named, text_of};

const FILESYSTEM_MODULES: &[&str] = &["fs", "fs-extra", "glob", "fast-glob", "chokidar", "rimraf"];
const NETWORK_MODULES: &[&str] = &[
    "http",
    "https",
    "http2",
    "net",
    "dgram",
    "tls",
    "dns",
    "axios",
    "node-fetch",
    "undici",
    "got",
    "ws",
    "superagent",
    "socket.io",
    "nodemailer",
];
const PROCESS_MODULES: &[&str] = &["child_process", "worker_threads", "cluster", "execa"];
const DATABASE_MODULES: &[&str] = &[
    "pg",
    "mysql",
    "mysql2",
    "sqlite3",
    "better-sqlite3",
    "mongodb",
    "mongoose",
    "redis",
    "ioredis",
    "@prisma/client",
    "knex",
    "typeorm",
    "sequelize",
    "drizzle-orm",
    "@libsql/client",
];
const OUTPUT_MODULES: &[&str] = &["winston", "pino", "debug", "chalk"];
const NONDETERMINISTIC_MODULES: &[&str] = &["crypto", "uuid", "nanoid"];
pub(crate) const FRAMEWORKS: &[&str] = &[
    "express",
    "koa",
    "fastify",
    "hono",
    "next",
    "react",
    "vue",
    "svelte",
    "@nestjs/common",
    "@nestjs/core",
    "@angular/core",
    "@hapi/hapi",
];

const OUTPUT_GLOBALS: &[&str] = &["console.", "process.stdout", "process.stderr", "alert"];
const STATE_GLOBALS: &[&str] =
    &["process.env", "process.argv", "globalThis.", "window.", "document.", "localStorage.", "sessionStorage."];
const NONDETERMINISTIC_GLOBALS: &[&str] =
    &["Math.random", "Date.now", "performance.now", "crypto.randomUUID", "crypto.getRandomValues"];
const NETWORK_GLOBALS: &[&str] = &["fetch", "XMLHttpRequest", "WebSocket", "EventSource"];
const ASYNC_GLOBALS: &[&str] = &["setTimeout", "setInterval", "setImmediate", "queueMicrotask", "Promise"];
const DYNAMIC_GLOBALS: &[&str] = &["eval", "Function"];

fn module_in(module: &str, names: &[&str]) -> bool {
    names.iter().any(|name| module == *name || module.strip_prefix(name).is_some_and(|rest| rest.starts_with('/')))
}

/// Leftmost identifier of a call target or member chain.
fn base_name<'a>(node: Node, src: &'a str) -> &'a str {
    let raw = text_of(node, src);
    raw.split(['.', '(', '[', '?']).next().unwrap_or(raw)
}

pub(crate) fn effects(outer: Node, src: &str, refs: &References, bound: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut effects: BTreeSet<String> = BTreeSet::new();
    for module in &refs.modules {
        for (names, effect) in [
            (FILESYSTEM_MODULES, "filesystem"),
            (NETWORK_MODULES, "network"),
            (PROCESS_MODULES, "process"),
            (DATABASE_MODULES, "database"),
            (OUTPUT_MODULES, "output"),
            (NONDETERMINISTIC_MODULES, "nondeterministic"),
        ] {
            if module_in(module, names) {
                effects.insert(effect.to_owned());
            }
        }
        if let Some(framework) = FRAMEWORKS.iter().find(|name| module_in(module, &[**name])) {
            effects.insert(format!("framework:{framework}"));
        }
    }
    descend(outer, &mut |node| match node.kind() {
        "await_expression" => {
            effects.insert("async".to_owned());
        }
        "function_declaration"
        | "function_expression"
        | "arrow_function"
        | "method_definition"
        | "generator_function"
        | "generator_function_declaration" => {
            let mut cursor = node.walk();
            if node.children(&mut cursor).any(|c| c.kind() == "async") {
                effects.insert("async".to_owned());
            }
        }
        "member_expression" | "call_expression" | "new_expression" => {
            let target = match node.kind() {
                "call_expression" => node.child_by_field_name("function"),
                "new_expression" => node.child_by_field_name("constructor"),
                _ => Some(node),
            };
            let Some(target) = target else { return };
            let raw = text_of(target, src);
            if bound(base_name(target, src)) {
                return;
            }
            let matches = |names: &[&str]| {
                names.iter().any(|name| {
                    if name.ends_with('.') {
                        raw.starts_with(name)
                    } else {
                        raw == *name || raw.starts_with(&format!("{name}."))
                    }
                })
            };
            for (names, effect) in [
                (OUTPUT_GLOBALS, "output"),
                (STATE_GLOBALS, "global-state"),
                (NONDETERMINISTIC_GLOBALS, "nondeterministic"),
            ] {
                if matches(names) {
                    effects.insert(effect.to_owned());
                }
            }
            if raw == "process.exit" {
                effects.insert("process".to_owned());
            }
            if node.kind() != "member_expression" {
                for (names, effect) in
                    [(NETWORK_GLOBALS, "network"), (ASYNC_GLOBALS, "async"), (DYNAMIC_GLOBALS, "dynamic")]
                {
                    if names.contains(&raw) {
                        effects.insert(effect.to_owned());
                    }
                }
                let arguments = node.child_by_field_name("arguments").map(named).unwrap_or_default();
                if node.kind() == "new_expression" && raw == "Date" && arguments.is_empty() {
                    effects.insert("nondeterministic".to_owned());
                }
                if raw == "require" && arguments.first().is_some_and(|a| string_value(*a, src).is_none()) {
                    effects.insert("dynamic".to_owned());
                }
            }
        }
        _ => {}
    });
    effects.into_iter().collect()
}

fn note(kind: &str) -> &'static str {
    match kind {
        "loose_equality" => "== and != coerce their operands before comparing; Rust compares values of one type.",
        "int32_bitwise" => "Bitwise operators convert their operands to 32-bit integers; Rust keeps the operand width.",
        "parse_number" => {
            "parseInt, parseFloat and Number accept partial or blank input and return NaN on failure; Rust's parse returns an error."
        }
        "float_format" => {
            "Number formatting (toFixed, toPrecision, toLocaleString) differs from Rust's float formatting."
        }
        "default_sort" => "sort() with no comparator orders elements as UTF-16 strings, including numbers.",
        "utf16_string" => "String indexes and lengths count UTF-16 code units; Rust strings are UTF-8 bytes.",
        "json_format" => "JSON.stringify drops undefined and functions and keeps insertion order; serde_json differs.",
        "big_int" => "BigInt is unbounded; Rust integers are fixed-width and can overflow.",
        "number_precision" => {
            "Every number is a 64-bit float; integers above 2^53 lose precision and ** can overflow to Infinity."
        }
        "round_half_up" => {
            "Math.round rounds half toward positive infinity; Rust's f64::round rounds half away from zero."
        }
        "date_time" => "Date parsing and local-time arithmetic depend on the runtime and time zone.",
        "nullish" => {
            "typeof and undefined/null checks have no direct Rust equivalent; model them with Option or an enum."
        }
        _ => "",
    }
}

fn regex_note(pattern: Option<&str>) -> &'static str {
    let lookaround =
        pattern.is_some_and(|p| ["(?=", "(?!", "(?<", "\\1", "\\2"].iter().any(|marker| p.contains(marker)));
    if lookaround {
        "This pattern uses a lookaround or backreference, which Rust's regex crate does not support."
    } else {
        "JavaScript's regular expression syntax does not map one-to-one onto Rust's regex crate."
    }
}

pub(crate) fn hazards(outer: Node, src: &str, bound: &dyn Fn(&str) -> bool) -> Vec<Hazard> {
    let mut hazards: Vec<Hazard> = Vec::new();
    let mut add = |kind: &str, at: Node, text: Option<&str>| {
        hazards.push(Hazard {
            kind: kind.to_owned(),
            line: line(at),
            note: text.unwrap_or_else(|| note(kind)).to_owned(),
        });
    };
    descend(outer, &mut |node| match node.kind() {
        "binary_expression" | "augmented_assignment_expression" => {
            let operator = node.child_by_field_name("operator").map(|o| text_of(o, src)).unwrap_or("");
            let side = |name: &str| node.child_by_field_name(name).map(|n| n.kind()).unwrap_or("");
            let nullish = |kind: &str| matches!(kind, "null" | "undefined");
            if matches!(operator, "==" | "!=") && !nullish(side("left")) && !nullish(side("right")) {
                add("loose_equality", node, None);
            }
            match operator.trim_end_matches('=') {
                "|" | "&" | "^" | "<<" | ">>" | ">>>" => add("int32_bitwise", node, None),
                "**" => add("number_precision", node, None),
                _ => {}
            }
        }
        "unary_expression" => match node.child_by_field_name("operator").map(|o| text_of(o, src)) {
            Some("~") => add("int32_bitwise", node, None),
            Some("typeof") => add("nullish", node, None),
            _ => {}
        },
        "regex" => {
            let pattern = node.child_by_field_name("pattern").map(|p| text_of(p, src));
            add("regex", node, Some(regex_note(pattern)));
        }
        "number" if text_of(node, src).ends_with('n') && !text_of(node, src).starts_with("0x") => {
            add("big_int", node, None);
        }
        "call_expression" | "new_expression" => {
            let field = if node.kind() == "call_expression" { "function" } else { "constructor" };
            let Some(target) = node.child_by_field_name(field) else { return };
            let raw = text_of(target, src);
            let arguments = node.child_by_field_name("arguments").map(named).unwrap_or_default();
            if target.kind() == "member_expression" {
                let method = target.child_by_field_name("property").map(|p| text_of(p, src)).unwrap_or("");
                match method {
                    "toFixed" | "toPrecision" | "toExponential" | "toLocaleString" => add("float_format", node, None),
                    "sort" | "toSorted" if arguments.is_empty() => add("default_sort", node, None),
                    "charCodeAt" | "codePointAt" | "charAt" | "substr" | "substring" | "padStart" | "padEnd" => {
                        add("utf16_string", node, None);
                    }
                    _ => {}
                }
            }
            if bound(raw.split('.').next().unwrap_or(raw)) {
                return;
            }
            match raw {
                "parseInt" | "parseFloat" | "Number" | "Number.parseInt" | "Number.parseFloat" => {
                    add("parse_number", node, None);
                }
                "JSON.stringify" => add("json_format", node, None),
                "BigInt" => add("big_int", node, None),
                "Math.round" => add("round_half_up", node, None),
                "Math.pow" => add("number_precision", node, None),
                "Date" | "Date.parse" | "Date.UTC" => add("date_time", node, None),
                "RegExp" => {
                    let pattern = arguments.first().and_then(|a| string_value(*a, src));
                    add("regex", node, Some(regex_note(pattern.as_deref())));
                }
                _ => {}
            }
        }
        _ => {}
    });
    hazards.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.kind.cmp(&b.kind)));
    hazards.dedup_by(|a, b| a.line == b.line && a.kind == b.kind);
    hazards
}

/// Names of the error classes the unit throws.
pub(crate) fn raises(outer: Node, src: &str) -> Vec<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    descend(outer, &mut |node| {
        if node.kind() != "throw_statement" {
            return;
        }
        let Some(thrown) = named(node).into_iter().next() else { return };
        let target = match thrown.kind() {
            "new_expression" => thrown.child_by_field_name("constructor"),
            "call_expression" => thrown.child_by_field_name("function"),
            _ => None,
        };
        if let Some(target) = target.filter(|t| matches!(t.kind(), "identifier" | "member_expression")) {
            let raw = text_of(target, src);
            names.insert(raw.rsplit('.').next().unwrap_or(raw).to_owned());
        }
    });
    names.into_iter().collect()
}
