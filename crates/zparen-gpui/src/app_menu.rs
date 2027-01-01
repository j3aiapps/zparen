//! What the menu bar has besides the workspace's own commands: the items each Mac app has, and
//! the commands that a window without the workspace, such as Settings, hands to the main window.

use crate::native_window;
use crate::workspace::{CheckForUpdates, CloseTab, MainWindow, OpenSettings, Quit, menus};
use gpui_kit::component::GlobalState;
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::*;

actions!(
    zparen_app,
    [
        ShowAbout,
        HideApp,
        HideOthers,
        ShowAll,
        Minimize,
        Zoom,
        ToggleFullScreen
    ]
);

fn item(name: &'static str, action: impl Action) -> MenuItem {
    MenuItem::action(name, action)
}

/// The menus of the title bar, where the system shows none.
struct Bar(Entity<AppMenuBar>);

impl Global for Bar {}

/// Only a Mac has a menu bar of its own. A test asks for the other one there too.
fn in_window() -> bool {
    let asked = || cfg!(feature = "driver") && std::env::var_os("ZPAREN_MENU_BAR").is_some();
    !cfg!(target_os = "macos") || asked()
}

pub fn bar(cx: &App) -> Option<Entity<AppMenuBar>> {
    cx.try_global().map(|Bar(bar)| bar.clone())
}

/// File and Help. The other commands are in the palette.
fn short(cx: &App) -> Vec<Menu> {
    let mut all = menus(cx);
    all.retain(|menu| matches!(menu.name.as_ref(), "File" | "Help"));
    let [file, help] = all.as_mut_slice() else {
        return all;
    };
    // Up to Close Project. A tab and its keys save and close a file.
    file.items.truncate(4);
    file.items.extend([
        MenuItem::separator(),
        item("Settings…", OpenSettings),
        MenuItem::separator(),
        item("Quit", Quit),
    ]);
    let report = help.items.len() - 1;
    let updates = [
        item("Check for Updates…", CheckForUpdates),
        MenuItem::separator(),
    ];
    help.items.splice(report..report, updates);
    all
}

/// The workspace's menus with the system's items added.
fn all(cx: &App) -> Vec<Menu> {
    let mut all = menus(cx);
    for menu in &mut all {
        match menu.name.as_ref() {
            "ZParen" => {
                menu.items.insert(0, item("About ZParen", ShowAbout));
                let quit = menu.items.len() - 1;
                let hide = [
                    MenuItem::os_submenu("Services", SystemMenuType::Services),
                    MenuItem::separator(),
                    item("Hide ZParen", HideApp),
                    item("Hide Others", HideOthers),
                    item("Show All", ShowAll),
                    MenuItem::separator(),
                ];
                menu.items.splice(quit..quit, hide);
            }
            "Edit" => {
                let edit = [
                    MenuItem::os_action("Undo", Undo, OsAction::Undo),
                    MenuItem::os_action("Redo", Redo, OsAction::Redo),
                    MenuItem::separator(),
                    MenuItem::os_action("Cut", Cut, OsAction::Cut),
                    MenuItem::os_action("Copy", Copy, OsAction::Copy),
                    MenuItem::os_action("Paste", Paste, OsAction::Paste),
                    MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
                    MenuItem::separator(),
                ];
                menu.items.splice(0..0, edit);
            }
            "View" => {
                let full = item("Enter or Leave Full Screen", ToggleFullScreen);
                menu.items.extend([MenuItem::separator(), full]);
            }
            _ => {}
        }
    }
    let window = Menu::new("Window").items([item("Minimize", Minimize), item("Zoom", Zoom)]);
    all.insert(all.len() - 1, window);
    all
}

/// Shows the menus, after a change to what they list too.
pub fn show(cx: &mut App) {
    if !in_window() {
        let all = all(cx);
        return cx.set_menus(all);
    }
    let menus = short(cx).into_iter().map(Menu::owned).collect();
    GlobalState::global_mut(cx).set_app_menus(menus);
    match bar(cx) {
        Some(bar) => bar.update(cx, |bar, cx| bar.reload(cx)),
        None => {
            let bar = AppMenuBar::new(cx);
            cx.set_global(Bar(bar));
        }
    }
}

pub fn init(cx: &mut App) {
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-h", HideApp, None),
            KeyBinding::new("cmd-alt-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
        ]);
    }
    cx.on_action(|_: &ShowAbout, cx| {
        // The system calls GPUI back at once, so it must not run in an update.
        cx.spawn(async |_| native_window::show_about()).detach();
    });
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| in_front(cx, |window| window.minimize_window()));
    cx.on_action(|_: &Zoom, cx| in_front(cx, |window| window.zoom_window()));
    cx.on_action(|_: &ToggleFullScreen, cx| in_front(cx, |window| window.toggle_fullscreen()));
    // The main window handles these itself. They come here from Settings.
    cx.on_action(|_: &Quit, cx| to_main(cx, Quit));
    cx.on_action(|_: &OpenSettings, cx| to_main(cx, OpenSettings));
    cx.on_action(|_: &CheckForUpdates, cx| to_main(cx, CheckForUpdates));
    cx.on_action(|_: &CloseTab, cx| {
        if close_panel(cx) {
            return;
        }
        let main = cx.try_global().map(|MainWindow(main)| *main);
        if cx.active_window() != main {
            in_front(cx, |window| window.remove_window());
        }
    });
    show(cx);
}

/// Closes the About panel when it is in front, so ⌘W does not close a file behind it.
pub fn close_panel(cx: &App) -> bool {
    let panel = native_window::has_panel();
    if panel {
        // The system calls GPUI back at once, so it must not run in an update.
        cx.spawn(async |_| native_window::close_panel()).detach();
    }
    panel
}

fn in_front(cx: &mut App, act: fn(&mut Window)) {
    let Some(window) = cx.active_window() else {
        return;
    };
    // The window may be in an update now.
    cx.defer(move |cx| {
        window.update(cx, |_, window, _| act(window)).ok();
    });
}

fn to_main(cx: &mut App, action: impl Action) {
    let Some(MainWindow(main)) = cx.try_global() else {
        return;
    };
    let main = *main;
    cx.defer(move |cx| {
        let send = |_, window: &mut Window, cx: &mut App| {
            window.activate_window();
            // A question there has the focus. The action would come back here without end.
            if !window.has_active_prompt() {
                window.dispatch_action(Box::new(action), cx);
            }
        };
        main.update(cx, send).ok();
    });
}
