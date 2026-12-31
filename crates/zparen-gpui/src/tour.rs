//! Getting Started: a short list of things to try. Each is checked off when it is done. What is
//! done is kept in `tour.json` in ZParen's data folder.

use crate::shortcuts;
use crate::workspace::{EvaluateForm, FocusRepl, NewProject, OpenProject, RunTests, ShowDocs};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Project,
    Eval,
    Repl,
    Debug,
    Restart,
    Docs,
    Tests,
}

const STEPS: [(Step, &str); 7] = [
    (Step::Project, "Open or create a project"),
    (Step::Eval, "Evaluate a form"),
    (Step::Repl, "Use the REPL"),
    (Step::Debug, "Meet the debugger"),
    (Step::Restart, "Carry on from an error"),
    (Step::Docs, "Look something up"),
    (Step::Tests, "Run the tests"),
];

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    done: Vec<Step>,
    /// The user closed the list, so it does not open by itself.
    dismissed: bool,
}

impl Saved {
    fn next(&self) -> Option<Step> {
        let mut steps = STEPS.iter().map(|(step, _)| *step);
        steps.find(|step| !self.done.contains(step))
    }
}

#[derive(Default)]
pub struct Tour {
    file: PathBuf,
    saved: Saved,
    open: bool,
}

impl Global for Tour {}

pub fn init(data_dir: &Path, cx: &mut App) {
    let file = data_dir.join("tour.json");
    let text = std::fs::read(&file).unwrap_or_default();
    let saved = serde_json::from_slice(&text).unwrap_or_default();
    let open = false;
    cx.set_global(Tour { file, saved, open });
}

fn save(cx: &mut App, change: impl FnOnce(&mut Tour)) {
    let tour = cx.default_global::<Tour>();
    change(tour);
    let written = serde_json::to_vec(&tour.saved)
        .map_err(std::io::Error::other)
        .and_then(|text| std::fs::write(&tour.file, text));
    if let Err(e) = written {
        eprintln!("zparen: cannot write {}: {e}", tour.file.display());
    }
}

/// Checks a step off.
pub fn mark(step: Step, cx: &mut App) {
    let tour = cx.try_global::<Tour>();
    if tour.is_some_and(|tour| !tour.saved.done.contains(&step)) {
        save(cx, |tour| tour.saved.done.push(step));
    }
}

/// Opens the list with a project, unless the user closed it before.
pub fn offer(cx: &mut App) {
    if cx.try_global::<Tour>().is_some_and(|t| !t.saved.dismissed) {
        open(cx);
    }
}

pub fn open(cx: &mut App) {
    cx.default_global::<Tour>().open = true;
}

fn close(cx: &mut App) {
    save(cx, |tour| {
        tour.open = false;
        tour.saved.dismissed = true;
    });
}

fn how(step: Step, cx: &App) -> String {
    let key = |action: &dyn Action| shortcuts::key_of(action, cx).unwrap_or_default();
    match step {
        Step::Project => format!(
            "{} opens a folder; {} makes a new ASDF project.",
            key(&OpenProject),
            key(&NewProject)
        ),
        Step::Eval => format!(
            "Put the cursor in a form and press {}. The value shows beside it.",
            key(&EvaluateForm)
        ),
        Step::Repl => format!(
            "{} goes to the REPL. Return at the end of a complete form runs it.",
            key(&FocusRepl)
        ),
        Step::Debug => "Run (error \"oops\") in the REPL. Lisp stops and shows its stack.".into(),
        Step::Restart => "Pick a restart, or restart a frame after fixing the code, without \
                          losing state."
            .into(),
        Step::Docs => format!(
            "{} shows a symbol's documentation, with its page in the Common Lisp standard.",
            key(&ShowDocs)
        ),
        Step::Tests => format!(
            "{} runs the project's tests and lists them by result.",
            key(&RunTests)
        ),
    }
}

/// The list, in the corner of the window, while it is open.
pub fn render(cx: &App) -> Option<impl IntoElement + use<>> {
    let tour = cx.try_global::<Tour>().filter(|tour| tour.open)?;
    let (theme, saved) = (cx.theme(), &tour.saved);
    let next = saved.next();
    let steps = STEPS.map(|(step, title)| {
        let (done, now) = (saved.done.contains(&step), next == Some(step));
        let tick = div()
            .flex_none()
            .size_4()
            .mt(px(1.))
            .rounded_full()
            .border_1()
            .border_color(if now { theme.primary } else { theme.border })
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .when(done, |tick| {
                tick.border_color(theme.success)
                    .bg(theme.success)
                    .text_color(theme.success_foreground)
                    .child("✓")
            });
        let title = div()
            .font_medium()
            .when(done, |title| title.line_through())
            .when(!now, |title| title.text_color(theme.muted_foreground))
            .child(title);
        let how = now.then(|| {
            div()
                .text_color(theme.muted_foreground)
                .child(how(step, cx))
        });
        h_flex()
            .items_start()
            .gap_2()
            .child(tick)
            .child(v_flex().flex_1().min_w_0().child(title).children(how))
    });
    let count = STEPS.iter().filter(|(s, _)| saved.done.contains(s)).count();
    let end = next.is_none().then(|| {
        div().text_color(theme.muted_foreground).child(
            "That is the whole loop: edit, evaluate, debug, carry on. Help ▸ Getting Started \
             shows this again.",
        )
    });
    Some(
        v_flex()
            .id("tour")
            .role(Role::Group)
            .aria_label("Getting started")
            .occlude()
            .absolute()
            .right_4()
            .bottom_10()
            .w(px(300.))
            .p_3()
            .gap_2()
            .text_sm()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .shadow_lg()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().font_semibold().child("Getting started"))
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(format!("{count} of {}", STEPS.len())),
                    )
                    .child(
                        Button::new("close-tour")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .accessibility_label("Close the list")
                            .tooltip("Close the list")
                            .on_click(|_, _, cx| close(cx)),
                    ),
            )
            .children(steps)
            .children(end),
    )
}

#[cfg(test)]
mod tests {
    use super::{STEPS, Saved, Step};

    #[test]
    fn the_next_step_is_the_first_that_is_not_done() {
        let mut saved = Saved::default();
        assert_eq!(saved.next(), Some(Step::Project));
        saved.done = vec![Step::Docs, Step::Project];
        assert_eq!(saved.next(), Some(Step::Eval));
        saved.done = STEPS.iter().map(|(step, _)| *step).collect();
        assert_eq!(saved.next(), None);
    }

    #[test]
    fn the_record_reads_as_the_current_app_writes_it() {
        let text = r#"{"done":["project","eval"],"dismissed":true}"#;
        let saved: Saved = serde_json::from_str(text).unwrap();
        assert_eq!(saved.done, [Step::Project, Step::Eval]);
        assert_eq!(serde_json::to_string(&saved).unwrap(), text);
        assert_eq!(
            serde_json::from_str::<Saved>("{}").unwrap(),
            Saved::default()
        );
    }
}
