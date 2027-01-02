//! The list of keys, by what they do. The keys themselves come from the key bindings.

use crate::emacs;
use crate::learn;
use crate::plugins::Command;
use crate::repl::{ClearRepl, Interrupt, SearchHistory};
use crate::structural::{self, Structure};
use crate::workspace::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const MAC: bool = cfg!(target_os = "macos");

/// What has the key.
enum Does {
    /// A command, with the keys bound to it.
    Run(Box<dyn Action>),
    /// A part of the window that takes this key itself.
    Key(&'static str),
    /// As `Key`, for keys that have no single name.
    Keys(&'static str),
    /// Only Vim has a key for it.
    Vim,
    /// A plugin's command, with its key and its Emacs sequence.
    Plugin(String, String),
}

/// What a command needs of the running Lisp.
#[derive(Clone, Copy, PartialEq)]
enum Needs {
    Nothing,
    CommonLisp,
    Sbcl,
    Disassembly,
}

/// What the running Lisp has.
#[derive(Clone, Copy)]
pub struct Has {
    pub common_lisp: bool,
    pub sbcl: bool,
    pub disassembles: bool,
}

impl Has {
    fn gives(self, needs: Needs) -> bool {
        match needs {
            Needs::Nothing => true,
            Needs::CommonLisp => self.common_lisp,
            Needs::Sbcl => self.sbcl,
            Needs::Disassembly => self.disassembles,
        }
    }
}

/// A line of the list.
pub struct Shortcut {
    label: String,
    group: &'static str,
    does: Does,
    vim: &'static str,
    note: String,
    /// Whether only Common Lisp has it.
    needs: Needs,
}

impl Shortcut {
    fn new(group: &'static str, label: &str, does: Does) -> Self {
        Self {
            label: label.into(),
            group,
            does,
            vim: "",
            note: String::new(),
            needs: Needs::Nothing,
        }
    }

    fn vim(mut self, keys: &'static str) -> Self {
        self.vim = keys;
        self
    }

    fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    fn common_lisp(self) -> Self {
        self.needs(Needs::CommonLisp)
    }

    fn sbcl(self) -> Self {
        self.needs(Needs::Sbcl)
    }

    fn needs(mut self, needs: Needs) -> Self {
        self.needs = needs;
        self
    }

    /// The command that the line runs, if it is one.
    pub fn command(&self) -> Option<Box<dyn Action>> {
        match &self.does {
            Does::Run(action) => Some(action.boxed_clone()),
            _ => None,
        }
    }

    fn key(&self, cx: &App) -> String {
        match &self.does {
            Does::Run(action) => key_of(action.as_ref(), cx).unwrap_or_default(),
            Does::Key(key) => shown(key),
            Does::Keys(keys) => keys.to_string(),
            Does::Vim => String::new(),
            Does::Plugin(key, _) => key.clone(),
        }
    }

    fn emacs(&self) -> String {
        let action = match &self.does {
            Does::Run(action) => action,
            Does::Plugin(_, keys) => return keys.clone(),
            _ => return String::new(),
        };
        if let Some(sequence) = emacs::sequence_of(action.as_ref()) {
            return sequence.into();
        }
        // The structural commands have Emacs's own keys.
        let entry = structural::COMMANDS
            .iter()
            .find(|entry| Structure(entry.command).partial_eq(action.as_ref()));
        let stroke = entry.and_then(|entry| Keystroke::parse(entry.keys.first()?).ok());
        stroke
            .and_then(|stroke| emacs::name(&stroke))
            .unwrap_or_default()
    }
}

pub fn shown(key: &'static str) -> String {
    Keystroke::parse(key).map_or_else(|_| key.into(), |stroke| Kbd::format(&stroke))
}

/// The key of a command, as this system writes it.
pub fn key_of(action: &dyn Action, cx: &App) -> Option<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let binding = keymap.bindings_for_action(action).next()?;
    let strokes = binding.keystrokes().iter().map(|key| {
        Kbd::format(&Keystroke {
            modifiers: *key.modifiers(),
            key: key.key().into(),
            key_char: None,
        })
    });
    Some(strokes.collect::<Vec<_>>().join(" "))
}

/// All the keys, in the order of the list. A new command goes in here too.
pub fn all() -> Vec<Shortcut> {
    let run =
        |group, label, action: Box<dyn Action>| Shortcut::new(group, label, Does::Run(action));
    let part = |group, label, key| Shortcut::new(group, label, Does::Key(key));
    let vim = |label, keys| Shortcut::new("Structure", label, Does::Vim).vim(keys);
    let mut all = vec![
        run(
            "Lisp",
            "Evaluate the top-level form at the cursor",
            Box::new(EvaluateForm),
        )
        .vim(",e"),
        run(
            "Lisp",
            "Evaluate the form before the cursor",
            Box::new(EvaluateLastForm),
        ),
        run(
            "Lisp",
            "Compile the form, with compiler notes",
            Box::new(CompileForm),
        )
        .vim(",c"),
        run("Lisp", "Compile and load the file", Box::new(CompileFile))
            .vim(",l")
            .note("or :make"),
        run(
            "Lisp",
            "Load the file without compiling",
            Box::new(LoadFile),
        ),
        run("Lisp", "Expand the macro a step", Box::new(ExpandMacro))
            .vim(",m")
            .note("then click macros inside to expand them in place"),
        run("Lisp", "Macroexpand fully", Box::new(ExpandAllMacros)).vim(",M"),
        Shortcut::new(
            "Lisp",
            "Show the symbol's documentation in a popup",
            Does::Vim,
        )
        .vim("K")
        .note("Escape closes it"),
        run("Lisp", "Describe the symbol in full", Box::new(Describe)),
        run(
            "Lisp",
            "Show the symbol's documentation and its page in the standard",
            Box::new(ShowDocs),
        )
        .vim(",h"),
        run(
            "Lisp",
            "Inspect the symbol or selection",
            Box::new(InspectSymbol),
        )
        .common_lisp()
        .vim(",i"),
        run("Lisp", "Restart Lisp", Box::new(RestartLisp)),
    ];
    all.extend(structural::COMMANDS.iter().map(|entry| {
        let others = entry.keys.iter().skip(1).map(|key| shown(key));
        let others = others.collect::<Vec<_>>().join(", ");
        let note = if others.is_empty() {
            others
        } else {
            format!("or {others}")
        };
        run("Structure", entry.name, Box::new(Structure(entry.command)))
            .vim(vim_keys(entry.command))
            .note(note)
    }));
    all.extend([
        vim("Insert at List Start", "<I"),
        vim("Insert at List End", ">I"),
        vim("A Form", "af"),
        vim("Inner Form", "if"),
        vim("A Top-Level Form", "aF"),
        vim("Inner Top-Level Form", "iF"),
        vim("An Element", "ae"),
        vim("Inner Element", "ie"),
        vim("To List Edge", "d) d("),
        run("Navigation", "Go to definition", Box::new(FindDefinition)).vim("gd"),
        run("Navigation", "Find references", Box::new(FindReferences)).vim("gr"),
        run("Navigation", "Go back", Box::new(GoBack)).note(if MAC {
            "also in Vim"
        } else {
            "Ctrl+O opens a project"
        }),
        run("Navigation", "Go forward", Box::new(GoForward)).note(if MAC {
            "also in Vim"
        } else {
            ""
        }),
        run("Navigation", "Go to file", Box::new(GoToFile)),
        run(
            "Navigation",
            "Go to definition in file",
            Box::new(GoToDefinitionInFile),
        ),
        run("Navigation", "Search in project", Box::new(SearchProject)),
        run("Navigation", "Next problem", Box::new(NextProblem)),
        run("Editing", "Rename the symbol", Box::new(RenameSymbol))
            .common_lisp()
            .vim(",r")
            .note("a local in its form, a global across the project"),
        run("Editing", "Reindent the top-level form", Box::new(Reindent))
            .note("Vim: =aF, or == for a line"),
        run("Editing", "Save", Box::new(Save)).vim(":w"),
        run("Editing", "Close the file", Box::new(CloseTab)).vim(":q"),
        run(
            "Editing",
            "Comment or uncomment the line",
            Box::new(ToggleComment),
        )
        .vim("gcc"),
        part("REPL", "Run the input, with the cursor at its end", "enter")
            .note("elsewhere it opens an indented line"),
        part(
            "REPL",
            "Run the input from anywhere in it",
            with_mod!("enter"),
        ),
        part("REPL", "Open an indented line", "shift-enter"),
        part("REPL", "Recall earlier input", "up").note("and ↓"),
        run("REPL", "Interrupt the evaluation", Box::new(Interrupt)).note(if MAC {
            ""
        } else {
            "copies instead when text is selected"
        }),
        run("REPL", "Clear the REPL", Box::new(ClearRepl)),
        run("REPL", "Search earlier input", Box::new(SearchHistory)).note(if MAC {
            "⌃R again for older matches"
        } else {
            "Ctrl+R again for older matches"
        }),
        Shortcut::new("REPL", "Use a result in the input", Does::Keys("click it"))
            .note(if MAC {
                "⌘-click inspects it"
            } else {
                "Ctrl-click inspects it"
            })
            .common_lisp(),
        run("REPL", "New REPL in its own thread", Box::new(NewRepl)).common_lisp(),
        run("REPL", "Change the REPL's package", Box::new(ChoosePackage)).common_lisp(),
        run(
            "Debugger",
            "Toggle a breakpoint on the line",
            Box::new(ToggleBreakpoint),
        )
        .sbcl()
        .vim(",b")
        .note("or click the gutter"),
        run("Debugger", "Step into the next form", Box::new(StepInto))
            .sbcl()
            .note("s in the debugger, as in SLIME"),
        run("Debugger", "Step over the next form", Box::new(StepOver))
            .sbcl()
            .note("x in the debugger; otherwise F8 goes to the next problem"),
        run("Debugger", "Step out of the function", Box::new(StepOut))
            .sbcl()
            .note("o in the debugger"),
        run(
            "Debugger",
            "Stop stepping and run on",
            Box::new(StepContinue),
        )
        .sbcl()
        .note("c in the debugger"),
        Shortcut::new("Debugger", "Invoke a restart by number", Does::Keys("0-9")).common_lisp(),
        part("Debugger", "Abort to top level", "q"),
        run("Tools", "Run the project's tests", Box::new(RunTests))
            .note("the last system tested, or the first"),
        run(
            "Tools",
            "Trace the function, or stop tracing it",
            Box::new(ToggleTrace),
        )
        .sbcl()
        .vim(",t")
        .note("calls show in the Trace panel"),
        run("Tools", "Profile the form", Box::new(ProfileForm))
            .sbcl()
            .vim(",p")
            .note("the selection, or the top-level form"),
        run(
            "Tools",
            "Start or stop profiling every thread",
            Box::new(ToggleProfiling),
        )
        .sbcl(),
        run("Tools", "Disassemble the function", Box::new(Disassemble))
            .needs(Needs::Disassembly)
            .vim(",d")
            .note(if MAC {
                "⌥⌘D is the system's Dock shortcut"
            } else {
                ""
            }),
        run(
            "Tools",
            "Show the file's changes since the last commit",
            Box::new(ToggleChanges),
        )
        .vim(",g")
        .note("or click a change marker in the gutter"),
        run("Project", "Open a project", Box::new(OpenProject)),
        run("Project", "New project", Box::new(NewProject)),
        run(
            "Window",
            "Switch to the REPL, or back to the editor",
            Box::new(FocusRepl),
        ),
        run("Window", "Show the problems", Box::new(ShowProblems)),
        run(
            "Window",
            "Split the editor, or go to the other pane",
            Box::new(SplitEditor),
        ),
        run("Window", "Go to the left pane", Box::new(FirstPane)),
        run("Window", "Go to the right pane", Box::new(SecondPane)),
        run(
            "Window",
            "Show or hide the sidebar",
            Box::new(ToggleSidebar),
        ),
        run("Window", "Toggle the inspector", Box::new(ToggleInspector)).common_lisp(),
        run(
            "Window",
            "Toggle the documentation panel",
            Box::new(ToggleDocs),
        ),
        run("Window", "Toggle Learn Lisp", Box::new(ToggleLearn)).note(format!(
            "in the panel, {} and {} move between lessons",
            shown(learn::PREVIOUS),
            shown(learn::NEXT)
        )),
        run("Window", "Toggle the assistant", Box::new(ToggleAssistant)),
        run(
            "Window",
            "Move the right panel to its own window, or back",
            Box::new(MovePanel),
        ),
        run("Window", "Next tab in the right panel", Box::new(NextSide)),
        run(
            "Window",
            "Previous tab in the right panel",
            Box::new(PreviousSide),
        ),
        run(
            "Window",
            "Show a Markdown file rendered, or as text",
            Box::new(TogglePreview),
        ),
        run(
            "Window",
            "Wrap long lines, or stop wrapping them",
            Box::new(ToggleWordWrap),
        ),
        run("Window", "Increase the font size", Box::new(LargerText)),
        run("Window", "Decrease the font size", Box::new(SmallerText)),
        run("Window", "Settings", Box::new(OpenSettings)),
        run("Window", "Command palette", Box::new(CommandPalette)),
        run("Window", "Keyboard shortcuts", Box::new(ShowShortcuts)),
        run("Window", "Reload plugins", Box::new(ReloadPlugins)).common_lisp(),
        run("Window", "Quit", Box::new(Quit)),
    ]);
    all
}

/// The line for a plugin's command, if it has a key.
fn of_plugin(command: &Command) -> Option<Shortcut> {
    let (key, emacs) = (command.key(), command.emacs());
    if key.is_none() && emacs.is_none() {
        return None;
    }
    let does = Does::Plugin(key.unwrap_or_default(), emacs.unwrap_or_default());
    let note = format!("from {}", command.plugin);
    Some(Shortcut::new("Plugins", &command.title, does).note(note))
}

fn vim_keys(command: structural::Command) -> &'static str {
    use structural::Command::*;
    match command {
        SlurpForward => ">)",
        BarfForward => "<)",
        SlurpBackward => "<(",
        BarfBackward => ">(",
        Splice => "dsf",
        _ => "",
    }
}

