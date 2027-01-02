//! The Settings window.

use crate::assistant_page::{self, AssistantPage};
use crate::core;
use crate::lisp_options::{self, LispOptionsPage};
use crate::plugins;
use crate::profiles_page::{self, ProfilesPage};
use crate::settings::{self, Appearance, DEFAULT_FONT_SIZE, FONT_SIZES, Settings};
use crate::systems;
use crate::themes::{self, Kind, Themes};
use crate::window_state;
use gpui_kit::component::button::Button;
use gpui_kit::component::setting::{
    NumberFieldOptions, SelectIndex, SettingField, SettingGroup, SettingItem, SettingPage,
    Settings as Pages, SettingsState,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, TitleBar, h_flex, v_flex,
};
use gpui_kit::*;
use std::sync::OnceLock;
use zparen_core::workbench::{Request, Response};

/// Families that hold code, for names that do not say so.
const CODE_FONTS: &[&str] = &[
    "Menlo",
    "Monaco",
    "Hack",
    "Iosevka",
    "Inconsolata",
    "Lilex",
    "0xProto",
    "Hasklig",
    "Monaspace",
    "Monaspice",
    "Hasklug",
    "Caskaydia",
    "Courier",
    "Consolas",
];

/// The places of these among the pages.
const PROFILES: usize = 3;
const ASSISTANT: usize = 4;

struct OpenSettings(AnyWindowHandle, Entity<SettingsState>);

impl Global for OpenSettings {}

/// Opens the window, or brings it to the front.
pub fn open(cx: &mut App) {
    open_at(None, cx);
}

pub fn open_profiles(cx: &mut App) {
    open_at(Some(PROFILES), cx);
}

pub fn open_assistant(cx: &mut App) {
    open_at(Some(ASSISTANT), cx);
}

fn open_at(page: Option<usize>, cx: &mut App) {
    let show = move |state: &mut SettingsState, cx: &mut Context<SettingsState>| {
        if let Some(page_ix) = page {
            let group_ix = None;
            state.set_selected_index(SelectIndex { page_ix, group_ix }, cx);
        }
    };
    if let Some(OpenSettings(window, state)) = cx.try_global() {
        let (window, state) = (*window, state.clone());
        let active = window.update(cx, |_, window, cx| {
            window.activate_window();
            state.update(cx, show);
        });
        if active.is_ok() {
            return;
        }
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(860.), px(640.)), cx)),
        window_min_size: Some(size(px(640.), px(420.))),
        ..window_state::options()
    };
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("Settings");
        let view = cx.new(|cx| SettingsWindow::new(window, cx));
        let state = view.read(cx).state.clone();
        state.update(cx, show);
        cx.set_global(OpenSettings(window.window_handle(), state));
        view
    });
    cx.spawn(async move |_| {
        if let Err(e) = opened.await {
            eprintln!("zparen: the Settings window did not open: {e}");
        }
    })
    .detach();
}

/// Reads the user's theme files again.
pub fn read_themes(cx: &mut App) {
    let reply = core::request(Request::Themes, cx);
    cx.spawn(async move |cx| {
        if let Ok(Response::Themes { dir, files }) = reply.await {
            cx.update(|cx| themes::read_files(dir, &files, None, cx));
        }
    })
    .detach();
}

struct SettingsWindow {
    state: Entity<SettingsState>,
    assistant: Entity<AssistantPage>,
    lisp: Entity<LispOptionsPage>,
    profiles: Entity<ProfilesPage>,
    _assistant: Subscription,
    _lisp: Subscription,
    _profiles: Subscription,
    _settings: Subscription,
    _themes: Subscription,
    _systems: Option<Subscription>,
    _plugins: Option<Subscription>,
}

