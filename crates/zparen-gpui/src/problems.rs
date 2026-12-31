//! The compiler's notes about each file, and the list that shows them.

use crate::lisp::{Kind, Reading};
use crate::nav::Place;
use gpui_kit::component::{ActiveTheme, h_flex};
use gpui_kit::*;
use std::collections::BTreeMap;
use std::ops::{Range, RangeInclusive};
use std::path::{Path, PathBuf};
use zparen_core::ops::Note;

/// Opens the place a note is about.
pub struct OpenProblem(pub PathBuf, pub Place);

impl EventEmitter<OpenProblem> for Problems {}

/// How serious a note is, worst first.
fn rank(severity: &str) -> usize {
    [
        "read-error",
        "error",
        "warning",
        "style-warning",
        "note",
        "redefinition",
    ]
    .iter()
    .position(|s| *s == severity)
    .unwrap_or(usize::MAX)
}

pub struct Problems {
    root: PathBuf,
    /// Each file's notes, worst first. A file without notes is left out.
    files: BTreeMap<PathBuf, Vec<Note>>,
    /// A file's name, or one of its notes.
    rows: Vec<(PathBuf, Option<usize>)>,
    list: ListState,
}

impl Problems {
    pub fn new() -> Self {
        Self {
            root: PathBuf::new(),
            files: BTreeMap::new(),
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
        }
    }

    pub fn set_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.root = root;
        self.clear(cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.files.clear();
        self.list_rows(cx);
    }

    pub fn count(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    pub fn of(&self, path: &Path) -> &[Note] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    /// Takes the notes of a compile, in place of the file's, or of the form's in `form`.
    pub fn compiled(
        &mut self,
        path: PathBuf,
        form: Option<RangeInclusive<i64>>,
        notes: Vec<Note>,
        cx: &mut Context<Self>,
    ) {
        let old = self.files.remove(&path).unwrap_or_default();
        let notes = merge(old, form, notes);
        if !notes.is_empty() {
            self.files.insert(path, notes);
        }
        self.list_rows(cx);
    }

    /// Keeps the file's notes at their code after an edit.
    pub fn edited(&mut self, path: &Path, edit: &Edit) {
        if let Some(notes) = self.files.get_mut(path) {
            edit.carry(notes);
        }
    }

    /// Keeps the notes of files that have another path now.
    pub fn moved(&mut self, place: impl Fn(&PathBuf) -> PathBuf, cx: &mut Context<Self>) {
        let files = std::mem::take(&mut self.files).into_iter();
        self.files = files.map(|(path, notes)| (place(&path), notes)).collect();
        self.list_rows(cx);
    }

    pub fn gone(&mut self, gone: impl Fn(&Path) -> bool, cx: &mut Context<Self>) {
        self.files.retain(|path, _| !gone(path));
        self.list_rows(cx);
    }

    fn list_rows(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        for (path, notes) in &self.files {
            self.rows.push((path.clone(), None));
            self.rows
                .extend((0..notes.len()).map(|i| (path.clone(), Some(i))));
        }
        self.list.reset(self.rows.len());
        cx.notify();
    }

    fn render_row(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some((path, note)) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let Some(note) = note.and_then(|i| self.of(path).get(i)) else {
            let name = path.strip_prefix(&self.root).unwrap_or(path);
            return div()
                .px_3()
                .pt_2()
                .pb_1()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.display().to_string())
                .into_any_element();
        };
        let color = match note.severity.as_str() {
            "error" | "read-error" => theme.danger,
            "warning" => theme.warning,
            _ => theme.muted_foreground,
        };
        let place = note.location.as_ref().and_then(|at| at.offset).unwrap_or(0);
        let open = path.clone();
        h_flex()
            .id(ix)
            .role(Role::Button)
            .aria_label(format!("{}: {}", note.severity, note.message))
            .test_support()
            .w_full()
            .items_start()
            .gap_3()
            .pl_5()
            .pr_3()
            .py_1()
            .cursor_pointer()
            .hover(|s| s.bg(theme.list_hover))
            .child(
                div()
                    .flex_none()
                    .w(px(92.))
                    .text_xs()
                    .text_color(color)
                    .child(note.severity.replace('-', " ").to_uppercase()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .child(note.message.clone()),
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(OpenProblem(open.clone(), Place::Offset(place)))
            }))
            .into_any_element()
    }
}

