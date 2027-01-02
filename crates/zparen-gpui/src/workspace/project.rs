//! Opening, making and closing projects.

use super::right::Side;
use super::*;
use crate::app_menu;
use crate::course::{Course, files as lesson_files};
use crate::new_project::{Details, NewProject as Dialog, NewProjectEvent};
use crate::recent;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use tokio::sync::oneshot;
use zparen_core::project::Project;

impl Workspace {
    /// Runs `then` when no edit would be lost: at once, or after the user saved the unsaved
    /// files or gave them up.
    pub(super) fn leave_project(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let name = self.project.as_deref().map(recent::name);
        let question = format!("Save changes to {} first?", name.unwrap_or_default());
        self.settle_edits(&question, window, cx, then);
    }

    /// As `leave_project`, with the question to ask.
    pub(super) fn settle_edits(
        &mut self,
        question: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let unsaved = self.unsaved(|_| true);
        if unsaved.is_empty() {
            return then(self, window, cx);
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            question,
            Some(&format!("Unsaved: {}.", unsaved.join(", "))),
            &["Save All", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            match answer.await {
                Ok(0) => {
                    if !Self::save_changed(&this, cx).await {
                        return Ok(());
                    }
                }
                Ok(1) => {}
                _ => return Ok(()),
            }
            this.update_in(cx, |this, window, cx| then(this, window, cx))
        })
        .detach_and_log_err(cx);
    }

    /// Saves every file with unsaved edits. A file that cannot be saved stops it, and then the
    /// answer is false.
    pub(super) async fn save_changed(this: &WeakEntity<Self>, cx: &mut AsyncWindowContext) -> bool {
        let changed = this.update(cx, |this, _| {
            let changed = this.tabs.iter().filter(|t| t.changed);
            changed.map(|t| t.path.clone()).collect::<BTreeSet<_>>()
        });
        for path in changed.unwrap_or_default() {
            let (done, saved) = oneshot::channel();
            let save = |this: &mut Self, cx: &mut Context<Self>| {
                this.save_tab(path, cx, move |_, _| {
                    let _ = done.send(());
                })
            };
            if this.update(cx, save).is_err() || saved.await.is_err() {
                return false;
            }
        }
        true
    }

