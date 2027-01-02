use crate::app::{App, Start};
use serde_json::json;

#[test]
fn settings_change_and_quit_works_from_their_window() {
    let mut app = App::welcome("settings", json!({}));
    app.key(with_mod!(","));
    app.other_window();
    app.click("label:Lisp");
    app.click("label:\"Compile for debugging\"");
    app.until("the option is kept", |app| {
        app.data
            .read("lisp-options.json")
            .contains("\"debugCode\": false")
    });
    app.key(with_mod!("q"));
    app.ends();
}

#[test]
fn the_sidebar_hides_and_stays_hidden() {
    let mut app = App::open("sidebar", &[("main.lisp", "()\n")], json!({}));
    app.until("the tree shows", |app| {
        app.shows("role:button label:Search")
    });
    app.key(if cfg!(target_os = "macos") {
        "ctrl-cmd-s"
    } else {
        "ctrl-shift-e"
    });
    app.until("it hides", |app| !app.shows("role:button label:Search"));
    app.until("the setting is saved", |app| {
        app.data
            .read("settings.json")
            .replace(' ', "")
            .contains("\"sidebarHidden\":true")
    });
    // Searching brings it back.
    app.key(with_mod!("shift-f"));
    app.until("it shows", |app| app.shows("label:\"Search project\""));
}

#[test]
fn the_right_panel_moves_to_a_window_of_its_own_and_back() {
    let mut app = App::start(Start {
        name: "panel",
        files: &[("main.lisp", "()\n")],
        // The box takes no text without an account.
        server: true,
        ..Start::default()
    });
    app.key(with_mod!("l"));
    let question = "label:\"Question for the assistant\"";
    app.click(question);
    app.write("a draft");
    app.click("label:\"Move the panel to its own window\"");
    app.until("the panel leaves the main window", |app| {
        !app.shows(question)
    });
    app.other_window();
    app.until("the draft went with it", |app| {
        app.text("Question for the assistant") == "a draft"
    });
    app.click("label:\"Move the panel back into the main window\"");
    std::thread::sleep(std::time::Duration::from_millis(400));
    let windows = app.does("windows");
    let main = &windows["windows"][0]["id"];
    app.does(&format!("target {main}"));
    app.until("the panel is back", |app| app.shows(question));
    assert_eq!(
        app.text("Question for the assistant"),
        "a draft",
        "{windows}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_theme_of_the_user_colors_the_window() {
    let paper = r##"{"name": "Paper", "kind": "light", "colors": {"bg-editor": "#ffe0c0"}}"##;
    let mut app = App::start(Start {
        name: "theme",
        files: &[("main.lisp", "()\n")],
        settings: json!({ "theme": "light", "lightTheme": "user:paper", "darkTheme": "nord" }),
        data: &[("themes/paper.json", paper)],
        ..Start::default()
    });
    app.go_to("main.lisp");
    // The empty part of the editor.
    app.until("the light theme shows", |app| {
        app.color(700, 400) == [0xff, 0xe0, 0xc0]
    });
    // From light it goes to the system's, and from there to dark.
    app.command("Theme: System");
    app.command("Theme: Dark");
    app.until("the dark theme shows", |app| {
        app.color(700, 400) == [0x2e, 0x34, 0x40]
    });
}

/// As on Linux, where the system has no menu bar.
#[test]
fn the_title_bar_has_the_menus() {
    let mut app = App::start(Start {
        name: "menus",
        files: &[("main.lisp", "()\n")],
        env: &[("ZPAREN_MENU_BAR", "1")],
        ..Start::default()
    });
    app.go_to("main.lisp");
    app.click("role:button label:Help");
    app.click("label:\"Getting Started\"");
    app.until("the tour shows", |app| {
        app.shows("label:\"Close the list\"")
    });
    app.click("role:button label:File");
    app.click("label:\"Close Project\"");
    app.until("the first screen shows", |app| {
        app.shows("role:button label:\"New Project…\"")
    });
    app.click("role:button label:File");
    app.click("label:Quit");
    app.ends();
}