impl Render for Problems {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel = div().size_full().bg(theme.background);
        if self.rows.is_empty() {
            return panel
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("No compiler notes. Compile a form or a file to check it.");
        }
        let this = cx.entity();
        panel.child(
            list(self.list.clone(), move |ix, _, cx| {
                this.update(cx, |this, cx| this.render_row(ix, cx))
            })
            .size_full(),
        )
    }
}

fn merge(old: Vec<Note>, form: Option<RangeInclusive<i64>>, new: Vec<Note>) -> Vec<Note> {
    let elsewhere = |note: &Note| {
        let at = note.location.as_ref().and_then(|l| l.offset);
        form.as_ref()
            .is_some_and(|form| !at.is_some_and(|at| form.contains(&at)))
    };
    let mut notes: Vec<Note> = old.into_iter().filter(elsewhere).chain(new).collect();
    notes.sort_by_key(|n| rank(&n.severity));
    notes
}

/// The code a note about the form at `start` marks: the name it is about, or the form's first line.
pub fn marked(text: &str, reading: &Reading, start: usize, message: &str) -> Range<usize> {
    let mut tokens = reading.tokens.iter().filter(|t| t.range.end > start);
    let Some(first) = tokens.next() else {
        return start..start;
    };
    if let (Kind::Paren(_), Some(name)) = (first.kind, subject(message)) {
        let named = tokens.take_while(|t| t.kind != first.kind).find(|t| {
            let code = !matches!(t.kind, Kind::Comment | Kind::String | Kind::Char);
            code && bare(&text[t.range.clone()]) == name
        });
        if let Some(token) = named {
            return token.range.clone();
        }
    }
    let line = text[first.range.end..].find('\n');
    start..line.map_or(text.len(), |n| first.range.end + n)
}

/// The name a message is about, such as X in "undefined variable: PKG::X".
fn subject(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    let after = |text: &str, lead: &str| text.find(lead).map(|i| i + lead.len());
    let at = [
        "undefined variable: ",
        "undefined function: ",
        "undefined type: ",
        "unknown type specifier: ",
    ]
    .iter()
    .find_map(|lead| after(&lower, lead))
    .or_else(|| after(message, "The variable "))
    .or_else(|| after(message, "The function "))?;
    let word = message[at..].split_whitespace().next()?;
    Some(bare(word.trim_end_matches(['.', ','])))
}

/// A name without its package and quote, in lower case.
fn bare(name: &str) -> String {
    let name = name.trim_start_matches("#'");
    let short = name.rsplit(':').next().filter(|s| !s.is_empty());
    short.unwrap_or(name).to_lowercase()
}

/// What changed between two versions of a text, in characters.
pub struct Edit {
    start: usize,
    old: Vec<char>,
    new: Vec<char>,
}

impl Edit {
    pub fn between(old: &str, new: &str) -> Self {
        let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        let same = |(a, b): &(&char, &char)| a == b;
        let start = old.iter().zip(&new).take_while(same).count();
        let (before, old, new) = (&old[..start], &old[start..], &new[start..]);
        let end = old.iter().rev().zip(new.iter().rev());
        let end = end.take_while(same).count();
        let mut edit = Self {
            start,
            old: old[..old.len() - end].into(),
            new: new[..new.len() - end].into(),
        };
        edit.align(before);
        edit
    }

    /// Adding or removing a form next to another one can look like a change that starts after
    /// their common "(". The same change seen from the start of its line moves whole forms.
    fn align(&mut self, before: &[char]) {
        let moved = match (self.old.is_empty(), self.new.is_empty()) {
            (true, false) => &mut self.new,
            (false, true) => &mut self.old,
            _ => return,
        };
        let line = before.iter().rev().take_while(|c| **c != '\n').count();
        let mut slid = moved.clone();
        for c in before.iter().rev().take(line) {
            if slid.last() != Some(c) {
                return;
            }
            slid.rotate_right(1);
        }
        *moved = slid;
        self.start -= line;
    }

    /// Where the character at `offset` went.
    pub fn follow(&self, offset: i64) -> i64 {
        let at = offset.max(0) as usize;
        let place = if at >= self.start + self.old.len() {
            at - self.old.len() + self.new.len()
        } else if at < self.start {
            at
        } else {
            self.start + self.inside(at - self.start)
        };
        place as i64
    }

    /// Reindenting changes only blanks, so code there is found by counting the rest.
    fn inside(&self, at: usize) -> usize {
        let code = |c: &&char| !c.is_whitespace();
        if !self
            .old
            .iter()
            .filter(code)
            .eq(self.new.iter().filter(code))
        {
            return at.min(self.new.len());
        }
        let before = self.old[..at].iter().filter(code).count();
        let mut places = self.new.iter().enumerate().filter(|(_, c)| code(c));
        places.nth(before).map_or(self.new.len(), |(i, _)| i)
    }