    pub(super) fn choose_project(
        &mut self,
        _: &OpenProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return Ok(());
            };
            let Some(root) = paths.into_iter().next() else {
                return Ok(());
            };
            this.update_in(cx, |this, window, cx| {
                this.leave_project(window, cx, |this, window, cx| {
                    this.open_project(root, window, cx)
                })
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn open_recent(
        &mut self,
        recent: &OpenRecent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = recent.0.clone();
        self.leave_project(window, cx, |this, window, cx| {
            this.open_project(root, window, cx)
        });
    }

    pub(super) fn clear_recent(&mut self, _: &ClearRecent, _: &mut Window, cx: &mut Context<Self>) {
        recent::clear(cx);
        app_menu::show(cx);
        cx.notify();
    }

    pub(super) fn open_project(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_project_then(root, window, cx, |_, _, _| {});
    }

    /// Opens a project. `then` follows when it is open.
    pub(super) fn open_project_then(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let root = root.display().to_string();
        self.start_project(
            Request::OpenProject { root },
            window,
            cx,
            |this, result, window, cx| {
                let Err(message) = result else {
                    return then(this, window, cx);
                };
                // The REPL says already why Lisp did not start.
                let said = matches!(&this.session,
                    SessionState::Failed { message: said } if *said == message);
                if said {
                    this.message = message.into();
                } else {
                    this.fail(message, cx);
                }
            },
        );
    }

    /// Asks the core for a project that then is the open one. `done` gets why it failed.
    fn start_project(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<(), String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let before = self.project.clone();
        self.opening = true;
        let reply = core::request(request, cx);
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            this.update_in(cx, |this, window, cx| {
                this.opening = false;
                let result = match reply {
                    Ok(Response::Project { project }) => {
                        let root = PathBuf::from(&project.root);
                        // The status that came before this reply has any other project already.
                        if this.project.as_ref() != Some(&root) || before.as_ref() == Some(&root) {
                            this.adopt_project(Some(&project), window, cx);
                        }
                        let opened = format!("Opened {}", project.name);
                        this.repl
                            .update(cx, |repl, cx| repl.say(EntryKind::Notice, opened, cx));
                        recent::remember(&root, cx);
                        app_menu::show(cx);
                        tour::mark(tour::Step::Project, cx);
                        tour::offer(cx);
                        Ok(())
                    }
                    Ok(_) => Ok(()),
                    Err(message) => Err(message),
                };
                done(this, result, window, cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
        cx.notify();
    }

    /// Follows the core to another project, or to none.
    pub(super) fn follow_project(
        &mut self,
        project: Option<&Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if project.map(|p| Path::new(&p.root)) != self.project.as_deref() {
            self.adopt_project(project, window, cx);
        }
    }

    /// Drops all that belongs to the open project, and shows `project`.
    fn adopt_project(
        &mut self,
        project: Option<&Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.clear();
        self.panes = Panes::new();
        self.previews.clear();
        self.jumps = Jumps::default();
        self.folders.clear();
        self.expanded.clear();
        self.naming = None;
        self.git = Rc::default();
        self.message = SharedString::default();
        self.checks.forget();
        self.sidebar = Sidebar::Files;
        self.problems.update(cx, |problems, cx| problems.clear(cx));
        self.search.update(cx, |search, cx| search.drop_plan(cx));
        self.testing.update(cx, |testing, cx| testing.forget(cx));
        self.profiler.update(cx, |profiler, cx| profiler.clear(cx));
        self.forget_debugging(window, cx);

        let dialect = match project.map(|p| p.language) {
            None | Some(ProjectLanguage::CommonLisp) => Dialect::CommonLisp,
            Some(ProjectLanguage::Chez) => Dialect::Scheme,
            Some(ProjectLanguage::Racket) => Dialect::Racket,
        };
        let root = project.map(|p| PathBuf::from(&p.root));
        self.project = root.clone();
        self.repl.update(cx, |repl, cx| {
            repl.project = root.clone();
            repl.set_dialect(dialect, cx);
        });
        self.systems
            .update(cx, |systems, cx| systems.set_project(project, cx));
        self.learn.update(cx, |learn, cx| {
            learn.set_project(root.as_deref(), dialect, cx)
        });
        app_menu::show(cx);
        if self.learn.read(cx).open.is_some() {
            self.show_learn(cx);
        } else if !self.teaches(cx) {
            self.right.forget(Side::Learn);
        }
        let open = self.learn.read(cx).open.as_ref();
        let lisp_course = open.is_some_and(|open| open.course == Course::Lisp);
        self.debugger.update(cx, |debugger, _| {
            debugger.root = root.clone();
            debugger.dialect = dialect;
            debugger.lisp_course = lisp_course;
        });
        self.chat.update(cx, |chat, _| {
            chat.project = root.clone();
            chat.dialect = dialect;
            chat.lesson = None;
        });
        if !self.panels(cx).contains(&self.panel) {
            self.panel = Panel::Repl;
        }
        match root {
            Some(root) => {
                self.search
                    .update(cx, |search, cx| search.set_root(root.clone(), cx));
                self.problems
                    .update(cx, |problems, cx| problems.set_root(root.clone(), cx));
                self.refresh_git(cx);
                self.read_folder(root.display().to_string(), cx);
            }
            None => {
                self.right = Default::default();
                self.docs.update(cx, |docs, cx| docs.forget(cx));
                self.panel = Panel::Repl;
                self.clear_repl(&ClearRepl, window, cx);
                self.welcome.update(cx, |welcome, cx| welcome.opened(cx));
            }
        }
        self.panes_changed(cx);
        match &mut self.overlay {
            // What had the focus before the dialog is gone.
            Some(overlay) => overlay.back = None,
            None => self.focus_active(window, cx),
        }
    }

    pub(super) fn close_project(
        &mut self,
        _: &CloseProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_some() {
            self.leave_project(window, cx, |this, _, cx| {
                // The status that follows says that there is no project.
                this.request(Request::CloseProject, cx, |_, _, _| {})
            });
        }
    }

    pub(super) fn new_project(
        &mut self,
        _: &NewProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_project(false, window, cx);
    }

    /// Asks what project to make. `course` chooses a course for the user.
    pub(super) fn ask_project(
        &mut self,
        course: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| Dialog::new(course, window, cx));
        let events = cx.subscribe_in(
            &dialog,
            window,
            |this, dialog, event, window, cx| match event {
                NewProjectEvent::Cancel => this.close_overlay(window, cx),
                NewProjectEvent::Create(details) => {
                    let (dialog, details) = (dialog.clone(), details.clone());
                    this.leave_project(window, cx, |this, window, cx| {
                        this.create_project(dialog, details, window, cx)
                    });
                }
            },
        );
        self.open_overlay(dialog, None, Some(events), window, cx);
    }

    fn create_project(
        &mut self,
        dialog: Entity<Dialog>,
        details: Details,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        dialog.update(cx, |dialog, cx| dialog.set_creating(cx));
        let file = details.main_file();
        let Details {
            parent,
            name,
            deps,
            language,
            course,
        } = details;
        let request = match course {
            None => Request::NewProject {
                parent,
                name,
                deps,
                language,
            },
            Some(course) => Request::NewCourse {
                files: lesson_files::starting(course, &name),
                scheme: course == Course::Scheme,
                parent,
                name,
            },
        };
        let shown = dialog.entity_id();
        self.start_project(request, window, cx, move |this, result, window, cx| {
            match result {
                Ok(()) => {
                    // The user may have closed the dialog, or opened something else over it.
                    if this.overlay.as_ref().is_some_and(|o| o.shows(shown)) {
                        this.close_overlay(window, cx);
                    }
                    if let Some(root) = &this.project {
                        this.open_file(root.join(file), window, cx);
                    }
                }
                Err(message) => dialog.update(cx, |dialog, cx| dialog.failed(message, cx)),
            }
        });
    }

    /// The project's name in the title bar, with the choices of the File menu.
    pub(super) fn render_project_menu(&self) -> AnyElement {
        let Some(root) = self.project.clone() else {
            return div().text_sm().child("ZParen").into_any_element();
        };
        Button::new("project-menu")
            .ghost()
            .small()
            .label(recent::name(&root))
            .dropdown_caret(true)
            .tooltip(root.display().to_string())
            .dropdown_menu(move |menu, _, cx| {
                let muted = cx.theme().muted_foreground;
                let others = recent::projects(cx).iter().filter(|p| **p != root);
                let others: Vec<_> = others
                    .map(|path| {
                        let folder = path.parent().map(recent::shown).unwrap_or_default();
                        let name = recent::name(path);
                        PopupMenuItem::element(move |_, _| {
                            h_flex()
                                .gap_3()
                                .child(name.clone())
                                .child(div().text_xs().text_color(muted).child(folder.clone()))
                        })
                        .action(Box::new(OpenRecent(path.clone())))
                    })
                    .collect();
                let menu = menu
                    .menu("New Project…", Box::new(NewProject))
                    .menu("Open Project…", Box::new(OpenProject));
                let menu = if others.is_empty() {
                    menu
                } else {
                    menu.label("Recent")
                };
                others
                    .into_iter()
                    .fold(menu, |menu, item| menu.item(item))
                    .separator()
                    .menu("Close Project", Box::new(CloseProject))
            })
            .into_any_element()
    }
}

/// The File menu's list of recent projects.
pub(super) fn recent_menu(cx: &App) -> Menu {
    let item = |name: String, action: Box<dyn Action>, disabled| MenuItem::Action {
        name: name.into(),
        action,
        os_action: None,
        checked: false,
        disabled,
    };
    let recent = recent::projects(cx);
    let items = if recent.is_empty() {
        vec![item("No Recent Projects".into(), Box::new(NoAction), true)]
    } else {
        let open = |path: &PathBuf| {
            let action = Box::new(OpenRecent(path.clone()));
            item(recent::shown(path), action, false)
        };
        let clear = item("Clear Menu".into(), Box::new(ClearRecent), false);
        let paths = recent.iter().map(open);
        paths.chain([MenuItem::separator(), clear]).collect()
    };
    Menu::new("Open Recent").items(items)
}
