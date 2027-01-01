//! The REPL: what was typed and printed, and the input line.

use crate::assist::Assist;
use crate::colors;
use crate::core;
use crate::edits::{By, Edits, Stage};
use crate::help::{CallHint, DocTip};
use crate::history::{self, HistorySearch, SearchEvent};
use crate::indent::{self, Specs};
use crate::lambda::Lambdas;
use crate::lisp::{self, Dialect};
use crate::repl_menu::{self, Do, ReplDo, What};
use crate::semantic::{self, Heads};
use crate::settings;
use crate::tour;
use crate::traces::Traces;
pub use crate::transcript::EntryKind;
use crate::transcript::{self, Transcript};
use crate::values::Values;
use crate::vim::keys::{App as AppCommand, Key};
use crate::vim::{Effect, Mode, View, Vim};
use crate::vim_keys::{self, Keys, Target, VimHost};
use gpui_kit::base::input::{MoveDown, MoveUp};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Editor, EditorState, Enter, HoverProvider, InputEvent, Paste, Redo, Rope, RopeExt as _, Undo,
};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::{ActiveTheme, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use lsp_types::{Hover, HoverContents, MarkedString};
use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use zparen_core::ops::Op;
use zparen_core::session::Runtime;
use zparen_core::swank::{ChannelMessage, Event, Thread};
use zparen_core::workbench::Request;

actions!(repl, [Interrupt, ClearRepl, SearchHistory]);

const CONTEXT: &str = "Repl";

/// The editors, as [`VimHost`] numbers them.
const INPUT: usize = 0;
const TRANSCRIPT: usize = 1;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-c", Interrupt, Some(CONTEXT)),
        KeyBinding::new("ctrl-r", SearchHistory, Some(CONTEXT)),
        KeyBinding::new(with_mod!("k"), ClearRepl, Some(CONTEXT)),
    ]);
    // Elsewhere this key opens the assistant.
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("ctrl-l", ClearRepl, Some(CONTEXT))]);
    }
}

/// What a line typed now answers.
enum Asked {
    /// Lisp reads standard input.
    Line { thread: Thread, tag: i64 },
    /// Lisp asks a yes-or-no question.
    YesNo { thread: Thread, tag: i64 },
    /// The REPL's own thread reads standard input.
    Own,
}

/// The thread that runs the input.
pub enum Runs {
    /// The one that Lisp starts with.
    Main,
    /// One of its own, once it started.
    Own(Option<Listener>),
}

pub struct Listener {
    channel: i64,
    thread: i64,
}

/// What the REPL asks of the window.
pub enum ReplEvent {
    /// For the status bar.
    Say(SharedString),
    /// A name and the package it is read in.
    Definition(String, String),
    References(String, String),
    Documentation(String, String),
    Inspect(Op),
    /// Ask the assistant about text, read in a package: at once, or with the user's question.
    Ask {
        what: What,
        text: String,
        package: String,
        now: bool,
    },
}

impl EventEmitter<ReplEvent> for Repl {}

pub struct Repl {
    runs: Runs,
    input: Entity<EditorState>,
    vim: vim_keys::Editor,
    keys: Keys,
    transcript: Rc<RefCell<Transcript>>,
    /// Shows the transcript, which only [`Self::flush`] changes.
    log: Entity<EditorState>,
    log_edits: Edits,
    log_vim: vim_keys::Editor,
    log_view: LogView,
    /// Text waits for [`Self::flush`].
    flushing: bool,
    window: AnyWindowHandle,
    /// What Vim says, for the status bar.
    message: SharedString,
    package: Rc<RefCell<String>>,
    /// The project's folder, which Racket's module names are shown from.
    pub project: Option<PathBuf>,
    dialect: Dialect,
    /// The Lisp that ran last.
    runtime: Runtime,
    /// The place in the history shown in the input, and what was typed before.
    recalled: Option<(usize, String)>,
    /// Requests that evaluate and have not answered.
    running: usize,
    asked: Option<Asked>,
    /// The results in the input.
    values: Values,
    traces: Entity<Traces>,
    search: Option<(Entity<HistorySearch>, Subscription)>,
    edits: Edits,
    heads: Heads,
    lambdas: Lambdas,
    log_lambdas: Lambdas,
    doc_tip: Option<DocTip>,
    /// The arguments of the call at the cursor, here or in a file.
    pub call_hint: Entity<CallHint>,
    _events: [Subscription; 4],
}

/// Where the transcript was when it was last drawn, to stay at its end when it grows.
#[derive(Clone, Copy, PartialEq)]
struct LogView {
    at_end: bool,
    height: f64,
    size: Size<Pixels>,
}

