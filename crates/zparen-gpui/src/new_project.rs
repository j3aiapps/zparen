//! The New Project dialog.

use crate::core;
use crate::course::Course;
use crate::recent;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::Path;
use zparen_core::project::{NewDeps, NewLanguage};
use zparen_core::workbench::{Request, Response};

const LANGUAGES: [(NewLanguage, &str); 4] = [
    (NewLanguage::Lisp, "Common Lisp"),
    (NewLanguage::Coalton, "Coalton"),
    (NewLanguage::Chez, "Chez Scheme"),
    (NewLanguage::Racket, "Racket"),
];
const MANAGERS: [(NewDeps, &str); 2] =
    [(NewDeps::Quicklisp, "Quicklisp"), (NewDeps::Ocicl, "ocicl")];

/// What the user asked for.
#[derive(Clone)]
pub struct Details {
    pub parent: String,
    pub name: String,
    pub deps: NewDeps,
    pub language: NewLanguage,
    /// The course that the project is for. None for an empty project.
    pub course: Option<Course>,
}

impl Details {
    /// The file a new project opens on: a course's first lesson, or what the core writes.
    pub fn main_file(&self) -> String {
        if let Some(course) = self.course {
            return course.lessons()[0].source();
        }
        match self.language {
            NewLanguage::Lisp => "src/main.lisp",
            NewLanguage::Coalton => "src/main.ct",
            NewLanguage::Chez => "main.ss",
            NewLanguage::Racket => "main.rkt",
        }
        .into()
    }
}

pub enum NewProjectEvent {
    Create(Details),
    Cancel,
}

pub struct NewProject {
    name: Entity<InputState>,
    parent: Entity<InputState>,
    /// The project is for a course.
    course: bool,
    language: NewLanguage,
    deps: NewDeps,
    /// Why ocicl cannot be used. None when it can.
    no_ocicl: Option<SharedString>,
    creating: bool,
    error: Option<SharedString>,
    _events: [Subscription; 2],
}

impl EventEmitter<NewProjectEvent> for NewProject {}

