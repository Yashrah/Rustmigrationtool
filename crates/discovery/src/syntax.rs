//! Tree-sitter helpers every analyzer uses.

use tree_sitter::Node;

pub fn text_of<'a>(node: Node, src: &'a str) -> &'a str {
    &src[node.byte_range()]
}

pub fn line(node: Node) -> usize {
    node.start_position().row + 1
}

/// Named children without comments.
pub fn named(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).filter(|c| c.kind() != "comment").collect()
}

/// Every named node under and including `root`.
pub fn descend<'a>(root: Node<'a>, visit: &mut impl FnMut(Node<'a>)) {
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if node.is_named() {
            visit(node);
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.node() == root {
                return;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// The first node the parser could not make sense of.
pub fn first_error(node: Node) -> Option<Node> {
    if node.is_error() || node.is_missing() {
        return Some(node);
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).filter(|c| c.has_error() || c.is_missing()).find_map(first_error)
}
