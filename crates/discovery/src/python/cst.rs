//! Helpers that read the tree-sitter Python tree the way CPython's `ast`
//! module would describe it.

use std::collections::VecDeque;
use tree_sitter::Node;

use crate::text;

pub use crate::syntax::{descend, line, named, text_of};

/// `ast` has no node for parentheses.
pub fn unparen(mut node: Node) -> Node {
    while node.kind() == "parenthesized_expression" {
        match named(node).first() {
            Some(inner) => node = *inner,
            None => break,
        }
    }
    node
}

pub fn dotted_name_text(node: Node, src: &str) -> String {
    named(node).iter().map(|part| text_of(*part, src)).collect::<Vec<_>>().join(".")
}

/// Dotted text of a Name/Attribute chain.
pub fn dotted(node: Node, src: &str) -> Option<String> {
    let node = unparen(node);
    match node.kind() {
        "identifier" => Some(text_of(node, src).to_owned()),
        "attribute" => {
            // The grammar parses `*a.b` in an expression list as `(*a).b`.
            let mut object = node.child_by_field_name("object")?;
            if object.kind() == "list_splat" {
                object = *named(object).first()?;
            }
            let base = dotted(object, src)?;
            let attr = node.child_by_field_name("attribute")?;
            Some(format!("{base}.{}", text_of(attr, src)))
        }
        "type" => dotted(*named(node).first()?, src),
        "member_type" => {
            let parts = named(node);
            let base = dotted(*parts.first()?, src)?;
            Some(format!("{base}.{}", text_of(*parts.get(1)?, src)))
        }
        _ => None,
    }
}

pub fn last_part(dotted: &str) -> &str {
    dotted.rsplit('.').next().unwrap_or(dotted)
}

/// A function or class statement, with its decorators.
#[derive(Clone, Copy)]
pub struct Def<'a> {
    /// The statement as `ast.walk` sees it, decorators included.
    pub outer: Node<'a>,
    /// The `def`/`class` itself, which is where `lineno` points.
    pub node: Node<'a>,
}

impl<'a> Def<'a> {
    pub fn is_class(&self) -> bool {
        self.node.kind() == "class_definition"
    }

    pub fn name(&self, src: &'a str) -> &'a str {
        self.node.child_by_field_name("name").map(|n| text_of(n, src)).unwrap_or("")
    }

    pub fn decorators(&self) -> Vec<Node<'a>> {
        if self.outer.kind() != "decorated_definition" {
            return Vec::new();
        }
        named(self.outer)
            .into_iter()
            .filter(|c| c.kind() == "decorator")
            .filter_map(|d| named(d).first().copied())
            .collect()
    }

    pub fn body(&self) -> Vec<Node<'a>> {
        self.node.child_by_field_name("body").map(block_statements).unwrap_or_default()
    }

    /// Positional bases of a class.
    pub fn bases(&self) -> Vec<Node<'a>> {
        self.node.child_by_field_name("superclasses").map(positional_args).unwrap_or_default()
    }

    pub fn start_line(&self) -> usize {
        line(self.node)
    }

    /// Where `ast` ends the statement: after its last token. tree-sitter
    /// also counts a trailing comment.
    fn last_token(&self) -> Node<'a> {
        let mut node = self.node;
        loop {
            let mut cursor = node.walk();
            let last =
                node.children(&mut cursor).filter(|c| c.kind() != "comment" && c.end_byte() > c.start_byte()).last();
            match last {
                Some(child) => node = child,
                None => return node,
            }
        }
    }

    pub fn end_line(&self) -> usize {
        self.last_token().end_position().row + 1
    }

    /// `ast.get_source_segment` of the statement.
    pub fn text(&self, src: &'a str) -> &'a str {
        &src[self.node.start_byte()..self.last_token().end_byte()]
    }
}

pub fn as_def(stmt: Node) -> Option<Def> {
    match stmt.kind() {
        "function_definition" | "class_definition" => Some(Def { outer: stmt, node: stmt }),
        "decorated_definition" => {
            let node = stmt.child_by_field_name("definition")?;
            Some(Def { outer: stmt, node })
        }
        _ => None,
    }
}

pub fn is_async(node: Node) -> bool {
    node.child(0).is_some_and(|c| c.kind() == "async")
}

