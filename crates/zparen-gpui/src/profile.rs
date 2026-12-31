//! Runs code under SBCL's statistical profiler, and the Profile panel, which shows where the
//! time went.

use crate::core;
use crate::semantic;
use crate::shortcuts;
use crate::tools::{self, ToolEvent, quiet};
use crate::workspace::ProfileForm;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::Button;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zparen_core::ops::{Op, Profile, ProfileCall, ProfileRow, Reply};

/// Fewer samples than this give rough shares.
const STEADY: i64 = 50;
/// The most callers and callees that show.
const MOST: usize = 12;
/// The most characters of the profiled form that show.
const LABEL: usize = 60;

#[derive(Clone, Copy, PartialEq)]
enum Running {
    Form,
    /// Every thread, until the user stops it.
    All,
}

pub struct Profiler {
    /// The form that ran, if one did, and where its time went.
    report: Option<(Option<String>, Profile)>,
    running: Option<Running>,
    /// The function whose callers and callees show.
    selected: Option<String>,
    scroll: UniformListScrollHandle,
    /// The run whose answer counts.
    turn: u64,
}

impl EventEmitter<ToolEvent> for Profiler {}

fn share(part: i64, of: i64) -> f32 {
    if of > 0 { part as f32 / of as f32 } else { 0. }
}

fn percent(part: i64, of: i64) -> String {
    format!("{:.1}%", 100. * share(part, of))
}

fn label(form: &str) -> String {
    let line = form.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LABEL {
        return line;
    }
    line.chars().take(LABEL - 1).chain(['…']).collect()
}

impl Profiler {
    pub fn new() -> Self {
        Self {
            report: None,
            running: None,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            turn: 0,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn profiles_all(&self) -> bool {
        self.running == Some(Running::All)
    }

    pub fn can_clear(&self) -> bool {
        self.report.is_some() && self.running.is_none()
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.take(None, cx);
    }

    /// A new Lisp profiles nothing.
    pub fn lisp_ended(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        self.running = None;
        cx.notify();
    }

    fn take(&mut self, report: Option<(Option<String>, Profile)>, cx: &mut Context<Self>) {
        self.report = report;
        self.selected = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub fn run(&mut self, form: String, package: String, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        self.running = Some(Running::Form);
        cx.emit(ToolEvent::Show);
        let label = Some(label(&form));
        self.ask(
            Op::ProfileForm { form, package },
            cx,
            move |this, reply, cx| {
                this.running = None;
                this.report_or_fail(label, reply, cx);
                semantic::code_changed(cx);
            },
        );
    }

    /// Starts to profile every thread, or stops and reports.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        match self.running {
            Some(Running::Form) => {}
            Some(Running::All) => self.ask(Op::ProfileStop, cx, |this, reply, cx| {
                this.running = None;
                this.report_or_fail(None, reply, cx);
            }),
            None => self.ask(Op::ProfileStart, cx, |this, reply, cx| match reply {
                Ok(_) => {
                    this.running = Some(Running::All);
                    cx.emit(ToolEvent::Show);
                }
                Err(message) => cx.emit(ToolEvent::Failed(message)),
            }),
        }
    }

    fn report_or_fail(
        &mut self,
        label: Option<String>,
        reply: Result<Reply, String>,
        cx: &mut Context<Self>,
    ) {
        match reply {
            Ok(Reply::Profile(profile)) => self.take(Some((label, profile)), cx),
            Ok(_) => {}
            Err(message) => cx.emit(ToolEvent::Failed(message)),
        }
    }

    fn ask(
        &mut self,
        op: Op,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Reply, String>, &mut Context<Self>) + 'static,
    ) {
        self.turn += 1;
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
        cx.notify();
    }

    fn rows(&self) -> &[ProfileRow] {
        let report = self.report.as_ref();
        report.map_or(&[], |(_, profile)| &profile.rows)
    }

