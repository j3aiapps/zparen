//! The project's ASDF systems and its startup image: the list under the files, and what loads,
//! runs, builds and saves them.

use crate::core;
use crate::lisp;
use crate::loaded;
use crate::manifest::List;
use crate::repl::EntryKind;
use crate::settings;
use crate::tasks::Tasks;
use crate::workspace::lisp_string;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use zparen_core::ops::{Op, Reply};
use zparen_core::project::{DepManager, Project, ProjectLanguage};
use zparen_core::session::Runtime;
use zparen_core::workbench::{
    AppEvent, Dependency, ImageInfo, Request, Response, SessionState, SystemInfo,
};

/// The core's name for the task that saves a startup image.
const SAVE_IMAGE: &str = "save startup image";

pub enum SystemsEvent {
    ShowOutput,
    /// Evaluate this in the REPL. It runs this system.
    Run {
        form: String,
        system: String,
    },
    Open(PathBuf),
    /// Run the tests of the system of this name.
    Test(String),
    /// Ask for a dependency to add.
    Pick(Pick),
    /// Change the files that list the dependencies, then call `edited`.
    Edit(Edit),
    Say(EntryKind, String),
}

/// What gets a new dependency.
#[derive(Clone)]
pub enum Pick {
    System(SystemInfo),
    /// The project's info.rkt or Akku.manifest.
    Manifest(Manifest),
}

/// A change of the project's dependencies.
#[derive(Clone)]
pub enum Edit {
    Add {
        system: SystemInfo,
        dep: String,
    },
    Remove {
        system: SystemInfo,
        dep: String,
    },
    /// From every system, and with ocicl its pin too.
    RemoveFromAll(String),
    AddPackage {
        name: String,
        version: String,
        list: List,
    },
    RemovePackage(String),
}

/// The file that lists the packages of a Racket or an Akku project.
#[derive(Clone)]
pub struct Manifest {
    pub path: PathBuf,
    pub racket: bool,
}

impl Manifest {
    pub fn name(&self) -> &'static str {
        if self.racket {
            "info.rkt"
        } else {
            "Akku.manifest"
        }
    }
}

/// A startup image that is saved without a click, after a load.
#[derive(Default)]
struct Automatic {
    timer: Option<Task<()>>,
    saving: bool,
    /// The last save failed. The next one waits for a file to change.
    failed: bool,
}

pub struct Systems {
    root: Option<PathBuf>,
    /// Whether the project has systems, as Common Lisp projects do.
    able: bool,
    managers: Vec<DepManager>,
    list: Vec<SystemInfo>,
    dependencies: Vec<Dependency>,
    /// The name and the version of the running Lisp, such as Racket 9.3.
    runtime: Option<(&'static str, String)>,
    language: ProjectLanguage,
    /// None until the core says whether there is one.
    image: Option<Option<ImageInfo>>,
    looking: Option<Task<()>>,
    automatic: Automatic,
    pub tasks: Entity<Tasks>,
    scroll: ScrollHandle,
    _tasks: Subscription,
}

impl EventEmitter<SystemsEvent> for Systems {}

/// The open project's systems, for the Settings window.
struct Current(WeakEntity<Systems>);

impl Global for Current {}

pub fn current(cx: &App) -> Option<Entity<Systems>> {
    cx.try_global::<Current>()?.0.upgrade()
}

/// A startup image leaves the test systems out.
fn is_test(name: &str) -> bool {
    ["/test", "/tests", "-test", "-tests"]
        .iter()
        .any(|end| name.ends_with(end))
}

/// How long ago `then` was, in seconds since the epoch as `now` is.
fn ago(then: u64, now: u64) -> String {
    let count = |n: u64, unit: &str| match n {
        1 => format!("1 {unit} ago"),
        _ => format!("{n} {unit}s ago"),
    };
    match now.saturating_sub(then) / 60 {
        0 => "just now".into(),
        minutes @ 1..60 => count(minutes, "minute"),
        minutes @ 60..1440 => count(minutes / 60, "hour"),
        minutes => count(minutes / 1440, "day"),
    }
}

/// Why an old image is old, and what Lisp does with it.
fn staleness(image: &ImageInfo) -> Option<String> {
    let why = image.stale.as_ref()?;
    let then = if image.used {
        "Lisp still starts from it, then compiles what changed."
    } else {
        "Lisp starts without it."
    };
    Some(format!("{why} {then}"))
}

impl Systems {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(Current(cx.weak_entity()));
        let tasks = cx.new(|cx| Tasks::new(window, cx));
        let _tasks = cx.observe(&tasks, |_, _, cx| cx.notify());
        Self {
            root: None,
            able: false,
            managers: Vec::new(),
            list: Vec::new(),
            dependencies: Vec::new(),
            runtime: None,
            language: ProjectLanguage::CommonLisp,
            image: None,
            looking: None,
            automatic: Automatic::default(),
            tasks,
            scroll: ScrollHandle::new(),
            _tasks,
        }
    }