impl SettingsWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let assistant = cx.new(|cx| AssistantPage::new(window, cx));
        let lisp = cx.new(|cx| LispOptionsPage::new(window, cx));
        let profiles = cx.new(|cx| ProfilesPage::new(window, cx));
        Self {
            state: cx.new(|cx| SettingsState::new(window, cx)),
            _assistant: cx.observe(&assistant, |_, _, cx| cx.notify()),
            _lisp: cx.observe(&lisp, |_, _, cx| cx.notify()),
            _profiles: cx.observe(&profiles, |_, _, cx| cx.notify()),
            lisp,
            profiles,
            assistant,
            _settings: cx.observe_global::<Settings>(|_, cx| cx.notify()),
            _themes: cx.observe_global::<Themes>(|_, cx| cx.notify()),
            _plugins: plugins::current(cx).map(|p| cx.observe(&p, |_, _, cx| cx.notify())),
            _systems: systems::current(cx).map(|s| cx.observe(&s, |_, _, cx| cx.notify())),
        }
    }
}

fn switch(
    title: &'static str,
    about: &'static str,
    field: fn(&mut Settings) -> &mut bool,
) -> SettingItem {
    let default = *field(&mut Settings::default());
    SettingItem::new(
        title,
        SettingField::switch(
            move |cx| *field(&mut settings::get(cx).clone()),
            move |on, cx| settings::update(cx, |s| *field(s) = on),
        )
        .default_value(default),
    )
    .description(about)
}

fn choice(
    title: &'static str,
    about: &'static str,
    options: Vec<(SharedString, SharedString)>,
    field: fn(&mut Settings) -> &mut String,
) -> SettingItem {
    let default = field(&mut Settings::default()).clone();
    let item = SettingItem::new(
        title,
        SettingField::scrollable_dropdown(
            options,
            move |cx| field(&mut settings::get(cx).clone()).clone().into(),
            move |value, cx| settings::update(cx, |s| *field(s) = value.to_string()),
        )
        .default_value(SharedString::from(default)),
    );
    if about.is_empty() {
        item
    } else {
        item.description(about)
    }
}

fn fonts(default: &str, chosen: &str, code: bool, cx: &App) -> Vec<(SharedString, SharedString)> {
    static INSTALLED: OnceLock<Vec<String>> = OnceLock::new();
    let installed = INSTALLED.get_or_init(|| {
        let mut names = cx.text_system().all_font_names();
        names.sort();
        names.dedup();
        names
    });
    let mut names = installed.clone();
    names.retain(|name| {
        let holds_code = name.contains("Mono")
            || name.contains("Code")
            || CODE_FONTS.iter().any(|f| name.starts_with(f));
        // A leading dot marks the system's own faces.
        !name.starts_with('.') && (!code || holds_code)
    });
    let mut options = vec![(
        SharedString::default(),
        format!("{default} (default)").into(),
    )];
    if !chosen.is_empty() && !names.iter().any(|n| n == chosen) {
        options.push((
            chosen.to_string().into(),
            format!("{chosen} (not installed)").into(),
        ));
    }
    options.extend(names.into_iter().map(|n| (n.clone().into(), n.into())));
    options
}

fn themes_folder(cx: &App) -> impl IntoElement + use<> {
    let themes = cx.global::<Themes>();
    let folder = themes.folder.clone();
    v_flex()
        .gap_2()
        .child("Your themes")
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "A theme is a JSON file in the themes folder: { \"name\": \"Paper\", \"kind\": \
                     \"light\", \"colors\": { \"bg-editor\": \"#ffffff\", \"syn-string\": \"#a31515\" } }. \
                     Colors left out keep ZParen's.",
                ),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("open-themes")
                        .label("Open Themes Folder")
                        .small()
                        .disabled(folder.is_empty())
                        .on_click(move |_, _, cx| cx.reveal_path(folder.as_ref())),
                )
                .child(
                    Button::new("reload-themes")
                        .label("Reload Themes")
                        .small()
                        .on_click(|_, _, cx| read_themes(cx)),
                ),
        )
        .children(themes.problems.iter().map(|problem| {
            div()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(problem.clone())
        }))
}

