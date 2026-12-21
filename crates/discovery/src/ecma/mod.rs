//! JavaScript and TypeScript analyzer. One repository often mixes the two,
//! so both are read in one pass and report as one language.

mod facts;
mod routes;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use sha2::{Digest, Sha256};
use tree_sitter::{Node, Parser, Tree};

use crate::report::{Analysis, FileRole, Member, Skipped, SourceFile, Unit};
use crate::syntax::{descend, first_error, line, named, text_of};
use crate::{fs, text};

pub const EXTENSIONS: &[&str] = &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];
const TYPESCRIPT_EXTENSIONS: &[&str] = &["ts", "tsx", "mts", "cts"];
pub const SKIP_DIRS: &[&str] =
    &[".next", ".nuxt", ".turbo", ".vercel", "coverage", "out", "vendor", "bower_components"];
const TEST_DIR_NAMES: &[&str] = &["__tests__", "__mocks__", "tests", "test", "e2e", "cypress"];
const TEST_FILE_STEMS: &[&str] = &["test", "tests", "spec"];
const UTIL_STEMS: &[&str] = &["utils", "util", "helpers", "helper", "common", "tools"];
const MODEL_BASE_SUFFIXES: &[&str] = &["Model", "Entity", "Document"];
const SUITE_CALLS: &[&str] = &["describe", "context", "suite"];
const TEST_CALLS: &[&str] = &["it", "test", "specify"];

/// What a name in a file's top-level scope stands for.
#[derive(Clone)]
pub(crate) enum Binding {
    Unit,
    Local,
    /// `import { name } from spec`
    Named(String, String),
    /// `import x from spec`
    Default(String),
    /// `import * as x from spec`
    Namespace(String),
    /// `const x = require(spec)`
    Required(String),
}

enum Export {
    Local(String),
    From(String, String),
}

pub(crate) struct Def<'a> {
    pub name: String,
    /// The whole statement, including `export`.
    pub outer: Node<'a>,
    /// The function or class itself.
    pub node: Node<'a>,
    pub is_class: bool,
}

pub(crate) struct EcmaFile {
    pub path: String,
    pub source: String,
    pub tree: Tree,
    pub is_test: bool,
}

pub(crate) struct Scope<'a> {
    pub defs: Vec<Def<'a>>,
    pub ns: HashMap<String, Binding>,
    exports: HashMap<String, Export>,
    stars: Vec<String>,
}

fn is_test_file(parts: &[&str]) -> bool {
    if parts[..parts.len() - 1].iter().any(|part| TEST_DIR_NAMES.contains(part)) {
        return true;
    }
    let name = parts.last().copied().unwrap_or("");
    let stem = name.split('.').next().unwrap_or("");
    name.contains(".test.") || name.contains(".spec.") || name.contains(".stories.") || TEST_FILE_STEMS.contains(&stem)
}

/// Text of a string literal without its quotes, when it has no substitution.
pub(crate) fn string_value(node: Node, src: &str) -> Option<String> {
    match node.kind() {
        "string" => {
            let raw = text_of(node, src);
            Some(raw.get(1..raw.len().saturating_sub(1)).unwrap_or("").to_owned())
        }
        "template_string" if !named(node).iter().any(|c| c.kind() == "template_substitution") => {
            let raw = text_of(node, src);
            Some(raw.get(1..raw.len().saturating_sub(1)).unwrap_or("").to_owned())
        }
        _ => None,
    }
}

fn is_function(node: Node) -> bool {
    matches!(
        node.kind(),
        "arrow_function"
            | "function_expression"
            | "generator_function"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
    )
}

fn is_class(node: Node) -> bool {
    matches!(node.kind(), "class" | "class_declaration" | "abstract_class_declaration")
}

/// The module a `require("x")` call names.
fn required_module(node: Node, src: &str) -> Option<String> {
    if node.kind() != "call_expression" {
        return None;
    }
    let callee = node.child_by_field_name("function")?;
    if callee.kind() != "identifier" || text_of(callee, src) != "require" {
        return None;
    }
    string_value(*named(node.child_by_field_name("arguments")?).first()?, src)
}

