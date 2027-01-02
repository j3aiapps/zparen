//! Vim's text objects for Lisp: `af`, `if`, `aF`, `iF`, `ae` and `ie`.
//!
//! They are the web UI's, from `src/editor/structural.ts`. The range to start from has the
//! character under the cursor, or the selection.

use crate::tree::{Node, NodeKind, forms};
use std::ops::Range;
use std::rc::Rc;

/// Where a list's contents start, after `(` or `#(`.
pub fn body_start(text: &[char], list: &Node) -> usize {
    list.start + if text[list.start] == '#' { 2 } else { 1 }
}

pub fn body_end(list: &Node) -> usize {
    if list.closed { list.to - 1 } else { list.to }
}

fn grows(old: &Range<usize>, new: &Range<usize>) -> bool {
    new.start <= old.start && old.end <= new.end && new.len() > old.len()
}

/// The enclosing list, or the top-level form. A selection that has all of it takes the next
/// list out.
pub fn form(
    text: &[char],
    nodes: &[Rc<Node>],
    from: Range<usize>,
    around: bool,
    top: bool,
) -> Option<Range<usize>> {
    let end = from.end.max(from.start + 1);
    let mut path = Vec::new();
    let mut level = nodes;
    while let Some(form) = forms(level)
        .into_iter()
        .find(|n| n.from <= from.start && end <= n.to)
    {
        path.insert(0, form);
        level = &form.children;
    }
    if top {
        path.drain(..path.len().saturating_sub(1));
    } else {
        path.retain(|n| n.kind == NodeKind::List);
    }
    let range = |n: &Rc<Node>| match (n.children.first(), n.children.last()) {
        _ if around || n.kind != NodeKind::List => n.from..n.to,
        (Some(first), Some(last)) => first.from..last.to,
        _ => body_start(text, n)..body_start(text, n),
    };
    path.into_iter()
        .map(range)
        .find(|range| from.len() <= 1 || grows(&from, range))
}

/// The symbol, string or list at the cursor, or the next one. `around` takes the blanks after
/// it too, or before it when none follow.
pub fn element(
    text: &[char],
    nodes: &[Rc<Node>],
    from: Range<usize>,
    around: bool,
) -> Option<Range<usize>> {
    let end = from.end.max(from.start + 1);
    let mut path: Vec<&Rc<Node>> = Vec::new();
    let mut level = nodes;
    while let Some(node) = level.iter().find(|n| n.from <= from.start && end <= n.to) {
        if node.kind.is_comment() {
            return None;
        }
        path.insert(0, node);
        if node.kind != NodeKind::List {
            break;
        }
        level = &node.children;
    }
    let blank = |c: Option<&char>| matches!(c, Some(' ' | '\t'));
    let pad = |n: &Node| {
        let (mut from, mut to) = (n.from, n.to);
        if around {
            while blank(text.get(to)) {
                to += 1;
            }
            while to == n.to && from > 0 && blank(text.get(from - 1)) {
                from -= 1;
            }
        }
        from..to
    };
    if from.len() > 1 {
        return path.into_iter().map(|n| pad(n)).find(|r| grows(&from, r));
    }
    if let Some(node) = path.first().filter(|n| {
        n.kind != NodeKind::List || from.start < body_start(text, n) || from.start >= body_end(n)
    }) {
        return Some(pad(node));
    }
    let code = forms(level);
    let next = code.iter().find(|n| n.from >= from.start);
    let near = next.or_else(|| code.iter().rfind(|n| n.to <= from.start))?;
    Some(pad(near))
}
