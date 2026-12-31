//! The right panel in a window of its own. The panel's views are the same ones that the main
//! window shows, so they keep what they hold. On macOS the window sticks to the main window's
//! right edge and goes with it, until it is dragged away. Dropped near that edge, it sticks again.

use super::right::{Side, Sides};
use super::*;
use crate::native_window::{Frame, GAP, NativeWindow};
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use std::any::TypeId;
use std::time::Duration;

/// How long a moved window rests before it sticks, so that a drag past the edge does not stop.
const SETTLE: Duration = Duration::from_millis(250);
const WIDTH: f32 = 360.;

/// While the main window fills the screen, there is no room for the panel's window.
struct NoRoom(bool);

impl Global for NoRoom {}

fn has_room(cx: &App) -> bool {
    !cx.try_global::<NoRoom>().is_some_and(|no| no.0)
}

/// The button of the panel's views that moves the panel to its own window, or back.
pub fn float_button(cx: &App) -> Option<Button> {
    let (icon, label) = match settings::get(cx).right_window {
        true => (
            Icons::PanelRight,
            "Move the panel back into the main window",
        ),
        false => (Icons::AppWindow, "Move the panel to its own window"),
    };
    let button = Button::new("float").ghost().xsmall().icon(icon);
    has_room(cx).then(|| {
        button
            .accessibility_label(label)
            .tooltip(label)
            .on_click(|_, window, cx| window.dispatch_action(MovePanel.boxed_clone(), cx))
    })
}

#[derive(Default)]
enum Own {
    #[default]
    Closed,
    Opening,
    Open(AnyWindowHandle),
    /// The window did not open, so the panel stays in the main window.
    Failed,
}

pub(super) struct PanelWindow {
    own: Own,
    title: &'static str,
    /// It sticks to the main window.
    attached: bool,
    main: Option<NativeWindow>,
    panel: Option<NativeWindow>,
    /// The main window's frame when the panel was last put beside it.
    main_frame: Option<Frame>,
    /// Where the panel was last left on its own.
    alone: Option<Frame>,
    settling: Task<()>,
}

impl Default for PanelWindow {
    fn default() -> Self {
        Self {
            own: Own::Closed,
            title: "",
            attached: true,
            main: None,
            panel: None,
            main_frame: None,
            alone: None,
            settling: Task::ready(()),
        }
    }
}

/// What the panel's window shows.
struct PanelView {
    workspace: WeakEntity<Workspace>,
    sides: Option<Sides>,
    main: AnyWindowHandle,
    focus: FocusHandle,
    /// The commands of the main window, one of each kind.
    commands: Vec<Box<dyn Action>>,
    _subscriptions: [Subscription; 3],
}

/// The commands of the menus, of the list of shortcuts, and of the keys that work anywhere.
fn commands(cx: &App) -> Vec<Box<dyn Action>> {
    fn collect(menu: Menu, all: &mut Vec<Box<dyn Action>>) {
        for item in menu.items {
            match item {
                MenuItem::Action { action, .. } => all.push(action),
                MenuItem::Submenu(menu) => collect(menu, all),
                _ => {}
            }
        }
    }
    let mut all = Vec::new();
    for menu in menus(cx) {
        collect(menu, &mut all);
    }
    let keys = key_bindings();
    let anywhere = keys.iter().filter(|key| key.predicate().is_none());
    all.extend(anywhere.map(|key| key.action().boxed_clone()));
    all.extend(shortcuts::all().iter().filter_map(|line| line.command()));
    one_of_each(all)
}

fn one_of_each(mut all: Vec<Box<dyn Action>>) -> Vec<Box<dyn Action>> {
    // A listener does not get the values of these. They have listeners of their own.
    let mut seen = vec![
        TypeId::of::<OpenRecent>(),
        TypeId::of::<RunPlugin>(),
        TypeId::of::<Structure>(),
    ];
    all.retain(|action| {
        let kind = action.as_any().type_id();
        let new = !seen.contains(&kind);
        seen.push(kind);
        new
    });
    all
}

/// Runs a command in the main window.
fn pass_on(main: AnyWindowHandle, action: Box<dyn Action>, cx: &mut App) {
    cx.defer(move |cx| {
        main.update(cx, |_, window, cx| window.dispatch_action(action, cx))
            .ok();
    });
}

