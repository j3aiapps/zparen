//! The assistant and the project: what the editor, the REPL, the debugger and the problems ask it,
//! and what its answers put in the files and in Lisp.

use super::right::Side;
use super::*;
use crate::chat::ChatEvent;
use crate::repl_menu::What;
use crate::summary::from_root;
use zparen_core::assistant::EditorContext;

/// The most of a form that goes with a question.
const FORM: usize = 4000;

const EXPLAIN: &str =
    "Explain what this code does, step by step, and point out anything surprising in it.";
const EXPLAIN_REPL: &str = "Explain this REPL text step by step: what the code does, and what its \
                            output, result or error means.";
const REVIEW: &str = "Look for bugs, wrong results, unhandled cases and code that is hard to follow. \
                      Name each problem in a sentence, then fix it in the file. If nothing needs a \
                      fix, say so.";

fn cut(text: &str) -> String {
    text.chars().take(FORM).collect()
}

/// Where code goes in `text` with the cursor at `cursor`: after a line that has something, or in
/// place on an empty one. Returns the text and the cursor after the code.
fn inserted(text: &str, cursor: usize, code: &str) -> (String, usize) {
    let start = text[..cursor].rfind('\n').map_or(0, |at| at + 1);
    let end = text[cursor..]
        .find('\n')
        .map_or(text.len(), |at| cursor + at);
    let (at, code) = match text[start..end].trim().is_empty() {
        true => (cursor, format!("{code}\n")),
        false => (end, format!("\n{code}\n")),
    };
    let new = format!("{}{code}{}", &text[..at], &text[at..]);
    (new, at + code.len())
}

/// The lines of a selection, as they are numbered beside the text.
fn lines(text: &str, range: &Range<usize>) -> String {
    let line = |at: usize| {
        text.as_bytes()[..at]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1
    };
    let (first, last) = (
        line(range.start),
        line(range.end.saturating_sub(1).max(range.start)),
    );
    if first == last {
        first.to_string()
    } else {
        format!("{first}–{last}")
    }
}

