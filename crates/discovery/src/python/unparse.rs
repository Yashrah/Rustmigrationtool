//! `ast.unparse` (CPython 3.12) for the expressions that appear in function
//! and class headers. Kinds it does not know are written as their source.

use tree_sitter::Node;

use super::cst::{self, named, text_of, unparen};
use crate::text;

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Prec {
    NamedExpr,
    Tuple,
    Test,
    Or,
    And,
    Not,
    Cmp,
    Bor,
    Bxor,
    Band,
    Shift,
    Arith,
    Term,
    Factor,
    Power,
    Await,
    Atom,
}

impl Prec {
    fn next(self) -> Prec {
        use Prec::*;
        match self {
            NamedExpr => Tuple,
            Tuple => Test,
            Test => Or,
            Or => And,
            And => Not,
            Not => Cmp,
            Cmp => Bor,
            Bor => Bxor,
            Bxor => Band,
            Band => Shift,
            Shift => Arith,
            Arith => Term,
            Term => Factor,
            Factor => Power,
            Power => Await,
            Await | Atom => Atom,
        }
    }
}

struct Unparser<'s> {
    src: &'s str,
    out: String,
}

pub fn expression(node: Node, src: &str) -> String {
    let mut unparser = Unparser { src, out: String::new() };
    unparser.expr(node, Prec::Test);
    unparser.out
}

struct Param<'a> {
    name: &'a str,
    annotation: Option<Node<'a>>,
    default: Option<Node<'a>>,
}

/// `ast.unparse(node.args)` for a `parameters` or `lambda_parameters` node.
pub fn parameters(node: Node, src: &str) -> String {
    let mut unparser = Unparser { src, out: String::new() };
    unparser.params(node);
    unparser.out
}

impl<'s> Unparser<'s> {
    fn w(&mut self, text: &str) {
        self.out.push_str(text);
    }

    fn param(&mut self, param: &Param) {
        self.w(param.name);
        if let Some(annotation) = param.annotation {
            self.w(": ");
            self.expr(annotation, Prec::Test);
        }
    }

    fn params(&mut self, node: Node) {
        let src = self.src;
        let mut regular: Vec<Param> = Vec::new();
        let mut posonly = 0;
        let mut star = false;
        let mut vararg: Option<Param> = None;
        let mut kwonly: Vec<Param> = Vec::new();
        let mut kwarg: Option<Param> = None;
        let splat_name = |n: Node| named(n).first().map(|c| text_of(*c, src)).unwrap_or("");
        for child in named(node) {
            let field = |name: &str| child.child_by_field_name(name);
            let mut param = Param { name: "", annotation: None, default: None };
            let mut kind = child.kind();
            match kind {
                "identifier" => param.name = text_of(child, src),
                "default_parameter" | "typed_default_parameter" => {
                    param.name = field("name").map(|n| text_of(n, src)).unwrap_or("");
                    param.annotation = field("type");
                    param.default = field("value");
                    kind = "identifier";
                }
                "typed_parameter" => {
                    param.annotation = field("type");
                    match named(child).first() {
                        Some(first) if first.kind() == "identifier" => {
                            param.name = text_of(*first, src);
                            kind = "identifier";
                        }
                        Some(first) => {
                            param.name = splat_name(*first);
                            kind = first.kind();
                        }
                        None => {}
                    }
                }
                "list_splat_pattern" | "dictionary_splat_pattern" => param.name = splat_name(child),
                _ => {}
            }
            match kind {
                "positional_separator" => posonly = regular.len(),
                "keyword_separator" => star = true,
                "list_splat_pattern" => {
                    star = true;
                    vararg = Some(param);
                }
                "dictionary_splat_pattern" => kwarg = Some(param),
                "identifier" if star => kwonly.push(param),
                "identifier" => regular.push(param),
                _ => {}
            }
        }
        let mut first = true;
        for (index, param) in regular.iter().enumerate() {
            if !first {
                self.w(", ");
            }
            first = false;
            self.param(param);
            if let Some(default) = param.default {
                self.w("=");
                self.expr(default, Prec::Test);
            }
            if index + 1 == posonly {
                self.w(", /");
            }
        }
        if vararg.is_some() || !kwonly.is_empty() {
            if !first {
                self.w(", ");
            }
            first = false;
            self.w("*");
            if let Some(vararg) = &vararg {
                self.param(vararg);
            }
        }
        for param in &kwonly {
            self.w(", ");
            self.param(param);
            if let Some(default) = param.default {
                self.w("=");
                self.expr(default, Prec::Test);
            }
        }
        if let Some(kwarg) = &kwarg {
            if !first {
                self.w(", ");
            }
            self.w("**");
            self.param(kwarg);
        }
    }