    pub fn list(&self) -> &[SystemInfo] {
        &self.list
    }

    /// Whether the project can have systems.
    pub fn able(&self) -> bool {
        self.able
    }

    /// Whether the project's Lisp saves startup images. Until one runs, the answer is SBCL's.
    pub fn saves_images(&self) -> bool {
        let sbcl = Runtime::Sbcl.name();
        self.able && self.runtime.as_ref().is_none_or(|(name, _)| *name == sbcl)
    }

    pub fn dependencies(&self) -> &[Dependency] {
        &self.dependencies
    }

    pub fn runtime(&self) -> Option<&(&'static str, String)> {
        self.runtime.as_ref()
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The file that lists the project's packages. A project with systems has none.
    pub fn manifest(&self) -> Option<Manifest> {
        let racket = self.managers.contains(&DepManager::Raco);
        let packages = racket || self.managers.contains(&DepManager::Akku);
        let mut manifest = Manifest {
            path: PathBuf::new(),
            racket,
        };
        manifest.path = self.root.as_ref()?.join(manifest.name());
        (packages && !self.able).then_some(manifest)
    }

    pub fn has_dependencies(&self) -> bool {
        self.able || self.manifest().is_some()
    }

    /// What manages the project's packages, for a report.
    pub fn manager_names(&self) -> String {
        let name = |m: &DepManager| match m {
            DepManager::Qlot { .. } => "qlot",
            DepManager::Ocicl { .. } => "ocicl",
            DepManager::Vendor { .. } => "vendor",
            DepManager::Quicklisp { .. } => "quicklisp",
            DepManager::Raco => "raco",
            DepManager::Akku => "akku",
        };
        let names: Vec<_> = self.managers.iter().map(name).collect();
        match names.is_empty() {
            true => "no dependency manager".into(),
            false => names.join(", "),
        }
    }

    /// Whether the project's ocicl.csv has a version for each dependency.
    pub fn pins(&self) -> bool {
        let ocicl = |m: &DepManager| matches!(m, DepManager::Ocicl { .. });
        self.managers.iter().any(ocicl)
    }

    /// Whether a program updates one dependency at a time. Quicklisp updates whole dists.
    pub fn updates_one(&self) -> bool {
        let qlot = |m: &DepManager| matches!(m, DepManager::Qlot { .. });
        self.pins() || self.managers.iter().any(qlot)
    }

    pub fn set_project(&mut self, project: Option<&Project>, cx: &mut Context<Self>) {
        self.root = project.map(|p| PathBuf::from(&p.root));
        self.able = project.is_some_and(|p| p.language == ProjectLanguage::CommonLisp);
        self.managers = project.map_or(Vec::new(), |p| p.managers.clone());
        self.language = project.map_or(ProjectLanguage::CommonLisp, |p| p.language);
        self.list.clear();
        self.dependencies.clear();
        self.image = None;
        self.looking = None;
        self.automatic = Automatic::default();
        self.refresh(cx);
        self.look_for_image(cx);
        cx.notify();
    }

    /// Asks Lisp again which systems there are, and which of them are loaded.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_then(cx, |_, _| {});
    }

