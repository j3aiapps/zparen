//! Runs the tests of a system, and the Tests panel, which shows how they went as a tree.

use crate::core;
use crate::shortcuts;
use crate::tools::{self, ToolEvent, disclosure, quiet, relist};
use crate::tour;
use crate::workspace::RunTests;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use zparen_core::ops::{Op, Reply, TestKind, TestNode, TestRef, TestRun, TestStatus};

/// Where a node is in the tree: its place in each list from the top.
type Path = Vec<usize>;

pub struct Testing {
    /// The system tested last, and how it went.
    last: Option<(String, TestRun)>,
    /// What is tested now.
    running: Option<String>,
    failures_only: bool,
    /// The nodes that the user opened or closed.
    toggled: HashSet<Path>,
    rows: Vec<Path>,
    list: ListState,
    /// The run whose answer counts. An answer for a project that closed does not.
    turn: u64,
}

impl EventEmitter<ToolEvent> for Testing {}

fn node<'a>(nodes: &'a [TestNode], path: &[usize]) -> Option<&'a TestNode> {
    let (first, rest) = path.split_first()?;
    let found = nodes.get(*first)?;
    match rest {
        [] => Some(found),
        rest => node(&found.children, rest),
    }
}

/// Whether a node shows what it holds before the user toggles it.
fn opens(node: &TestNode) -> bool {
    node.status == TestStatus::Failed || node.kind == TestKind::Suite
}

/// The nodes that show, from the top.
fn rows(nodes: &[TestNode], failures_only: bool, toggled: &HashSet<Path>) -> Vec<Path> {
    fn add(
        nodes: &[TestNode],
        failures_only: bool,
        toggled: &HashSet<Path>,
        at: &mut Path,
        rows: &mut Vec<Path>,
    ) {
        for (ix, node) in nodes.iter().enumerate() {
            if failures_only && node.status == TestStatus::Passed {
                continue;
            }
            at.push(ix);
            rows.push(at.clone());
            if opens(node) != toggled.contains(at) {
                add(&node.children, failures_only, toggled, at, rows);
            }
            at.pop();
        }
    }
    let mut found = Vec::new();
    add(nodes, failures_only, toggled, &mut Vec::new(), &mut found);
    found
}

/// The named tests that failed, deepest first, so a nested test runs again, not its whole parent.
fn failed(nodes: &[TestNode]) -> Vec<&TestNode> {
    let mut found = Vec::new();
    for node in nodes {
        if node.status != TestStatus::Failed || node.kind == TestKind::Check {
            continue;
        }
        let inner = failed(&node.children);
        if inner.is_empty() {
            found.extend(node.id.is_some().then_some(node));
        } else {
            found.extend(inner);
        }
    }
    found
}

impl Testing {
    pub fn new() -> Self {
        Self {
            last: None,
            running: None,
            failures_only: false,
            toggled: HashSet::new(),
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            turn: 0,
        }
    }

    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        self.running = None;
        self.clear(cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.last = None;
        self.toggled.clear();
        self.list_rows(cx);
    }

    pub fn can_clear(&self) -> bool {
        self.last.is_some() && self.running.is_none()
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn failed(&self) -> i64 {
        self.last.as_ref().map_or(0, |(_, run)| run.failed)
    }

    /// The system tested last.
    pub fn system(&self) -> Option<&str> {
        self.last.as_ref().map(|(system, _)| system.as_str())
    }

    /// Shows a run that something else asked for.
    pub fn ran(&mut self, system: String, run: TestRun, cx: &mut Context<Self>) {
        self.last = Some((system, run));
        self.toggled.clear();
        self.list_rows(cx);
        cx.notify();
    }

    pub fn run_system(&mut self, system: String, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Tests, cx);
        let op = Op::RunTests {
            system: system.clone(),
        };
        self.run(system.clone(), system, op, cx);
    }

    fn run_again(&mut self, tests: &[&TestNode], cx: &mut Context<Self>) {
        let Some(system) = self.system().map(str::to_string) else {
            return;
        };
        // These cannot run one test and report it.
        let whole = |t: &&TestNode| matches!(t.framework.as_str(), "rove" | "rackunit");
        if tests.iter().any(whole) {
            return self.run_system(system, cx);
        }
        let name = match tests {
            [] => return,
            [one] => one.name.clone(),
            many => format!("{} tests", many.len()),
        };
        let named = tests.iter().filter_map(|t| {
            Some(TestRef {
                framework: t.framework.clone(),
                id: t.id.clone()?,
            })
        });
        let op = Op::RerunTests {
            tests: named.collect(),
        };
        self.run(name, system, op, cx);
    }

