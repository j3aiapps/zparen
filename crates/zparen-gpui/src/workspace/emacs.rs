//! Emacs key sequences in the open file.

use super::*;
use crate::emacs::{Sequence, Step};
use std::time::Duration;

const SHOWN: Duration = Duration::from_millis(1500);

/// The sequence under way, and what the status bar says about it.
#[derive(Default)]
pub(super) struct Chord {
    sequence: Sequence,
    pub(super) shown: SharedString,
    /// Takes the reason why a sequence failed away.
    fading: Option<Task<()>>,
}

impl Workspace {
    /// Takes a key of a sequence, before Vim and the key bindings do.
    pub(super) fn emacs_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = self.tabs.get(self.active);
        let editor = tab.map(|tab| tab.editor.read(cx)).filter(|editor| {
            settings::get(cx).emacs
                && editor.focus_handle(cx).is_focused(window)
                && !editor.is_composing()
        });
        let Some(editor) = editor else {
            self.end_chord(cx);
            return false;
        };
        let stroke = &event.keystroke;
        // On Linux these copy and cut, so they start a sequence only when nothing is selected.
        let copies = !cfg!(target_os = "macos")
            && self.chord.sequence.is_empty()
            && stroke.modifiers == Modifiers::control()
            && matches!(stroke.key.as_str(), "c" | "x")
            && !editor.selected_range().is_empty();
        if copies {
            return false;
        }
        let plugins = self.plugins.read(cx).sequences();
        let step = self.chord.sequence.feed(stroke, &plugins);
        if matches!(step, Step::Pass) {
            self.end_chord(cx);
            return false;
        }
        self.chord.fading = None;
        self.chord.shown = match step {
            Step::Pending(keys) => keys.into(),
            Step::Fails(reason) => {
                self.chord.fading = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SHOWN).await;
                    this.update(cx, |this, cx| this.end_chord(cx)).ok();
                }));
                reason.into()
            }
            Step::Run(action) => {
                window.dispatch_action(action, cx);
                SharedString::default()
            }
            Step::Cancel | Step::Pass => SharedString::default(),
        };
        cx.notify();
        true
    }

    fn end_chord(&mut self, cx: &mut Context<Self>) {
        self.chord.sequence.clear();
        if !self.chord.shown.is_empty() {
            self.chord.shown = SharedString::default();
            cx.notify();
        }
    }

    pub(super) fn interrupt(
        &mut self,
        action: &Interrupt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shown_repl()
            .clone()
            .update(cx, |repl, cx| repl.interrupt(action, window, cx));
    }
}
