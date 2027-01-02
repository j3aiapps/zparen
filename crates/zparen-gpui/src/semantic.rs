//! Colors the heads of forms by what the running Lisp knows of them. A macro, the user's own
//! too, reads as syntax, and a function reads as a call, even when its name looks like syntax.

use crate::colors;
use crate::core;
use crate::lisp::{self, Dialect};
use crate::settings;
use crate::themes::Palette;
use crate::tree::{self, Node, NodeKind, Text};
use gpui_kit::component::input::{EditorState, Rope, TextDecoration, TextDecorationCollection};
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;
use zparen_core::ops::{Op, Reply};

/// How many names to ask about at once.
const BATCH: usize = 400;

/// Coalton's own forms, which Common Lisp does not know.
const COALTON: &[&str] = &[
    "coalton-toplevel",
    "coalton",
    "declare",
    "match",
    "fn",
    "lisp",
    "rec",
    "for",
    "for*",
    "break",
    "continue",
    "return",
    "derive",
    "repr",
    "monomorphize",
    "specialize",
    "inline",
    "noinline",
    "handle",
    "protect",
    "resumable",
    "resume-to",
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Special,
    Macro,
    Function,
}

/// What each name names, by package and name, for every editor.
#[derive(Default)]
struct Kinds {
    known: RefCell<HashMap<(String, String), Option<Kind>>>,
    /// Counts up when names may name something else.
    age: u64,
    ready: bool,
}

impl Global for Kinds {}

pub fn init(cx: &mut App) {
    cx.set_global(Kinds::default());
}

/// Code changed in the running Lisp, so names may name something else now.
pub fn code_changed(cx: &mut App) {
    cx.update_global(|kinds: &mut Kinds, _| {
        kinds.known.get_mut().clear();
        kinds.age += 1;
    });
}

pub fn set_ready(ready: bool, cx: &mut App) {
    cx.global_mut::<Kinds>().ready = ready;
    code_changed(cx);
}

/// Calls `then` after code changed.
pub fn on_change<T: 'static>(
    cx: &mut Context<T>,
    then: impl FnMut(&mut T, &mut Context<T>) + 'static,
) -> Subscription {
    cx.observe_global::<Kinds>(then)
}

#[derive(Debug, PartialEq)]
struct Head {
    range: Range<usize>,
    name: String,
    package: String,
}

/// The names that head the forms of a text, with their bytes. `package` is for text that no
/// `in-package` governs. Quoted lists are data, and have no heads.
fn heads(dialect: Dialect, source: &str, package: &str) -> Vec<Head> {
    let text = Text::new(source);
    let mut bytes = Vec::with_capacity(text.chars.len() + 1);
    bytes.push(0);
    for c in &text.chars {
        bytes.push(bytes[bytes.len() - 1] + c.len_utf8());
    }
    let reading = lisp::read(dialect, source);
    let mut found = Vec::new();
    fn visit(text: &Text, bytes: &[usize], node: &Rc<Node>, package: &str, found: &mut Vec<Head>) {
        let prefix = &text.chars[node.from..node.start];
        if node.kind != NodeKind::List || prefix.contains(&'\'') {
            return;
        }
        let parts = tree::forms(&node.children);
        if let Some(head) = parts.first()
            && head.kind == NodeKind::Atom
            && head.from == head.start
        {
            let name = text.slice(head.start, head.to);
            let symbol = !name.starts_with([':', '#']) && !name.starts_with(char::is_numeric);
            if symbol && !COALTON.contains(&name.to_lowercase().as_str()) {
                found.push(Head {
                    range: bytes[head.start]..bytes[head.to],
                    name,
                    package: package.into(),
                });
            }
        }
        for part in parts {
            visit(text, bytes, part, package, found);
        }
    }
    let mut current = package.to_string();
    for node in tree::parse(dialect, &text.chars) {
        visit(&text, &bytes, &node, &current, &mut found);
        // Only such a form changes the package.
        let form = &source[bytes[node.from]..bytes[node.to]];
        if form.len() < 300 && (form.contains("package") || form.contains("PACKAGE")) {
            let after = lisp::named_package(source, &reading, bytes[node.to]);
            current = after.unwrap_or(current);
        }
    }
    found
}

/// The colored heads of one editor.
pub struct Heads {
    marks: Rc<TextDecorationCollection>,
    /// The text the marks are for, how old the names were, and whether they are on.
    drawn: Option<(Rope, u64, bool)>,
    asking: Task<()>,
}

impl Heads {
    pub fn new(editor: &Entity<EditorState>, cx: &mut App) -> Self {
        let marks = editor.update(cx, |editor, cx| {
            editor.create_decorations_collection(Vec::new(), cx)
        });
        Self {
            marks: Rc::new(marks),
            drawn: None,
            asking: Task::ready(()),
        }
    }

    /// Forgets what is drawn, after the colors changed.
    pub fn redraw(&mut self) {
        self.drawn = None;
    }