impl Focusable for NewProject {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

fn name_is_ok(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The course in a language, for the languages that have one.
fn course_in(language: NewLanguage) -> Option<Course> {
    match language {
        NewLanguage::Lisp => Some(Course::Lisp),
        NewLanguage::Chez => Some(Course::Scheme),
        NewLanguage::Coalton | NewLanguage::Racket => None,
    }
}

fn has_lisp_manager(language: NewLanguage) -> bool {
    matches!(language, NewLanguage::Lisp | NewLanguage::Coalton)
}

impl NewProject {
    pub fn new(course: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let parent = recent::projects(cx).first().and_then(|p| p.parent());
        let parent = parent.map_or(String::new(), |p| p.display().to_string());
        let example = if cfg!(target_os = "macos") {
            "/Users/you/projects"
        } else {
            "/home/you/projects"
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("my-app"));
        let parent = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(example)
                .default_value(parent)
        });
        let _events = [
            cx.subscribe_in(&name, window, Self::input_event),
            cx.subscribe_in(&parent, window, Self::input_event),
        ];
        let choices = core::request(Request::NewProjectChoices, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Response::NewProjectChoices {
                ocicl: false,
                ocicl_missing,
            }) = choices.await
            {
                let _ = this.update(cx, |this, cx| {
                    this.no_ocicl = Some(ocicl_missing.into());
                    cx.notify();
                });
            }
        })
        .detach();
        let mut this = Self {
            name,
            parent,
            course: false,
            language: NewLanguage::Lisp,
            deps: NewDeps::Quicklisp,
            no_ocicl: None,
            creating: false,
            error: None,
            _events,
        };
        if course {
            this.choose_template(true, window, cx);
        }
        this
    }

    fn input_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                // Names are lowercase, as ASDF systems and their folders are.
                let text = input.read(cx).value();
                let lower = text.to_lowercase();
                if *input == self.name && text != lower {
                    input.update(cx, |input, cx| input.set_value(lower, window, cx));
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => self.create(cx),
            _ => {}
        }
    }

    fn details(&self, cx: &App) -> Option<Details> {
        let details = Details {
            parent: self.parent.read(cx).value().trim().into(),
            name: self.name.read(cx).value().to_string(),
            deps: self.deps,
            language: self.language,
            course: self.chosen_course(),
        };
        let manager = !has_lisp_manager(self.language)
            || self.deps != NewDeps::Ocicl
            || self.no_ocicl.is_none();
        (name_is_ok(&details.name) && Path::new(&details.parent).is_absolute() && manager)
            .then_some(details)
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if let Some(details) = self.details(cx).filter(|_| !self.creating) {
            self.error = None;
            cx.emit(NewProjectEvent::Create(details));
            cx.notify();
        }
    }

    pub fn set_creating(&mut self, cx: &mut Context<Self>) {
        self.creating = true;
        cx.notify();
    }

    pub fn failed(&mut self, message: String, cx: &mut Context<Self>) {
        self.creating = false;
        self.error = Some(message.into());
        cx.notify();
    }

    fn choose_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return Ok(());
            };
            this.update_in(cx, |this, window, cx| {
                if let Some(path) = paths.first() {
                    let path = path.display().to_string();
                    this.parent
                        .update(cx, |parent, cx| parent.set_value(path, window, cx));
                    cx.notify();
                }
            })
        })
        .detach_and_log_err(cx);
    }

    fn chosen_course(&self) -> Option<Course> {
        course_in(self.language).filter(|_| self.course)
    }

    /// Changes the course's own name for the project into `to`, if the user kept it.
    fn follow_name(
        &mut self,
        from: Option<Course>,
        to: Option<Course>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let own = from.map_or("", Course::folder);
        if self.name.read(cx).value() == own {
            let name = to.map_or("", Course::folder);
            self.name
                .update(cx, |input, cx| input.set_value(name, window, cx));
        }
    }

    fn choose_template(&mut self, course: bool, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.chosen_course();
        self.course = course;
        if course {
            if course_in(self.language).is_none() {
                self.language = NewLanguage::Lisp;
            }
            self.deps = NewDeps::Ocicl;
        }
        let now = self.chosen_course();
        self.follow_name(before, now, window, cx);
        cx.notify();
    }

    fn choose_language(
        &mut self,
        language: NewLanguage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.chosen_course();
        self.language = language;
        let now = self.chosen_course();
        self.follow_name(before, now, window, cx);
        if language == NewLanguage::Coalton {
            self.deps = NewDeps::Ocicl;
        }
        cx.notify();
    }

    fn about_deps(&self) -> SharedString {
        match (self.deps, &self.no_ocicl) {
            (NewDeps::Ocicl, Some(missing)) => missing.clone(),
            _ if self.course => "The course uses ocicl, which pins FiveAM for the tests.".into(),
            _ if self.language == NewLanguage::Coalton => {
                "Coalton projects use ocicl, which has a recent Coalton. Quicklisp's is from 2024 \
                 and cannot read .ct files."
                    .into()
            }
            (NewDeps::Quicklisp, _) => {
                "Dependencies come from Quicklisp's dists as systems load.".into()
            }
            (NewDeps::Ocicl, None) => "Each dependency's exact version is pinned in ocicl.csv, \
                                       and ocicl fetches it from its registry."
                .into(),
        }
    }
}

fn about(language: NewLanguage) -> (&'static str, &'static str) {
    match language {
        NewLanguage::Lisp => (
            "Plain Common Lisp.",
            "Creates an ASDF system with src/, a test system, and an executable build target.",
        ),
        NewLanguage::Coalton => (
            "Statically typed code in coalton-toplevel forms, with the coalton system as a \
             dependency.",
            "Creates an ASDF system with src/, a test system, and an executable build target.",
        ),
        NewLanguage::Chez => (
            "Scheme on Chez Scheme: a program and an R6RS library, with no dependency manager.",
            "Creates main.ss and the library it imports, beside it in the project folder.",
        ),
        NewLanguage::Racket => (
            "Racket: a module with a main submodule, and the info.rkt that makes the folder a \
             package.",
            "Creates main.rkt, info.rkt, and a .gitignore for compiled/ in the project folder.",
        ),
    }
}

/// What a course is, and what its project starts with.
fn about_course(course: Course) -> (&'static str, &'static str) {
    match course {
        Course::Lisp => (
            "A course in Common Lisp after ANSI Common Lisp and On Lisp: a file of exercises per \
             lesson, FiveAM tests, and a git branch per lesson that records your progress. Each \
             lesson's files arrive when you finish the one before it.",
            "Creates an ASDF system with lesson 1, its tests, and a git repository on main.",
        ),
        Course::Scheme => (
            "A course in Scheme after The Scheme Programming Language and chapter 4 of SICP, on \
             Chez Scheme: a file of exercises per lesson, tests that Chez runs, and a git branch \
             per lesson that records your progress. Each lesson's files arrive when you finish \
             the one before it.",
            "Creates lesson 1 and its tests as Chez Scheme files, and a git repository on main.",
        ),
    }
}

