//! The questions of `Window::prompt`, in the colors of the theme. macOS has dialogs of its own for
//! them. GPUI's stand-in for the other systems is white in every theme, and takes no keys.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, FocusTrapElement as _, Icon, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::*;

/// The question that came last. One can take the place of another in a window.
struct Last(WeakEntity<Question>);

impl Global for Last {}

struct Question {
    level: PromptLevel,
    message: SharedString,
    detail: Option<SharedString>,
    /// Each answer, and the focus of its button. The first one has it when the question opens.
    answers: Vec<(SharedString, FocusHandle)>,
    focus: FocusHandle,
    /// What had the focus before the question.
    before: Option<FocusHandle>,
    _keep_focus: Subscription,
}

pub fn init(cx: &mut App) {
    cx.set_prompt_builder(ask);
}

fn ask(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    answers: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let last = cx.try_global::<Last>().and_then(|last| last.0.upgrade());
    let replaced = last.filter(|last| last.read(cx).focus.contains_focused(window, cx));
    if let Some(before) = replaced.and_then(|last| last.read(cx).before.clone()) {
        // GPUI gives the focus back to what has it now, and the old question goes.
        window.focus(&before, cx);
    }
    let before = window.focused(cx);
    let question = cx.new(|cx| {
        let focus = cx.focus_handle();
        let answer = |answer: &PromptButton| (answer.label().clone(), cx.focus_handle());
        Question {
            level,
            message: message.to_string().into(),
            detail: detail.map(|detail| detail.to_string().into()),
            answers: answers.iter().map(answer).collect(),
            before,
            // The code behind the question can ask for the focus, for example when Lisp is ready.
            _keep_focus: cx.on_focus_out(&focus, window, |this: &mut Question, _, window, cx| {
                // The focus is still here when the user goes to another window.
                if !this.focus.contains_focused(window, cx) {
                    window.focus(&this.answers[0].1, cx)
                }
            }),
            focus,
        }
    });
    cx.set_global(Last(question.downgrade()));
    handle.with_view(question, window, cx)
}

impl Question {
    /// The answers' buttons take Return, Space and Tab.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.answers.len();
        let mut at = self.answers.iter();
        let at = at.position(|(_, focus)| focus.is_focused(window));
        let next = match event.keystroke.key.as_str() {
            // The last answer changes nothing.
            "escape" => {
                cx.emit(PromptResponse(count - 1));
                return cx.stop_propagation();
            }
            // The first answer is at the right.
            "left" => at.map_or(0, |at| (at + 1) % count),
            "right" => at.map_or(0, |at| (at + count - 1) % count),
            _ => return,
        };
        window.focus(&self.answers[next].1, cx);
        cx.stop_propagation();
    }
}

impl Render for Question {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (icon, color) = match self.level {
            PromptLevel::Info => (IconName::Info, theme.info),
            PromptLevel::Warning => (IconName::TriangleAlert, theme.warning),
            PromptLevel::Critical => (IconName::CircleX, theme.danger),
        };
        let answers = self
            .answers
            .iter()
            .enumerate()
            .map(|(ix, (answer, focus))| {
                let button = Button::new(("answer", ix))
                    .label(answer.clone())
                    .small()
                    .track_focus(focus);
                let button = if ix == 0 {
                    button.primary()
                } else {
                    button.outline()
                };
                button.on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(ix))))
            });
        // Release notes can be long. The answers stay in the window.
        let detail = self.detail.clone().map(|detail| {
            div()
                .id("detail")
                .max_h(window.viewport_size().height * 0.5)
                .overflow_y_scroll()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(detail)
        });
        let question = h_flex()
            .id("question")
            .role(Role::AlertDialog)
            .aria_label(self.message.clone())
            .test_support()
            .focus_trap("question", &self.focus)
            // A key still down from what opened the question does not answer it.
            .capture_key_down(|event, _, cx| {
                if event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                }
            })
            .on_key_down(cx.listener(Self::key))
            .w(px(440.))
            .max_w_full()
            .items_start()
            .gap_3()
            .p_4()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .child(Icon::new(icon).text_color(color).mt_0p5())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.message.clone()),
                    )
                    .children(detail)
                    .child(
                        h_flex()
                            .flex_row_reverse()
                            .flex_wrap()
                            .gap_2()
                            .pt_2()
                            .children(answers),
                    ),
            );
        // Nothing behind the question takes the mouse.
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(theme.overlay)
            .font_family(theme.font_family.clone())
            .text_size(theme.font_size)
            .line_height(rems(1.4))
            .child(question)
    }
}

impl EventEmitter<PromptResponse> for Question {}

impl Focusable for Question {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.answers[0].1.clone()
    }
}
