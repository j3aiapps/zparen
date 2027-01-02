//! The Learn panel: a course's lessons, and what the learner did in them. The window takes the
//! steps that the panel asks for; see `workspace/learn.rs`.

use crate::chat;
use crate::core;
use crate::course::{Course, Exercise, Lesson, Progress};
use crate::lisp::Dialect;
use crate::preview::{self, Target};
use crate::recent;
use crate::settings;
use crate::shortcuts;
use crate::workspace::float_button;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress as ProgressBar;
use gpui_kit::component::text::{MarkdownExtensions, MarkdownNode, TextView, markdown_ast::Node};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use zparen_core::course::{CourseGitReply, CourseState, MARKER};
use zparen_core::workbench::{Request, Response};

pub const NEEDS_GIT: &str =
    "Progress needs git. macOS offers to install it the first time git runs.";

actions!(learn, [NextLesson, PreviousLesson]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(NEXT, NextLesson, Some("Learn")),
        KeyBinding::new(PREVIOUS, PreviousLesson, Some("Learn")),
    ]);
}

pub const NEXT: &str = with_mod!("]");
pub const PREVIOUS: &str = with_mod!("[");
const RUN: &str = with_mod!("enter");

/// A project that is a course.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenCourse {
    pub root: PathBuf,
    /// The package of its code. Scheme has none.
    pub package: String,
    pub course: Course,
}

impl OpenCourse {
    /// The course in the folder `root`, if its marker says that it is one.
    pub fn at(root: &Path) -> Option<Self> {
        let marker = std::fs::read_to_string(root.join(MARKER)).ok()?;
        Some(Self::marked(root, &marker))
    }

    /// An old marker says nothing: the Lisp course, with its package named after the project.
    fn marked(root: &Path, marker: &str) -> Self {
        let marker: serde_json::Value = serde_json::from_str(marker).unwrap_or_default();
        let package = marker["package"].as_str().map(str::to_string);
        Self {
            root: root.into(),
            package: package.unwrap_or_else(|| recent::name(root)),
            course: match marker["course"].as_str() {
                Some("scheme") => Course::Scheme,
                _ => Course::Lisp,
            },
        }
    }

    /// The names of the files in `src/`, which tell the lessons that the learner reached.
    pub fn sources(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.root.join("src"));
        let names = files.into_iter().flatten().flatten().map(|f| f.file_name());
        names.map(|n| n.to_string_lossy().into_owned()).collect()
    }

    pub fn path(&self, file: &str) -> PathBuf {
        self.root.join(file)
    }
}

/// A course among the recent projects.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub root: PathBuf,
    pub course: Course,
    /// Every lesson of the course is finished.
    pub done: bool,
}

/// The course opened last.
pub fn find(cx: &mut App) -> Task<Option<Found>> {
    let roots = recent::projects(cx).to_vec();
    cx.spawn(async move |cx| {
        for root in roots {
            let Some(open) = OpenCourse::at(&root) else {
                continue;
            };
            let state = cx.update(|cx| state_of(&open, cx)).await;
            if let Some(git) = state {
                let progress = Progress::read(open.course, &git, &[]);
                let done = open.course.lessons().iter().all(|l| progress.done(l));
                return Some(Found {
                    root,
                    course: open.course,
                    done,
                });
            }
        }
        None
    })
}

/// What git says of the course.
fn state_of(open: &OpenCourse, cx: &App) -> Task<Option<CourseState>> {
    let root = open.root.display().to_string();
    let reply = core::request(Request::CourseState { root }, cx);
    cx.background_spawn(async move {
        match reply.await {
            Ok(Response::CourseGit {
                reply: CourseGitReply::State(state),
            }) => Some(state),
            _ => None,
        }
    })
}

/// The lesson that each course project showed last, by its id. They are kept in `learn.json` in
/// ZParen's data folder.
#[derive(Default)]
struct Shown {
    file: PathBuf,
    lessons: BTreeMap<PathBuf, String>,
}

impl Global for Shown {}

/// The course for the language of the open project, for the menus.
struct Taught(Course);

impl Global for Taught {}

pub fn taught(cx: &App) -> Course {
    cx.try_global()
        .map_or(Course::Lisp, |Taught(course)| *course)
}

pub fn init(data_dir: &Path, cx: &mut App) {
    let file = data_dir.join("learn.json");
    let text = std::fs::read(&file).unwrap_or_default();
    let lessons = serde_json::from_slice(&text).unwrap_or_default();
    cx.set_global(Shown { file, lessons });
}

fn shown_last(open: &OpenCourse, cx: &App) -> Option<&'static Lesson> {
    let shown = cx.try_global::<Shown>()?;
    open.course.lesson(shown.lessons.get(&open.root)?)
}

