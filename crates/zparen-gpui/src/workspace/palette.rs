//! What opens over the window: the palette, and the list of keys.

use super::*;
use crate::course::Course;
use crate::palette::{Choice, Item, Mode, Palette, PaletteEvent};
use crate::settings::Appearance;
use crate::shortcuts::{self, Shortcuts};
use crate::{learn, lisp_profiles};
use gpui_kit::component::FocusTrapElement as _;

/// The folders under the project's own that Go to File looks in, and when it has enough files.
const DEPTH: usize = 6;
const ENOUGH: usize = 3000;

actions!(overlay, [CloseOverlay]);

pub(super) fn key_bindings() -> [KeyBinding; 2] {
    // An input would take Escape for itself.
    ["Overlay", "Overlay > Input"].map(|at| KeyBinding::new("escape", CloseOverlay, Some(at)))
}

pub(super) struct Overlay {
    view: AnyView,
    /// The mode of the palette. None for the list of keys.
    mode: Option<Mode>,
    trap: FocusHandle,
    /// What had the focus before.
    pub(super) back: Option<FocusHandle>,
    _events: Option<Subscription>,
}

impl Overlay {
    pub(super) fn shows(&self, view: EntityId) -> bool {
        self.view.entity_id() == view
    }
}

impl Workspace {
    pub(super) fn open_overlay<V: Render + Focusable>(
        &mut self,
        view: Entity<V>,
        mode: Option<Mode>,
        events: Option<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let back = match self.overlay.take() {
            Some(open) => open.back,
            None => window.focused(cx),
        };
        view.focus_handle(cx).focus(window, cx);
        // The command may come from the panel's own window.
        if !window.is_window_active() {
            window.activate_window();
        }
        self.overlay = Some(Overlay {
            view: view.into(),
            mode,
            trap: cx.focus_handle(),
            back,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(overlay) = self.overlay.take() {
            match overlay.back {
                Some(focus) => focus.focus(window, cx),
                None => self.focus_active(window, cx),
            }
            cx.notify();
        }
    }

    pub(super) fn open_palette(
        &mut self,
        mode: Mode,
        items: Vec<Item>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Palette> {
        let palette = cx.new(|cx| Palette::new(mode, items, window, cx));
        let events = cx.subscribe_in(&palette, window, |this, _, event, window, cx| {
            let PaletteEvent::Chosen(item) = event;
            this.close_overlay(window, cx);
            this.choose(&item.choice, window, cx);
        });
        self.open_overlay(palette.clone(), Some(mode), Some(events), window, cx);
        palette
    }

    fn choose(&mut self, choice: &Choice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            Choice::Run(action) => window.dispatch_action(action.boxed_clone(), cx),
            Choice::Set(change) => settings::update(cx, *change),
            Choice::Package(name) => self.set_package(name.clone(), cx),
            Choice::Open(path) => {
                self.remember_place(cx);
                self.open_file(path.clone(), window, cx);
            }
            Choice::GoTo(at) => {
                if let Some(path) = self.tabs.get(self.active).map(|t| t.path.clone()) {
                    self.go_to(path, Place::Offset(*at as i64), window, cx);
                }
            }
        }
    }

    pub(super) fn show_shortcuts(
        &mut self,
        _: &ShowShortcuts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has = shortcuts::Has {
            common_lisp: self.debugs(cx),
            sbcl: self.on_sbcl(cx),
            disassembles: self.disassembles(cx),
        };
        let plugins = self.plugins.read(cx).commands().to_vec();
        let view = cx.new(|cx| Shortcuts::new(has, &plugins, window, cx));
        self.open_overlay(view, None, None, window, cx);
    }

    pub(super) fn command_palette(
        &mut self,
        _: &CommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.commands(cx);
        self.open_palette(Mode::Commands, items, window, cx);
    }

    pub(super) fn go_to_file(&mut self, _: &GoToFile, w: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.project.clone() else {
            return;
        };
        let palette = self
            .open_palette(Mode::Files, Vec::new(), w, cx)
            .downgrade();
        cx.spawn(async move |this, cx| {
            let mut files = Vec::new();
            let mut left = vec![(root.display().to_string(), true, 0)];
            while let Some((path, folder, depth)) = left.pop() {
                if !folder {
                    files.push(PathBuf::from(path));
                    continue;
                }
                if depth > DEPTH || files.len() > ENOUGH {
                    continue;
                }
                let list = Request::ListDir { path };
                let reply = this.update(cx, |_, cx| core::request(list, cx))?.await;
                if let Ok(Response::Dir { entries }) = reply {
                    let entries = entries.into_iter().rev();
                    left.extend(entries.map(|e| (e.path, e.is_dir, depth + 1)));
                }
            }
            let item = |path: PathBuf| Item {
                label: path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .display()
                    .to_string()
                    .into(),
                hint: SharedString::default(),
                choice: Choice::Open(path),
            };
            let items = files.into_iter().map(item).collect();
            palette.update(cx, |palette, cx| palette.set_items(items, cx))
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn go_to_definition_in_file(
        &mut self,
        _: &GoToDefinitionInFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let text = Text::new(tab.edits.text());
        let found = tab.dialect.map(|d| source_tree::definitions(d, &text));
        let item = |d: source_tree::Definition| Item {
            label: d.name.into(),
            hint: d.kind.into(),
            choice: Choice::GoTo(d.at),
        };
        let items = found.unwrap_or_default().into_iter().map(item).collect();
        self.open_palette(Mode::Definitions, items, window, cx);
    }

    /// The commands of the palette. Those of a part that is not there now are left out.
    fn commands(&self, cx: &App) -> Vec<Item> {
        let tab = self.tabs.get(self.active);
        let (file, split) = (tab.is_some(), self.panes.all().len() > 1);
        let markdown = tab.is_some_and(|t| crate::preview::is_markdown(&t.path));
        let changes = tab.is_some_and(|t| t.git.shown());
        let now = settings::get(cx);
        let run = |label: &str, action: Box<dyn Action>| Item {
            label: label.to_string().into(),
            hint: shortcuts::key_of(action.as_ref(), cx)
                .unwrap_or_default()
                .into(),
            choice: Choice::Run(action),
        };
        let set = |label: String, change: fn(&mut Settings)| Item {
            label: label.into(),
            hint: SharedString::default(),
            choice: Choice::Set(change),
        };
        let or = |now: bool, yes: &'static str, no: &'static str| if now { yes } else { no };
        let mut all = vec![
            run("Open Project…", Box::new(OpenProject)),
            run("New Project…", Box::new(NewProject)),
            run("Go to File…", Box::new(GoToFile)),
        ];
        if file {
            all.push(run(
                "Go to Definition in File…",
                Box::new(GoToDefinitionInFile),
            ));
        }
        all.push(run("Search in Project", Box::new(SearchProject)));
        let sidebar = or(now.sidebar_hidden, "Show Sidebar", "Hide Sidebar");
        all.push(run(sidebar, Box::new(ToggleSidebar)));
        if markdown {
            all.push(run("Toggle Markdown Preview", Box::new(TogglePreview)));
        }
        all.extend([
            run("Toggle Word Wrap", Box::new(ToggleWordWrap)),
            run("Go Back", Box::new(GoBack)),
            run("Go Forward", Box::new(GoForward)),
        ]);
        if self.project.is_some() {
            all.push(run("Close Project", Box::new(CloseProject)));
        }
        if file {
            let changes = or(
                changes,
                "Hide Changes Since Last Commit",
                "Show Changes Since Last Commit",
            );
            let splitting = or(split, "Go to the Other Pane", "Split Editor Right");
            all.extend([
                run("Save File", Box::new(Save)),
                run(changes, Box::new(ToggleChanges)),
                run(splitting, Box::new(SplitEditor)),
            ]);
            if split {
                all.push(run(
                    "Move File to the Other Pane",
                    Box::new(MoveToOtherPane),
                ));
                all.push(run("Join Editor Panes", Box::new(JoinPanes)));
            }
            all.push(run("Compile and Load File", Box::new(CompileFile)));
            all.extend(structural::COMMANDS.iter().map(|entry| {
                let label = format!("Structure: {}", entry.name);
                run(&label, Box::new(Structure(entry.command)))
            }));
        }
        all.extend([
            run("Restart Lisp", Box::new(RestartLisp)),
            run("Settings…", Box::new(OpenSettings)),
            run("Interrupt Lisp", Box::new(Interrupt)),
            run("Clear REPL", Box::new(ClearRepl)),
            run("Search REPL History", Box::new(SearchHistory)),
        ]);
        if self.debugs(cx) {
            all.push(run("Toggle Inspector", Box::new(ToggleInspector)));
        }
        all.push(run("Toggle Documentation", Box::new(ToggleDocs)));
        all.push(run("Getting Started", Box::new(ShowTour)));
        all.push(run("Check for Updates…", Box::new(CheckForUpdates)));
        all.push(run(
            "Copy Diagnostics for a Report",
            Box::new(CopyDiagnostics),
        ));
        if self.teaches(cx) {
            // The course opened last, and a new one, can be in either language.
            let (toggle, go_on, new) = match learn::taught(cx) {
                Course::Lisp => (
                    "Toggle Learn Lisp",
                    "Continue Lisp Course",
                    "New Lisp Course Project…",
                ),
                Course::Scheme => (
                    "Toggle Learn Scheme",
                    "Continue Course",
                    "New Course Project…",
                ),
            };
            all.extend([
                run(toggle, Box::new(ToggleLearn)),
                run(go_on, Box::new(ContinueCourse)),
                run(new, Box::new(NewCourse)),
            ]);
        }
        all.push(run("Toggle AI Assistant", Box::new(ToggleAssistant)));
        if let Some(label) = self.move_panel_label(cx) {
            all.push(run(label, Box::new(MovePanel)));
        }
        all.extend([
            run("Explain Code", Box::new(ExplainCode)),
            run("Review and Fix Code", Box::new(ReviewCode)),
            run("Ask Assistant About Code…", Box::new(AskAboutCode)),
        ]);
        for panel in self.panels(cx) {
            match panel {
                Panel::Tests => all.push(run("Run Tests", Box::new(RunTests))),
                Panel::Repl if self.debugs(cx) => all.extend([
                    run("New REPL in Its Own Thread", Box::new(NewRepl)),
                    run("Change the REPL's Package…", Box::new(ChoosePackage)),
                ]),
                Panel::Trace => {
                    all.push(run("Show Traced Calls", Box::new(ShowTrace)));
                    if self.traces.read(cx).traced() > 0 {
                        all.push(run("Untrace All Functions", Box::new(UntraceAll)));
                    }
                }
                Panel::Profile => {
                    let label = or(
                        self.profiler.read(cx).profiles_all(),
                        "Stop Profiling and Report",
                        "Start Profiling Every Thread",
                    );
                    all.push(run(label, Box::new(ToggleProfiling)));
                }
                _ => {}
            }
        }
        let systems = self.systems.read(cx);
        if systems.able() {
            all.push(run("Rescan Systems", Box::new(RescanSystems)));
        }
        if systems.has_dependencies() {
            all.extend([
                run("Show Packages", Box::new(ShowPackages)),
                run("Install Dependencies", Box::new(InstallDependencies)),
            ]);
        }
        if let Some(info) = self.profiles.read(cx).of_project() {
            let others = lisp_profiles::all(info).filter(|p| p.name != info.chosen);
            all.extend(others.map(|p| {
                let label = format!("Use Profile: {}", p.name);
                run(&label, Box::new(UseProfile(p.name.clone())))
            }));
            all.push(run("Lisp Profiles…", Box::new(LispProfiles)));
        }
        for system in systems.list() {
            let name = &system.name;
            all.extend([
                run(
                    &format!("Load System: {name}"),
                    Box::new(LoadSystem(name.clone())),
                ),
                run(
                    &format!("Test System: {name}"),
                    Box::new(TestSystem(name.clone())),
                ),
                run(
                    &format!("Build Executable: {name}"),
                    Box::new(BuildSystem(name.clone())),
                ),
            ]);
        }
        let plugins = self.plugins.read(cx);
        all.extend(plugins.commands().iter().map(|command| {
            let keys = command.key().or_else(|| command.emacs());
            Item {
                label: command.title.clone().into(),
                hint: keys.unwrap_or_default().into(),
                choice: Choice::Run(Box::new(RunPlugin(command.id.clone()))),
            }
        }));
        if plugins.running() {
            all.push(run("Reload Plugins", Box::new(ReloadPlugins)));
        }
        let able = |on: bool, what: &str| format!("{} {what}", or(on, "Disable", "Enable"));
        let theme = match now.appearance {
            Appearance::Dark => "Theme: Light",
            Appearance::Light => "Theme: System",
            Appearance::System => "Theme: Dark",
        };
        all.extend([
            set(able(now.vim, "Vim Keybindings"), |s| s.vim = !s.vim),
            set(able(now.emacs, "Emacs Key Sequences"), |s| {
                s.emacs = !s.emacs
            }),
            set(able(now.parinfer, "Parinfer"), |s| s.parinfer = !s.parinfer),
            set(theme.into(), |s| {
                s.appearance = match s.appearance {
                    Appearance::Dark => Appearance::Light,
                    Appearance::Light => Appearance::System,
                    Appearance::System => Appearance::Dark,
                }
            }),
            run("Increase Font Size", Box::new(LargerText)),
            run("Decrease Font Size", Box::new(SmallerText)),
            run("Keyboard Shortcuts", Box::new(ShowShortcuts)),
        ]);
        all
    }

    pub(super) fn render_overlay(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let overlay = self.overlay.as_ref()?;
        let from_top = match overlay.mode {
            Some(_) => relative(0.12),
            None => relative(0.08),
        };
        let view = div()
            .id("overlay-view")
            .occlude()
            .flex()
            .justify_center()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(overlay.view.clone());
        let behind = div()
            .key_context("Overlay")
            .absolute()
            .inset_0()
            .occlude()
            .bg(cx.theme().overlay)
            .flex()
            .flex_col()
            .items_center()
            .pt(from_top)
            .on_action(
                cx.listener(|this, _: &CloseOverlay, window, cx| this.close_overlay(window, cx)),
            )
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                // The click must not take the focus that goes back.
                window.prevent_default();
                this.close_overlay(window, cx)
            }))
            .child(view)
            .focus_trap("overlay", &overlay.trap);
        // Over the popups of the editor too.
        Some(deferred(behind).with_priority(10))
    }

    pub(super) fn toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        settings::update(cx, |s| s.sidebar_hidden = !s.sidebar_hidden);
        // Keys must not go to a field that no longer shows.
        if self.search.read(cx).has_focus(window, cx) {
            self.focus_active(window, cx);
        }
    }

    pub(super) fn show_sidebar(&mut self, side: Sidebar, cx: &mut Context<Self>) {
        self.sidebar = side;
        if settings::get(cx).sidebar_hidden {
            settings::update(cx, |s| s.sidebar_hidden = false);
        }
        cx.notify();
    }
}