/// Names a binding pattern introduces, with the property each came from.
fn pattern_names<'a>(node: Node, src: &'a str, out: &mut Vec<(&'a str, &'a str)>) {
    match node.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => {
            let name = text_of(node, src);
            out.push((name, name));
        }
        "pair_pattern" => {
            let key = node.child_by_field_name("key").map(|k| text_of(k, src)).unwrap_or("");
            let before = out.len();
            if let Some(value) = node.child_by_field_name("value") {
                pattern_names(value, src, out);
            }
            if out.len() == before + 1 {
                out[before].1 = key;
            }
        }
        "assignment_pattern" | "object_assignment_pattern" => {
            if let Some(left) = node.child_by_field_name("left") {
                pattern_names(left, src, out);
            }
        }
        "required_parameter" | "optional_parameter" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                pattern_names(pattern, src, out);
            }
        }
        "object_pattern" | "array_pattern" | "rest_pattern" => {
            for child in named(node) {
                pattern_names(child, src, out);
            }
        }
        _ => {}
    }
}

/// `module.exports` or `exports`, and the property assigned on it if any.
fn commonjs_target<'a>(left: Node, src: &'a str) -> Option<Option<&'a str>> {
    let raw = text_of(left, src);
    if raw == "module.exports" {
        return Some(None);
    }
    if left.kind() != "member_expression" {
        return None;
    }
    let object = text_of(left.child_by_field_name("object")?, src);
    let property = left.child_by_field_name("property")?;
    (object == "module.exports" || object == "exports").then(|| Some(text_of(property, src)))
}