fn remember_shown(open: &OpenCourse, lesson: Option<&Lesson>, cx: &mut App) {
    let shown = cx.default_global::<Shown>();
    match lesson {
        Some(lesson) => shown.lessons.insert(open.root.clone(), lesson.id.into()),
        None => shown.lessons.remove(&open.root),
    };
    let written = serde_json::to_vec_pretty(&shown.lessons)
        .map_err(std::io::Error::other)
        .and_then(|text| std::fs::write(&shown.file, text));
    if let Err(e) = written {
        eprintln!("zparen: cannot write {}: {e}", shown.file.display());
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Passed,
    Failed,
    /// The answer is not written yet.
    Skipped,
    /// The answer could not be checked.
    Error,
}

/// How a check went.
#[derive(Clone, Debug)]
pub struct Checked {
    pub status: Status,
    pub message: String,
}

/// What the panel asks of the window.
#[derive(Clone)]
pub enum LearnEvent {
    Closed,
    NewCourse,
    OpenCourse(PathBuf),
    History,
    /// A file of the course, by its path in the project.
    OpenFile(String),
    Continue,
    Start(&'static Lesson),
    StartProject(&'static Lesson),
    /// Add the lesson that an update brought.
    Add(&'static Lesson),
    Finish(&'static Lesson),
    AbortMerge,
    Check(&'static Lesson, &'static Exercise),
    GoToCode(&'static Lesson, &'static Exercise),
    AskForHint(&'static Lesson, &'static Exercise),
    /// Run an example in the REPL.
    Run(String),
}

/// What the learner can unfold.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Fold {
    /// An exercise that is passed.
    Card,
    Hint,
    Solution,
    /// The code that the lesson provides.
    Given,
}

pub struct Learn {
    pub open: Option<OpenCourse>,
    /// The course to show when the project is not one.
    other: Course,
    /// None until git answered.
    pub git: Option<CourseState>,
    pub progress: Progress,
    /// The lesson that shows. None for the outline.
    pub lesson: Option<&'static Lesson>,
    results: HashMap<String, Checked>,
    /// The exercise that is checked now.
    pub checking: Option<String>,
    /// What the panel does now, such as to start a lesson.
    pub busy: Option<SharedString>,
    pub error: Option<SharedString>,
    /// The lesson that the last finished one brought.
    pub arrived: Option<&'static str>,
    unfolded: HashSet<(Fold, String)>,
    /// A lesson to load once Lisp runs.
    pub waits: Option<&'static Lesson>,
    found: Option<Found>,
    ready: bool,
    scroll: ScrollHandle,
    focus: FocusHandle,
    /// The question to git whose answer counts.
    turn: u64,
}

impl EventEmitter<LearnEvent> for Learn {}

impl Focusable for Learn {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// How an exercise stands: by its last check, or by git.
fn standing(passed: bool, checked: Option<&Checked>) -> Option<Status> {
    match checked {
        _ if passed => Some(Status::Passed),
        checked => checked.map(|c| c.status),
    }
}

impl Learn {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open: None,
            other: Course::Lisp,
            git: None,
            progress: Progress::default(),
            lesson: None,
            results: HashMap::new(),
            checking: None,
            busy: None,
            error: None,
            arrived: None,
            unfolded: HashSet::new(),
            waits: None,
            found: None,
            ready: false,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            turn: 0,
        }
    }

    pub fn set_project(&mut self, root: Option<&Path>, dialect: Dialect, cx: &mut Context<Self>) {
        let open = root.and_then(OpenCourse::at);
        let turn = self.turn + 1;
        *self = Self {
            lesson: open.as_ref().and_then(|open| shown_last(open, cx)),
            open,
            other: match dialect {
                Dialect::Scheme => Course::Scheme,
                _ => Course::Lisp,
            },
            ready: self.ready,
            focus: self.focus.clone(),
            turn,
            ..Self::new(cx)
        };
        cx.set_global(Taught(self.course()));
        self.refresh(cx).detach();
        cx.notify();
    }

    pub fn set_ready(&mut self, ready: bool, cx: &mut Context<Self>) {
        self.ready = ready;
        cx.notify();
    }

    /// Reads the progress from git and the lessons' files.
    pub fn refresh(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(open) = self.open.clone() else {
            return Task::ready(());
        };
        self.turn += 1;
        let turn = self.turn;
        let state = state_of(&open, cx);
        cx.spawn(async move |this, cx| {
            let git = state.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                if this.turn == turn {
                    this.progress = Progress::read(open.course, &git, &open.sources());
                    this.git = Some(git);
                    cx.notify();
                }
            })
            .ok();
        })
    }

    /// The panel shows. With no course open, it offers the one opened last.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        if self.open.is_some() {
            return self.refresh(cx).detach();
        }
        let found = find(cx);
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.found = found;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn course(&self) -> Course {
        self.open.as_ref().map_or(self.other, |open| open.course)
    }

    pub fn show(&mut self, lesson: Option<&'static Lesson>, cx: &mut Context<Self>) {
        self.lesson = lesson;
        self.error = None;
        self.scroll.set_offset(Point::default());
        if let Some(open) = &self.open {
            remember_shown(open, lesson, cx);
        }
        cx.notify();
    }

    /// Goes to the lesson after or before this one. The outline is before the first.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.open.is_none() {
            return;
        }
        let place = self.lesson.map_or(0, |l| l.number as isize) + by;
        let all = self.course().lessons();
        // Past the last lesson comes the outline again.
        let lesson = usize::try_from(place - 1).ok().and_then(|ix| all.get(ix));
        if lesson.is_some() || self.lesson.is_some() {
            self.show(lesson, cx);
        }
    }

    pub fn checked(&mut self, exercise: &Exercise, checked: Checked, cx: &mut Context<Self>) {
        self.results.insert(exercise.key.clone(), checked);
        cx.notify();
    }

    /// What the last check of the exercise said.
    pub fn result(&self, exercise: &Exercise) -> Option<&Checked> {
        self.results.get(&exercise.key)
    }

    fn toggle(&mut self, fold: Fold, of: &str, cx: &mut Context<Self>) {
        let fold = (fold, of.to_string());
        if !self.unfolded.remove(&fold) {
            self.unfolded.insert(fold);
        }
        cx.notify();
    }

    fn is_open(&self, fold: Fold, of: &str) -> bool {
        self.unfolded.contains(&(fold, of.to_string()))
    }

    fn not_running(&self) -> &'static str {
        match self.course() {
            Course::Lisp => "Lisp is not running",
            Course::Scheme => "Chez Scheme is not running",
        }
    }

    fn started(&self, lesson: &Lesson) -> bool {
        let git = self.git.as_ref();
        git.is_some_and(|git| git.branches.contains(&lesson.branch()))
    }

    fn merging(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.merging)
    }

    /// A button for a step in the course, which needs the running Lisp. While the panel is busy
    /// it says with what.
    fn render_step(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        event: LearnEvent,
        cx: &Context<Self>,
    ) -> Button {
        let label = self.busy.clone().unwrap_or_else(|| label.into());
        Button::new(id)
            .primary()
            .small()
            .label(label)
            .disabled(self.busy.is_some() || !self.ready)
            .when(!self.ready, |button| button.tooltip(self.not_running()))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(event.clone())))
    }

    fn render_link(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        event: LearnEvent,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .link()
            .small()
            .label(label)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(event.clone())))
    }

    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, icon: IconName, tooltip: String| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .accessibility_label(tooltip.clone())
                .tooltip(tooltip)
        };
        let title = match self.lesson {
            Some(lesson) => format!("{} · {}", lesson.number, lesson.title),
            None => self.course().learn().into(),
        };
        let back = self.lesson.map(|_| {
            let tip = format!("Back to the course ({})", shortcuts::shown(PREVIOUS));
            button("learn-back", IconName::ChevronLeft, tip)
                .accessibility_label("Back to the course")
                .on_click(cx.listener(|this, _, _, cx| this.show(None, cx)))
        });
        let (panel, course) = (cx.weak_entity(), self.course());
        let (open, lesson) = (self.open.is_some(), self.lesson);
        let more = button("learn-more", IconName::Ellipsis, "More".into()).dropdown_menu(
            move |menu, _, _| {
                let item = |label: &'static str, event: LearnEvent| {
                    let panel = panel.clone();
                    PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        panel.update(cx, |_, cx| cx.emit(event.clone())).ok();
                    })
                };
                let menu = menu
                    .when(open, |menu| {
                        menu.item(item("Show Course History", LearnEvent::History))
                    })
                    .when_some(lesson.filter(|_| open), |menu, lesson| {
                        let file = LearnEvent::OpenFile(lesson.source());
                        menu.item(item("Open the Lesson's File", file))
                    })
                    .when(open, |menu| {
                        let readme = LearnEvent::OpenFile("README.md".into());
                        menu.item(item("Open README", readme))
                    });
                course.books().iter().fold(menu, |menu, (title, url)| {
                    let read = PopupMenuItem::new(format!("Read {title} Online"));
                    menu.item(read.on_click(move |_, _, cx| cx.open_url(url)))
                })
            },
        );
        h_flex()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .children(back)
            .child(div().flex_1().px_1().text_sm().truncate().child(title))
            .child(more)
            .children(float_button(cx))
            .child(
                button(
                    "close-learn",
                    IconName::Close,
                    "Close the Learn panel".into(),
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(LearnEvent::Closed))),
            )
    }

    /// Lesson text. Its Lisp and Scheme code can run in the REPL, and HTML in it shows as text.
    fn render_prose(&self, id: String, text: String, cx: &Context<Self>) -> TextView {
        let panel = cx.weak_entity();
        let extensions = MarkdownExtensions::default()
            .raw_html(false)
            .block_parser(|node, _| {
                let Node::Code(code) = node else { return None };
                let dialect = match code.lang.as_deref() {
                    None | Some("lisp") => Dialect::CommonLisp,
                    Some("scheme") => Dialect::Scheme,
                    Some(_) => return None,
                };
                let text = SharedString::from(code.value.clone());
                Some(MarkdownNode::new("example", dialect).text(text))
            })
            .block_renderer("example", move |node, _, cx| {
                render_example(node, panel.clone(), cx)
            });
        TextView::markdown(SharedString::from(id), text)
            .markdown_extensions(extensions)
            .selectable(true)
            .on_link_click(|link, _, _, cx| {
                if preview::target(Path::new("/"), link) == Target::Web {
                    cx.open_url(link);
                }
            })
    }

    /// What the learner can do here, in a box.
    fn render_box(&self, content: impl IntoElement, step: Button, cx: &Context<Self>) -> Div {
        v_flex()
            .gap_2()
            .p_3()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted.opacity(0.4))
            .child(content)
            .child(h_flex().child(step))
    }

    fn render_no_course(&self, cx: &Context<Self>) -> Div {
        let found = self.found.as_ref();
        let more = match found {
            Some(found) => format!(
                "Your course is in {}. Continue opens it where you stopped.",
                recent::name(&found.root)
            ),
            None => "A course project has a file for each lesson, tests for each exercise, and a \
                     git branch per lesson that records your progress."
                .into(),
        };
        let button =
            match found {
                Some(found) => {
                    let root = found.root.clone();
                    Button::new("continue-course")
                        .label(format!("Continue Learning {}", found.course.name()))
                        .tooltip(root.display().to_string())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(LearnEvent::OpenCourse(root.clone()))
                        }))
                }
                None => Button::new("new-course")
                    .label("New Course Project…")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(LearnEvent::NewCourse))),
            };
        let text = v_flex()
            .gap_2()
            .child("The course runs in a course project of its own, so it never touches this one.")
            .child(quiet(more, cx));
        v_flex()
            .gap_4()
            .child(self.render_box(text, button.primary().small(), cx))
            .child(self.render_outline(cx))
    }

    fn render_outline(&self, cx: &Context<Self>) -> Div {
        let course = self.course();
        let known = self.open.is_some();
        let levels = course.levels().iter().map(|level| {
            let lessons = course.lessons().iter().filter(|l| l.is_in(level));
            let lessons: Vec<_> = lessons.collect();
            let done = lessons.iter().filter(|l| self.progress.done(l)).count();
            let rows = lessons.iter().map(|lesson| {
                let head = lesson
                    .starts_project()
                    .then(|| self.render_project(lesson, cx));
                v_flex().children(head).child(self.render_row(lesson, cx))
            });
            v_flex()
                .child(
                    h_flex()
                        .gap_2()
                        .pb_1()
                        .child(div().font_semibold().child(level.title))
                        .child(quiet(level.reading, cx).flex_1().min_w_0().truncate())
                        .when(known, |head| {
                            head.child(quiet(format!("{done} of {}", lessons.len()), cx))
                        }),
                )
                .children(rows)
        });
        v_flex().gap_4().children(levels)
    }

    /// A project's name over its lessons, with how many are finished.
    fn render_project(
        &self,
        first: &'static Lesson,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let project = first.project.as_deref().unwrap_or_default();
        let lessons = first.project_lessons();
        let done = lessons.iter().filter(|l| self.progress.done(l)).count();
        let known = self.git.is_some();
        let count = match known {
            true => format!("{done} of {}", lessons.len()),
            false => format!("{} lessons", lessons.len()),
        };
        let start = (known && !self.progress.has(first)).then(|| {
            let about = match self.ready {
                true => format!(
                    "Start the {project} project at lesson {}, without the lessons before it",
                    first.number
                ),
                false => self.not_running().into(),
            };
            let event = LearnEvent::StartProject(first);
            self.render_link(("start-project", first.number), "Start Project", event, cx)
                .accessibility_label(format!("Start the {project} project"))
                .disabled(self.busy.is_some() || !self.ready || self.merging())
                .tooltip(about)
        });
        h_flex()
            .pt_1p5()
            .px_2()
            .gap_2()
            .child(
                quiet(format!("Project: {project}"), cx)
                    .min_w_0()
                    .truncate(),
            )
            .children(start)
            .child(div().flex_1())
            .child(quiet(count, cx).flex_none())
    }

    fn render_row(&self, lesson: &'static Lesson, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (progress, known) = (&self.progress, self.open.is_some());
        let (done, here) = (progress.done(lesson), progress.is_on(lesson));
        let (passed, reached) = (progress.passes(lesson), !known || progress.has(lesson));
        let mark = match () {
            _ if done => "✓",
            _ if passed > 0 || here => "◐",
            _ => "",
        };
        let state = match () {
            _ if !known => String::new(),
            _ if done => "Finished".into(),
            _ if !reached => format!("after {}", lesson.number - 1),
            _ if passed > 0 => format!("{passed}/{}", lesson.exercises.len()),
            _ => String::new(),
        };
        h_flex()
            .id(("lesson", lesson.number))
            .role(Role::Button)
            .aria_label(format!("{} {}", lesson.number, lesson.title))
            .gap_2()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .hover(|row| row.bg(theme.list_hover))
            .when(here && !done, |row| row.bg(theme.list_active))
            .when(!reached, |row| row.text_color(theme.muted_foreground))
            .when(known, |row| {
                row.on_click(cx.listener(move |this, _, _, cx| this.show(Some(lesson), cx)))
            })
            .child(div().w(px(14.)).text_color(theme.success).child(mark))
            .child(quiet(lesson.number.to_string(), cx).w(px(18.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(lesson.title.clone()),
            )
            .child(quiet(state, cx))
            .when(here, |row| row.child(Icon::new(Icons::GitBranch).xsmall()))
    }

    fn render_course(&self, cx: &Context<Self>) -> Div {
        let (course, progress) = (self.course(), &self.progress);
        let lessons = course.lessons();
        let exercises: usize = lessons.iter().map(|l| l.exercises.len()).sum();
        let done = lessons.iter().filter(|l| progress.done(l)).count();
        let passed: usize = lessons.iter().map(|l| progress.passes(l)).sum();
        let started = self
            .git
            .as_ref()
            .is_some_and(|git| !git.branches.is_empty());
        let next = if let Some(waiting) = progress.waiting(course) {
            let label = format!("Add Lesson {}: {}", waiting.number, waiting.title);
            v_flex()
                .gap_2()
                .child(quiet(
                    "You finished every lesson this project has. This ZParen brings more.",
                    cx,
                ))
                .child(h_flex().child(self.render_step(
                    "add-lesson",
                    label,
                    LearnEvent::Add(waiting),
                    cx,
                )))
        } else if let Some(current) = progress.current {
            let verb = match progress.is_on(current) || self.started(current) {
                true => "Continue",
                false => "Start",
            };
            let label = format!("{verb}: {}", current.title);
            h_flex().child(self.render_step("continue", label, LearnEvent::Continue, cx))
        } else {
            let (title, url) = course.books()[0];
            div().child(self.render_prose(
                "finished".into(),
                format!(
                    "**You finished every lesson this ZParen has.** More lessons arrive with \
                     ZParen updates; until then, [{title}]({url}) is free to read."
                ),
                cx,
            ))
        };
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(quiet(
                        format!(
                            "{done} of {} lessons · {passed} of {exercises} exercises",
                            lessons.len()
                        ),
                        cx,
                    ))
                    .child(
                        ProgressBar::new("course-progress")
                            .accessibility_label("Exercises passed")
                            .value(passed as f32 / exercises as f32 * 100.),
                    )
                    .when(passed == 0 && done == 0 && !started, |view| {
                        view.child(quiet(
                            "Each lesson is a git branch in this project. Write the functions in \
                             the lesson's file and press Check; passing an exercise commits your \
                             answer.",
                            cx,
                        ))
                    })
                    .child(next),
            )
            .child(self.render_outline(cx))
    }

    /// What git has of the lesson, and its file.
    fn render_branch(&self, lesson: &'static Lesson, cx: &Context<Self>) -> Div {
        let progress = &self.progress;
        let branch = |name: String| {
            h_flex()
                .gap_1()
                .font_family(cx.theme().mono_font_family.clone())
                .child(Icon::new(Icons::GitBranch).xsmall())
                .child(name)
        };
        let file = || {
            let source = lesson.source();
            self.render_link(
                "lesson-file",
                source.clone(),
                LearnEvent::OpenFile(source),
                cx,
            )
        };
        let line = h_flex()
            .flex_wrap()
            .gap_1p5()
            .text_color(cx.theme().muted_foreground);
        let before = lesson.number - 1;
        if progress.is_on(lesson) {
            line.child(branch(lesson.branch())).child(file())
        } else if progress.done(lesson) {
            line.child("Finished · merged into main").child(file())
        } else if self.is_waiting(lesson) {
            line.child(format!("Ready to add: lesson {before} is finished"))
        } else if !progress.has(lesson) {
            line.child(format!("Arrives when lesson {before} is finished"))
        } else {
            let state = match self.started(lesson) {
                true => "Started · you are on",
                false => "Not started · you are on",
            };
            let now = self.git.as_ref().and_then(|git| git.branch.clone());
            line.child(state)
                .child(branch(now.unwrap_or_else(|| "no branch".into())))
        }
    }

    fn is_waiting(&self, lesson: &Lesson) -> bool {
        let waiting = self.progress.waiting(self.course());
        waiting.is_some_and(|l| l.id == lesson.id)
    }

    /// Says what to do about a merge that stopped.
    fn render_conflict(&self, cx: &Context<Self>) -> Option<Div> {
        let git = self.git.as_ref().filter(|git| git.merging)?;
        let theme = cx.theme();
        let lessons = self.course().lessons();
        let lesson = lessons.iter().find(|l| git.conflicts.contains(&l.source()));
        let show = git.conflicts.first().map(|file| {
            let open = LearnEvent::OpenFile(file.clone());
            Button::new("show-conflict")
                .small()
                .label("Show Changes")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(open.clone())))
        });
        Some(
            v_flex()
                .gap_2()
                .p_3()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.warning)
                .child(
                    div()
                        .font_semibold()
                        .child("A lesson could not merge into main."),
                )
                .when(!git.conflicts.is_empty(), |view| {
                    let files = git.conflicts.join(", ");
                    view.child(format!("These files changed on both branches: {files}."))
                })
                .child(quiet(
                    "Git is left as the merge left it, so you can fix the files yourself, or \
                     abort and keep both branches as they were.",
                    cx,
                ))
                .child(
                    h_flex().gap_2().children(show).child(
                        Button::new("abort-merge")
                            .small()
                            .label("Abort Merge")
                            .disabled(self.busy.is_some())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(LearnEvent::AbortMerge))),
                    ),
                )
                .children(lesson.map(|lesson| {
                    let branch = lesson.branch();
                    quiet(format!("Your answers are safe on {branch} either way."), cx)
                })),
        )
    }

    /// The way to begin the lesson, when the learner is not in it.
    fn render_start(&self, lesson: &'static Lesson, cx: &Context<Self>) -> Option<Div> {
        let progress = &self.progress;
        let (source, branch) = (lesson.source(), lesson.branch());
        let (text, label, event) = if self.is_waiting(lesson) {
            (
                format!(
                    "This lesson came with a ZParen update. Adding it writes `{source}` and its \
                     tests on main."
                ),
                "Add Lesson",
                LearnEvent::Add(lesson),
            )
        } else if !progress.has(lesson) {
            let project = lesson
                .project
                .as_ref()
                .filter(|_| lesson.starts_project())?;
            (
                format!(
                    "This lesson begins the {project} project. You can start it now, without the \
                     lessons before it: starting adds `{source}` and its tests on main, and makes \
                     the branch `{branch}`. Your open files are saved first."
                ),
                "Start Project",
                LearnEvent::StartProject(lesson),
            )
        } else if progress.is_on(lesson) || progress.done(lesson) {
            return None;
        } else if self.started(lesson) {
            (
                format!(
                    "Continuing switches to `{branch}` and opens `{source}`. Your open files are \
                     saved first."
                ),
                "Continue Lesson",
                LearnEvent::Start(lesson),
            )
        } else {
            (
                format!(
                    "Starting makes the branch `{branch}` from main and opens `{source}`. Your \
                     open files are saved first."
                ),
                "Start Lesson",
                LearnEvent::Start(lesson),
            )
        };
        let text = self.render_prose(format!("start-{}", lesson.id), text, cx);
        let step = self.render_step("start-lesson", label, event, cx);
        let step = step.when(self.merging(), |step| step.disabled(true));
        Some(self.render_box(text, step, cx))
    }

    /// Why the answers of the lesson cannot be checked now, or None when they can.
    fn cannot_check(&self, lesson: &Lesson) -> Option<String> {
        let progress = &self.progress;
        let before = lesson.number - 1;
        Some(match () {
            _ if !self.ready => self.not_running().into(),
            _ if !progress.has(lesson) && lesson.starts_project() => {
                format!("Start the project, or finish lesson {before} first")
            }
            _ if !progress.has(lesson) => format!("Finish lesson {before} first"),
            _ if progress.done(lesson) => {
                "This lesson is finished; your answers are on main".into()
            }
            _ if !progress.is_on(lesson) => "Start the lesson to check your work".into(),
            _ => return None,
        })
    }

    fn render_lesson(&self, lesson: &'static Lesson, cx: &Context<Self>) -> Div {
        let progress = &self.progress;
        let level = self.course().levels().iter().find(|l| lesson.is_in(l));
        let part = lesson.project.as_ref().map(|project| {
            let all = lesson.project_lessons();
            let part = all.iter().position(|l| l.id == lesson.id).unwrap_or(0) + 1;
            format!("Project: {project}, part {part} of {}", all.len())
        });
        let about = level.map(|l| l.title.to_string()).into_iter();
        let about = about.chain(part).chain(lesson.reading.clone());
        let (done, here) = (progress.done(lesson), progress.is_on(lesson));
        let passed = progress.passes(lesson) == lesson.exercises.len();
        let language = match lesson.course {
            Course::Lisp => "lisp",
            Course::Scheme => "scheme",
        };
        let given = lesson.given.as_ref().map(|given| {
            let label = format!("Provided code, at the top of {}", lesson.source());
            let open = self.is_open(Fold::Given, lesson.id);
            v_flex()
                .child(self.render_fold(Fold::Given, lesson.id, label, cx))
                .when(open, |view| {
                    let code = format!("```{language}\n{given}\n```");
                    view.child(self.render_prose(format!("given-{}", lesson.id), code, cx))
                })
        });
        let reading = lesson.reading.as_ref();
        let reading = reading.map(|reading| quiet(format!("Read more: {reading}."), cx));
        let next = lesson.course.lessons().get(lesson.number);
        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_xl().font_semibold().child(lesson.title.clone()))
                    .child(quiet(about.collect::<Vec<_>>().join(" · "), cx))
                    .child(self.render_branch(lesson, cx)),
            )
            .children(self.render_conflict(cx))
            .children(self.render_start(lesson, cx))
            .child(self.render_prose(format!("body-{}", lesson.id), lesson.body.clone(), cx))
            .children(given)
            .children(reading)
            .child(div().pt_2().text_lg().font_semibold().child("Exercises"))
            .children(
                lesson
                    .exercises
                    .iter()
                    .map(|exercise| self.render_card(lesson, exercise, cx)),
            )
            .when(here && !done && passed, |view| {
                let then = next.map_or(String::new(), |next| {
                    format!(" Lesson {}'s files arrive with it.", next.number)
                });
                let text = format!(
                    "**Every exercise passes.** Finish the lesson to merge `{}` into main.{then}",
                    lesson.branch()
                );
                let text = self.render_prose(format!("finish-{}", lesson.id), text, cx);
                let finish = LearnEvent::Finish(lesson);
                let step = self.render_step("finish-lesson", "Finish Lesson", finish, cx);
                view.child(self.render_box(text, step, cx))
            })
            .when(here && !done && !passed, |view| {
                view.child(quiet(
                    "Finish Lesson appears when every exercise passes.",
                    cx,
                ))
            })
            .children(
                next.filter(|_| done)
                    .map(|n| self.render_next(lesson, n, cx)),
            )
    }

    fn render_next(
        &self,
        lesson: &Lesson,
        next: &'static Lesson,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let progress = &self.progress;
        let arrived = (self.arrived == Some(next.id)).then(|| {
            v_flex()
                .child(
                    div()
                        .font_semibold()
                        .text_color(cx.theme().success)
                        .child("✓ Merged into main."),
                )
                .child(format!(
                    "Lesson {} is finished, and {} is ready.",
                    lesson.number,
                    next.source()
                ))
        });
        let starts = progress.has(next) && !progress.done(next) && !progress.is_on(next);
        let go = h_flex().gap_2();
        let go = if starts {
            let label = format!("Start Lesson {}", next.number);
            go.child(self.render_step("next-lesson", label, LearnEvent::Start(next), cx))
                .child(div().min_w_0().truncate().child(next.title.clone()))
        } else {
            let label = format!("Next: {} · {}", next.number, next.title);
            go.child(
                Button::new("next-lesson")
                    .link()
                    .small()
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.show(Some(next), cx))),
            )
        };
        v_flex()
            .gap_2()
            .pt_2()
            .children(arrived)
            .child(go.child(quiet(shortcuts::shown(NEXT), cx)))
    }

    fn render_fold(
        &self,
        fold: Fold,
        of: &str,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
    ) -> Div {
        let (label, open) = (label.into(), self.is_open(fold, of));
        let id = SharedString::from(format!("fold-{}-{of}", fold as u8));
        let of = of.to_string();
        let chevron = match open {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        h_flex().child(
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(chevron)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold, &of, cx))),
        )
    }

    fn render_card(
        &self,
        lesson: &'static Lesson,
        exercise: &'static Exercise,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let key = exercise.key.as_str();
        let result = self.result(exercise);
        let standing = standing(self.progress.passed(exercise), result);
        let passed = standing == Some(Status::Passed);
        let (color, pill) = match standing {
            Some(Status::Passed) => (theme.success, "✓ Passed"),
            Some(Status::Failed | Status::Error) => (theme.danger, "✕ Not yet"),
            Some(Status::Skipped) => (theme.muted_foreground, "Not written"),
            None if exercise.fix => (theme.muted_foreground, "To fix"),
            None => (theme.muted_foreground, "To do"),
        };
        let open = !passed || self.is_open(Fold::Card, key);
        let head = h_flex()
            .id(SharedString::from(format!("card-head-{key}")))
            .gap_2()
            .px_3()
            .py_2()
            .child(quiet(exercise.index.to_string(), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_semibold()
                    .child(exercise.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .rounded_full()
                    .bg(color.opacity(0.12))
                    .text_color(color)
                    .text_xs()
                    .child(pill),
            )
            .when(passed, |head| {
                head.role(Role::Button)
                    .aria_label(format!("{}: {pill}", exercise.title))
                    .hover(|head| head.bg(theme.muted))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(Fold::Card, key, cx)))
            });
        let why = self.cannot_check(lesson);
        let can = why.is_none() && self.busy.is_none() && self.checking.is_none();
        v_flex()
            .id(SharedString::from(format!("card-{key}")))
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .focusable()
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                if can && open && is_run_key(event, cx) {
                    cx.stop_propagation();
                    cx.emit(LearnEvent::Check(lesson, exercise));
                }
            }))
            .child(head)
            .when(open, |card| {
                card.child(self.render_task(lesson, exercise, result, why, cx))
            })
    }

    /// An exercise's task, its last check, and what the learner can do.
    fn render_task(
        &self,
        lesson: &'static Lesson,
        exercise: &'static Exercise,
        result: Option<&Checked>,
        why: Option<String>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = exercise.key.as_str();
        let run = shortcuts::shown(RUN);
        let checking = self.checking.as_deref() == Some(key);
        let idle = self.busy.is_none() && self.checking.is_none();
        let event = |event: LearnEvent| cx.listener(move |_, _, _, cx| cx.emit(event.clone()));
        let id = |what: &str| SharedString::from(format!("{what}-{key}"));
        let actions = h_flex()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new(id("check"))
                    .primary()
                    .small()
                    .label(if checking { "Checking…" } else { "Check" })
                    .accessibility_label(format!("Check {}", exercise.title))
                    .disabled(why.is_some() || !idle)
                    .tooltip(why.unwrap_or(format!("Save, load and test your answer ({run})")))
                    .on_click(event(LearnEvent::Check(lesson, exercise))),
            )
            .child(
                Button::new(id("code"))
                    .outline()
                    .small()
                    .label("Go to Code")
                    .accessibility_label(format!("Go to the code of {}", exercise.title))
                    .disabled(!self.progress.has(lesson))
                    .on_click(event(LearnEvent::GoToCode(lesson, exercise))),
            )
            .child(div().flex_1())
            .child(
                self.render_link(
                    id("ask"),
                    "Ask Assistant…",
                    LearnEvent::AskForHint(lesson, exercise),
                    cx,
                )
                .accessibility_label(format!("Ask the assistant about {}", exercise.title)),
            );
        let hint = exercise.hint.as_ref();
        let folds = h_flex()
            .gap_2()
            .children(hint.map(|_| self.render_fold(Fold::Hint, key, "Hint", cx)))
            .child(self.render_fold(Fold::Solution, key, "Show Solution", cx));
        let hint = hint.filter(|_| self.is_open(Fold::Hint, key));
        let solution = self.is_open(Fold::Solution, key).then(|| {
            let dialect = match lesson.course {
                Course::Lisp => Dialect::CommonLisp,
                Course::Scheme => Dialect::Scheme,
            };
            v_flex()
                .child(preview::code(&exercise.solution, Some(dialect), cx))
                .child(quiet(
                    "Shown here only. It is never written into your file.",
                    cx,
                ))
        });
        v_flex()
            .gap_2()
            .px_3()
            .pb_3()
            .child(self.render_prose(format!("task-{key}"), exercise.prompt.clone(), cx))
            .children(result.map(|result| self.render_result(lesson, exercise, result, cx)))
            .child(actions)
            .child(folds)
            .children(hint.map(|hint| self.render_prose(format!("hint-{key}"), hint.clone(), cx)))
            .children(solution)
    }

    fn render_result(
        &self,
        lesson: &Lesson,
        exercise: &Exercise,
        result: &Checked,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (color, label) = match result.status {
            Status::Passed => (theme.success, "Passed · committed"),
            Status::Skipped => (theme.muted_foreground, "Not written yet"),
            Status::Failed => (theme.danger, "A check failed"),
            Status::Error => (theme.danger, "Could not check"),
        };
        let text = match result.status {
            Status::Passed => format!(
                "“Pass {}: {}” on {}",
                exercise.label,
                exercise.title,
                lesson.branch()
            ),
            _ => result.message.clone(),
        };
        let id = SharedString::from(format!("result-{}", exercise.key));
        v_flex()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(color.opacity(0.5))
            .bg(color.opacity(0.06))
            .child(div().font_semibold().text_color(color).child(label))
            .child(chat::plain(id.into(), &text))
    }
}

