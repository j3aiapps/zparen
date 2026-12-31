//! Themes: ZParen's own, and the user's in the `themes` folder.
//!
//! A theme sets any of ZParen's color names. The rest keep the value they have in ZParen's
//! own theme of the same kind. The names are the current app's, so its theme files work here.

use crate::settings::{self, Appearance, Settings};
use gpui_kit::component::{ActiveTheme as _, Theme as KitTheme, ThemeConfig, ThemeMode};
use gpui_kit::{App, Global, Hsla, Rgba, Window, WindowAppearance, font, rgba};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::rc::Rc;
use zparen_core::workbench::ThemeFile;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Light,
    Dark,
}

type Colors = BTreeMap<String, String>;

#[derive(Clone, Debug, Deserialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    colors: Colors,
}

#[derive(Deserialize)]
struct Base {
    light: Colors,
    dark: Colors,
}

#[derive(Deserialize)]
struct BuiltIn {
    base: Base,
    themes: Vec<Theme>,
}

/// The themes to choose from, and what is wrong with the user's files.
pub struct Themes {
    base: Base,
    built_in: Vec<Theme>,
    user: Vec<Theme>,
    pub problems: Vec<String>,
    pub folder: String,
}

impl Global for Themes {}

impl Themes {
    fn new() -> Self {
        let BuiltIn { base, themes } = serde_json::from_str(include_str!("themes.json"))
            .expect("the bundled themes are valid");
        Self {
            base,
            built_in: themes,
            user: Vec::new(),
            problems: Vec::new(),
            folder: String::new(),
        }
    }

    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &Theme> {
        self.built_in
            .iter()
            .chain(&self.user)
            .filter(move |t| t.kind == kind)
    }

    /// The theme with `id`, or ZParen's own when the user's file is gone.
    fn chosen(&self, kind: Kind, id: &str) -> &Theme {
        self.of(kind)
            .find(|t| t.id == id)
            .or_else(|| self.of(kind).next())
            .expect("ZParen has a theme of each kind")
    }

    fn base(&self, kind: Kind) -> &Colors {
        match kind {
            Kind::Light => &self.base.light,
            Kind::Dark => &self.base.dark,
        }
    }

    fn palette(&self, theme: &Theme) -> Palette {
        let mut colors = self.base(theme.kind).clone();
        colors.extend(theme.colors.clone());
        Palette(
            colors
                .into_iter()
                .filter_map(|(name, value)| Some((name, parse_color(&value)?)))
                .collect(),
        )
    }

    /// Reads one of the user's files, or says what is wrong with it.
    fn parse(&self, file: &ThemeFile) -> Result<Theme, String> {
        #[derive(Deserialize)]
        struct Written {
            name: Option<String>,
            kind: Kind,
            colors: Colors,
        }
        let written: Written =
            serde_json::from_str(&file.text).map_err(|e| format!("{}: {e}", file.name))?;
        let mut colors = Colors::new();
        for (name, value) in written.colors {
            let token = name.trim_start_matches("--");
            // Shadows are the kit's. A theme for the current app can name one.
            if token == "shadow" {
                continue;
            }
            let known = ["syn-macro", "syn-function"].contains(&token)
                || self.base.light.contains_key(token);
            if !known {
                return Err(format!("{}: no color is named \"{name}\"", file.name));
            }
            if parse_color(&value).is_none() {
                return Err(format!(
                    "{}: \"{name}\" is not a color: \"{value}\"",
                    file.name
                ));
            }
            colors.insert(token.into(), value);
        }
        let base = file.name.trim_end_matches(".json");
        Ok(Theme {
            id: format!("user:{base}"),
            name: written
                .name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| base.into()),
            kind: written.kind,
            colors,
        })
    }

    fn read_files(&mut self, folder: String, files: &[ThemeFile]) {
        self.folder = folder;
        let (good, bad): (Vec<_>, Vec<_>) =
            files.iter().map(|f| self.parse(f)).partition(Result::is_ok);
        self.user = good.into_iter().filter_map(Result::ok).collect();
        self.problems = bad.into_iter().filter_map(Result::err).collect();
    }
}

/// The colors of the theme that shows, by ZParen's names.
pub struct Palette(BTreeMap<String, Rgba>);

impl Global for Palette {}

impl Palette {
    /// The color, or none for a name only some themes set.
    pub fn get(&self, name: &str) -> Option<Hsla> {
        self.0.get(name).map(|c| (*c).into())
    }

    /// The color as the kit's theme files write it, with its opacity times `opacity`.
    fn hex(&self, name: &str, opacity: f32) -> String {
        let Rgba { r, g, b, a } = self.0.get(name).copied().unwrap_or(rgba(0));
        let byte = |c: f32| (c * 255.).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            byte(r),
            byte(g),
            byte(b),
            byte(a * opacity)
        )
    }

    fn solid(&self, name: &str) -> String {
        self.hex(name, 1.)[..7].into()
    }
}

