//! The window: the project's files, the open ones in tabs, the REPL, and the status bar.

mod assistant;
mod changes;
mod check;
mod context_menu;
mod debug;
mod emacs;
mod evaluate;
mod files;
mod inline;
mod learn;
mod navigate;
mod packages;
mod palette;
mod panel_window;
mod plugins;
mod project;
mod reindent;
mod rename;
mod repls;
mod right;
mod split;
mod structure;
mod title_bar;
mod tools;
mod updates;
mod vim;

use crate::app_menu;
use crate::assist::{self, Assist, NotedRanges};
use crate::chat::Chat;
use crate::colors;
use crate::core;
use crate::debugger::{DebuggerPanel, FrameId, Step};
use crate::docs::Docs;
use crate::edits::{self, By, Edits, Stage};
use crate::guides::{self, Guides};
use crate::help::{CallHint, DocTip};
use crate::indent::{self, Specs};
use crate::inspector::Inspector;
use crate::lambda::Lambdas;
use crate::learn::Learn;
use crate::lisp::{self, Dialect};
use crate::lisp_profiles::{Changed, Profiles};
use crate::native_window;
use crate::nav::{self, Place};
use crate::packages::Packages;
use crate::panes::Panes;
use crate::parinfer;
use crate::plugins::Plugins;
use crate::problems::{self, Edit, OpenProblem, Problems};
use crate::profile::Profiler;
use crate::repl::{ClearRepl, EntryKind, Interrupt, Repl, Runs, SearchHistory};
use crate::results::Results;
use crate::scope;
use crate::search::{SearchEvent, SearchPanel};
use crate::semantic::{self, Heads};
use crate::settings::{self, Settings};
use crate::settings_window;
use crate::shortcuts;
use crate::structural::{self, Structure};
use crate::systems::{self, Systems, SystemsEvent};
use crate::testing::Testing;
use crate::themes::{self, Palette};
use crate::tour::{self, Tour};
use crate::traces::Traces;
use crate::tree::{self as source_tree, Text};
use crate::vim_keys::{self, VimHost as _};
use crate::welcome::Welcome;
use crate::window_state;
use changes::{Changes, Statuses};
use check::Checks;
pub use check::lisp_string;
use debug::{Breakpoint, EditorMarks, Mark};
use evaluate::{Compiled, Room};
use files::NameBox;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_kit::component::input::{
    Editor, EditorState, Enter, Escape, InputEvent, RangeDecorationCollection, Redo, Rope,
    RopeExt as _, TabSize, TextDecoration, TextDecorationCollection, Undo,
};
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tree::{TreeEvent, TreeItem, TreeState, tree};
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use inline::{LineProblem, ProblemBox};
use rename::RenameBox;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::{Range, RangeInclusive};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use structure::Expansions;
use tokio::sync::broadcast::error::RecvError;
use zparen_core::ops::{Note, Op, Reply, XrefKind};
use zparen_core::project::ProjectLanguage;
use zparen_core::session::Runtime;
use zparen_core::swank::ChannelMessage;
use zparen_core::swank::Event;
use zparen_core::workbench::{AppEvent, DirEntry, Request, Response, SessionState};

pub use panel_window::float_button;

/// The window of the workspace, for the commands of other windows.
pub struct MainWindow(pub AnyWindowHandle);

impl Global for MainWindow {}

actions!(
    workspace,
    [
        OpenProject,
        NewProject,
        CloseProject,
        ClearRecent,
        Save,
        CloseTab,
        EvaluateForm,
        EvaluateLastForm,
        Describe,
        ToggleComment,
        ToggleChanges,
        SplitEditor,
        JoinPanes,
        FirstPane,
        SecondPane,
        MoveToOtherPane,
        TogglePreview,
        GoToFile,
        GoToDefinitionInFile,
        CommandPalette,
        ShowShortcuts,
        ToggleSidebar,
        CompileForm,
        CompileFile,
        LoadFile,
        ExpandMacro,
        ExpandAllMacros,
        FocusRepl,
        FindDefinition,
        FindReferences,
        RenameSymbol,
        GoBack,
        GoForward,
        NextProblem,
        ShowProblems,
        SearchProject,
        ShowFiles,
        Reindent,
        RestartLisp,
        LispProfiles,
        InspectSymbol,
        ToggleInspector,
        ToggleBreakpoint,
        StepInto,
        StepOver,
        StepOut,
        StepContinue,
        OpenSettings,
        LargerText,
        SmallerText,
        ToggleWordWrap,
        RescanSystems,
        ShowPackages,
        InstallDependencies,
        ShowOutput,
        ShowTests,
        ShowTrace,
        ShowProfile,
        RunTests,
        ToggleTrace,
        ReloadPlugins,
        ShowDocs,
        ToggleDocs,
        ToggleAssistant,
        ExplainCode,
        ReviewCode,
        AskAboutCode,
        ToggleLearn,
        ContinueCourse,
        NewCourse,
        ShowTour,
        MovePanel,
        NextSide,
        PreviousSide,
        NewRepl,
        ChoosePackage,
        UntraceAll,
        ProfileForm,
        ToggleProfiling,
        Disassemble,
        Quit,
        CheckForUpdates,
        CopyDiagnostics
    ]
);

/// Opens a project that was open before.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenRecent(pub PathBuf);

/// Loads the system of this name.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = workspace, no_json)]
pub struct LoadSystem(pub String);

/// Runs a plugin's command.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = workspace, no_json)]
pub struct RunPlugin(pub String);

/// Runs the tests of the system of this name.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = workspace, no_json)]
pub struct TestSystem(pub String);

/// Builds the program of the system of this name.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = workspace, no_json)]
pub struct BuildSystem(pub String);

/// Uses the profile of this name for the project.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = workspace, no_json)]
pub struct UseProfile(pub String);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(key_bindings());
    cx.bind_keys(palette::key_bindings());
    if !cfg!(target_os = "macos") {
        // The kit has only Ctrl-Y there.
        cx.bind_keys([KeyBinding::new("ctrl-shift-z", Redo, Some("Input"))]);
    }
}

/// The keys of the window's commands. `shortcuts.rs` lists them for the user.
pub fn key_bindings() -> Vec<KeyBinding> {
    let mac = cfg!(target_os = "macos");
    let editor = Some("FileEditor > Input");
    let or = |on_mac: &'static str, elsewhere: &'static str| if mac { on_mac } else { elsewhere };
    let mut all = vec![
        KeyBinding::new("f12", FindDefinition, editor),
        KeyBinding::new("shift-f12", FindReferences, editor),
        KeyBinding::new("f2", RenameSymbol, editor),
        KeyBinding::new("f8", NextProblem, editor),
        KeyBinding::new(or("ctrl-o", "alt-left"), GoBack, None),
        KeyBinding::new(or("ctrl-shift-o", "alt-right"), GoForward, None),
        KeyBinding::new(or("cmd-alt-l", "ctrl-shift-i"), Reindent, editor),
        KeyBinding::new(with_mod!("shift-f"), SearchProject, None),
        // Inside an input, the kit gives this key to Replace.
        KeyBinding::new(with_mod!("shift-f"), SearchProject, Some("Input")),
        KeyBinding::new(with_mod!("o"), OpenProject, None),
        KeyBinding::new(with_mod!("shift-n"), NewProject, None),
        KeyBinding::new(with_mod!("s"), Save, None),
        KeyBinding::new(with_mod!("w"), CloseTab, None),
        KeyBinding::new(with_mod!("enter"), EvaluateForm, Some("FileEditor > Input")),
        KeyBinding::new(
            with_mod!("shift-enter"),
            CompileForm,
            Some("FileEditor > Input"),
        ),
        KeyBinding::new(or("cmd-b", "ctrl-shift-b"), CompileFile, None),
        KeyBinding::new(with_mod!("shift-m"), ExpandMacro, editor),
        KeyBinding::new(with_mod!("alt-m"), ExpandAllMacros, editor),
        KeyBinding::new(with_mod!("j"), FocusRepl, None),
        KeyBinding::new(with_mod!("i"), InspectSymbol, editor),
        KeyBinding::new(with_mod!("d"), Describe, editor),
        KeyBinding::new(with_mod!("shift-d"), ShowDocs, editor),
        KeyBinding::new(with_mod!("l"), ToggleAssistant, None),
        KeyBinding::new("ctrl-tab", NextSide, None),
        KeyBinding::new("ctrl-shift-tab", PreviousSide, None),
        KeyBinding::new(with_mod!("/"), ToggleComment, editor),
        KeyBinding::new(with_mod!("alt-i"), ToggleInspector, None),
        KeyBinding::new(with_mod!("f8"), ToggleBreakpoint, editor),
        KeyBinding::new(or("cmd-u", "ctrl-shift-t"), RunTests, None),
        KeyBinding::new(or("cmd-alt-t", "ctrl-alt-shift-t"), ToggleTrace, editor),
        KeyBinding::new(with_mod!("alt-p"), ProfileForm, editor),
        // These act while Lisp is stepping. In the editor, F8 then steps too.
        KeyBinding::new("f7", StepInto, None),
        KeyBinding::new("f8", StepOver, None),
        KeyBinding::new("shift-f8", StepOut, None),
        KeyBinding::new("f9", StepContinue, None),
        KeyBinding::new(with_mod!(","), OpenSettings, None),
        KeyBinding::new(with_mod!("\\"), SplitEditor, None),
        KeyBinding::new(with_mod!("1"), FirstPane, None),
        KeyBinding::new(with_mod!("2"), SecondPane, None),
        KeyBinding::new(with_mod!("shift-v"), TogglePreview, None),
        KeyBinding::new(with_mod!("shift-v"), TogglePreview, editor),
        KeyBinding::new(with_mod!("p"), GoToFile, None),
        KeyBinding::new(with_mod!("shift-o"), GoToDefinitionInFile, None),
        KeyBinding::new(with_mod!("shift-p"), CommandPalette, None),
        KeyBinding::new(with_mod!("shift-/"), ShowShortcuts, None),
        KeyBinding::new(with_mod!("?"), ShowShortcuts, None),
        KeyBinding::new(or("ctrl-cmd-s", "ctrl-shift-e"), ToggleSidebar, None),
        KeyBinding::new(with_mod!("="), LargerText, None),
        KeyBinding::new(with_mod!("+"), LargerText, None),
        KeyBinding::new(with_mod!("-"), SmallerText, None),
        KeyBinding::new("alt-z", ToggleWordWrap, editor),
        KeyBinding::new(with_mod!("q"), Quit, None),
    ];
    all.extend(structural::COMMANDS.iter().flat_map(|entry| {
        let bind = |key: &&'static str| KeyBinding::new(key, Structure(entry.command), editor);
        entry.keys.iter().map(bind).collect::<Vec<_>>()
    }));
    all
}

