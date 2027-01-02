//! A Lisp text as a tree of nodes with exact ranges, for indentation and for
//! finding where names are bound. Any text parses, since code is often half typed.
//!
//! It is the web UI's `src/lisp/tree.ts`. Positions count characters, as
//! columns do, so callers convert from the editor's bytes with `Text`.

use crate::lisp::Dialect;
use std::rc::Rc;

/// A text by characters, with the way to and from the editor's byte offsets.
pub struct Text {
    pub chars: Vec<char>,
}

impl Text {
    pub fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
        }
    }

    /// The character that holds byte `offset`.
    pub fn position_of(&self, offset: usize) -> usize {
        let mut bytes = 0;
        self.chars
            .iter()
            .position(|c| {
                let here = bytes;
                bytes += c.len_utf8();
                here >= offset
            })
            .unwrap_or(self.chars.len())
    }

    pub fn byte_of(&self, position: usize) -> usize {
        self.chars.iter().take(position).map(|c| c.len_utf8()).sum()
    }

    pub fn slice(&self, from: usize, to: usize) -> String {
        self.chars[from..to].iter().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    List,
    Atom,
    String,
    Char,
    Comment,
    /// `#| |#`, and a form that `#;` comments out.
    BlockComment,
}

impl NodeKind {
    pub fn is_comment(self) -> bool {
        matches!(self, NodeKind::Comment | NodeKind::BlockComment)
    }
}

#[derive(Debug)]
pub struct Node {
    pub kind: NodeKind,
    /// Where the node starts with its reader prefixes, such as `'`, `,@` and `#+x`.
    pub from: usize,
    /// Where the node itself starts, after its prefixes.
    pub start: usize,
    pub to: usize,
    /// A list's contents, with the comments.
    pub children: Vec<Rc<Node>>,
    /// False when the text ends before the list does.
    pub closed: bool,
}

pub fn space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

fn delimiter(dialect: Dialect, c: char) -> bool {
    space(c)
        || matches!(c, '(' | ')' | '"' | ';')
        || (dialect.square_brackets() && matches!(c, '[' | ']'))
}

/// A list being read, and where the `#;` that comments it out starts.
struct Open {
    node: Node,
    commented: Option<usize>,
}

struct Parser {
    roots: Vec<Rc<Node>>,
    open: Vec<Open>,
    prefix: Option<usize>,
    /// Where a `#;` starts, until the form it comments out is read.
    datum: Option<usize>,
}

impl Parser {
    fn push(&mut self, node: Node) {
        match self.open.last_mut() {
            Some(list) => list.node.children.push(Rc::new(node)),
            None => self.roots.push(Rc::new(node)),
        }
    }

    fn comment(&mut self, kind: NodeKind, from: usize, to: usize) {
        self.push(Node {
            kind,
            from,
            start: from,
            to,
            children: Vec::new(),
            closed: true,
        });
    }

    fn atom(&mut self, kind: NodeKind, start: usize, to: usize) {
        let from = self.prefix.take().unwrap_or(start);
        match self.datum.take() {
            Some(from) => self.comment(NodeKind::BlockComment, from, to),
            None => self.push(Node {
                kind,
                from,
                start,
                to,
                children: Vec::new(),
                closed: true,
            }),
        }
    }

    fn list(&mut self, start: usize) {
        self.open.push(Open {
            node: Node {
                kind: NodeKind::List,
                from: self.prefix.take().unwrap_or(start),
                start,
                to: start,
                children: Vec::new(),
                closed: false,
            },
            commented: self.datum.take(),
        });
    }

    fn close(&mut self, to: usize, closed: bool) {
        let Some(Open {
            mut node,
            commented,
        }) = self.open.pop()
        else {
            return;
        };
        match commented {
            Some(from) => self.comment(NodeKind::BlockComment, from, to),
            None => {
                (node.to, node.closed) = (to, closed);
                self.push(node);
            }
        }
    }
}

pub fn parse(dialect: Dialect, text: &[char]) -> Vec<Rc<Node>> {
    parse_range(dialect, text, 0, text.len())
}