    pub fn refresh_then(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if !self.able {
            return self.look_for_dependencies(cx, then);
        }
        let root = self.root.clone();
        let reply = core::request(Request::ProjectSystems, cx);
        cx.spawn(async move |this, cx| {
            // With no Lisp there is no answer, and it asks again once Lisp is ready.
            let Ok(Response::Systems { systems }) = reply.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.root == root {
                    this.list = systems;
                    this.look_for_dependencies(cx, then);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The systems that the project's own ones depend on, each once, by name.
    fn dependency_names(&self) -> Vec<String> {
        let own = |name: &&String| self.list.iter().any(|s| s.name == **name);
        let names = self.list.iter().flat_map(|s| &s.depends_on);
        let names: BTreeSet<_> = names.filter(|name| !own(name)).cloned().collect();
        names.into_iter().collect()
    }

    fn look_for_dependencies(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let names = self.dependency_names();
        if names.is_empty() && self.manifest().is_none() {
            self.dependencies.clear();
            return then(self, cx);
        }
        let root = self.root.clone();
        let reply = core::request(Request::Dependencies { names }, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                if this.root != root {
                    return;
                }
                if let Ok(Response::Dependencies { deps }) = reply {
                    this.dependencies = deps;
                }
                then(this, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A new Lisp has nothing of the project. Loads again what the last one had.
    pub fn lisp_is_ready(&mut self, cx: &mut Context<Self>) {
        self.look_for_image(cx);
        self.refresh_then(cx, |this, cx| {
            let Some(root) = this.root.clone() else {
                return;
            };
            if !settings::get(cx).reload_systems {
                return;
            }
            let mut last = loaded::of(&root, cx).to_vec();
            last.retain(|name| this.list.iter().any(|s| s.name == *name));
            if last.is_empty() {
                return;
            }
            cx.emit(SystemsEvent::Say(
                EntryKind::Notice,
                format!(
                    "Loading {}, as in the last session. Settings ▸ Lisp turns this off.",
                    last.join(", ")
                ),
            ));
            for name in last {
                this.load(&name, cx);
            }
        });
    }

    pub fn app_event(&mut self, event: &AppEvent, cx: &mut Context<Self>) {
        self.tasks
            .update(cx, |tasks, cx| tasks.app_event(event, cx));
        match event {
            AppEvent::Status(status) => {
                self.runtime = match &status.session {
                    SessionState::Ready {
                        version, runtime, ..
                    } => Some((runtime.name(), version_number(version).into())),
                    _ => None,
                };
                cx.notify();
            }
            AppEvent::TaskFinished { task, ok, message } => {
                self.say_finished(task, *ok, message, cx);
                if let Some(system) = task.strip_prefix("load ").filter(|_| *ok) {
                    if let Some(root) = &self.root {
                        loaded::remember(root, system, cx);
                    }
                    if settings::get(cx).auto_image {
                        self.save_image_soon(cx);
                    }
                }
                if task != SAVE_IMAGE {
                    // It can load a system, or fetch what one depends on.
                    self.refresh(cx);
                } else {
                    if std::mem::take(&mut self.automatic.saving) {
                        self.automatic.failed = !ok;
                    }
                    self.look_for_image(cx);
                }
            }
            AppEvent::FilesChanged { .. } => {
                self.automatic.failed = false;
                self.look_for_image_soon(cx);
            }
            _ => {}
        }
    }

    /// Starts a task that the core then tells of by `name`.
    fn start(&mut self, name: String, request: Request, cx: &mut Context<Self>) {
        self.tasks.update(cx, |tasks, cx| tasks.start(&name, cx));
        let reply = core::request(request, cx);
        cx.spawn(async move |this, cx| {
            let Err(message) = reply.await else { return };
            this.update(cx, |this, cx| {
                this.tasks
                    .update(cx, |tasks, cx| tasks.finish(&name, false, cx));
                this.automatic.saving &= name != SAVE_IMAGE;
                cx.emit(SystemsEvent::Say(
                    EntryKind::Error,
                    format!("{name}: {message}"),
                ));
            })
            .ok();
        })
        .detach();
    }

    fn say_finished(&self, task: &str, ok: bool, message: &str, cx: &mut Context<Self>) {
        let (kind, how) = if ok {
            (EntryKind::Notice, "done")
        } else {
            (EntryKind::Error, message)
        };
        cx.emit(SystemsEvent::Say(kind, format!("{task}: {how}")));
    }

    /// Starts a task that shows its output in the Output panel.
    fn start_shown(&mut self, name: String, request: Request, cx: &mut Context<Self>) {
        cx.emit(SystemsEvent::ShowOutput);
        self.start(name, request, cx);
    }

    /// Runs a form in the running Lisp as a task.
    fn start_form(&mut self, name: String, form: String, cx: &mut Context<Self>) {
        cx.emit(SystemsEvent::ShowOutput);
        self.tasks.update(cx, |tasks, cx| tasks.start(&name, cx));
        let package = lisp::USER_PACKAGE.into();
        let reply = core::lisp(Op::Eval { form, package }, cx);
        cx.spawn(async move |this, cx| {
            let (ok, text) = match reply.await {
                Ok(Reply::Evaluated { output, value }) => (true, format!("{output}{value}\n")),
                Ok(Reply::Text { text }) => (false, text),
                Ok(_) => (false, "Lisp gave no value.".into()),
                Err(message) => (false, message),
            };
            this.update(cx, |this, cx| {
                this.say_finished(&name, ok, &text, cx);
                this.tasks.update(cx, |tasks, cx| {
                    tasks.print(&name, &text, cx);
                    tasks.finish(&name, ok, cx);
                });
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    pub fn install(&mut self, cx: &mut Context<Self>) {
        self.start_shown("install dependencies".into(), Request::InstallDeps, cx);
    }

    /// Updates every dependency to its latest release.
    pub fn update_all(&mut self, cx: &mut Context<Self>) {
        let name = "update dependencies".to_string();
        if self.updates_one() {
            return self.start_shown(name, Request::UpdateDeps, cx);
        }
        let form = r#"(if (find-package "QL") (funcall (intern "UPDATE-ALL-DISTS" "QL") :prompt nil) (error "Quicklisp is not installed."))"#;
        self.start_form(name, form.into(), cx);
    }

    pub fn update_one(&mut self, name: String, cx: &mut Context<Self>) {
        let request = Request::UpdateDependency { name: name.clone() };
        self.start_shown(format!("update {name}"), request, cx);
    }

    pub fn pin(&mut self, name: String, version: String, cx: &mut Context<Self>) {
        let task = format!("pin {name} {version}");
        self.start_shown(task, Request::PinDependency { name, version }, cx);
    }

    /// The files have the change. Fetches or drops what it needs.
    pub fn edited(&mut self, edit: &Edit, cx: &mut Context<Self>) {
        match edit {
            Edit::Add { dep, .. } => {
                let task = format!("fetch {dep}");
                if self.updates_one() {
                    let name = dep.clone();
                    self.start_shown(task, Request::FetchSystem { name }, cx);
                } else {
                    let form = format!("(progn (zparen:load-system {}) t)", lisp_string(dep));
                    self.start_form(task, form, cx);
                }
            }
            Edit::RemoveFromAll(name) if self.pins() => {
                let name = name.clone();
                let task = format!("unpin {name}");
                self.start_shown(task, Request::UnpinDependency { name }, cx);
            }
            Edit::AddPackage { .. } => {
                return self.refresh_then(cx, |this, cx| {
                    if this.dependencies.iter().any(|d| !d.installed) {
                        this.install(cx);
                    }
                });
            }
            _ => {}
        }
        self.refresh(cx);
    }

    pub fn load(&mut self, system: &str, cx: &mut Context<Self>) {
        let name = system.to_string();
        self.start(format!("load {name}"), Request::LoadSystem { name }, cx);
    }

    pub fn build(&mut self, system: &str, cx: &mut Context<Self>) {
        cx.emit(SystemsEvent::ShowOutput);
        let system = system.to_string();
        self.start(format!("build {system}"), Request::Build { system }, cx);
    }

    /// Loads a system and calls its entry point in the REPL, as its built program would start.
    fn run(&mut self, system: &SystemInfo, cx: &mut Context<Self>) {
        cx.emit(SystemsEvent::Run {
            form: format!(
                "(progn (zparen:load-system {}) (uiop:call-function {}))",
                lisp_string(&system.name),
                lisp_string(&system.entry_point)
            ),
            system: system.name.clone(),
        });
    }

    /// After a system ran, the next session loads it again, as after Load.
    pub fn ran(&mut self, system: String, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let op = Op::Eval {
            form: format!("(and (asdf:component-loaded-p {}) t)", lisp_string(&system)),
            package: lisp::USER_PACKAGE.into(),
        };
        let reply = core::lisp(op, cx);
        cx.spawn(async move |this, cx| {
            let Ok(Reply::Evaluated { value, .. }) = reply.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if value == "T" && this.root.as_ref() == Some(&root) {
                    loaded::remember(&root, &system, cx);
                    this.refresh(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Looks once a row of changes has ended.
    pub fn look_for_image_soon(&mut self, cx: &mut Context<Self>) {
        self.looking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            this.update(cx, |this, cx| this.look_for_image(cx)).ok();
        }));
    }

    fn look_for_image(&mut self, cx: &mut Context<Self>) {
        self.look_for_image_then(cx, |_, _| {});
    }

    fn look_for_image_then(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if !self.able {
            return;
        }
        let root = self.root.clone();
        let reply = core::request(Request::Image, cx);
        cx.spawn(async move |this, cx| {
            // A Lisp that saves no images answers with an error.
            let image = match reply.await {
                Ok(Response::Image { image }) => Some(image),
                _ => None,
            };
            this.update(cx, |this, cx| {
                if this.root == root {
                    this.image = image;
                    then(this, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The systems that a startup image has.
    fn main_systems(&self) -> Vec<String> {
        let names = self.list.iter().map(|s| s.name.clone());
        names.filter(|name| !is_test(name)).collect()
    }

    /// None when the image is good, or not known, and else the image that is old, if any.
    fn image_to_save(&self) -> Option<Option<&ImageInfo>> {
        match self.image.as_ref()? {
            None => Some(None),
            Some(image) => image.stale.is_some().then_some(Some(image)),
        }
    }

    fn save_image_task(&mut self, cx: &mut Context<Self>) {
        let systems = self.main_systems();
        self.start(SAVE_IMAGE.into(), Request::SaveImage { systems }, cx);
    }

    fn save_image(&mut self, cx: &mut Context<Self>) {
        cx.emit(SystemsEvent::ShowOutput);
        self.save_image_task(cx);
    }

    fn saving(&self, cx: &App) -> bool {
        self.tasks.read(cx).running(SAVE_IMAGE)
    }

    /// Once the loads end, saves the startup image if it is missing or old.
    fn save_image_soon(&mut self, cx: &mut Context<Self>) {
        self.automatic.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            this.update(cx, |this, cx| {
                this.look_for_image_then(cx, |this, cx| {
                    let busy = this.automatic.failed || this.automatic.saving || this.saving(cx);
                    let needed = this.image_to_save().is_some() && !this.main_systems().is_empty();
                    if needed && !busy {
                        this.automatic.saving = true;
                        this.save_image_task(cx);
                    }
                });
            })
            .ok();
        }));
    }

    fn drop_image(&mut self, request: Request, cx: &mut Context<Self>) {
        let reply = core::request(request, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                if let Err(message) = reply {
                    cx.emit(SystemsEvent::Say(EntryKind::Error, message));
                }
                this.look_for_image(cx);
            })
            .ok();
        })
        .detach();
    }

    fn ask_to_drop_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Delete all startup images?",
            Some(
                "Every project's image and ZParen's cached base cores are deleted. The next start \
                 builds a fresh base core.",
            ),
            &["Delete All", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| this.drop_image(Request::CleanImages, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Says in the title bar that the startup image is missing or old, and saves one on a click.
    pub fn render_image_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.saving(cx) {
            let text = "Saving startup image…";
            let saving = div()
                .id("saving-image")
                .role(Role::Label)
                .aria_label(text)
                .test_support()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(text);
            return Some(saving.into_any_element());
        }
        if self.list.is_empty() {
            return None;
        }
        let (label, why) = match self.image_to_save()? {
            Some(old) => (
                "Startup image out of date",
                format!(
                    "{} Click to save it again.",
                    staleness(old).unwrap_or_default()
                ),
            ),
            None => (
                "Save startup image",
                "Lisp starts without the project's systems and loads them after it starts. \
                 Click to save an image with them loaded."
                    .into(),
            ),
        };
        let button = Button::new("startup-image")
            .ghost()
            .xsmall()
            .label(label)
            .tooltip(why)
            .on_click(cx.listener(|this, _, _, cx| this.save_image(cx)));
        Some(button.into_any_element())
    }

    /// The project's startup image, for the Settings window.
    pub fn render_image_setting(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (saving, systems) = (self.saving(cx), self.main_systems());
        let image = self.image.as_ref().and_then(Option::as_ref);
        let about = match image {
            Some(image) => {
                let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
                let state = staleness(image).unwrap_or_else(|| {
                    "Lisp starts from it with the project's systems already loaded.".into()
                });
                let (saved, size) = (ago(image.saved, now), image.megabytes);
                format!("Saved {saved}, {size} MB. {state}")
            }
            None => {
                let what = match systems.is_empty() {
                    true => "the project".to_string(),
                    false => systems.join(", "),
                };
                format!(
                    "Saves {what} loaded into an image, so Lisp starts with them. It is built in \
                     a separate SBCL. The running Lisp is not touched."
                )
            }
        };
        let label = match (saving, image) {
            (true, _) => "Saving…",
            (_, Some(_)) => "Save Again",
            (_, None) => "Save Startup Image",
        };
        use gpui_kit::component::Disableable as _;
        v_flex()
            .gap_2()
            .child("Startup image")
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(about),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("save-image")
                            .small()
                            .label(label)
                            .disabled(saving || systems.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.save_image(cx))),
                    )
                    .when(image.is_some(), |row| {
                        row.child(
                            Button::new("delete-image")
                                .small()
                                .label("Delete")
                                .disabled(saving)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.drop_image(Request::DeleteImage, cx)
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    pub fn render_clean_setting(&self, cx: &mut Context<Self>) -> AnyElement {
        use gpui_kit::component::Disableable as _;
        let delete = Button::new("delete-images")
            .small()
            .label("Delete All Startup Images…")
            .disabled(self.saving(cx))
            .on_click(cx.listener(|this, _, window, cx| this.ask_to_drop_images(window, cx)));
        h_flex().child(delete).into_any_element()
    }

    fn render_system(&self, ix: usize, system: &SystemInfo, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let button = |id: &'static str, icon: Icons, label: &'static str| {
            Button::new((id, ix))
                .outline()
                .xsmall()
                .icon(Icon::new(icon))
                .label(label)
        };
        let about = Some(&system.description).filter(|d| !d.is_empty() && **d != system.name);
        let name = system.name.clone();
        let with = |act: fn(&mut Self, &SystemInfo, &mut Context<Self>)| {
            let system = system.clone();
            cx.listener(move |this, _, _, cx| act(this, &system, cx))
        };
        v_flex()
            .gap_1p5()
            .px_2()
            .py_2()
            .child(
                h_flex()
                    .gap_1p5()
                    .text_sm()
                    .font_semibold()
                    .when(system.loaded, |row| {
                        row.child(
                            div()
                                .id(("loaded", ix))
                                .size_1p5()
                                .rounded_full()
                                .bg(theme.success)
                                .tooltip(|window, cx| Tooltip::new("Loaded").build(window, cx)),
                        )
                    })
                    .child(name.clone()),
            )
            .children(about.map(|about| div().text_xs().text_color(muted).child(about.clone())))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .children(system.depends_on.iter().enumerate().map(|(at, dep)| {
                        let edit = Edit::Remove {
                            system: system.clone(),
                            dep: dep.clone(),
                        };
                        let remove = Button::new(SharedString::from(format!("remove-{ix}-{at}")))
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::Close).size_2p5())
                            .tooltip(format!("Remove {dep} from {name}'s dependencies"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(SystemsEvent::Edit(edit.clone()))
                            }));
                        chip(dep.clone(), cx).pr_0().child(remove)
                    }))
                    .child(
                        Button::new(("add", ix))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .label("Add dependency…")
                            .tooltip(format!("Add a dependency to {name}"))
                            .on_click(with(|_, system, cx| {
                                cx.emit(SystemsEvent::Pick(Pick::System(system.clone())))
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .when(!system.entry_point.is_empty(), |row| {
                        let about =
                            format!("Load {name} and call {} in the REPL", system.entry_point);
                        row.child(
                            button("run", Icons::Play, "Run")
                                .tooltip(about)
                                .on_click(with(|this, system, cx| this.run(system, cx))),
                        )
                    })
                    .child(
                        button("load", Icons::Download, "Load")
                            .on_click(with(|this, system, cx| this.load(&system.name, cx))),
                    )
                    .child(
                        button("build", Icons::Hammer, "Build")
                            .on_click(with(|this, system, cx| this.build(&system.name, cx))),
                    )
                    .child(
                        button("test", Icons::Check, "Test").on_click(with(|_, system, cx| {
                            cx.emit(SystemsEvent::Test(system.name.clone()))
                        })),
                    )
                    .child(
                        Button::new(("open", ix))
                            .outline()
                            .xsmall()
                            .label("Open .asd")
                            .tooltip(system.file.clone())
                            .on_click(with(|_, system, cx| {
                                cx.emit(SystemsEvent::Open(PathBuf::from(&system.file)))
                            })),
                    ),
            )
    }
}

fn chip(text: String, cx: &App) -> Div {
    h_flex()
        .px_1p5()
        .rounded(cx.theme().radius)
        .bg(cx.theme().muted)
        .text_xs()
        .child(text)
}

/// A dependency manager's name, and what it does in this project.
fn manager(manager: &DepManager) -> (String, String) {
    match manager {
        DepManager::Qlot { installed, setup } => match installed {
            true => ("qlot".into(), format!("Project Quicklisp from {setup}")),
            false => (
                "qlot (not installed)".into(),
                "qlfile found. Install dependencies to create .qlot/".into(),
            ),
        },
        DepManager::Ocicl { .. } => (
            "ocicl".into(),
            "ocicl fetches missing systems into ocicl/ as they load".into(),
        ),
        DepManager::Vendor { dirs } => (format!("vendor ({})", dirs.len()), dirs.join("\n")),
        DepManager::Quicklisp { setup } => ("Quicklisp".into(), format!("Quicklisp from {setup}")),
        DepManager::Raco => (
            "raco pkg".into(),
            "Racket packages that info.rkt lists, installed with raco pkg".into(),
        ),
        DepManager::Akku => (
            "Akku".into(),
            "Packages that Akku.manifest lists, installed into .akku/".into(),
        ),
    }
}

impl Render for Systems {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let list = self.list.clone();
        let button = |id, icon, about| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(Icon::new(icon))
                .tooltip(about)
        };
        let quicklisp = |m: &DepManager| matches!(m, DepManager::Quicklisp { .. });
        let installs = self.updates_one();
        let updates = installs || self.managers.iter().any(quicklisp);
        let rows: Vec<_> = list
            .iter()
            .enumerate()
            .map(|(ix, system)| self.render_system(ix, system, cx))
            .collect();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .font_semibold()
                    .text_color(muted)
                    .child(div().flex_1().child("Systems"))
                    .when(installs, |row| {
                        row.child(
                            button("install", Icons::Download, "Install dependencies")
                                .on_click(cx.listener(|this, _, _, cx| this.install(cx))),
                        )
                    })
                    .when(updates, |row| {
                        let about = "Update dependencies to their latest releases";
                        row.child(
                            button("update", Icons::CircleArrowUp, about)
                                .on_click(cx.listener(|this, _, _, cx| this.update_all(cx))),
                        )
                    })
                    .child(
                        button("rescan", Icons::RefreshCw, "Rescan systems")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .when(!self.managers.is_empty(), |panel| {
                panel.child(
                    h_flex()
                        .flex_none()
                        .flex_wrap()
                        .gap_1()
                        .px_2()
                        .pb_1()
                        .children(self.managers.iter().enumerate().map(|(ix, m)| {
                            let (name, about) = manager(m);
                            chip(name, cx)
                                .id(("manager", ix))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(about.clone()).build(window, cx)
                                })
                        })),
                )
            })
            .child(
                div()
                    .id("systems")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .when(rows.is_empty(), |list| {
                        list.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_sm()
                                .text_color(muted)
                                .child("No .asd systems found"),
                        )
                    })
                    .children(rows),
            )
    }
}

/// The number in what a Lisp says of itself, such as "Racket v9.3" or "2.6.11".
fn version_number(said: &str) -> &str {
    let mut numbers = said.split(|c: char| !(c.is_ascii_digit() || c == '.'));
    let number = numbers.find(|n| n.trim_matches('.').contains('.'));
    number.map_or(said, |n| n.trim_matches('.'))
}

/// The loaded system that the .asd file at `path` defines.
pub fn defined_in<'a>(list: &'a [SystemInfo], path: &Path) -> Option<&'a SystemInfo> {
    list.iter().find(|s| s.loaded && Path::new(&s.file) == path)
}

#[cfg(test)]
mod tests {
    use super::{ago, is_test, version_number};

    #[test]
    fn an_image_leaves_the_tests_out() {
        let tests = ["app/tests", "app/test", "app-tests", "app-test"];
        assert!(tests.iter().all(|name| is_test(name)));
        let others = ["app", "latest", "contest", "app/testing", "tests"];
        assert!(!others.iter().any(|name| is_test(name)));
    }

    #[test]
    fn a_version_is_its_number() {
        assert_eq!(version_number("Racket v9.3 [cs]"), "9.3");
        assert_eq!(version_number("Chez Scheme Version 10.3.0"), "10.3.0");
        assert_eq!(version_number("2.6.11.debian"), "2.6.11");
        assert_eq!(version_number("SBCL"), "SBCL");
    }

    #[test]
    fn times_read_as_words() {
        assert_eq!(ago(100, 100), "just now");
        assert_eq!(ago(200, 100), "just now");
        assert_eq!(ago(0, 60), "1 minute ago");
        assert_eq!(ago(0, 59 * 60), "59 minutes ago");
        assert_eq!(ago(0, 7_200), "2 hours ago");
        assert_eq!(ago(0, 86_400), "1 day ago");
    }
}
