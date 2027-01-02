//! What Lisp says about the name at the cursor: its documentation in a box, and the arguments
//! of the call around it, for the status bar.

use crate::assist::Assist;
use crate::core;
use crate::lisp::{self, Dialect};
use crate::tree::{self, Node, NodeKind, Text};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{EditorState, Rope};
use gpui_kit::*;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;
use zparen_core::ops::{AutodocArg, CursorMarker, Op, Reply};

/// The most lines of documentation that a box shows.
const LINES: usize = 18;

/// What Swank answered about a name, in full. See [`text_of`].
pub fn described(reply: Result<Reply, String>) -> Option<String> {
    match reply {
        Ok(Reply::Text { text }) => text_of(&text),
        _ => None,
    }
}

/// The arguments of a function or a macro.
pub fn arguments(symbol: String, package: String, cx: &App) -> Task<Option<String>> {
    let form = vec![AutodocArg::Token(symbol), empty(), cursor()];
    let reply = core::lisp(Op::Autodoc { form, package }, cx);
    cx.background_spawn(async move {
        match reply.await {
            Ok(Reply::Arglist { text, .. }) if text.starts_with('(') => Some(text),
            _ => None,
        }
    })
}

/// Swank's text without its "Documentation for the symbol X:", or None when it documents nothing.
fn text_of(text: &str) -> Option<String> {
    let text = match text.split_once('\n') {
        Some((first, rest)) if first.starts_with("Documentation for the symbol ") => rest,
        _ => text,
    };
    let text = text.trim();
    let lower = text.to_lowercase();
    let mut words = text.split_whitespace();
    // The Chez and Racket servers answer a name they do not know with "x is not defined."
    let undefined = words.next().is_some() && words.eq(["is", "not", "defined."]);
    if text.is_empty()
        || lower.starts_with("no such symbol")
        || lower.starts_with("not documented")
        || undefined
    {
        return None;
    }
    Some(text.into())
}

/// As much of the text as a box shows.
fn documented(text: &str) -> Option<String> {
    let text = text_of(text)?;
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() > LINES {
        return Some(format!("{}\n…", lines[..LINES].join("\n")));
    }
    Some(text)
}

/// What Lisp has on a name: its documentation, or else its arguments.
pub fn documentation(symbol: String, package: String, cx: &App) -> Task<Option<String>> {
    let described = core::lisp(
        Op::Describe {
            symbol: symbol.clone(),
            package: package.clone(),
        },
        cx,
    );
    cx.spawn(async move |cx| {
        let Ok(Reply::Text { text }) = described.await else {
            return None;
        };
        let doc = documented(&text);
        if doc.is_some() || text.starts_with("No such symbol") {
            return doc;
        }
        cx.update(|cx| arguments(symbol, package, cx)).await
    })
}

/// The documentation of a name, in a box above it until the cursor moves.
pub struct DocTip {
    editor: Entity<EditorState>,
    name: Range<usize>,
    text: SharedString,
    /// The text and the cursor it is for.
    seen: (Rope, usize),
}

impl DocTip {
    /// Asks Lisp about the name at the cursor, or just after it. `package` is for text that no
    /// `in-package` governs.
    pub fn ask(
        editor: &Entity<EditorState>,
        assist: &Assist,
        cx: &App,
    ) -> Option<Task<Option<DocTip>>> {
        let state = editor.read(cx);
        let (source, at) = (state.value().to_string(), state.cursor());
        let next = source[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8());
        let found = assist.name(&source, at);
        let (name, package) = found.or_else(|| assist.name(&source, next))?;
        let symbol = source[name.clone()].to_string();
        let answer = documentation(symbol.clone(), package, cx);
        let (editor, seen) = (editor.clone(), (state.text().clone(), at));
        Some(cx.spawn(async move |cx| {
            let text = answer.await;
            let text = text.unwrap_or_else(|| format!("No documentation for {symbol}"));
            let tip = DocTip {
                editor,
                name,
                text: text.into(),
                seen,
            };
            cx.update(|cx| tip.holds(cx)).then_some(tip)
        }))
    }