pub fn menus(cx: &App) -> Vec<Menu> {
    let item = |name: &'static str, action: Box<dyn Action>| MenuItem::Action {
        name: name.into(),
        action,
        os_action: None,
        checked: false,
        disabled: false,
    };
    let structure = structural::COMMANDS.iter().flat_map(|entry| {
        let line = entry.starts_group.then(MenuItem::separator);
        line.into_iter()
            .chain([item(entry.name, Box::new(Structure(entry.command)))])
    });
    vec![
        Menu::new("ZParen").items([
            item("Check for Updates…", Box::new(CheckForUpdates)),
            MenuItem::separator(),
            item("Settings…", Box::new(OpenSettings)),
            MenuItem::separator(),
            item("Quit ZParen", Box::new(Quit)),
        ]),
        Menu::new("File").items([
            item("New Project…", Box::new(NewProject)),
            item("Open Project…", Box::new(OpenProject)),
            MenuItem::submenu(project::recent_menu(cx)),
            item("Close Project", Box::new(CloseProject)),
            MenuItem::separator(),
            item("Save", Box::new(Save)),
            item("Close File", Box::new(CloseTab)),
        ]),
        Menu::new("Edit").items([
            item("Rename Symbol…", Box::new(RenameSymbol)),
            item("Reindent Form", Box::new(Reindent)),
            item("Comment Lines", Box::new(ToggleComment)),
            MenuItem::submenu(Menu::new("Structure").items(structure)),
        ]),
        Menu::new("Go").items([
            item("Go to File…", Box::new(GoToFile)),
            item("Go to Definition in File…", Box::new(GoToDefinitionInFile)),
            MenuItem::separator(),
            item("Go to Definition", Box::new(FindDefinition)),
            item("Find References", Box::new(FindReferences)),
            item("Next Problem", Box::new(NextProblem)),
            MenuItem::separator(),
            item("Back", Box::new(GoBack)),
            item("Forward", Box::new(GoForward)),
        ]),
        Menu::new("Lisp").items([
            item("Evaluate Form", Box::new(EvaluateForm)),
            item("Evaluate Form Before Cursor", Box::new(EvaluateLastForm)),
            item("Expand Macro", Box::new(ExpandMacro)),
            item("Expand All Macros", Box::new(ExpandAllMacros)),
            MenuItem::separator(),
            item("Compile Form", Box::new(CompileForm)),
            item("Compile File", Box::new(CompileFile)),
            item("Load File Without Compiling", Box::new(LoadFile)),
            MenuItem::separator(),
            item("Describe", Box::new(Describe)),
            item("Show Documentation", Box::new(ShowDocs)),
            item("Inspect", Box::new(InspectSymbol)),
            MenuItem::separator(),
            item("Explain Code", Box::new(ExplainCode)),
            item("Review and Fix Code", Box::new(ReviewCode)),
            item("Ask Assistant About Code…", Box::new(AskAboutCode)),
            MenuItem::separator(),
            item("Run Tests", Box::new(RunTests)),
            item("Trace Function, or Stop Tracing It", Box::new(ToggleTrace)),
            item("Profile Form", Box::new(ProfileForm)),
            item(
                "Start or Stop Profiling Every Thread",
                Box::new(ToggleProfiling),
            ),
            item("Disassemble Function", Box::new(Disassemble)),
            MenuItem::separator(),
            item("Toggle Breakpoint", Box::new(ToggleBreakpoint)),
            item("Step Into", Box::new(StepInto)),
            item("Step Over", Box::new(StepOver)),
            item("Step Out", Box::new(StepOut)),
            item("Continue", Box::new(StepContinue)),
            MenuItem::separator(),
            item("New REPL", Box::new(NewRepl)),
            item("Search REPL History", Box::new(SearchHistory)),
            item("Restart Lisp", Box::new(RestartLisp)),
            item("Lisp Profiles…", Box::new(LispProfiles)),
        ]),
        Menu::new("View").items([
            item("Command Palette…", Box::new(CommandPalette)),
            item("Show or Hide Sidebar", Box::new(ToggleSidebar)),
            MenuItem::separator(),
            item("Files", Box::new(ShowFiles)),
            item("Search in Project", Box::new(SearchProject)),
            MenuItem::separator(),
            item("REPL or Editor", Box::new(FocusRepl)),
            item("Problems", Box::new(ShowProblems)),
            item("Output", Box::new(ShowOutput)),
            item("Tests", Box::new(ShowTests)),
            item("Trace", Box::new(ShowTrace)),
            item("Profile", Box::new(ShowProfile)),
            item("Inspector", Box::new(ToggleInspector)),
            item("Documentation", Box::new(ToggleDocs)),
            item("Assistant", Box::new(ToggleAssistant)),
            item("Changes Since Last Commit", Box::new(ToggleChanges)),
            item("Markdown Preview", Box::new(TogglePreview)),
            MenuItem::separator(),
            item(
                "Split Editor, or Go to the Other Pane",
                Box::new(SplitEditor),
            ),
            item("Join Editor Panes", Box::new(JoinPanes)),
            MenuItem::separator(),
            item("Larger Text", Box::new(LargerText)),
            item("Smaller Text", Box::new(SmallerText)),
            item("Wrap Long Lines", Box::new(ToggleWordWrap)),
        ]),
        Menu::new("Help").items([
            item("Keyboard Shortcuts", Box::new(ShowShortcuts)),
            item("Lisp Documentation", Box::new(ToggleDocs)),
            item("Getting Started", Box::new(ShowTour)),
            item(crate::learn::taught(cx).learn(), Box::new(ToggleLearn)),
            MenuItem::separator(),
            item("Copy Diagnostics for a Report", Box::new(CopyDiagnostics)),
        ]),
    ]
}

struct FileTab {
    path: PathBuf,
    editor: Entity<EditorState>,
    dialect: Option<Dialect>,
    /// The text on disk, as last read or written.
    saved: String,
    changed: bool,
    noted: NotedRanges,
    /// The text the notes' places are in.
    noted_text: Rope,
    edits: Edits,
    vim: vim_keys::Editor,
    /// The closing parens that Parinfer moves, and the text and line they were found for.
    trails: TextDecorationCollection,
    trails_for: Option<(Rope, usize)>,
    line_problems: Vec<LineProblem>,
    results: Results,
    /// The heads of forms, colored by what Lisp knows.
    heads: Heads,
    guides: Rc<Guides>,
    lambdas: Lambdas,
    git: Changes,
    /// The empty rows for blocks and committed lines.
    room: Rc<Room>,
    conflict: Option<Conflict>,
    expansions: Expansions,
    marks: Rc<EditorMarks>,
    /// The frame around the form a stopped thread is at.
    stopped_form: RangeDecorationCollection,
    _events: [Subscription; 2],
}

/// What another program did to a file that has unsaved edits, or that is gone.
#[derive(Clone, Copy, PartialEq)]
enum Conflict {
    Changed,
    Deleted,
}

impl FileTab {
    fn has_breakpoints(&self) -> bool {
        self.dialect == Some(Dialect::CommonLisp)
    }