impl Repl {
    pub fn new(
        runs: Runs,
        call_hint: Entity<CallHint>,
        traces: Entity<Traces>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let package = Rc::new(RefCell::new(lisp::USER_PACKAGE.to_string()));
        let input = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .indent_guides(false)
                .submit_on_enter(true)
        });
        let log = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .indent_guides(false)
                .scroll_beyond_last_line(Some(0))
        });
        log.update(cx, |log, cx| log.set_readonly(true, cx));
        let _events = [
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter {
                    secondary,
                    shift: false,
                } => this.enter(*secondary, window, cx),
                InputEvent::Change => this.follow_input(By::User, window, cx),
                _ => {}
            }),
            cx.observe_in(&input, window, |this, _, window, cx| {
                this.follow_input(By::User, window, cx)
            }),
            cx.observe_in(&log, window, |this, _, window, cx| {
                this.follow_log(window, cx)
            }),
            semantic::on_change(cx, |this, cx| this.color_heads(cx)),
        ];
        let heads = Heads::new(&input, cx);
        let lambdas = Lambdas::new(&input, cx);
        let log_lambdas = Lambdas::new(&log, cx);
        let mut this = Self {
            runs,
            vim: vim_keys::Editor::new(&input, cx),
            input,
            keys: Keys::new(window, cx),
            transcript: Default::default(),
            log_vim: vim_keys::Editor::new(&log, cx),
            log,
            log_edits: Edits::new(String::new()),
            log_view: LogView {
                at_end: true,
                height: 0.,
                size: Size::default(),
            },
            flushing: false,
            window: window.window_handle(),
            message: SharedString::default(),
            package,
            project: None,
            dialect: Dialect::CommonLisp,
            runtime: Runtime::Sbcl,
            recalled: None,
            running: 0,
            asked: None,
            values: Values::default(),
            traces,
            search: None,
            edits: Edits::new(String::new()),
            heads,
            lambdas,
            log_lambdas,
            doc_tip: None,
            call_hint,
            _events,
        };
        this.set_dialect(Dialect::CommonLisp, cx);
        this.apply_settings(window, cx);
        this.type_at_end(window, cx);
        this
    }

    /// Reads and completes the input as `dialect`, the language of the running Lisp.
    pub fn set_dialect(&mut self, dialect: Dialect, cx: &mut Context<Self>) {
        self.dialect = dialect;
        self.input.update(cx, |input, cx| {
            input.set_highlighter_factory(colors::highlighter_factory(cx), cx);
            input.set_highlighter(dialect.id(), cx);
        });
        let transcript = self.transcript.clone();
        self.log.update(cx, |log, cx| {
            log.set_highlighter_factory(transcript::highlighter_factory(transcript, cx), cx);
            log.set_highlighter("transcript", cx);
            log.lsp_mut().hover_provider = Some(Rc::new(ValueTip(self.transcript.clone())));
        });
        self.offer_help(cx);
        self.heads.redraw();
        self.color_heads(cx);
        cx.notify();
    }

    fn show_log_lambdas(&mut self, cx: &mut Context<Self>) {
        let len = self.log.read(cx).text().len();
        let places = self.transcript.borrow().lambdas(len);
        self.log_lambdas.show(&self.log, &places, cx);
    }

    fn color_heads(&mut self, cx: &mut Context<Self>) {
        let package = self.package();
        self.heads.follow(&self.input, self.dialect, package, cx);
        self.lambdas.follow(&self.input, self.dialect, cx);
    }

    /// Asks for what goes with the input and the cursor, after either changed.
    fn follow_help(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.color_heads(cx);
        if self.doc_tip.take_if(|tip| !tip.holds(cx)).is_some() {
            cx.notify();
        }
        if !self.input.focus_handle(cx).is_focused(window) {
            return;
        }
        let (input, dialect, code) = (self.input.clone(), self.dialect, self.asked.is_none());
        let package = Some(self.package());
        self.call_hint.update(cx, |hint, cx| {
            if code {
                hint.follow(&input, dialect, package, cx);
            } else {
                hint.clear(cx);
            }
        });
    }

    /// Shows the documentation of the name at the cursor in a box.
    fn show_documentation(&mut self, ix: usize, cx: &mut Context<Self>) {
        let editor = if ix == INPUT { &self.input } else { &self.log };
        let assist = Assist {
            dialect: self.dialect,
            package: Some(self.package.clone()),
            noted: Default::default(),
        };
        let Some(tip) = DocTip::ask(editor, &assist, cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let tip = tip.await;
            this.update(cx, |this, cx| {
                this.doc_tip = tip;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Completes and documents code. An answer to Lisp is not code, and Enter must send it as typed.
    fn offer_help(&mut self, cx: &mut Context<Self>) {
        let assist = self.asked.is_none().then(|| {
            Rc::new(Assist {
                dialect: self.dialect,
                package: Some(self.package.clone()),
                noted: Default::default(),
            })
        });
        self.input.update(cx, |input, _| {
            let lsp = input.lsp_mut();
            lsp.completion_provider = assist.clone().map(|a| a as _);
            lsp.hover_provider = assist.map(|a| a as _);
        });
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn runtime(&self) -> Runtime {
        self.runtime
    }

    pub fn set_runtime(&mut self, runtime: Runtime) {
        self.runtime = runtime;
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Whether the input can go to Lisp.
    fn started(&self) -> bool {
        !matches!(self.runs, Runs::Own(None))
    }

    /// The thread that a REPL of its own runs in, once it started.
    pub fn thread(&self) -> Option<i64> {
        match &self.runs {
            Runs::Own(Some(listener)) => Some(listener.thread),
            _ => None,
        }
    }

    pub fn listens(&mut self, channel: i64, thread: i64, package: String, cx: &mut Context<Self>) {
        self.runs = Runs::Own(Some(Listener { channel, thread }));
        self.set_package(package, cx);
    }

    pub fn set_package(&mut self, name: String, cx: &mut Context<Self>) {
        *self.package.borrow_mut() = name;
        self.color_heads(cx);
        cx.notify();
    }

    pub fn package(&self) -> String {
        self.package.borrow().clone()
    }

    /// The REPL's package, for the panels that read forms in it.
    pub fn shared_package(&self) -> Rc<RefCell<String>> {
        self.package.clone()
    }

    /// Puts `text` in the input, with `selected` of it selected.
    pub fn put(
        &mut self,
        text: String,
        selected: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        self.follow_input(By::Command, window, cx);
        self.type_at_end(window, cx);
        self.input
            .update(cx, |input, cx| input.set_selected_range(selected, cx));
        self.follow_input(By::Command, window, cx);
    }

    /// What the prompt shows: Common Lisp's package, Racket's module as a path from the project, or the language.
    pub fn prompt_name(&self) -> String {
        let package = self.package();
        match self.dialect {
            Dialect::CommonLisp if package == lisp::USER_PACKAGE => "CL-USER".into(),
            Dialect::CommonLisp => package,
            _ if package.starts_with('/') => {
                let inside = self
                    .project
                    .as_ref()
                    .and_then(|root| Path::new(&package).strip_prefix(root).ok());
                inside.map_or(package.clone(), |p| p.display().to_string())
            }
            dialect => dialect.id().into(),
        }
    }

    pub fn busy(&self) -> bool {
        self.running > 0
    }

    /// The last errors of the transcript, at most `most`, oldest first.
    pub fn last_errors(&self, most: usize, cx: &App) -> Vec<String> {
        let text = self.log.read(cx).value();
        self.transcript.borrow().last_errors(&text, most)
    }

    pub fn say(&mut self, kind: EntryKind, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.push(kind, &text.into(), cx);
        cx.notify();
    }

    fn push(&mut self, kind: EntryKind, text: &str, cx: &mut Context<Self>) {
        self.push_input(kind, text, None, cx);
    }

    fn push_input(
        &mut self,
        kind: EntryKind,
        text: &str,
        prompt: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let mut transcript = self.transcript.borrow_mut();
        transcript.push(kind, text, prompt, self.dialect);
        drop(transcript);
        // All that comes in now is one edit, and an edit needs the window.
        if !std::mem::replace(&mut self.flushing, true) {
            let (this, window) = (cx.weak_entity(), self.window);
            cx.defer(move |cx| {
                let flush = |_, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.flush(window, cx)).ok()
                };
                window.update(cx, flush).ok();
            });
        }
    }

    /// Shows the text that waits, at the end of the transcript.
    fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flushing = false;
        let more = self.transcript.borrow_mut().take_waiting();
        if more.is_empty() {
            return;
        }
        let end = self.log_edits.text().len();
        self.log_edits.grown(&more);
        self.log.update(cx, |log, cx| {
            let (selections, scroll) = (log.selections(), log.scroll_y_f64());
            log.set_selected_range(end..end, cx);
            log.insert(more, window, cx);
            log.set_selections(selections, cx);
            log.set_scroll_y_f64(scroll, cx);
        });
        let trimmed = self.transcript.borrow_mut().trimmed(self.log_edits.text());
        if let Some(text) = trimmed {
            self.show_transcript(text, window, cx);
        }
        self.scroll_log_to_end(cx);
    }

    /// Shows another text, where the places in the old one mean nothing.
    fn show_transcript(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.log_edits = Edits::new(text.clone());
        self.log
            .update(cx, |log, cx| log.set_value(text, window, cx));
        self.log_vim.vim = Vim::default();
        self.log_vim.cursor = 0;
        self.follow_log(window, cx);
    }

    /// Keeps the end in view if it was in view.
    fn scroll_log_to_end(&mut self, cx: &mut Context<Self>) {
        if self.log_view.at_end {
            self.log
                .update(cx, |log, cx| log.set_scroll_y_f64(f64::from(f32::MIN), cx));
        }
    }

    /// Takes in how the transcript was drawn. New text and a narrower panel move its end away.
    fn log_drawn(&mut self, cx: &mut Context<Self>) {
        let log = self.log.read(cx);
        let (height, size) = (log.content_height_f64(), log.input_bounds().size);
        let line = log.line_height().map_or(0., f32::from);
        let below = height + log.scroll_y_f64() - f64::from(f32::from(size.height));
        let at_end = below < f64::from(line);
        let grown = (height, size) != (self.log_view.height, self.log_view.size);
        if grown && self.log_view.at_end && !at_end {
            self.scroll_log_to_end(cx);
        } else {
            self.log_view.at_end = at_end;
        }
        (self.log_view.height, self.log_view.size) = (height, size);
    }

    /// Takes in where the user went in the transcript.
    fn follow_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let log = self.log.clone();
        let stages = self.log_edits.follow(&log, None, By::Command, window, cx);
        self.follow_in_vim(TRANSCRIPT, &stages, By::Command, 0, cx);
        self.show_log_lambdas(cx);
        if log.focus_handle(cx).is_focused(window) {
            self.mark_matches(TRANSCRIPT, cx);
        }
        if self.doc_tip.take_if(|tip| !tip.holds(cx)).is_some() {
            cx.notify();
        }
    }

    pub fn lisp_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Output { text, target } => {
                let kind = if target.as_deref() == Some("repl-result") {
                    EntryKind::Result
                } else {
                    EntryKind::Output
                };
                self.push(kind, &text, cx);
            }
            Event::PresentationStart { id } => {
                self.transcript.borrow_mut().present(Some(id));
                return;
            }
            Event::PresentationEnd { .. } => {
                self.transcript.borrow_mut().present(None);
                return;
            }
            Event::NewPackage { name, .. } => *self.package.borrow_mut() = name,
            Event::Debug(debugger) => {
                // The stepper shows each of its stops.
                if debugger.stepping {
                    return;
                }
                let text = format!(
                    "{} · debugger level {}\n{}",
                    crate::debugger::condition_type(&debugger),
                    debugger.level,
                    crate::debugger::condition_text(&debugger.condition)
                );
                self.push(EntryKind::Error, &text, cx);
            }
            Event::ReadString { thread, tag } => {
                self.asked = Some(Asked::Line { thread, tag });
                self.type_soon(cx);
            }
            Event::ReadAborted { .. } => self.asked = None,
            Event::YOrNP {
                thread,
                tag,
                question,
            } => {
                self.push(EntryKind::Notice, &format!("{question} (y or n)"), cx);
                self.asked = Some(Asked::YesNo { thread, tag });
                self.type_soon(cx);
            }
            Event::BackgroundMessage { text } => self.push(EntryKind::Notice, &text, cx),
            Event::ProtocolError { message } => self.push(EntryKind::Error, &message, cx),
            Event::IndentationUpdate { specs } => {
                let known = cx.default_global::<Specs>();
                for spec in &specs {
                    known.add(&spec.name, &spec.spec);
                }
                return;
            }
            Event::Disconnected => self.lisp_ended(),
            _ => return,
        }
        self.offer_help(cx);
        cx.notify();
    }

    /// Takes in what Lisp sends to a REPL with its own thread. `shown` when the user sees it.
    pub fn channel_message(
        &mut self,
        message: ChannelMessage,
        shown: bool,
        cx: &mut Context<Self>,
    ) {
        match message {
            ChannelMessage::WriteString { text } => self.push(EntryKind::Output, &text, cx),
            ChannelMessage::WriteResult { text } => {
                self.push(EntryKind::Result, &format!("{text}\n"), cx)
            }
            ChannelMessage::Prompt { package } => {
                (self.running, self.asked) = (0, None);
                self.set_package(package, cx);
                semantic::code_changed(cx);
            }
            ChannelMessage::EvaluationAborted => {
                (self.running, self.asked) = (0, None);
                self.push(EntryKind::Error, "Evaluation aborted", cx);
            }
            ChannelMessage::ReadMode { reading } => {
                self.asked = reading.then_some(Asked::Own);
                if reading && shown {
                    self.type_soon(cx);
                }
            }
            ChannelMessage::Other { .. } => return,
        }
        self.offer_help(cx);
        cx.notify();
    }

    fn lisp_ended(&mut self) {
        self.asked = None;
        // A new Lisp gives the same numbers to other objects.
        self.transcript.borrow_mut().forget_values();
        self.values.clear();
        *self.package.borrow_mut() = lisp::USER_PACKAGE.into();
    }

    /// Takes in what the input now has. Parinfer corrects what the user typed, if it is code.
    fn follow_input(&mut self, by: By, window: &mut Window, cx: &mut Context<Self>) {
        let code = self.asked.is_none() && settings::get(cx).parinfer;
        let parinfer = code.then_some(self.dialect);
        let input = self.input.clone();
        let typed_to = input.read(cx).cursor();
        let stages = self.edits.follow(&input, parinfer, by, window, cx);
        self.carry_values(&stages);
        self.follow_in_vim(INPUT, &stages, by, typed_to, cx);
        self.mark_matches(INPUT, cx);
        self.follow_help(window, cx);
    }

    fn carry_values(&mut self, stages: &[Stage]) {
        for span in stages.iter().flat_map(|stage| &stage.spans) {
            self.values.follow(span);
        }
    }

    fn undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.focus_handle(cx).is_focused(window) {
            cx.stop_propagation();
            self.undo_step(redo, false, window, cx);
        } else if self.log.focus_handle(cx).is_focused(window) {
            // The editor would take back what Lisp printed.
            cx.stop_propagation();
        }
    }

    fn undo_step(
        &mut self,
        redo: bool,
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let input = self.input.clone();
        let stages = self.edits.step(&input, redo, whole, window, cx);
        self.carry_values(&stages);
        self.follow_undo_in_vim(INPUT, &stages, cx);
        self.mark_matches(INPUT, cx);
        !stages.is_empty()
    }

    /// Parinfer closes brackets itself, so the editor does it only when Parinfer is off.
    pub fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let auto_close = !settings::get(cx).parinfer;
        self.input
            .update(cx, |input, cx| input.set_auto_close(auto_close, window, cx));
        self.color_heads(cx);
        self.show_log_lambdas(cx);
        if self.apply_vim(2, cx) {
            self.type_at_end(window, cx);
        }
    }

    /// With Vim's keys, goes to Insert mode at the end of the input, as a shell does at a prompt.
    fn type_at_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keys.on() {
            return;
        }
        let step = |vim: &mut Vim, view: &mut View, shared: &mut crate::vim::Shared| {
            if vim.mode == Mode::Normal {
                vim.stop();
            } else {
                vim.play_key(Key::Escape, view, shared);
            }
            view.cursor = view.text.len();
            Some(vim.play_key(Key::Char('i'), view, shared))
        };
        self.run_vim(INPUT, step, window, cx);
    }

    /// Lisp asks for a line, so what the user types next is the answer.
    fn type_soon(&mut self, cx: &mut Context<Self>) {
        let (this, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let answer = |_, window: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    this.focus(window, cx);
                    this.type_at_end(window, cx);
                })
                .ok()
            };
            window.update(cx, answer).ok();
        });
    }

    fn enter(&mut self, anywhere: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let input = self.input.read(cx);
            (input.value().to_string(), input.cursor())
        };
        let at_end = text[cursor.min(text.len())..].trim().is_empty();
        if self.asked.is_none() && !(anywhere || (at_end && self.complete(&text))) {
            let chars: Vec<char> = text.chars().collect();
            let at = text[..cursor].chars().count();
            let column =
                indent::new_line_column(self.dialect, &chars, at, cx.default_global::<Specs>());
            let line = format!("\n{}", " ".repeat(column));
            self.input
                .update(cx, |input, cx| input.insert(line, window, cx));
            return;
        }
        self.run(window, cx);
    }

    /// Whether the input is whole forms. The printed text of a value in it need not be one.
    fn complete(&self, input: &str) -> bool {
        lisp::read(self.dialect, &self.values.code(input)).complete
    }

    /// Sends the input to Lisp, and starts a new one.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.started() {
            return self.tell("The REPL is starting", cx);
        }
        let text = self.input.read(cx).value().to_string();
        let code = self.values.code(&text);
        // Vim's insert ends with this input, so its count does not go into the next one.
        self.type_at_end(window, cx);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.follow_input(By::Command, window, cx);
        self.edits.release();
        self.edits = Edits::new(String::new());
        self.type_at_end(window, cx);
        self.recalled = None;
        match self.asked.take() {
            Some(Asked::Line { thread, tag }) => {
                self.push(EntryKind::Output, &format!("{text}\n"), cx);
                self.send(
                    Request::ReturnString {
                        thread,
                        tag,
                        text: text + "\n",
                    },
                    cx,
                );
            }
            Some(Asked::YesNo { thread, tag }) => {
                self.push(EntryKind::Input, &text, cx);
                let yes = text.trim().to_lowercase().starts_with('y');
                self.send(Request::AnswerYesNo { thread, tag, yes }, cx);
            }
            Some(Asked::Own) => {
                self.push(EntryKind::Output, &format!("{text}\n"), cx);
                self.send_line(text, cx);
            }
            None if text.trim().is_empty() => {}
            None => self.evaluate(code.trim().into(), text.trim().into(), cx),
        }
        self.offer_help(cx);
        cx.notify();
    }

    /// Evaluates `code`, which the user typed as `shown`.
    fn evaluate(&mut self, code: String, shown: String, cx: &mut Context<Self>) {
        history::remember(&shown, cx);
        if matches!(self.runs, Runs::Main) {
            return self.evaluate_as(code, &shown, cx, |_| {});
        }
        self.echo(&shown, cx);
        self.running = 1;
        self.send_line(code, cx);
    }

    /// Sends text to the REPL's own thread, which evaluates it or reads it.
    fn send_line(&mut self, text: String, cx: &mut Context<Self>) {
        if let Runs::Own(Some(Listener { channel, .. })) = self.runs {
            let text = text + "\n";
            let op = Op::ReplSend { channel, text };
            self.send(Request::Lisp { op }, cx);
        }
    }

    /// Evaluates `text` as if it was typed. `done` follows when it returned.
    pub fn evaluate_then(
        &mut self,
        text: String,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut App) + 'static,
    ) {
        self.evaluate_as(text.clone(), &text, cx, done);
    }

    fn echo(&mut self, input: &str, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Repl, cx);
        let prompt = format!("{}>", self.prompt_name());
        self.push_input(EntryKind::Input, input, Some(&prompt), cx);
        self.log_view.at_end = true;
        cx.notify();
    }

    fn evaluate_as(
        &mut self,
        input: String,
        shown: &str,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut App) + 'static,
    ) {
        self.echo(shown, cx);
        self.running += 1;
        let package = self.package();
        let reply = core::lisp(Op::ReplEval { input, package }, cx);
        cx.spawn(async move |this, cx| {
            let result = reply.await;
            this.update(cx, |this, cx| {
                this.running -= 1;
                semantic::code_changed(cx);
                if let Err(message) = result {
                    this.push(EntryKind::Error, &message, cx);
                }
                done(cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    /// Sends a request whose answer matters only when it fails.
    fn send(&mut self, request: Request, cx: &mut Context<Self>) {
        let reply = core::request(request, cx);
        cx.spawn(async move |this, cx| {
            let Err(message) = reply.await else {
                return Ok(());
            };
            this.update(cx, |this, cx| this.say(EntryKind::Error, message, cx))
        })
        .detach_and_log_err(cx);
    }

    /// An idle REPL is left alone, because to interrupt it only opens the debugger.
    pub fn interrupt(&mut self, _: &Interrupt, _: &mut Window, cx: &mut Context<Self>) {
        let op = match (&self.runs, self.thread()) {
            _ if !self.busy() => return self.tell("Nothing is running in the REPL", cx),
            (Runs::Main, _) => Op::Interrupt,
            (_, Some(thread)) => Op::InterruptThread {
                thread: Thread::Id(thread),
            },
            _ => return,
        };
        self.send(Request::Lisp { op }, cx);
    }

    /// Says something in the status bar.
    fn tell(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.message = message.into();
        cx.emit(ReplEvent::Say(message.into()));
        cx.notify();
    }

    pub fn search_history(
        &mut self,
        _: &SearchHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = cx.new(|cx| HistorySearch::new(window, cx));
        let events = cx.subscribe_in(&search, window, |this, search, event, window, cx| {
            // The box can close twice: by Escape, and because it loses the focus.
            if this.search.take_if(|(open, _)| open == search).is_none() {
                return;
            }
            cx.notify();
            let SearchEvent::Pick { input, run } = event else {
                if search.focus_handle(cx).contains_focused(window, cx) {
                    this.focus(window, cx);
                }
                return;
            };
            let end = input.len();
            this.put(input.clone(), end..end, window, cx);
            if *run && this.asked.is_none() && this.complete(input) {
                this.run(window, cx);
            }
        });
        self.search = Some((search, events));
        cx.notify();
    }

    /// Puts an earlier result in the input at the cursor.
    fn use_value(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) = self.transcript.borrow().value(id) else {
            return;
        };
        let printed = self.log_edits.text()[range].to_string();
        let at = self.input.read(cx).cursor();
        let before = self.edits.text()[..at].chars().next_back();
        let apart = before.is_none_or(|c| c.is_whitespace() || c == '(');
        let space = if apart { "" } else { " " };
        self.input.update(cx, |input, cx| {
            input.set_selected_range(at..at, cx);
            input.insert(format!("{space}{printed}"), window, cx);
            input.focus(window, cx);
        });
        self.follow_input(By::Command, window, cx);
        let start = at + space.len();
        let input = self.edits.text();
        self.values.add(input, start..start + printed.len(), id);
        cx.notify();
    }

    /// A click on a result puts it in the input, and with Cmd, or Ctrl on Linux, inspects it.
    fn click_in_log(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.modifiers;
        let menu = cfg!(target_os = "macos") && mods.control;
        let log = self.log.read(cx);
        if event.click_count != 1 || menu || mods.shift || mods.alt {
            return;
        }
        if !log.selected_range().is_empty() {
            return;
        }
        let (at, _) = log.index_for_mouse_position(event.position);
        // Beside a line, the nearest place is its end.
        let near = log.range_to_bounds(&(at..at)).is_some_and(|caret| {
            let beside = (event.position.x - caret.origin.x).abs();
            let rows = caret.top()..=caret.bottom();
            beside < cx.theme().mono_font_size && rows.contains(&event.position.y)
        });
        let found = self.transcript.borrow().value_at(at);
        let Some((_, id)) = found.filter(|_| near) else {
            return;
        };
        if mods.secondary(cx) {
            cx.emit(ReplEvent::Inspect(Op::InspectPresentation { id }));
        } else {
            self.use_value(id, window, cx);
        }
    }

    /// The menu of a right-click, which put the cursor where it was.
    fn menu(&self, ix: usize, menu: NativeMenu, cx: &App) -> NativeMenu {
        let (editor, edits) = match ix {
            INPUT => (&self.input, &self.edits),
            _ => (&self.log, &self.log_edits),
        };
        let (text, state) = (edits.text(), editor.read(cx));
        let (selected, cursor) = (state.selected_range(), state.cursor());
        let transcript = self.transcript.borrow();
        let clicked = if !selected.is_empty() {
            Some((What::Selection, selected))
        } else if ix == INPUT {
            (!text.is_empty()).then_some((What::Prompt, 0..text.len()))
        } else if let Some(input) = transcript.input_at(cursor) {
            Some((What::Input, input))
        } else if let Some((range, id)) = transcript.value_at(cursor) {
            Some((What::Result(Some(id)), range))
        } else {
            let result = transcript.result_at(cursor);
            result.map(|range| (What::Result(None), range))
        };
        let target = clicked.filter(|(_, range)| text.get(range.clone()).is_some());
        let target = target.map(|(what, range)| repl_menu::Target {
            what,
            text,
            range,
            cursor,
        });
        let traces = self.traces.read(cx);
        let traced = |name: &str| traces.traces(name);
        let sbcl = self.runtime == Runtime::Sbcl;
        repl_menu::items(target, self.dialect, sbcl, ix == INPUT, traced)
            .into_iter()
            .fold(menu, |menu, item| match item {
                Some((name, action)) => menu.menu(name, action),
                None => menu.separator(),
            })
    }

    fn do_from_menu(&mut self, item: &ReplDo, window: &mut Window, cx: &mut Context<Self>) {
        let package = self.package();
        match item.0.clone() {
            Do::Evaluate(_) if !self.started() => self.tell("The REPL is starting", cx),
            Do::Evaluate(code) => self.evaluate(code.clone(), code, cx),
            Do::CopyDown(input) => {
                let end = input.len();
                self.put(input, end..end, window, cx);
            }
            Do::Use(id) => self.use_value(id, window, cx),
            Do::InspectValue(id) => cx.emit(ReplEvent::Inspect(Op::InspectPresentation { id })),
            Do::Inspect(form) => cx.emit(ReplEvent::Inspect(Op::Inspect { form, package })),
            Do::Explain(what, text) => cx.emit(ReplEvent::Ask {
                what,
                text,
                package,
                now: true,
            }),
            Do::Ask(what, text) => cx.emit(ReplEvent::Ask {
                what,
                text,
                package,
                now: false,
            }),
            Do::Definition(name) => cx.emit(ReplEvent::Definition(name, package)),
            Do::References(name) => cx.emit(ReplEvent::References(name, package)),
            Do::Documentation(name) => cx.emit(ReplEvent::Documentation(name, package)),
            Do::Trace(name) => {
                let toggle = |traces: &mut Traces, cx: &mut Context<Traces>| {
                    traces.toggle(name, package, cx)
                };
                let done = self.traces.update(cx, toggle);
                cx.spawn(async move |this, cx| {
                    let (kind, text) = match done.await {
                        Ok(text) => (EntryKind::Notice, text),
                        Err(message) => (EntryKind::Error, message),
                    };
                    this.update(cx, |this, cx| this.say(kind, text, cx))
                })
                .detach_and_log_err(cx);
            }
        }
    }

    pub fn clear(&mut self, _: &ClearRepl, window: &mut Window, cx: &mut Context<Self>) {
        *self.transcript.borrow_mut() = Transcript::default();
        self.show_transcript(String::new(), window, cx);
        if self.log.focus_handle(cx).is_focused(window) {
            self.focus(window, cx);
        }
        cx.notify();
    }

    /// Shows earlier input for the up key on the first line, and later input for down on the last.
    /// Returns false on another line, where the key moves the cursor.
    fn recall(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let input = self.input.read(cx);
        let (text, cursor) = (input.value().to_string(), input.cursor());
        let beside = if back {
            &text[..cursor]
        } else {
            &text[cursor..]
        };
        if input.completion_menu_state().open || beside.contains('\n') {
            return false;
        }
        let next = match (&self.recalled, back) {
            (None, true) => history::inputs(cx).len().checked_sub(1),
            (Some((at, _)), true) => at.checked_sub(1),
            (Some((at, _)), false) => Some(at + 1),
            (None, false) => None,
        };
        let Some(at) = next else { return true };
        let draft = self.recalled.take().map_or(text, |(_, draft)| draft);
        let shown = match history::inputs(cx).get(at).cloned() {
            Some(earlier) => {
                self.recalled = Some((at, draft));
                earlier
            }
            None => draft,
        };
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(shown, window, cx);
        });
        self.follow_input(By::Command, window, cx);
        true
    }

    fn recall_for(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.focus_handle(cx).is_focused(window) && self.recall(back, window, cx) {
            cx.stop_propagation();
        }
    }

    /// Takes an earlier input from the transcript to the prompt, as in SLIME. From other text,
    /// goes to the prompt.
    fn copy_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.log.read(cx).cursor();
        let earlier = self.transcript.borrow().input_at(at);
        self.focus(window, cx);
        if let Some(range) = earlier {
            let text = self.log_edits.text()[range].to_string();
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
            self.follow_input(By::Command, window, cx);
        }
        self.input.update(cx, |input, cx| {
            let end = input.text().len();
            input.set_selected_range(end..end, cx);
        });
        self.type_at_end(window, cx);
    }

    /// What is typed or pasted in the transcript goes to the end of the input.
    fn type_in_input(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        self.input.update(cx, |input, cx| {
            let end = input.text().len();
            input.set_selected_range(end..end, cx);
        });
        self.type_at_end(window, cx);
        self.input
            .update(cx, |input, cx| input.insert(text, window, cx));
    }

    fn key_in_log(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        let Some(text) = stroke
            .key_char
            .clone()
            .filter(|_| !(mods.platform || mods.control || mods.function || self.keys.on()))
        else {
            return;
        };
        if !text.chars().any(char::is_control) {
            cx.stop_propagation();
            self.type_in_input(text, window, cx);
        }
    }

    fn paste_in_log(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if let Some(text) = cx.read_from_clipboard().and_then(|clip| clip.text()) {
            self.type_in_input(text, window, cx);
        }
    }

    /// Goes to the last line of the transcript, above the input.
    fn enter_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.log_edits.text();
        let start = text.rfind('\n').map_or(0, |at| at + 1);
        self.log.update(cx, |log, cx| {
            log.focus(window, cx);
            log.set_selected_range(start..start, cx);
        });
        self.follow_log(window, cx);
    }

    /// The mode and the message for the status bar, while the REPL has the keyboard.
    pub fn vim_status(&self, window: &Window, cx: &App) -> Option<(AnyElement, SharedString)> {
        let vim = match self.vim_focused(window, cx)? {
            INPUT => &self.vim,
            _ => &self.log_vim,
        };
        let mode = self.keys.render_mode(vim, cx)?;
        Some((mode.into_any_element(), self.message.clone()))
    }
}