    /// Whether the cursor and the text are as they were.
    pub fn holds(&self, cx: &App) -> bool {
        let state = self.editor.read(cx);
        state.cursor() == self.seen.1 && *state.text() == self.seen.0
    }

    pub fn render(
        &self,
        editor: &Entity<EditorState>,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        if self.editor != *editor {
            return None;
        }
        let place = editor.read(cx).range_to_bounds(&self.name)?;
        let theme = cx.theme();
        let panel = div()
            .id("documentation")
            .occlude()
            .p_3()
            .max_w(px(640.))
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size * 0.92)
            .child(self.text.clone());
        Some(deferred(
            anchored()
                .anchor(Anchor::BottomLeft)
                .position(place.origin - point(px(0.), px(2.)))
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        ))
    }
}

fn empty() -> AutodocArg {
    AutodocArg::Token(String::new())
}

fn cursor() -> AutodocArg {
    AutodocArg::Cursor(CursorMarker { cursor: true })
}

/// The call around a character in the shape `swank:autodoc` takes. The innermost two lists are
/// enough for the arguments of a macro that takes its arguments apart.
pub fn call_around(dialect: Dialect, text: &Text, at: usize) -> Option<Vec<AutodocArg>> {
    fn collect(text: &Text, list: &Node, around: &[&Rc<Node>], at: usize) -> Vec<AutodocArg> {
        let mut args = Vec::new();
        let mut typing = false;
        for part in tree::forms(&list.children) {
            if part.from >= at {
                break;
            }
            typing = part.to >= at && part.kind != NodeKind::List;
            args.push(match part.kind {
                NodeKind::List if around.first().is_some_and(|n| Rc::ptr_eq(n, part)) => {
                    AutodocArg::Nested(collect(text, part, &around[1..], at))
                }
                NodeKind::List => AutodocArg::Nested(collect(text, part, &[], usize::MAX)),
                // Its text says nothing about the arguments.
                NodeKind::String => AutodocArg::Token("\"\"".into()),
                _ => AutodocArg::Token(text.slice(part.from, part.to.min(at))),
            });
        }
        if around.is_empty() && at != usize::MAX {
            // Between two arguments, a new one starts.
            if !typing {
                args.push(empty());
            }
            args.push(cursor());
        }
        args
    }
    let nodes = tree::parse(dialect, &text.chars);
    let path = tree::path_at(&nodes, at);
    let lists: Vec<_> = path
        .iter()
        .filter(|n| n.kind == NodeKind::List)
        .copied()
        .collect();
    let around = &lists[lists.len().saturating_sub(2)..];
    let args = collect(text, around.first()?, &around[1..], at);
    matches!(args.first(), Some(AutodocArg::Token(_))).then_some(args)
}

/// The arguments of the call at the cursor, of the editor that has the focus.
pub struct CallHint {
    shown: Option<(SharedString, Option<Range<usize>>)>,
    seen: Option<(EntityId, Rope, usize)>,
    asking: Task<()>,
}