fn appearance_page(cx: &App) -> SettingPage {
    let settings = settings::get(cx);
    let code_font = match themes::default_code_font(cx) {
        Some(_) => "SF Mono",
        None => "System",
    };
    let named = |kind| {
        let themes = cx.global::<Themes>().of(kind);
        themes
            .map(|t| (t.id.clone().into(), t.name.clone().into()))
            .collect()
    };
    let appearances = [
        ("system", "Match System"),
        ("light", "Light"),
        ("dark", "Dark"),
    ];
    let appearance = SettingField::dropdown(
        appearances
            .map(|(id, name)| (id.into(), name.into()))
            .into(),
        |cx| {
            match settings::get(cx).appearance {
                Appearance::System => "system",
                Appearance::Light => "light",
                Appearance::Dark => "dark",
            }
            .into()
        },
        |value, cx| {
            settings::update(cx, |s| {
                s.appearance = match value.as_ref() {
                    "light" => Appearance::Light,
                    "dark" => Appearance::Dark,
                    _ => Appearance::System,
                }
            })
        },
    )
    .default_value("system");
    let size = |field: fn(&mut Settings) -> &mut f32| {
        SettingField::number_input(
            NumberFieldOptions {
                min: *FONT_SIZES.start() as f64,
                max: *FONT_SIZES.end() as f64,
                step: 1.,
            },
            move |cx| *field(&mut settings::get(cx).clone()) as f64,
            move |size, cx| settings::update(cx, |s| *field(s) = size as f32),
        )
        .default_value(DEFAULT_FONT_SIZE as f64)
    };
    SettingPage::new("Appearance")
        .icon(IconName::Palette)
        .default_open(true)
        .group(SettingGroup::new().title("Theme").items([
            SettingItem::new("Appearance", appearance),
            choice("Light theme", "", named(Kind::Light), |s| {
                &mut s.light_theme
            }),
            choice("Dark theme", "", named(Kind::Dark), |s| &mut s.dark_theme),
            SettingItem::render(|_, _, cx| themes_folder(cx)),
        ]))
        .group(
            SettingGroup::new().title("Fonts").items([
                SettingItem::new("Font size", size(|s| &mut s.font_size))
                    .description("Code in the editor, the REPL and the panels."),
                SettingItem::new("Panel font size", size(|s| &mut s.panel_font_size))
                    .description("The text of the Assistant and Learn Lisp panels."),
                choice(
                    "Editor font",
                    "Code in the editor, the REPL and the panels.",
                    fonts(code_font, &settings.editor_font, true, cx),
                    |s| &mut s.editor_font,
                ),
                choice(
                    "Interface font",
                    "Menus, panels, tabs and messages.",
                    fonts("System", &settings.ui_font, false, cx),
                    |s| &mut s.ui_font,
                ),
            ]),
        )
}

fn lisp_page(options: &Entity<LispOptionsPage>, cx: &App) -> SettingPage {
    let systems = systems::current(cx);
    let project = systems
        .as_ref()
        .filter(|s| s.read(cx).saves_images())
        .cloned();
    let image = project.map(|systems| {
        SettingItem::render(move |_, _, cx| {
            systems.update(cx, |systems, cx| systems.render_image_setting(cx))
        })
    });
    let clean = systems.map(|systems| {
        SettingItem::render(move |_, _, cx| {
            systems.update(cx, |systems, cx| systems.render_clean_setting(cx))
        })
    });
    let automatic = switch(
        "Keep a startup image up to date",
        "After a load, a missing or old image is saved again in a separate SBCL. Loading the \
         project there runs its load-time code a second time.",
        |s| &mut s.auto_image,
    );
    let page = SettingPage::new("Lisp").icon(IconName::Settings);
    lisp_options::groups(options, page, cx)
        .group(SettingGroup::new().title("REPL").items([switch(
            "Follow the package of the file being edited",
            "Going to a file puts the REPL in the file's in-package, when Lisp has that package. An \
             in-package you type in the REPL holds until you go to another file.",
            |s| &mut s.repl_follows_file,
        )]))
        .group(SettingGroup::new().title("Projects").items([switch(
            "Load the systems loaded last time",
            "Each session starts a fresh Lisp. This loads the systems you loaded last time, so \
             the project is ready as you left it.",
            |s| &mut s.reload_systems,
        )]))
        .group(SettingGroup::new().title("Learn Lisp").items([switch(
            "Show the Lisp course on the Welcome screen",
            "The course stays in Help ▸ Learn Lisp and the command palette.",
            |s| &mut s.learn_on_welcome,
        )]))
        .group(
            SettingGroup::new()
                .title("Startup images")
                .items(image.into_iter().chain([automatic]).chain(clean)),
        )
}

