//! Traces functions, and the Trace panel, which shows each call with its arguments and values.

use crate::core;
use crate::lisp;
use crate::nav::short_name;
use crate::semantic;
use crate::shortcuts;
use crate::tools::{self, ToolEvent, disclosure, quiet, relist};
use crate::workspace::ToggleTrace;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, h_flex,
};
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use zparen_core::ops::{Op, Reply, TraceEntry};

/// The levels of calls that show at first, and the levels that move a row to the right.
const OPEN: usize = 2;
const INDENTS: usize = 40;

/// A call that shows.
#[derive(Debug, PartialEq)]
struct Row {
    entry: usize,
    depth: usize,
    /// None when it made no traced call.
    open: Option<bool>,
}

pub struct Traces {
    /// The names of the traced functions, with their packages.
    specs: Vec<String>,
    /// Lisp gives only the latest calls, and says how many there were.
    total: i64,
    entries: Vec<TraceEntry>,
    toggled: HashSet<i64>,
    rows: Vec<Row>,
    list: ListState,
    asking: Task<()>,
    _code: Subscription,
}

impl EventEmitter<ToolEvent> for Traces {}

fn rows(entries: &[TraceEntry], toggled: &HashSet<i64>) -> Vec<Row> {
    let known: HashSet<i64> = entries.iter().map(|e| e.id).collect();
    let mut made: HashMap<i64, Vec<usize>> = HashMap::new();
    let mut left = Vec::new();
    for (ix, entry) in entries.iter().enumerate() {
        match entry.parent.filter(|parent| known.contains(parent)) {
            Some(parent) => made.entry(parent).or_default().push(ix),
            None => left.push((ix, 0)),
        }
    }
    left.reverse();
    let mut rows = Vec::new();
    while let Some((entry, depth)) = left.pop() {
        let id = entries[entry].id;
        let calls = made.get(&id);
        let open = calls.map(|_| (depth < OPEN) != toggled.contains(&id));
        if let (Some(calls), Some(true)) = (calls, open) {
            left.extend(calls.iter().rev().map(|call| (*call, depth + 1)));
        }
        rows.push(Row { entry, depth, open });
    }
    rows
}

