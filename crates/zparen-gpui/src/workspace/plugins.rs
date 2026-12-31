//! Runs the plugins' commands and save hooks, and carries out what they ask for.

use super::*;
use crate::plugins::{self, Answer, Effect, PluginEvent};
use crate::vim_keys::is_window_key;

impl Workspace {
    pub(super) fn plugin_event(&mut self, event: &PluginEvent, cx: &mut Context<Self>) {
        let PluginEvent::Failed(message) = event;
        self.fail(message.clone(), cx);
    }

    pub(super) fn reload_plugins(
        &mut self,
        _: &ReloadPlugins,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugins.read(cx).running() {
            self.plugins.update(cx, |plugins, cx| plugins.reload(cx));
        }
    }

    /// Takes the key of a plugin's command. The app's own keys come first.
    pub(super) fn plugin_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let stroke = &event.keystroke;
        let Some(id) = self.plugins.read(cx).command_at(stroke) else {
            return false;
        };
        if is_window_key(stroke, &[], cx) {
            return false;
        }
        window.dispatch_action(Box::new(RunPlugin(id)), cx);
        true
    }

    pub(super) fn run_plugin(
        &mut self,
        RunPlugin(id): &RunPlugin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.plugins.read(cx).running() {
            self.message = "Plugins run in Lisp, which is not ready".into();
            return cx.notify();
        }
        self.message = SharedString::default();
        let tab = self.tabs.get(self.active);
        let editor = tab.map(|tab| tab.editor.clone());
        let text = tab.map(|tab| tab.edits.text().to_string());
        let text = text.unwrap_or_default();
        let (selection, cursor) = editor.as_ref().map_or((0..0, 0), |editor| {
            let editor = editor.read(cx);
            (editor.selected_range(), editor.cursor())
        });
        let package = {
            let reading = lisp::read(Dialect::CommonLisp, &text);
            lisp::package_at(&text, &reading, cursor)
        };
        let op = Op::RunPluginCommand {
            id: id.clone(),
            file: tab.map(|tab| tab.path.display().to_string()),
            cursor: lisp::char_offset(&text, cursor),
            selection_from: lisp::char_offset(&text, selection.start),
            selection_to: lisp::char_offset(&text, selection.end),
            text: text.clone(),
            package,
        };
        let answer = self.plugins.read(cx).run(op, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(answer) => {
                    if let Some(editor) = editor {
                        this.plugin_edits(&editor, &text, &answer, window, cx);
                    }
                    this.plugin_effects(answer, window, cx);
                }
                Err(message) => this.fail(message, cx),
            })
        })
        .detach_and_log_err(cx);
    }

    /// Makes a command's edits, which are for `text`.
    fn plugin_edits(
        &mut self,
        editor: &Entity<EditorState>,
        text: &str,
        answer: &Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.tabs.iter().find(|tab| tab.editor == *editor);
        let Some(tab) = tab.filter(|_| answer.effects.iter().any(Effect::edits)) else {
            return;
        };
        let name = tab.name();
        if self.read_only(&tab.path) {
            self.message = format!("{name} is outside the project, so it is read-only").into();
            return cx.notify();
        }
        if tab.edits.text() != text {
            self.message =
                format!("{name} changed while the command ran, so its edits are not made").into();
            return cx.notify();
        }
        let selection = editor.read(cx).selected_range();
        let (new, selection) = plugins::edited(text, selection, &answer.effects);
        let inserts = |effect: &Effect| matches!(effect, Effect::Insert { .. });
        if answer.effects.iter().any(inserts) {
            edits::put(editor, &new, selection.end, window, cx);
        } else {
            edits::set_text(editor, &new, window, cx);
        }
        self.follow_editor(editor, By::Command, window, cx);
    }

    /// Tells of the errors, and does what is not an edit.
    fn plugin_effects(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        for effect in answer.effects {
            match effect {
                Effect::Open { path, line } => {
                    let path = PathBuf::from(path);
                    let path = match &self.project {
                        Some(root) => root.join(path),
                        None => path,
                    };
                    self.remember_place(cx);
                    match line {
                        Some(line) => self.go_to(path, Place::Line(line, 0), window, cx),
                        None => self.open_file(path, window, cx),
                    }
                }
                Effect::Message { text } => self.message = text.into(),
                Effect::Print { mut text } => {
                    if !text.ends_with('\n') {
                        text.push('\n');
                    }
                    self.repl
                        .update(cx, |repl, cx| repl.say(EntryKind::Output, text, cx));
                }
                Effect::Replace { .. } | Effect::Insert { .. } => {}
            }
        }
        for error in answer.errors.into_iter().rev() {
            self.fail(error, cx);
        }
        cx.notify();
    }

    /// Gives a file's text to the hooks that run before it is saved. `then` gets the text to write.
    pub(super) fn before_save(
        &mut self,
        path: &Path,
        text: String,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, &mut Context<Self>) + 'static,
    ) {
        if !self.plugins.read(cx).has_hook("before-save") {
            return then(self, text, cx);
        }
        let args = vec![path.display().to_string(), text.clone()];
        let answer = self.plugins.read(cx).run_hook("before-save", args, cx);
        let (window, path) = (self.window, path.to_path_buf());
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    let text = match answer {
                        Ok(answer) => this.edit_before_save(&path, text, answer, window, cx),
                        // The file is saved in any case.
                        Err(message) => {
                            this.fail(message, cx);
                            text
                        }
                    };
                    then(this, text, cx);
                })
            })?
        })
        .detach_and_log_err(cx);
    }

    fn edit_before_save(
        &mut self,
        path: &Path,
        text: String,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let (new, _) = plugins::edited(&text, 0..0, &answer.effects);
        // What the user typed in the meantime stays, as an edit that is not saved.
        let tab = self.tabs.iter().find(|tab| tab.path == path);
        let tab = tab.filter(|tab| new != text && tab.edits.text() == text);
        if let Some(editor) = tab.map(|tab| tab.editor.clone()) {
            edits::set_text(&editor, &new, window, cx);
            self.follow_editor(&editor, By::Command, window, cx);
        }
        self.plugin_effects(answer, window, cx);
        new
    }

    /// Tells the hooks that a file is saved.
    pub(super) fn after_save(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.plugins.read(cx).has_hook("after-save") {
            return;
        }
        let args = vec![path.display().to_string()];
        let answer = self.plugins.read(cx).run_hook("after-save", args, cx);
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| match answer {
                    Ok(answer) => this.plugin_effects(answer, window, cx),
                    Err(message) => this.fail(message, cx),
                })
            })?
        })
        .detach_and_log_err(cx);
    }
}
