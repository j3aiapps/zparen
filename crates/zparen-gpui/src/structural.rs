//! Structural editing, as in Emacs's paredit: commands that move whole forms.
//!
//! It is the web UI's `src/editor/structural.ts`. Positions count characters, as in `tree.rs`.

use crate::indent::{self, Specs};
use crate::lisp::Dialect;
use crate::tree::{self, Node, NodeKind, forms, path_at, space};
use gpui_kit::Action;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    SlurpForward,
    BarfForward,
    SlurpBackward,
    BarfBackward,
    Raise,
    Splice,
    KillForm,
    Transpose,
    SplitList,
    JoinLists,
    ExpandSelection,
    ShrinkSelection,
    NextForm,
    PreviousForm,
    UpList,
    DownList,
}

/// Runs a command in the editor.
#[derive(Clone, Copy, PartialEq, Action)]
#[action(namespace = structure, no_json)]
pub struct Structure(pub Command);

/// A command as the menus and the key bindings have it.
pub struct Entry {
    pub command: Command,
    pub name: &'static str,
    pub keys: &'static [&'static str],
    /// Whether the menu has a line above it.
    pub starts_group: bool,
}

const fn entry(command: Command, name: &'static str, keys: &'static [&'static str]) -> Entry {
    Entry {
        command,
        name,
        keys,
        starts_group: false,
    }
}

const fn group(command: Command, name: &'static str, keys: &'static [&'static str]) -> Entry {
    Entry {
        command,
        name,
        keys,
        starts_group: true,
    }
}

/// On Linux the desktop has the Super key.
const EXPAND: &[&str] = if cfg!(target_os = "macos") {
    &["ctrl-shift-cmd-right"]
} else {
    &["alt-shift-right"]
};
const SHRINK: &[&str] = if cfg!(target_os = "macos") {
    &["ctrl-shift-cmd-left"]
} else {
    &["alt-shift-left"]
};

pub const COMMANDS: &[Entry] = &[
    entry(Command::SlurpForward, "Slurp Forward", &["ctrl-)"]),
    entry(Command::BarfForward, "Barf Forward", &["ctrl-}"]),
    entry(
        Command::SlurpBackward,
        "Slurp Backward",
        &["ctrl-alt-left", "ctrl-("],
    ),
    entry(
        Command::BarfBackward,
        "Barf Backward",
        &["ctrl-alt-right", "ctrl-{"],
    ),
    group(Command::Raise, "Raise", &["alt-r"]),
    entry(Command::Splice, "Splice", &["alt-s"]),
    entry(Command::KillForm, "Kill Form", &["alt-k"]),
    entry(Command::Transpose, "Transpose", &["alt-t"]),
    entry(Command::SplitList, "Split List", &["alt-shift-s"]),
    entry(Command::JoinLists, "Join Lists", &["alt-shift-j"]),
    group(Command::ExpandSelection, "Expand Selection", EXPAND),
    entry(Command::ShrinkSelection, "Shrink Selection", SHRINK),
    group(Command::NextForm, "Next Form", &["ctrl-alt-f"]),
    entry(Command::PreviousForm, "Previous Form", &["ctrl-alt-b"]),
    entry(Command::UpList, "Up a Level", &["ctrl-alt-u"]),
    entry(Command::DownList, "Down a Level", &["ctrl-alt-d"]),
];

/// What a command does.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The new text, and where the cursor goes in it.
    Edit(Vec<char>, usize),
    Move(usize),
}

struct Change {
    from: usize,
    to: usize,
    insert: Vec<char>,
}

impl Change {
    fn insert(at: usize, insert: Vec<char>) -> Self {
        let (from, to) = (at, at);
        Self { from, to, insert }
    }

    fn delete(from: usize, to: usize) -> Self {
        let insert = Vec::new();
        Self { from, to, insert }
    }
}

fn apply(text: &[char], changes: &[Change]) -> Vec<char> {
    let (mut out, mut at) = (Vec::with_capacity(text.len()), 0);
    for change in changes {
        out.extend_from_slice(&text[at..change.from]);
        out.extend_from_slice(&change.insert);
        at = change.to;
    }
    out.extend_from_slice(&text[at..]);
    out
}

/// Where `position` goes. It stays before text put in at it, unless `after`.
fn follow(changes: &[Change], position: usize, after: bool) -> usize {
    let mut shift = 0isize;
    for Change { from, to, insert } in changes {
        if position < *from {
            break;
        }
        let empty = from == to;
        if position < *to || (empty && position == *from && !after) {
            let start = from.saturating_add_signed(shift);
            let inside = after && position != *from;
            return if inside { start + insert.len() } else { start };
        }
        shift += insert.len() as isize - (to - from) as isize;
    }
    position.saturating_add_signed(shift)
}

/// Where the cursor goes after an edit.
enum Cursor {
    /// With the text, and before what is put in at it.
    Stay,
    /// With the text, and after what is put in at it.
    Pass,
    /// To a place in the edited text, before that is indented again.
    At(usize),
}

/// The text, its forms, and the list around the cursor.
struct Source<'a> {
    dialect: Dialect,
    specs: &'a Specs,
    text: &'a [char],
    at: usize,
    list: Option<&'a Rc<Node>>,
    /// What is in the list, or at top level.
    children: &'a [Rc<Node>],
    /// What is beside the list.
    siblings: &'a [Rc<Node>],
}