pub fn block_statements(block: Node) -> Vec<Node> {
    named(block)
}

fn block_of(node: Node) -> Vec<Node> {
    named(node).into_iter().find(|c| c.kind() == "block").map(block_statements).unwrap_or_default()
}

fn else_branch<'a>(alternatives: &[Node<'a>], out: &mut Vec<Node<'a>>) {
    match alternatives.first() {
        Some(first) if first.kind() == "elif_clause" => out.push(*first),
        Some(first) => out.extend(block_of(*first)),
        None => {}
    }
}

/// Child statements in `ast` field order. `elif`, `except` and `case` are
/// nodes of their own in `ast`, so they are returned as entries here.
pub fn statement_children(node: Node) -> Vec<Node> {
    let mut out = Vec::new();
    match node.kind() {
        "module" | "block" => out = named(node),
        "decorated_definition" => {
            if let Some(def) = as_def(node) {
                out = def.body();
            }
        }
        "function_definition"
        | "class_definition"
        | "with_statement"
        | "except_clause"
        | "except_group_clause"
        | "case_clause" => out = block_of(node),
        "if_statement" => {
            out = block_of(node);
            let alternatives: Vec<Node> =
                named(node).into_iter().filter(|c| matches!(c.kind(), "elif_clause" | "else_clause")).collect();
            else_branch(&alternatives, &mut out);
        }
        "elif_clause" => {
            out = block_of(node);
            let mut rest = Vec::new();
            let mut next = node.next_named_sibling();
            while let Some(sibling) = next {
                if matches!(sibling.kind(), "elif_clause" | "else_clause") {
                    rest.push(sibling);
                }
                next = sibling.next_named_sibling();
            }
            else_branch(&rest, &mut out);
        }
        "for_statement" | "while_statement" => {
            out = block_of(node);
            for child in named(node) {
                if child.kind() == "else_clause" {
                    out.extend(block_of(child));
                }
            }
        }
        "try_statement" => {
            for child in named(node) {
                match child.kind() {
                    "block" => out.extend(block_statements(child)),
                    "except_clause" | "except_group_clause" => out.push(child),
                    "else_clause" | "finally_clause" => out.extend(block_of(child)),
                    _ => {}
                }
            }
        }
        "match_statement" => {
            for child in named(node) {
                if child.kind() == "block" {
                    out.extend(named(child).into_iter().filter(|c| c.kind() == "case_clause"));
                }
            }
        }
        _ => {}
    }
    out
}

/// Statements under `root` (not `root` itself) in `ast.walk` order.
pub fn walk_statements(root: Node) -> Vec<Node> {
    let mut out = Vec::new();
    let mut queue: VecDeque<Node> = statement_children(root).into();
    while let Some(node) = queue.pop_front() {
        queue.extend(statement_children(node));
        out.push(node);
    }
    out
}

pub struct Assign<'a> {
    pub targets: Vec<Node<'a>>,
    pub value: Option<Node<'a>>,
    pub annotated: bool,
    pub augmented: bool,
}

/// The assignment a statement makes, with chained targets flattened.
pub fn as_assign<'a>(stmt: Node<'a>) -> Option<Assign<'a>> {
    if stmt.kind() != "expression_statement" {
        return None;
    }
    let children = named(stmt);
    let first = *children.first()?;
    match first.kind() {
        "augmented_assignment" => Some(Assign {
            targets: vec![first.child_by_field_name("left")?],
            value: first.child_by_field_name("right"),
            annotated: false,
            augmented: true,
        }),
        "assignment" => {
            let annotated = first.child_by_field_name("type").is_some();
            let mut targets = vec![first.child_by_field_name("left")?];
            let mut value = first.child_by_field_name("right");
            while let Some(inner) = value.filter(|v| v.kind() == "assignment") {
                if let Some(left) = inner.child_by_field_name("left") {
                    targets.push(left);
                }
                value = inner.child_by_field_name("right");
            }
            Some(Assign { targets, value, annotated, augmented: false })
        }
        _ => None,
    }
}

/// The value of an expression statement that is not an assignment.
pub fn as_expr_statement(stmt: Node) -> Option<Node> {
    if stmt.kind() != "expression_statement" {
        return None;
    }
    let children = named(stmt);
    match children.as_slice() {
        [only] if !matches!(only.kind(), "assignment" | "augmented_assignment") => Some(*only),
        _ => None,
    }
}

