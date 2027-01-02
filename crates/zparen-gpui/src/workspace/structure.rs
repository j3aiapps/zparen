//! Structural editing in the open file.

use super::*;
use crate::comment;
use crate::structural::{self, Command, Outcome, Structure};

/// Selections that Expand Selection replaced, so Shrink Selection can go back.
#[derive(Default)]
pub(super) struct Expansions(Vec<(Range<usize>, Range<usize>)>);

impl Expansions {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    fn grew(&mut self, before: Range<usize>, after: Range<usize>) {
        if self.0.last().is_some_and(|(_, last)| *last != before) {
            self.0.clear();
        }
        self.0.push((before, after));
    }

    /// What was selected before `now`, while `now` is what Expand Selection made.
    fn before(&mut self, now: &Range<usize>) -> Option<Range<usize>> {
        let (before, _) = self.0.pop_if(|(_, after)| after == now)?;
        Some(before)
    }
}

impl Workspace {
    /// Makes the selected lines comments, or code again.
    pub(super) fn toggle_comment(
        &mut self,
        _: &ToggleComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.tabs.get(self.active);
        let Some(tab) = tab.filter(|tab| tab.dialect.is_some()) else {
            return;
        };
        let editor = tab.editor.clone();
        if self.locked(cx) {
            return;
        }
        let state = editor.read(cx);
        let selections = state.selections().into_iter().map(|(range, _)| range);
        let spans = comment::toggle(&state.value(), &selections.collect::<Vec<_>>());
        edits::change(&editor, &spans, window, cx);
        self.follow_editor(&editor, By::Command, window, cx);
    }

    pub(super) fn structure(
        &mut self,
        Structure(command): &Structure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(dialect) = tab.dialect else { return };
        let editor = tab.editor.clone();
        let state = editor.read(cx);
        let (source, selected) = (state.value().to_string(), state.selected_range());
        let text = Text::new(&source);
        let at = text.position_of(state.cursor());
        match command {
            Command::ExpandSelection => {
                let range = text.position_of(selected.start)..text.position_of(selected.end);
                let Some(range) = structural::expand(dialect, &text.chars, range) else {
                    return;
                };
                let range = text.byte_of(range.start)..text.byte_of(range.end);
                tab.expansions.grew(selected, range.clone());
                select(&editor, range, cx);
            }
            Command::ShrinkSelection => {
                if let Some(range) = tab.expansions.before(&selected) {
                    select(&editor, range, cx);
                }
            }
            _ => {
                let specs = cx.default_global::<Specs>();
                match structural::run(dialect, &text.chars, at, *command, specs) {
                    None => {}
                    Some(Outcome::Move(at)) => {
                        let at = text.byte_of(at);
                        select(&editor, at..at, cx);
                    }
                    Some(Outcome::Edit(chars, at)) => {
                        if self.locked(cx) {
                            return;
                        }
                        let text = Text { chars };
                        let new: String = text.chars.iter().collect();
                        edits::put(&editor, &new, text.byte_of(at), window, cx);
                        self.follow_editor(&editor, By::Command, window, cx);
                    }
                }
            }
        }
    }
}

fn select(editor: &Entity<EditorState>, range: Range<usize>, cx: &mut App) {
    editor.update(cx, |editor, cx| editor.set_selected_range(range, cx));
}

#[cfg(test)]
mod tests {
    use super::Expansions;

    #[test]
    fn shrinking_goes_back_only_from_what_expanding_selected() {
        let mut expansions = Expansions::default();
        expansions.grew(5..5, 4..6);
        expansions.grew(4..6, 3..7);
        assert_eq!(expansions.before(&(1..1)), None);
        assert_eq!(expansions.before(&(3..7)), Some(4..6));
        assert_eq!(expansions.before(&(4..6)), Some(5..5));
        assert_eq!(expansions.before(&(5..5)), None);
        // Another place starts again.
        expansions.grew(5..5, 4..6);
        expansions.grew(9..9, 8..10);
        assert_eq!(expansions.before(&(8..10)), Some(9..9));
        assert_eq!(expansions.before(&(4..6)), None);
    }
}