/// Runs a command at `at`, or returns None when it does not apply there.
pub fn run(
    dialect: Dialect,
    text: &[char],
    at: usize,
    command: Command,
    specs: &Specs,
) -> Option<Outcome> {
    let nodes = tree::parse(dialect, text);
    let lists: Vec<_> = path_at(&nodes, at)
        .into_iter()
        .filter(|n| n.kind == NodeKind::List)
        .collect();
    let list = lists.last().copied();
    let outer = lists.len().checked_sub(2).map(|ix| lists[ix]);
    let source = Source {
        dialect,
        specs,
        text,
        at,
        list,
        children: list.map_or(&nodes[..], |list| &list.children),
        siblings: match (list, outer) {
            (_, Some(outer)) => &outer.children,
            (Some(_), None) => &nodes,
            (None, None) => &[],
        },
    };
    source.run(command)
}

impl Source<'_> {
    fn run(&self, command: Command) -> Option<Outcome> {
        match command {
            Command::SlurpForward => self.slurp_forward(),
            Command::BarfForward => self.barf_forward(),
            Command::SlurpBackward => self.slurp_backward(),
            Command::BarfBackward => self.barf_backward(),
            Command::Raise => self.raise(),
            Command::Splice => self.splice(),
            Command::KillForm => self.kill_form(),
            Command::Transpose => self.transpose(),
            Command::SplitList => self.split_list(),
            Command::JoinLists => self.join_lists(),
            Command::NextForm => self.next_form(),
            Command::PreviousForm => self.previous_form(),
            Command::UpList => self.list.map(|list| Outcome::Move(list.from)),
            Command::DownList => self.down_list(),
            // These need the selections before, so the editor has them.
            Command::ExpandSelection | Command::ShrinkSelection => None,
        }
    }

    fn slice(&self, from: usize, to: usize) -> Vec<char> {
        self.text[from..to].to_vec()
    }

    /// The list around the cursor, when it has its closing paren.
    fn closed_list(&self) -> Option<&Rc<Node>> {
        self.list.filter(|list| list.closed)
    }

    /// The form at the cursor, or else the next one in the same list.
    fn target(&self) -> Option<&Rc<Node>> {
        let forms = forms(self.children);
        let touched = forms.iter().find(|n| n.from <= self.at && self.at <= n.to);
        touched
            .or_else(|| forms.iter().find(|n| n.from >= self.at))
            .copied()
    }

    /// Makes the changes, then indents the lines after the first one, through the end of the
    /// top-level form. Parinfer reads the structure from the indentation, so without this the
    /// next key would undo the command.
    fn edit(&self, changes: Vec<Change>, cursor: Cursor) -> Option<Outcome> {
        let edited = apply(self.text, &changes);
        let cursor = match cursor {
            Cursor::Stay => follow(&changes, self.at, false),
            Cursor::Pass => follow(&changes, self.at, true),
            Cursor::At(at) => at,
        };
        let first = changes.first()?.from;
        let last = changes.last()?;
        let last = follow(&changes, last.from, false) + last.insert.len();
        let indentation = self.indentation(&edited, first, last);
        let cursor = follow(&indentation, cursor, false);
        Some(Outcome::Edit(apply(&edited, &indentation), cursor))
    }

    /// The changes to the indentation of the lines after `first`.
    fn indentation(&self, text: &[char], first: usize, last: usize) -> Vec<Change> {
        let nodes = tree::parse(self.dialect, text);
        let top = nodes.iter().find(|n| n.from <= last && last <= n.to);
        let end = top.map_or(last, |n| n.to.max(last));
        let Some(line) = text[first..end].iter().position(|&c| c == '\n') else {
            return Vec::new();
        };
        let (lines, new) = indent::reindent(self.dialect, text, first + line + 1..end, self.specs);
        let old: String = text[lines.clone()].iter().collect();
        // What starts a line in a string or a block comment is content.
        let mut literals = Vec::new();
        literals_in(&nodes, &mut literals);
        let mut from = lines.start;
        let mut changes = Vec::new();
        for (old, new) in old.split('\n').zip(new.split('\n')) {
            let (was, is) = (blanks(old), blanks(new));
            let literal = literals.iter().any(|n| n.start < from && from < n.end);
            if was != is && !literal {
                changes.push(Change {
                    from,
                    to: from + was,
                    insert: vec![' '; is],
                });
            }
            from += old.chars().count() + 1;
        }
        changes
    }

    fn slurp_forward(&self) -> Option<Outcome> {
        let list = self.closed_list()?;
        let next = forms(self.siblings)
            .into_iter()
            .find(|n| n.from >= list.to)?;
        if !next.closed {
            return None;
        }
        let changes = vec![
            Change::delete(list.to - 1, list.to),
            Change::insert(next.to, self.slice(list.to - 1, list.to)),
        ];
        self.edit(changes, Cursor::Stay)
    }

    fn slurp_backward(&self) -> Option<Outcome> {
        let list = self.closed_list()?;
        let previous = forms(self.siblings)
            .into_iter()
            .rfind(|n| n.to <= list.from)?;
        let open = self.body_start(list);
        let changes = vec![
            Change::insert(previous.from, self.slice(list.from, open)),
            Change::delete(list.from, open),
        ];
        self.edit(changes, Cursor::Stay)
    }

    fn barf_forward(&self) -> Option<Outcome> {
        let list = self.closed_list()?;
        let code = forms(&list.children);
        code.last()?;
        let kept = code.len().checked_sub(2).map(|ix| code[ix].to);
        let at = kept.unwrap_or_else(|| self.body_start(list));
        let mut close = self.slice(list.to - 1, list.to);
        if !space(self.text[at]) {
            close.push(' ');
        }
        let changes = vec![
            Change::insert(at, close),
            Change::delete(list.to - 1, list.to),
        ];
        self.edit(changes, Cursor::Stay)
    }

    fn barf_backward(&self) -> Option<Outcome> {
        let list = self.closed_list()?;
        let code = forms(&list.children);
        code.first()?;
        let open = self.body_start(list);
        let at = code.get(1).map_or(body_end(list), |n| n.from);
        let mut opener = self.slice(list.from, open);
        if !space(self.text[at - 1]) {
            opener.insert(0, ' ');
        }
        let changes = vec![Change::delete(list.from, open), Change::insert(at, opener)];
        // A cursor on the new first form stays in the list, after the paren.
        self.edit(changes, Cursor::Pass)
    }

    /// The form at the cursor takes the place of the list, and gets the list's prefix.
    fn raise(&self) -> Option<Outcome> {
        let (form, list) = (self.target()?, self.closed_list()?);
        let into = self.at.clamp(form.from, form.to) - form.from;
        let changes = vec![Change {
            from: list.start,
            to: list.to,
            insert: self.slice(form.from, form.to),
        }];
        self.edit(changes, Cursor::At(list.start + into))
    }

    /// The list's parens go, and its prefix, which has no form to apply to any more.
    fn splice(&self) -> Option<Outcome> {
        let list = self.closed_list()?;
        let changes = vec![
            Change::delete(list.from, self.body_start(list)),
            Change::delete(list.to - 1, list.to),
        ];
        self.edit(changes, Cursor::Stay)
    }

    fn kill_form(&self) -> Option<Outcome> {
        let form = self.target()?;
        let ix = self.children.iter().position(|n| Rc::ptr_eq(n, form))?;
        let previous = ix.checked_sub(1).map(|ix| &self.children[ix]);
        let next = self.children.get(ix + 1);
        let same_line = |to: usize| !self.text[form.to..to].contains(&'\n');
        let (mut from, to) = match (previous, next, self.list) {
            (_, Some(next), _) if same_line(next.from) => (form.from, next.from),
            (Some(previous), ..) if previous.kind != NodeKind::Comment => (previous.to, form.to),
            (_, Some(next), _) => (form.from, next.from),
            (None, None, Some(list)) => (self.body_start(list), body_end(list)),
            _ => (form.from, form.to),
        };
        // A form after a line comment starts its own line, whose indentation goes too.
        if next.is_none() && previous.is_some_and(|n| n.kind == NodeKind::Comment) {
            while from > 0 && matches!(self.text[from - 1], ' ' | '\t') {
                from -= 1;
            }
        }
        self.edit(vec![Change::delete(from, to)], Cursor::Stay)
    }

    /// Swaps the forms on the two sides of the cursor, or the nearest two.
    fn transpose(&self) -> Option<Outcome> {
        let code = forms(self.children);
        let inside = code.iter().position(|n| n.from < self.at && self.at < n.to);
        let second = match inside {
            Some(ix) => ix + 1,
            None => code
                .iter()
                .position(|n| n.from >= self.at)
                .unwrap_or(code.len()),
        };
        let second = second.min(code.len().checked_sub(1)?).max(1);
        let (a, b) = (code[second - 1], code.get(second)?);
        let swap = |here: &Node, there: &Node| Change {
            from: here.from,
            to: here.to,
            insert: self.slice(there.from, there.to),
        };
        self.edit(vec![swap(a, b), swap(b, a)], Cursor::At(b.to))
    }

    fn split_list(&self) -> Option<Outcome> {
        let list = self.closed_list()?;
        if self
            .children
            .iter()
            .any(|n| n.from < self.at && self.at < n.to)
        {
            return None;
        }
        let (start, end) = (self.body_start(list), body_end(list));
        let (mut from, mut to) = (self.at.max(start), self.at.max(start));
        while from > start && space(self.text[from - 1]) {
            from -= 1;
        }
        while to < end && space(self.text[to]) {
            to += 1;
        }
        let before = self.children.iter().rfind(|n| n.to <= self.at);
        if let Some(comment) = before.filter(|n| n.kind == NodeKind::Comment) {
            if !self.text[comment.to..self.at].contains(&'\n') {
                return None;
            }
            from = self.at;
        }
        let mut insert = self.slice(list.to - 1, list.to);
        if from == to {
            insert.push(' ');
        }
        insert.extend_from_slice(&self.text[from..to]);
        insert.extend_from_slice(&self.text[list.start..start]);
        self.edit(vec![Change { from, to, insert }], Cursor::At(from + 1))
    }

    fn join_lists(&self) -> Option<Outcome> {
        let code = forms(self.children);
        let left = code.iter().rfind(|n| n.to <= self.at)?;
        let right = code.iter().find(|n| n.from >= self.at)?;
        if [left, right]
            .iter()
            .any(|n| n.kind != NodeKind::List || !n.closed)
        {
            return None;
        }
        let filled = |n: &Node| !forms(&n.children).is_empty();
        let tight = left.to == right.from && filled(left) && filled(right);
        // The list keeps the left one's brackets, so a Scheme [ ] list still matches.
        let changes = vec![
            Change::delete(left.to - 1, left.to),
            Change {
                from: right.from,
                to: self.body_start(right),
                insert: if tight { vec![' '] } else { Vec::new() },
            },
            Change {
                from: right.to - 1,
                to: right.to,
                insert: self.slice(left.to - 1, left.to),
            },
        ];
        self.edit(changes, Cursor::Stay)
    }

    /// To the end of the next form, or out after the list.
    fn next_form(&self) -> Option<Outcome> {
        let next = forms(self.children).into_iter().find(|n| n.to > self.at);
        let to = next.or_else(|| self.closed_list())?.to;
        Some(Outcome::Move(to))
    }

    /// To the start of the previous form, or out before the list.
    fn previous_form(&self) -> Option<Outcome> {
        let previous = forms(self.children).into_iter().rfind(|n| n.from < self.at);
        Some(Outcome::Move(previous.or(self.list)?.from))
    }

    fn down_list(&self) -> Option<Outcome> {
        let next = forms(self.children)
            .into_iter()
            .find(|n| n.kind == NodeKind::List && self.at <= n.start)?;
        Some(Outcome::Move(self.body_start(next)))
    }

    /// Where a list's contents start, after `(` or `#(`.
    fn body_start(&self, list: &Node) -> usize {
        list.start + if self.text[list.start] == '#' { 2 } else { 1 }
    }
}

