//! What the window shows with no project: ways to open one, or to get SBCL first.

use crate::core;
use crate::learn::{self, Found};
use crate::recent;
use crate::settings::{self, Settings};
use crate::workspace::{ContinueCourse, NewCourse, NewProject, OpenProject, OpenRecent};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zparen_core::workbench::{AppEvent, CommonLisp, Request, Response};

/// The core's name for the task that installs SBCL.
const INSTALL: &str = "install sbcl";
const SBCL_DOWNLOADS: &str = "https://www.sbcl.org/platform-table.html";
/// How much of Homebrew's output shows.
const LINES: usize = 8;

/// How the installation of SBCL goes.
#[derive(Clone, Copy, PartialEq)]
enum Install {
    Idle,
    Running,
    Failed,
}

pub struct Welcome {
    /// No SBCL was found. Until the core answers, the view does not say so.
    no_sbcl: bool,
    /// The Lisp that projects run on.
    lisp: CommonLisp,
    install: Install,
    output: String,
    error: Option<SharedString>,
    /// The course opened last. None until that is known, and then whether there is one.
    course: Option<Option<Found>>,
    _events: [Subscription; 2],
}

impl Welcome {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            // The user may come back from a terminal where they installed it.
            if window.is_window_active() && this.no_sbcl {
                this.look_for_sbcl(cx);
            }
        });
        let settings = cx.observe_global::<Settings>(|_, cx| cx.notify());
        let this = Self {
            no_sbcl: false,
            lisp: CommonLisp::Sbcl,
            install: Install::Idle,
            output: String::new(),
            error: None,
            course: None,
            _events: [activation, settings],
        };
        this.opened(cx);
        this
    }

    /// Reads again what the view tells of.
    pub fn opened(&self, cx: &mut Context<Self>) {
        self.look_for_sbcl(cx);
        let found = learn::find(cx);
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.course = Some(found);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn look_for_sbcl(&self, cx: &mut Context<Self>) {
        let reply = core::request(Request::LispOptions, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Response::LispOptions { options, sbcl, .. }) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.lisp = options.common_lisp;
                    this.no_sbcl = this.lisp == CommonLisp::Sbcl && sbcl.is_none();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Follows the installation.
    pub fn app_event(&mut self, event: &AppEvent, cx: &mut Context<Self>) {
        match event {
            AppEvent::TaskOutput { task, text } if task == INSTALL => self.output.push_str(text),
            AppEvent::TaskFinished { task, ok, .. } if task == INSTALL => {
                self.install = if *ok { Install::Idle } else { Install::Failed };
                self.look_for_sbcl(cx);
            }
            _ => return,
        }
        cx.notify();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        self.install = Install::Running;
        self.output.clear();
        self.error = None;
        let reply = core::request(Request::InstallSbcl, cx);
        cx.spawn(async move |this, cx| {
            if let Err(message) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    this.install = Install::Idle;
                    this.error = Some(message.into());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn choose_sbcl(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return Ok(());
            };
            let Some(path) = paths.first().map(|p| p.display().to_string()) else {
                return Ok(());
            };
            let now = this.update(cx, |_, cx| core::request(Request::LispOptions, cx))?;
            let set = match now.await {
                Ok(Response::LispOptions { mut options, .. }) => {
                    options.sbcl = path;
                    let set = Request::SetLispOptions { options };
                    this.update(cx, |_, cx| core::request(set, cx))?.await
                }
                other => other,
            };
            this.update(cx, |this, cx| {
                this.error = set.err().map(Into::into);
                this.look_for_sbcl(cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    fn render_need_sbcl(&self, cx: &mut Context<Self>) -> AnyElement {
        let running = self.install == Install::Running;
        let theme = cx.theme();
        let lines: Vec<&str> = self.output.lines().collect();
        let last = lines[lines.len().saturating_sub(LINES)..].join("\n");
        let computer = if cfg!(target_os = "macos") {
            "Mac"
        } else {
            "computer"
        };
        let about = format!(
            "SBCL is the Common Lisp compiler ZParen runs your code in. This {computer} does not \
             seem to have it."
        );
        let failed = (self.install == Install::Failed)
            .then(|| "Homebrew could not install SBCL. Its output is above.".into());
        let problems = self.error.iter().cloned().chain(failed);
        v_flex()
            .items_center()
            .gap_3()
            .max_w(px(560.))
            .child(div().text_xl().font_semibold().child("ZParen needs SBCL"))
            .child(
                div()
                    .text_center()
                    .text_color(theme.muted_foreground)
                    .child(about),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("install-sbcl")
                            .primary()
                            .label(if running {
                                "Installing with Homebrew…"
                            } else {
                                "Install with Homebrew"
                            })
                            .disabled(running)
                            .on_click(cx.listener(|this, _, _, cx| this.install(cx))),
                    )
                    .child(
                        Button::new("choose-sbcl")
                            .label("Choose sbcl…")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_sbcl(cx))),
                    )
                    .child(
                        Button::new("download-sbcl")
                            .label("Download from sbcl.org")
                            .on_click(|_, _, cx| cx.open_url(SBCL_DOWNLOADS)),
                    ),
            )
            .when(!last.is_empty(), |view| {
                view.child(
                    div()
                        .w_full()
                        .p_2()
                        .rounded(theme.radius)
                        .bg(theme.muted)
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .child(last),
                )
            })
            .children(problems.map(|p| div().text_sm().text_color(theme.danger).child(p)))
            .into_any_element()
    }

    /// Offers the course, or to go on with it. A finished one is not offered.
    fn render_course(&self, cx: &mut Context<Self>) -> Option<Div> {
        let course = self.course.as_ref()?.as_ref();
        if !settings::get(cx).learn_on_welcome || course.is_some_and(|c| c.done) {
            return None;
        }
        let (text, button) = match course {
            Some(found) => {
                let name = found.course.name();
                (
                    format!(
                        "Your {name} course is in {}. Continue from where you stopped.",
                        recent::name(&found.root)
                    ),
                    Button::new("continue-course")
                        .label(format!("Continue Learning {name}"))
                        .tooltip(found.root.display().to_string())
                        .on_click(|_, window, cx| {
                            window.dispatch_action(ContinueCourse.boxed_clone(), cx)
                        }),
                )
            }
            None => (
                "New to Lisp? A course project teaches Common Lisp, or Scheme on Chez Scheme, \
                 from your first form to writing macros, with tests for each exercise."
                    .into(),
                Button::new("learn-lisp")
                    .label("Learn Lisp…")
                    .on_click(|_, window, cx| window.dispatch_action(NewCourse.boxed_clone(), cx)),
            ),
        };
        Some(
            v_flex()
                .items_center()
                .gap_2()
                .pt_4()
                .max_w(px(440.))
                .text_sm()
                .child(
                    div()
                        .text_center()
                        .text_color(cx.theme().muted_foreground)
                        .child(text),
                )
                .child(button),
        )
    }

    fn render_projects(&self, cx: &mut Context<Self>) -> AnyElement {
        let course = self.render_course(cx);
        let theme = cx.theme();
        let recent = recent::projects(cx);
        let rows = recent.iter().enumerate().map(|(ix, path)| {
            let open = OpenRecent(path.clone());
            h_flex()
                .id(ix)
                .gap_2()
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .hover(|row| row.bg(theme.list_hover))
                .role(Role::Button)
                .aria_label(recent::name(path))
                .test_support()
                .child(Icon::new(IconName::Folder).small())
                .child(div().flex_none().child(recent::name(path)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child(recent::shown(path)),
                )
                .on_click(move |_, window, cx| window.dispatch_action(open.boxed_clone(), cx))
        });
        v_flex()
            .items_center()
            .gap_3()
            .child(div().text_2xl().font_semibold().child("ZParen"))
            .child(div().text_color(theme.muted_foreground).child(format!(
                "A live Common Lisp workbench on {}.",
                self.lisp.runtime().name()
            )))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("open-project")
                            .primary()
                            .label("Open Project…")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(OpenProject.boxed_clone(), cx)
                            }),
                    )
                    .child(
                        Button::new("new-project")
                            .icon(IconName::Plus)
                            .label("New Project…")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(NewProject.boxed_clone(), cx)
                            }),
                    ),
            )
            .children(course)
            .when(!recent.is_empty(), |view| {
                view.child(
                    v_flex()
                        .w(px(440.))
                        .pt_4()
                        .text_sm()
                        .child(
                            div()
                                .px_2()
                                .pb_1()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.muted_foreground)
                                .child("Recent"),
                        )
                        .children(rows),
                )
            })
            .into_any_element()
    }
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = if self.no_sbcl {
            self.render_need_sbcl(cx)
        } else {
            self.render_projects(cx)
        };
        v_flex()
            .id("welcome")
            .size_full()
            .overflow_y_scroll()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().text_3xl().text_color(cx.theme().link).child("λ"))
            .child(view)
    }
}