fn editor_page() -> SettingPage {
    SettingPage::new("Editor")
        .icon(IconName::SquareTerminal)
        .group(SettingGroup::new().title("Keys").items([
            switch(
                "Vim keys",
                "The editor starts in normal mode, and the status bar shows the mode.",
                |s| &mut s.vim,
            ),
            switch(
                "Emacs key sequences",
                "Sequences such as C-c C-c run commands in every mode. C-g ends one.",
                |s| &mut s.emacs,
            ),
        ]))
        .group(SettingGroup::new().title("Lines").items([
            switch(
                "Wrap long lines",
                "Long lines continue on the next row, and do not scroll sideways.",
                |s| &mut s.word_wrap,
            ),
            switch(
                "Show problems at the ends of lines",
                "When this is off, hover the marked code to read the message.",
                |s| &mut s.inline_problems,
            ),
        ]))
        .group(SettingGroup::new().title("Parentheses").items([
            switch(
                "Parinfer",
                "Keeps parentheses balanced from the indentation as you type.",
                |s| &mut s.parinfer,
            ),
            switch(
                "Dim the closing parentheses Parinfer moves",
                "They keep their color, faded. The line with the cursor is not dimmed.",
                |s| &mut s.dim_paren_trails,
            ),
            switch(
                "Show indent guides under open parentheses",
                "The guide of the form around the cursor takes its parenthesis color.",
                |s| &mut s.indent_guides,
            ),
        ]))
        .group(SettingGroup::new().title("Colors").items([switch(
            "Color macros and functions from the running Lisp",
            "The first name in a form shows as what Lisp knows it to be.",
            |s| &mut s.semantic_colors,
        )]))
        .group(SettingGroup::new().title("Symbols").items([switch(
            "Show lambda as λ",
            "The file keeps lambda. A lambda at the cursor shows as typed. The text after a λ \
             stays in its column, so there is a gap.",
            |s| &mut s.show_lambda,
        )]))
        .group(SettingGroup::new().title("Checking and saving").items([
            switch(
                "Check code as you type",
                "Compiles the file in the background, without loading it, and marks warnings and errors.",
                |s| &mut s.live_check,
            ),
            switch(
                "Compile changes when saving",
                "Compiles each top-level form that changed into the running Lisp.",
                |s| &mut s.compile_on_save,
            ),
            switch(
                "Compile changes made outside ZParen",
                "Compiles the changed forms of a loaded file when git or another editor writes it.",
                |s| &mut s.compile_on_change,
            ),
        ]))
}

impl Render for SettingsWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(TitleBar::new().child(div().text_sm().child("Settings")))
            .child(
                div().flex_1().min_h_0().child(
                    Pages::new("settings")
                        .state(&self.state)
                        .sidebar_width(px(200.))
                        .page(appearance_page(cx))
                        .page(editor_page())
                        .page(lisp_page(&self.lisp, cx))
                        .page(profiles_page::page(&self.profiles, cx))
                        .page(assistant_page::page(&self.assistant, cx))
                        .page(plugins::page(cx)),
                ),
            )
    }
}
