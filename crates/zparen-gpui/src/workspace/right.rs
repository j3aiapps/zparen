//! The column at the right. It shows one view at a time: the inspector, the documentation, a
//! course or the assistant. Each view that was opened stays behind a tab, as it was.

use super::*;
use crate::docs::DocsEvent;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use std::time::Duration;

/// How long the cursor rests on a name before the documentation follows it.
const REST: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Side {
    Inspector,
    Docs,
    Learn,
    Assistant,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::Inspector => "Inspector",
            Side::Docs => "Docs",
            Side::Learn => "Learn",
            Side::Assistant => "Assistant",
        }
    }
}

#[derive(Default)]
pub(super) struct Right {
    pub shown: Option<Side>,
    opened: Vec<Side>,
    following: Option<Task<()>>,
}

impl Right {
    pub fn show(&mut self, side: Side) {
        self.shown = Some(side);
        if !self.opened.contains(&side) {
            self.opened.push(side);
        }
    }

    pub fn toggle(&mut self, side: Side) {
        if self.shown == Some(side) {
            self.shown = None;
        } else {
            self.show(side);
        }
    }

    /// Drops a view that the project has no use for.
    pub fn forget(&mut self, side: Side) {
        self.opened.retain(|s| *s != side);
        self.shown.take_if(|s| *s == side);
    }

    /// The view `step` tabs away, or None when there is no other.
    fn beside(&self, step: isize) -> Option<Side> {
        let count = self.opened.len();
        let at = self.opened.iter().position(|s| Some(*s) == self.shown)?;
        let next = (at as isize + step).rem_euclid(count as isize) as usize;
        (count > 1).then(|| self.opened[next])
    }
}

/// A name that the documentation can be about: not a keyword or a number.
fn documents(name: &str) -> bool {
    let unsigned = name.strip_prefix(['-', '+']).unwrap_or(name);
    !name.starts_with(':') && !unsigned.starts_with(|c: char| c.is_ascii_digit())
}

impl Workspace {
    pub(super) fn docs_event(
        &mut self,
        event: &DocsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DocsEvent::Closed => self.right.shown = None,
            DocsEvent::Definition(name, package) => {
                self.seek(name.clone(), package.clone(), None, window, cx)
            }
            DocsEvent::Picked(name) => {
                let package = self.repl.read(cx).package();
                self.show_docs(name.clone(), package, cx);
            }
        }
        cx.notify();
    }

    /// Shows a name in the documentation panel.
    pub(super) fn show_docs(&mut self, name: String, package: String, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Docs, cx);
        self.right.show(Side::Docs);
        self.docs
            .update(cx, |docs, cx| docs.show(name, package, cx));
        cx.notify();
    }

    pub(super) fn show_name_docs(&mut self, _: &ShowDocs, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if let Some((name, package)) = self.name_at(tab.editor.read(cx).cursor(), cx) {
            self.show_docs(name, package, cx);
        }
    }

    pub(super) fn toggle_docs(&mut self, _: &ToggleDocs, _: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_some() || self.right.shown == Some(Side::Docs) {
            self.right.toggle(Side::Docs);
            cx.notify();
        }
    }

    /// Shows the name that the cursor rests on, while the panel is open and follows.
    pub(super) fn follow_docs(&mut self, cx: &mut Context<Self>) {
        if self.right.shown != Some(Side::Docs) || !self.docs.read(cx).follow {
            return;
        }
        self.right.following = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            this.update(cx, |this, cx| {
                let Some(tab) = this.tabs.get(this.active) else {
                    return;
                };
                let name = this.name_at(tab.editor.read(cx).cursor(), cx);
                if let Some((name, package)) = name.filter(|(name, _)| documents(name)) {
                    this.docs
                        .update(cx, |docs, cx| docs.show(name, package, cx));
                }
            })
            .ok();
        }));
    }

    pub(super) fn next_side(&mut self, _: &NextSide, _: &mut Window, cx: &mut Context<Self>) {
        self.go_beside(1, cx);
    }

    pub(super) fn previous_side(
        &mut self,
        _: &PreviousSide,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_beside(-1, cx);
    }

    fn go_beside(&mut self, step: isize, cx: &mut Context<Self>) {
        match self.right.beside(step) {
            Some(side) => {
                self.right.shown = Some(side);
                cx.notify();
            }
            None => cx.propagate(),
        }
    }

    /// What the column shows now.
    pub(super) fn sides(&self, cx: &Context<Self>) -> Option<Sides> {
        let shown = self.right.shown?;
        Some(Sides {
            shown,
            opened: self.right.opened.clone(),
            view: match shown {
                Side::Inspector => self.inspector.clone().into(),
                Side::Docs => self.docs.clone().into(),
                Side::Learn => self.learn.clone().into(),
                Side::Assistant => self.chat.clone().into(),
            },
            workspace: cx.weak_entity(),
        })
    }
}

/// The shown view and the tabs of the others. The panel's own window draws from this, because
/// it must not read the workspace: GPUI would then run the workspace's work in that window.
pub(super) struct Sides {
    pub shown: Side,
    opened: Vec<Side>,
    view: AnyView,
    workspace: WeakEntity<Workspace>,
}

impl Sides {
    pub fn render(&self, cx: &App) -> Div {
        let tabs = (self.opened.len() > 1).then(|| {
            let tabs = self.opened.iter().map(|side| {
                let (side, workspace) = (*side, self.workspace.clone());
                let tab = Button::new(side.name()).label(side.name()).xsmall();
                let tab = if side == self.shown {
                    tab.outline()
                } else {
                    tab.ghost()
                };
                tab.on_click(move |_, _, cx| {
                    let show = |this: &mut Workspace, cx: &mut Context<Workspace>| {
                        this.right.shown = Some(side);
                        cx.notify();
                    };
                    workspace.update(cx, show).ok();
                })
            });
            h_flex()
                .flex_none()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(cx.theme().border)
                .children(tabs)
        });
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .children(tabs)
            .child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::{Right, Side, documents};

    #[test]
    fn views_stay_behind_their_tabs() {
        let mut right = Right::default();
        assert_eq!(right.beside(1), None);
        right.toggle(Side::Docs);
        assert_eq!(right.beside(1), None);
        right.show(Side::Inspector);
        assert_eq!(right.beside(1), Some(Side::Docs));
        assert_eq!(right.beside(-1), Some(Side::Docs));
        right.toggle(Side::Inspector);
        assert_eq!((right.shown, right.beside(1)), (None, None));
        assert_eq!(right.opened, [Side::Docs, Side::Inspector]);
        right.show(Side::Docs);
        right.forget(Side::Inspector);
        assert_eq!((right.shown, right.beside(1)), (Some(Side::Docs), None));
        right.forget(Side::Docs);
        assert_eq!((right.shown, right.beside(1)), (None, None));
    }

    #[test]
    fn keywords_and_numbers_have_no_documentation() {
        let names = ["car", "+", "-", "1+", "-x", ":key", "12", "-3", "+.5"];
        let kept: Vec<_> = names.into_iter().filter(|n| documents(n)).collect();
        assert_eq!(kept, ["car", "+", "-", "-x", "+.5"]);
    }
}
