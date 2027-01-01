//! The title bar: the project, its Lisp and startup image, and the buttons for the panels.

use super::right::Side;
use super::*;
use crate::app_menu;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::tooltip::Tooltip;

/// The File and Help menus, where the system has no menu bar.
fn render_menus(cx: &App) -> Option<impl IntoElement> {
    app_menu::bar(cx).map(|bar| div().flex_none().w(px(96.)).child(bar))
}

impl Workspace {
    /// The running Lisp's name, as in "Lisp running".
    fn runtime(&self, cx: &App) -> &'static str {
        match self.repl.read(cx).dialect() {
            Dialect::CommonLisp => "Lisp",
            Dialect::Scheme => "Chez",
            Dialect::Racket => "Racket",
        }
    }

    /// Says whether Lisp runs, and starts it again on a click.
    fn render_lisp_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let runtime = self.runtime(cx);
        let restart = format!("Restart {runtime}");
        let (color, label, about) = match &self.session {
            SessionState::Ready { image: true, .. } => (
                theme.success,
                format!("{runtime} running · startup image"),
                restart,
            ),
            SessionState::Ready { .. } => (theme.success, format!("{runtime} running"), restart),
            SessionState::Starting => (theme.warning, format!("{runtime} starting…"), restart),
            SessionState::Failed { message } => (
                theme.danger,
                format!("{runtime} failed to start"),
                message.clone(),
            ),
            SessionState::Exited { message } => {
                (theme.danger, format!("{runtime} stopped"), message.clone())
            }
            SessionState::Stopped => (
                theme.muted_foreground,
                format!("{runtime} stopped"),
                restart,
            ),
        };
        Button::new("lisp-state")
            .ghost()
            .xsmall()
            .child(
                h_flex()
                    .gap_1p5()
                    .child(div().size_1p5().rounded_full().bg(color))
                    .child(label),
            )
            .tooltip(about)
            .on_click(cx.listener(|this, _, window, cx| this.restart(&RestartLisp, window, cx)))
    }

    /// The main REPL's prompt. In Common Lisp a click changes its package.
    fn render_package(&self, cx: &App) -> AnyElement {
        let name = self.repl.read(cx).prompt_name();
        if !self.debugs(cx) {
            return div()
                .id("prompt")
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(name)
                .tooltip(|window, cx| Tooltip::new("The REPL's prompt").build(window, cx))
                .into_any_element();
        }
        Button::new("package")
            .ghost()
            .xsmall()
            .label(name)
            .dropdown_caret(true)
            .tooltip("The REPL's package")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ChoosePackage), cx))
            .into_any_element()
    }

    pub(super) fn render_title_bar(&self, cx: &mut Context<Self>) -> TitleBar {
        if self.project.is_none() {
            let row = h_flex().gap_1().children(render_menus(cx));
            return TitleBar::new().child(row.child(self.render_project_menu()));
        }
        let button = |id, icon, tip: &str, action: &dyn Action, cx: &App| {
            let keys = shortcuts::key_of(action, cx);
            let action = action.boxed_clone();
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(Icon::new(icon))
                .tooltip(keys.map_or(tip.to_string(), |keys| format!("{tip} ({keys})")))
                .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        };
        let sidebar = match settings::get(cx).sidebar_hidden {
            true => "Show sidebar",
            false => "Hide sidebar",
        };
        let image = self
            .systems
            .update(cx, |systems, cx| systems.render_image_button(cx));
        let common_lisp = self.repl.read(cx).dialect() == Dialect::CommonLisp;
        TitleBar::new()
            .child(
                h_flex()
                    .gap_1()
                    .children(render_menus(cx))
                    .child(button(
                        "sidebar",
                        Icons::PanelLeft,
                        sidebar,
                        &ToggleSidebar,
                        cx,
                    ))
                    .child(self.render_project_menu())
                    .child(self.render_lisp_button(cx))
                    .children(self.profiles.read(cx).render_button())
                    .children(image),
            )
            .child(
                h_flex()
                    .gap_1()
                    .pr_2()
                    .font_normal()
                    .children(self.ready().then(|| self.render_package(cx)))
                    .child(button(
                        "palette",
                        Icons::Search,
                        "Command palette",
                        &CommandPalette,
                        cx,
                    ))
                    .child(
                        button("docs", Icons::BookOpen, "Documentation", &ToggleDocs, cx)
                            .selected(self.right.shown == Some(Side::Docs)),
                    )
                    .child(
                        button(
                            "assistant",
                            Icons::Sparkles,
                            "AI assistant",
                            &ToggleAssistant,
                            cx,
                        )
                        .selected(self.right.shown == Some(Side::Assistant)),
                    )
                    .when(common_lisp, |row| {
                        let inspector =
                            button("inspector", Icons::Eye, "Inspector", &ToggleInspector, cx);
                        row.child(inspector.selected(self.right.shown == Some(Side::Inspector)))
                    }),
            )
    }
}