    fn parens(&mut self, needed: bool, body: impl FnOnce(&mut Self)) {
        if needed {
            self.w("(");
        }
        body(self);
        if needed {
            self.w(")");
        }
    }

    fn items(&mut self, items: &[Node], prec: Prec) {
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                self.w(", ");
            }
            self.expr(*item, prec);
        }
    }

    /// `items_view`: a one-element tuple keeps its trailing comma.
    fn tuple_items(&mut self, items: &[Node]) {
        if let [only] = items {
            self.expr(*only, Prec::Test);
            self.w(",");
        } else {
            self.items(items, Prec::Test);
        }
    }

    fn comprehension(&mut self, node: Node, open: &str, close: &str) {
        self.w(open);
        let children = named(node);
        for child in &children {
            match child.kind() {
                "for_in_clause" => {
                    self.w(if cst::is_async(*child) { " async for " } else { " for " });
                    if let Some(left) = child.child_by_field_name("left") {
                        self.expr(left, Prec::Tuple);
                    }
                    self.w(" in ");
                    if let Some(right) = child.child_by_field_name("right") {
                        self.expr(right, Prec::Or);
                    }
                }
                "if_clause" => {
                    self.w(" if ");
                    if let Some(test) = named(*child).first() {
                        self.expr(*test, Prec::Or);
                    }
                }
                "pair" => self.pair(*child),
                _ => self.expr(*child, Prec::Test),
            }
        }
        self.w(close);
    }

    fn pair(&mut self, node: Node) {
        if let Some(key) = node.child_by_field_name("key") {
            self.expr(key, Prec::Test);
        }
        self.w(": ");
        if let Some(value) = node.child_by_field_name("value") {
            self.expr(value, Prec::Test);
        }
    }

    fn call_args(&mut self, arguments: Node) {
        let src = self.src;
        self.w("(");
        if arguments.kind() != "argument_list" {
            self.expr(arguments, Prec::Test);
            self.w(")");
            return;
        }
        let children = named(arguments);
        let is_keyword = |n: &Node| matches!(n.kind(), "keyword_argument" | "dictionary_splat");
        let mut first = true;
        for child in children.iter().filter(|c| !is_keyword(c)).chain(children.iter().filter(|c| is_keyword(c))) {
            if !first {
                self.w(", ");
            }
            first = false;
            match child.kind() {
                "keyword_argument" => {
                    if let Some(name) = child.child_by_field_name("name") {
                        self.w(text_of(name, src));
                    }
                    self.w("=");
                    if let Some(value) = child.child_by_field_name("value") {
                        self.expr(value, Prec::Test);
                    }
                }
                "dictionary_splat" => {
                    self.w("**");
                    if let Some(value) = named(*child).first() {
                        self.expr(*value, Prec::Test);
                    }
                }
                _ => self.expr(*child, Prec::Test),
            }
        }
        self.w(")");
    }

    fn bool_values<'a>(&self, node: Node<'a>, operator: &str, out: &mut Vec<Node<'a>>) {
        let left = node.child_by_field_name("left");
        match left {
            Some(left)
                if left.kind() == "boolean_operator"
                    && left.child_by_field_name("operator").is_some_and(|o| text_of(o, self.src) == operator) =>
            {
                self.bool_values(left, operator, out)
            }
            Some(left) => out.push(left),
            None => {}
        }
        if let Some(right) = node.child_by_field_name("right") {
            out.push(right);
        }
    }

    fn expr(&mut self, node: Node, prec: Prec) {
        let src = self.src;
        let node = unparen(node);
        let field = |name: &str| node.child_by_field_name(name);
        match node.kind() {
            "type" => {
                if let Some(inner) = named(node).first() {
                    self.expr(*inner, prec);
                }
            }
            "identifier" | "none" | "true" | "false" => self.w(text_of(node, src)),
            "generic_type" => {
                let parts = named(node);
                if let Some(value) = parts.first() {
                    self.expr(*value, Prec::Atom);
                }
                self.w("[");
                let indexes = parts.get(1).map(|p| named(*p)).unwrap_or_default();
                match indexes.as_slice() {
                    [only] => self.expr(*only, Prec::Test),
                    many => self.tuple_items(many),
                }
                self.w("]");
            }
            "union_type" => {
                let parts = named(node);
                self.parens(prec > Prec::Bor, |u| {
                    if let [left, right] = parts.as_slice() {
                        u.expr(*left, Prec::Bor);
                        u.w(" | ");
                        u.expr(*right, Prec::Bor);
                    }
                });
            }
            "member_type" => {
                let parts = named(node);
                if let [value, attribute] = parts.as_slice() {
                    self.expr(*value, Prec::Atom);
                    self.w(".");
                    self.w(text_of(*attribute, src));
                }
            }
            "splat_type" => {
                let text = text_of(node, src);
                self.w(if text.starts_with("**") { "**" } else { "*" });
                if let Some(value) = named(node).first() {
                    self.expr(*value, Prec::Bor);
                }
            }
            "ellipsis" => self.w("..."),
            "integer" | "float" => self.w(&text::py_repr_number(text_of(node, src))),
            "string" | "concatenated_string" => {
                if let Some(value) = cst::const_str(node, src) {
                    self.w(&text::py_repr(&value));
                } else if let Some(value) = cst::const_bytes(node, src) {
                    self.w(&text::py_repr_bytes(&value));
                } else {
                    self.w(text_of(node, src));
                }
            }
            "attribute" => {
                if let Some(object) = field("object") {
                    self.expr(object, Prec::Atom);
                    if unparen(object).kind() == "integer" {
                        self.w(" ");
                    }
                }
                self.w(".");
                if let Some(attribute) = field("attribute") {
                    self.w(text_of(attribute, src));
                }
            }
            "call" => {
                if let Some(function) = field("function") {
                    self.expr(function, Prec::Atom);
                }
                match field("arguments") {
                    Some(arguments) => self.call_args(arguments),
                    None => self.w("()"),
                }
            }
            "subscript" => {
                if let Some(value) = field("value") {
                    self.expr(value, Prec::Atom);
                }
                self.w("[");
                let mut cursor = node.walk();
                let indexes: Vec<Node> =
                    node.children_by_field_name("subscript", &mut cursor).filter(|c| c.kind() != "comment").collect();
                let trailing_comma = text_of(node, src).trim_end_matches(']').trim_end().ends_with(',');
                match indexes.as_slice() {
                    [only] if !trailing_comma => {
                        let inner = unparen(*only);
                        if inner.kind() == "tuple" && !named(inner).is_empty() {
                            self.tuple_items(&named(inner));
                        } else if only.kind() == "list_splat" {
                            self.expr(*only, Prec::Test);
                            self.w(",");
                        } else {
                            self.expr(*only, Prec::Test);
                        }
                    }
                    many => self.tuple_items(many),
                }
                self.w("]");
            }
            "slice" => {
                let mut parts: Vec<String> = vec![String::new()];
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.kind() == ":" {
                        parts.push(String::new());
                    } else if child.kind() != "comment" {
                        let text = expression(child, src);
                        if let Some(last) = parts.last_mut() {
                            *last = text;
                        }
                    }
                }
                if parts.len() == 3 && parts[2].is_empty() {
                    parts.pop();
                }
                self.w(&parts.join(":"));
            }
            "list" => {
                self.w("[");
                self.items(&named(node), Prec::Test);
                self.w("]");
            }
            "set" => {
                self.w("{");
                self.items(&named(node), Prec::Test);
                self.w("}");
            }
            "tuple" | "expression_list" | "pattern_list" | "tuple_pattern" => {
                let items = named(node);
                self.parens(items.is_empty() || prec > Prec::Tuple, |u| u.tuple_items(&items));
            }
            "dictionary" => {
                self.w("{");
                for (index, child) in named(node).iter().enumerate() {
                    if index > 0 {
                        self.w(", ");
                    }
                    if child.kind() == "pair" {
                        self.pair(*child);
                    } else {
                        self.w("**");
                        if let Some(value) = named(*child).first() {
                            self.expr(*value, Prec::Bor);
                        }
                    }
                }
                self.w("}");
            }
            "list_splat" | "list_splat_pattern" => {
                self.w("*");
                if let Some(value) = named(node).first() {
                    self.expr(*value, Prec::Bor);
                }
            }
            "binary_operator" => {
                let operator = field("operator").map(|o| text_of(o, src)).unwrap_or("");
                let level = match operator {
                    "+" | "-" => Prec::Arith,
                    "*" | "/" | "%" | "//" | "@" => Prec::Term,
                    "<<" | ">>" => Prec::Shift,
                    "|" => Prec::Bor,
                    "^" => Prec::Bxor,
                    "&" => Prec::Band,
                    _ => Prec::Power,
                };
                let (left, right) = if operator == "**" { (level.next(), level) } else { (level, level.next()) };
                self.parens(prec > level, |u| {
                    if let Some(operand) = field("left") {
                        u.expr(operand, left);
                    }
                    u.w(&format!(" {operator} "));
                    if let Some(operand) = field("right") {
                        u.expr(operand, right);
                    }
                });
            }
            "unary_operator" | "not_operator" => {
                let is_not = node.kind() == "not_operator";
                let level = if is_not { Prec::Not } else { Prec::Factor };
                self.parens(prec > level, |u| {
                    if is_not {
                        u.w("not ");
                    } else if let Some(operator) = field("operator") {
                        u.w(text_of(operator, src));
                    }
                    if let Some(operand) = field("argument") {
                        u.expr(operand, level);
                    }
                });
            }
            "boolean_operator" => {
                let operator = field("operator").map(|o| text_of(o, src)).unwrap_or("and");
                let level = if operator == "or" { Prec::Or } else { Prec::And };
                let mut values = Vec::new();
                self.bool_values(node, operator, &mut values);
                self.parens(prec > level, |u| {
                    let mut current = level;
                    for (index, value) in values.iter().enumerate() {
                        if index > 0 {
                            u.w(&format!(" {operator} "));
                        }
                        current = current.next();
                        u.expr(*value, current);
                    }
                });
            }
            "comparison_operator" => {
                self.parens(prec > Prec::Cmp, |u| {
                    let mut cursor = node.walk();
                    let mut operator: Vec<&str> = Vec::new();
                    for child in node.children(&mut cursor) {
                        if child.kind() == "comment" {
                            continue;
                        }
                        if child.is_named() {
                            if !operator.is_empty() {
                                u.w(&format!(" {} ", operator.join(" ")));
                                operator.clear();
                            }
                            u.expr(child, Prec::Bor);
                        } else {
                            operator.extend(text_of(child, src).split_whitespace());
                        }
                    }
                });
            }
            "conditional_expression" => {
                let parts = named(node);
                self.parens(prec > Prec::Test, |u| {
                    if let [body, test, orelse] = parts.as_slice() {
                        u.expr(*body, Prec::Or);
                        u.w(" if ");
                        u.expr(*test, Prec::Or);
                        u.w(" else ");
                        u.expr(*orelse, Prec::Test);
                    }
                });
            }
            "lambda" => {
                self.parens(prec > Prec::Test, |u| {
                    u.w("lambda");
                    if let Some(parameters) = field("parameters") {
                        let text = parameters_text(parameters, src);
                        if !text.is_empty() {
                            u.w(" ");
                            u.w(&text);
                        }
                    }
                    u.w(": ");
                    if let Some(body) = field("body") {
                        u.expr(body, Prec::Test);
                    }
                });
            }
            "named_expression" => {
                self.parens(prec > Prec::NamedExpr, |u| {
                    if let Some(name) = field("name") {
                        u.expr(name, Prec::Atom);
                    }
                    u.w(" := ");
                    if let Some(value) = field("value") {
                        u.expr(value, Prec::Atom);
                    }
                });
            }
            "await" => {
                self.parens(prec > Prec::Await, |u| {
                    u.w("await");
                    if let Some(value) = named(node).first() {
                        u.w(" ");
                        u.expr(*value, Prec::Atom);
                    }
                });
            }
            "list_comprehension" => self.comprehension(node, "[", "]"),
            "set_comprehension" | "dictionary_comprehension" => self.comprehension(node, "{", "}"),
            "generator_expression" => self.comprehension(node, "(", ")"),
            _ => self.w(text_of(node, src)),
        }
    }
}

fn parameters_text(node: Node, src: &str) -> String {
    parameters(node, src)
}
