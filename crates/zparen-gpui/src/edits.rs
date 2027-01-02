//! What is typed in an editor of Lisp code: Parinfer's corrections, and undo.
//!
//! GPUI Kit's own undo cannot join an edit with the correction that follows it, so undo would
//! stop between the two. Here both are one step.

use crate::assist::ends_in_name;
use crate::lisp::Dialect;
use crate::parinfer::{self, Refusal, Typed};
use gpui_kit::component::input::EditorState;
use gpui_kit::{App, Entity, Window};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A piece of a text that was replaced. `at` is its byte in the new text, so a list of spans
/// in order applies from the first to the last.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub at: usize,
    pub old: String,
    pub new: String,
}

impl Span {
    /// What is between the common start and the common end of two texts, or None when they are equal.
    pub fn between(old: &str, new: &str) -> Option<Span> {
        if old == new {
            return None;
        }
        let same = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b);
        let mut at = same.count();
        while !old.is_char_boundary(at) || !new.is_char_boundary(at) {
            at -= 1;
        }
        let (old_rest, new_rest) = (&old[at..], &new[at..]);
        let ends = old_rest.bytes().rev().zip(new_rest.bytes().rev());
        let mut end = ends.take_while(|(a, b)| a == b).count();
        while !old_rest.is_char_boundary(old_rest.len() - end)
            || !new_rest.is_char_boundary(new_rest.len() - end)
        {
            end -= 1;
        }
        Some(Span {
            at,
            old: old_rest[..old_rest.len() - end].into(),
            new: new_rest[..new_rest.len() - end].into(),
        })
    }

    pub fn apply(text: &str, spans: &[Span]) -> String {
        let mut text = text.to_string();
        for span in spans {
            text.replace_range(span.at..span.at + span.old.len(), &span.new);
        }
        text
    }

    fn reversed(&self) -> Span {
        Span {
            at: self.at,
            old: self.new.clone(),
            new: self.old.clone(),
        }
    }

    /// Where `offset` goes. Text put in at the offset itself comes after it.
    fn follow(spans: &[Span], offset: usize) -> usize {
        spans.iter().fold(offset, |at, span| {
            if at <= span.at {
                at
            } else if at >= span.at + span.old.len() {
                at - span.old.len() + span.new.len()
            } else {
                span.at + (at - span.at).min(span.new.len())
            }
        })
    }
}

/// The selections as the editor gives them: the active one first, each with its direction.
type Selections = Vec<(Range<usize>, bool)>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Typing,
    Deleting,
    Other,
}

struct Step {
    span: Span,
    before: Selections,
    after: Selections,
    kind: Kind,
    at: Instant,
    /// The steps that Vim's `u` takes back together have the same number.
    group: Option<u64>,
}

/// Who changed the text. Parinfer leaves a command's edit alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    User,
    Command,
    /// One of Vim's commands. Some, such as `=`, must keep Parinfer out.
    Vim {
        parinfer: bool,
    },
}

impl By {
    fn corrected(self) -> bool {
        matches!(self, By::User | By::Vim { parinfer: true })
    }
}

/// A change to carry marks and notes over: the text before it and after it.
pub struct Stage {
    pub before: String,
    pub after: String,
    pub spans: Vec<Span>,
}

/// The steps that undo and redo take.
#[derive(Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    group: Option<u64>,
    groups: u64,
}

/// Follows one editor's text. Two editors of one file share its history.
pub struct Edits {
    text: String,
    selections: Selections,
    refusal: Option<Refusal>,
    history: Rc<RefCell<History>>,
}

/// Letters typed closer together than this are one step.
const GROUP: Duration = Duration::from_millis(500);
const MAX_STEPS: usize = 1000;
const PAIRS: [(char, char); 4] = [('(', ')'), ('[', ']'), ('"', '"'), ('|', '|')];

impl Edits {
    pub fn new(text: String) -> Self {
        Self {
            text,
            selections: vec![(0..0, false)],
            refusal: None,
            history: Rc::default(),
        }
    }

    /// For another editor of the same file, which must have the same text.
    pub fn beside(&self) -> Self {
        Self {
            history: self.history.clone(),
            ..Self::new(self.text.clone())
        }
    }