impl PanelView {
    fn new(
        workspace: &Entity<Workspace>,
        main: AnyWindowHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = workspace.downgrade();
        // The commands need a focus in this window to be found.
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        window.on_window_should_close(cx, {
            let this = this.clone();
            move |_, cx| {
                // The panel closes, and `place_panel` then closes its window.
                this.update(cx, |this, cx| {
                    this.right.shown = None;
                    cx.notify();
                })
                .is_err()
            }
        });
        Self {
            _subscriptions: [
                cx.observe(workspace, |this, workspace, cx| {
                    this.sides = workspace.update(cx, |workspace, cx| workspace.sides(cx));
                    cx.notify();
                }),
                cx.observe_window_bounds(window, |this, _, cx| {
                    // The main window may be the one that moves this one, in an update.
                    let workspace = this.workspace.clone();
                    cx.defer(move |cx| {
                        workspace.update(cx, |this, cx| this.panel_moved(cx)).ok();
                    });
                }),
                cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)),
            ],
            sides: workspace.update(cx, |workspace, cx| workspace.sides(cx)),
            workspace: this,
            main,
            focus,
            commands: commands(cx),
        }
    }
}

impl Render for PanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = self.main;
        let mut root = v_flex()
            .size_full()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new().children(self.sides.as_ref().map(|sides| sides.shown.name())))
            .on_action(move |a: &OpenRecent, _, cx| pass_on(main, a.boxed_clone(), cx))
            .on_action(move |a: &RunPlugin, _, cx| pass_on(main, a.boxed_clone(), cx))
            .on_action(move |a: &Structure, _, cx| pass_on(main, a.boxed_clone(), cx));
        for command in &self.commands {
            root.interactivity()
                .on_boxed_action(&**command, move |a, _, cx| {
                    pass_on(main, a.boxed_clone(), cx)
                });
        }
        let view = self.sides.as_ref().map(|sides| sides.render(cx));
        root.child(div().flex_1().min_h_0().children(view))
    }
}

fn fills_screen(window: &Window) -> bool {
    window.is_fullscreen() || window.is_simple_fullscreen() || window.is_maximized()
}

impl Workspace {
    /// Whether the panel shows in its own window.
    fn floats(&self, cx: &App) -> bool {
        settings::get(cx).right_window
            && has_room(cx)
            && !matches!(self.panel_window.own, Own::Failed)
    }

    pub(super) fn docks(&self, cx: &App) -> bool {
        !self.floats(cx)
    }