    pub fn carry(&self, notes: &mut [Note]) {
        for note in notes {
            if let Some(at) = note.location.as_mut().and_then(|l| l.offset.as_mut()) {
                *at = self.follow(*at);
            }
            for fix in &mut note.fixes {
                fix.offset = self.follow(fix.offset);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, marked, merge, subject};
    use crate::lisp::{Dialect, read};
    use zparen_core::ops::{Note, SourceLocation};

    fn note(severity: &str, offset: i64) -> Note {
        Note {
            message: format!("{severity} at {offset}"),
            severity: severity.into(),
            location: Some(SourceLocation {
                file: None,
                buffer: None,
                offset: Some(offset),
                snippet: None,
            }),
            fixes: Vec::new(),
        }
    }

    fn messages(notes: Vec<Note>) -> Vec<String> {
        notes.into_iter().map(|n| n.message).collect()
    }

    #[test]
    fn a_compiled_form_replaces_only_its_own_notes() {
        let old = vec![note("warning", 5), note("note", 30)];
        let merged = merge(old.clone(), Some(0..=20), vec![note("error", 8)]);
        assert_eq!(messages(merged), ["error at 8", "note at 30"]);
        assert!(merge(old, None, Vec::new()).is_empty());
    }

    #[test]
    fn the_worst_notes_come_first() {
        let new = vec![
            note("style-warning", 1),
            note("redefinition", 2),
            note("read-error", 3),
            note("warning", 4),
        ];
        assert_eq!(
            messages(merge(Vec::new(), None, new)),
            [
                "read-error at 3",
                "warning at 4",
                "style-warning at 1",
                "redefinition at 2"
            ]
        );
    }

    #[test]
    fn finds_the_name_a_message_is_about() {
        let name = |message| subject(message);
        assert_eq!(
            name("undefined variable: COMMON-LISP-USER::MISSING-ARG").as_deref(),
            Some("missing-arg")
        );
        assert_eq!(
            name("The variable X is defined but never used.").as_deref(),
            Some("x")
        );
        assert_eq!(name("Lisp error during constant folding"), None);
    }

    #[test]
    fn marks_the_name_or_the_forms_first_line() {
        let text = "(defun f ()\n  \"thing\" ; thing\n  (g app::thing))\n(thing)";
        let mark = |start: &str, message| {
            let at = text.find(start).unwrap();
            let range = marked(text, &read(Dialect::CommonLisp, text), at, message);
            (range.start, &text[range])
        };
        let named = text.find("app::thing").unwrap();
        assert_eq!(
            mark("(defun", "undefined variable: APP::THING"),
            (named, "app::thing")
        );
        assert_eq!(mark("(defun", "undefined variable: OTHER").1, "(defun f ()");
        assert_eq!(mark("(g", "deleting unreachable code").1, "(g app::thing))");
    }

    /// The code from where the character at the start of `mark` in `old` went.
    fn followed<'a>(old: &str, new: &'a str, mark: &str) -> &'a str {
        let at = old[..old.find(mark).unwrap()].chars().count();
        let to = Edit::between(old, new).follow(at as i64) as usize;
        let byte = new.char_indices().nth(to).map_or(new.len(), |(i, _)| i);
        &new[byte..]
    }

    #[test]
    fn notes_stay_at_their_code() {
        let old = "(λ a)\n(foo b)\n(bar c)";
        assert_eq!(
            followed(old, "(λ a)\n\n;x\n(foo b)\n(bar c)", "(foo"),
            "(foo b)\n(bar c)"
        );
        assert_eq!(
            followed(old, "(λ a)\n(foo bbb)\n(bar c)", "(foo"),
            "(foo bbb)\n(bar c)"
        );
        assert_eq!(followed(old, "(λ a)\n(bar c)", "(bar"), "(bar c)");
        assert_eq!(followed(old, "", "(bar"), "");
        let pasted = "(λ a)\n(new)\n(foo b)\n(bar c)";
        assert_eq!(followed(old, pasted, "(foo"), "(foo b)\n(bar c)");
        let messy = "(let ((a 1))\n(foo a)\n(bar a))";
        let tidy = "(let ((a 1))\n  (foo a)\n  (bar a))";
        assert_eq!(followed(messy, tidy, "(foo"), "(foo a)\n  (bar a))");
        assert_eq!(followed(messy, tidy, "(bar"), "(bar a))");
    }
}