/// A color as CSS writes it: `#rgb`, `#rrggbb` with or without opacity, `rgb()`, `rgba()`,
/// `hsl()`, `hsla()`, `black`, `white` or `transparent`.
fn parse_color(text: &str) -> Option<Rgba> {
    let text = text.trim().to_ascii_lowercase();
    match text.as_str() {
        "black" => return Some(rgba(0x000000ff)),
        "white" => return Some(rgba(0xffffffff)),
        "transparent" => return Some(rgba(0)),
        _ => {}
    }
    if text.starts_with('#') {
        return Rgba::try_from(text.as_str()).ok();
    }
    let (name, rest) = text.split_once('(')?;
    let parts: Vec<&str> = rest
        .strip_suffix(')')?
        .split([',', '/', ' '])
        .filter(|p| !p.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    // A percentage is of `whole`.
    let number = |part: &str, whole: f32| -> Option<f32> {
        match part.strip_suffix('%') {
            Some(percent) => Some(percent.parse::<f32>().ok()? / 100. * whole),
            None => part.trim_end_matches("deg").parse().ok(),
        }
    };
    let a = parts
        .get(3)
        .map_or(Some(1.), |p| number(p, 1.))?
        .clamp(0., 1.);
    let of = |ix: usize, whole: f32| Some((number(parts[ix], whole)? / whole).clamp(0., 1.));
    match name {
        "rgb" | "rgba" => Some(Rgba {
            r: of(0, 255.)?,
            g: of(1, 255.)?,
            b: of(2, 255.)?,
            a,
        }),
        "hsl" | "hsla" => Some(
            Hsla {
                h: of(0, 360.)?,
                s: of(1, 100.)?,
                l: of(2, 100.)?,
                a,
            }
            .into(),
        ),
        _ => None,
    }
}

/// Whether text in `family` shows in it. A missing family resolves as a made-up one does.
/// Listing the fonts would tell too, but takes a tenth of a second.
fn installed(family: &str, cx: &App) -> bool {
    let fonts = cx.text_system();
    !family.is_empty()
        && fonts.resolve_font(&font(family.to_string()))
            != fonts.resolve_font(&font("no font has this name"))
}

/// SF Mono: the one Apple offers for download, or else the one macOS has for itself.
/// With neither, the kit picks.
pub fn default_code_font(cx: &App) -> Option<&'static str> {
    ["SF Mono", ".SF NS Mono"]
        .into_iter()
        .find(|f| installed(f, cx))
}

/// The kit's theme that shows `palette`.
fn config(theme: &Theme, palette: &Palette, settings: &Settings, cx: &App) -> ThemeConfig {
    let c = |name| palette.hex(name, 1.);
    let mode = match theme.kind {
        Kind::Light => "light",
        Kind::Dark => "dark",
    };
    let mut config = json!({
        "name": theme.name,
        "mode": mode,
        "font.size": settings::DEFAULT_FONT_SIZE,
        "mono_font.size": settings.font_size,
        "colors": {
            "background": palette.solid("bg-editor"),
            "foreground": c("text"),
            "muted.foreground": c("text-dim"),
            "border": c("border"),
            "input.border": c("border-strong"),
            "popover.background": palette.solid("bg-input"),
            "popover.foreground": c("text"),
            "link": c("accent"),
            "caret": c("accent"),
            "ring": c("accent"),
            "selection.background": palette.hex("accent", 0.25),
            // The chosen row of a menu or a list.
            "accent.background": palette.hex("accent", 0.3),
            "accent.foreground": c("text"),
            "primary.background": c("accent"),
            "primary.foreground": c("accent-text"),
            "danger.background": c("danger"),
            "warning.background": c("warning"),
            "success.background": c("success"),
            "sidebar.background": palette.solid("bg-sidebar"),
            "sidebar.foreground": c("text"),
            "title_bar.background": palette.solid("bg"),
            "title_bar.border": c("border"),
            "tab_bar.background": palette.solid("bg-panel"),
            "tab.background": palette.solid("bg-panel"),
            "tab.active.background": palette.solid("bg-editor"),
            "tab.foreground": c("text-dim"),
            "tab.active.foreground": c("text"),
            "status_bar.background": palette.solid("bg-panel"),
            "status_bar.border": c("border"),
            "list.hover.background": c("bg-hover"),
            "switch.background": palette.hex("text", 0.25),
            "list.active.background": c("bg-active"),
            "list.active.border": c("bg-active"),
        },
        "highlight": {
            "editor.background": palette.solid("bg-editor"),
            "editor.foreground": c("text"),
            "editor.active_line.background": palette.hex("text", 0.04),
            "editor.line_number": c("syn-comment"),
            "editor.active_line_number": c("text"),
            "editor.invisible": palette.hex("syn-comment", 0.4),
            "error": c("danger"),
            "warning": c("warning"),
            "info": c("syn-number"),
            "hint": c("syn-comment"),
            "success": c("success"),
            "syntax": {},
        },
    });
    let code = Some(settings.editor_font.as_str())
        .filter(|f| installed(f, cx))
        .or_else(|| default_code_font(cx));
    if let Some(family) = code {
        config["mono_font.family"] = Value::from(family);
    }
    if installed(&settings.ui_font, cx) {
        config["font.family"] = Value::from(settings.ui_font.as_str());
    }
    serde_json::from_value(config).expect("the kit reads the theme")
}

