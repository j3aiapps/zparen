//! Debugging in the editor: breakpoints, the form a stopped thread is at, its values, and
//! the stepping keys.

use super::right::Side;
use super::*;
use crate::assets::{BREAKPOINT, BREAKPOINT_UNBOUND};
use crate::debugger::{DebuggerEvent, FrameId, Step};
use crate::inspector::InspectorEvent;
use crate::summary;
use gpui_kit::component::input::{
    InlayHintProvider, InputHitArea, LineDecoration, LineDecorationProvider, RangeDecoration,
};
use lsp_types::{InlayHint, InlayHintLabel};
use std::cell::{Cell, RefCell};

/// A breakpoint on a form, by its characters in the file.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Breakpoint {
    from: i64,
    to: i64,
    /// Whether Lisp put it on compiled code.
    bound: bool,
}

/// The form a stopped frame is at.
pub(super) struct Mark {
    id: FrameId,
    path: PathBuf,
    /// The form's first character.
    at: i64,
}

/// What debugging draws in one editor. The editor asks for it as it paints.
#[derive(Default)]
pub(super) struct EditorMarks {
    /// The lines with breakpoints, and whether each is on compiled code.
    dots: RefCell<Vec<(usize, bool)>>,
    stopped: Cell<Option<usize>>,
    /// Values, by the bytes they show after.
    values: RefCell<Vec<(usize, String)>>,
}

impl LineDecorationProvider for EditorMarks {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let theme = cx.theme();
        let dots = self.dots.borrow();
        let dots = dots.iter().filter(|(row, _)| rows.contains(row));
        let mut lines: Vec<_> = dots
            .map(|(row, bound)| {
                let icon = if *bound {
                    BREAKPOINT
                } else {
                    BREAKPOINT_UNBOUND
                };
                LineDecoration::new(*row).with_gutter_icon(icon, theme.danger)
            })
            .collect();
        let stopped = self.stopped.get().filter(|row| rows.contains(row));
        lines.extend(
            stopped
                .map(|row| LineDecoration::new(row).with_background(theme.warning.opacity(0.12))),
        );
        lines
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

impl InlayHintProvider for EditorMarks {
    fn inlay_hints(
        &self,
        text: &Rope,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Task<Result<Vec<InlayHint>>> {
        let values = self.values.borrow();
        let hints = values.iter().map(|(at, value)| InlayHint {
            position: text.offset_to_position(*at),
            label: InlayHintLabel::String(value.clone()),
            kind: None,
            text_edits: None,
            tooltip: None,
            padding_left: Some(true),
            padding_right: None,
            data: None,
        });
        Task::ready(Ok(hints.collect()))
    }
}

/// A value as it shows beside its name: on one line, and not too long.
fn short_value(value: &str) -> String {
    const LIMIT: usize = 40;
    let line = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LIMIT {
        return line;
    }
    line.chars().take(LIMIT - 1).chain(['…']).collect()
}

/// Where each local's value goes: after the first use of its name in the form around `at`,
/// which for a function is its parameter list.
fn value_places(
    text: &str,
    reading: &lisp::Reading,
    at: usize,
    values: &[(String, String)],
) -> Vec<(usize, String)> {
    let Some(form) = reading.form_at(at).filter(|f| at < f.end) else {
        return Vec::new();
    };
    // The compiler's names, such as #:G2, are not in the code.
    let mut wanted: BTreeMap<String, &String> = values
        .iter()
        .filter(|(name, _)| !name.starts_with("#:"))
        .map(|(name, value)| (summary::bare_name(name), value))
        .collect();
    let named = |t: &&lisp::Token| {
        form.contains(&t.range.start)
            && matches!(
                t.kind,
                lisp::Kind::Symbol | lisp::Kind::Special | lisp::Kind::Definition
            )
    };
    reading
        .tokens
        .iter()
        .filter(named)
        .filter_map(|t| {
            let value = wanted.remove(&text[t.range.clone()].to_lowercase())?;
            Some((t.range.end, short_value(value)))
        })
        .collect()
}

/// Where a breakpoint is after an edit. None when the edit removed its form.
fn carried(breakpoint: &Breakpoint, edit: &Edit) -> Option<Breakpoint> {
    let last = breakpoint.to - 1;
    let (from, end) = (edit.follow(breakpoint.from), edit.follow(last));
    (end > from).then_some(Breakpoint {
        from,
        to: end + 1,
        // The compiled code is the old text's.
        bound: false,
    })
}

impl Workspace {
    /// Inspecting, packages and more REPLs work in Common Lisp only.
    pub(super) fn debugs(&self, cx: &App) -> bool {
        self.repl.read(cx).dialect() == Dialect::CommonLisp
    }

