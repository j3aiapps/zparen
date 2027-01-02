//! The debugger beside the REPL: what went wrong, the ways to go on, and the calls that led there.

use crate::core;
use crate::lisp::Dialect;
use crate::settings;
use crate::summary::{self, Condition, LocalKind, Owner, Row, Summary};
use crate::tour;
use gpui_kit::assets::IconName as MoreIcons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use zparen_core::ops::{Local, Op, Reply, StepKind};
use zparen_core::swank::{Debugger, Event, Thread};

/// A frame of a stopped thread. A thread has a debugger for each error under way, by level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameId {
    pub thread: Thread,
    pub level: i64,
    pub frame: i64,
}

pub enum DebuggerEvent {
    /// Show a frame's source, and mark the form it is at. With `go`, move there.
    ShowFrame {
        id: FrameId,
        go: bool,
    },
    /// The values of a frame's locals, to show beside its code.
    Values(FrameId, Vec<(String, String)>),
    Inspect(Op),
    /// Ask the assistant about the error.
    Explain,
    /// Show the course's lesson on restarts.
    Lesson,
    /// Write a stub for an undefined function, near the frame that calls it.
    Define {
        name: String,
        caller: Option<(PathBuf, u64)>,
    },
}

impl EventEmitter<DebuggerEvent> for DebuggerPanel {}

#[derive(Clone, Copy, PartialEq)]
pub enum Step {
    Into,
    Over,
    Out,
    Continue,
}

/// A thread in the debugger, with the errors it stopped for, the latest last. There is always one.
struct Stopped {
    thread: Thread,
    levels: Vec<Debugger>,
}

impl Stopped {
    fn top(&self) -> &Debugger {
        self.levels.last().expect("a stopped thread has a debugger")
    }
}

/// What the panel shows of the current debugger. A new debugger starts a new one.
struct View {
    /// None while Lisp says what went wrong, or when it cannot.
    summary: Option<Summary>,
    loading: bool,
    frame: Option<i64>,
    /// None while they load.
    locals: Option<Vec<Local>>,
    temporaries: bool,
    /// The opened folds, by their first frames.
    folds: HashSet<i64>,
    /// What the form run in the frame gave.
    answer: Option<String>,
    /// The restart that waits for a value, and why the last one did not do.
    asking: Option<summary::Restart>,
    refused: Option<String>,
    more: bool,
}

impl View {
    fn new() -> Self {
        Self {
            summary: None,
            loading: true,
            frame: None,
            locals: None,
            temporaries: false,
            folds: HashSet::new(),
            answer: None,
            asking: None,
            refused: None,
            more: false,
        }
    }
}

pub struct DebuggerPanel {
    stopped: Vec<Stopped>,
    current: Option<Thread>,
    view: View,
    /// Counts the views, so an answer about an earlier one is dropped.
    turn: usize,
    form: Entity<InputState>,
    value: Entity<InputState>,
    help: bool,
    focus: FocusHandle,
    pub root: Option<PathBuf>,
    pub dialect: Dialect,
    /// Whether a frame can restart or return a value, as in SBCL.
    leaves_frames: bool,
    /// The project is the Lisp course, which has a lesson on restarts.
    pub lisp_course: bool,
    /// The REPL's package, which forms are read in.
    package: Rc<RefCell<String>>,
    _events: [Subscription; 2],
}

/// The condition's type, without Swank's words around it.
pub fn condition_type(debugger: &Debugger) -> &str {
    let name = debugger.condition_type.trim();
    let name = name.strip_prefix("[Condition of type ").unwrap_or(name);
    name.strip_suffix(']').unwrap_or(name)
}

