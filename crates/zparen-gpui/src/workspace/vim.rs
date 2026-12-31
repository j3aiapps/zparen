//! Vim's keys in the open files, and the window's commands that they start.

use super::*;
use crate::vim::Effect;
use crate::vim::keys::App as AppCommand;
use crate::vim_keys::{Keys, Target, VimHost};

impl VimHost for Workspace {
    fn vim_keys(&mut self) -> &mut Keys {
        &mut self.vim
    }

    fn vim_target(&mut self, ix: usize) -> Option<Target<'_>> {
        let fixed = self.read_only(&self.tabs.get(ix)?.path);
        let tab = &mut self.tabs[ix];
        Some(Target {
            state: tab.editor.clone(),
            edits: &mut tab.edits,
            vim: &mut tab.vim,
            dialect: tab.dialect,
            fixed,
        })
    }

    fn vim_find(&self, editor: &Entity<EditorState>) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.editor == *editor)
    }

    fn vim_focused(&self, window: &Window, cx: &App) -> Option<usize> {
        let tab = self.tabs.get(self.active)?;
        let focused = tab.editor.focus_handle(cx).is_focused(window);
        focused.then_some(self.active)
    }

    fn vim_wrote(&mut self, ix: usize, by: By, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.tabs[ix].editor.clone();
        self.follow_editor(&editor, by, window, cx);
    }

    fn vim_undo(
        &mut self,
        ix: usize,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.undo_step(ix, redo, true, window, cx)
    }

    fn vim_effect(
        &mut self,
        ix: usize,
        effect: Effect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match effect {
            Effect::App(command) => self.vim_command(command, window, cx),
            Effect::Save => self.save(&Save, window, cx),
            Effect::SaveAndClose => {
                let (path, key) = (self.tabs[ix].path.clone(), self.tabs[ix].editor.entity_id());
                if self.read_only(&path) {
                    self.drop_tab(key, cx);
                } else {
                    self.save_and_compile(path, cx, move |this, cx| this.drop_tab(key, cx));
                }
                return false;
            }
            Effect::Close { discard: true } => {
                self.drop_tab(self.tabs[ix].editor.entity_id(), cx);
                return false;
            }
            Effect::Close { discard: false } => {
                self.close_active(&CloseTab, window, cx);
                return false;
            }
            _ => {}
        }
        true
    }

    fn first_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.emacs_keystroke(event, window, cx) {
            return true;
        }
        if self.plugin_keystroke(event, window, cx) {
            return true;
        }
        if event.keystroke.key == "escape" && self.doc_tip.take().is_some() {
            cx.notify();
            return true;
        }
        // Escape also leaves Vim's Insert mode, so it goes on.
        if event.keystroke.key == "escape"
            && let Some(ix) = self.vim_focused(window, cx)
        {
            self.clear_results(ix, cx);
        }
        false
    }

    fn vim_say(&mut self, message: String, _: &mut Context<Self>) {
        self.message = message.into();
    }
}

impl Workspace {
    fn vim_command(&mut self, command: AppCommand, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            AppCommand::Evaluate => self.evaluate_form(&EvaluateForm, window, cx),
            AppCommand::CompileForm => self.compile_form(&CompileForm, window, cx),
            AppCommand::CompileFile => self.compile_file(&CompileFile, window, cx),
            AppCommand::ExpandMacro => self.expand_macro(&ExpandMacro, window, cx),
            AppCommand::ExpandAllMacros => self.expand_all_macros(&ExpandAllMacros, window, cx),
            AppCommand::Documentation => self.show_documentation(cx),
            AppCommand::Manual => self.show_name_docs(&ShowDocs, window, cx),
            AppCommand::Changes => self.toggle_changes(&ToggleChanges, window, cx),
            AppCommand::Inspect => self.inspect_symbol(&InspectSymbol, window, cx),
            AppCommand::Definition => self.find_definition(&FindDefinition, window, cx),
            AppCommand::References => self.find_references(&FindReferences, window, cx),
            AppCommand::Rename => self.rename_symbol(&RenameSymbol, window, cx),
            AppCommand::Breakpoint => self.toggle_breakpoint(&ToggleBreakpoint, window, cx),
            AppCommand::Trace => self.toggle_trace(&ToggleTrace, window, cx),
            AppCommand::Profile => self.profile_form(&ProfileForm, window, cx),
            AppCommand::Disassemble => self.disassemble(&Disassemble, window, cx),
            AppCommand::Forward => self.go_forward(&GoForward, window, cx),
            AppCommand::Back => self.go_back(&GoBack, window, cx),
        }
    }
}