    /// Breakpoints, stepping, traces and profiles work in SBCL only.
    pub(super) fn on_sbcl(&self, cx: &App) -> bool {
        self.debugs(cx) && self.repl.read(cx).runtime() == Runtime::Sbcl
    }

    /// ECL needs a function's source to show its code.
    pub(super) fn disassembles(&self, cx: &App) -> bool {
        self.debugs(cx) && self.repl.read(cx).runtime() != Runtime::Ecl
    }

    pub(super) fn debugger_event(
        &mut self,
        event: &DebuggerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DebuggerEvent::ShowFrame { id, go } => self.show_frame(*id, *go, window, cx),
            DebuggerEvent::Values(id, values) => {
                self.frame_values = Some((*id, values.clone()));
                self.draw_mark(cx);
            }
            DebuggerEvent::Inspect(op) => self.inspect(op.clone(), cx),
            DebuggerEvent::Explain => {
                if let Some(question) = self.debugger.read(cx).question() {
                    self.explain_error(question, cx);
                }
            }
            DebuggerEvent::Lesson => self.show_restarts(cx),
            DebuggerEvent::Define { name, caller } => {
                self.define(name.clone(), caller.clone(), window, cx)
            }
        }
    }

    pub(super) fn inspector_event(&mut self, event: &InspectorEvent, cx: &mut Context<Self>) {
        match event {
            InspectorEvent::Opened => self.right.show(Side::Inspector),
            InspectorEvent::Closed => self.right.shown = None,
            InspectorEvent::Failed(message) => self.fail(message.clone(), cx),
        }
        cx.notify();
    }

    pub(super) fn inspect(&mut self, op: Op, cx: &mut Context<Self>) {
        self.inspector
            .update(cx, |inspector, cx| inspector.show(op, cx));
    }

    /// Inspects the selection, or the name at the cursor.
    pub(super) fn inspect_symbol(
        &mut self,
        _: &InspectSymbol,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.debugs(cx) {
            return cx.propagate();
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let editor = tab.editor.read(cx);
        let (selected, cursor) = (editor.selected_range(), editor.cursor());
        let named = if selected.is_empty() {
            self.name_at(cursor, cx)
        } else {
            let text = editor.value().to_string();
            let reading = lisp::read(tab.dialect.unwrap_or(Dialect::CommonLisp), &text);
            let package = lisp::package_at(&text, &reading, selected.start);
            Some((text[selected].to_string(), package))
        };
        if let Some((form, package)) = named {
            self.inspect(Op::Inspect { form, package }, cx);
        }
    }

    pub(super) fn toggle_inspector(
        &mut self,
        _: &ToggleInspector,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.right.shown == Some(Side::Inspector);
        if (self.project.is_some() && self.debugs(cx)) || shown {
            self.right.toggle(Side::Inspector);
            cx.notify();
        }
    }

    pub(super) fn step(&mut self, step: Step, cx: &mut Context<Self>) -> bool {
        self.debugger
            .update(cx, |debugger, cx| debugger.step(step, cx))
    }

    /// Ends what the last Lisp process stopped in.
    pub(super) fn forget_debugging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.debugger.update(cx, |debugger, cx| {
            debugger.lisp_event(&Event::Disconnected, window, cx)
        });
        self.inspector
            .update(cx, |inspector, cx| inspector.forget(cx));
        self.traces.update(cx, |traces, cx| traces.forget(cx));
        self.profiler
            .update(cx, |profiler, cx| profiler.lisp_ended(cx));
        self.unmark(cx);
        self.forget_repls();
        self.plugins.update(cx, |plugins, cx| plugins.forget(cx));
    }