fn quiet(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

fn is_run_key(event: &KeyDownEvent, cx: &App) -> bool {
    event.keystroke.key == "enter" && event.keystroke.modifiers.secondary(cx)
}

/// Code of a lesson, to copy or to run.
fn render_example(
    node: &MarkdownNode,
    panel: WeakEntity<Learn>,
    cx: &App,
) -> impl IntoElement + use<> {
    let code = node.as_text().to_string();
    let dialect = node.data::<Dialect>().copied();
    let at = node.source_range().map_or(0, |range| range.start);
    let key = shortcuts::shown(RUN);
    let run = move |cx: &mut App| {
        let run = LearnEvent::Run(code.clone());
        panel.update(cx, |_, cx| cx.emit(run)).ok();
    };
    let on_key = run.clone();
    v_flex()
        .id(("example", at))
        .w_full()
        .focusable()
        .on_key_down(move |event, _, cx| {
            if is_run_key(event, cx) {
                cx.stop_propagation();
                on_key(cx);
            }
        })
        .child(preview::code(node.as_text(), dialect, cx))
        .child(
            h_flex()
                .mt(px(-4.))
                .mb_2()
                .gap_1()
                .justify_end()
                .child(
                    Clipboard::new(("copy-example", at))
                        .value(node.as_text().to_string())
                        .tooltip("Copy the code"),
                )
                .child(
                    Button::new(("run-example", at))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Play)
                        .label("Run")
                        .tooltip(format!("Run it in the REPL ({key})"))
                        .on_click(move |_, _, cx| run(cx)),
                ),
        )
}