/// Parses `text` between `from` and `end`, with positions in all of `text`.
pub fn parse_range(dialect: Dialect, text: &[char], from: usize, end: usize) -> Vec<Rc<Node>> {
    let common_lisp = dialect == Dialect::CommonLisp;
    let at = |i: usize| {
        if i < end { text.get(i).copied() } else { None }
    };
    let mut p = Parser {
        roots: Vec::new(),
        open: Vec::new(),
        prefix: None,
        datum: None,
    };
    let mut i = from;
    while let Some(c) = at(i) {
        let next = at(i + 1);
        match (c, next) {
            _ if space(c) => i += 1,
            (';', _) => {
                let start = i;
                while at(i).is_some_and(|c| c != '\n') {
                    i += 1;
                }
                p.comment(NodeKind::Comment, start, i);
            }
            ('#', Some('|')) => {
                let start = i;
                let mut depth = 1;
                i += 2;
                while i < end && depth > 0 {
                    match (at(i), at(i + 1)) {
                        (Some('|'), Some('#')) => (depth, i) = (depth - 1, i + 2),
                        (Some('#'), Some('|')) => (depth, i) = (depth + 1, i + 2),
                        _ => i += 1,
                    }
                }
                p.comment(NodeKind::BlockComment, start, i);
            }
            ('#', Some(';')) if !common_lisp => {
                p.datum = p.datum.or(p.prefix).or(Some(i));
                p.prefix = None;
                i += 2;
            }
            ('#', Some(q @ ('`' | ','))) if !common_lisp => {
                p.prefix.get_or_insert(i);
                i += if q == ',' && at(i + 2) == Some('@') {
                    3
                } else {
                    2
                };
            }
            ('\'' | '`' | ',', _) => {
                p.prefix.get_or_insert(i);
                i += if c == ',' && next == Some('@') { 2 } else { 1 };
            }
            ('#', Some('\'')) => {
                p.prefix.get_or_insert(i);
                i += 2;
            }
            // The feature expression of `#+` and `#-` belongs to the prefix.
            ('#', Some('+' | '-')) if common_lisp => {
                p.prefix.get_or_insert(i);
                i += 2;
                if at(i) == Some('(') {
                    let mut depth = 0;
                    while let Some(c) = at(i) {
                        depth += i32::from(c == '(') - i32::from(c == ')');
                        i += 1;
                        if depth <= 0 {
                            break;
                        }
                    }
                } else {
                    while at(i).is_some_and(|c| !delimiter(dialect, c)) {
                        i += 1;
                    }
                }
            }
            ('#', Some('\\')) => {
                let start = i;
                i = (i + 3).min(end);
                while at(i).is_some_and(|c| !delimiter(dialect, c)) {
                    i += 1;
                }
                p.atom(NodeKind::Char, start, i);
            }
            ('(', _) | ('#', Some('(')) => {
                p.list(i);
                i += if c == '#' { 2 } else { 1 };
            }
            ('[', _) if !common_lisp => {
                p.list(i);
                i += 1;
            }
            (')', _) | (']', _) if c == ')' || !common_lisp => {
                i += 1;
                p.close(i, true);
                (p.prefix, p.datum) = (None, None);
            }
            ('"', _) => {
                let start = i;
                i += 1;
                while at(i).is_some_and(|c| c != '"') {
                    i += if at(i) == Some('\\') { 2 } else { 1 };
                }
                i = (i + 1).min(end);
                p.atom(NodeKind::String, start, i);
            }
            _ => {
                let start = i;
                while let Some(c) = at(i).filter(|&c| !delimiter(dialect, c)) {
                    if c == '\\' {
                        i += 1;
                    } else if c == '|' {
                        i += 1;
                        while at(i).is_some_and(|c| c != '|') {
                            i += if at(i) == Some('\\') { 2 } else { 1 };
                        }
                    }
                    i += 1;
                }
                i = i.min(end);
                p.atom(NodeKind::Atom, start, i);
            }
        }
    }
    while !p.open.is_empty() {
        p.close(end, false);
    }
    p.roots
}

/// The nodes that are code, without the comments.
pub fn forms(nodes: &[Rc<Node>]) -> Vec<&Rc<Node>> {
    nodes.iter().filter(|n| !n.kind.is_comment()).collect()
}

/// The nodes that contain `position`, outermost first. A list contains its inside,
/// not the place just before its prefix or just after its end.
pub fn path_at(nodes: &[Rc<Node>], position: usize) -> Vec<&Rc<Node>> {
    let mut path = Vec::new();
    let mut level = nodes;
    while let Some(hit) = level.iter().find(|n| {
        if n.kind == NodeKind::List {
            n.start < position && (position < n.to || !n.closed)
        } else {
            n.from <= position && position <= n.to
        }
    }) {
        path.push(hit);
        if hit.kind != NodeKind::List {
            break;
        }
        level = &hit.children;
    }
    path
}

/// A name as the language compares it: Common Lisp drops the package and ignores case.
fn bare(dialect: Dialect, name: &str) -> String {
    if dialect != Dialect::CommonLisp {
        return name.into();
    }
    match name.rfind(':') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i + 1..].to_uppercase(),
        _ => name.to_uppercase(),
    }
}

/// A form that defines a name.
#[derive(Debug, PartialEq)]
pub struct Definition {
    pub name: String,
    /// The form's head, such as `defun`.
    pub kind: String,
    pub at: usize,
}