    pub(super) fn unmark(&mut self, cx: &mut Context<Self>) {
        self.marking = Task::ready(());
        self.frame_values = None;
        if self.mark.take().is_some() {
            self.draw_mark(cx);
        }
    }

    /// Clears the mark once the debugger it is for closed.
    pub(super) fn drop_old_mark(&mut self, cx: &mut Context<Self>) {
        let old = |m: &Mark| !self.debugger.read(cx).has(m.id);
        if self.mark.as_ref().is_some_and(old) {
            self.unmark(cx);
        }
    }

    fn show_frame(&mut self, id: FrameId, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        let op = Op::FrameSource {
            thread: id.thread,
            frame: id.frame,
        };
        let source = core::lisp(op, cx);
        self.marking = cx.spawn_in(window, async move |this, cx| {
            let place = match source.await {
                Ok(Reply::Location { location }) => location.as_ref().and_then(|l| {
                    let path = nav::file_of(l)?;
                    Some((path, l.offset.unwrap_or(0)))
                }),
                _ => None,
            };
            let shown = match place {
                Some((path, at)) => {
                    let to = Place::Offset(at);
                    let shown = if go {
                        Self::jump(&this, path.clone(), to, cx).await
                    } else {
                        Self::show_quietly(&this, path.clone(), to, cx).await
                    };
                    shown.then_some((path, at))
                }
                None => None,
            };
            this.update(cx, |this, cx| {
                match shown {
                    Some((path, at)) if this.debugger.read(cx).has(id) => {
                        this.mark = Some(Mark { id, path, at });
                        this.draw_mark(cx);
                    }
                    None if go => this.message = "This frame has no source to show".into(),
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Shows a place while the user goes on in the REPL or the debugger.
    async fn show_quietly(
        this: &WeakEntity<Self>,
        path: PathBuf,
        place: Place,
        cx: &mut AsyncWindowContext,
    ) -> bool {
        let Some(content) = Self::content_of(this, &path, cx).await else {
            return false;
        };
        this.update_in(cx, |this, window, cx| {
            let focused = window.focused(cx);
            this.add_tab(path, content, window, cx);
            this.reveal(|text| place.byte(text), window, cx);
            if let Some(focused) = focused {
                focused.focus(window, cx);
            }
        })
        .is_ok()
    }

    /// Draws the form a stopped frame is at, and its values, in the file that has it.
    fn draw_mark(&mut self, cx: &mut Context<Self>) {
        for ix in 0..self.tabs.len() {
            self.draw_mark_in(ix, cx);
        }
    }

    pub(super) fn draw_mark_in(&self, ix: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let mark = self.mark.as_ref().filter(|m| m.path == tab.path);
        let Some(mark) = mark else {
            // Most files never have one.
            if tab.marks.stopped.take().is_some() {
                tab.stopped_form.clear(cx);
                tab.marks.values.take();
                tab.editor.update(cx, |editor, cx| editor.refresh(cx));
            }
            return;
        };
        let text = tab.noted_text.to_string();
        let reading = lisp::read(Dialect::CommonLisp, &text);
        let at = lisp::byte_offset(&text, mark.at);
        let form = {
            let text = Text::new(&text);
            let form = source_tree::form_from(Dialect::CommonLisp, &text, mark.at as usize);
            form.map(|(from, to)| text.byte_of(from)..text.byte_of(to))
        };
        let form = form.or_else(|| reading.name_at(at));
        let color = cx.theme().warning.opacity(0.7);
        let frame = form.map(|form| RangeDecoration::new(form).with_color(color));
        tab.stopped_form.set(frame.into_iter().collect(), cx);
        let values = self
            .frame_values
            .as_ref()
            .filter(|(id, _)| *id == mark.id)
            .map(|(_, values)| value_places(&text, &reading, at, values));
        tab.marks
            .stopped
            .set(Some(text[..at].matches('\n').count()));
        tab.marks.values.replace(values.unwrap_or_default());
        tab.editor.update(cx, |editor, cx| editor.refresh(cx));
    }

    /// Whether an edit to the file at `path` moves something that debugging shows.
    pub(super) fn debugs_file(&self, path: &Path) -> bool {
        self.breakpoints.get(path).is_some_and(|b| !b.is_empty())
            || self.mark.as_ref().is_some_and(|m| m.path == path)
    }

    /// Moves the breakpoints and the mark with their code.
    pub(super) fn carry_debugging(&mut self, path: &Path, edit: &Edit, cx: &mut Context<Self>) {
        if let Some(breakpoints) = self.breakpoints.get_mut(path) {
            *breakpoints = breakpoints
                .iter()
                .filter_map(|b| carried(b, edit))
                .collect();
        }
        if let Some(mark) = self.mark.as_mut().filter(|m| m.path == *path) {
            mark.at = edit.follow(mark.at);
            for ix in self.tabs_of(path) {
                self.draw_mark_in(ix, cx);
            }
        }
        self.draw_breakpoints_of(path, cx);
    }

    fn draw_breakpoints_of(&self, path: &Path, cx: &mut Context<Self>) {
        for ix in self.tabs_of(path) {
            self.draw_breakpoints(ix, cx);
        }
    }

    pub(super) fn draw_breakpoints(&self, ix: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let text = tab.noted_text.to_string();
        let row = |b: &Breakpoint| {
            let at = lisp::byte_offset(&text, b.from);
            (text[..at].matches('\n').count(), b.bound)
        };
        let breakpoints = self.breakpoints.get(&tab.path);
        let dots = breakpoints.map_or(Vec::new(), |list| list.iter().map(row).collect());
        tab.marks.dots.replace(dots);
        tab.editor.update(cx, |_, cx| cx.notify());
    }

    /// A click left of a line sets a breakpoint there, or clears it.
    pub(super) fn click_gutter(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Left && self.click_change(event, window, cx) {
            return cx.stop_propagation();
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if event.button != MouseButton::Left || !tab.has_breakpoints() || !self.on_sbcl(cx) {
            return;
        }
        let hit = tab.editor.read(cx).hit_test(event.position);
        if let Some(hit) = hit
            && matches!(hit.area, InputHitArea::Gutter { .. })
            && let Some(row) = hit.row
        {
            cx.stop_propagation();
            self.toggle_breakpoint_on(row, cx);
        }
    }

    pub(super) fn toggle_breakpoint(
        &mut self,
        _: &ToggleBreakpoint,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !tab.has_breakpoints() || !self.on_sbcl(cx) {
            return cx.propagate();
        }
        let row = tab.editor.read(cx).cursor_position().line as usize;
        self.toggle_breakpoint_on(row, cx);
    }

    fn toggle_breakpoint_on(&mut self, row: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        let path = tab.path.clone();
        let text = Text::new(&tab.noted_text.to_string());
        let mut lines = text.chars.split(|c| *c == '\n');
        let from: usize = lines.by_ref().take(row).map(|l| l.len() + 1).sum();
        let to = from + lines.next().map_or(0, <[char]>::len);
        let breakpoints = self.breakpoints.entry(path.clone()).or_default();
        let before = breakpoints.len();
        breakpoints.retain(|b| !(from as i64..=to as i64).contains(&b.from));
        if breakpoints.len() == before {
            let form = source_tree::breakpoint_form(Dialect::CommonLisp, &text, from, to);
            let Some((from, to)) = form else {
                self.message = "No form starts on this line to stop at".into();
                return cx.notify();
            };
            breakpoints.push(Breakpoint {
                from: from as i64,
                to: to as i64,
                bound: false,
            });
            breakpoints.sort_by_key(|b| b.from);
        }
        self.draw_breakpoints_of(&path, cx);
        self.send_breakpoints(path, true, cx);
    }

    /// Sends a file's breakpoints to Lisp, which puts them on the code compiled from it.
    /// `toggled` is for a breakpoint that was just set, whose state the user wants to know.
    pub(super) fn send_breakpoints(
        &mut self,
        path: PathBuf,
        toggled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(breakpoints) = self.breakpoints.get(&path) else {
            return;
        };
        if !self.ready() || !self.on_sbcl(cx) {
            return;
        }
        let sent = breakpoints.clone();
        let tab = self.tabs.iter().find(|t| t.path == path);
        let text = Text::new(&tab.map_or(String::new(), |t| t.noted_text.to_string()));
        let label = |b: &Breakpoint| {
            let end = text.chars.len();
            let form = text.slice((b.from as usize).min(end), (b.to as usize).min(end));
            let line = form.split_whitespace().collect::<Vec<_>>().join(" ");
            if line.chars().count() > 48 {
                line.chars().take(47).chain(['…']).collect()
            } else {
                line
            }
        };
        let ranges: Vec<_> = sent
            .iter()
            .map(|b| format!("({} {} {})", b.from, b.to, check::lisp_string(&label(b))))
            .collect();
        // SBCL warns about source it cannot place, which says nothing about the breakpoints.
        let op = Op::Eval {
            form: format!(
                "(handler-bind ((warning #'muffle-warning)) (zparen::set-breakpoints {} '({})))",
                check::lisp_string(&path.display().to_string()),
                ranges.join(" ")
            ),
            package: lisp::USER_PACKAGE.into(),
        };
        let reply = core::lisp(op, cx);
        let file = path.clone();
        let binding = cx.spawn(async move |this, cx| {
            let Ok(Reply::Evaluated { value, .. }) = reply.await else {
                return;
            };
            let bound: HashSet<i64> = value
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|n| n.parse().ok())
                .collect();
            this.update(cx, |this, cx| {
                // An edit since then left the compiled code behind.
                let now = this.breakpoints.get_mut(&path);
                let Some(now) = now.filter(|now| {
                    now.len() == sent.len() && now.iter().zip(&sent).all(|(a, b)| a.from == b.from)
                }) else {
                    return;
                };
                for breakpoint in now.iter_mut() {
                    breakpoint.bound = bound.contains(&breakpoint.from);
                }
                if toggled {
                    this.message = if now.iter().all(|b| b.bound) {
                        SharedString::default()
                    } else {
                        "A hollow breakpoint is not on compiled code: compile the file or the form"
                            .into()
                    };
                }
                this.draw_breakpoints_of(&path, cx);
                cx.notify();
            })
            .ok();
        });
        // Answers can come out of order, and only the last one is true.
        self.binding.insert(file, binding);
    }

    /// The breakpoints of `from`, or of the files in it, are now in `to`. They show hollow until
    /// the code is compiled from its new place.
    pub(super) fn breakpoints_moved(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        if let Some(mark) = &mut self.mark
            && let Some(path) = files::moved(&mark.path, from, to)
        {
            mark.path = path;
        }
        for old in self.breakpoints.keys().cloned().collect::<Vec<_>>() {
            let Some(new) = files::moved(&old, from, to) else {
                continue;
            };
            let mut breakpoints = std::mem::take(self.breakpoints.entry(old.clone()).or_default());
            for breakpoint in &mut breakpoints {
                breakpoint.bound = false;
            }
            self.breakpoints.insert(new.clone(), breakpoints);
            // Lisp drops those of the old path.
            self.send_breakpoints(old.clone(), false, cx);
            self.breakpoints.remove(&old);
            self.draw_breakpoints_of(&new, cx);
            self.send_breakpoints(new, false, cx);
        }
    }

    pub(super) fn send_all_breakpoints(&mut self, cx: &mut Context<Self>) {
        for path in self.breakpoints.keys().cloned().collect::<Vec<_>>() {
            self.send_breakpoints(path, false, cx);
        }
    }

    /// New code has none of the old code's breakpoints, and a stopped frame may now run old code.
    pub(super) fn code_compiled(&mut self, path: &Path, cx: &mut Context<Self>) {
        semantic::code_changed(cx);
        self.send_breakpoints(path.into(), false, cx);
        self.debugger
            .update(cx, |debugger, cx| debugger.code_changed(cx));
    }

    /// Writes a stub for an undefined function: after the form that calls it, or in the REPL's
    /// input when the call is in no file.
    fn define(
        &mut self,
        name: String,
        caller: Option<(PathBuf, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stub = format!("(defun {name} ()\n  nil)");
        // The body, to type over.
        let body = stub.len() - 4..stub.len() - 1;
        cx.spawn_in(window, async move |this, cx| {
            let opened = match caller {
                Some((path, line)) => Self::jump(&this, path, Place::Line(line, 0), cx).await,
                None => false,
            };
            this.update_in(cx, |this, window, cx| {
                let Some(tab) = this.tabs.get(this.active).filter(|_| opened) else {
                    this.show_panel(Panel::Repl, cx);
                    let repl = this.shown_repl().clone();
                    return repl.update(cx, |repl, cx| repl.put(stub, body, window, cx));
                };
                let editor = tab.editor.clone();
                if this.locked(cx) {
                    return;
                }
                editor.update(cx, |editor, cx| {
                    let text = editor.value().to_string();
                    let reading = lisp::read(Dialect::CommonLisp, &text);
                    let at = editor.cursor();
                    let form = reading.form_at(at).filter(|f| at <= f.end);
                    let end = form.map_or(text.len(), |f| f.end);
                    editor.set_selected_range(end..end, cx);
                    editor.insert(format!("\n\n{stub}"), window, cx);
                    let start = end + 2;
                    editor.set_selected_range(start + body.start..start + body.end, cx);
                    editor.focus(window, cx);
                });
                this.follow_editor(&editor, By::Command, window, cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Breakpoint, carried, short_value, value_places};
    use crate::lisp::{Dialect, read};
    use crate::problems::Edit;

    fn values(text: &str, at: usize, values: &[(&str, &str)]) -> Vec<(usize, String)> {
        let values: Vec<_> = values
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect();
        value_places(text, &read(Dialect::CommonLisp, text), at, &values)
    }

    #[test]
    fn puts_each_value_after_the_first_use_of_its_name() {
        let text = "(defun area (r) \"r\" ; r\n  (* r pi))\n(area 2)";
        let locals = [("DEMO::R", "2"), ("#:G2", "9"), ("GONE", "1")];
        let at = text.find("(* r").unwrap();
        assert_eq!(values(text, at, &locals), [(14, "2".to_string())]);
        assert_eq!(values(text, text.len(), &locals), []);
    }

    #[test]
    fn shortens_a_long_value() {
        assert_eq!(short_value("(1\n  2)"), "(1 2)");
        let long = short_value(&"λ".repeat(60));
        assert_eq!(long.chars().count(), 40);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn a_breakpoint_follows_its_form_until_the_form_goes() {
        let old = "(defun f ()\n  (g 1))";
        let at = |text: &str| text.find("(g").unwrap() as i64;
        let breakpoint = Breakpoint {
            from: at(old),
            to: at(old) + 5,
            bound: true,
        };
        let after = |new: &str| carried(&breakpoint, &Edit::between(old, new));
        let new = "; note\n(defun f ()\n  (g 1))";
        let moved = after(new).unwrap();
        assert_eq!(&new[moved.from as usize..moved.to as usize], "(g 1)");
        assert!(!moved.bound);
        let new = "(defun f ()\n  (g 1 2))";
        let grown = after(new).unwrap();
        assert_eq!(&new[grown.from as usize..grown.to as usize], "(g 1 2)");
        let new = "(defun f ()\n  (g 1) (h))";
        let kept = after(new).unwrap();
        assert_eq!(&new[kept.from as usize..kept.to as usize], "(g 1)");
        assert_eq!(after("(defun f ()\n  )"), None);
    }
}