    fn run(&mut self, name: String, system: String, op: Op, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        self.running = Some(name);
        self.turn += 1;
        let turn = self.turn;
        cx.emit(ToolEvent::Show);
        cx.notify();
        let reply = core::lisp(op, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                if this.turn != turn {
                    return;
                }
                this.running = None;
                match reply {
                    Ok(Reply::Tests(run)) => {
                        this.ran(system, run, cx);
                    }
                    Ok(_) => {}
                    Err(message) => cx.emit(ToolEvent::Failed(message)),
                }
                cx.emit(ToolEvent::Ran);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn list_rows(&mut self, cx: &mut Context<Self>) {
        let nodes = self.last.as_ref().map_or(&[][..], |(_, run)| &run.tests);
        self.rows = rows(nodes, self.failures_only, &self.toggled);
        relist(&self.list, self.rows.len());
        cx.notify();
    }

    fn render_row(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let found = self.rows.get(ix).zip(self.last.as_ref());
        let found = found.and_then(|(path, (_, run))| Some((path, node(&run.tests, path)?)));
        let Some((path, test)) = found else {
            return Empty.into_any_element();
        };
        let theme = cx.theme();
        let (color, mark, went) = match test.status {
            TestStatus::Passed => (theme.success, "✓", "passed"),
            TestStatus::Failed => (theme.danger, "✕", "failed"),
            TestStatus::Skipped => (theme.muted_foreground, "–", "skipped"),
        };
        let indent = px(16.) * (path.len() - 1);
        if test.kind == TestKind::Check {
            return v_flex()
                .ml(px(32.) + indent)
                .my_0p5()
                .pl_2()
                .pr_3()
                .border_l_2()
                .border_color(color)
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .child(test.name.clone())
                .children(test.message.as_ref().map(|message| {
                    div()
                        .text_color(theme.muted_foreground)
                        .child(message.clone())
                }))
                .into_any_element();
        }
        let holds = |c: &TestNode| !self.failures_only || c.status != TestStatus::Passed;
        let open = test.children.iter().any(holds);
        let open = open.then(|| opens(test) != self.toggled.contains(path));
        let toggled = path.clone();
        let toggle = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            if !this.toggled.remove(&toggled) {
                this.toggled.insert(toggled.clone());
            }
            this.list_rows(cx);
        });
        let name = test.id.clone().unwrap_or(test.name.clone());
        h_flex()
            .pl(px(8.) + indent)
            .pr_3()
            .gap_1()
            .child(disclosure(("open", ix), open, toggle))
            .child(div().flex_none().w_4().text_color(color).child(mark))
            .child(
                Button::new(("test", ix))
                    .ghost()
                    .xsmall()
                    .label(test.name.clone())
                    .accessibility_label(format!("{} {went}", test.name))
                    .when(test.kind == TestKind::Suite, |b| b.font_semibold())
                    .tooltip(format!("Go to {}", test.name))
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(ToolEvent::GoToTest(name.clone()))),
                    ),
            )
            .children(test.id.is_some().then(|| {
                let test = test.clone();
                Button::new(("again", ix))
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(Icons::Play))
                    .disabled(self.running.is_some())
                    .tooltip(format!("Run {} again", test.name))
                    .on_click(cx.listener(move |this, _, _, cx| this.run_again(&[&test], cx)))
            }))
            .into_any_element()
    }

    fn render_summary(&self, cx: &App) -> Div {
        if let Some(name) = &self.running {
            return quiet(format!("Testing {name}…"), cx);
        }
        let Some((system, run)) = &self.last else {
            return quiet("No test run yet", cx);
        };
        let theme = cx.theme();
        let used = match run.frameworks.as_slice() {
            [] => String::new(),
            used => format!(" · {}", used.join(", ")),
        };
        let count = |n: i64, what: &str, color| {
            let text = format!("{n} {what}");
            (n > 0).then(|| div().text_color(color).font_semibold().child(text))
        };
        h_flex()
            .gap_2()
            .child(
                div()
                    .text_color(theme.success)
                    .font_semibold()
                    .child(format!("{} passed", run.passed)),
            )
            .children(count(run.failed, "failed", theme.danger))
            .children(count(run.skipped, "skipped", theme.muted_foreground))
            .child(quiet(format!("{system} · {:.2} s{used}", run.seconds), cx))
    }
}