impl Traces {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            specs: Vec::new(),
            total: 0,
            entries: Vec::new(),
            toggled: HashSet::new(),
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            asking: Task::ready(()),
            // Code that ran can have called a traced function.
            _code: semantic::on_change(cx, |this, cx| {
                if !this.specs.is_empty() {
                    this.refresh(cx);
                }
            }),
        }
    }

    pub fn traced(&self) -> usize {
        self.specs.len()
    }

    /// Whether the function that `name` names in a file is traced. The package is not compared.
    pub fn traces(&self, name: &str) -> bool {
        let name = name.rsplit(':').next().unwrap_or(name);
        let mut specs = self.specs.iter().map(|spec| short_name(spec));
        specs.any(|spec| spec.eq_ignore_ascii_case(name))
    }

    pub fn can_clear(&self) -> bool {
        self.total > 0
    }

    /// A new Lisp traces nothing.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.asking = Task::ready(());
        self.take(Vec::new(), 0, Vec::new(), cx);
    }

    fn take(
        &mut self,
        specs: Vec<String>,
        total: i64,
        entries: Vec<TraceEntry>,
        cx: &mut Context<Self>,
    ) {
        if total < self.total {
            // The calls count from zero again after a clear.
            self.toggled.clear();
        }
        (self.specs, self.total, self.entries) = (specs, total, entries);
        self.list_rows(cx);
    }

    fn list_rows(&mut self, cx: &mut Context<Self>) {
        self.rows = rows(&self.entries, &self.toggled);
        relist(&self.list, self.rows.len());
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let reply = core::lisp(Op::TraceReport, cx);
        self.asking = cx.spawn(async move |this, cx| {
            // A Lisp that is stopped or busy keeps the calls it told of before.
            if let Ok(Reply::Traces {
                specs,
                total,
                entries,
            }) = reply.await
            {
                this.update(cx, |this, cx| this.take(specs, total, entries, cx))
                    .ok();
            }
        });
    }

    /// Starts or stops tracing a function, and says which it did.
    pub fn toggle(
        &mut self,
        name: String,
        package: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        let before = self.specs.clone();
        let op = Op::ToggleTrace {
            name: name.clone(),
            package,
        };
        let done = core::lisp(op, cx);
        let gone = |_| "The window is closed.".to_string();
        cx.spawn(async move |this, cx| {
            done.await?;
            let report = this.update(cx, |_, cx| core::lisp(Op::TraceReport, cx));
            let report = report.map_err(gone)?.await?;
            this.update(cx, |this, cx| {
                if let Reply::Traces {
                    specs,
                    total,
                    entries,
                } = report
                {
                    this.take(specs, total, entries, cx);
                }
                match this.specs.iter().find(|spec| !before.contains(spec)) {
                    Some(added) => {
                        cx.emit(ToolEvent::Show);
                        format!("tracing {}", short_name(added))
                    }
                    None => format!("stopped tracing {}", name.to_uppercase()),
                }
            })
            .map_err(gone)
        })
    }

    fn stop(&mut self, spec: String, cx: &mut Context<Self>) {
        let done = self.toggle(spec, lisp::USER_PACKAGE.into(), cx);
        cx.spawn(async move |this, cx| {
            if let Err(message) = done.await {
                this.update(cx, |_, cx| cx.emit(ToolEvent::Failed(message)))
                    .ok();
            }
        })
        .detach();
    }

    pub fn untrace_all(&mut self, cx: &mut Context<Self>) {
        self.ask(Op::UntraceAll, cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.ask(Op::ClearTraces, cx);
    }

    fn ask(&mut self, op: Op, cx: &mut Context<Self>) {
        let done = core::lisp(op, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| match done {
                Ok(_) => this.refresh(cx),
                Err(message) => cx.emit(ToolEvent::Failed(message)),
            })
            .ok();
        })
        .detach();
    }

    fn render_row(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix) else {
            return Empty.into_any_element();
        };
        let entry = &self.entries[row.entry];
        let theme = cx.theme();
        let id = entry.id;
        let toggle = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            if !this.toggled.remove(&id) {
                this.toggled.insert(id);
            }
            this.list_rows(cx);
        });
        let part = |(part, text): (usize, &String), value: bool| {
            let what = if value { "value" } else { "argument" };
            let op = Op::InspectTracePart {
                id,
                part: part as i64,
                value,
            };
            div()
                .id(SharedString::from(format!("{what}-{id}-{part}")))
                .role(Role::Button)
                .aria_label(format!("Inspect {what} {text}"))
                .test_support()
                .px_0p5()
                .rounded_sm()
                .cursor_pointer()
                .text_color(theme.primary)
                .hover(|s| s.bg(theme.list_hover))
                .child(text.clone())
                .tooltip(|window, cx| Tooltip::new("Inspect").build(window, cx))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(ToolEvent::Inspect(op.clone()))))
        };
        let full = entry.name.clone();
        let name = div()
            .id(("name", ix))
            .child(short_name(&entry.name).to_string())
            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx));
        let call = h_flex()
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .gap_x_1()
            .child(name)
            .child(quiet("(", cx))
            .children(entry.args.iter().enumerate().map(|arg| part(arg, false)))
            .child(quiet(")", cx));
        let call = if !entry.done {
            call.child(quiet("running, or left without returning", cx))
        } else if entry.values.is_empty() {
            call.child(quiet("⇒ no values", cx))
        } else {
            let values = entry.values.iter().enumerate();
            call.child(quiet("⇒", cx))
                .children(values.map(|value| part(value, true)))
        };
        h_flex()
            .items_start()
            .pl(px(8.) + px(14.) * row.depth.min(INDENTS))
            .pr_3()
            .py_0p5()
            .font_family(theme.mono_font_family.clone())
            .text_xs()
            .child(disclosure(("open", ix), row.open, toggle))
            .child(call)
            .into_any_element()
    }
}