/// A condition as Lisp prints it. Swank names every interrupt as coming from Emacs, SLIME's home.
pub fn condition_text(condition: &str) -> String {
    match condition.strip_prefix("Interrupt from Emacs") {
        Some(rest) => format!("Interrupted{rest}"),
        None => condition.into(),
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

/// What the stepper is at, on one line, without the arguments.
fn step_form(condition: &str) -> String {
    let words: Vec<_> = condition.split_whitespace().collect();
    let line = words.join(" ");
    line.trim_end_matches("With arguments:")
        .trim_end()
        .to_string()
}

const FRAME_FORM: &str = "Evaluate in this frame, or a value to return…";

impl DebuggerPanel {
    /// Follows the running Lisp. Only SBCL's frames restart or return a value.
    pub fn set_leaves_frames(&mut self, leaves: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaves_frames == leaves {
            return;
        }
        self.leaves_frames = leaves;
        let hint = if leaves {
            FRAME_FORM
        } else {
            "Evaluate in this frame…"
        };
        self.form
            .update(cx, |form, cx| form.set_placeholder(hint, window, cx));
        cx.notify();
    }

    pub fn new(package: Rc<RefCell<String>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let form = cx.new(|cx| InputState::new(window, cx).placeholder(FRAME_FORM));
        let value = cx.new(|cx| {
            InputState::new(window, cx).placeholder("A Lisp form, such as 42 or (list 1 2)")
        });
        let _events = [
            cx.subscribe(&form, |this, _, event, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.evaluate(cx);
                }
                cx.notify();
            }),
            cx.subscribe(&value, |this, _, event, cx| match event {
                InputEvent::PressEnter { .. } => this.use_value(cx),
                InputEvent::Change => {
                    this.view.refused = None;
                    cx.notify();
                }
                _ => {}
            }),
        ];
        Self {
            stopped: Vec::new(),
            current: None,
            view: View::new(),
            turn: 0,
            form,
            value,
            lisp_course: false,
            help: false,
            focus: cx.focus_handle(),
            root: None,
            dialect: Dialect::CommonLisp,
            leaves_frames: true,
            package,
            _events,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.stopped.is_empty()
    }

    fn shown(&self) -> Option<&Stopped> {
        let current = self.stopped.iter().find(|s| Some(s.thread) == self.current);
        current.or(self.stopped.first())
    }

    fn debugger(&self) -> Option<&Debugger> {
        self.shown().map(Stopped::top)
    }

    /// What the assistant is asked about the error that shows.
    pub fn question(&self) -> Option<String> {
        let (summary, root) = (self.view.summary.as_ref(), self.root.as_deref());
        Some(summary::question(self.debugger()?, summary, root))
    }

    pub fn stepping(&self) -> bool {
        self.debugger().is_some_and(|d| d.stepping)
    }

    /// Whether the debugger that shows this frame is still open.
    pub fn has(&self, id: FrameId) -> bool {
        self.stopped
            .iter()
            .any(|s| s.thread == id.thread && s.levels.iter().any(|d| d.level == id.level))
    }

    pub fn lisp_event(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.debugger().map(|d| (d.thread, d.level));
        match event {
            Event::Debug(debugger) => {
                let mut debugger = debugger.clone();
                debugger.condition = condition_text(&debugger.condition);
                let (thread, level) = (debugger.thread, debugger.level);
                self.current = Some(thread);
                match self.stopped.iter_mut().find(|s| s.thread == thread) {
                    Some(stopped) => {
                        stopped.levels.retain(|d| d.level < level);
                        stopped.levels.push(debugger);
                    }
                    None => self.stopped.push(Stopped {
                        thread,
                        levels: vec![debugger],
                    }),
                }
                self.open(window, cx);
            }
            Event::DebugReturn { thread, level, .. } => {
                for stopped in self.stopped.iter_mut().filter(|s| s.thread == *thread) {
                    stopped.levels.retain(|d| d.level < *level);
                }
                self.stopped.retain(|s| !s.levels.is_empty());
                if self.debugger().map(|d| (d.thread, d.level)) != before {
                    self.open(window, cx);
                }
            }
            Event::Disconnected => {
                self.stopped.clear();
                self.view = View::new();
                self.turn += 1;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Shows the current debugger afresh, and asks Lisp about it.
    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turn += 1;
        self.view = View::new();
        for input in [&self.form, &self.value] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if let Some(debugger) = self.debugger().filter(|d| d.stepping) {
            let id = FrameId {
                thread: debugger.thread,
                level: debugger.level,
                frame: 0,
            };
            cx.emit(DebuggerEvent::ShowFrame { id, go: false });
        }
        self.read_summary(cx);
        cx.notify();
    }

    /// Asks again which frames run old code, after code changed.
    pub fn code_changed(&mut self, cx: &mut Context<Self>) {
        self.read_summary(cx);
    }

    fn read_summary(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.debugger().map(|d| d.thread) else {
            return;
        };
        if self.dialect != Dialect::CommonLisp {
            self.view.loading = false;
            return;
        }
        let root = self.root.as_ref().map(|r| r.display().to_string());
        self.ask(
            Op::DebuggerSummary { thread, root },
            cx,
            |this, reply, cx| {
                let first = this.view.loading;
                this.view.loading = false;
                this.view.summary = match reply {
                    Ok(Reply::Text { text }) => summary::parse(&text),
                    _ => None,
                };
                if first {
                    this.open_first_frame(cx);
                }
            },
        );
    }

    /// Opens the user's innermost frame, and shows its source.
    fn open_first_frame(&mut self, cx: &mut Context<Self>) {
        let Some(frame) = self
            .view
            .summary
            .as_ref()
            .and_then(|s| summary::first_frame(&s.frames))
        else {
            return;
        };
        let (index, source) = (frame.index, frame.file.is_some());
        // The stepper shows where it is.
        self.select(index, source && !self.stepping(), cx);
    }

    /// Asks Lisp about the current debugger. An answer that comes after it closed is dropped.
    fn ask(
        &mut self,
        op: Op,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Reply, String>, &mut Context<Self>) + 'static,
    ) {
        let turn = self.turn;
        let reply = core::lisp(op, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                if this.turn == turn {
                    done(this, reply, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Lisp answers these by unwinding, which Swank reports as an abort, so a failure says nothing.
    fn leave(&mut self, op: Op, cx: &mut Context<Self>) {
        core::lisp(op, cx).detach();
    }

    fn id_of(&self, frame: i64) -> Option<FrameId> {
        self.debugger().map(|d| FrameId {
            thread: d.thread,
            level: d.level,
            frame,
        })
    }

    fn select(&mut self, frame: i64, show_source: bool, cx: &mut Context<Self>) {
        let Some(id) = self.id_of(frame) else { return };
        self.view.frame = Some(frame);
        self.view.locals = None;
        self.view.temporaries = false;
        self.view.answer = None;
        if show_source {
            cx.emit(DebuggerEvent::ShowFrame { id, go: false });
        }
        let op = Op::FrameLocals {
            thread: id.thread,
            frame,
        };
        self.ask(op, cx, move |this, reply, cx| {
            if this.view.frame != Some(frame) {
                return;
            }
            this.view.locals = Some(match reply {
                Ok(Reply::Locals { items }) => items,
                _ => Vec::new(),
            });
            this.send_values(id, cx);
        });
        cx.notify();
    }

    fn send_values(&self, id: FrameId, cx: &mut Context<Self>) {
        if let Some(locals) = &self.view.locals {
            let values = locals.iter().map(|l| (l.name.clone(), l.value.clone()));
            cx.emit(DebuggerEvent::Values(id, values.collect()));
        }
    }

    fn evaluate(&mut self, cx: &mut Context<Self>) {
        let form = self.form.read(cx).value().trim().to_string();
        let (Some(debugger), Some(frame)) = (self.debugger(), self.view.frame) else {
            return;
        };
        if form.is_empty() {
            return;
        }
        let op = Op::EvalInFrame {
            thread: debugger.thread,
            frame,
            form,
            package: self.package.borrow().clone(),
        };
        self.ask(op, cx, |this, reply, _| {
            this.view.answer = match reply {
                Ok(Reply::Text { text }) => Some(text),
                Ok(_) => None,
                Err(message) => Some(message),
            }
        });
    }

    fn invoke(&mut self, index: i64, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Restart, cx);
        let Some(debugger) = self.debugger() else {
            return;
        };
        let op = Op::InvokeRestart {
            thread: debugger.thread,
            level: debugger.level,
            index,
        };
        self.leave(op, cx);
    }

    /// Goes on with a value. A form that fails leaves the debugger open, and says why.
    fn invoke_with(&mut self, index: i64, form: String, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Restart, cx);
        let Some(debugger) = self.debugger() else {
            return;
        };
        let op = Op::InvokeRestartWithValue {
            thread: debugger.thread,
            level: debugger.level,
            index,
            form,
            package: self.package.borrow().clone(),
        };
        self.ask(op, cx, |this, reply, _| {
            if let Ok(Reply::Text { text }) = reply
                && text.starts_with("Error")
            {
                this.view.refused = Some(text);
            }
        });
    }

    fn use_value(&mut self, cx: &mut Context<Self>) {
        let form = self.value.read(cx).value().trim().to_string();
        if let Some(restart) = self.view.asking.as_ref().filter(|_| !form.is_empty()) {
            self.invoke_with(restart.index, form, cx);
        }
    }

    pub fn abort(&mut self, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Restart, cx);
        if let Some(thread) = self.debugger().map(|d| d.thread) {
            self.leave(Op::DebuggerAbort { thread }, cx);
        }
    }

    /// Returns every stopped thread to its top level.
    pub fn close_all(&mut self, cx: &mut Context<Self>) {
        let threads: Vec<_> = self.stopped.iter().map(|s| s.thread).collect();
        for thread in threads {
            self.leave(Op::DebuggerTopLevel { thread }, cx);
        }
    }

    fn restart_frame(&mut self, frame: i64, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Restart, cx);
        if let Some(thread) = self.debugger().map(|d| d.thread) {
            self.leave(Op::RestartFrame { thread, frame }, cx);
        }
    }

    fn return_from_frame(&mut self, cx: &mut Context<Self>) {
        let form = self.form.read(cx).value().trim().to_string();
        if let (Some(debugger), Some(frame)) = (self.debugger(), self.view.frame) {
            let thread = debugger.thread;
            self.leave(
                Op::ReturnFromFrame {
                    thread,
                    frame,
                    form,
                },
                cx,
            );
        }
    }

    /// Moves the stepper. False when no thread is stepping.
    pub fn step(&mut self, step: Step, cx: &mut Context<Self>) -> bool {
        let Some(debugger) = self.debugger().filter(|d| d.stepping) else {
            return false;
        };
        let how = match step {
            Step::Into => StepKind::Into,
            Step::Over => StepKind::Over,
            Step::Out => StepKind::Out,
            Step::Continue => {
                // A step has STEP-CONTINUE, and a breakpoint has CONTINUE.
                let on = |name: &str| matches!(name, "STEP-CONTINUE" | "CONTINUE");
                let index = debugger.restarts.iter().position(|r| on(&r.name));
                if let Some(index) = index {
                    self.invoke(index as i64, cx);
                }
                return true;
            }
        };
        let op = Op::Step {
            thread: debugger.thread,
            frame: 0,
            how,
        };
        self.leave(op, cx);
        true
    }

    /// The keys SLIME's debugger has. In the panel's inputs they are text.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing = [&self.form, &self.value]
            .iter()
            .any(|input| input.focus_handle(cx).is_focused(window));
        let stroke = &event.keystroke;
        if typing || stroke.modifiers.modified() {
            return;
        }
        let count = self.debugger().map_or(0, |d| d.restarts.len()) as i64;
        match stroke.key.as_str() {
            "q" => self.abort(cx),
            "s" if self.step(Step::Into, cx) => {}
            "x" if self.step(Step::Over, cx) => {}
            "o" if self.step(Step::Out, cx) => {}
            "c" if self.step(Step::Continue, cx) => {}
            digit => match digit.parse::<i64>() {
                Ok(index) if index < count => self.invoke(index, cx),
                _ => return,
            },
        }
        cx.stop_propagation();
    }

    /// A file as a path from the project, or its name when it is elsewhere.
    fn shown_path(&self, path: &str) -> String {
        let path = Path::new(path);
        let inside = self
            .root
            .as_ref()
            .and_then(|root| path.strip_prefix(root).ok());
        match inside.or(path.file_name().map(Path::new)) {
            Some(shown) => shown.display().to_string(),
            None => path.display().to_string(),
        }
    }

    fn render_threads(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.stopped.len() < 2 {
            return None;
        }
        let current = self.shown().map(|s| s.thread);
        let choices = self.stopped.iter().enumerate().map(|(ix, stopped)| {
            let thread = stopped.thread;
            let name = match thread {
                Thread::Id(id) => format!("thread {id}"),
                Thread::T | Thread::Repl => "repl".into(),
            };
            let condition: String = first_line(&stopped.top().condition)
                .chars()
                .take(36)
                .collect();
            Button::new(("thread", ix))
                .xsmall()
                .map(|b| {
                    if current == Some(thread) {
                        b.outline()
                    } else {
                        b.ghost()
                    }
                })
                .label(format!("{name}  {condition}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.current = Some(thread);
                    this.open(window, cx);
                }))
        });
        Some(band(cx).flex_wrap().gap_1().children(choices))
    }

    /// Says that an error came while the debugger was open for another one, with the way back.
    fn render_levels(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let levels = &self.shown()?.levels;
        let earlier = levels.len().checked_sub(2).map(|ix| &levels[ix])?;
        let theme = cx.theme();
        Some(
            band(cx)
                .bg(theme.muted)
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child("A new error, while the debugger was open for:")
                        .child(
                            div()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.foreground)
                                .child(first_line(&earlier.condition).to_string()),
                        ),
                )
                .child(
                    Button::new("earlier")
                        .small()
                        .label("Back to the earlier error")
                        .tooltip("Leave this error and go back to the earlier one (q)")
                        .on_click(cx.listener(|this, _, _, cx| this.abort(cx))),
                ),
        )
    }

    fn render_help(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let leaves_frames = self.leaves_frames;
        let panel = cx.weak_entity();
        let course = self.lisp_course.then(|| panel.clone());
        Popover::new("debugger-help")
            .open(self.help)
            .on_open_change(move |open, _, cx| {
                panel
                    .update(cx, |this, cx| {
                        this.help = *open;
                        cx.notify();
                    })
                    .ok();
            })
            .trigger(
                Button::new("help")
                    .xsmall()
                    .ghost()
                    .icon(MoreIcons::CircleQuestionMark)
                    .accessibility_label("How the debugger works")
                    .tooltip("How the debugger works"),
            )
            .content(move |_, _, _| {
                let lesson = course.clone().map(|panel| {
                    let lesson = Button::new("restarts-lesson")
                        .small()
                        .label("Lesson: Conditions and restarts")
                        .on_click(move |_, _, cx| {
                            panel
                                .update(cx, |this, cx| {
                                    this.help = false;
                                    cx.emit(DebuggerEvent::Lesson);
                                    cx.notify();
                                })
                                .ok();
                        });
                    h_flex().child(lesson)
                });
                let topic = |name: &'static str, text: &'static str| {
                    v_flex()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(text)
                };
                v_flex()
                    .w(px(380.))
                    .gap_2()
                    .text_sm()
                    .child(topic(
                        "The error",
                        "It stopped your code where it happened. Nothing is lost: the calls that led \
                         here wait for you to choose how to go on.",
                    ))
                    .child(topic(
                        "Restarts",
                        "They are the ways to go on. Abort gives up and goes back to the REPL. Others \
                         retry, or go on with a value you give.",
                    ))
                    .child(topic(
                        "Frames",
                        "They are the calls that led here, the innermost first. Yours show, and Lisp's \
                         fold. Click one to see its values, and to evaluate a form with them.",
                    ))
                    .child(topic(
                        "Fix and go on",
                        match leaves_frames {
                            true => {
                                "Change the function and compile it. Restart frame then runs the new \
                                 code from that call."
                            }
                            false => {
                                "Change the function and compile it. Then choose Run the input again."
                            }
                        },
                    ))
                    .child(topic(
                        "Levels",
                        "An error while the debugger is open opens another level. Back to the earlier \
                         error leaves it.",
                    ))
                    .children(lesson)
            })
    }

    /// The first line of the panel: the condition's type, and what to do about the whole error.
    fn render_kind(
        &self,
        debugger: &Debugger,
        color: Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let thread = debugger.thread;
        let common_lisp = self.dialect == Dialect::CommonLisp;
        h_flex()
            .gap_2()
            .text_xs()
            .text_color(color)
            .child(Icon::new(MoreIcons::Bug).xsmall())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(condition_type(debugger).to_string()),
            )
            .when(debugger.level > 1, |row| {
                row.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .rounded_full()
                        .bg(theme.muted)
                        .text_color(theme.foreground)
                        .child(format!("level {}", debugger.level)),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("explain-error")
                    .xsmall()
                    .ghost()
                    .icon(MoreIcons::Sparkles)
                    .label("Explain")
                    .tooltip("Ask the assistant what went wrong and how to fix it")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DebuggerEvent::Explain))),
            )
            .when(common_lisp, |row| {
                row.child(
                    Button::new("inspect-condition")
                        .xsmall()
                        .ghost()
                        .icon(IconName::Eye)
                        .label("Inspect")
                        .tooltip("Inspect the condition object")
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(DebuggerEvent::Inspect(Op::InspectCondition { thread }))
                        })),
                )
                .child(self.render_help(cx))
            })
    }

    /// What went wrong in plain words, and the ways to go on.
    fn render_plain(
        &self,
        debugger: &Debugger,
        summary: &Summary,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let color = match summary.kind {
            Condition::Error => theme.danger,
            Condition::Warning => theme.warning,
            _ => theme.primary,
        };
        let suggest = !summary.suggestions.is_empty() || summary.define.is_some();
        v_flex()
            .flex_none()
            .child(
                v_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(self.render_kind(debugger, color, cx))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(code_text(&summary.title, cx)),
                    )
                    .children(summary.detail.as_ref().map(|detail| {
                        div()
                            .text_color(theme.muted_foreground)
                            .child(code_text(detail, cx))
                    }))
                    .when(suggest, |head| {
                        head.child(self.render_suggestions(summary, cx))
                    }),
            )
            .child(self.render_restarts(summary, cx))
            .children(self.render_asking(cx))
    }

    fn render_suggestions(
        &self,
        summary: &Summary,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let use_value = summary
            .restarts
            .iter()
            .find(|r| r.role == summary::Role::Value)
            .map(|r| r.index);
        let names = summary.suggestions.iter().enumerate().map(|(ix, name)| {
            let form = name.clone();
            Button::new(("suggestion", ix))
                .xsmall()
                .outline()
                .label(name.clone())
                .disabled(use_value.is_none())
                .tooltip(format!("Use {name} instead"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(index) = use_value {
                        this.invoke_with(index, form.clone(), cx);
                    }
                }))
        });
        let caller = summary::first_frame(&summary.frames)
            .and_then(|f| Some((PathBuf::from(f.file.as_ref()?), f.line.unwrap_or(u64::MAX))));
        let define = summary.define.clone().map(|name| {
            Button::new("define")
                .xsmall()
                .icon(IconName::Plus)
                .label(format!("Define {name}"))
                .tooltip("Write a stub to fill in, after the form that calls it")
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(DebuggerEvent::Define {
                        name: name.clone(),
                        caller: caller.clone(),
                    })
                }))
        });
        h_flex()
            .flex_wrap()
            .gap_1p5()
            .when(!summary.suggestions.is_empty(), |row| {
                row.child("Did you mean").children(names).child("?")
            })
            .children(define)
    }

    fn render_restarts(&self, summary: &Summary, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let groups = summary::restart_groups(&summary.restarts);
        let abort = groups.abort.map(|restart| {
            Button::new("abort")
                .small()
                .label(format!("{}  q", plain(&restart.label)))
                .tooltip("Stop, and go back to where you were (q)")
                .on_click(cx.listener(|this, _, _, cx| this.abort(cx)))
        });
        let main = groups.main.into_iter().map(|restart| {
            let asked = self.view.asking.as_ref() == Some(restart);
            let restart = restart.clone();
            Button::new(("restart", restart.index as usize))
                .small()
                .outline()
                .selected(asked)
                .label(format!("{}  {}", plain(&restart.label), restart.index))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if restart.prompt.is_none() {
                        return this.invoke(restart.index, cx);
                    }
                    this.view.refused = None;
                    this.view.asking = (!asked).then(|| restart.clone());
                    if !asked {
                        this.value.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                    }
                    cx.notify();
                }))
        });
        let more = groups.more.iter().map(|restart| {
            let index = restart.index;
            Button::new(("more-restart", index as usize))
                .small()
                .ghost()
                .label(format!("{index}  {}", plain(&restart.label)))
                .on_click(cx.listener(move |this, _, _, cx| this.invoke(index, cx)))
        });
        let has_more = !groups.more.is_empty();
        v_flex()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(abort)
                    .children(main)
                    .when(has_more, |row| {
                        row.child(
                            Button::new("more")
                                .small()
                                .ghost()
                                .label(if self.view.more { "Less" } else { "More" })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view.more = !this.view.more;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(self.view.more, |rows| {
                rows.child(v_flex().items_start().children(more))
            })
    }

    /// Asks for the value a restart such as USE-VALUE takes.
    fn render_asking(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let restart = self.view.asking.as_ref()?;
        let theme = cx.theme();
        let empty = self.value.read(cx).value().trim().is_empty();
        let prompt = restart.prompt.as_deref().unwrap_or("A value");
        Some(
            v_flex()
                .gap_1()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.view.asking = None;
                    this.focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(code_text(prompt, cx)),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Input::new(&self.value)
                                .small()
                                .font_family(theme.mono_font_family.clone())
                                .aria_label("Value for the restart"),
                        )
                        .child(
                            Button::new("use-value")
                                .small()
                                .primary()
                                .label("Use")
                                .disabled(empty)
                                .on_click(cx.listener(|this, _, _, cx| this.use_value(cx))),
                        ),
                )
                .children(self.view.refused.clone().map(|why| {
                    div()
                        .text_color(theme.danger)
                        .font_family(theme.mono_font_family.clone())
                        .child(why)
                })),
        )
    }

    fn render_stepper(&self, debugger: &Debugger, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let summary = self.view.summary.as_ref();
        let breakpoint = match summary {
            Some(summary) => summary.kind == Condition::Breakpoint,
            None => debugger.condition.starts_with("Breakpoint at"),
        };
        let steps = [
            (
                Step::Into,
                Icon::new(MoreIcons::ArrowDownToDot),
                "Into",
                "f7",
            ),
            (Step::Over, Icon::new(MoreIcons::RedoDot), "Over", "f8"),
            (
                Step::Out,
                Icon::new(MoreIcons::ArrowUpFromDot),
                "Out",
                "shift-f8",
            ),
            (Step::Continue, Icon::new(IconName::Play), "Continue", "f9"),
        ];
        let buttons = steps.into_iter().map(|(step, icon, label, key)| {
            let key = Keystroke::parse(key).map(|k| Kbd::format(&k));
            let key = key.unwrap_or_default();
            Button::new(label)
                .small()
                .outline()
                .icon(icon)
                .label(format!("{label}  {key}"))
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.step(step, cx);
                }))
        });
        let at = match summary.filter(|_| breakpoint) {
            Some(summary) => v_flex()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(code_text(&summary.title, cx)),
                )
                .children(summary.detail.as_ref().map(|detail| {
                    div()
                        .text_color(theme.muted_foreground)
                        .child(code_text(detail, cx))
                })),
            None => v_flex()
                .font_family(theme.mono_font_family.clone())
                .child(step_form(&debugger.condition)),
        };
        v_flex()
            .flex_none()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.primary)
                    .child(Icon::new(MoreIcons::ArrowDownToDot).xsmall())
                    .child(if breakpoint { "Breakpoint" } else { "Stepping" })
                    .child(div().flex_1())
                    .child(
                        Button::new("abort")
                            .xsmall()
                            .ghost()
                            .label("Abort  q")
                            .tooltip("Stop stepping and abort (q)")
                            .on_click(cx.listener(|this, _, _, cx| this.abort(cx))),
                    ),
            )
            .child(at)
            .child(h_flex().flex_wrap().gap_1p5().children(buttons))
    }

    /// Lisp's own view: the whole condition, and every restart.
    fn render_condition(
        &self,
        debugger: &Debugger,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let restarts = debugger.restarts.iter().enumerate().map(|(ix, restart)| {
            let name = restart.name.trim_start_matches('*');
            let description = restart.description.replace("SLIME's ", "");
            Button::new(("restart", ix))
                .small()
                .ghost()
                .label(format!(
                    "{ix}  {name}  {}",
                    description.replace("SLIME ", "")
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.invoke(ix as i64, cx)))
        });
        v_flex()
            .flex_none()
            .child(
                v_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(self.render_kind(debugger, theme.danger, cx))
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .child(debugger.condition.clone()),
                    ),
            )
            .child(
                v_flex()
                    .items_start()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .children(restarts),
            )
    }

    /// While Lisp says what went wrong: the condition's first line, and the way out.
    fn render_loading(&self, debugger: &Debugger, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        v_flex()
            .flex_none()
            .gap_1()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(self.render_kind(debugger, theme.danger, cx))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(first_line(&debugger.condition).to_string()),
            )
            .child(
                h_flex().child(
                    Button::new("abort")
                        .small()
                        .label("Abort  q")
                        .on_click(cx.listener(|this, _, _, cx| this.abort(cx))),
                ),
            )
    }

    /// Offers to run the new code in a frame that runs a definition from before the last change.
    fn render_stale(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let frame = summary::stale_frame(&self.view.summary.as_ref()?.frames)?;
        let index = frame.index;
        let text = format!(
            "You changed `{}`. Restart frame {index} to run the new definition.",
            frame.name
        );
        Some(
            band(cx)
                .child(div().flex_1().min_w_0().child(code_text(&text, cx)))
                .child(
                    Button::new("restart-stale")
                        .small()
                        .primary()
                        .icon(MoreIcons::RotateCcw)
                        .label(format!("Restart frame {index}"))
                        .on_click(cx.listener(move |this, _, _, cx| this.restart_frame(index, cx))),
                ),
        )
    }

    fn render_frame(
        &self,
        index: i64,
        text: &str,
        frame: Option<&summary::Frame>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let selected = self.view.frame == Some(index);
        let yours = frame.is_some_and(|f| f.owner == Owner::Yours);
        let source = frame.is_some_and(|f| f.file.is_some());
        let place = frame
            .filter(|_| yours)
            .and_then(|f| Some((f.file.as_deref()?, f.line)))
            .map(|(file, line)| match line {
                Some(line) => format!("{}:{line}", self.shown_path(file)),
                None => self.shown_path(file),
            });
        let call = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let row = h_flex()
            .id(("frame", index as usize))
            .role(Role::Button)
            .aria_label(call.clone())
            .test_support()
            .gap_2()
            .px_3()
            .py_0p5()
            .cursor_pointer()
            .text_color(if yours || selected || frame.is_none() {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .when(selected, |row| row.bg(theme.list_active))
            .hover(|row| row.bg(theme.list_hover))
            .child(
                div()
                    .w_5()
                    .flex_none()
                    .text_color(theme.muted_foreground)
                    .child(index.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .child(call),
            )
            .when(frame.is_some_and(|f| f.stale), |row| {
                row.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .rounded_full()
                        .bg(theme.warning.opacity(0.2))
                        .child("changed"),
                )
            })
            .children(place.map(|place| {
                div()
                    .flex_none()
                    .text_color(theme.muted_foreground)
                    .child(place)
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if selected {
                    this.view.frame = None;
                    cx.notify();
                } else {
                    this.select(index, source, cx);
                }
            }));
        v_flex().child(row).when(selected, |rows| {
            rows.child(self.render_detail(index, frame, cx))
        })
    }

    /// A frame's values, and what can be done with it.
    fn render_detail(
        &self,
        index: i64,
        frame: Option<&summary::Frame>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let common_lisp = self.dialect == Dialect::CommonLisp;
        let note = |text: &'static str| div().text_color(theme.muted_foreground).child(text);
        let mut rows = v_flex()
            .gap_0p5()
            .pl(px(40.))
            .pr_3()
            .py_1p5()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.4));
        match &self.view.locals {
            None => rows = rows.child(note("Loading locals…")),
            Some(locals) if locals.is_empty() => {
                rows = rows.child(note(
                    "No locals available. Compile with (debug 3) for more.",
                ));
            }
            Some(locals) => {
                let kind = |l: &Local| {
                    frame.map_or(LocalKind::Local, |f| summary::local_kind(&l.name, &f.args))
                };
                let of = |want: LocalKind| locals.iter().filter(move |l| kind(l) == want);
                let show = |l: &Local| self.render_local(index, l, cx).into_any_element();
                if of(LocalKind::Argument).next().is_some() {
                    rows = rows
                        .child(note("Arguments"))
                        .children(of(LocalKind::Argument).map(show));
                }
                if frame.is_some() && of(LocalKind::Local).next().is_some() {
                    rows = rows.child(note("Locals"));
                }
                rows = rows.children(of(LocalKind::Local).map(show));
                let made = of(LocalKind::Temporary).count();
                if made > 0 {
                    let label = format!(
                        "{} {made} compiler temporar{}",
                        if self.view.temporaries {
                            "Hide"
                        } else {
                            "Show"
                        },
                        if made == 1 { "y" } else { "ies" }
                    );
                    rows = rows.child(
                        h_flex().child(
                            Button::new("temporaries")
                                .xsmall()
                                .ghost()
                                .label(label)
                                .tooltip(
                                    "Names the compiler made, such as for an argument of format",
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view.temporaries = !this.view.temporaries;
                                    cx.notify();
                                })),
                        ),
                    );
                }
                if self.view.temporaries {
                    rows = rows.children(of(LocalKind::Temporary).map(show));
                }
            }
        }
        let restartable = self
            .debugger()
            .and_then(|d| d.frames.iter().find(|f| f.index == index))
            .map(|f| f.restartable)
            .or(frame.map(|f| f.restartable))
            .unwrap_or(false);
        let empty = self.form.read(cx).value().trim().is_empty();
        let actions = h_flex()
            .flex_wrap()
            .gap_1p5()
            .pt_1()
            .child(
                Button::new("show-source")
                    .small()
                    .label("Show source")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(id) = this.id_of(index) {
                            cx.emit(DebuggerEvent::ShowFrame { id, go: true });
                            this.send_values(id, cx);
                        }
                    })),
            )
            .when(common_lisp && self.leaves_frames, |row| {
                row.child(
                    Button::new("restart-frame")
                        .small()
                        .icon(MoreIcons::RotateCcw)
                        .label("Restart frame")
                        .disabled(!restartable)
                        .tooltip(if restartable {
                            "Unwind to this frame and call it again, with the current definitions"
                        } else {
                            "This frame cannot be restarted"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.restart_frame(index, cx))),
                )
                .child(
                    Button::new("return-value")
                        .small()
                        .label("Return value")
                        .disabled(empty)
                        .tooltip("Make this frame return the value of the form below")
                        .on_click(cx.listener(|this, _, _, cx| this.return_from_frame(cx))),
                )
            });
        rows.child(actions)
            .child(
                Input::new(&self.form)
                    .small()
                    .font_family(theme.mono_font_family.clone())
                    .aria_label("Form for the frame"),
            )
            .children(self.view.answer.as_ref().map(|answer| {
                div()
                    .pt_1()
                    .font_family(theme.mono_font_family.clone())
                    .child(code_text(answer, cx))
            }))
    }

    fn render_local(
        &self,
        frame: i64,
        local: &Local,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let var = local.id;
        let inspectable = self.dialect == Dialect::CommonLisp;
        h_flex()
            .items_start()
            .gap_3()
            .font_family(theme.mono_font_family.clone())
            .child(
                div()
                    .w(px(110.))
                    .flex_none()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(summary::bare_name(&local.name)),
            )
            .child(
                div()
                    .id(("local", var as usize))
                    .flex_1()
                    .min_w_0()
                    .child(local.value.clone())
                    .when(inspectable, |value| {
                        value
                            .role(Role::Button)
                            .aria_label(format!("Inspect {}", summary::bare_name(&local.name)))
                            .cursor_pointer()
                            .hover(|value| value.text_color(theme.primary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(thread) = this.debugger().map(|d| d.thread) {
                                    cx.emit(DebuggerEvent::Inspect(Op::InspectFrameVar {
                                        thread,
                                        frame,
                                        var,
                                    }))
                                }
                            }))
                    })
                    .test_support(),
            )
    }

    fn render_backtrace(
        &self,
        debugger: &Debugger,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let details = settings::get(cx).debugger_details;
        let summary = self.view.summary.as_ref().filter(|s| !s.frames.is_empty());
        let head = h_flex()
            .px_3()
            .pt_2()
            .pb_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().flex_1().child("Backtrace"))
            .when(self.view.summary.is_some(), |row| {
                row.child(
                    Button::new("details")
                        .xsmall()
                        .ghost()
                        .label(if details { "Show less" } else { "Show everything" })
                        .tooltip(if details {
                            "Show the plain-words view"
                        } else {
                            "Show Lisp's own text: the whole condition, every restart and every frame"
                        })
                        .on_click(|_, _, cx| {
                            settings::update(cx, |s| s.debugger_details = !s.debugger_details)
                        }),
                )
            });
        let frames: Vec<AnyElement> = match summary {
            Some(summary) if details => summary
                .frames
                .iter()
                .map(|f| {
                    self.render_frame(f.index, &f.call, Some(f), cx)
                        .into_any_element()
                })
                .collect(),
            Some(summary) => summary::frame_rows(&summary.frames, &self.view.folds)
                .into_iter()
                .map(|row| match row {
                    Row::Frame(f) => self
                        .render_frame(f.index, &f.call, Some(f), cx)
                        .into_any_element(),
                    Row::Fold(run) => {
                        let first = run[0].index;
                        div()
                            .id(("fold", first as usize))
                            .role(Role::Button)
                            .aria_label(summary::fold_label(run))
                            .test_support()
                            .px_3()
                            .py_0p5()
                            .cursor_pointer()
                            .text_color(theme.muted_foreground)
                            .hover(|row| row.bg(theme.list_hover))
                            .child(format!("… {}", summary::fold_label(run)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.view.folds.insert(first);
                                cx.notify();
                            }))
                            .into_any_element()
                    }
                })
                .collect(),
            None => debugger
                .frames
                .iter()
                .map(|f| {
                    self.render_frame(f.index, &f.description, None, cx)
                        .into_any_element()
                })
                .collect(),
        };
        v_flex().flex_none().pb_2().child(head).children(frames)
    }
}

