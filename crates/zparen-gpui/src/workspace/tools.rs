//! The commands for tests, traces, profiles and disassembly, and what their panels ask for.

use super::*;
use crate::results::Shown;
use crate::tools::ToolEvent;
use crate::{help, lisp};

impl Workspace {
    /// The panels that the project's language has, in the order of their tabs.
    pub(super) fn panels(&self, cx: &App) -> Vec<Panel> {
        let mut panels = vec![Panel::Repl, Panel::Problems, Panel::Output];
        let dialect = self.repl.read(cx).dialect();
        if dialect != Dialect::Scheme {
            panels.push(Panel::Tests);
        }
        if dialect == Dialect::CommonLisp {
            panels.extend([Panel::Trace, Panel::Profile]);
        }
        panels
    }

    pub(super) fn tool_event(
        &mut self,
        panel: Panel,
        event: &ToolEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ToolEvent::Show => self.show_panel(panel, cx),
            ToolEvent::GoTo(name) => {
                self.seek(name.clone(), lisp::USER_PACKAGE.into(), None, window, cx)
            }
            ToolEvent::GoToTest(name) => self.go_to_test(name.clone(), window, cx),
            ToolEvent::Inspect(op) => self.inspect(op.clone(), cx),
            ToolEvent::Ran => {
                self.systems.update(cx, |systems, cx| systems.refresh(cx));
                self.code_loaded(cx);
            }
            ToolEvent::Failed(message) => self.fail(message.clone(), cx),
        }
    }

    /// Something loaded files, so the running code is new.
    pub(super) fn code_loaded(&mut self, cx: &mut Context<Self>) {
        semantic::code_changed(cx);
        self.send_all_breakpoints(cx);
        self.track_loaded_files(cx);
        self.check_open_files(cx);
    }

    /// Tests the system tested last, or the project's first one.
    pub(super) fn run_tests(&mut self, _: &RunTests, _: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = &self.project else {
            self.message = "Open a project to run its tests.".into();
            return cx.notify();
        };
        if !self.panels(cx).contains(&Panel::Tests) {
            return cx.propagate();
        }
        let root = root.clone();
        let last = self.testing.read(cx).system().map(str::to_string);
        let systems = self.systems.read(cx);
        // A Racket project has no systems. Its tests are the test submodules of its modules.
        let whole = || root.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = match last {
            None if systems.able() => systems.list().first().map(|s| s.name.clone()),
            None => whole(),
            last => last,
        };
        if let Some(name) = name {
            return self.test_system(&TestSystem(name), cx);
        }
        // Right after a project opens, its systems are not known.
        let this = cx.weak_entity();
        self.systems.update(cx, |systems, cx| {
            systems.refresh_then(cx, move |systems, cx| {
                let first = systems.list().first().map(|s| s.name.clone());
                let test = |this: &mut Self, cx: &mut Context<Self>| match first {
                    Some(name) => this.test_system(&TestSystem(name), cx),
                    None => this.fail("This project has no system to test.", cx),
                };
                // The systems are busy until this returns.
                cx.defer(move |cx| {
                    this.update(cx, test).ok();
                });
            })
        });
    }

    pub(super) fn test_system(&mut self, system: &TestSystem, cx: &mut Context<Self>) {
        self.testing.update(cx, |testing, cx| {
            testing.run_system(system.0.clone(), cx);
        });
    }

    /// Goes to the form in the project's files that defines a test.
    fn go_to_test(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let query = nav::test_query(&name);
        let found = core::request(Request::Search { query }, cx);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Response::Search(result)) = found.await
                && let Some(file) = result.files.first()
                && let Some(line) = file.lines.first()
            {
                let place = Place::Line(line.line, line.spans.first().map_or(0, |s| s.0));
                if Self::jump(&this, PathBuf::from(&file.path), place, cx).await {
                    return Ok(());
                }
            }
            this.update(cx, |this, cx| {
                this.message = format!("No definition of the test {name} found").into();
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    /// Starts or stops tracing the function at the cursor, and says which it did beside it.
    pub(super) fn toggle_trace(&mut self, _: &ToggleTrace, _: &mut Window, cx: &mut Context<Self>) {
        if !self.debugs(cx) {
            return cx.propagate();
        }
        let traces = self.traces.clone();
        self.answer_about_name(cx, move |name, package, cx| {
            let done = traces.update(cx, |traces, cx| traces.toggle(name, package, cx));
            cx.background_spawn(async move { done.await.map(Shown::Value) })
        });
    }

    /// Shows the machine code of the function at the cursor under its line.
    pub(super) fn disassemble(&mut self, _: &Disassemble, _: &mut Window, cx: &mut Context<Self>) {
        if !self.debugs(cx) {
            return cx.propagate();
        }
        self.answer_about_name(cx, |name, package, cx| {
            let reply = core::lisp(Op::Disassemble { name, package }, cx);
            cx.background_spawn(async move {
                Ok(match reply.await? {
                    Reply::Text { text } => Shown::Block(text.trim_end().into()),
                    _ => return Err("Lisp gave no code.".into()),
                })
            })
        });
    }

    /// Runs the selection, or the top-level form at the cursor, under the profiler.
    pub(super) fn profile_form(&mut self, _: &ProfileForm, _: &mut Window, cx: &mut Context<Self>) {
        if !self.debugs(cx) {
            return cx.propagate();
        }
        if let Some((form, package)) = self.current_code(cx) {
            self.profiler
                .update(cx, |profiler, cx| profiler.run(form, package, cx));
        }
    }

    pub(super) fn toggle_profiling(
        &mut self,
        _: &ToggleProfiling,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_some() && self.debugs(cx) {
            self.profiler.update(cx, |profiler, cx| profiler.toggle(cx));
        }
    }

    pub(super) fn show_tool(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if !self.panels(cx).contains(&panel) {
            return;
        }
        if panel == Panel::Trace {
            // Code that runs in a thread of its own can call a traced function at any time.
            self.traces.update(cx, |traces, cx| traces.refresh(cx));
        }
        self.show_panel(panel, cx);
    }

    /// Shows all that Lisp says of the name at the cursor, under its line.
    pub(super) fn describe(&mut self, _: &Describe, _: &mut Window, cx: &mut Context<Self>) {
        self.answer_about_name(cx, |symbol, package, cx| {
            let reply = core::lisp(Op::Describe { symbol, package }, cx);
            cx.background_spawn(async move {
                Ok(match reply.await? {
                    Reply::Text { text } => {
                        Shown::Block(help::wrap(text.trim_end(), evaluate::COLUMNS))
                    }
                    _ => return Err("Lisp gave no description.".into()),
                })
            })
        });
    }
}