    /// Colors the heads again when the text or what Lisp knows changed. Lisp is asked a moment
    /// after the last edit. Until it answers, the marks move with the text.
    pub fn follow(
        &mut self,
        editor: &Entity<EditorState>,
        dialect: Dialect,
        package: String,
        cx: &mut App,
    ) {
        let kinds = cx.global::<Kinds>();
        let on = kinds.ready && settings::get(cx).semantic_colors;
        let now = Some((editor.read(cx).text().clone(), kinds.age, on));
        if self.drawn == now {
            return;
        }
        let typed = matches!((&self.drawn, &now), (Some(a), Some(b)) if a.0 != b.0);
        self.drawn = now;
        if !on {
            self.asking = Task::ready(());
            return self.marks.clear(cx);
        }
        let source = editor.read(cx).value().to_string();
        let marks = self.marks.clone();
        self.asking = cx.spawn(async move |cx| {
            if typed {
                let pause = Duration::from_millis(250);
                cx.background_executor().timer(pause).await;
            }
            let read = async move { heads(dialect, &source, &package) };
            let heads = cx.background_spawn(read).await;
            let mut missing: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            cx.update(|cx| {
                let known = cx.global::<Kinds>().known.borrow();
                for head in &heads {
                    if !known.contains_key(&(head.package.clone(), head.name.clone())) {
                        let names = missing.entry(&head.package).or_default();
                        names.insert(&head.name);
                    }
                }
            });
            for (package, names) in missing {
                let names: Vec<String> = names.into_iter().map(String::from).collect();
                for names in names.chunks(BATCH) {
                    let op = Op::ClassifySymbols {
                        names: names.into(),
                        package: package.into(),
                    };
                    let reply = cx.update(|cx| core::lisp(op, cx)).await;
                    // Without an answer, the colors of the text itself stay.
                    let Ok(Reply::Names { items }) = reply else {
                        return;
                    };
                    cx.update(|cx| learn(package, names, &items, cx));
                }
            }
            cx.update(|cx| {
                let decorations = heads.iter().filter_map(|head| mark(head, cx)).collect();
                marks.set(decorations, cx);
            });
        });
    }
}

/// Keeps what Lisp said, without telling the editors: only the one that asked needs it.
fn learn(package: &str, names: &[String], kinds: &[String], cx: &App) {
    let mut known = cx.global::<Kinds>().known.borrow_mut();
    for (name, kind) in names.iter().zip(kinds) {
        let kind = match kind.as_str() {
            "special" => Some(Kind::Special),
            "macro" => Some(Kind::Macro),
            "function" => Some(Kind::Function),
            _ => None,
        };
        known.insert((package.into(), name.clone()), kind);
    }
}

fn mark(head: &Head, cx: &App) -> Option<TextDecoration> {
    let key = (head.package.clone(), head.name.clone());
    let kind = (*cx.global::<Kinds>().known.borrow().get(&key)?)?;
    let (own, base) = match kind {
        Kind::Special => (None, lisp::Kind::Special),
        Kind::Macro => (Some("syn-macro"), lisp::Kind::Special),
        Kind::Function => (Some("syn-function"), lisp::Kind::Symbol),
    };
    let own = own.and_then(|name| cx.global::<Palette>().get(name));
    let style = HighlightStyle {
        color: Some(own.unwrap_or_else(|| colors::syntax(cx).color(base))),
        ..Default::default()
    };
    Some(TextDecoration::new(head.range.clone(), style))
}

#[cfg(test)]
mod tests {
    use super::heads;
    use crate::lisp::Dialect;

    fn found(source: &str) -> Vec<(String, String)> {
        let heads = heads(Dialect::CommonLisp, source, "USER");
        for head in &heads {
            assert_eq!(source[head.range.clone()], head.name);
        }
        let pair = |h: super::Head| (h.name, h.package);
        heads.into_iter().map(pair).collect()
    }

    fn names(source: &str) -> Vec<String> {
        found(source).into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn heads_are_first_names_of_code() {
        assert_eq!(
            names("(é (; no\n b c) '(d (e)) `(f ,(g)) \"(h)\")"),
            ["é", "b", "f", "g"]
        );
        assert_eq!(
            names("(let ((x 1)) (:k) (1 2) ((lambda ()) 3))"),
            ["let", "x", "lambda"]
        );
        assert_eq!(
            names("(coalton-toplevel (declare f) (define f))"),
            ["define"]
        );
        assert_eq!(names("(a (b"), ["a", "b"]);
        assert_eq!(names(""), [""; 0]);
    }

    #[test]
    fn a_head_is_read_in_the_package_before_it() {
        let packages: Vec<_> = found("(a)\n(in-package :foo)\n(b)\n(in-package #:bar)\n(c)")
            .into_iter()
            .map(|(name, package)| format!("{name} {package}"))
            .collect();
        assert_eq!(
            packages,
            [
                "a USER",
                "in-package USER",
                "b FOO",
                "in-package FOO",
                "c BAR"
            ]
        );
    }
}
