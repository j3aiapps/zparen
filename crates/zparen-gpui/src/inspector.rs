//! The inspector: a Lisp object's parts, each of which opens in its turn.

use crate::core;
use crate::workspace::float_button;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use zparen_core::ops::{InspectorPage, InspectorPart, Op, Reply};

pub enum InspectorEvent {
    /// It has something to show.
    Opened,
    Failed(String),
    Closed,
}

impl EventEmitter<InspectorEvent> for Inspector {}

pub struct Inspector {
    page: Option<InspectorPage>,
    scroll: ScrollHandle,
}

/// The parts as one text, with the range of each that a click acts on.
fn flow(parts: &[InspectorPart]) -> (String, Vec<(std::ops::Range<usize>, Op)>) {
    let mut text = String::new();
    let mut links = Vec::new();
    for part in parts {
        let start = text.len();
        let op = match part {
            InspectorPart::Text { text: t } => {
                text.push_str(t);
                continue;
            }
            InspectorPart::Value { text: t, index } => {
                text.push_str(t);
                Op::InspectPart { index: *index }
            }
            InspectorPart::Action { text: t, index } => {
                text.push_str(t);
                Op::InspectorAction { index: *index }
            }
        };
        if start < text.len() {
            links.push((start..text.len(), op));
        }
    }
    (text, links)
}

impl Inspector {
    pub fn new() -> Self {
        Self {
            page: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        cx.notify();
    }

    /// Shows what `op` answers. An answer with no object, as at the first page's Back, changes nothing.
    pub fn show(&mut self, op: Op, cx: &mut Context<Self>) {
        let stays = matches!(op, Op::InspectorRefresh);
        let reply = core::lisp(op, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| match reply {
                Ok(Reply::Inspector(page)) => {
                    this.page = Some(page);
                    if !stays {
                        this.scroll.set_offset(Point::default());
                    }
                    cx.emit(InspectorEvent::Opened);
                    cx.notify();
                }
                Ok(_) => {}
                Err(message) => cx.emit(InspectorEvent::Failed(message)),
            })
            .ok();
        })
        .detach();
    }

    fn render_page(&self, page: &InspectorPage, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (text, links) = flow(&page.parts);
        let style = |op: &Op| HighlightStyle {
            color: Some(match op {
                Op::InspectorAction { .. } => theme.link,
                _ => theme.primary,
            }),
            underline: matches!(op, Op::InspectorAction { .. }).then(|| UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        };
        let styled = StyledText::new(text)
            .with_highlights(links.iter().map(|(range, op)| (range.clone(), style(op))));
        let (ranges, ops): (Vec<_>, Vec<_>) = links.into_iter().unzip();
        let panel = cx.weak_entity();
        let body = InteractiveText::new("parts", styled).on_click(ranges, move |ix, _, cx| {
            panel
                .update(cx, |this, cx| this.show(ops[ix].clone(), cx))
                .ok();
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size)
            .child(
                div()
                    .id("title")
                    .role(Role::Heading)
                    .aria_label(page.title.clone())
                    .test_support()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(page.title.clone()),
            )
            .child(
                div()
                    .id("page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p_3()
                    .child(body),
            )
    }
}

impl Render for Inspector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let button = |id: &'static str, icon, tooltip: &'static str| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .accessibility_label(tooltip)
                .tooltip(tooltip)
        };
        let to = |op: Op| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.show(op.clone(), cx))
        };
        let bar = h_flex()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(theme.border)
            .child(button("back", IconName::ArrowLeft, "Back").on_click(to(Op::InspectorBack)))
            .child(
                button("forward", IconName::ArrowRight, "Forward")
                    .on_click(to(Op::InspectorForward)),
            )
            .child(
                button("refresh", IconName::RefreshCw, "Refresh")
                    .on_click(to(Op::InspectorRefresh)),
            )
            .child(div().flex_1().px_1().text_sm().child("Inspector"))
            .children(float_button(cx))
            .child(
                button("close", IconName::Close, "Close the inspector")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(InspectorEvent::Closed))),
            );
        let panel = v_flex().size_full().bg(theme.background).child(bar);
        match &self.page {
            Some(page) => panel.child(self.render_page(page, cx)),
            None => panel.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "Click a local in the debugger, or press {} on a symbol to inspect it.",
                        Keystroke::parse(with_mod!("i")).map_or(String::new(), |k| Kbd::format(&k))
                    )),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::flow;
    use zparen_core::ops::{InspectorPart, Op};

    #[test]
    fn links_values_and_actions_in_one_text() {
        let parts = [
            InspectorPart::Text {
                text: "λ: ".into()
            },
            InspectorPart::Value {
                text: "1.0d0".into(),
                index: 3,
            },
            InspectorPart::Text { text: "\n".into() },
            InspectorPart::Action {
                text: "[set value]".into(),
                index: 0,
            },
        ];
        let (text, links) = flow(&parts);
        assert_eq!(text, "λ: 1.0d0\n[set value]");
        assert_eq!(links.len(), 2);
        assert_eq!(&text[links[0].0.clone()], "1.0d0");
        assert!(matches!(links[0].1, Op::InspectPart { index: 3 }));
        assert_eq!(&text[links[1].0.clone()], "[set value]");
        assert!(matches!(links[1].1, Op::InspectorAction { index: 0 }));
    }
}