impl Render for Testing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.running.is_some();
        let tests = self.last.as_ref().map(|(_, run)| run.tests.as_slice());
        let none_failed = failed(tests.unwrap_or_default()).is_empty();
        let bar = tools::bar(cx)
            .child(self.render_summary(cx))
            .child(div().flex_1())
            .child(
                Checkbox::new("failures-only")
                    .label("Failures only")
                    .checked(self.failures_only)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.failures_only = *on;
                        this.list_rows(cx);
                    })),
            )
            .child(
                Button::new("rerun-failed")
                    .outline()
                    .xsmall()
                    .label("Rerun failed")
                    .disabled(none_failed || busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let Some((_, run)) = this.last.clone() else {
                            return;
                        };
                        this.run_again(&failed(&run.tests), cx);
                    })),
            )
            .child(
                Button::new("run-again")
                    .outline()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .label("Run again")
                    .disabled(self.last.is_none() || busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(system) = this.system().map(str::to_string) {
                            this.run_system(system, cx);
                        }
                    })),
            );
        let panel = tools::panel(cx).child(bar);
        let text = match tests {
            None => {
                let key = shortcuts::key_of(&RunTests, cx).unwrap_or_default();
                format!(
                    "Press {key} to run the project's tests. FiveAM, Parachute, Rove and RackUnit \
                     results appear here as a tree."
                )
            }
            Some([]) => {
                "The test run finished without results that ZParen can read. Its output is \
                         in the REPL."
                    .into()
            }
            Some(_) if self.rows.is_empty() => "No test failed.".into(),
            Some(_) => {
                let this = cx.entity();
                let row = move |ix, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.render_row(ix, cx))
                };
                return panel.child(list(self.list.clone(), row).flex_1().min_h_0().py_1());
            }
        };
        panel.child(tools::empty(text, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{HashSet, TestKind, TestNode, TestStatus, failed, node, rows};
    use TestKind::{Check, Suite, Test};
    use TestStatus::{Failed, Passed};

    fn make(name: &str, kind: TestKind, status: TestStatus, children: Vec<TestNode>) -> TestNode {
        TestNode {
            id: (kind != Check).then(|| name.into()),
            framework: "fiveam".into(),
            name: name.into(),
            kind,
            status,
            message: None,
            children,
        }
    }

    fn tree() -> Vec<TestNode> {
        let good = make(
            "good",
            Test,
            Passed,
            vec![make("ok", Check, Passed, vec![])],
        );
        let checks = vec![
            make("ok", Check, Passed, vec![]),
            make("no", Check, Failed, vec![]),
        ];
        let bad = make("bad", Test, Failed, checks);
        vec![make("all", Suite, Failed, vec![good, bad])]
    }

    fn names(nodes: &[TestNode], failures_only: bool, toggled: &[&[usize]]) -> String {
        let toggled: HashSet<_> = toggled.iter().map(|p| p.to_vec()).collect();
        let rows = rows(nodes, failures_only, &toggled);
        let names = rows.iter().map(|p| node(nodes, p).unwrap().name.as_str());
        names.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn suites_and_failed_tests_show_what_they_hold() {
        assert_eq!(names(&tree(), false, &[]), "all good bad ok no");
        assert_eq!(names(&tree(), true, &[]), "all bad no");
        assert_eq!(
            names(&tree(), false, &[&[0, 0], &[0, 1]]),
            "all good ok bad"
        );
        assert_eq!(names(&tree(), true, &[&[0]]), "all");
    }

    #[test]
    fn the_deepest_failed_tests_run_again() {
        let names = |nodes: &[TestNode]| -> Vec<String> {
            failed(nodes).iter().map(|t| t.name.clone()).collect()
        };
        assert_eq!(names(&tree()), ["bad"]);
        // A suite can fail by itself, and a group without a name cannot run again.
        let mut suite = make("alone", Suite, Failed, vec![]);
        assert_eq!(names(&[suite.clone()]), ["alone"]);
        suite.id = None;
        assert!(names(&[suite]).is_empty());
    }
}