/// Says what a click on a result does.
struct ValueTip(Rc<RefCell<Transcript>>);

impl HoverProvider for ValueTip {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        _: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        let found = self.0.borrow().value_at(offset);
        let tip = found
            .filter(|(range, _)| range.contains(&offset))
            .map(|(range, _)| {
                let click = if cfg!(target_os = "macos") {
                    "⌘-click"
                } else {
                    "Ctrl-click"
                };
                let tip = format!("Click to use in the input, {click} to inspect");
                let (start, end) = (range.start, range.end);
                Hover {
                    contents: HoverContents::Scalar(MarkedString::String(tip)),
                    range: Some(lsp_types::Range::new(
                        text.offset_to_position(start),
                        text.offset_to_position(end),
                    )),
                }
            });
        Task::ready(Ok(tip))
    }
}

impl VimHost for Repl {
    fn vim_keys(&mut self) -> &mut Keys {
        &mut self.keys
    }

    fn vim_target(&mut self, ix: usize) -> Option<Target<'_>> {
        Some(if ix == INPUT {
            Target {
                state: self.input.clone(),
                edits: &mut self.edits,
                vim: &mut self.vim,
                dialect: self.asked.is_none().then_some(self.dialect),
                fixed: false,
            }
        } else {
            Target {
                state: self.log.clone(),
                edits: &mut self.log_edits,
                vim: &mut self.log_vim,
                dialect: Some(self.dialect),
                fixed: true,
            }
        })
    }

    fn vim_find(&self, editor: &Entity<EditorState>) -> Option<usize> {
        [&self.input, &self.log].iter().position(|e| *e == editor)
    }

    fn vim_focused(&self, window: &Window, cx: &App) -> Option<usize> {
        [&self.input, &self.log]
            .iter()
            .position(|editor| editor.focus_handle(cx).is_focused(window))
    }

    fn vim_wrote(&mut self, _: usize, by: By, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_input(by, window, cx);
    }

    fn vim_undo(
        &mut self,
        ix: usize,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        ix == INPUT && self.undo_step(redo, true, window, cx)
    }

    fn first_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let closes = event.keystroke.key == "escape" && self.doc_tip.take().is_some();
        if closes {
            cx.notify();
        }
        closes
    }

    fn vim_effect(
        &mut self,
        ix: usize,
        effect: Effect,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(effect, Effect::App(AppCommand::Documentation)) {
            self.show_documentation(ix, cx);
            return true;
        }
        if matches!(effect, Effect::App(_)) {
            self.vim_say("This command works in a file".into(), cx);
        } else {
            self.vim_say("The REPL is not a file".into(), cx);
        }
        false
    }

    fn vim_say(&mut self, message: String, cx: &mut Context<Self>) {
        if self.message.as_ref() != message {
            self.message = message.into();
            cx.notify();
        }
    }

    /// Ctrl-C, Ctrl-L and Ctrl-R are the REPL's own in every mode. In Normal mode Enter runs the input,
    /// the up and down keys recall earlier input, and what goes up from the first line goes to
    /// the transcript.
    fn vim_before(
        &mut self,
        ix: usize,
        key: Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if matches!(key, Key::Ctrl('c' | 'l' | 'r')) {
            return Some(false);
        }
        let target = self.vim_target(ix)?;
        if !target.vim.vim.is_at_rest() {
            return None;
        }
        let (text, cursor) = (target.edits.text(), target.vim.cursor);
        let first = !text[..cursor].contains('\n');
        let last = !text[cursor..].contains('\n');
        if ix == TRANSCRIPT {
            match key {
                Key::Enter => self.copy_down(window, cx),
                Key::Char('j') | Key::Down if last => {
                    self.focus(window, cx);
                    // A click left the input in Insert mode, and `j` stays in Normal mode.
                    let step = |vim: &mut Vim, view: &mut View, shared: &mut crate::vim::Shared| {
                        let inserts = vim.mode.inserts();
                        inserts.then(|| vim.play_key(Key::Escape, view, shared))
                    };
                    self.run_vim(INPUT, step, window, cx);
                }
                _ => return None,
            }
            return Some(true);
        }
        match key {
            Key::Enter => {
                let text = self.input.read(cx).value();
                if self.asked.is_some() || self.complete(&text) {
                    self.run(window, cx);
                }
                Some(true)
            }
            Key::Up | Key::Down => self.recall(key == Key::Up, window, cx).then_some(true),
            _ if self.log_edits.text().is_empty() => None,
            Key::Char('k') if first => {
                self.enter_log(window, cx);
                Some(true)
            }
            Key::Char('/' | '?' | 'n' | 'N') | Key::Ctrl('u' | 'b' | 'y') | Key::PageUp => {
                self.enter_log(window, cx);
                let step = |vim: &mut Vim, view: &mut View, shared: &mut crate::vim::Shared| {
                    vim.key(key, view, shared)
                };
                if let Some(reply) = self.run_vim(TRANSCRIPT, step, window, cx) {
                    self.vim_effects(TRANSCRIPT, reply.effects, 0, window, cx);
                }
                Some(true)
            }
            _ => None,
        }
    }

    fn vim_refused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        self.type_at_end(window, cx);
    }
}