    fn name(&self) -> SharedString {
        self.path
            .file_name()
            .map_or_else(
                || self.path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
            .into()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Sidebar {
    Files,
    Search,
    /// What the project depends on.
    Packages,
}

/// What shows under the editor.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Panel {
    Repl,
    Problems,
    Output,
    Tests,
    Trace,
    Profile,
}

/// The places the user jumped from. Each is a file and a byte in it.
#[derive(Default)]
struct Jumps {
    back: Vec<(PathBuf, usize)>,
    forward: Vec<(PathBuf, usize)>,
}

const MAX_JUMPS: usize = 100;

pub struct Workspace {
    project: Option<PathBuf>,
    /// The core was asked for a project and has not answered.
    opening: bool,
    /// Looking for a new release, asking about one or loading it.
    updating: bool,
    welcome: Entity<Welcome>,
    /// Has the focus while there is no project, and in a panel with nothing to type in.
    home: FocusHandle,
    /// The window's title, as last set.
    title: SharedString,
    sidebar: Sidebar,
    search: Entity<SearchPanel>,
    jumps: Jumps,
    /// The entries of each folder read so far, and which folders show theirs.
    folders: BTreeMap<String, Vec<DirEntry>>,
    expanded: BTreeSet<String>,
    tree: Entity<TreeState>,
    /// Asks for a file's name in the tree.
    naming: Option<NameBox>,
    tabs: Vec<FileTab>,
    /// Which tabs each pane has, by their editors.
    panes: Panes<EntityId>,
    /// The tab that commands act on. It is `tabs.len()` when there is none.
    active: usize,
    /// The Markdown files that show rendered.
    previews: BTreeSet<PathBuf>,
    preview_focus: FocusHandle,
    /// The focus of an editor that closed. The next tab takes it over.
    closed: Option<FocusHandle>,
    /// The palette or the list of keys, over the rest of the window.
    overlay: Option<palette::Overlay>,
    panel: Panel,
    repl: Entity<Repl>,
    problems: Entity<Problems>,
    problem_box: Option<ProblemBox>,
    rename_box: Option<RenameBox>,
    /// What git says of the project's files.
    git: Rc<Statuses>,
    git_asking: Task<()>,
    /// The documentation that Vim's K shows.
    doc_tip: Option<DocTip>,
    /// The arguments of the call at the cursor, for the status bar.
    call_hint: Entity<CallHint>,
    systems: Entity<Systems>,
    profiles: Entity<Profiles>,
    packages: Entity<Packages>,
    testing: Entity<Testing>,
    traces: Entity<Traces>,
    plugins: Entity<Plugins>,
    window: AnyWindowHandle,
    profiler: Entity<Profiler>,
    debugger: Entity<DebuggerPanel>,
    inspector: Entity<Inspector>,
    docs: Entity<Docs>,
    chat: Entity<Chat>,
    learn: Entity<Learn>,
    right: right::Right,
    panel_window: panel_window::PanelWindow,
    breakpoints: BTreeMap<PathBuf, Vec<Breakpoint>>,
    /// Asks Lisp which breakpoints of a file are on compiled code. A new question ends the old one.
    binding: BTreeMap<PathBuf, Task<()>>,
    mark: Option<Mark>,
    /// The values of the frame that was last opened.
    frame_values: Option<(FrameId, Vec<(String, String)>)>,
    /// Finds the source of the frame to mark. A new frame takes its place.
    marking: Task<()>,
    checks: Checks,
    vim: vim_keys::Keys,
    chord: emacs::Chord,
    repls: repls::Repls,
    following: repls::Following,
    session: SessionState,
    message: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(project: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));
        let call_hint = cx.new(|_| CallHint::new());
        let traces = cx.new(Traces::new);
        let (hint, traced) = (call_hint.clone(), traces.clone());
        let repl = cx.new(|cx| Repl::new(Runs::Main, hint, traced, window, cx));
        let search = cx.new(|cx| SearchPanel::new(window, cx));
        let problems = cx.new(|_| Problems::new());
        let inspector = cx.new(|_| Inspector::new());
        let docs = cx.new(|cx| Docs::new(window, cx));
        let chat = cx.new(|cx| Chat::new(window, cx));
        let learn = cx.new(Learn::new);
        let package = repl.read(cx).shared_package();
        let debugger = cx.new(|cx| DebuggerPanel::new(package, window, cx));
        let systems = cx.new(|cx| Systems::new(window, cx));
        let profiles = cx.new(Profiles::new);
        let testing = cx.new(|_| Testing::new());
        let plugins = cx.new(Plugins::new);
        let profiler = cx.new(|_| Profiler::new());
        let _subscriptions = vec![
            cx.subscribe(&plugins, |this, _, event, cx| this.plugin_event(event, cx)),
            cx.subscribe_in(&repl, window, |this, _, event, window, cx| {
                this.repl_event(event, window, cx)
            }),
            cx.subscribe_in(&testing, window, |this, _, event, window, cx| {
                this.tool_event(Panel::Tests, event, window, cx)
            }),
            cx.subscribe_in(&traces, window, |this, _, event, window, cx| {
                this.tool_event(Panel::Trace, event, window, cx)
            }),
            cx.subscribe_in(&profiler, window, |this, _, event, window, cx| {
                this.tool_event(Panel::Profile, event, window, cx)
            }),
            cx.observe(&testing, |_, _, cx| cx.notify()),
            cx.observe(&traces, |_, _, cx| cx.notify()),
            cx.observe(&profiler, |_, _, cx| cx.notify()),
            // Keys reach the window's commands only from something that has the focus and shows.
            cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
                this.place_panel(window, cx)
            }),
            cx.on_focus_lost(window, |this, window, cx| {
                if this.project.is_some() && this.panel != Panel::Repl {
                    this.home.focus(window, cx);
                } else {
                    this.focus_active(window, cx);
                }
            }),
            cx.subscribe_in(&systems, window, |this, _, event, window, cx| {
                this.systems_event(event, window, cx)
            }),
            cx.observe(&systems, |_, _, cx| cx.notify()),
            cx.observe(&profiles, |_, _, cx| cx.notify()),
            // Each set of compiler levels has a startup image of its own.
            cx.subscribe(&profiles, |this, _, _: &Changed, cx| {
                this.systems
                    .update(cx, |systems, cx| systems.look_for_image_soon(cx))
            }),
            cx.subscribe_in(&debugger, window, |this, _, event, window, cx| {
                this.debugger_event(event, window, cx)
            }),
            cx.observe(&debugger, |_, _, cx| cx.notify()),
            cx.subscribe_in(&docs, window, |this, _, event, window, cx| {
                this.docs_event(event, window, cx)
            }),
            cx.subscribe_in(&chat, window, |this, _, event, window, cx| {
                this.chat_event(event, window, cx)
            }),
            cx.subscribe_in(&learn, window, |this, _, event, window, cx| {
                this.learn_event(event, window, cx)
            }),
            cx.subscribe(&inspector, |this, _, event, cx| {
                this.inspector_event(event, cx)
            }),
            cx.subscribe_in(&problems, window, |this, _, event, window, cx| {
                let OpenProblem(path, place) = event;
                this.go_to(path.clone(), *place, window, cx)
            }),
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                SearchEvent::Open(path, place) => this.go_to(path.clone(), *place, window, cx),
                SearchEvent::Replace(query, replacement, files) => {
                    let request = Request::Replace {
                        query: query.clone(),
                        replacement: replacement.clone(),
                        paths: files.clone(),
                    };
                    this.replace_in_files(request, files, cx);
                }
                SearchEvent::Rename => this.apply_plan(window, cx),
                SearchEvent::Closed => this.show_files(&ShowFiles, window, cx),
            }),
            cx.subscribe(&tree, |this, _, event, cx| match event {
                TreeEvent::Expanded(id) => {
                    this.expanded.insert(id.to_string());
                    if !this.folders.contains_key(id.as_ref()) {
                        this.read_folder(id.to_string(), cx);
                    }
                }
                TreeEvent::Collapsed(id) => {
                    this.expanded.remove(id.as_ref());
                }
            }),
            cx.observe(&repl, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, cx| {
                // A commit made in a terminal changes no file that is watched.
                if window.is_window_active() {
                    this.refresh_git(cx);
                    let read = this.learn.update(cx, |learn, cx| learn.refresh(cx));
                    read.detach();
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                window_state::track(window, cx);
                this.main_moved(window, cx);
            }),
            cx.observe_window_appearance(window, |_, window, cx| themes::apply(Some(window), cx)),
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                themes::apply(Some(window), cx);
                this.apply_settings(window, cx);
            }),
            cx.observe_global::<Palette>(|this, cx| this.recolor(cx)),
            cx.observe_global::<Tour>(|_, cx| cx.notify()),
            semantic::on_change(cx, |this, cx| {
                for ix in 0..this.tabs.len() {
                    this.color_heads(ix, cx);
                }
                this.follow_package(cx);
            }),
            cx.observe(&call_hint, |_, _, cx| cx.notify()),
        ];
        let mut events = core::events(cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                match events.recv().await {
                    Ok(event) => {
                        if this
                            .update_in(cx, |this, window, cx| this.app_event(event, window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        })
        .detach();
        cx.set_global(MainWindow(window.window_handle()));
        Self::check_at_start(window, cx);
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| {
                this.quit(&Quit, window, cx);
                false
            })
            .unwrap_or(true)
        });
        let mut workspace = Self {
            project: None,
            opening: false,
            updating: false,
            welcome: cx.new(|cx| Welcome::new(window, cx)),
            home: cx.focus_handle(),
            title: SharedString::default(),
            sidebar: Sidebar::Files,
            search,
            jumps: Jumps::default(),
            folders: BTreeMap::new(),
            expanded: BTreeSet::new(),
            tree,
            naming: None,
            tabs: Vec::new(),
            panes: Panes::new(),
            active: 0,
            previews: BTreeSet::new(),
            preview_focus: cx.focus_handle(),
            closed: None,
            overlay: None,
            panel: Panel::Repl,
            repl,
            packages: cx.new(|cx| Packages::new(systems.clone(), cx)),
            systems,
            profiles,
            testing,
            traces,
            profiler,
            problems,
            problem_box: None,
            rename_box: None,
            git: Rc::default(),
            git_asking: Task::ready(()),
            doc_tip: None,
            call_hint,
            debugger,
            inspector,
            docs,
            chat,
            learn,
            right: Default::default(),
            panel_window: Default::default(),
            breakpoints: BTreeMap::new(),
            binding: BTreeMap::new(),
            mark: None,
            frame_values: None,
            marking: Task::ready(()),
            checks: Checks::default(),
            vim: vim_keys::Keys::new(window, cx),
            chord: Default::default(),
            plugins,
            window: window.window_handle(),
            repls: Default::default(),
            following: Default::default(),
            session: SessionState::Stopped,
            message: SharedString::default(),
            _subscriptions,
        };
        if let Some(root) = project {
            workspace.open_project(root, window, cx);
        }
        workspace.focus_active(window, cx);
        window_state::track(window, cx);
        workspace
    }

    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (wrap, parinfer) = (settings::get(cx).word_wrap, settings::get(cx).parinfer);
        for ix in 0..self.tabs.len() {
            let lisp = self.tabs[ix].dialect.is_some();
            self.tabs[ix].editor.update(cx, |editor, cx| {
                editor.set_soft_wrap(wrap, window, cx);
                editor.set_auto_close(!(lisp && parinfer), window, cx);
            });
            self.dim_trails(ix, cx);
            self.color_heads(ix, cx);
        }
        self.apply_vim(self.tabs.len(), cx);
        for repl in self.all_repls() {
            repl.update(cx, |repl, cx| repl.apply_settings(window, cx));
        }
        self.follow_package(cx);
        self.check_open_files(cx);
        cx.notify();
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(window, cx);
        settings_window::open(cx);
    }

    fn lisp_profiles(&mut self, _: &LispProfiles, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(window, cx);
        settings_window::open_profiles(cx);
    }

    /// Uses a profile for the project, and offers the restart that its options need.
    fn use_profile(&mut self, profile: &UseProfile, window: &mut Window, cx: &mut Context<Self>) {
        let name = profile.0.clone();
        let profiles = self.profiles.read(cx).of_project();
        if profiles.is_none_or(|info| info.chosen == name) {
            return;
        }
        let choose = Request::ChooseProfile { name: name.clone() };
        let sent = self
            .profiles
            .update(cx, |profiles, cx| profiles.send(choose, cx));
        cx.spawn_in(window, async move |this, cx| {
            let done = sent.await;
            let answer = this.update_in(cx, |this, window, cx| {
                if let Err(message) = done {
                    this.fail(message, cx);
                    return None;
                }
                if !this.profiles.read(cx).waits_for_restart() {
                    return None;
                }
                Some(window.prompt(
                    PromptLevel::Info,
                    &format!("Restart Lisp to use {name}?"),
                    Some(
                        "Its options for Lisp and the compiler take effect when Lisp starts. A \
                         restart loses what is only in the REPL, not your files.",
                    ),
                    &["Restart Lisp", "Later"],
                    cx,
                ))
            })?;
            let restart = match answer {
                Some(answer) => answer.await == Ok(0),
                None => false,
            };
            this.update_in(cx, |this, window, cx| {
                if restart {
                    this.restart(&RestartLisp, window, cx)
                }
            })
        })
        .detach_and_log_err(cx);
    }

    fn larger_text(&mut self, _: &LargerText, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.font_size += 1.);
    }

    fn smaller_text(&mut self, _: &SmallerText, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.font_size -= 1.);
    }

    fn toggle_word_wrap(&mut self, _: &ToggleWordWrap, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.word_wrap = !s.word_wrap);
    }

    /// Recolors every editor after the theme changed.
    fn recolor(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.tabs.len() {
            self.tabs[ix].editor.update(cx, |editor, cx| {
                editor.set_highlighter_factory(colors::highlighter_factory(cx), cx)
            });
            self.tabs[ix].heads.redraw();
            self.color_heads(ix, cx);
        }
        for repl in self.all_repls() {
            repl.update(cx, |repl, cx| repl.set_dialect(repl.dialect(), cx));
        }
        cx.notify();
    }

    fn request(
        &mut self,
        request: Request,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Response, &mut Context<Self>) + 'static,
    ) {
        self.request_or(request, cx, |this, reply, cx| match reply {
            Ok(response) => done(this, response, cx),
            Err(message) => this.fail(message, cx),
        });
    }

    /// As `request`, but `done` also gets why the request failed.
    fn request_or(
        &mut self,
        request: Request,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Response, String>, &mut Context<Self>) + 'static,
    ) {
        let reply = core::request(request, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| done(this, reply, cx))
        })
        .detach_and_log_err(cx);
    }

    fn fail(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        let message = message.into();
        self.repl.update(cx, |repl, cx| {
            repl.say(EntryKind::Error, message.clone(), cx)
        });
        self.message = message;
        cx.notify();
    }

    /// The running Lisp's name and version. SBCL gives only its number.
    fn lisp_name(&self, version: &str, cx: &App) -> String {
        let name = self.repl.read(cx).runtime().name();
        if version.starts_with(|c: char| c.is_ascii_digit()) {
            format!("{name} {version}")
        } else {
            version.into()
        }
    }

    fn app_event(&mut self, event: AppEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome
            .update(cx, |welcome, cx| welcome.app_event(&event, cx));
        self.systems
            .update(cx, |systems, cx| systems.app_event(&event, cx));
        self.profiles
            .update(cx, |profiles, cx| profiles.app_event(&event, cx));
        match event {
            AppEvent::Lisp { event } => {
                // Lisp waits for an answer there.
                if matches!(
                    event,
                    Event::Debug(_) | Event::ReadString { .. } | Event::YOrNP { .. }
                ) {
                    self.show_panel(Panel::Repl, cx);
                }
                // The main REPL takes these answers.
                if matches!(event, Event::ReadString { .. } | Event::YOrNP { .. }) {
                    self.show_repl(None, cx);
                }
                // A load that stopped goes on when the debugger closes, and defines more.
                let resumed = matches!(event, Event::DebugReturn { .. });
                if let Event::Debug(stop) = &event {
                    self.unmark(cx);
                    if !stop.stepping {
                        tour::mark(tour::Step::Debug, cx);
                    }
                }
                // A definition run at the REPL may be one that a stopped frame runs.
                let defined =
                    matches!(&event, Event::Output { target: Some(t), .. } if t == "repl-result");
                self.debugger.update(cx, |debugger, cx| {
                    debugger.lisp_event(&event, window, cx);
                    if defined {
                        debugger.code_changed(cx);
                    }
                });
                self.drop_old_mark(cx);
                match event {
                    Event::Channel { channel, message } => {
                        self.channel_message(channel, message, cx)
                    }
                    event => self.repl.update(cx, |repl, cx| repl.lisp_event(event, cx)),
                }
                if resumed {
                    self.check_open_files(cx);
                }
            }
            AppEvent::Status(status) => {
                if let SessionState::Ready { runtime, .. } = &status.session {
                    self.repl.update(cx, |repl, _| repl.set_runtime(*runtime));
                    let sbcl = *runtime == Runtime::Sbcl;
                    self.debugger.update(cx, |debugger, cx| {
                        debugger.set_leaves_frames(sbcl, window, cx)
                    });
                }
                self.follow_project(status.project.as_ref(), window, cx);
                if status.session != self.session {
                    let notice = match &status.session {
                        SessionState::Ready { version, .. } => Some((
                            EntryKind::Notice,
                            format!("{} is ready.", self.lisp_name(version, cx)),
                        )),
                        SessionState::Failed { message } | SessionState::Exited { message } => {
                            self.panel = Panel::Repl;
                            Some((EntryKind::Error, message.clone()))
                        }
                        SessionState::Starting | SessionState::Stopped => None,
                    };
                    if let Some((kind, text)) = notice {
                        self.repl.update(cx, |repl, cx| repl.say(kind, text, cx));
                    }
                    self.session = status.session;
                    semantic::set_ready(self.ready(), cx);
                    self.course_follows_lisp(window, cx);
                    if self.ready() {
                        self.systems
                            .update(cx, |systems, cx| systems.lisp_is_ready(cx));
                        self.send_all_breakpoints(cx);
                        let dialect = self.repl.read(cx).dialect();
                        self.docs
                            .update(cx, |docs, cx| docs.set_dialect(dialect, cx));
                        if self.debugs(cx) {
                            self.plugins.update(cx, |plugins, cx| plugins.fetch(cx));
                        }
                    } else {
                        self.forget_debugging(window, cx);
                    }
                    self.checks.forget();
                    self.track_loaded_files(cx);
                    self.check_open_files(cx);
                }
                cx.notify();
            }
            AppEvent::TaskFinished { task, ok, .. } => {
                // The status bar may still ask for this load.
                if ok && task.starts_with("load ") {
                    self.message = SharedString::default();
                }
                self.code_loaded(cx);
            }
            AppEvent::FilesChanged { paths } => {
                self.compile_outside_changes(&paths, cx);
                self.tell_of_changed_systems(&paths, cx);
                self.files_changed(paths, window, cx);
                self.refresh_git(cx);
            }
            AppEvent::Assistant { event } => self.chat.update(cx, |chat, cx| chat.take(event, cx)),
            AppEvent::TaskOutput { .. } => {}
        }
    }

    fn read_folder(&mut self, path: String, cx: &mut Context<Self>) {
        self.request(
            Request::ListDir { path: path.clone() },
            cx,
            move |this, response, cx| {
                let Response::Dir { entries } = response else {
                    return;
                };
                this.folders.insert(path, entries);
                this.show_folders(cx);
            },
        );
    }

    fn show_folders(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.project.as_ref().map(|p| p.display().to_string()) else {
            return;
        };
        let items = self.items_of(&root);
        self.tree.update(cx, |tree, cx| tree.set_items(items, cx));
        self.mark_active_file(cx);
    }

    /// Selects the active file in the tree, if its folder is open there.
    fn mark_active_file(&self, cx: &mut Context<Self>) {
        let active = self
            .tabs
            .get(self.active)
            .map(|t| SharedString::from(t.path.display().to_string()));
        self.tree.update(cx, |tree, cx| {
            let row = active.and_then(|path| tree.index_of(&path));
            tree.set_selected_index(row, cx);
        });
    }

    fn items_of(&self, folder: &str) -> Vec<TreeItem> {
        let entries = self
            .folders
            .get(folder)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let unnamed = self.naming.as_ref().and_then(|asked| asked.row_in(folder));
        let entries = entries.iter().map(|e| {
            let item = TreeItem::new(e.path.clone(), e.name.clone());
            if e.is_dir {
                item.folder(true)
                    .expanded(self.expanded.contains(&e.path))
                    .children(self.items_of(&e.path))
            } else {
                item
            }
        });
        unnamed.into_iter().chain(entries).collect()
    }

    /// Reads the changed folders again, and the open files that have no edits of their own.
    fn files_changed(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.search(cx));
        let parents: BTreeSet<String> = paths
            .iter()
            .filter_map(|p| Some(Path::new(p).parent()?.display().to_string()))
            .chain(paths.iter().cloned())
            .collect();
        for folder in parents
            .into_iter()
            .filter(|p| self.folders.contains_key(p))
            .collect::<Vec<_>>()
        {
            if Path::new(&folder).is_dir() {
                self.read_folder(folder, cx);
            }
        }
        let mut reloaded = Vec::new();
        for tab in self
            .tabs
            .iter_mut()
            .filter(|t| paths.iter().any(|p| Path::new(p) == t.path))
        {
            let Ok(text) = std::fs::read_to_string(&tab.path) else {
                tab.conflict = Some(Conflict::Deleted);
                tab.changed = true;
                continue;
            };
            if tab.conflict == Some(Conflict::Deleted) {
                tab.changed = tab.editor.read(cx).value() != tab.saved;
            }
            tab.conflict = None;
            if text == tab.saved {
                continue;
            }
            if tab.changed {
                tab.conflict = Some(Conflict::Changed);
                continue;
            }
            tab.saved = text.clone();
            // The file's other tab follows this one.
            if !reloaded.iter().any(|(path, _)| *path == tab.path) {
                edits::set_text(&tab.editor, &text, window, cx);
                reloaded.push((tab.path.clone(), tab.editor.clone()));
            }
        }
        for (_, editor) in reloaded {
            self.follow_editor(&editor, By::Command, window, cx);
        }
        cx.notify();
    }

    fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.tabs.get(self.active).map(|t| t.path.clone()) else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                self.saved_as(&path, &text);
                let editor = self.tabs[self.active].editor.clone();
                edits::set_text(&editor, &text, window, cx);
                self.follow_editor(&editor, By::Command, window, cx);
                cx.notify();
            }
            Err(e) => self.fail(e.to_string(), cx),
        }
    }

    /// Records that the file at `path` has `text` on disk.
    fn saved_as(&mut self, path: &Path, text: &str) {
        for tab in self.tabs.iter_mut().filter(|t| t.path == path) {
            // Typing goes on while the file is written.
            tab.changed = tab.edits.text() != text;
            tab.saved = text.into();
            tab.conflict = None;
        }
    }

    /// Asks what to do with a file that another program changed or deleted.
    fn render_conflict(&self, tab: &FileTab, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let conflict = tab.conflict?;
        let theme = cx.theme();
        let button = |id, label| Button::new(id).small().label(label);
        let row = h_flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_1p5()
            .text_sm()
            .bg(theme.warning.opacity(0.12));
        Some(match conflict {
            Conflict::Changed => row
                .child(div().flex_1().child(format!(
                    "{} changed on disk, and you have unsaved edits.",
                    tab.name()
                )))
                .child(
                    button("reload", "Reload from disk").on_click(
                        cx.listener(|this, _, window, cx| this.reload_from_disk(window, cx)),
                    ),
                )
                .child(button("keep", "Keep my version").on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(path) = this.tabs.get(this.active).map(|t| t.path.clone()) {
                            for ix in this.tabs_of(&path) {
                                this.tabs[ix].conflict = None;
                            }
                        }
                        cx.notify();
                    },
                ))),
            Conflict::Deleted => row
                .child(
                    div()
                        .flex_1()
                        .child(format!("{} was deleted on disk.", tab.name())),
                )
                .child(
                    button("recreate", "Save to recreate it")
                        .on_click(cx.listener(|this, _, window, cx| this.save(&Save, window, cx))),
                )
                .child(
                    button("close-deleted", "Close").on_click(cx.listener(|this, _, _, cx| {
                        if let Some(key) = this.panes.active() {
                            this.drop_tab(key, cx);
                        }
                    })),
                ),
        })
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // The other pane's tab has the text, with its unsaved edits.
        if let Some(ix) = self.tabs_of(&path).first() {
            let saved = self.tabs[*ix].saved.clone();
            return self.add_tab(path, saved, window, cx);
        }
        let reply = core::request(
            Request::ReadFile {
                path: path.display().to_string(),
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            this.update_in(cx, |this, window, cx| match reply {
                Ok(Response::File { content }) => this.add_tab(path, content, window, cx),
                Ok(_) => {}
                Err(message) => this.fail(message, cx),
            })
        })
        .detach_and_log_err(cx);
    }

    fn add_tab(
        &mut self,
        path: PathBuf,
        saved: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_tab_in(self.panes.focused(), path, saved, window, cx);
    }

    /// Shows the file at `path` in a pane. `saved` is its text on disk, for a file that is not
    /// open in either pane.
    fn add_tab_in(
        &mut self,
        pane: usize,
        path: PathBuf,
        saved: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.tabs_of(&path);
        let here = |ix: &&usize| self.panes.of(self.tabs[**ix].editor.entity_id()) == Some(pane);
        if let Some(ix) = open.iter().find(here) {
            return self.show_tab(*ix, window, cx);
        }
        let twin = open.first().map(|ix| &self.tabs[*ix]);
        let edits = match twin {
            Some(twin) => twin.edits.beside(),
            None => Edits::new(saved.clone()),
        };
        let (saved, changed, conflict) = match twin {
            Some(twin) => (twin.saved.clone(), twin.changed, twin.conflict),
            None => (saved, false, None),
        };
        let base = twin.map(|twin| twin.git.base());
        let read_only = self.read_only(&path);
        let dialect = Dialect::of(&path);
        let noted = NotedRanges::default();
        let marks = Rc::new(EditorMarks::default());
        let room = Rc::new(Room::default());
        let workspace = cx.weak_entity();
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language(assist::language_id(dialect))
                .line_number(true)
                .folding(false)
                .indent_guides(false)
                .soft_wrap(settings::get(cx).word_wrap)
                .auto_close(!(dialect.is_some() && settings::get(cx).parinfer))
                .tab_size(TabSize {
                    tab_size: 2,
                    hard_tabs: false,
                })
                .default_value(edits.text().to_string());
            editor.set_readonly(read_only, cx);
            editor.set_highlighter_factory(colors::highlighter_factory(cx), cx);
            editor.set_spacer_provider(Some(room.clone()), cx);
            if let Some(dialect) = dialect {
                let assist = Rc::new(Assist {
                    dialect,
                    package: None,
                    noted: noted.clone(),
                });
                editor.lsp_mut().completion_provider = Some(assist.clone());
                editor.lsp_mut().definition_provider = Some(assist.clone());
                editor.lsp_mut().hover_provider = Some(assist);
                editor.lsp_mut().show_document =
                    Some(navigate::follow_link(workspace, cx.entity_id()));
            }
            if dialect == Some(Dialect::CommonLisp) {
                editor.create_line_decorations_collection(marks.clone(), cx);
                editor.lsp_mut().inlay_hint_provider = Some(marks.clone());
            }
            editor
        });
        let stopped_form = editor.update(cx, |editor, cx| {
            editor.create_range_decorations_collection(Vec::new(), cx)
        });
        let trails = editor.update(cx, |editor, cx| {
            editor.create_decorations_collection(Vec::new(), cx)
        });
        let vim = vim_keys::Editor::new(&editor, cx);
        let heads = Heads::new(&editor, cx);
        let lambdas = Lambdas::new(&editor, cx);
        let git = Changes::new(&editor, cx);
        let _events = [
            cx.subscribe_in(
                &editor,
                window,
                |this, editor, event, window, cx| match event {
                    InputEvent::Change => this.follow_editor(editor, By::User, window, cx),
                    InputEvent::Focus => {
                        this.editor_focused(editor.entity_id(), cx);
                        this.follow_help(this.active, window, cx);
                    }
                    _ => {}
                },
            ),
            // The cursor moves without an event.
            cx.observe_in(&editor, window, |this, editor, window, cx| {
                this.follow_editor(&editor, By::User, window, cx);
            }),
        ];
        let noted_text = editor.read(cx).text().clone();
        self.panes.put(editor.entity_id(), pane, None);
        self.tabs.push(FileTab {
            path,
            editor,
            dialect,
            saved,
            changed,
            noted,
            edits,
            vim,
            noted_text,
            trails,
            trails_for: None,
            line_problems: Vec::new(),
            results: Results::default(),
            heads,
            guides: Rc::default(),
            lambdas,
            git,
            room,
            conflict,
            expansions: Expansions::default(),
            marks,
            stopped_form,
            _events,
        });
        self.read_guides(self.tabs.len() - 1);
        self.mark_notes(self.tabs.len() - 1, cx);
        self.draw_breakpoints(self.tabs.len() - 1, cx);
        self.draw_mark_in(self.tabs.len() - 1, cx);
        if let Some(base) = base {
            self.share_base(self.tabs.len() - 1, base, cx);
        } else {
            self.check_open_files(cx);
            self.refresh_git(cx);
        }
        self.show_tab(self.tabs.len() - 1, window, cx);
    }

    /// Takes in what an editor now has. Call it with [`By::Command`] after a command edits the
    /// text, or Parinfer corrects the edit as if it was typed.
    fn follow_editor(
        &mut self,
        editor: &Entity<EditorState>,
        by: By,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tabs.iter().position(|t| t.editor == *editor) else {
            return;
        };
        let tab = &mut self.tabs[ix];
        let parinfer = tab.dialect.filter(|_| settings::get(cx).parinfer);
        let typed_to = editor.read(cx).cursor();
        let stages = tab.edits.follow(editor, parinfer, by, window, cx);
        self.follow_in_vim(ix, &stages, by, typed_to, cx);
        self.mirror(ix, &stages, window, cx);
        self.edited(ix, stages, cx);
        self.dim_trails(ix, cx);
        self.mark_matches(ix, cx);
        self.follow_help(ix, window, cx);
    }

    /// Makes the edits of a tab in the file's other tab too.
    fn mirror(&mut self, ix: usize, stages: &[Stage], window: &mut Window, cx: &mut Context<Self>) {
        if stages.is_empty() {
            return;
        }
        if let Some(twin) = self.twin(ix) {
            let tab = &mut self.tabs[twin];
            let editor = tab.editor.clone();
            tab.edits.mirror(&editor, stages, window, cx);
            self.follow_in_vim(twin, stages, By::Command, 0, cx);
            self.dim_trails(twin, cx);
        }
    }

    /// Carries over what depends on the text of a file, in both of its tabs.
    fn edited(&mut self, ix: usize, stages: Vec<Stage>, cx: &mut Context<Self>) {
        if stages.is_empty() {
            return;
        }
        let path = self.tabs[ix].path.clone();
        let tabs = self.tabs_of(&path);
        let noted = !self.problems.read(cx).of(&path).is_empty();
        let debugged = self.debugs_file(&path);
        for stage in stages {
            for ix in &tabs {
                self.tabs[*ix].noted_text = Rope::from(stage.after.as_str());
                self.tabs[*ix].results.follow(&stage.spans);
            }
            if noted || debugged {
                let edit = Edit::between(&stage.before, &stage.after);
                if noted {
                    self.problems
                        .update(cx, |problems, _| problems.edited(&path, &edit));
                }
                if debugged {
                    self.carry_debugging(&path, &edit, cx);
                }
            }
        }
        for ix in tabs {
            if noted {
                self.mark_notes(ix, cx);
            }
            self.compare(ix, cx);
            self.make_room(ix, cx);
            self.read_guides(ix);
            let tab = &mut self.tabs[ix];
            tab.expansions.clear();
            tab.changed = tab.edits.text() != tab.saved || tab.conflict == Some(Conflict::Deleted);
        }
        self.problem_box = None;
        self.rename_box = None;
        self.check_soon(path, cx);
        cx.notify();
    }

    fn undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !tab.editor.focus_handle(cx).is_focused(window) {
            return;
        }
        cx.stop_propagation();
        self.undo_step(self.active, redo, false, window, cx);
    }

    /// Takes back one step, or with `whole` one of Vim's commands. Returns false when there is none.
    fn undo_step(
        &mut self,
        ix: usize,
        redo: bool,
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = &mut self.tabs[ix];
        let editor = tab.editor.clone();
        let stages = tab.edits.step(&editor, redo, whole, window, cx);
        if stages.is_empty() {
            return false;
        }
        self.follow_undo_in_vim(ix, &stages, cx);
        self.mirror(ix, &stages, window, cx);
        self.edited(ix, stages, cx);
        self.dim_trails(ix, cx);
        self.mark_matches(ix, cx);
        true
    }

    /// Fades the closing parens Parinfer moves, except on the cursor's line, where it holds them.
    fn dim_trails(&mut self, ix: usize, cx: &mut Context<Self>) {
        let settings = settings::get(cx);
        let on = settings.parinfer && settings.dim_paren_trails;
        let tab = &mut self.tabs[ix];
        let Some(dialect) = tab.dialect.filter(|_| on) else {
            if tab.trails_for.take().is_some() {
                tab.trails.clear(cx);
            }
            return;
        };
        let line = tab.editor.read(cx).cursor_position().line as usize;
        let now = Some((tab.noted_text.clone(), line));
        if tab.trails_for == now {
            return;
        }
        tab.trails_for = now;
        let text = tab.edits.text();
        let refused = tab.edits.refusal().is_some() || !parinfer::accepts(dialect, text);
        let trails = if refused {
            Vec::new()
        } else {
            parinfer::paren_trails(text, &lisp::read(dialect, text))
        };
        let start = tab.noted_text.line_start_offset(line);
        let end = tab.noted_text.line_end_offset(line);
        let faded = HighlightStyle {
            fade_out: Some(0.55),
            ..Default::default()
        };
        let dimmed = trails
            .into_iter()
            .filter(|trail| trail.end <= start || trail.start > end)
            .map(|trail| TextDecoration::new(trail, faded));
        tab.trails.set(dimmed.collect(), cx);
    }

    fn show_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.panes.show(self.tabs[ix].editor.entity_id());
        self.panes_changed(cx);
        self.focus_active(window, cx);
    }

    fn save_tab(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(tab) = self.tabs.iter().find(|t| t.path == path) else {
            return;
        };
        let content = tab.editor.read(cx).value().to_string();
        self.before_save(&path.clone(), content, cx, move |this, content, cx| {
            let write = Request::WriteFile {
                path: path.display().to_string(),
                content: content.clone(),
            };
            this.request(write, cx, move |this, _, cx| {
                this.saved_as(&path, &content);
                this.after_save(&path, cx);
                then(this, cx);
                cx.notify();
            });
        });
    }

    fn save_and_compile(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        self.save_tab(path.clone(), cx, move |this, cx| {
            let saved = this.tabs.iter().find(|t| t.path == path);
            if let Some(text) = saved.map(|t| t.saved.clone()) {
                this.compile_saved(path, text, cx);
            }
            then(this, cx);
        });
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if self.locked(cx) {
            return;
        }
        if let Some(path) = self.tabs.get(self.active).map(|t| t.path.clone()) {
            self.save_and_compile(path, cx, |_, _| {});
        }
    }

    fn close_active(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if app_menu::close_panel(cx) {
            return;
        }
        if let Some(key) = self.panes.active() {
            self.close_file(key, window, cx);
        }
    }

    /// Closes a tab, and asks first when that loses unsaved edits.
    fn close_file(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.position(key) else { return };
        let tab = &self.tabs[ix];
        // The other pane still has the file with its edits.
        if !tab.changed || self.twin(ix).is_some() {
            return self.drop_tab(key, cx);
        }
        let path = tab.path.clone();
        let question = format!("Save the changes to {}?", tab.name());
        let answer = window.prompt(
            PromptLevel::Warning,
            &question,
            Some("Your changes are lost if you do not save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(0) => this.save_and_compile(path, cx, move |this, cx| this.drop_tab(key, cx)),
                Ok(1) => this.drop_tab(key, cx),
                _ => {}
            })
        })
        .detach_and_log_err(cx);
    }

    fn drop_tab(&mut self, key: EntityId, cx: &mut Context<Self>) {
        let Some(ix) = self.position(key) else { return };
        let focus = self.tabs.remove(ix).editor.focus_handle(cx);
        if let Some(overlay) = &mut self.overlay {
            overlay.back.take_if(|back| *back == focus);
        }
        self.closed = Some(focus);
        self.panes.close(key);
        self.panes_changed(cx);
    }

    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_edits("Save changes before quitting?", window, cx, |_, _, cx| {
            cx.quit()
        });
    }

    fn restart(&mut self, _: &RestartLisp, window: &mut Window, cx: &mut Context<Self>) {
        self.repl.update(cx, |repl, cx| {
            repl.say(EntryKind::Notice, "Restarting Lisp…", cx)
        });
        self.forget_debugging(window, cx);
        self.request(Request::RestartSession, cx, |_, _, _| {});
    }

    /// Copies what a bug report needs: versions, the project and the last errors.
    fn copy_diagnostics(&mut self, _: &CopyDiagnostics, _: &mut Window, cx: &mut Context<Self>) {
        let lisp = match &self.session {
            SessionState::Ready { version, .. } => self.lisp_name(version, cx),
            SessionState::Starting => "starting".into(),
            SessionState::Stopped => "stopped".into(),
            SessionState::Failed { message } => format!("failed to start: {message}"),
            SessionState::Exited { message } => format!("exited: {message}"),
        };
        let project = match &self.project {
            Some(root) => {
                let name = root.file_name().unwrap_or(root.as_os_str());
                let managers = self.systems.read(cx).manager_names();
                format!("{} ({managers})", name.to_string_lossy())
            }
            None => "none".into(),
        };
        let system = native_window::system_version();
        let errors = self.repl.read(cx).last_errors(20, cx);
        let errors = match errors.is_empty() {
            true => "none".into(),
            false => errors.join("\n"),
        };
        let version = crate::updates::VERSION;
        let text = format!(
            "ZParen diagnostics\nZParen: {version}\nLisp: {lisp}\nProject: {project}\n\
             System: {system}\n\nRecent errors:\n{errors}"
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.repl.update(cx, |repl, cx| {
            let done = "Diagnostics copied. Paste them into your report.";
            repl.say(EntryKind::Notice, done, cx)
        });
    }

    fn focus_repl(&mut self, _: &FocusRepl, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        let hidden = self.panel != Panel::Repl;
        self.show_panel(Panel::Repl, cx);
        match self.active_focus(cx) {
            Some(focus) if !hidden && !focus.is_focused(window) => focus.focus(window, cx),
            _ => self
                .shown_repl()
                .clone()
                .update(cx, |repl, cx| repl.focus(window, cx)),
        }
    }

    fn compile_file(&mut self, _: &CompileFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.tabs.get(self.active).map(|t| t.path.clone()) else {
            return;
        };
        self.save_tab(path.clone(), cx, move |this, cx| {
            let op = Op::CompileFile {
                path: path.display().to_string(),
                load: true,
            };
            this.run_compiler(path, None, op, cx, |_, _, _| {});
        });
    }

    /// Compiles a file, or the form in `form`, and takes its notes. `done` gets how it went.
    fn run_compiler(
        &mut self,
        path: PathBuf,
        form: Option<RangeInclusive<i64>>,
        op: Op,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Compiled, String>, &mut Context<Self>) + 'static,
    ) {
        self.message = "Compiling…".into();
        let text_of = |this: &Self| {
            let tab = this.tabs.iter().find(|t| t.path == path)?;
            Some(tab.noted_text.to_string())
        };
        let sent = text_of(self);
        self.request_or(Request::Lisp { op }, cx, move |this, response, cx| {
            let reply = match response {
                Ok(Response::Lisp { reply }) => reply,
                Ok(_) => return,
                Err(message) => {
                    this.fail(message.clone(), cx);
                    return done(this, Err(message), cx);
                }
            };
            let Reply::Compiled {
                success,
                notes,
                seconds,
            } = reply
            else {
                return;
            };
            let bad = |n: &Note| matches!(n.severity.as_str(), "error" | "read-error");
            let compiled = Compiled {
                failed: !success || notes.iter().any(bad),
                notes: notes.len(),
            };
            let count = match notes.len() {
                0 => String::new(),
                1 => ", 1 note".into(),
                n => format!(", {n} notes"),
            };
            this.message = format!(
                "{} in {seconds:.2} s{count}",
                if success {
                    "Compiled"
                } else {
                    "Did not compile"
                }
            )
            .into();
            let whole = form.is_none();
            if whole && !notes.is_empty() {
                this.panel = Panel::Problems;
            }
            if whole {
                if let (true, Some(text), Some(dialect)) = (success, &sent, Dialect::of(&path)) {
                    this.checks.compiled_all(path.clone(), dialect, text);
                }
                // The files it depends on may have loaded first.
                this.track_loaded_files(cx);
            }
            this.take_notes(&path, sent.as_deref().unwrap_or_default(), form, notes, cx);
            this.code_compiled(&path, cx);
            done(this, Ok(compiled), cx);
        });
    }

    /// Takes a compile's notes about `sent`, which the user may have edited since.
    fn take_notes(
        &mut self,
        path: &Path,
        sent: &str,
        form: Option<RangeInclusive<i64>>,
        mut notes: Vec<Note>,
        cx: &mut Context<Self>,
    ) {
        let mut form = form;
        let tabs = self.tabs_of(path);
        let now = tabs.first().map(|ix| self.tabs[*ix].noted_text.to_string());
        if let Some(now) = now
            && now != sent
        {
            let edit = Edit::between(sent, &now);
            edit.carry(&mut notes);
            form = form.map(|f| edit.follow(*f.start())..=edit.follow(*f.end()));
        }
        self.problems.update(cx, |problems, cx| {
            problems.compiled(path.into(), form, notes, cx)
        });
        for ix in tabs {
            self.mark_notes(ix, cx);
        }
        cx.notify();
    }

    fn show_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
    }

    fn systems_event(&mut self, event: &SystemsEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SystemsEvent::ShowOutput => self.show_panel(Panel::Output, cx),
            SystemsEvent::Run { form, system } => {
                self.show_repl(None, cx);
                let (systems, system) = (self.systems.downgrade(), system.clone());
                self.repl.update(cx, |repl, cx| {
                    repl.evaluate_then(form.clone(), cx, move |cx| {
                        systems
                            .update(cx, |systems, cx| systems.ran(system, cx))
                            .ok();
                    })
                });
            }
            SystemsEvent::Test(name) => self.test_system(&TestSystem(name.clone()), cx),
            SystemsEvent::Open(path) => self.open_file(path.clone(), window, cx),
            SystemsEvent::Pick(pick) => self.pick_dependency(pick, window, cx),
            SystemsEvent::Edit(edit) => self.edit_dependencies(edit.clone(), window, cx),
            SystemsEvent::Say(kind, text) => self
                .repl
                .update(cx, |repl, cx| repl.say(*kind, text.clone(), cx)),
        }
    }

    /// A changed .asd takes effect when its system loads.
    fn tell_of_changed_systems(&mut self, paths: &[String], cx: &mut Context<Self>) {
        if !settings::get(cx).compile_on_change || !self.ready() {
            return;
        }
        let list = self.systems.read(cx).list();
        let changed = paths.iter().map(Path::new);
        let mut changed = changed.filter_map(|path| Some((path, systems::defined_in(list, path)?)));
        if let Some((path, system)) = changed.next() {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            self.message = format!("{file} changed; Load {} to apply it", system.name).into();
        }
    }

    fn show_output(&mut self, _: &ShowOutput, _: &mut Window, cx: &mut Context<Self>) {
        self.show_panel(Panel::Output, cx);
    }

    fn rescan_systems(&mut self, _: &RescanSystems, _: &mut Window, cx: &mut Context<Self>) {
        self.systems.update(cx, |systems, cx| systems.refresh(cx));
    }

    fn load_system(&mut self, system: &LoadSystem, _: &mut Window, cx: &mut Context<Self>) {
        self.systems
            .update(cx, |systems, cx| systems.load(&system.0, cx));
    }

    fn build_system(&mut self, system: &BuildSystem, _: &mut Window, cx: &mut Context<Self>) {
        self.systems
            .update(cx, |systems, cx| systems.build(&system.0, cx));
    }

    fn show_problems(&mut self, _: &ShowProblems, _: &mut Window, cx: &mut Context<Self>) {
        self.show_panel(Panel::Problems, cx);
    }

    fn clear_repl(&mut self, clear: &ClearRepl, window: &mut Window, cx: &mut Context<Self>) {
        self.shown_repl()
            .clone()
            .update(cx, |repl, cx| repl.clear(clear, window, cx));
    }

    fn clear_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.panel {
            Panel::Repl => self
                .shown_repl()
                .clone()
                .update(cx, |repl, cx| repl.clear(&ClearRepl, window, cx)),
            Panel::Problems => {
                self.problems.update(cx, |problems, cx| problems.clear(cx));
                for ix in 0..self.tabs.len() {
                    self.mark_notes(ix, cx);
                }
            }
            Panel::Output => {
                let tasks = self.systems.read(cx).tasks.clone();
                tasks.update(cx, |tasks, cx| tasks.clear(cx));
            }
            Panel::Tests => self.testing.update(cx, |testing, cx| testing.clear(cx)),
            Panel::Trace => self.traces.update(cx, |traces, cx| traces.clear(cx)),
            Panel::Profile => self.profiler.update(cx, |profiler, cx| profiler.clear(cx)),
        }
        cx.notify();
    }

    /// Marks a tab's code with the compiler's notes about it.
    fn mark_notes(&mut self, ix: usize, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        let notes = self.problems.read(cx).of(&tab.path).to_vec();
        let dialect = tab.dialect.unwrap_or(Dialect::CommonLisp);
        tab.line_problems = tab.editor.update(cx, |editor, cx| {
            let rope = editor.text().clone();
            let text = rope.to_string();
            let reading = lisp::read(dialect, &text);
            let line_problems = inline::line_problems(&rope, &reading, &notes);
            let mut marks: Vec<(Range<usize>, Diagnostic)> = notes
                .iter()
                .filter_map(|note| {
                    let at = lisp::byte_offset(&text, note.location.as_ref()?.offset?);
                    let Range { start, end } = problems::marked(&text, &reading, at, &note.message);
                    let severity = match note.severity.as_str() {
                        "error" | "read-error" => DiagnosticSeverity::Error,
                        "warning" | "style-warning" => DiagnosticSeverity::Warning,
                        _ => DiagnosticSeverity::Info,
                    };
                    let place = rope.offset_to_position(start)..rope.offset_to_position(end);
                    Some((
                        start..end,
                        Diagnostic::new(place, note.message.clone()).with_severity(severity),
                    ))
                })
                .collect();
            // The set is searched by position, so it takes them in order.
            marks.sort_by_key(|(range, mark)| {
                let worst_first = match mark.severity {
                    DiagnosticSeverity::Error => 0,
                    DiagnosticSeverity::Warning => 1,
                    _ => 2,
                };
                (range.start, worst_first)
            });
            // Notes about one place become one mark, in the worst one's color.
            marks.dedup_by(|(next, more), (range, mark)| {
                let same = next == range;
                if same {
                    mark.message = format!("{}\n\n{}", mark.message, more.message).into();
                }
                same
            });
            *tab.noted.borrow_mut() = marks
                .iter()
                .map(|(range, mark)| (range.clone(), mark.message.clone()))
                .collect();
            if let Some(diagnostics) = editor.diagnostics_mut() {
                diagnostics.reset(&rope);
                diagnostics.extend(marks.into_iter().map(|(_, mark)| mark));
            }
            editor.refresh(cx);
            line_problems
        });
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace = cx.entity();
        let theme = cx.theme();
        let column = v_flex()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground);
        let border = theme.border;
        let root = self.project.as_deref().unwrap_or(Path::new(""));
        let name = root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy()
            .into_owned();
        let git = self.git.clone();
        let (row_menu, menu) = (workspace.clone(), workspace.clone());
        let files = tree(&self.tree, move |ix, entry, selected, _, cx| {
            let item = entry.item().clone();
            let icon = match (entry.is_folder(), entry.is_expanded()) {
                (true, true) => IconName::FolderOpen,
                (true, false) => IconName::Folder,
                (false, _) => IconName::File,
            };
            let folder = entry.is_folder();
            let workspace = workspace.clone();
            let state = git.of(&item.id, folder);
            let naming = workspace.read(cx).naming.as_ref();
            let naming = naming.and_then(|asked| asked.input_of(&item.id)).cloned();
            let state = state.filter(|_| naming.is_none());
            ListItem::new(ix)
                .selected(selected)
                .py_0p5()
                .pl(px(14.) * entry.depth() + px(10.))
                .child(
                    h_flex()
                        .gap_2()
                        .child(Icon::new(icon).small())
                        .child(match &naming {
                            Some(input) => files::render_name(&workspace, input).into_any_element(),
                            None => div()
                                .map(|name| match state {
                                    Some(state) => name.text_color(changes::state_color(state, cx)),
                                    None => name,
                                })
                                .child(item.label.clone())
                                .into_any_element(),
                        }),
                )
                .when_some(state, |row, state| {
                    row.suffix(move |_, cx| {
                        let (letter, meaning) = changes::letter(state);
                        div()
                            .id("git")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(changes::state_color(state, cx))
                            .child(if folder { "•" } else { letter })
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(meaning)
                                    .build(window, cx)
                            })
                    })
                })
                .on_click(move |_, window, cx| {
                    if !folder {
                        workspace.update(cx, |this, cx| {
                            this.open_file(PathBuf::from(item.id.as_ref()), window, cx)
                        });
                    }
                })
        })
        .context_menu(move |_, entry, menu, _, cx| {
            let target = (entry.item().id.to_string(), entry.is_folder());
            files::file_menu(&row_menu, Some(target), menu, cx)
        });
        let files = div()
            .id("files")
            .size_full()
            .child(files.text_sm().size_full())
            // The menu gives the focus back to what has it now, not to the tree.
            .capture_any_mouse_down(|event, window, _| {
                if event.button == MouseButton::Right {
                    window.prevent_default();
                }
            })
            .context_menu(move |popup, _, cx| files::file_menu(&menu, None, popup, cx));
        let choice = |id, label: String, side: Sidebar| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected(self.sidebar == side)
        };
        column
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .px_2()
                    .py_1p5()
                    .child(choice("show-files", name, Sidebar::Files).on_click(
                        cx.listener(|this, _, window, cx| this.show_files(&ShowFiles, window, cx)),
                    ))
                    .child(
                        choice("show-search", "Search".into(), Sidebar::Search).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.search_project(&SearchProject, window, cx)
                            }),
                        ),
                    )
                    .when(self.systems.read(cx).has_dependencies(), |row| {
                        row.child(
                            choice("show-packages", "Packages".into(), Sidebar::Packages)
                                .tooltip("What the project depends on")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.show_packages(&ShowPackages, window, cx)
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(self.sidebar == Sidebar::Files, |row| {
                        row.child(self.render_file_buttons(cx))
                    }),
            )
            .child(match self.sidebar {
                Sidebar::Files => div().flex_1().min_h_0().child(files).into_any_element(),
                Sidebar::Search => div()
                    .flex_1()
                    .min_h_0()
                    .child(self.search.clone())
                    .into_any_element(),
                Sidebar::Packages => div()
                    .flex_1()
                    .min_h_0()
                    .child(self.packages.clone())
                    .into_any_element(),
            })
            .when(self.systems.read(cx).able(), |column| {
                column.child(
                    div()
                        .flex_none()
                        .h(relative(0.4))
                        .border_t_1()
                        .border_color(border)
                        .child(self.systems.clone()),
                )
            })
    }

    fn render_pane(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let focused = self.panes.focused() == pane;
        let shown = self.panes.all()[pane].shown;
        let theme = cx.theme();
        let view = v_flex().id(("pane", pane)).size_full().bg(theme.background);
        let Some(active) = shown.and_then(|key| self.tabs.get(self.position(key)?)) else {
            return view
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(render_first_keys(cx));
        };
        let bar = self.render_tabs(pane, cx).into_any_element();
        let over = self.render_over_editor(pane, active, cx);
        let line_ends = self.render_line_ends(active, cx);
        let changes = self.render_changes(active, cx);
        let workspace = cx.weak_entity();
        let blocks = self.render_blocks(active, cx);
        let guides = settings::get(cx).indent_guides.then(|| {
            let state = active.editor.read(cx);
            let cursor = lisp::char_offset(&state.value(), state.cursor()) as usize;
            guides::render(&active.editor, active.guides.clone(), cursor, cx)
        });
        let lambdas = active.lambdas.render(&active.editor, cx);
        let tip = self.doc_tip.as_ref().filter(|_| focused);
        let doc_tip = tip.and_then(|tip| tip.render(&active.editor, cx));
        let vim_cursor =
            self.vim
                .render_cursor(&active.editor, &active.edits, &active.vim, window, cx);
        let conflict = focused.then(|| self.render_conflict(active, cx)).flatten();
        let editor = active.editor.clone();
        view.child(bar)
            .children(conflict)
            .child(
                div()
                    .key_context("FileEditor")
                    .capture_any_mouse_down(cx.listener(move |this, event, window, cx| {
                        if this.panes.active() != Some(editor.entity_id()) {
                            this.editor_focused(editor.entity_id(), cx);
                            // A click left of the lines does not reach the editor.
                            this.focus_active(window, cx);
                        }
                        this.click_gutter(event, window, cx);
                    }))
                    .capture_action(cx.listener(Self::enter))
                    .capture_action(cx.listener(|this, _: &Undo, window, cx| {
                        this.undo(false, window, cx);
                    }))
                    .capture_action(cx.listener(|this, _: &Redo, window, cx| {
                        this.undo(true, window, cx);
                    }))
                    .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                        if this.problem_box.is_some() {
                            this.close_problem_box(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        Editor::new(&active.editor)
                            .h_full()
                            .appearance(false)
                            .readonly(self.read_only(&active.path))
                            .aria_label(format!("{} source", active.name()))
                            .context_menu(move |menu, _, cx| {
                                let this = workspace.upgrade();
                                this.map_or(menu, |this| this.read(cx).context_menu(cx))
                            }),
                    )
                    .children(changes)
                    .children(guides)
                    .children(lambdas)
                    .children(vim_cursor)
                    .child(line_ends)
                    .child(blocks)
                    .children(focused.then(|| self.render_problem_box(cx)).flatten())
                    .children(focused.then(|| self.render_rename_box(cx)).flatten())
                    .children(doc_tip)
                    .children(over),
            )
            .children(focused.then(|| self.vim.render_prompt(cx)).flatten())
    }

    fn render_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let count = self.problems.read(cx).count();
        let tasks = self.systems.read(cx).tasks.clone();
        let (testing, traces) = (self.testing.read(cx), self.traces.read(cx));
        let profiler = self.profiler.read(cx);
        let badge = |count: usize| {
            div()
                .px_1p5()
                .rounded_full()
                .bg(theme.muted)
                .text_xs()
                .child(count.to_string())
        };
        let panels = self.panels(cx);
        let tab = |panel: &Panel| {
            let (label, busy, count) = match panel {
                Panel::Repl => ("REPL", false, 0),
                Panel::Problems => ("Problems", false, count),
                Panel::Output => ("Output", tasks.read(cx).any_running(), 0),
                Panel::Tests => ("Tests", testing.is_running(), testing.failed() as usize),
                Panel::Trace => ("Trace", false, traces.traced()),
                Panel::Profile => ("Profile", profiler.is_running(), 0),
            };
            let failed = *panel == Panel::Tests;
            Tab::new()
                .label(label)
                .when(busy, |tab| {
                    tab.suffix(div().size_1p5().rounded_full().bg(theme.warning))
                })
                .when(!busy && count > 0, |tab| {
                    tab.suffix(badge(count).when(failed, |b| b.text_color(theme.danger)))
                })
        };
        let tabs: Vec<_> = panels.iter().map(tab).collect();
        let shown = panels.iter().position(|panel| *panel == self.panel);
        let (name, empty) = match self.panel {
            Panel::Output => ("Clear Output", !tasks.read(cx).can_clear()),
            Panel::Repl => ("Clear REPL", false),
            Panel::Problems => ("Clear Problems", count == 0),
            Panel::Tests => ("Clear Test Results", !testing.can_clear()),
            Panel::Trace => ("Clear Trace", !traces.can_clear()),
            Panel::Profile => ("Clear Profile", !profiler.can_clear()),
        };
        let clear = Button::new("clear-panel")
            .ghost()
            .xsmall()
            .label("Clear")
            .tooltip(name)
            .disabled(empty)
            .on_click(cx.listener(|this, _, window, cx| this.clear_panel(window, cx)));
        let stopped = self.panel == Panel::Repl && self.debugger.read(cx).is_open();
        let close_debugger = stopped.then(|| {
            Button::new("close-debugger")
                .ghost()
                .xsmall()
                .label("Close Debugger")
                .tooltip("Return every stopped thread to its top level")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.debugger
                        .update(cx, |debugger, cx| debugger.close_all(cx))
                }))
        });
        let new_repl = (self.panel == Panel::Repl && self.debugs(cx)).then(|| {
            Button::new("new-repl")
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .tooltip("New REPL, in a thread of its own")
                .disabled(!self.ready())
                .on_click(cx.listener(|this, _, window, cx| this.new_repl(&NewRepl, window, cx)))
        });
        let bar = TabBar::new("panels")
            .selected_index(shown.unwrap_or(0))
            .children(tabs)
            .suffix(
                h_flex()
                    .px_2()
                    .gap_1()
                    .children(close_debugger)
                    .children(new_repl)
                    .child(clear),
            )
            .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                let panel = panels[*ix];
                this.show_tool(panel, cx);
                if panel == Panel::Repl {
                    let repl = this.shown_repl().clone();
                    repl.update(cx, |repl, cx| repl.focus(window, cx));
                }
            }));
        let body = match self.panel {
            Panel::Repl if stopped => h_resizable("repl-and-debugger")
                .child(resizable_panel().child(self.render_repls(cx)))
                .child(resizable_panel().child(self.debugger.clone()))
                .into_any_element(),
            Panel::Repl => self.render_repls(cx).into_any_element(),
            Panel::Problems => self.problems.clone().into_any_element(),
            Panel::Output => tasks.into_any_element(),
            Panel::Tests => self.testing.clone().into_any_element(),
            Panel::Trace => self.traces.clone().into_any_element(),
            Panel::Profile => self.profiler.clone().into_any_element(),
        };
        v_flex().size_full().child(bar).child(
            div()
                .flex_1()
                .min_h_0()
                .when(self.panel != Panel::Repl, |area| {
                    area.track_focus(&self.home)
                })
                .child(body),
        )
    }

    /// Whether Parinfer corrects the file, and why not when it refuses the text.
    fn render_parinfer(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let tab = self.tabs.get(self.active)?;
        if tab.dialect.is_none() || !settings::get(cx).parinfer {
            return None;
        }
        Some(match tab.edits.refusal() {
            None => div().child("Parinfer: smart"),
            Some(refusal) => div()
                .text_color(cx.theme().danger)
                .child(format!("Parinfer: smart · {}", refusal.message)),
        })
    }

    fn render_status(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let busy = self.all_repls().iter().any(|repl| repl.read(cx).busy());
        let (color, state) = match &self.session {
            SessionState::Stopped => (theme.muted_foreground, "Lisp is not running".to_string()),
            SessionState::Starting => (theme.warning, "Starting Lisp…".to_string()),
            SessionState::Ready { version, .. } if busy => (
                theme.warning,
                format!("{} · running", self.lisp_name(version, cx)),
            ),
            SessionState::Ready { version, .. } => (theme.success, self.lisp_name(version, cx)),
            SessionState::Failed { .. } => (theme.danger, "Lisp did not start".to_string()),
            SessionState::Exited { .. } => (theme.danger, "Lisp ended".to_string()),
        };
        let place = self.tabs.get(self.active).map(|tab| {
            let at = tab.editor.read(cx).cursor_position();
            format!("Ln {}, Col {}", at.line + 1, at.character + 1)
        });
        let tab = self.tabs.get(self.active);
        let (vim_mode, message) = match self.shown_repl().read(cx).vim_status(window, cx) {
            Some((mode, message)) => (Some(mode), message),
            None => {
                let mode = tab.and_then(|tab| self.vim.render_mode(&tab.vim, cx));
                (mode.map(|m| m.into_any_element()), self.message.clone())
            }
        };
        // Lisp's errors can have many lines. The REPL shows them in full.
        let message: Vec<&str> = message.split_whitespace().collect();
        let message = div().max_w(px(560.)).truncate().child(message.join(" "));
        StatusBar::new()
            .left(
                h_flex()
                    .gap_2()
                    .child(div().size_2().rounded_full().bg(color))
                    .child(state),
            )
            .left(
                h_flex()
                    .gap_2()
                    .children(vim_mode)
                    .children(self.render_parinfer(cx)),
            )
            .left(self.chord.shown.clone())
            .left(message)
            .left(
                self.call_hint
                    .read(cx)
                    .render(cx)
                    .map_or(Empty.into_any_element(), |h| h.into_any_element()),
            )
            .right(place.unwrap_or_default())
    }

    /// The columns of a project, or the ways to open one.
    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if self.project.is_none() {
            // While the core opens a project, the other choices do not flash by.
            let welcome = (!self.opening).then(|| self.welcome.clone());
            return div()
                .track_focus(&self.home)
                .flex_1()
                .min_h_0()
                .children(welcome);
        }
        let docked = self.sides(cx).filter(|_| self.docks(cx));
        let docked = docked.map(|sides| sides.render(cx));
        div().flex_1().min_h_0().child(
            h_resizable("columns")
                .child(
                    resizable_panel()
                        .size(px(230.))
                        .size_range(px(150.)..px(480.))
                        .visible(!settings::get(cx).sidebar_hidden)
                        .child(self.render_sidebar(cx)),
                )
                .child(
                    resizable_panel().child(
                        v_resizable("rows")
                            .child(resizable_panel().child(self.render_editor(window, cx)))
                            .child(
                                resizable_panel()
                                    .size(px(280.))
                                    .size_range(px(120.)..px(900.))
                                    .child(self.render_panel(cx)),
                            ),
                    ),
                )
                .when_some(docked, |columns, view| {
                    columns.child(
                        resizable_panel()
                            .size(px(360.))
                            .size_range(px(220.)..px(900.))
                            .child(view),
                    )
                }),
        )
    }
}

