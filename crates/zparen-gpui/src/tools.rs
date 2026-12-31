//! What the panels for tests, traces and profiles share.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use zparen_core::ops::Op;

/// What a panel asks of the window.
pub enum ToolEvent {
    /// Bring the panel to the front.
    Show,
    /// Go to the definition of a function, by its full name.
    GoTo(String),
    /// Go to the form that defines a test.
    GoToTest(String),
    Inspect(Op),
    /// The tests loaded and ran code.
    Ran,
    Failed(String),
}

/// Gives a list its new count of rows, and keeps the place it is scrolled to.
pub fn relist(list: &ListState, count: usize) {
    let mut top = list.logical_scroll_top();
    list.reset(count);
    if top.item_ix < count {
        list.scroll_to(top);
    } else if count > 0 {
        top = ListOffset {
            item_ix: count - 1,
            offset_in_item: px(0.),
        };
        list.scroll_to(top);
    }
}

pub fn panel(cx: &App) -> Div {
    v_flex().size_full().bg(cx.theme().background).text_sm()
}

/// The row of facts and buttons over a panel.
pub fn bar(cx: &App) -> Div {
    h_flex()
        .flex_none()
        .flex_wrap()
        .gap_2()
        .px_3()
        .py_1p5()
        .border_b_1()
        .border_color(cx.theme().border)
}

pub fn quiet(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// What shows in a panel with no rows.
pub fn empty(text: impl Into<SharedString>, cx: &App) -> Div {
    quiet(text, cx).p_3()
}

/// The arrow that opens and closes a row, or its space when the row holds nothing.
pub fn disclosure(
    id: impl Into<ElementId>,
    open: Option<bool>,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let slot = div().flex_none().w_5();
    let Some(open) = open else { return slot };
    let (icon, about) = match open {
        true => (IconName::ChevronDown, "Collapse"),
        false => (IconName::ChevronRight, "Expand"),
    };
    slot.child(
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(icon)
            .accessibility_label(about)
            .on_click(toggle),
    )
}