/// Shows the theme the settings choose for the system's appearance, or for the one they fix.
pub fn apply(window: Option<&Window>, cx: &mut App) {
    let settings = settings::get(cx).clone();
    let kind = match settings.appearance {
        Appearance::Light => Kind::Light,
        Appearance::Dark => Kind::Dark,
        Appearance::System => {
            let system = window.map_or_else(|| cx.window_appearance(), |w| w.appearance());
            match system {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Kind::Dark,
                WindowAppearance::Light | WindowAppearance::VibrantLight => Kind::Light,
            }
        }
    };
    let themes = cx.global::<Themes>();
    let id = match kind {
        Kind::Light => &settings.light_theme,
        Kind::Dark => &settings.dark_theme,
    };
    let theme = themes.chosen(kind, id);
    let palette = themes.palette(theme);
    let config = Rc::new(config(theme, &palette, &settings, cx));
    cx.set_global(palette);
    KitTheme::update(cx, |theme| match kind {
        Kind::Light => theme.light_theme = config,
        Kind::Dark => theme.dark_theme = config,
    });
    let mode = match kind {
        Kind::Light => ThemeMode::Light,
        Kind::Dark => ThemeMode::Dark,
    };
    KitTheme::change(mode, None, cx);
    debug_assert_eq!(cx.theme().is_dark(), kind == Kind::Dark);
}

pub fn init(cx: &mut App) {
    cx.set_global(Themes::new());
    apply(None, cx);
}

/// Takes the user's theme files, and shows the theme again since its file can be one of them.
pub fn read_files(folder: String, files: &[ThemeFile], window: Option<&Window>, cx: &mut App) {
    cx.global_mut::<Themes>().read_files(folder, files);
    apply(window, cx);
}

#[cfg(test)]
mod tests {
    use super::{Kind, Rgba, ThemeFile, Themes, parse_color};
    use gpui_kit::rgba;

    fn file(text: &str) -> ThemeFile {
        ThemeFile {
            name: "Paper.json".into(),
            text: text.into(),
        }
    }

    #[test]
    fn colors_read_as_css_writes_them() {
        let near = |text: &str, wanted: u32| {
            let (Rgba { r, g, b, a }, w) = (parse_color(text).expect(text), rgba(wanted));
            for (x, y) in [(r, w.r), (g, w.g), (b, w.b), (a, w.a)] {
                assert!((x - y).abs() < 0.01, "{text}: {x} is not {y}");
            }
        };
        near("#fff", 0xffffffff);
        near("#a31515", 0xa31515ff);
        near("rgba(38, 139, 210, 0.16)", 0x268bd229);
        near("rgb(38 139 210 / 50%)", 0x268bd280);
        near("hsl(0, 100%, 50%)", 0xff0000ff);
        for wrong in ["", "#ggg", "rgb(1, 2)", "blueish", "var(--x)"] {
            assert!(parse_color(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn every_bundled_color_reads() {
        let themes = Themes::new();
        for kind in [Kind::Light, Kind::Dark] {
            for theme in themes.of(kind) {
                let names = themes.base(kind).len();
                assert_eq!(themes.palette(theme).0.len(), names, "{}", theme.name);
            }
        }
        assert_eq!(themes.of(Kind::Light).count(), 2);
        assert_eq!(themes.of(Kind::Dark).count(), 4);
    }

    #[test]
    fn a_users_theme_goes_over_zparens() {
        let mut themes = Themes::new();
        let files = [
            file(r##"{"name":"Paper","kind":"light","colors":{"--bg-editor":"#fefefe"}}"##),
            file(r##"{"kind":"light","colors":{"nope":"#fff"}}"##),
            file(r#"{"kind":"light","colors":{"bg":"nope"}}"#),
            file("not JSON"),
        ];
        themes.read_files("/themes".into(), &files);
        assert_eq!(themes.problems.len(), 3, "{:?}", themes.problems);
        let paper = themes.chosen(Kind::Light, "user:Paper");
        let palette = themes.palette(paper);
        assert_eq!(palette.solid("bg-editor"), "#fefefe");
        assert_eq!(palette.solid("text"), "#1d1d1f");
        assert_eq!(themes.chosen(Kind::Light, "user:Gone").id, "zparen-light");
    }
}