/// The keys to know first, where no file is open.
fn render_first_keys(cx: &App) -> impl IntoElement + use<> {
    let key = |action: &dyn Action| shortcuts::key_of(action, cx).unwrap_or_default();
    let rows = [
        (key(&EvaluateForm), "Evaluate form"),
        (key(&CompileForm), "Compile form"),
        (key(&CompileFile), "Compile and load file"),
        (key(&ExpandMacro), "Macroexpand"),
        (key(&FindDefinition), "Go to definition"),
        (key(&Describe), "Describe symbol"),
        (key(&GoToFile), "Open file"),
        (key(&CommandPalette), "Commands"),
    ];
    let theme = cx.theme();
    v_flex()
        .gap_2()
        .text_sm()
        .child(
            div()
                .pb_1()
                .text_3xl()
                .text_center()
                .text_color(theme.link)
                .child("λ"),
        )
        .children(rows.map(|(key, what)| {
            let key = div()
                .px_1p5()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_xs()
                .child(key);
            h_flex()
                .gap_3()
                .child(h_flex().w(px(90.)).justify_end().child(key))
                .child(div().w(px(150.)).child(what))
        }))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title: SharedString = self
            .project
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or("ZParen".into(), |n| n.to_string_lossy().into_owned().into());
        if let Some(closed) = self.closed.take() {
            let had = |f: FocusHandle| f == closed || f == self.preview_focus;
            if window.focused(cx).is_none_or(had) {
                self.focus_active(window, cx);
            }
        }
        if title != self.title {
            window.set_window_title(&title);
            self.title = title.clone();
        }
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::choose_project))
            .on_action(cx.listener(Self::open_recent))
            .on_action(cx.listener(Self::clear_recent))
            .on_action(cx.listener(Self::new_project))
            .on_action(cx.listener(Self::close_project))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::close_active))
            .on_action(cx.listener(Self::evaluate_form))
            .on_action(cx.listener(Self::evaluate_last_form))
            .on_action(cx.listener(Self::expand_macro))
            .on_action(cx.listener(Self::expand_all_macros))
            .on_action(cx.listener(Self::load_file))
            .on_action(cx.listener(Self::describe))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::toggle_changes))
            .on_action(cx.listener(Self::split))
            .on_action(cx.listener(Self::join_panes))
            .on_action(cx.listener(Self::first_pane))
            .on_action(cx.listener(Self::second_pane))
            .on_action(cx.listener(Self::toggle_preview))
            .on_action(cx.listener(Self::move_to_other_pane))
            .on_action(cx.listener(Self::go_to_file))
            .on_action(cx.listener(Self::go_to_definition_in_file))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::show_shortcuts))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::clear_repl))
            .on_action(cx.listener(Self::compile_form))
            .on_action(cx.listener(Self::compile_file))
            .on_action(cx.listener(Self::focus_repl))
            .on_action(cx.listener(Self::interrupt))
            .on_action(cx.listener(Self::find_definition))
            .on_action(cx.listener(Self::find_references))
            .on_action(cx.listener(Self::rename_symbol))
            .on_action(cx.listener(Self::next_problem))
            .on_action(cx.listener(Self::show_problems))
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::go_forward))
            .on_action(cx.listener(Self::search_project))
            .on_action(cx.listener(Self::show_files))
            .on_action(cx.listener(Self::reindent))
            .on_action(cx.listener(Self::structure))
            .on_action(cx.listener(Self::restart))
            .on_action(cx.listener(Self::inspect_symbol))
            .on_action(cx.listener(Self::toggle_inspector))
            .on_action(cx.listener(Self::show_name_docs))
            .on_action(cx.listener(Self::toggle_docs))
            .on_action(cx.listener(Self::toggle_assistant))
            .on_action(cx.listener(Self::explain_code))
            .on_action(cx.listener(Self::review_code))
            .on_action(cx.listener(Self::ask_about_code))
            .on_action(cx.listener(Self::toggle_learn))
            .on_action(cx.listener(Self::move_panel))
            .on_action(cx.listener(Self::continue_course))
            .on_action(cx.listener(Self::new_course))
            .on_action(|_: &ShowTour, _, cx| tour::open(cx))
            .on_action(cx.listener(Self::copy_diagnostics))
            .on_action(cx.listener(Self::check_for_updates))
            .on_action(cx.listener(Self::next_side))
            .on_action(cx.listener(Self::previous_side))
            .on_action(cx.listener(Self::toggle_breakpoint))
            .on_action(cx.listener(|this, _: &StepInto, _, cx| {
                this.step(Step::Into, cx);
            }))
            .on_action(cx.listener(|this, _: &StepOver, _, cx| {
                this.step(Step::Over, cx);
            }))
            .on_action(cx.listener(|this, _: &StepOut, _, cx| {
                this.step(Step::Out, cx);
            }))
            .on_action(cx.listener(|this, _: &StepContinue, _, cx| {
                this.step(Step::Continue, cx);
            }))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::lisp_profiles))
            .on_action(cx.listener(Self::use_profile))
            .on_action(cx.listener(Self::larger_text))
            .on_action(cx.listener(Self::smaller_text))
            .on_action(cx.listener(Self::toggle_word_wrap))
            .on_action(cx.listener(Self::show_output))
            .on_action(cx.listener(|this, _: &ShowTests, _, cx| this.show_tool(Panel::Tests, cx)))
            .on_action(cx.listener(|this, _: &ShowTrace, _, cx| this.show_tool(Panel::Trace, cx)))
            .on_action(
                cx.listener(|this, _: &ShowProfile, _, cx| this.show_tool(Panel::Profile, cx)),
            )
            .on_action(cx.listener(Self::run_tests))
            .on_action(cx.listener(|this, system: &TestSystem, _, cx| this.test_system(system, cx)))
            .on_action(cx.listener(Self::toggle_trace))
            .on_action(cx.listener(Self::new_repl))
            .on_action(cx.listener(Self::run_plugin))
            .on_action(cx.listener(Self::reload_plugins))
            .on_action(cx.listener(Self::choose_package))
            .on_action(cx.listener(Self::search_history))
            .on_action(cx.listener(|this, _: &UntraceAll, _, cx| {
                this.traces.update(cx, |traces, cx| traces.untrace_all(cx))
            }))
            .on_action(cx.listener(Self::profile_form))
            .on_action(cx.listener(Self::toggle_profiling))
            .on_action(cx.listener(Self::disassemble))
            .on_action(cx.listener(Self::rescan_systems))
            .on_action(cx.listener(Self::load_system))
            .on_action(cx.listener(Self::show_packages))
            .on_action(cx.listener(Self::install_dependencies))
            .on_action(cx.listener(Self::build_system))
            .on_action(cx.listener(Self::quit))
            .child(self.render_title_bar(cx))
            .child(self.render_body(window, cx))
            .child(self.render_status(window, cx))
            .children(tour::render(cx))
            .children(self.render_overlay(cx))
    }
}