/// What the text defines at top level.
pub fn definitions(dialect: Dialect, text: &Text) -> Vec<Definition> {
    let define = |form: &Rc<Node>| {
        if form.kind != NodeKind::List {
            return None;
        }
        let parts = forms(&form.children);
        let head = parts.first().filter(|n| n.kind == NodeKind::Atom)?;
        let head = text.slice(head.start, head.to).to_lowercase();
        let kind = head.strip_prefix("cl:").unwrap_or(&head).to_string();
        if !kind.starts_with("def") {
            return None;
        }
        let named = *parts.get(1)?;
        let name = forms(&named.children).first().copied().unwrap_or(named);
        Some(Definition {
            name: text.slice(name.start, name.to),
            kind,
            at: form.start,
        })
    };
    parse(dialect, &text.chars)
        .iter()
        .filter_map(define)
        .collect()
}

/// Where the text defines `name`. Lisp itself knows nothing of code that is not loaded yet.
pub fn definition_of(dialect: Dialect, text: &Text, name: &str) -> Option<usize> {
    let want = bare(dialect, name);
    definitions(dialect, text)
        .into_iter()
        .find(|d| bare(dialect, &d.name) == want)
        .map(|d| d.at)
}

/// The form a breakpoint on a line covers: the first that starts there inside a top-level
/// form, and calls something. `from..=to` is the line.
pub fn breakpoint_form(
    dialect: Dialect,
    text: &Text,
    from: usize,
    to: usize,
) -> Option<(usize, usize)> {
    fn visit(nodes: &[Rc<Node>], top: bool, from: usize, to: usize) -> Option<(usize, usize)> {
        forms(nodes)
            .into_iter()
            .filter(|n| n.kind == NodeKind::List && n.to >= from && n.start <= to)
            .find_map(|n| {
                let head = forms(&n.children).first().map(|h| h.kind);
                if !top && n.start >= from && n.closed && head == Some(NodeKind::Atom) {
                    return Some((n.start, n.to));
                }
                visit(&n.children, false, from, to)
            })
    }
    visit(&parse(dialect, &text.chars), true, from, to)
}

/// The form that ends at or before `position` in the innermost list there, as Emacs's C-x C-e
/// picks the expression before point.
pub fn form_before(dialect: Dialect, text: &Text, position: usize) -> Option<(usize, usize)> {
    let nodes = parse(dialect, &text.chars);
    let lists = path_at(&nodes, position);
    let list = lists.iter().rfind(|n| n.kind == NodeKind::List);
    let level = list.map_or(&nodes, |n| &n.children);
    let last = forms(level).into_iter().rfind(|n| n.to <= position)?;
    Some((last.from, last.to))
}

/// The lists that contain `position`, innermost first. One that starts there counts too.
pub fn lists_around(dialect: Dialect, text: &Text, position: usize) -> Vec<(usize, usize)> {
    let nodes = parse(dialect, &text.chars);
    let lists = path_at(&nodes, position + 1).into_iter().rev();
    lists
        .filter(|n| n.kind == NodeKind::List && n.closed)
        .map(|n| (n.start, n.to))
        .collect()
}