impl Render for NewProject {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (name, parent) = (self.name.read(cx).value(), self.parent.read(cx).value());
        let hint = |text: SharedString| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let label = |text: &'static str| div().pt_2().text_xs().font_semibold().child(text);
        let wrong = |text: SharedString| div().text_xs().text_color(theme.danger).child(text);
        let course = self.chosen_course();
        let (what, makes) = course.map_or_else(|| about(self.language), about_course);
        let templates = TabBar::new("template")
            .segmented()
            .selected_index(self.course as usize)
            .children(["Empty", "Course"].map(|name| Tab::new().label(name)))
            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                this.choose_template(*ix == 1, window, cx);
            }));
        let languages = TabBar::new("language")
            .segmented()
            .selected_index(position(&LANGUAGES, self.language))
            .children(LANGUAGES.map(|(language, name)| {
                let off = self.course && course_in(language).is_none();
                Tab::new().label(name).disabled(off)
            }))
            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                this.choose_language(LANGUAGES[*ix].0, window, cx);
            }));
        let only_ocicl = self.course || self.language == NewLanguage::Coalton;
        let managers = TabBar::new("dependencies")
            .segmented()
            .selected_index(position(&MANAGERS, self.deps))
            .children(MANAGERS.map(|(deps, name)| {
                let off = only_ocicl && deps == NewDeps::Quicklisp;
                Tab::new().label(name).disabled(off)
            }))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.deps = MANAGERS[*ix].0;
                cx.notify();
            }));
        let ready = self.details(cx).is_some() && !self.creating;
        let form = v_flex()
            .id("new-project-form")
            .flex_initial()
            .min_h_0()
            .overflow_y_scroll()
            .px_5()
            .pb_3()
            .gap_1p5()
            .child(label("Template"))
            .child(h_flex().child(templates))
            .children(course.map(|_| hint(what.into())))
            .child(label("Name"))
            .child(Input::new(&self.name).aria_label("Name"))
            .when(!name.is_empty() && !name_is_ok(&name), |form| {
                form.child(wrong(
                    "Use letters, digits and dashes, starting with a letter.".into(),
                ))
            })
            .child(label("Location"))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.parent).aria_label("Location")),
                    )
                    .child(Button::new("choose-parent").label("Choose…").on_click(
                        cx.listener(|this, _, window, cx| this.choose_parent(window, cx)),
                    )),
            )
            .when(!Path::new(parent.trim()).is_absolute(), |form| {
                form.child(hint(if parent.trim().is_empty() {
                    "Choose the folder the project goes in.".into()
                } else {
                    "Give the folder's full path.".into()
                }))
            })
            .child(label("Language"))
            .child(h_flex().child(languages))
            // A course says above what it is.
            .when(course.is_none(), |form| form.child(hint(what.into())))
            .when(has_lisp_manager(self.language), |form| {
                form.child(label("Dependencies"))
                    .child(h_flex().child(managers))
                    .child(hint(self.about_deps()))
            })
            .child(div().pt_2().child(hint(makes.into())))
            .children(self.error.clone().map(wrong));
        v_flex()
            .w(px(520.))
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
                div()
                    .flex_none()
                    .px_5()
                    .pt_4()
                    .text_base()
                    .font_semibold()
                    .child("New Lisp Project"),
            )
            .child(form)
            .child(
                h_flex()
                    .flex_none()
                    .justify_end()
                    .gap_2()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("cancel")
                            .label("Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(NewProjectEvent::Cancel))),
                    )
                    .child(
                        Button::new("create")
                            .primary()
                            .label(if self.creating {
                                "Creating…"
                            } else {
                                "Create"
                            })
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                    ),
            )
    }
}

fn position<T: PartialEq + Copy>(all: &[(T, &str)], one: T) -> usize {
    all.iter().position(|(each, _)| *each == one).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{LANGUAGES, course_in, name_is_ok};

    #[test]
    fn a_course_has_a_good_name() {
        for course in LANGUAGES.iter().filter_map(|(l, _)| course_in(*l)) {
            assert!(name_is_ok(course.folder()));
        }
    }

    #[test]
    fn a_name_is_lowercase_letters_digits_and_dashes() {
        for (name, ok) in [
            ("my-app", true),
            ("a1", true),
            ("", false),
            ("1a", false),
            ("My", false),
            ("a b", false),
            ("é", false),
            ("a/b", false),
        ] {
            assert_eq!(name_is_ok(name), ok, "{name}");
        }
    }
}