/// The keys as the list shows them.
struct Row {
    label: SharedString,
    group: &'static str,
    key: String,
    vim: &'static str,
    emacs: String,
    note: SharedString,
    /// What the filter looks in.
    text: String,
}

impl Row {
    fn of(shortcut: Shortcut, cx: &App) -> Self {
        let (key, emacs) = (shortcut.key(cx), shortcut.emacs());
        let Shortcut {
            label,
            group,
            vim,
            note,
            ..
        } = shortcut;
        let text = format!("{label} {key} {vim} {emacs} {note}").to_lowercase();
        Self {
            label: label.into(),
            group,
            key,
            vim,
            emacs,
            note: note.into(),
            text,
        }
    }

    /// Every word typed must be there. Scattered letters match too much in long labels.
    fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        query
            .split_whitespace()
            .all(|word| self.text.contains(word))
    }
}

pub struct Shortcuts {
    filter: Entity<InputState>,
    rows: Vec<Row>,
    _filter: Subscription,
}

impl Shortcuts {
    pub fn new(has: Has, plugins: &[Command], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        Self {
            _filter: cx.observe(&filter, |_, _, cx| cx.notify()),
            filter,
            rows: all()
                .into_iter()
                .filter(|s| has.gives(s.needs))
                .chain(plugins.iter().filter_map(of_plugin))
                .map(|s| Row::of(s, cx))
                .collect(),
        }
    }
}