impl CallHint {
    pub fn new() -> Self {
        Self {
            shown: None,
            seen: None,
            asking: Task::ready(()),
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.seen = None;
        self.asking = Task::ready(());
        if self.shown.take().is_some() {
            cx.notify();
        }
    }

    /// Asks about the call around the cursor, when the text or the cursor changed.
    pub fn follow(
        &mut self,
        editor: &Entity<EditorState>,
        dialect: Dialect,
        package: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let state = editor.read(cx);
        let now = (editor.entity_id(), state.text().clone(), state.cursor());
        if self.seen.as_ref() == Some(&now) {
            return;
        }
        let (source, at) = (state.value().to_string(), now.2);
        self.seen = Some(now);
        self.asking = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let read = async move {
                let text = Text::new(&source);
                let form = call_around(dialect, &text, text.position_of(at))?;
                let package = package.unwrap_or_else(|| {
                    lisp::package_at(&source, &lisp::read(dialect, &source), at)
                });
                Some(Op::Autodoc { form, package })
            };
            let shown = match cx.background_spawn(read).await {
                Some(op) => match cx.update(|cx| core::lisp(op, cx)).await {
                    Ok(Reply::Arglist { text, active }) if text.starts_with('(') => {
                        let byte = |at: usize| lisp::byte_offset(&text, at as i64);
                        let active = active.map(|a| byte(a.start)..byte(a.end));
                        Some((SharedString::from(text.clone()), active))
                    }
                    _ => None,
                },
                None => None,
            };
            this.update(cx, |this, cx| {
                if this.shown != shown {
                    this.shown = shown;
                    cx.notify();
                }
            })
            .ok();
        });
    }

    pub fn render(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let (text, active) = self.shown.clone()?;
        let theme = cx.theme();
        let strong = HighlightStyle {
            color: Some(theme.primary),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let marks = active.map(|range| (range, strong));
        Some(
            div()
                .min_w_0()
                .truncate()
                .font_family(theme.mono_font_family.clone())
                .child(StyledText::new(text).with_highlights(marks)),
        )
    }
}

/// Breaks long lines at a space.
pub fn wrap(text: &str, columns: usize) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some((limit, _)) = rest.char_indices().nth(columns) {
            let indent = rest.len() - rest.trim_start().len();
            let Some(at) = rest[..limit].rfind(' ').filter(|at| *at > indent) else {
                break;
            };
            lines.push(&rest[..at]);
            rest = rest[at..].trim_start();
        }
        lines.push(rest);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{call_around, documented, wrap};
    use crate::lisp::Dialect;
    use crate::tree::Text;
    use zparen_core::ops::AutodocArg;

    /// The call with `|` as the cursor, `_` as an empty argument.
    fn call(source: &str) -> String {
        fn write(args: &[AutodocArg]) -> String {
            let parts = args.iter().map(|arg| match arg {
                AutodocArg::Token(t) if t.is_empty() => "_".into(),
                AutodocArg::Token(t) => t.clone(),
                AutodocArg::Nested(args) => write(args),
                AutodocArg::Cursor(_) => "|".into(),
            });
            format!("({})", parts.collect::<Vec<String>>().join(" "))
        }
        let at = source.chars().position(|c| c == '|').unwrap();
        let text = Text::new(&source.replacen('|', "", 1));
        call_around(Dialect::CommonLisp, &text, at).map_or("none".into(), |c| write(&c))
    }

    #[test]
    fn the_call_around_the_cursor() {
        assert_eq!(
            call("(defun f () (with-open-file (s |"),
            "(with-open-file (s _ |))"
        );
        assert_eq!(call("(mapcar #'car li|st)"), "(mapcar #'car li |)");
        assert_eq!(call("(é \"a (b\" | c)"), "(é \"\" _ |)");
        assert_eq!(call("(let ((x 1)) (f x| y))"), "(let ((x 1)) (f x |))");
        assert_eq!(call("(f (g 1) |)"), "(f (g 1) _ |)");
        assert_eq!(call("(|)"), "(_ |)");
        assert_eq!(call("(a b) |"), "none");
        assert_eq!(call("(let ((x|"), "none");
    }

    #[test]
    fn only_documentation_shows() {
        assert_eq!(
            documented("Documentation for the symbol F:\n\nFunction:\n Adds.").unwrap(),
            "Function:\n Adds."
        );
        assert_eq!(documented("Not documented."), None);
        assert_eq!(documented("No such symbol, X, in Y."), None);
        assert_eq!(documented("foo is not defined."), None);
        assert_eq!(documented("  "), None);
        let long = documented(&"é\n".repeat(30)).unwrap();
        assert_eq!(long.lines().count(), 19);
    }

    #[test]
    fn long_lines_break_at_a_space() {
        assert_eq!(wrap("  aa bb cc\nd", 6), "  aa\nbb cc\nd");
        assert_eq!(wrap("ééééééé b", 3), "ééééééé b");
        assert_eq!(wrap("", 3), "");
    }
}