    /// Puts what changed in the file's other editor in this one. The view and the selections
    /// stay on their text.
    pub fn mirror(
        &mut self,
        editor: &Entity<EditorState>,
        stages: &[Stage],
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(last) = stages.last() else { return };
        self.text = last.after.clone();
        self.refusal = None;
        let spans: Vec<Span> = stages.iter().flat_map(|s| s.spans.clone()).collect();
        for (range, _) in &mut self.selections {
            *range = Span::follow(&spans, range.start)..Span::follow(&spans, range.end);
        }
        let now = editor.read(cx).text().to_string();
        if let Some(span) = Span::between(&now, &self.text) {
            let top = editor.read(cx).scroll_y_f64();
            replace(editor, &span, &self.selections, window, cx);
            editor.update(cx, |editor, cx| editor.set_scroll_y_f64(top, cx));
        }
    }

    /// Puts all edits until [`Self::release`] in one group.
    pub fn hold(&mut self) {
        let mut history = self.history.borrow_mut();
        if history.group.is_none() {
            history.groups += 1;
            history.group = Some(history.groups);
        }
    }

    pub fn release(&mut self) {
        self.history.borrow_mut().group = None;
    }

    /// Takes in text that was added at the end, which undo leaves there.
    pub fn grown(&mut self, more: &str) {
        self.text.push_str(more);
    }

    /// Takes in a selection that changed without an edit.
    pub fn selected(&mut self, selections: Vec<(Range<usize>, bool)>) {
        self.selections = selections;
    }

