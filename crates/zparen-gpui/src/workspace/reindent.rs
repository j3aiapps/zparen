//! Indenting Lisp code as it is typed, and on request.

use super::*;

impl Workspace {
    /// Enter in Lisp code: the new line starts where its code belongs.
    pub(super) fn enter(&mut self, key: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.get(self.active);
        let Some(tab) = tab.filter(|t| !self.read_only(&t.path)) else {
            return;
        };
        let Some(dialect) = tab.dialect else { return };
        let editor = tab.editor.read(cx);
        if key.secondary
            || !editor.focus_handle(cx).is_focused(window)
            || editor.completion_menu_state().open
            || editor.selections().len() > 1
        {
            return;
        }
        let text = editor.value().to_string();
        let selected = editor.selected_range();
        cx.stop_propagation();
        let blanks = |c: char| c == ' ' || c == '\t';
        // Blanks after the cursor go, and so does the indentation of a line with nothing else.
        let after = &text[selected.end..];
        let to = selected.end + (after.len() - after.trim_start_matches(blanks).len());
        let kept = text[..selected.start].trim_end_matches(blanks).len();
        let from = if kept == 0 || text[..kept].ends_with('\n') {
            kept
        } else {
            selected.start
        };
        let broken = Text::new(&format!("{}{}", &text[..from], &text[to..]));
        let at = broken.position_of(from);
        let specs = cx.default_global::<Specs>();
        let column = indent::new_line_column(dialect, &broken.chars, at, specs);
        let line = format!("\n{}", " ".repeat(column));
        self.tabs[self.active].editor.update(cx, |editor, cx| {
            editor.set_selected_range(from..to, cx);
            editor.replace(line, window, cx);
        });
    }

    /// Reindents the selected lines, or the top-level form at the cursor.
    pub(super) fn reindent(&mut self, _: &Reindent, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked(cx) {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(dialect) = tab.dialect else { return };
        let editor = tab.editor.read(cx);
        let (source, selected, cursor) = (
            editor.value().to_string(),
            editor.selected_range(),
            editor.cursor(),
        );
        let range = if selected.is_empty() {
            let forms = lisp::read(dialect, &source).forms;
            let form = forms
                .into_iter()
                .find(|f| f.start <= cursor && cursor <= f.end);
            let Some(form) = form else { return };
            form
        } else {
            selected
        };
        let text = Text::new(&source);
        let lines = text.position_of(range.start)..text.position_of(range.end);
        let specs = cx.default_global::<Specs>();
        let (lines, new) = indent::reindent(dialect, &text.chars, lines, specs);
        let old = text.byte_of(lines.start)..text.byte_of(lines.end);
        if source[old.clone()] == new {
            return;
        }
        let cursor = old.start + follow_cursor(&source[old.clone()], &new, cursor - old.start);
        self.tabs[self.active].editor.update(cx, |editor, cx| {
            editor.set_selected_range(old, cx);
            editor.replace(new, window, cx);
            editor.set_selected_range(cursor..cursor, cx);
        });
        let editor = self.tabs[self.active].editor.clone();
        self.follow_editor(&editor, By::Command, window, cx);
    }
}

/// Where a cursor at `at` in `old` goes in `new`, the same lines with other indentation.
fn follow_cursor(old: &str, new: &str, at: usize) -> usize {
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let row = old[..at].matches('\n').count();
    let start = |text: &str| {
        text.split_inclusive('\n')
            .take(row)
            .map(str::len)
            .sum::<usize>()
    };
    let (old_start, new_start) = (start(old), start(new));
    let line = |text: &str, start: usize| text[start..].split('\n').next().map_or(0, indent);
    let into = (at - old_start).saturating_sub(line(old, old_start));
    let end = new[new_start..].find('\n').unwrap_or(new.len() - new_start);
    new_start + (line(new, new_start) + into).min(end)
}

#[cfg(test)]
mod tests {
    use super::follow_cursor;

    #[test]
    fn the_cursor_stays_on_its_character_when_lines_are_reindented() {
        let (old, new) = ("(progn\n(a)\n      (b))", "(progn\n  (a)\n  (b))");
        let after = |at| &new[follow_cursor(old, new, at)..];
        assert_eq!(after(old.find("a)").unwrap()), "a)\n  (b))");
        assert_eq!(after(old.find("(b").unwrap()), "(b))");
        assert_eq!(after(old.find("   (b").unwrap()), "(b))");
        assert_eq!(after(0), new);
        assert_eq!(after(old.len()), "");
    }
}