impl Workspace {
    pub(super) fn chat_event(
        &mut self,
        event: &ChatEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ChatEvent::Closed => self.right.shown = None,
            ChatEvent::BackToLesson => self.back_to_lesson(cx),
            ChatEvent::Settings => {
                self.close_overlay(window, cx);
                settings_window::open_assistant(cx);
            }
            ChatEvent::Ask(text, with_form) => {
                let context = with_form.then(|| self.code_context(cx)).flatten();
                self.chat
                    .update(cx, |chat, cx| chat.ask(text.clone(), context, cx));
            }
            ChatEvent::Insert(code) => self.insert_code(code, window, cx),
            ChatEvent::Evaluate(code) => {
                self.show_repl(None, cx);
                self.repl
                    .update(cx, |repl, cx| repl.evaluate_then(code.clone(), cx, |_| {}));
            }
        }
        cx.notify();
    }

    pub(super) fn show_assistant(&mut self, cx: &mut Context<Self>) {
        self.right.show(Side::Assistant);
        self.chat.update(cx, |chat, cx| chat.opened(cx));
        cx.notify();
    }

    pub(super) fn toggle_assistant(
        &mut self,
        _: &ToggleAssistant,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.right.shown == Some(Side::Assistant) {
            self.right.shown = None;
            cx.notify();
        } else if self.project.is_some() {
            self.show_assistant(cx);
        }
    }

    /// The file, its package, and the selection or the form at the cursor.
    fn code_context(&self, cx: &App) -> Option<EditorContext> {
        let tab = self.tabs.get(self.active)?;
        let state = tab.editor.read(cx);
        let (text, selected) = (state.value().to_string(), state.selected_range());
        let reading = tab.dialect.map(|dialect| lisp::read(dialect, &text));
        let form = match &reading {
            _ if !selected.is_empty() => Some(selected.clone()),
            Some(reading) => reading.form_at(state.cursor()),
            None => None,
        };
        let package = reading.map(|r| lisp::package_at(&text, &r, state.cursor()));
        Some(EditorContext {
            file: Some(tab.path.display().to_string()),
            package,
            form: form.and_then(|form| text.get(form)).map(cut),
            form_label: (!selected.is_empty()).then(|| "The selection".into()),
        })
    }

    /// What the chat calls the code that a question is about.
    fn code_label(&self, cx: &App) -> Option<String> {
        let tab = self.tabs.get(self.active)?;
        let state = tab.editor.read(cx);
        let (text, selected) = (state.value(), state.selected_range());
        let name = tab.name();
        Some(if selected.is_empty() {
            let cursor = state.cursor();
            format!("the form at {name}:{}", lines(&text, &(cursor..cursor)))
        } else {
            format!("the selection in {name}:{}", lines(&text, &selected))
        })
    }

    /// Asks now, or keeps the code for the user's next question while an answer is coming.
    fn ask_now(
        &mut self,
        question: &str,
        context: EditorContext,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chat.read(cx).busy() {
            return self.ask_about(context, label, window, cx);
        }
        self.show_assistant(cx);
        self.chat
            .update(cx, |chat, cx| chat.ask(question.into(), Some(context), cx));
    }

    fn ask_about(
        &mut self,
        context: EditorContext,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_assistant(cx);
        self.chat
            .update(cx, |chat, cx| chat.ask_about(context, label, cx));
        // A menu gives the focus back to what had it.
        cx.defer_in(window, |this, window, cx| this.focus_chat(window, cx));
    }

    pub(super) fn explain_code(
        &mut self,
        _: &ExplainCode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((context, label)) = self.code_context(cx).zip(self.code_label(cx)) {
            self.ask_now(EXPLAIN, context, label, window, cx);
        }
    }

    pub(super) fn ask_about_code(
        &mut self,
        _: &AskAboutCode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((context, label)) = self.code_context(cx).zip(self.code_label(cx)) {
            self.ask_about(context, label, window, cx);
        }
    }

    pub(super) fn review_code(
        &mut self,
        _: &ReviewCode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked(cx) {
            return;
        }
        let Some((context, label)) = self.code_context(cx).zip(self.code_label(cx)) else {
            return;
        };
        if self.chat.read(cx).busy() {
            return self.ask_about(context, label, window, cx);
        }
        self.ask_to_fix(format!("Review {label}. {REVIEW}"), context, cx);
    }

    /// Asks for a change to the file that shows. The assistant works on the file on disk, so the
    /// user's edits are saved first.
    fn ask_to_fix(&mut self, question: String, context: EditorContext, cx: &mut Context<Self>) {
        if self.chat.read(cx).busy() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let ask = move |this: &mut Self, cx: &mut Context<Self>| {
            this.show_assistant(cx);
            this.chat
                .update(cx, |chat, cx| chat.ask(question, Some(context), cx));
        };
        if tab.changed {
            self.save_tab(tab.path.clone(), cx, ask);
        } else {
            ask(self, cx);
        }
    }

    /// Asks for the cause of a compiler's note, and a fix in the file.
    pub(super) fn fix_note(&mut self, note: &Note, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let text = tab.editor.read(cx).value().to_string();
        let Some(dialect) = tab.dialect else {
            return;
        };
        let at = lisp::byte_offset(
            &text,
            note.location.as_ref().and_then(|l| l.offset).unwrap_or(0),
        );
        let reading = lisp::read(dialect, &text);
        let form = reading.form_at(at).and_then(|form| text.get(form));
        let path = tab.path.display().to_string();
        let source = match dialect {
            Dialect::CommonLisp => self.repl.read(cx).runtime().name(),
            Dialect::Racket => "Racket",
            _ => "Chez Scheme",
        };
        let question = format!(
            "{source} reports this {} in {} at line {}:\n\n{}\n\nFind the cause, say it in a sentence \
             or two, and fix it in the file.",
            note.severity.replace('-', " "),
            from_root(&path, self.project.as_deref()),
            lines(&text, &(at..at)),
            note.message
        );
        let context = EditorContext {
            package: Some(lisp::package_at(&text, &reading, at)),
            form: form.map(cut),
            file: Some(path),
            form_label: None,
        };
        self.ask_to_fix(question, context, cx);
    }

    /// Asks about text of the REPL: at once, or with the user's own question.
    pub(super) fn ask_about_repl(
        &mut self,
        what: What,
        text: &str,
        package: String,
        now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (kind, name) = match what {
            What::Selection => ("Selected REPL text", "the selection"),
            What::Input => ("An earlier REPL input", "an earlier input"),
            What::Result(_) => ("A REPL result", "a result"),
            What::Prompt => ("The REPL input being typed", "the input"),
        };
        let context = EditorContext {
            file: None,
            package: Some(package),
            form: Some(cut(text)),
            form_label: Some(kind.into()),
        };
        let label = format!("{name} in the REPL");
        if now {
            self.ask_now(EXPLAIN_REPL, context, label, window, cx);
        } else {
            self.ask_about(context, label, window, cx);
        }
    }

    /// Asks what an error means.
    pub(super) fn explain_error(&mut self, question: String, cx: &mut Context<Self>) {
        if !self.chat.read(cx).busy() {
            self.show_assistant(cx);
            self.chat
                .update(cx, |chat, cx| chat.ask(question, None, cx));
        }
    }

    fn insert_code(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            self.message = "Open a file first".into();
            return cx.notify();
        };
        let editor = tab.editor.clone();
        if self.locked(cx) {
            return;
        }
        let state = editor.read(cx);
        let (text, cursor) = inserted(&state.value(), state.cursor(), code);
        edits::put(&editor, &text, cursor, window, cx);
        self.follow_editor(&editor, By::Command, window, cx);
        self.focus_active(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{cut, inserted, lines};

    #[test]
    fn code_goes_after_the_cursors_line() {
        assert_eq!(
            inserted("(a b)\n(c)", 2, "(x)"),
            ("(a b)\n(x)\n\n(c)".into(), 10)
        );
        assert_eq!(
            inserted("(a)\n\n(c)", 4, "(x)"),
            ("(a)\n(x)\n\n(c)".into(), 8)
        );
        assert_eq!(inserted("", 0, "(x)"), ("(x)\n".into(), 4));
    }

    #[test]
    fn a_selection_has_the_lines_it_touches() {
        let text = "a\nbc\nd\n";
        assert_eq!(lines(text, &(0..1)), "1");
        assert_eq!(lines(text, &(0..5)), "1–2");
        assert_eq!(lines(text, &(3..3)), "2");
        assert_eq!(lines(text, &(0..0)), "1");
    }

    #[test]
    fn a_long_form_is_cut_between_characters() {
        assert_eq!(cut(&"λ".repeat(5000)).chars().count(), 4000);
    }
}