/// The list that starts at `position`.
pub fn form_from(dialect: Dialect, text: &Text, position: usize) -> Option<(usize, usize)> {
    let nodes = parse(dialect, &text.chars);
    let path = path_at(&nodes, position + 1);
    let list = path
        .into_iter()
        .find(|n| n.kind == NodeKind::List && n.start == position)?;
    Some((list.start, list.to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_before_the_cursor() {
        let before = |text: &str| {
            let at = text.find('|').unwrap();
            let text = Text::new(&text.replacen('|', "", 1));
            form_before(Dialect::CommonLisp, &text, at).map(|(from, to)| text.slice(from, to))
        };
        assert_eq!(before("(list (+ 1 2)| 3)").unwrap(), "(+ 1 2)");
        assert_eq!(before("(list (+ 1 2|) 3)").unwrap(), "2");
        assert_eq!(before("(list 'a |b)").unwrap(), "'a");
        assert_eq!(before("(a)\n; no\n|(b)").unwrap(), "(a)");
        assert_eq!(before("(a) (b c| ").unwrap(), "c");
        assert_eq!(before("(|a)"), None);
        assert_eq!(before("|"), None);
    }

    #[test]
    fn the_lists_around_a_place() {
        let around = |text: &str| {
            let at = text.find('|').unwrap();
            let text = Text::new(&text.replacen('|', "", 1));
            let lists = lists_around(Dialect::CommonLisp, &text, at);
            let slice = |(from, to)| text.slice(from, to);
            lists.into_iter().map(slice).collect::<Vec<_>>()
        };
        assert_eq!(around("(a '(b| c))"), ["(b c)", "(a '(b c))"]);
        assert_eq!(around("(a |(b))"), ["(b)", "(a (b))"]);
        assert_eq!(around("(a (b|"), [""; 0]);
        assert_eq!(around("a|"), [""; 0]);
    }

    /// The tree written out: each form without its insides' spacing, comments as `;`.
    fn shape(dialect: Dialect, text: &str) -> String {
        fn write(text: &Text, nodes: &[Rc<Node>], out: &mut Vec<String>) {
            for n in nodes {
                let prefix = text.slice(n.from, n.start);
                out.push(match n.kind {
                    NodeKind::List => {
                        let mut inside = Vec::new();
                        write(text, &n.children, &mut inside);
                        let end = if n.closed { ")" } else { "…" };
                        format!("{prefix}({}{end}", inside.join(" "))
                    }
                    k if k.is_comment() => ";".into(),
                    _ => format!("{prefix}{}", text.slice(n.start, n.to)),
                });
            }
        }
        let text = Text::new(text);
        let mut out = Vec::new();
        write(&text, &parse(dialect, &text.chars), &mut out);
        out.join(" ")
    }

    #[test]
    fn reads_forms_with_their_prefixes() {
        let read = |text| shape(Dialect::CommonLisp, text);
        assert_eq!(
            read("(a 'b `(c ,@d) #'e)\n; note\n#(1 2)"),
            "(a 'b `(c ,@d) #'e) ; (1 2)"
        );
        assert_eq!(
            read("#+(or a b) (f) #\\( \"a)\""),
            "#+(or a b) (f) #\\( \"a)\""
        );
        assert_eq!(read("(a (b"), "(a (b……");
        assert_eq!(read(") x"), "x");
        assert_eq!(read("[a]"), "[a]");
    }

    #[test]
    fn reads_scheme_brackets_and_commented_forms() {
        let read = |text| shape(Dialect::Scheme, text);
        assert_eq!(read("(let ([a 1]) a)"), "(let ((a 1)) a)");
        assert_eq!(read("(a #;(b c) #;d e)"), "(a ; ; e)");
        assert_eq!(read("#`(a #,b)"), "#`(a #,b)");
    }

    #[test]
    fn finds_definitions_by_name() {
        let text = Text::new(
            "(in-package :a)\n(defun area (x) x)\n(defstruct (point) x)\n(cl:defvar *λ* 1)",
        );
        let at = |name| definition_of(Dialect::CommonLisp, &text, name);
        assert_eq!(at("AREA"), Some(16));
        assert_eq!(at("a::area"), Some(16));
        assert_eq!(at("point"), Some(35));
        assert!(at("*λ*").is_some());
        assert_eq!(at("missing"), None);
        let scheme = Text::new("(define (f x) x)");
        assert_eq!(definition_of(Dialect::Scheme, &scheme, "f"), Some(0));
        assert_eq!(definition_of(Dialect::Scheme, &scheme, "F"), None);
    }

    #[test]
    fn finds_the_form_a_breakpoint_covers() {
        let source = "(defun f (x)\n  (let ((y (g x)))\n    y\n    (h y)))";
        let text = Text::new(source);
        let on = |row: usize| {
            let from: usize = source.split('\n').take(row).map(|l| l.len() + 1).sum();
            let to = from + source.split('\n').nth(row).unwrap().len();
            let (start, end) = breakpoint_form(Dialect::CommonLisp, &text, from, to)?;
            Some(&source[start..end])
        };
        // The parameter list is a list too, as in the current app.
        assert_eq!(on(0), Some("(x)"));
        assert_eq!(on(1), Some("(let ((y (g x)))\n    y\n    (h y))"));
        assert_eq!(on(2), None);
        assert_eq!(on(3), Some("(h y)"));
        let form = form_from(Dialect::CommonLisp, &text, source.find("(h").unwrap());
        assert_eq!(form.map(|(a, b)| &source[a..b]), Some("(h y)"));
        assert_eq!(form_from(Dialect::CommonLisp, &text, 1), None);
    }

    #[test]
    fn converts_positions_byte_ofs_and_back() {
        let text = Text::new("λ(x)");
        assert_eq!((text.position_of(2), text.byte_of(1)), (1, 2));
        assert_eq!((text.position_of(5), text.byte_of(4)), (4, 5));
    }

    #[test]
    fn never_fails_on_cut_text() {
        let text = "(defun f (λ) #| c |# \"s\\\"\" #\\( |a b| `(,@x #'y #+z 1 #;[q])) #\\λ #+(or a";
        let chars: Vec<char> = text.chars().collect();
        for i in 0..chars.len() {
            for d in [Dialect::CommonLisp, Dialect::Scheme, Dialect::Racket] {
                parse(d, &chars[..i]);
                parse(d, &chars[i..]);
            }
        }
    }
}
