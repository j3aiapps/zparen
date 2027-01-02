//! ZParen's native UI, on GPUI Kit. It runs zparen-core in the same process.
//!
//! `zparen-gpui [FOLDER]` opens FOLDER as the project.

/// A keystroke with the platform's command key: ⌘ on a Mac, Ctrl elsewhere.
macro_rules! with_mod {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

mod app_menu;
mod assets;
mod assist;
mod assistant_page;
mod chat;
mod colors;
mod comment;
mod conversation;
mod core;
mod course;
mod debugger;
mod docs;
mod edits;
mod emacs;
mod git;
mod guides;
mod help;
mod history;
mod indent;
mod inspector;
mod lambda;
mod learn;
mod lisp;
mod lisp_options;
mod lisp_profiles;
mod loaded;
mod manifest;
mod manual;
mod native_window;
mod nav;
mod new_project;
mod package_picker;
mod packages;
mod palette;
mod panes;
mod parinfer;
mod plugins;
mod preview;
mod problems;
mod profile;
mod profiles_page;
mod providers;
#[cfg(any(feature = "driver", not(target_os = "macos")))]
mod question;
mod recent;
mod rename;
mod repl;
mod repl_menu;
mod results;
mod scope;
mod search;
mod semantic;
mod settings;
mod settings_window;
mod shortcuts;
mod structural;
mod summary;
mod systems;
mod takeover;
mod tasks;
mod testing;
mod themes;
mod tools;
mod tour;
mod traces;
mod transcript;
mod tree;
mod updates;
mod values;
mod vim;
mod vim_keys;
mod welcome;
mod window_state;
mod workspace;

use gpui_kit::*;
use workspace::Workspace;

fn main() {
    // Before any thread starts, since both change the process or the user's folders.
    unsafe { zparen_core::project::use_tool_path() };
    zparen_core::session::adopt_zenlisp_folders();
    let project = std::env::args_os()
        .nth(1)
        .and_then(|folder| std::fs::canonicalize(folder).ok());

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let data_dir = core::init(cx);
            takeover::run(&data_dir);
            settings::init(&data_dir, cx);
            recent::init(&data_dir, cx);
            loaded::init(&data_dir, cx);
            learn::init(&data_dir, cx);
            learn::bind_keys(cx);
            tour::init(&data_dir, cx);
            window_state::init(&data_dir, cx);
            themes::init(cx);
            semantic::init(cx);
            settings_window::read_themes(cx);
            assist::set_closing_pairs(cx);
            providers::init(cx);
            repl::bind_keys(cx);
            history::init(&data_dir, cx);
            workspace::bind_keys(cx);
            app_menu::init(cx);
            // The driver cannot answer the dialogs of macOS.
            #[cfg(any(feature = "driver", not(target_os = "macos")))]
            question::init(cx);

            let (bounds, display_id) = window_state::opening(cx);
            let options = WindowOptions {
                window_bounds: Some(bounds),
                display_id,
                window_min_size: Some(size(px(720.), px(480.))),
                ..window_state::options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Workspace::new(project, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