/// A row across the panel, with a line under it.
fn band(cx: &App) -> Div {
    h_flex()
        .flex_none()
        .gap_2()
        .px_3()
        .py_1p5()
        .border_b_1()
        .border_color(cx.theme().border)
}

fn plain(text: &str) -> String {
    summary::code_parts(text).0
}

/// A text with its code in the code font.
fn code_text(text: &str, cx: &App) -> StyledText {
    let theme = cx.theme();
    let (text, code) = summary::code_parts(text);
    let style = HighlightStyle {
        background_color: Some(theme.muted),
        ..Default::default()
    };
    let font = theme.mono_font_family.clone();
    StyledText::new(text)
        .with_highlights(code.iter().map(|range| (range.clone(), style)))
        .with_font_family_overrides(code.iter().map(|range| (range.clone(), font.clone())))
}

impl Render for DebuggerPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel = v_flex()
            .id("debugger")
            .size_full()
            .key_context("Debugger")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .overflow_y_scroll()
            .text_sm()
            .bg(theme.background);
        let Some(debugger) = self.debugger() else {
            return panel;
        };
        let details = settings::get(cx).debugger_details;
        let head = match &self.view.summary {
            _ if debugger.stepping => self.render_stepper(debugger, cx).into_any_element(),
            Some(summary) if !details => {
                self.render_plain(debugger, summary, cx).into_any_element()
            }
            None if self.view.loading && !details => {
                self.render_loading(debugger, cx).into_any_element()
            }
            _ => self.render_condition(debugger, cx).into_any_element(),
        };
        panel
            .children(self.render_threads(cx))
            .children(self.render_levels(cx))
            .child(head)
            .children(self.render_stale(cx))
            .child(self.render_backtrace(debugger, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{condition_type, step_form};
    use zparen_core::swank::{Debugger, Thread};

    #[test]
    fn says_the_condition_type_and_the_step_on_one_line() {
        let debugger = Debugger {
            thread: Thread::Repl,
            level: 1,
            condition: String::new(),
            condition_type: "   [Condition of type DIVISION-BY-ZERO]".into(),
            restarts: Vec::new(),
            frames: Vec::new(),
            stepping: false,
        };
        assert_eq!(condition_type(&debugger), "DIVISION-BY-ZERO");
        let step = "Evaluating call:\n  (GREET \"world\")\nWith arguments:\n  ";
        assert_eq!(step_form(step), "Evaluating call: (GREET \"world\")");
    }
}