impl Render for Learn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let no_git = self.git.as_ref().is_some_and(|git| !git.git);
        let notice = |color: Hsla, text: SharedString| {
            div()
                .flex_none()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .bg(color.opacity(0.08))
                .text_color(color)
                .child(text)
        };
        let error = self.error.clone();
        let error = error.map(|error| notice(theme.danger, error));
        let missing = no_git.then(|| notice(theme.muted_foreground, NEEDS_GIT.into()));
        let view = match (&self.open, self.lesson) {
            (None, _) => Some(self.render_no_course(cx)),
            // The progress is not known yet.
            (Some(_), _) if self.git.is_none() => None,
            (Some(_), Some(lesson)) => Some(self.render_lesson(lesson, cx)),
            (Some(_), None) => Some(self.render_course(cx)),
        };
        v_flex()
            .key_context("Learn")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextLesson, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousLesson, _, cx| this.step(-1, cx)))
            .size_full()
            .min_w_0()
            .bg(theme.background)
            .child(self.render_header(cx))
            .text_size(px(settings::get(cx).panel_font_size))
            .children(error)
            .children(missing)
            .child(
                div()
                    .id("learn-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p_3()
                    .children(view),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Checked, Course, OpenCourse, Status, standing};
    use std::path::Path;

    #[test]
    fn a_marker_names_the_course_and_its_package() {
        let read = |marker: &str| {
            let open = OpenCourse::marked(Path::new("/p/mine"), marker);
            (open.package, open.course)
        };
        let scheme = r#"{"version":1,"package":"learn-scheme","course":"scheme"}"#;
        assert_eq!(read(scheme), ("learn-scheme".into(), Course::Scheme));
        let lisp = r#"{"version": 1, "package": "learn-lisp"}"#;
        assert_eq!(read(lisp), ("learn-lisp".into(), Course::Lisp));
        for old in ["", "{\"version\": 1}", "[]", "{"] {
            assert_eq!(read(old), ("mine".into(), Course::Lisp), "{old}");
        }
    }

    #[test]
    fn a_pass_that_git_has_stays_a_pass() {
        let failed = Checked {
            status: Status::Failed,
            message: String::new(),
        };
        assert_eq!(standing(false, None), None);
        assert_eq!(standing(false, Some(&failed)), Some(Status::Failed));
        assert_eq!(standing(true, Some(&failed)), Some(Status::Passed));
    }
}
