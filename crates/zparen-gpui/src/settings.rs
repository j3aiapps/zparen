//! The user's settings. They are kept in `settings.json` in ZParen's data folder.

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    #[serde(rename = "theme")]
    pub appearance: Appearance,
    /// The themes for light and dark appearance, by id.
    pub light_theme: String,
    pub dark_theme: String,
    pub font_size: f32,
    /// The text of the assistant and the courses.
    pub panel_font_size: f32,
    /// The font families for code and for the rest. Empty keeps the default.
    pub editor_font: String,
    pub ui_font: String,
    pub word_wrap: bool,
    /// The files and the search are hidden.
    pub sidebar_hidden: bool,
    /// The right panel shows in a window of its own.
    pub right_window: bool,
    /// Vim's keys work in the editor.
    pub vim: bool,
    /// Sequences such as `C-c C-k` run commands in the editor.
    pub emacs: bool,
    /// Parinfer keeps parens balanced as code is typed.
    pub parinfer: bool,
    /// The closing parens that Parinfer moves are dimmed.
    pub dim_paren_trails: bool,
    /// The heads of forms take their colors from what the running Lisp knows of them.
    pub semantic_colors: bool,
    /// Thin lines run down from the open parens.
    pub indent_guides: bool,
    /// The symbol `lambda` shows as λ.
    pub show_lambda: bool,
    /// Compile each file in the background as it is edited, for its warnings.
    pub live_check: bool,
    /// Saving compiles the top-level forms that changed into the running Lisp.
    pub compile_on_save: bool,
    /// The changed forms of a loaded file compile when another program writes it.
    pub compile_on_change: bool,
    /// A new Lisp loads the systems that the project's last one had.
    pub reload_systems: bool,
    /// The REPL goes to the package of the file being edited.
    pub repl_follows_file: bool,
    /// After a load, a missing or old startup image is saved again.
    pub auto_image: bool,
    /// Problems show at the end of their lines.
    pub inline_problems: bool,
    /// The debugger shows Lisp's own text in full, in place of plain words.
    pub debugger_details: bool,
    /// The Welcome screen offers the course.
    pub learn_on_welcome: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            light_theme: "zparen-light".into(),
            dark_theme: "zparen-dark".into(),
            font_size: DEFAULT_FONT_SIZE,
            panel_font_size: DEFAULT_FONT_SIZE,
            editor_font: String::new(),
            ui_font: String::new(),
            word_wrap: false,
            sidebar_hidden: false,
            right_window: false,
            vim: true,
            emacs: true,
            parinfer: true,
            dim_paren_trails: false,
            semantic_colors: true,
            indent_guides: true,
            show_lambda: true,
            live_check: true,
            compile_on_save: true,
            compile_on_change: true,
            reload_systems: true,
            repl_follows_file: false,
            auto_image: false,
            inline_problems: true,
            debugger_details: false,
            learn_on_welcome: true,
        }
    }
}

pub const DEFAULT_FONT_SIZE: f32 = 13.;
pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 9.0..=28.0;

impl Global for Settings {}

struct SettingsFile(PathBuf);

impl Global for SettingsFile {}

fn read(file: &Path) -> Settings {
    let Ok(text) = std::fs::read(file) else {
        return Settings::default();
    };
    serde_json::from_slice(&text).unwrap_or_else(|e| {
        eprintln!("zparen: {} is not used: {e}", file.display());
        Settings::default()
    })
}

fn write(file: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // A crash while writing leaves the old file whole.
    let new = file.with_extension("json.new");
    std::fs::write(&new, serde_json::to_vec_pretty(settings)?)?;
    std::fs::rename(new, file)
}

pub fn init(data_dir: &Path, cx: &mut App) {
    let file = data_dir.join("settings.json");
    cx.set_global(read(&file));
    cx.set_global(SettingsFile(file));
}

pub fn get(cx: &App) -> &Settings {
    cx.global::<Settings>()
}

/// Changes the settings and keeps them. Whoever observes [`Settings`] then applies them.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let mut settings = get(cx).clone();
    change(&mut settings);
    settings.font_size = settings
        .font_size
        .clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
    settings.panel_font_size = settings
        .panel_font_size
        .clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
    if settings == *get(cx) {
        return;
    }
    let file = &cx.global::<SettingsFile>().0;
    if let Err(e) = write(file, &settings) {
        eprintln!("zparen: cannot write {}: {e}", file.display());
    }
    cx.set_global(settings);
}

#[cfg(test)]
mod tests {
    use super::{Appearance, Settings, read, write};

    #[test]
    fn a_file_with_some_settings_keeps_the_other_defaults() {
        let dir = std::env::temp_dir().join(format!("zparen-settings-{}", std::process::id()));
        let file = dir.join("settings.json");
        assert_eq!(read(&file), Settings::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, r#"{"theme":"dark","fontSize":16,"later":1}"#).unwrap();
        let mut settings = read(&file);
        assert_eq!(settings.appearance, Appearance::Dark);
        assert_eq!(settings.font_size, 16.);
        assert!(settings.live_check);
        settings.word_wrap = true;
        write(&file, &settings).unwrap();
        assert_eq!(read(&file), settings);
        std::fs::write(&file, "not JSON").unwrap();
        assert_eq!(read(&file), Settings::default());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