    fn select(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(ix) = self.rows().iter().position(|row| row.name == name) {
            self.selected = Some(name.into());
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn render_row(&self, ix: usize, samples: i64, cx: &Context<Self>) -> AnyElement {
        let Some(row) = self.rows().get(ix) else {
            return Empty.into_any_element();
        };
        let theme = cx.theme();
        let name = row.name.clone();
        let selected = self.selected.as_ref() == Some(&name);
        h_flex()
            .id(ix)
            .role(Role::Button)
            .aria_label(name.clone())
            .test_support()
            .w_full()
            .h_6()
            .px_3()
            .gap_3()
            .font_family(theme.mono_font_family.clone())
            .text_xs()
            .cursor_pointer()
            .when(selected, |r| r.bg(theme.list_active))
            .when(!selected, |r| r.hover(|s| s.bg(theme.list_hover)))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(90.))
                    .text_right()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .rounded_sm()
                            .bg(theme.primary.opacity(0.25))
                            .w(relative(share(row.total, samples).min(1.))),
                    )
                    .child(percent(row.total, samples)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(60.))
                    .text_right()
                    .child(percent(row.own, samples)),
            )
            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.select(&name, cx);
                if event.click_count() == 2 {
                    cx.emit(ToolEvent::GoTo(name.clone()));
                }
            }))
            .into_any_element()
    }

    fn render_detail(
        &self,
        row: &ProfileRow,
        samples: i64,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let calls = |title: &'static str, none: &'static str, calls: &[ProfileCall]| {
            let rows = calls.iter().take(MOST).enumerate().map(|(ix, call)| {
                let name = call.name.clone();
                h_flex()
                    .id((title, ix))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .test_support()
                    .gap_2()
                    .px_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .child(
                        quiet(percent(call.samples, samples), cx)
                            .flex_none()
                            .w(px(48.)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(&name, cx)))
            });
            v_flex()
                .child(quiet(title, cx).pb_1().text_xs().font_semibold())
                .children(rows)
                .children(calls.is_empty().then(|| quiet(none, cx).text_xs()))
        };
        let name = row.name.clone();
        v_flex()
            .id("detail")
            .flex_none()
            .w(px(300.))
            .h_full()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .border_l_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(theme.mono_font_family.clone())
                            .child(name.clone()),
                    )
                    .child(
                        Button::new("source")
                            .outline()
                            .xsmall()
                            .label("Go to source")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ToolEvent::GoTo(name.clone()))
                            })),
                    ),
            )
            .child(calls("Called from", "Only the profiled form", &row.callers))
            .child(calls("Calls", "Nothing sampled", &row.callees))
    }

    fn render_summary(&self, cx: &App) -> Div {
        match (self.running, &self.report) {
            (Some(Running::Form), _) => quiet("Profiling…", cx),
            (Some(Running::All), _) => div()
                .text_color(cx.theme().warning)
                .child("Sampling every thread"),
            (None, None) => quiet("No profile yet", cx),
            (None, Some((label, profile))) => {
                let many = if profile.samples == 1 { "" } else { "s" };
                let time = profile.seconds.map(|s| format!(" in {s:.2} s"));
                let count = format!(
                    "{} sample{many}{}",
                    profile.samples,
                    time.unwrap_or_default()
                );
                let code = cx.theme().mono_font_family.clone();
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .children(label.clone().map(|l| div().font_family(code).child(l)))
                    .child(quiet(count, cx))
                    .children(
                        profile.value.as_ref().map(|value| {
                            quiet(format!("⇒ {value}"), cx).max_w(px(300.)).truncate()
                        }),
                    )
            }
        }
    }
}

impl Render for Profiler {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.profiles_all();
        let toggle = Button::new("profile-all")
            .outline()
            .xsmall()
            .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)));
        let toggle = if all {
            toggle.label("Stop and report")
        } else {
            toggle
                .icon(Icon::new(Icons::Play))
                .label("Start profiling")
                .tooltip("Sample every thread until you stop, for servers and background work")
                .disabled(self.running.is_some())
        };
        let bar = tools::bar(cx)
            .child(self.render_summary(cx))
            .child(div().flex_1())
            .child(toggle);
        let panel = tools::panel(cx).child(bar);
        let Some((_, profile)) = self.report.as_ref().filter(|(_, p)| !p.rows.is_empty()) else {
            let text = if self.report.is_some() {
                "The profiler took no samples in your code. Profile something that runs longer, \
                 such as a loop around the call."
                    .into()
            } else {
                let key = shortcuts::key_of(&ProfileForm, cx).unwrap_or_default();
                format!(
                    "Profile a form with {key} (,p in Vim): it runs under SBCL's statistical \
                     profiler, and the functions it spent its time in are listed here."
                )
            };
            return panel.child(tools::empty(text, cx));
        };
        let samples = profile.samples;
        let selected = self.selected.as_ref();
        let detail = profile.rows.iter().find(|row| Some(&row.name) == selected);
        let detail = detail.map(|row| self.render_detail(row, samples, cx));
        let rough = (samples < STEADY).then(|| {
            let text = format!(
                "Only {samples} samples, so these shares are rough. A longer run gives steadier \
                 numbers."
            );
            quiet(text, cx).flex_none().px_3().py_1().text_xs()
        });
        let head = |name, width: f32| quiet(name, cx).flex_none().w(px(width)).text_right();
        let this = cx.entity();
        let rows = uniform_list("profile", profile.rows.len(), move |range, _, cx| {
            this.update(cx, |this, cx| {
                let row = |ix| this.render_row(ix, samples, cx);
                range.map(row).collect::<Vec<_>>()
            })
        });
        let table = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .children(rough)
            .child(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .gap_3()
                    .text_xs()
                    .font_semibold()
                    .child(head("Total", 90.))
                    .child(head("Self", 60.))
                    .child(quiet("Function", cx)),
            )
            .child(rows.track_scroll(&self.scroll).flex_1().min_h_0());
        panel.child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .child(table)
                .children(detail),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{LABEL, label, percent};

    #[test]
    fn shares_are_of_all_samples() {
        assert_eq!(percent(1, 3), "33.3%");
        assert_eq!(percent(5, 0), "0.0%");
    }

    #[test]
    fn a_long_form_is_cut_to_one_line() {
        assert_eq!(label("(f\n   x)"), "(f x)");
        let long = label(&"λ ".repeat(100));
        assert_eq!(long.chars().count(), LABEL);
        assert!(long.ends_with('…'));
    }
}