impl Focusable for Shortcuts {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

impl Render for Shortcuts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.filter.read(cx).value();
        let rows: Vec<_> = self.rows.iter().filter(|r| r.matches(&query)).collect();
        let theme = cx.theme();
        let code = theme.mono_font_family.clone();
        let cap = |keys: SharedString, mono: bool| {
            div()
                .w(px(130.))
                .flex_none()
                .when(!keys.is_empty(), |cell| {
                    cell.child(
                        h_flex().child(
                            div()
                                .px_1p5()
                                .rounded(theme.radius)
                                .bg(theme.muted)
                                .border_1()
                                .border_color(theme.border)
                                .text_xs()
                                .when(mono, |cap| cap.font_family(code.clone()))
                                .child(keys),
                        ),
                    )
                })
        };
        let head = |name: &'static str| div().w(px(130.)).flex_none().child(name);
        let groups = rows.chunk_by(|a, b| a.group == b.group).map(|group| {
            let some = |has: fn(&Row) -> bool| group.iter().any(|row| has(row));
            let (vim, emacs) = (some(|r| !r.vim.is_empty()), some(|r| !r.emacs.is_empty()));
            v_flex()
                .pb_4()
                .child(
                    h_flex()
                        .py_1()
                        .text_xs()
                        .font_semibold()
                        .text_color(theme.muted_foreground)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(div().flex_1().child(group[0].group))
                        .child(head("Key"))
                        .child(head(if vim { "Vim" } else { "" }))
                        .child(head(if emacs { "Emacs" } else { "" })),
                )
                .children(group.iter().map(|row| {
                    let note = div().text_xs().text_color(theme.muted_foreground);
                    let what = v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(row.label.clone())
                        .when(!row.note.is_empty(), |w| {
                            w.child(note.child(row.note.clone()))
                        });
                    h_flex()
                        .py_1()
                        .border_b_1()
                        .border_color(theme.border.opacity(0.4))
                        .child(what)
                        .child(cap(row.key.clone().into(), false))
                        .child(cap(row.vim.into(), true))
                        .child(cap(row.emacs.clone().into(), true))
                }))
        });
        let none = rows.is_empty().then(|| {
            let text = format!("No shortcut matches “{query}”.");
            div().text_color(theme.muted_foreground).child(text)
        });
        v_flex()
            .w(px(980.))
            .max_w(relative(0.94))
            .max_h(window.viewport_size().height * 0.82)
            .bg(theme.popover)
            .text_sm()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_none()
                    .px_5()
                    .py_3()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().flex_1().font_semibold().child("Keyboard shortcuts"))
                    .child(div().w(px(220.)).child(Input::new(&self.filter))),
            )
            .child(
                div()
                    .id("shortcuts")
                    .flex_initial()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .pt_2()
                    .children(groups)
                    .children(none),
            )
            .child(
                div()
                    .flex_none()
                    .px_5()
                    .py_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        "Vim bindings work in normal mode. Emacs sequences work in any mode; C-g \
                         cancels one. Turn either off from the command palette.",
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Does, all};
    use crate::workspace;
    use std::collections::HashSet;

    #[test]
    fn every_key_of_the_window_is_in_the_list() {
        let all = all();
        for binding in workspace::key_bindings() {
            let action = binding.action();
            let listed = all
                .iter()
                .any(|s| matches!(&s.does, Does::Run(a) if a.partial_eq(action)));
            assert!(listed, "{}", action.name());
        }
    }

    #[test]
    fn a_label_is_in_the_list_once_and_its_group_is_in_one_piece() {
        let all = all();
        let labels: HashSet<_> = all.iter().map(|s| &s.label).collect();
        assert_eq!(labels.len(), all.len());
        let mut groups: Vec<_> = all.iter().map(|s| s.group).collect();
        groups.dedup();
        let once: HashSet<_> = groups.iter().collect();
        assert_eq!(once.len(), groups.len());
    }

    #[test]
    fn emacs_has_its_own_names_for_the_keys() {
        let all = all();
        let emacs = |label: &str| all.iter().find(|s| s.label == label).unwrap().emacs();
        assert_eq!(emacs("Slurp Forward"), "C-)");
        assert_eq!(emacs("Slurp Backward"), "C-M-<left>");
        assert_eq!(emacs("Split List"), "M-S");
        assert_eq!(emacs("Compile and load the file"), "C-c C-k");
        assert_eq!(emacs("Save"), "");
    }
}