fn scope_of<'a>(file: &'a EcmaFile) -> Scope<'a> {
    let src = file.source.as_str();
    let mut scope = Scope { defs: Vec::new(), ns: HashMap::new(), exports: HashMap::new(), stars: Vec::new() };
    for stmt in named(file.tree.root_node()) {
        let exported = stmt.kind() == "export_statement";
        let mut cursor = stmt.walk();
        let is_default = exported && stmt.children(&mut cursor).any(|c| c.kind() == "default");
        let inner = if exported {
            stmt.child_by_field_name("declaration").or_else(|| stmt.child_by_field_name("value"))
        } else {
            Some(stmt)
        };
        let source = stmt.child_by_field_name("source").and_then(|s| string_value(s, src));
        let declare = |scope: &mut Scope<'a>, name: String, node: Node<'a>| {
            scope.ns.insert(name.clone(), Binding::Unit);
            if exported {
                let key = if is_default { "default".to_owned() } else { name.clone() };
                scope.exports.insert(key, Export::Local(name.clone()));
            }
            scope.defs.push(Def { name, outer: stmt, node, is_class: is_class(node) });
        };

        if stmt.kind() == "import_statement" {
            let Some(spec) = source else { continue };
            for clause in named(stmt).into_iter().filter(|c| c.kind() == "import_clause") {
                for part in named(clause) {
                    match part.kind() {
                        "identifier" => {
                            scope.ns.insert(text_of(part, src).to_owned(), Binding::Default(spec.clone()));
                        }
                        "namespace_import" => {
                            if let Some(name) = named(part).first() {
                                scope.ns.insert(text_of(*name, src).to_owned(), Binding::Namespace(spec.clone()));
                            }
                        }
                        "named_imports" => {
                            for specifier in named(part) {
                                let Some(name) = specifier.child_by_field_name("name") else { continue };
                                let alias = specifier.child_by_field_name("alias").unwrap_or(name);
                                scope.ns.insert(
                                    text_of(alias, src).to_owned(),
                                    Binding::Named(spec.clone(), text_of(name, src).to_owned()),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            continue;
        }

        if exported && inner.is_none() {
            let clauses: Vec<Node> = named(stmt).into_iter().filter(|c| c.kind() == "export_clause").collect();
            for specifier in clauses.iter().flat_map(|clause| named(*clause)) {
                let Some(name) = specifier.child_by_field_name("name") else { continue };
                let alias = specifier.child_by_field_name("alias").unwrap_or(name);
                let name = text_of(name, src).to_owned();
                let export = match &source {
                    Some(spec) => Export::From(spec.clone(), name),
                    None => Export::Local(name),
                };
                scope.exports.insert(text_of(alias, src).to_owned(), export);
            }
            if let (true, Some(spec)) = (clauses.is_empty(), source) {
                scope.stars.push(spec);
            }
            continue;
        }

        let Some(inner) = inner else { continue };
        match inner.kind() {
            _ if is_function(inner) || is_class(inner) => {
                let name = inner.child_by_field_name("name").map_or("default", |n| text_of(n, src));
                declare(&mut scope, name.to_owned(), inner);
            }
            "identifier" if is_default => {
                scope.exports.insert("default".to_owned(), Export::Local(text_of(inner, src).to_owned()));
            }
            "lexical_declaration" | "variable_declaration" => {
                for declarator in named(inner).into_iter().filter(|c| c.kind() == "variable_declarator") {
                    let Some(target) = declarator.child_by_field_name("name") else { continue };
                    let value = declarator.child_by_field_name("value");
                    let mut names = Vec::new();
                    pattern_names(target, src, &mut names);
                    if let Some(spec) = value.and_then(|v| required_module(v, src)) {
                        for (name, property) in names {
                            let binding = if target.kind() == "identifier" {
                                Binding::Required(spec.clone())
                            } else {
                                Binding::Named(spec.clone(), property.to_owned())
                            };
                            scope.ns.insert(name.to_owned(), binding);
                        }
                    } else if let (Some(value), "identifier") =
                        (value.filter(|v| is_function(*v) || is_class(*v)), target.kind())
                    {
                        declare(&mut scope, text_of(target, src).to_owned(), value);
                    } else {
                        for (name, _) in names {
                            scope.ns.insert(name.to_owned(), Binding::Local);
                            if exported {
                                scope.exports.insert(name.to_owned(), Export::Local(name.to_owned()));
                            }
                        }
                    }
                }
            }
            "expression_statement" => {
                let Some(assign) = named(inner).into_iter().find(|c| c.kind() == "assignment_expression") else {
                    continue;
                };
                let (Some(left), Some(right)) =
                    (assign.child_by_field_name("left"), assign.child_by_field_name("right"))
                else {
                    continue;
                };
                let Some(property) = commonjs_target(left, src) else { continue };
                let key = property.unwrap_or("default");
                if is_function(right) || is_class(right) {
                    let own = right.child_by_field_name("name").map(|n| text_of(n, src));
                    let name = property.or(own).unwrap_or("default").to_owned();
                    scope.ns.entry(name.clone()).or_insert(Binding::Unit);
                    scope.exports.insert(key.to_owned(), Export::Local(name.clone()));
                    scope.defs.push(Def { name, outer: stmt, node: right, is_class: is_class(right) });
                } else if right.kind() == "identifier" {
                    scope.exports.insert(key.to_owned(), Export::Local(text_of(right, src).to_owned()));
                } else if let (None, "object") = (property, right.kind()) {
                    for entry in named(right) {
                        match entry.kind() {
                            "shorthand_property_identifier" => {
                                let name = text_of(entry, src).to_owned();
                                scope.exports.insert(name.clone(), Export::Local(name));
                            }
                            "pair" => {
                                let (Some(key), Some(value)) =
                                    (entry.child_by_field_name("key"), entry.child_by_field_name("value"))
                                else {
                                    continue;
                                };
                                if value.kind() == "identifier" {
                                    scope.exports.insert(
                                        text_of(key, src).to_owned(),
                                        Export::Local(text_of(value, src).to_owned()),
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    scope
}

/// Index of the repository file an import specifier names, if it is one.
fn resolve_module(from: &str, spec: &str, by_path: &HashMap<&str, usize>) -> Option<usize> {
    if !spec.starts_with('.') {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in spec.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let base = parts.join("/");
    if let Some(index) = by_path.get(base.as_str()) {
        return Some(*index);
    }
    // `./a.js` in TypeScript source names `a.ts`.
    let stem = EXTENSIONS.iter().find_map(|ext| base.strip_suffix(&format!(".{ext}"))).unwrap_or(&base);
    let candidates = EXTENSIONS.iter().flat_map(|ext| [format!("{stem}.{ext}"), format!("{base}/index.{ext}")]);
    candidates.into_iter().find_map(|path| by_path.get(path.as_str()).copied())
}

/// Package name of an import that leaves the repository.
fn package_root(spec: &str) -> String {
    let spec = spec.strip_prefix("node:").unwrap_or(spec);
    let mut parts = spec.split('/');
    let first = parts.next().unwrap_or("");
    match parts.next() {
        Some(second) if first.starts_with('@') => format!("{first}/{second}"),
        _ => first.to_owned(),
    }
}

pub(crate) struct Repo<'a> {
    pub files: &'a [EcmaFile],
    pub scopes: Vec<Scope<'a>>,
    by_path: HashMap<&'a str, usize>,
}

impl Repo<'_> {
    /// `(file index, unit name)` behind an exported name.
    fn exported(&self, file: usize, name: &str, depth: usize) -> Option<(usize, String)> {
        if depth > 10 {
            return None;
        }
        let scope = &self.scopes[file];
        let from = self.files[file].path.as_str();
        match scope.exports.get(name) {
            Some(Export::Local(local)) => match scope.ns.get(local) {
                Some(Binding::Unit) => Some((file, local.clone())),
                Some(Binding::Named(spec, imported)) => {
                    self.exported(resolve_module(from, spec, &self.by_path)?, imported, depth + 1)
                }
                Some(Binding::Default(spec) | Binding::Required(spec)) => {
                    self.exported(resolve_module(from, spec, &self.by_path)?, "default", depth + 1)
                }
                _ => None,
            },
            Some(Export::From(spec, imported)) => {
                self.exported(resolve_module(from, spec, &self.by_path)?, imported, depth + 1)
            }
            None => scope
                .stars
                .iter()
                .find_map(|spec| self.exported(resolve_module(from, spec, &self.by_path)?, name, depth + 1)),
        }
    }

    /// The unit id an identifier in `file` refers to.
    pub fn unit_id(&self, file: usize, name: &str) -> Option<String> {
        let mut refs = References::default();
        self.resolve(file, name, None, &mut refs);
        refs.deps.into_iter().next().map(|(target, unit)| format!("{}::{unit}", self.files[target].path))
    }

    fn resolve(&self, file: usize, name: &str, property: Option<&str>, refs: &mut References) {
        let from = self.files[file].path.as_str();
        let (spec, wanted) = match self.scopes[file].ns.get(name) {
            Some(Binding::Unit) if property.is_none() => {
                refs.deps.insert((file, name.to_owned()));
                return;
            }
            Some(Binding::Named(spec, imported)) if property.is_none() => (spec, Some(imported.as_str())),
            Some(Binding::Default(spec)) if property.is_none() => (spec, Some("default")),
            Some(Binding::Namespace(spec)) => (spec, property),
            Some(Binding::Required(spec)) => (spec, property.or(Some("default"))),
            _ => return,
        };
        match resolve_module(from, spec, &self.by_path) {
            Some(target) => refs.deps.extend(wanted.and_then(|wanted| self.exported(target, wanted, 0))),
            None if spec.starts_with('.') => {}
            None => {
                refs.packages.insert(package_root(spec));
                refs.modules.insert(spec.strip_prefix("node:").unwrap_or(spec).to_owned());
            }
        }
    }

    /// What the code under `node` refers to outside itself.
    pub fn references(&self, file: usize, node: Node, locals: &HashSet<&str>) -> References {
        let src = self.files[file].source.as_str();
        let mut refs = References::default();
        descend(node, &mut |at| match at.kind() {
            "identifier" | "shorthand_property_identifier" | "type_identifier" => {
                let name = text_of(at, src);
                if !locals.contains(name) {
                    self.resolve(file, name, None, &mut refs);
                }
            }
            "member_expression" => {
                let (Some(object), Some(property)) =
                    (at.child_by_field_name("object"), at.child_by_field_name("property"))
                else {
                    return;
                };
                let name = text_of(object, src);
                if object.kind() == "identifier" && !locals.contains(name) {
                    self.resolve(file, name, Some(text_of(property, src)), &mut refs);
                }
            }
            _ => {}
        });
        refs
    }
}

#[derive(Default)]
pub(crate) struct References {
    pub deps: BTreeSet<(usize, String)>,
    pub packages: BTreeSet<String>,
    pub modules: BTreeSet<String>,
}

/// Names bound inside `node`: parameters, variables, nested declarations.
pub(crate) fn local_names<'a>(node: Node, src: &'a str) -> HashSet<&'a str> {
    let mut found = Vec::new();
    descend(node, &mut |at| match at.kind() {
        "variable_declarator" => {
            if let Some(name) = at.child_by_field_name("name") {
                pattern_names(name, src, &mut found);
            }
        }
        "formal_parameters" => {
            for parameter in named(at) {
                pattern_names(parameter, src, &mut found);
            }
        }
        "arrow_function" | "catch_clause" => {
            if let Some(parameter) = at.child_by_field_name("parameter") {
                pattern_names(parameter, src, &mut found);
            }
        }
        "for_in_statement" => {
            if let Some(left) = at.child_by_field_name("left") {
                pattern_names(left, src, &mut found);
            }
        }
        "function_declaration" | "generator_function_declaration" | "class_declaration" if at != node => {
            if let Some(name) = at.child_by_field_name("name") {
                found.push((text_of(name, src), ""));
            }
        }
        _ => {}
    });
    found.into_iter().map(|(name, _)| name).collect()
}

/// The declaration up to its body, on one line.
fn signature(outer: Node, node: Node, src: &str) -> String {
    let start = if outer.byte_range().contains(&node.start_byte()) { outer.start_byte() } else { node.start_byte() };
    let end = node.child_by_field_name("body").map_or(node.end_byte(), |body| body.start_byte());
    let head: Vec<&str> = src[start..end].split_whitespace().collect();
    let head = head.join(" ");
    let head = head.trim_end_matches(';').trim_end();
    head.strip_suffix("=>").unwrap_or(head).trim_end().to_owned()
}

/// First line of the JSDoc block directly above the statement.
fn doc(outer: Node, src: &str) -> Option<String> {
    let comment = outer.prev_sibling().filter(|c| c.kind() == "comment")?;
    if comment.end_position().row + 1 < outer.start_position().row {
        return None;
    }
    let body = text_of(comment, src).strip_prefix("/**")?.strip_suffix("*/")?;
    let mut lines = body.lines().map(|l| l.trim().trim_start_matches('*').trim());
    lines.find(|l| !l.is_empty() && !l.starts_with('@')).map(str::to_owned)
}

fn members(class: Node, src: &str) -> Vec<Member> {
    let Some(body) = class.child_by_field_name("body") else { return Vec::new() };
    named(body)
        .into_iter()
        .filter_map(|member| {
            let function = match member.kind() {
                "method_definition" | "abstract_method_signature" | "method_signature" => member,
                "public_field_definition" | "field_definition" => {
                    member.child_by_field_name("value").filter(|value| is_function(*value))?
                }
                _ => return None,
            };
            let name = member.child_by_field_name("name").or_else(|| member.child_by_field_name("property"))?;
            Some(Member {
                name: text_of(name, src).to_owned(),
                start_line: line(member),
                end_line: member.end_position().row + 1,
                signature: signature(member, function, src),
            })
        })
        .collect()
}

/// Name of the class a class extends.
fn base_class<'a>(class: Node, src: &'a str) -> Option<&'a str> {
    let heritage = named(class).into_iter().find(|c| c.kind() == "class_heritage")?;
    let first = *named(heritage).first()?;
    let value = if first.kind() == "extends_clause" { first.child_by_field_name("value")? } else { first };
    let name = text_of(value, src);
    name.rsplit('.').next()
}

fn test_coverage(repo: &Repo, file: usize, out: &mut Vec<(String, String)>) {
    fn callee<'a>(mut node: Node, src: &'a str) -> Option<&'a str> {
        loop {
            match node.kind() {
                "identifier" => return Some(text_of(node, src)),
                "call_expression" => node = node.child_by_field_name("function")?,
                "member_expression" => node = node.child_by_field_name("object")?,
                _ => return None,
            }
        }
    }
    fn scan(repo: &Repo, file: usize, node: Node, prefix: &str, out: &mut Vec<(String, String)>) {
        let entry = &repo.files[file];
        let src = entry.source.as_str();
        for child in named(node) {
            let called = (child.kind() == "call_expression").then(|| callee(child, src)).flatten();
            let title = child
                .child_by_field_name("arguments")
                .and_then(|arguments| string_value(*named(arguments).first()?, src));
            match (called, title) {
                (Some(name), Some(title)) if SUITE_CALLS.contains(&name) => {
                    scan(repo, file, child, &format!("{prefix}{title} > "), out);
                }
                (Some(name), Some(title)) if TEST_CALLS.contains(&name) => {
                    let refs = repo.references(file, child, &local_names(child, src));
                    for (target, unit) in refs.deps {
                        out.push((
                            format!("{}::{unit}", repo.files[target].path),
                            format!("{}::{prefix}{title}", entry.path),
                        ));
                    }
                }
                _ => scan(repo, file, child, prefix, out),
            }
        }
    }
    scan(repo, file, repo.files[file].tree.root_node(), "", out);
}

/// Bytes of source inside nodes the parser could not make sense of.
fn error_bytes(node: Node) -> usize {
    if node.is_error() {
        return node.byte_range().len();
    }
    if !node.has_error() {
        return 0;
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).map(error_bytes).sum()
}

pub fn analyze(repo_dir: &Path) -> Analysis {
    let mut files: Vec<EcmaFile> = Vec::new();
    let mut skipped: Vec<Skipped> = Vec::new();
    let mut typescript_files = 0;
    for path in fs::source_files(repo_dir, EXTENSIONS, SKIP_DIRS) {
        let rel = fs::rel_posix(repo_dir, &path);
        if rel.ends_with(".d.ts") || rel.ends_with(".min.js") {
            continue;
        }
        let extension = rel.rsplit('.').next().unwrap_or("");
        let language = match extension {
            "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
            "ts" | "mts" | "cts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            _ => tree_sitter_javascript::LANGUAGE.into(),
        };
        let mut parser = Parser::new();
        parser.set_language(&language).expect("the grammar loads");
        let source = match std::fs::read(&path).map(String::from_utf8) {
            Ok(Ok(source)) => text::universal_newlines(&source),
            Ok(Err(error)) => {
                skipped.push(Skipped { file: rel, reason: format!("UnicodeDecodeError: {error}") });
                continue;
            }
            Err(error) => {
                skipped.push(Skipped { file: rel, reason: format!("OSError: {error}") });
                continue;
            }
        };
        let tree = match parser.parse(&source, None) {
            // The grammar trails the newest TypeScript syntax and recovers
            // around what it does not know, so a file is only given up on
            // when most of it failed to parse.
            Some(tree) if error_bytes(tree.root_node()) * 5 <= source.len() => tree,
            tree => {
                let at = tree.as_ref().and_then(|t| first_error(t.root_node())).map_or(1, line);
                let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
                skipped.push(Skipped { file: rel, reason: format!("SyntaxError: invalid syntax ({name}, line {at})") });
                continue;
            }
        };
        typescript_files += usize::from(TYPESCRIPT_EXTENSIONS.contains(&extension));
        let parts: Vec<&str> = rel.split('/').collect();
        files.push(EcmaFile { is_test: is_test_file(&parts), path: rel, source, tree });
    }

    let repo = Repo {
        files: &files,
        scopes: files.iter().map(scope_of).collect(),
        by_path: files.iter().enumerate().map(|(index, file)| (file.path.as_str(), index)).collect(),
    };

    let mut units: Vec<Unit> = Vec::new();
    let mut file_units: Vec<Vec<usize>> = vec![Vec::new(); files.len()];
    let mut found_routes = Vec::new();
    let mut route_frameworks = BTreeSet::new();
    let mut coverage = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let src = file.source.as_str();
        if file.is_test {
            test_coverage(&repo, index, &mut coverage);
            continue;
        }
        for def in &repo.scopes[index].defs {
            let id = format!("{}::{}", file.path, def.name);
            let locals = local_names(def.node, src);
            let refs = repo.references(index, def.outer, &locals);
            let bound = |name: &str| locals.contains(name) || repo.scopes[index].ns.contains_key(name);
            file_units[index].push(units.len());
            units.push(Unit {
                is_class: def.is_class,
                name: def.name.clone(),
                file: file.path.clone(),
                start_line: line(def.outer),
                end_line: def.outer.end_position().row + 1,
                signature: signature(def.outer, def.node, src),
                doc: doc(def.outer, src),
                members: if def.is_class { members(def.node, src) } else { Vec::new() },
                depends_on: refs
                    .deps
                    .iter()
                    .map(|(target, unit)| format!("{}::{unit}", files[*target].path))
                    .filter(|dep| *dep != id)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                imports: refs.packages.iter().cloned().collect(),
                effects: facts::effects(def.outer, src, &refs, &bound),
                raises: facts::raises(def.outer, src),
                hazards: facts::hazards(def.outer, src, &bound),
                sha256: Sha256::digest(text_of(def.outer, src).as_bytes()).iter().map(|b| format!("{b:02x}")).collect(),
                is_model: def.is_class
                    && base_class(def.node, src)
                        .is_some_and(|base| MODEL_BASE_SUFFIXES.iter().any(|suffix| base.ends_with(suffix))),
                id,
            });
        }
        let routes = routes::find_routes(&repo, index);
        if let Some(route) = routes.first() {
            route_frameworks.insert(route.framework.clone());
        }
        found_routes.extend(routes);
    }

    Analysis {
        language: if typescript_files * 2 >= files.len() && typescript_files > 0 { "typescript" } else { "javascript" },
        files: files
            .iter()
            .zip(file_units)
            .map(|(file, units)| SourceFile {
                path: file.path.clone(),
                lines: text::line_count(&file.source),
                role: if file.is_test { FileRole::Test } else { FileRole::Source },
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