/// Plain names an assignment target binds (`ast.Name` nodes inside it).
pub fn target_names<'a>(target: Node<'a>, src: &'a str, out: &mut Vec<&'a str>) {
    match target.kind() {
        "identifier" => out.push(text_of(target, src)),
        "attribute" => {
            if let Some(object) = target.child_by_field_name("object") {
                target_names(object, src, out);
            }
        }
        "keyword_argument" => {
            if let Some(value) = target.child_by_field_name("value") {
                target_names(value, src, out);
            }
        }
        _ => {
            for child in named(target) {
                target_names(child, src, out);
            }
        }
    }
}

pub fn is_sequence(node: Node) -> bool {
    matches!(unparen(node).kind(), "list" | "tuple" | "expression_list")
}

pub fn elements(node: Node) -> Vec<Node> {
    named(unparen(node))
}

/// Positional arguments of a call or class header (`ast.Call.args`).
pub fn positional_args(arguments: Node) -> Vec<Node> {
    if arguments.kind() != "argument_list" {
        return vec![arguments];
    }
    named(arguments).into_iter().filter(|c| !matches!(c.kind(), "keyword_argument" | "dictionary_splat")).collect()
}

pub fn keyword_args<'a>(arguments: Node<'a>, src: &'a str) -> Vec<(&'a str, Node<'a>)> {
    if arguments.kind() != "argument_list" {
        return Vec::new();
    }
    named(arguments)
        .into_iter()
        .filter(|c| c.kind() == "keyword_argument")
        .filter_map(|c| Some((text_of(c.child_by_field_name("name")?, src), c.child_by_field_name("value")?)))
        .collect()
}

pub struct Call<'a> {
    pub node: Node<'a>,
    pub func: Node<'a>,
    pub args: Vec<Node<'a>>,
    pub arguments: Node<'a>,
}

pub fn as_call(node: Node) -> Option<Call> {
    let node = unparen(node);
    if node.kind() != "call" {
        return None;
    }
    let arguments = node.child_by_field_name("arguments")?;
    Some(Call {
        node,
        func: unparen(node.child_by_field_name("function")?),
        args: positional_args(arguments),
        arguments,
    })
}

fn string_flags(node: Node, src: &str) -> (bool, bool) {
    let token = text_of(node, src);
    let prefix = token.split(['"', '\'']).next().unwrap_or("").to_ascii_lowercase();
    (prefix.contains('f') || prefix.contains('t'), prefix.contains('b'))
}

fn string_parts(node: Node) -> Vec<Node> {
    if node.kind() == "concatenated_string" { named(node) } else { vec![node] }
}

/// True for an `ast.JoinedStr`: an f-string, or a concatenation holding one.
pub fn is_joined_str(node: Node, src: &str) -> bool {
    matches!(node.kind(), "string" | "concatenated_string")
        && string_parts(node).iter().any(|part| string_flags(*part, src).0)
}

/// Value of an `ast.Constant` holding `str`.
pub fn const_str(node: Node, src: &str) -> Option<String> {
    let node = unparen(node);
    if !matches!(node.kind(), "string" | "concatenated_string") {
        return None;
    }
    let mut value = String::new();
    for part in string_parts(node) {
        let literal = text::py_literal(text_of(part, src))?;
        if literal.bytes || literal.formatted {
            return None;
        }
        value.push_str(&literal.value);
    }
    Some(value)
}

/// Value of an `ast.Constant` holding `bytes`, one char per byte.
pub fn const_bytes(node: Node, src: &str) -> Option<String> {
    let node = unparen(node);
    if !matches!(node.kind(), "string" | "concatenated_string") {
        return None;
    }
    let mut value = String::new();
    for part in string_parts(node) {
        let literal = text::py_literal(text_of(part, src))?;
        if !literal.bytes || literal.formatted {
            return None;
        }
        value.push_str(&literal.value);
    }
    Some(value)
}

/// `ast.get_docstring` before cleaning.
pub fn docstring(def: &Def, src: &str) -> Option<String> {
    let first = *def.body().first()?;
    const_str(as_expr_statement(first)?, src)
}