impl Render for Repl {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let prompt = match self.asked {
            Some(Asked::Line { .. } | Asked::Own) => "Lisp reads a line:".to_string(),
            Some(Asked::YesNo { .. }) => "y or n:".to_string(),
            None => format!("{}>", self.prompt_name()),
        };
        let this = cx.weak_entity();
        // Drawn after the transcript, so it sees the new layout.
        let drawn = canvas(
            move |_, _, cx| {
                cx.defer(move |cx| {
                    this.update(cx, |this, cx| this.log_drawn(cx)).ok();
                });
            },
            |_, _, _, _| {},
        );
        let view = cx.weak_entity();
        let menu = |ix| {
            let view = view.clone();
            move |menu, _: &mut Window, cx: &mut App| match view.upgrade() {
                Some(view) => view.read(cx).menu(ix, menu, cx),
                None => menu,
            }
        };
        let search = self.search.as_ref().map(|(search, _)| {
            v_flex()
                .absolute()
                .inset_0()
                .justify_end()
                .child(search.clone())
        });
        let values = self.values.ranges().cloned().map(|range| {
            let (input, color) = (self.input.clone(), theme.primary.opacity(0.18));
            let paint = move |_, _, window: &mut Window, cx: &mut App| {
                if let Some(place) = input.read(cx).range_to_bounds(&range) {
                    window.paint_quad(fill(place, color));
                }
            };
            canvas(|_, _, _| {}, paint).absolute().size_0()
        });
        let values: Vec<_> = values.collect();
        let in_log = self.log.focus_handle(cx).is_focused(window);
        let log_cursor = in_log.then(|| {
            let (log, vim) = (&self.log, &self.log_vim);
            self.keys
                .render_cursor(log, &self.log_edits, vim, window, cx)
        });
        let cursor = self
            .keys
            .render_cursor(&self.input, &self.edits, &self.vim, window, cx);
        let tip = self.doc_tip.as_ref();
        let input_tip = tip.and_then(|tip| tip.render(&self.input, cx));
        let log_tip = tip.and_then(|tip| tip.render(&self.log, cx));
        let transcript = div()
            .relative()
            .size_full()
            .on_key_down(cx.listener(Self::key_in_log))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::click_in_log))
            .capture_action(cx.listener(Self::paste_in_log))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                cx.stop_propagation();
                this.copy_down(window, cx);
            }))
            .child(
                Editor::new(&self.log)
                    .h_full()
                    .appearance(false)
                    .aria_label("REPL transcript")
                    .context_menu(menu(TRANSCRIPT)),
            )
            .children(self.log_lambdas.render(&self.log, cx))
            .children(log_cursor.flatten())
            .children(log_tip)
            .child(drawn.absolute().size_0());
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .bg(theme.background)
            .on_action(cx.listener(Self::interrupt))
            .on_action(cx.listener(Self::clear))
            .on_action(cx.listener(Self::search_history))
            .on_action(cx.listener(Self::do_from_menu))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.recall_for(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.recall_for(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Undo, window, cx| this.undo(false, window, cx)))
            .capture_action(cx.listener(|this, _: &Redo, window, cx| this.undo(true, window, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(transcript)
                    // Beside the transcript, which takes Enter and clicks for itself.
                    .children(search),
            )
            .children(self.keys.render_prompt(cx))
            .child(
                h_flex()
                    .flex_none()
                    .items_start()
                    .gap_1()
                    .p_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .pt(px(9.))
                            .font_family(mono)
                            .text_size(theme.mono_font_size)
                            .text_color(theme.muted_foreground)
                            .child(prompt),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Editor::new(&self.input)
                                    .h(px(72.))
                                    .appearance(false)
                                    .aria_label("REPL input")
                                    .context_menu(menu(INPUT)),
                            )
                            .children(values)
                            .children(self.lambdas.render(&self.input, cx))
                            .children(cursor)
                            .children(input_tip),
                    )
                    .child(
                        Button::new("interrupt")
                            .small()
                            .ghost()
                            .label("Stop")
                            .disabled(!self.busy())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.interrupt(&Interrupt, window, cx)
                            })),
                    ),
            )
    }
}