/// Where a list's contents end: before its paren, or at the end of the text.
fn body_end(list: &Node) -> usize {
    if list.closed { list.to - 1 } else { list.to }
}

fn blanks(line: &str) -> usize {
    line.chars().take_while(|c| matches!(c, ' ' | '\t')).count()
}

fn literals_in(nodes: &[Rc<Node>], out: &mut Vec<Range<usize>>) {
    for node in nodes {
        match node.kind {
            NodeKind::List => literals_in(&node.children, out),
            NodeKind::String | NodeKind::BlockComment => out.push(node.start..node.to),
            _ => {}
        }
    }
}

/// The smallest form that holds all of `selected` and more.
pub fn expand(dialect: Dialect, text: &[char], selected: Range<usize>) -> Option<Range<usize>> {
    let nodes = tree::parse(dialect, text);
    let mut level = &nodes[..];
    let mut found = None;
    while let Some(form) = forms(level)
        .into_iter()
        .find(|n| n.from <= selected.start && selected.end <= n.to)
    {
        if form.from < selected.start || selected.end < form.to {
            found = Some(form.from..form.to);
        }
        level = &form.children;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS, Command, Outcome, expand, run};
    use crate::edits::Span;
    use crate::indent::Specs;
    use crate::lisp::Dialect;
    use crate::parinfer::{self, Typed};
    use std::collections::HashSet;

    /// The text after a command. The first `|` is the cursor.
    fn after(dialect: Dialect, command: Command, shown: &str) -> Option<String> {
        let chars: Vec<char> = shown.chars().collect();
        let at = chars.iter().position(|&c| c == '|')?;
        let mut text = chars;
        text.remove(at);
        let (mut text, at) = match run(dialect, &text, at, command, &Specs::default())? {
            Outcome::Edit(text, at) => (text, at),
            Outcome::Move(at) => (text, at),
        };
        text.insert(at, '|');
        Some(text.into_iter().collect())
    }

    #[track_caller]
    fn check(command: Command, cases: &[(&str, Option<&str>)]) {
        for (shown, expected) in cases {
            let got = after(Dialect::CommonLisp, command, shown);
            assert_eq!(got.as_deref(), *expected, "{command:?} on {shown:?}");
        }
    }

    #[test]
    fn slurps() {
        check(
            Command::SlurpForward,
            &[
                ("(a b|) c", Some("(a b| c)")),
                ("(a (b|) c) d", Some("(a (b| c)) d")),
                ("(a|) 'b", Some("(a| 'b)")),
                ("(a|) #'f", Some("(a| #'f)")),
                ("(a|) `(b ,c)", Some("(a| `(b ,c))")),
                ("(a|) ; note\nb", Some("(a| ; note\n   b)")),
                ("(when t|)\n(print x)", Some("(when t|\n  (print x))")),
                ("(when t|)\n\"a\n  b\"", Some("(when t|\n  \"a\n  b\")")),
                (
                    "(when t|)\n#| a\n  b |#\nc",
                    Some("(when t|\n  #| a\n  b |#\n  c)"),
                ),
                ("a| (b)", None),
                ("(a|)", None),
                ("(a| b", None),
                ("(a|) (b", None),
            ],
        );
        check(
            Command::SlurpBackward,
            &[
                ("a (b| c)", Some("(a b| c)")),
                ("x '(b|)", Some("'(x b|)")),
                ("(f) #(1| 2)", Some("#((f) 1| 2)")),
                ("(|b)", None),
                ("a| b", None),
            ],
        );
    }

    #[test]
    fn barfs() {
        check(
            Command::BarfForward,
            &[
                ("(a b c|)", Some("(a b) c|")),
                ("(a| b ; note\n c)", Some("(a| b) ; note\nc")),
                ("(|a)", Some("(|) a")),
                ("(a '(b c|))", Some("(a '(b) c|)")),
                ("(|)", None),
                ("a|", None),
            ],
        );
        check(
            Command::BarfBackward,
            &[
                ("(a| b c)", Some("a| (b c)")),
                ("'(a| b)", Some("a| '(b)")),
                ("(a|)", Some("a (|)")),
                ("(a |b c)", Some("a (|b c)")),
                ("(|)", None),
                ("(a| b", None),
            ],
        );
    }

    #[test]
    fn raises_and_splices() {
        check(
            Command::Raise,
            &[
                ("(a (b| c) d)", Some("(a b| d)")),
                ("(foo (bar |x))", Some("(foo |x)")),
                ("(list '(a |b))", Some("(list '|b)")),
                ("(f (g |'x))", Some("(f |'x)")),
                ("(f (g |#'h))", Some("(f |#'h)")),
                (
                    "(when t\n  (let ()\n    |(print x)))",
                    Some("(when t\n  |(print x))"),
                ),
                ("(a\n (b\n   |(c\n     d)))", Some("(a\n |(c\n  d))")),
                ("|a", None),
                ("(a (|b", None),
            ],
        );
        check(
            Command::Splice,
            &[
                ("(a (b| c) d)", Some("(a b| c d)")),
                ("(a '(b| c))", Some("(a b| c)")),
                ("(a #(1| 2))", Some("(a 1| 2)")),
                (
                    "(when t\n  (progn|\n    (a)\n    (b)))",
                    Some("(when t\n  progn|\n  (a)\n  (b))"),
                ),
                (
                    "(when t\n  (progn| \"a\nb\"\n    c))",
                    Some("(when t\n  progn| \"a\nb\"\n  c)"),
                ),
                ("a|", None),
                ("(a| b", None),
            ],
        );
    }

    #[test]
    fn kills_and_transposes() {
        check(
            Command::KillForm,
            &[
                ("(a |b c)", Some("(a |c)")),
                ("(a b|)", Some("(a|)")),
                ("(a 'b| c)", Some("(a |c)")),
                ("(a #'f| c)", Some("(a |c)")),
                ("(when t\n  |b\n  c)", Some("(when t|\n  c)")),
                ("(a ; note\n  |b)", Some("(a ; note\n|)")),
                ("(a |; note\n b)", Some("(a |; note\n)")),
                ("(a b |; note\n c)", Some("(a b |; note\n)")),
                ("(|b)", Some("(|)")),
                ("(a)\n\n|(b)\n\n(c)", Some("(a)|\n\n(c)")),
                ("(a |b", Some("(a|")),
                ("(a) |", None),
                ("|", None),
            ],
        );
        check(
            Command::Transpose,
            &[
                ("(a |b c)", Some("(b a| c)")),
                ("(a b|)", Some("(b a|)")),
                ("('a |#'f)", Some("(#'f 'a|)")),
                ("(fo|o bar)", Some("(bar foo|)")),
                ("(a ; c\n |b)", Some("(b ; c\n   a|)")),
                ("(|a)", None),
                ("|", None),
            ],
        );
    }

    #[test]
    fn splits_and_joins() {
        check(
            Command::SplitList,
            &[
                ("(a b| c)", Some("(a b)| (c)")),
                ("#(1| 2)", Some("#(1)| #(2)")),
                ("'(a| b)", Some("'(a)| (b)")),
                ("(a\n |b)", Some("(a)|\n(b)")),
                ("(a|b c)", None),
                ("a| b", None),
                ("(a ;x|\n b)", None),
            ],
        );
        check(
            Command::JoinLists,
            &[
                ("(a b)| (c)", Some("(a b| c)")),
                ("(a)|(b)", Some("(a| b)")),
                ("(a) |'(b)", Some("(a |b)")),
                ("(a) |b", None),
                ("(a|) (b)", None),
            ],
        );
    }

    #[test]
    fn moves_by_forms() {
        check(
            Command::NextForm,
            &[
                ("(|a b)", Some("(a| b)")),
                ("(a b|)", Some("(a b)|")),
                ("|'(a) b", Some("'(a)| b")),
                ("(a |; c\n b)", Some("(a ; c\n b|)")),
                ("a|", None),
            ],
        );
        check(
            Command::PreviousForm,
            &[
                ("(a b|)", Some("(a |b)")),
                ("(|a)", Some("|(a)")),
                ("x '(a) |", Some("x |'(a) ")),
                ("|a", None),
            ],
        );
        check(
            Command::UpList,
            &[
                ("(a (b |c))", Some("(a |(b c))")),
                ("'(a |b)", Some("|'(a b)")),
                ("|a", None),
            ],
        );
        check(
            Command::DownList,
            &[
                ("|a (b c)", Some("a (|b c)")),
                ("|'(b)", Some("'(|b)")),
                ("|#(1)", Some("#(|1)")),
                ("(a|)", None),
            ],
        );
    }

    #[test]
    fn keeps_schemes_brackets_matched() {
        let scheme = |command, shown| after(Dialect::Scheme, command, shown).unwrap();
        let slurped = scheme(Command::SlurpForward, "(cond [a| b] c)");
        assert_eq!(slurped, "(cond [a| b c])");
        let barfed = scheme(Command::BarfForward, "(cond [a| b c])");
        assert_eq!(barfed, "(cond [a| b] c)");
        assert_eq!(scheme(Command::SplitList, "[a| b]"), "[a]| [b]");
        assert_eq!(scheme(Command::JoinLists, "[a b]|(c d)"), "[a b| c d]");
        assert_eq!(scheme(Command::JoinLists, "(a b)| [c d]"), "(a b| c d)");
        // A form that `#;` comments out is not a form to take in.
        let slurped = scheme(Command::SlurpForward, "(a|) #;(b) c");
        assert_eq!(slurped, "(a| #;(b) c)");
    }

    #[test]
    fn expands_to_the_form_then_outward() {
        let text: Vec<char> = "(f '(ab) c)".chars().collect();
        let grow = |from: usize, to: usize| {
            let range = expand(Dialect::CommonLisp, &text, from..to)?;
            Some(text[range].iter().collect::<String>())
        };
        assert_eq!(grow(6, 6).as_deref(), Some("ab"));
        assert_eq!(grow(5, 7).as_deref(), Some("'(ab)"));
        assert_eq!(grow(3, 8).as_deref(), Some("(f '(ab) c)"));
        assert_eq!(grow(0, 11), None);
        // From a blank, the list around it.
        let blank: Vec<char> = "(a  b)".chars().collect();
        assert_eq!(expand(Dialect::CommonLisp, &blank, 3..3), Some(0..6));
    }

    #[test]
    fn parinfer_keeps_what_a_command_did() {
        for (command, shown) in [
            (Command::SlurpForward, "(when t|)\n(print x)"),
            (Command::BarfForward, "(when t\n  (a)\n  |(b))"),
            (Command::Raise, "(when t\n  (let ()\n    |(print x)))"),
            (Command::Splice, "(when t\n  (progn|\n    (a)\n    (b)))"),
            (Command::SplitList, "(a\n |b)"),
        ] {
            let before = after(Dialect::CommonLisp, command, shown).unwrap();
            let before = before.replace('|', "");
            let text = format!("{before}\nx");
            let changes = [Span::between(&before, &text).unwrap()];
            let typed = Typed {
                before: &before,
                cursor_before: before.len(),
                changes: &changes,
                text: &text,
                cursor: text.len(),
                selection: text.len()..text.len(),
            };
            let (spans, _) = parinfer::correct(Dialect::CommonLisp, &typed).unwrap();
            assert_eq!(spans, [], "{command:?}");
        }
    }

    /// A release build ends when Rust code panics.
    #[test]
    fn works_at_every_place_in_any_text() {
        for text in [
            "#(a #'(b) \"c d\" #\\( ; e\n f) '(",
            "(a (b\n;; c\n) #| (d\n |# λé \"…\n  \" )) ) x",
            "[a #;(b\n c) [d) e] #`(f ,@[g]) |h i|",
            "()()#()\t\n\n  (\n)\r\n(((",
        ] {
            let text: Vec<char> = text.chars().collect();
            let code = |text: &[char]| text.iter().filter(|c| c.is_alphabetic()).count();
            for dialect in [Dialect::CommonLisp, Dialect::Scheme, Dialect::Racket] {
                for at in 0..=text.len() {
                    expand(dialect, &text, at..text.len());
                    for entry in COMMANDS {
                        let outcome = run(dialect, &text, at, entry.command, &Specs::default());
                        let (new, cursor) = match outcome {
                            Some(Outcome::Edit(new, cursor)) => (new, cursor),
                            Some(Outcome::Move(cursor)) => (text.clone(), cursor),
                            None => continue,
                        };
                        assert!(cursor <= new.len());
                        if !matches!(entry.command, Command::KillForm | Command::Raise) {
                            assert_eq!(code(&new), code(&text), "{:?} at {at}", entry.command);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn no_key_has_two_commands() {
        let keys: Vec<_> = COMMANDS.iter().flat_map(|c| c.keys).collect();
        assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
    }
}