    pub fn selections(&self) -> &[(Range<usize>, bool)] {
        &self.selections
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Why Parinfer left the last edit alone, if it did.
    pub fn refusal(&self) -> Option<&Refusal> {
        self.refusal.as_ref()
    }

    /// Takes in what the editor now has: a new selection, or an edit, which `parinfer` corrects
    /// for code in that dialect. Returns the changes, in order.
    pub fn follow(
        &mut self,
        editor: &Entity<EditorState>,
        parinfer: Option<Dialect>,
        by: By,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Stage> {
        let state = editor.read(cx);
        // A half composed character is not in the text yet.
        if state.is_composing() {
            return Vec::new();
        }
        let selections = state.selections();
        let rope = state.text();
        if rope.len() == self.text.len() && *rope == self.text.as_str() {
            self.selections = selections;
            return Vec::new();
        }
        let text = rope.to_string();
        let old = self.text.clone();
        let typed = self.edited(
            text.clone(),
            selections.clone(),
            parinfer,
            by,
            Instant::now(),
        );
        // The editor has the typed text. The rest is one more replacement.
        if let Some(span) = Span::between(&text, &self.text) {
            replace(editor, &span, &self.selections, window, cx);
            // The correction closed the completions that the typing asked for.
            let (cursor, _) = &self.selections[0];
            if by == By::User && cursor.is_empty() && ends_in_name(&self.text[..cursor.end]) {
                editor.update(cx, |editor, cx| editor.show_completions(window, cx));
            }
        } else if self.selections != selections {
            let selections = self.selections.clone();
            editor.update(cx, |editor, cx| editor.set_selections(selections, cx));
        }
        let mut stages = Vec::new();
        let mut before = old;
        for spans in typed {
            let after = Span::apply(&before, &spans);
            stages.push(Stage {
                before,
                after: after.clone(),
                spans,
            });
            before = after;
        }
        stages
    }

    /// Records an edit. Returns the spans of what was typed, then those of the correction.
    fn edited(
        &mut self,
        text: String,
        selections: Selections,
        parinfer: Option<Dialect>,
        by: By,
        now: Instant,
    ) -> Vec<Vec<Span>> {
        let wrapped = match (by, parinfer) {
            (By::User, Some(_)) => self.wrapped(&text),
            _ => None,
        };
        let (spans, text, selections) = wrapped.unwrap_or_else(|| {
            let spans: Vec<Span> = Span::between(&self.text, &text).into_iter().collect();
            (spans, text, selections)
        });
        let kind = match (&spans[..], by) {
            ([span], By::User) if span.old.is_empty() && !span.new.contains('\n') => Kind::Typing,
            ([span], By::User) if span.new.is_empty() => Kind::Deleting,
            _ => Kind::Other,
        };
        let old = std::mem::replace(&mut self.text, text);
        let before = std::mem::replace(&mut self.selections, selections);
        self.refusal = None;
        let mut stages = vec![spans];
        if let Some(dialect) = parinfer.filter(|_| by.corrected()) {
            let (active, reversed) = self.selections[0].clone();
            let head =
                |range: &Range<usize>, reversed| if reversed { range.start } else { range.end };
            let corrected = parinfer::correct(
                dialect,
                &Typed {
                    before: &old,
                    cursor_before: before.first().map_or(0, |(range, back)| head(range, *back)),
                    changes: &stages[0],
                    text: &self.text,
                    cursor: head(&active, reversed),
                    selection: active.clone(),
                },
            );
            match corrected {
                Ok((spans, cursor)) => {
                    self.text = Span::apply(&self.text, &spans);
                    match cursor.filter(|_| self.selections.len() == 1 && active.is_empty()) {
                        Some(at) => self.selections = vec![(at..at, false)],
                        None => {
                            for (range, _) in &mut self.selections {
                                *range = Span::follow(&spans, range.start)
                                    ..Span::follow(&spans, range.end);
                            }
                        }
                    }
                    if !spans.is_empty() {
                        stages.push(spans);
                    }
                }
                Err(refusal) => self.refusal = Some(refusal),
            }
        }
        self.record(old, before, kind, now);
        stages
    }

    fn record(&mut self, old: String, before: Selections, kind: Kind, now: Instant) {
        let mut history = self.history.borrow_mut();
        let group = history.group;
        history.redo.clear();
        let last = history.undo.last().filter(|last| {
            kind != Kind::Other
                && last.kind == kind
                && last.group == group
                && last.after == before
                && now.duration_since(last.at) < GROUP
        });
        let (old, before) = match last {
            Some(last) => {
                let first = Span::apply(&old, &[last.span.reversed()]);
                let before = last.before.clone();
                history.undo.pop();
                (first, before)
            }
            None => (old, before),
        };
        let Some(span) = Span::between(&old, &self.text) else {
            return;
        };
        if history.undo.len() == MAX_STEPS {
            history.undo.remove(0);
        }
        history.undo.push(Step {
            span,
            before,
            after: self.selections.clone(),
            kind,
            at: now,
            group,
        });
    }

    /// An opener typed over selections, which goes around them instead.
    fn wrapped(&self, text: &str) -> Option<(Vec<Span>, String, Selections)> {
        if self.selections.iter().any(|(range, _)| range.is_empty()) {
            return None;
        }
        let first = self.selections.iter().map(|(range, _)| range.start).min()?;
        let open = text.get(first..)?.chars().next()?;
        let (_, close) = PAIRS.into_iter().find(|(o, _)| *o == open)?;
        let mut order: Vec<usize> = (0..self.selections.len()).collect();
        order.sort_by_key(|ix| self.selections[*ix].0.start);
        let (mut replaced, mut spans) = (self.text.clone(), Vec::new());
        let mut selections = self.selections.clone();
        for (nth, ix) in order.iter().enumerate() {
            let (range, reversed) = self.selections[*ix].clone();
            let shift = 2 * nth;
            spans.push(Span {
                at: range.start + shift,
                old: String::new(),
                new: open.into(),
            });
            spans.push(Span {
                at: range.end + shift + 1,
                old: String::new(),
                new: close.into(),
            });
            selections[*ix] = (range.start + shift + 1..range.end + shift + 1, reversed);
        }
        for ix in order.iter().rev() {
            replaced.replace_range(self.selections[*ix].0.clone(), &open.to_string());
        }
        (replaced == text).then(|| (spans.clone(), Span::apply(&self.text, &spans), selections))
    }

    /// Goes back one step, or forward one with `redo`, or that step's whole group. Returns the
    /// changes, which are none at the end.
    pub fn step(
        &mut self,
        editor: &Entity<EditorState>,
        redo: bool,
        whole: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Stage> {
        let mut stages = Vec::new();
        for (stage, span) in self.replay_group(redo, whole) {
            replace(editor, &span, &self.selections, window, cx);
            stages.push(stage);
        }
        stages
    }

    fn replay_group(&mut self, redo: bool, whole: bool) -> Vec<(Stage, Span)> {
        let next = |edits: &Self| {
            let history = edits.history.borrow();
            let steps = if redo { &history.redo } else { &history.undo };
            steps.last().map(|step| step.group)
        };
        let group = next(self);
        let mut replayed: Vec<_> = self.replay(redo).into_iter().collect();
        while whole && group.flatten().is_some() && next(self) == group {
            replayed.extend(self.replay(redo));
        }
        replayed
    }

    fn replay(&mut self, redo: bool) -> Option<(Stage, Span)> {
        let mut history = self.history.borrow_mut();
        let history = &mut *history;
        let (from, to) = match redo {
            true => (&mut history.redo, &mut history.undo),
            false => (&mut history.undo, &mut history.redo),
        };
        let step = from.pop()?;
        let (span, selections) = if redo {
            (step.span.clone(), step.after.clone())
        } else {
            (step.span.reversed(), step.before.clone())
        };
        let after = Span::apply(&self.text, std::slice::from_ref(&span));
        let before = std::mem::replace(&mut self.text, after.clone());
        self.selections = selections;
        self.refusal = None;
        to.push(step);
        let spans = vec![span.clone()];
        Some((
            Stage {
                before,
                after,
                spans,
            },
            span,
        ))
    }
}

/// Makes the editor's text `text`, changing only what differs, so the cursor and the view stay.
pub fn set_text(editor: &Entity<EditorState>, text: &str, window: &mut Window, cx: &mut App) {
    let state = editor.read(cx);
    let Some(span) = Span::between(&state.text().to_string(), text) else {
        return;
    };
    let mut selections = state.selections();
    for (range, _) in &mut selections {
        let spans = std::slice::from_ref(&span);
        *range = Span::follow(spans, range.start)..Span::follow(spans, range.end);
    }
    replace(editor, &span, &selections, window, cx);
}

/// Makes the edits, which apply in order. The selections stay on their text.
pub fn change(editor: &Entity<EditorState>, spans: &[Span], window: &mut Window, cx: &mut App) {
    let state = editor.read(cx);
    let text = state.text().to_string();
    let Some(span) = Span::between(&text, &Span::apply(&text, spans)) else {
        return;
    };
    let mut selections = state.selections();
    for (range, _) in &mut selections {
        *range = Span::follow(spans, range.start)..Span::follow(spans, range.end);
    }
    replace(editor, &span, &selections, window, cx);
}

/// Makes the editor's text `text`, with the cursor at `cursor`.
pub fn put(
    editor: &Entity<EditorState>,
    text: &str,
    cursor: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let selections = vec![(cursor..cursor, false)];
    match Span::between(&editor.read(cx).text().to_string(), text) {
        Some(span) => replace(editor, &span, &selections, window, cx),
        None => editor.update(cx, |editor, cx| editor.set_selections(selections, cx)),
    }
}

fn replace(
    editor: &Entity<EditorState>,
    span: &Span,
    selections: &Selections,
    window: &mut Window,
    cx: &mut App,
) {
    editor.update(cx, |editor, cx| {
        editor.set_selected_range(span.at..span.at + span.old.len(), cx);
        editor.replace(span.new.clone(), window, cx);
        editor.set_selections(selections.clone(), cx);
    });
}

#[cfg(test)]
mod tests {
    use super::{By, Edits, GROUP, Span};
    use crate::lisp::Dialect;
    use std::ops::Range;
    use std::time::{Duration, Instant};

    /// An editor without a window. `^` is the cursor in the texts here.
    struct Typist {
        edits: Edits,
        dialect: Option<Dialect>,
        clock: Instant,
    }

    impl Typist {
        fn new(shown: &str) -> Self {
            let at = shown.find('^').unwrap();
            let mut edits = Edits::new(shown.replace('^', ""));
            edits.selections = vec![(at..at, false)];
            Self {
                edits,
                dialect: Some(Dialect::CommonLisp),
                clock: Instant::now(),
            }
        }

        fn replace(&mut self, range: Range<usize>, new: &str, by: By) -> &mut Self {
            let mut text = self.edits.text.clone();
            text.replace_range(range.clone(), new);
            let at = range.start + new.len();
            self.clock += Duration::from_millis(50);
            self.edits
                .edited(text, vec![(at..at, false)], self.dialect, by, self.clock);
            self
        }

        fn cursor(&self) -> Range<usize> {
            self.edits.selections[0].0.clone()
        }

        fn insert(&mut self, text: &str) -> &mut Self {
            self.replace(self.cursor(), text, By::User)
        }

        fn type_(&mut self, text: &str) -> &mut Self {
            for c in text.chars() {
                self.insert(&c.to_string());
            }
            self
        }

        fn undo(&mut self) -> bool {
            self.edits.replay(false).is_some()
        }

        fn show(&self) -> String {
            let mut text = self.edits.text.clone();
            text.insert(self.cursor().end, '^');
            text
        }
    }

    #[test]
    fn parens_close_while_a_form_is_typed() {
        assert_eq!(
            Typist::new("^").type_("(defun f (x").show(),
            "(defun f (x^))"
        );
        let mut wide = Typist::new("\"漢字\" ^");
        assert_eq!(wide.type_("(a").show(), "\"漢字\" (a^)");
    }

    #[test]
    fn closers_follow_the_indentation() {
        let mut typist = Typist::new("(foo)\n^bar");
        assert_eq!(typist.insert("  ").show(), "(foo\n  ^bar)");
        let mut typist = Typist::new("(foo (^bar baz))");
        assert_eq!(typist.replace(5..6, "", By::User).show(), "(foo ^bar baz)");
        let mut typist = Typist::new("^(defun f ()\n  (g))\n(h)");
        assert_eq!(typist.replace(0..12, "", By::User).edits.text, "  (g)\n(h)");
        let mut typist = Typist::new("(progn\n  ^)");
        typist.insert("(when x\n    (print x))");
        assert_eq!(typist.edits.text, "(progn\n  (when x\n    (print x)))");
    }

    #[test]
    fn an_edit_and_its_correction_undo_together() {
        let mut typist = Typist::new("(a)\n^");
        assert_eq!(typist.type_("(").show(), "(a)\n(^)");
        assert!(typist.undo());
        assert_eq!(typist.show(), "(a)\n^");
        assert!(!typist.undo());
        typist.edits.replay(true);
        assert_eq!(typist.show(), "(a)\n(^)");
    }

    #[test]
    fn letters_typed_together_undo_together() {
        let mut typist = Typist::new("^");
        typist.type_("(foo");
        typist.clock += GROUP;
        typist.type_(" bar").insert("\n");
        typist.type_("x");
        for shown in ["(foo bar\n ^)", "(foo bar^)", "(foo^)", "^"] {
            assert!(typist.undo());
            assert_eq!(typist.show(), shown);
        }
        assert!(!typist.undo());
        // A move of the cursor ends the step.
        typist.type_("ab");
        typist.edits.selections = vec![(0..0, false)];
        typist.type_("c").undo();
        assert_eq!(typist.edits.text, "ab");
    }

    #[test]
    fn commands_and_a_parinfer_that_is_off_leave_text_alone() {
        let mut typist = Typist::new("^");
        assert_eq!(
            typist.replace(0..0, "(foo (bar", By::Command).show(),
            "(foo (bar^"
        );
        typist.dialect = None;
        assert_eq!(typist.type_("(a").show(), "(foo (bar(a^");
    }

    #[test]
    fn two_editors_of_a_file_share_one_history() {
        let mut left = Typist::new("(a^)");
        left.type_("b");
        let mut right = Typist {
            edits: left.edits.beside(),
            dialect: left.dialect,
            clock: left.clock,
        };
        assert_eq!(right.edits.text(), "(ab)");
        assert!(right.undo());
        assert_eq!(right.edits.text(), "(a)");
        // The left editor gets this through `mirror`, which records nothing.
        left.edits.text = right.edits.text.clone();
        assert!(!left.undo());
        assert!(left.edits.replay(true).is_some());
        assert_eq!(left.edits.text(), "(ab)");
        assert!(right.edits.replay(true).is_none());
    }

    #[test]
    fn a_group_goes_back_together_or_step_by_step() {
        let mut typist = Typist::new("(a)^");
        typist.type_(" b");
        typist.edits.hold();
        typist.replace(0..3, "", By::Vim { parinfer: true });
        typist.type_("(c").insert("\n").type_("d");
        assert_eq!(typist.show(), "(c)\nd^ b");
        typist.edits.release();
        typist.replace(0..1, "", By::Vim { parinfer: false });
        assert_eq!(typist.edits.text, "c)\nd b");
        typist.undo();
        assert_eq!(typist.edits.replay_group(false, true).len(), 4);
        assert_eq!(typist.edits.text, "(a) b");
        assert_eq!(typist.edits.replay_group(true, true).len(), 4);
        assert_eq!(typist.edits.text, "(c)\nd b");
        // Undo in the middle of a group takes one step.
        typist.undo();
        assert_eq!(typist.edits.text, "(c\n b)");
        typist.edits.replay_group(false, true);
        typist.edits.replay_group(false, true);
        assert_eq!(typist.edits.text, "(a)");
        assert!(typist.edits.replay_group(false, true).is_empty());
    }

    #[test]
    fn characters_symbols_and_comments_hide_parens() {
        let typed = |start: &str, text: &str| Typist::new(start).type_(text).show();
        assert_eq!(typed("^", "(list #\\( x"), "(list #\\( x^)");
        assert_eq!(typed("^", "(list |a(b| x"), "(list |a(b| x^)");
        assert_eq!(typed("#| (( |#\n^", "(f"), "#| (( |#\n(f^)");
        assert_eq!(typed("^", "(f #;(g"), "(f #);(g^)");
        let mut scheme = Typist::new("^");
        scheme.dialect = Some(Dialect::Scheme);
        assert_eq!(scheme.type_("(let ([x 1").show(), "(let ([x 1^]))");
        let mut scheme = Typist::new("^");
        scheme.dialect = Some(Dialect::Scheme);
        assert_eq!(scheme.type_("(f #;(g").show(), "(f #;(g^))");
    }

    #[test]
    fn an_open_string_is_refused_until_it_closes() {
        let mut typist = Typist::new("(foo ^)");
        assert_eq!(typist.type_("\"").show(), "(foo \"^)");
        assert_eq!(typist.edits.refusal().unwrap().at, 5);
        typist.type_("\"");
        assert_eq!(typist.edits.refusal(), None);
    }

    #[test]
    fn an_opener_goes_around_the_selection() {
        let mut typist = Typist::new("(foo bar)^");
        typist.edits.selections = vec![(5..8, false)];
        typist.replace(5..8, "(", By::User);
        assert_eq!(typist.edits.text, "(foo (bar))");
        assert_eq!(typist.edits.selections, [(6..9, false)]);
        typist.undo();
        assert_eq!(typist.edits.text, "(foo bar)");
        assert_eq!(typist.edits.selections, [(5..8, false)]);
        let mut two = Typist::new("a b^");
        two.edits.selections = vec![(2..3, false), (0..1, true)];
        let now = two.clock;
        two.edits.edited(
            "\" \"".into(),
            vec![(3..3, false), (1..1, false)],
            two.dialect,
            By::User,
            now,
        );
        assert_eq!(two.edits.text, "\"a\" \"b\"");
        assert_eq!(two.edits.selections, [(5..6, false), (1..2, true)]);
    }

    #[test]
    fn spans_keep_whole_characters() {
        // é and è share their first byte.
        let span = Span::between("aéb", "aèb").unwrap();
        assert_eq!((span.at, &*span.old, &*span.new), (1, "é", "è"));
        let span = Span::between("aa", "aaa").unwrap();
        assert_eq!(Span::apply("aa", &[span]), "aaa");
        assert_eq!(Span::between("a", "a"), None);
    }

    /// A release build ends when Parinfer panics, so no typed text may make it panic.
    #[test]
    fn no_typing_makes_parinfer_panic() {
        let pieces = [
            "(",
            ")",
            "[",
            "]",
            "{",
            "}",
            "\"",
            ";",
            "\\",
            "|",
            "#",
            "#|",
            "|#",
            "#\\",
            "#;",
            "'",
            "\n",
            "\r\n",
            "  ",
            " ",
            "\t",
            "a",
            "漢",
            "e\u{301}",
            "👩‍👧",
            ",@",
        ];
        let mut seed = 7_u64;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        for round in 0..400 {
            let mut typist = Typist::new("^");
            if round % 3 == 0 {
                typist.dialect = Some(Dialect::Scheme);
            }
            for _ in 0..60 {
                let mut cut = |text: &str| {
                    let at = random(text.len() + 1);
                    (0..=at)
                        .rev()
                        .find(|at| text.is_char_boundary(*at))
                        .unwrap()
                };
                let text = typist.edits.text.clone();
                let (a, b) = (cut(&text), cut(&text));
                match random(10) {
                    0 => typist.edits.selections = vec![(a.min(b)..a.max(b), a > b)],
                    1 => drop(typist.replace(a.min(b)..a.max(b), "", By::User)),
                    2 => drop(typist.undo()),
                    _ => drop(typist.insert(pieces[random(pieces.len())])),
                }
            }
            while typist.edits.replay(true).is_some() {}
            let last = typist.edits.text.clone();
            while typist.undo() {}
            while typist.edits.replay(true).is_some() {}
            assert_eq!(typist.edits.text, last);
        }
    }
}