impl Render for Traces {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let chips = self.specs.iter().enumerate().map(|(ix, spec)| {
            let (full, name, stop) = (spec.clone(), short_name(spec).to_string(), spec.clone());
            h_flex()
                .id(("spec", ix))
                .pl_1p5()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_xs()
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                .child(name.clone())
                .child(
                    Button::new(("stop", ix))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::Close).size_2p5())
                        .tooltip(format!("Stop tracing {name}"))
                        .on_click(cx.listener(move |this, _, _, cx| this.stop(stop.clone(), cx))),
                )
        });
        let nothing = self.specs.is_empty();
        let shown = self.entries.len();
        let count = (self.total > 0).then(|| {
            let calls = if self.total == 1 { "call" } else { "calls" };
            let latest = if self.total > shown as i64 {
                format!(", latest {shown} shown")
            } else {
                String::new()
            };
            quiet(format!("{} {calls}{latest}", self.total), cx)
        });
        let button = |id: &'static str, label| Button::new(id).outline().xsmall().label(label);
        let bar = tools::bar(cx)
            .children(nothing.then(|| quiet("Nothing traced", cx)))
            .children(chips)
            .child(div().flex_1())
            .children(count)
            .child(
                button("refresh", "Refresh")
                    .icon(IconName::RefreshCw)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                button("untrace-all", "Untrace all")
                    .disabled(nothing)
                    .on_click(cx.listener(|this, _, _, cx| this.untrace_all(cx))),
            );
        let panel = tools::panel(cx).child(bar);
        if self.rows.is_empty() {
            let text = if nothing {
                let key = shortcuts::key_of(&ToggleTrace, cx).unwrap_or_default();
                format!(
                    "Trace a function with {key} on its name (,t in Vim). Each call it makes is \
                     recorded here with its arguments and what it returned."
                )
            } else {
                "No calls yet. Run code that calls a traced function.".into()
            };
            return panel.child(tools::empty(text, cx));
        }
        let this = cx.entity();
        let row = move |ix, _: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.render_row(ix, cx))
        };
        panel.child(list(self.list.clone(), row).flex_1().min_h_0().py_1())
    }
}

#[cfg(test)]
mod tests {
    use super::{HashSet, TraceEntry, rows};

    fn call(id: i64, parent: Option<i64>) -> TraceEntry {
        TraceEntry {
            id,
            parent,
            name: "APP::F".into(),
            args: Vec::new(),
            values: Vec::new(),
            done: true,
        }
    }

    fn shown(entries: &[TraceEntry], toggled: &[i64]) -> Vec<(i64, usize, Option<bool>)> {
        let rows = rows(entries, &toggled.iter().copied().collect::<HashSet<_>>());
        let row = |r: super::Row| (entries[r.entry].id, r.depth, r.open);
        rows.into_iter().map(row).collect()
    }

    #[test]
    fn calls_show_under_the_call_that_made_them() {
        // The caller of 5 is older than the calls that Lisp gave.
        let all = [
            call(5, Some(1)),
            call(6, Some(5)),
            call(7, Some(6)),
            call(8, Some(7)),
            call(9, None),
        ];
        let open = Some(true);
        assert_eq!(
            shown(&all, &[]),
            [
                (5, 0, open),
                (6, 1, open),
                (7, 2, Some(false)),
                (9, 0, None)
            ]
        );
        assert_eq!(shown(&all, &[5]), [(5, 0, Some(false)), (9, 0, None)]);
        assert_eq!(shown(&all, &[7]).len(), 5);
    }
}