    /// The command that moves the panel, while there is a panel to move.
    pub(super) fn move_panel_label(&self, cx: &App) -> Option<&'static str> {
        (self.right.shown.is_some() && has_room(cx)).then(|| match settings::get(cx).right_window {
            true => "Move the Panel Back into the Main Window",
            false => "Move the Panel to Its Own Window",
        })
    }

    pub(super) fn move_panel(&mut self, _: &MovePanel, _: &mut Window, cx: &mut Context<Self>) {
        if self.right.shown.is_none() || !has_room(cx) {
            return cx.propagate();
        }
        if matches!(self.panel_window.own, Own::Failed) {
            self.panel_window.own = Own::Closed;
        }
        settings::update(cx, |s| s.right_window = !s.right_window);
        cx.notify();
    }

    /// The main window moved, or its size changed.
    pub(super) fn main_moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        let no_room = fills_screen(window);
        if has_room(cx) == no_room {
            cx.set_global(NoRoom(no_room));
            cx.notify();
        }
        if self.panel_window.attached && !no_room {
            self.put_beside(cx);
        }
    }

    /// The title that the panel's window must have, if there must be one.
    fn wanted_title(&self, cx: &App) -> Option<&'static str> {
        let floats = self.project.is_some() && self.floats(cx);
        self.right.shown.filter(|_| floats).map(Side::name)
    }

    /// Opens, renames or closes the panel's window, as the panel's state asks. It is called after
    /// every change, also while the main window is covered and does not draw.
    pub(super) fn place_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (&self.panel_window.own, self.wanted_title(cx)) {
            (Own::Open(_), None) => self.close_panel_window(window, cx),
            (Own::Open(panel), Some(title)) if title != self.panel_window.title => {
                let panel = *panel;
                self.panel_window.title = title;
                panel
                    .update(cx, |_, window, _| window.set_window_title(title))
                    .ok();
            }
            (Own::Closed, Some(title)) => self.open_panel_window(title, window, cx),
            _ => {}
        }
    }

    fn close_panel_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = std::mem::take(&mut self.panel_window.own);
        self.panel_window.panel = None;
        if let Own::Open(panel) = own {
            let close = |_: AnyView, window: &mut Window, _: &mut App| window.remove_window();
            panel.update(cx, close).ok();
        }
        self.settle_views(window, cx);
        cx.notify();
    }

    /// Text fields belong to a window, so the views make theirs again when they move to another.
    fn settle_views(&self, window: &mut Window, cx: &mut App) {
        self.chat.update(cx, |chat, cx| chat.settle(window, cx));
        self.docs.update(cx, |docs, cx| docs.settle(window, cx));
    }

    fn open_panel_window(
        &mut self,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel_window.own = Own::Opening;
        self.panel_window.title = title;
        self.panel_window.main = NativeWindow::of(window);
        let (this, main) = (cx.entity(), window.window_handle());
        let mut bounds = window.bounds();
        bounds.origin.x += bounds.size.width + px(GAP as f32);
        bounds.size.width = px(WIDTH);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: window.display(cx).map(|display| display.id()),
            window_min_size: Some(size(px(280.), px(200.))),
            ..TitleBar::window_options()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title(title);
            this.update(cx, |this, cx| {
                this.settle_views(window, cx);
                this.panel_window.panel = NativeWindow::of(window);
            });
            cx.new(|cx| PanelView::new(&this, main, window, cx))
        });
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                match opened {
                    Ok((panel, _)) => {
                        this.panel_window.own = Own::Open(panel);
                        this.first_place(cx);
                    }
                    Err(e) => {
                        this.panel_window.own = Own::Failed;
                        this.message = format!("The panel's window did not open: {e}").into();
                    }
                }
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    /// Puts the new window beside the main one, or where it was left on its own.
    fn first_place(&mut self, cx: &mut Context<Self>) {
        let own = &self.panel_window;
        match (own.alone, &own.panel) {
            (Some(frame), Some(panel)) if !own.attached => {
                let panel = panel.clone();
                cx.spawn(async move |_, _| panel.set_frame(frame)).detach();
            }
            _ => self.attach_panel(cx),
        }
    }

    fn attach_panel(&mut self, cx: &mut Context<Self>) {
        self.panel_window.attached = true;
        self.put_beside(cx);
        let own = &self.panel_window;
        if let (Some(main), Some(panel)) = (own.main.clone(), own.panel.clone()) {
            cx.spawn(async move |_, _| main.attach(&panel)).detach();
        }
    }

    fn put_beside(&mut self, cx: &mut Context<Self>) {
        let own = &mut self.panel_window;
        let (Some(main), Some(panel)) = (&own.main, own.panel.clone()) else {
            return;
        };
        let (main, now) = (main.frame(), panel.frame());
        own.main_frame = Some(main);
        let frame = main.beside(now.width);
        if frame != now {
            cx.spawn(async move |_, _| panel.set_frame(frame)).detach();
        }
    }

    /// The panel's window moved, or its size changed.
    fn panel_moved(&mut self, cx: &mut Context<Self>) {
        let own = &mut self.panel_window;
        let (Some(main), Some(panel)) = (own.main.clone(), own.panel.clone()) else {
            return;
        };
        let (main_frame, frame) = (main.frame(), panel.frame());
        if own.attached {
            if main_frame.has_beside(frame) {
                own.main_frame = Some(main_frame);
                return;
            }
            // The main window changed, and the panel follows.
            if own.main_frame != Some(main_frame) {
                return self.put_beside(cx);
            }
            // The main window did not change, so the user dragged the panel away.
            own.attached = false;
            cx.spawn(async move |_, _| main.detach(&panel)).detach();
        }
        own.alone = Some(frame);
        own.settling = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |this, cx| {
                let own = &this.panel_window;
                let (Some(main), Some(panel)) = (&own.main, &own.panel) else {
                    return;
                };
                if has_room(cx) && main.frame().has_near(panel.frame()) {
                    this.attach_panel(cx);
                }
            })
            .ok();
        });
    }

    /// Goes to the box where the user asks the assistant, in the window that has it.
    pub(super) fn focus_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.chat.clone();
        if self.docks(cx) {
            return chat.update(cx, |chat, cx| chat.focus(window, cx));
        }
        // The window may open only now, after the main one drew.
        cx.spawn(async move |this, cx| {
            for _ in 0..40 {
                let open = this.read_with(cx, |this, _| match this.panel_window.own {
                    Own::Open(panel) => Some(panel),
                    _ => None,
                });
                if let Some(panel) = open.ok().flatten() {
                    panel
                        .update(cx, |_, window, cx| {
                            window.activate_window();
                            chat.update(cx, |chat, cx| chat.focus(window, cx));
                        })
                        .ok();
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::one_of_each;
    use crate::workspace::{CommandPalette, OpenRecent, Save};
    use gpui_kit::Action;

    #[test]
    fn each_command_is_passed_on_once() {
        let recent = OpenRecent("/p".into());
        let all: Vec<Box<dyn Action>> = vec![
            Box::new(Save),
            Box::new(recent),
            Box::new(CommandPalette),
            Box::new(Save),
        ];
        let kept: Vec<_> = one_of_each(all).iter().map(|a| a.name()).collect();
        assert_eq!(kept, [Save.name(), CommandPalette.name()]);
    }
}
