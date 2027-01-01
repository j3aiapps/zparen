//! Tests of the real window, as `e2e/` has them for the Tauri app:
//! `cargo test -p zparen-gpui --features driver --test window`.
//! The windows do not take the keyboard or the pointer. A failed test leaves a picture.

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

mod app;
mod assistant;
mod debugger;
mod editor;
mod files;
mod learn;
mod other_lisps;
mod profiles;
mod project;
mod repl;
mod schemes;
mod settings;
#[cfg(target_os = "macos")]
mod updates;
