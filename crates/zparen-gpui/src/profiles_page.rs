//! Settings ▸ Profiles: looks at one profile, and changes those that are the user's own.

use crate::lisp_options::{COMMON_LISPS, restart_button};
use crate::lisp_profiles::{self, Profiles, all, copy_name};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::setting::{
    NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage,
};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use zparen_core::profiles::{BreakOn, EnvVar, LispProfile};
use zparen_core::workbench::{CommonLisp, Request};

/// The one-line texts of a profile.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Name,
    Program,
    Arguments,
    BuildArguments,
}

const LINES: [Line; 4] = [
    Line::Name,
    Line::Program,
    Line::Arguments,
    Line::BuildArguments,
];

impl Line {
    fn of(self, profile: &mut LispProfile) -> &mut String {
        match self {
            Line::Name => &mut profile.name,
            Line::Program => &mut profile.program,
            Line::Arguments => &mut profile.args,
            Line::BuildArguments => &mut profile.build.args,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Line::Name => "Profile name",
            Line::Program => "Profile's program",
            Line::Arguments => "Profile's arguments",
            Line::BuildArguments => "Build arguments",
        }
    }
}

pub struct ProfilesPage {
    profiles: Option<Entity<Profiles>>,
    /// The profile that shows. None is the project's.
    shown: Option<String>,
    /// The shown profile with the changes that the core does not have yet.
    draft: Option<LispProfile>,
    lines: [Entity<InputState>; 4],
    /// What the page last put in the lines, or kept of them.
    filled: [String; 4],
    /// Environment variables as typed, one NAME=value on each line.
    environment: Entity<TextareaState>,
    filled_environment: String,
    error: Option<SharedString>,
    /// Changes go to the core one after the other, each on top of the one before.
    saving: Option<Task<()>>,
    waiting: usize,
    _events: Vec<Subscription>,
}

fn environment_text(env: &[EnvVar]) -> String {
    let lines: Vec<_> = env
        .iter()
        .map(|v| format!("{}={}", v.name, v.value))
        .collect();
    lines.join("\n")
}

/// A line without `=` is a variable with an empty value.
fn read_environment(text: &str) -> Vec<EnvVar> {
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    lines
        .map(|line| {
            let (name, value) = line.split_once('=').unwrap_or((line, ""));
            EnvVar {
                name: name.trim().into(),
                value: value.into(),
            }
        })
        .collect()
}

impl ProfilesPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let profiles = lisp_profiles::current(cx);
        let lines = LINES.map(|_| cx.new(|cx| InputState::new(window, cx)));
        let environment = cx.new(|cx| TextareaState::new(window, cx).rows(3));
        let mut _events = Vec::new();
        for (line, input) in LINES.into_iter().zip(&lines) {
            _events.push(cx.subscribe(input, move |this: &mut Self, _, event, cx| {
                // Half a name or a path is not saved.
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.keep_line(line, cx);
                }
            }));
        }
        _events.push(cx.subscribe(&environment, |this: &mut Self, _, event, cx| {
            if matches!(event, InputEvent::Blur) {
                this.keep_environment(cx);
            }
        }));
        _events.push(cx.on_release(|this, cx| this.keep_rest(cx)));
        if let Some(profiles) = &profiles {
            profiles.update(cx, |profiles, cx| profiles.refresh(cx));
            _events.push(cx.observe_in(profiles, window, |this, _, window, cx| {
                this.fill(window, cx);
                cx.notify();
            }));
        }
        let mut page = Self {
            profiles,
            shown: None,
            draft: None,
            lines,
            filled: Default::default(),
            environment,
            filled_environment: String::new(),
            error: None,
            saving: None,
            waiting: 0,
            _events,
        };
        page.fill(window, cx);
        page
    }

    /// The profile that shows, as it will be.
    fn profile(&self, cx: &App) -> Option<LispProfile> {
        if self.draft.is_some() {
            return self.draft.clone();
        }
        let info = self.profiles.as_ref()?.read(cx).info()?;
        let name = self.shown.as_ref().unwrap_or(&info.chosen);
        let shown = all(info).find(|p| p.name == *name);
        shown.or(info.presets.first()).cloned()
    }

    fn is_preset(&self, cx: &App) -> bool {
        let profiles = self.profiles.as_ref().map(|p| p.read(cx));
        let presets = profiles.and_then(Profiles::info).map(|info| &info.presets);
        let name = self.kept_name(cx);
        presets.is_none_or(|all| all.iter().any(|p| Some(&p.name) == name.as_ref()))
    }

    /// Puts the shown profile's texts in the fields. A field in use, or with a text that is not
    /// kept yet or was refused, stays as it is.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut profile) = self.profile(cx).filter(|_| self.error.is_none()) else {
            return;
        };
        for line in LINES {
            let text = std::mem::take(line.of(&mut profile));
            let input = self.lines[line as usize].clone();
            if !self.is_typed(line, cx) && !input.focus_handle(cx).is_focused(window) {
                self.filled[line as usize].clone_from(&text);
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        let input = self.environment.clone();
        if !self.environment_is_typed(cx) && !input.focus_handle(cx).is_focused(window) {
            let text = environment_text(&profile.env);
            self.filled_environment.clone_from(&text);
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    /// Whether someone typed in the field since it was filled or kept.
    fn is_typed(&self, line: Line, cx: &App) -> bool {
        self.lines[line as usize].read(cx).value() != self.filled[line as usize]
    }

    fn environment_is_typed(&self, cx: &App) -> bool {
        self.environment.read(cx).value() != self.filled_environment
    }

    fn keep_line(&mut self, line: Line, cx: &mut Context<Self>) {
        let typed = self.lines[line as usize].read(cx).value().to_string();
        let text = typed.trim().to_string();
        self.filled[line as usize] = typed;
        self.apply(move |p| line.of(p).clone_from(&text), cx);
    }

    fn keep_environment(&mut self, cx: &mut Context<Self>) {
        let typed = self.environment.read(cx).value().to_string();
        let env = read_environment(&typed);
        self.filled_environment = typed;
        self.apply(move |p| p.env.clone_from(&env), cx);
    }

    /// Keeps what is typed in the fields.
    fn keep_typed(&mut self, cx: &mut Context<Self>) {
        for line in LINES {
            if self.is_typed(line, cx) {
                self.keep_line(line, cx);
            }
        }
        if self.environment_is_typed(cx) {
            self.keep_environment(cx);
        }
    }

    /// The window closes. Sends what the core does not have yet, in one request.
    fn keep_rest(&mut self, cx: &mut App) {
        let (Some(old), Some(profiles)) = (self.profile(cx), self.profiles.clone()) else {
            return;
        };
        let mut new = old.clone();
        for line in LINES {
            if self.is_typed(line, cx) {
                let text = self.lines[line as usize].read(cx).value();
                *line.of(&mut new) = text.trim().to_string();
            }
        }
        if self.environment_is_typed(cx) {
            new.env = read_environment(&self.environment.read(cx).value());
        }
        if (self.draft.is_some() || new != old) && !self.is_preset(cx) {
            let save = Request::SaveProfile {
                was: self.kept_name(cx),
                profile: new,
            };
            profiles.update(cx, |profiles, cx| profiles.send(save, cx).detach());
        }
    }

    /// The name that the core has the shown profile under. A new name counts once it is kept.
    fn kept_name(&self, cx: &App) -> Option<String> {
        let info = self.profiles.as_ref()?.read(cx).info()?;
        Some(self.shown.clone().unwrap_or_else(|| info.chosen.clone()))
    }

    /// Changes an option of the shown profile, after what is typed in the fields.
    fn change(&mut self, change: impl Fn(&mut LispProfile) + 'static, cx: &mut Context<Self>) {
        self.keep_typed(cx);
        self.apply(change, cx);
    }

    /// Changes the shown profile, and keeps it.
    fn apply(&mut self, change: impl Fn(&mut LispProfile) + 'static, cx: &mut Context<Self>) {
        let Some(old) = self.profile(cx).filter(|_| !self.is_preset(cx)) else {
            return;
        };
        let mut new = old.clone();
        change(&mut new);
        if new == old {
            return;
        }
        self.draft = Some(new);
        // The project's choice can change while this one still shows.
        self.shown = self.kept_name(cx);
        self.error = None;
        self.waiting += 1;
        let before = self.saving.take();
        self.saving = Some(cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let send = |this: &mut Self, cx: &mut Context<Self>| {
                let (name, profiles) = (this.shown.clone()?, this.profiles.clone()?);
                let info = profiles.read(cx).info()?;
                let mut profile = info.own.iter().find(|p| p.name == name)?.clone();
                change(&mut profile);
                let now = profile.name.clone();
                let was = Some(name);
                let save = Request::SaveProfile { was, profile };
                let sent = profiles.update(cx, |profiles, cx| profiles.send(save, cx));
                Some((now, sent))
            };
            let done = match this.update(cx, send) {
                Ok(Some((name, sent))) => sent.await.map(|()| Some(name)),
                _ => Ok(None),
            };
            this.update(cx, |this, cx| this.saved(done, cx)).ok();
        }));
        cx.notify();
    }

    fn saved(&mut self, done: Result<Option<String>, String>, cx: &mut Context<Self>) {
        self.waiting -= 1;
        match done {
            Ok(Some(name)) => self.shown = Some(name),
            Ok(None) => {}
            Err(message) => self.error = Some(message.into()),
        }
        if self.waiting == 0 {
            self.draft = None;
        }
        cx.notify();
    }

    /// Runs `then` when the changes so far are kept.
    fn settled(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.keep_typed(cx);
        let before = self.saving.take();
        self.saving = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            this.update_in(cx, |this, window, cx| then(this, window, cx))
                .ok();
        }));
    }

    fn show(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.settled(window, cx, move |this, window, cx| {
            this.turn_to(Some(name), window, cx)
        });
    }

    fn turn_to(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = name;
        self.error = None;
        // A text that was refused goes with the profile it was typed for.
        for (filled, input) in self.filled.iter_mut().zip(&self.lines) {
            *filled = input.read(cx).value().to_string();
        }
        self.fill(window, cx);
        cx.notify();
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settled(window, cx, |this, window, cx| {
            let (Some(profiles), Some(mut profile)) = (this.profiles.clone(), this.profile(cx))
            else {
                return;
            };
            let Some(name) = profiles
                .read(cx)
                .info()
                .map(|info| copy_name(&profile.name, info))
            else {
                return;
            };
            profile.name = name.clone();
            let add = Request::SaveProfile { was: None, profile };
            this.send_then(add, Some(name), window, cx);
        });
    }

    fn ask_to_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.kept_name(cx) else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete the profile {name}?"),
            Some("Projects that use it go back to Default. This cannot be undone."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| {
                    this.send_then(Request::DeleteProfile { name }, None, window, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Sends a request, and then shows the profile of this name, or the project's.
    fn send_then(
        &mut self,
        request: Request,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profiles) = &self.profiles else {
            return;
        };
        let sent = profiles.update(cx, |profiles, cx| profiles.send(request, cx));
        cx.spawn_in(window, async move |this, cx| {
            let done = sent.await;
            this.update_in(cx, |this, window, cx| match done {
                Ok(()) => this.turn_to(name, window, cx),
                Err(message) => {
                    this.error = Some(message.into());
                    cx.notify();
                }
            })
        })
        .detach_and_log_err(cx);
    }

    fn choose_program(&mut self, window: &Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return Ok(());
            };
            let Some(path) = paths.first().map(|p| p.display().to_string()) else {
                return Ok(());
            };
            this.update(cx, |this, cx| {
                this.change(move |p| p.program.clone_from(&path), cx)
            })
        })
        .detach_and_log_err(cx);
    }
}

/// What a menu shows for the values of an option.
fn menu(names: &[&'static str]) -> Vec<(SharedString, SharedString)> {
    let name = |name: &&'static str| (SharedString::from(*name), SharedString::from(*name));
    names.iter().map(name).collect()
}

/// An option of the shown profile that is one of a few values, which go by their names.
fn choice<T: Copy + PartialEq + 'static>(
    page: &Entity<ProfilesPage>,
    title: &'static str,
    about: &'static str,
    values: &'static [(&'static str, T)],
    field: fn(&mut LispProfile) -> &mut T,
) -> SettingItem {
    let names: Vec<_> = values.iter().map(|(name, _)| *name).collect();
    let (shown, changed) = (page.clone(), page.clone());
    let get = move |cx: &App| {
        let mut profile = shown.read(cx).profile(cx).unwrap_or_default();
        let now = *field(&mut profile);
        let named = values.iter().find(|(_, value)| *value == now);
        named.map_or("", |(name, _)| *name).into()
    };
    let set = move |name: SharedString, cx: &mut App| {
        if let Some(&(_, value)) = values.iter().find(|(n, _)| *n == name.as_ref()) {
            changed.update(cx, |page, cx| page.change(move |p| *field(p) = value, cx));
        }
    };
    let item = SettingItem::new(title, SettingField::dropdown(menu(&names), get, set));
    match about {
        "" => item,
        _ => item.description(about),
    }
}

const DEBUG_LEVELS: [(&str, Option<u8>); 5] = [
    ("As in Settings ▸ Lisp", None),
    ("0", Some(0)),
    ("1", Some(1)),
    ("2", Some(2)),
    ("3", Some(3)),
];

const LEVELS: [(&str, Option<u8>); 5] = [
    ("Lisp's own", None),
    ("0", Some(0)),
    ("1", Some(1)),
    ("2", Some(2)),
    ("3", Some(3)),
];

const INIT_FILE: [(&str, Option<bool>); 3] = [
    ("As in Settings ▸ Lisp", None),
    ("Load ~/.sbclrc", Some(true)),
    ("Do not load it", Some(false)),
];

const BREAK_ON: [(&str, BreakOn); 4] = [
    ("Only errors nothing handles", BreakOn::Nothing),
    ("Every error, handled or not", BreakOn::Errors),
    ("Warnings too", BreakOn::Warnings),
    ("Every error, and warnings", BreakOn::Both),
];

const SAME_LISP: &str = "As in Settings ▸ Lisp";

/// Chooses the Lisp. Its program goes with it, because one Lisp's program is not another's.
fn lisp_item(page: &Entity<ProfilesPage>) -> SettingItem {
    let (shown, changed) = (page.clone(), page.clone());
    let name = |lisp: Option<CommonLisp>| lisp.map_or(SAME_LISP, |lisp| lisp.runtime().name());
    let all = [None].into_iter().chain(COMMON_LISPS.map(Some));
    let names: Vec<_> = all.clone().map(name).collect();
    let get = move |cx: &App| {
        let profile = shown.read(cx).profile(cx);
        name(profile.and_then(|p| p.lisp)).into()
    };
    let set = move |chosen: SharedString, cx: &mut App| {
        let lisp = all.clone().find(|lisp| name(*lisp) == chosen.as_ref());
        if let Some(lisp) = lisp {
            changed.update(cx, |page, cx| {
                let change = move |profile: &mut LispProfile| {
                    if profile.lisp != lisp {
                        profile.lisp = lisp;
                        profile.program.clear();
                    }
                };
                page.change(change, cx)
            });
        }
    };
    SettingItem::new("Lisp", SettingField::dropdown(menu(&names), get, set))
}

fn number(
    page: &Entity<ProfilesPage>,
    title: &'static str,
    about: &'static str,
    (max, step): (f64, f64),
    field: fn(&mut LispProfile) -> &mut u32,
) -> SettingItem {
    let (shown, changed) = (page.clone(), page.clone());
    let get = move |cx: &App| {
        let mut profile = shown.read(cx).profile(cx).unwrap_or_default();
        *field(&mut profile) as f64
    };
    let set = move |number: f64, cx: &mut App| {
        changed.update(cx, |page, cx| {
            page.change(move |p| *field(p) = number as u32, cx)
        });
    };
    let options = NumberFieldOptions { min: 0., max, step };
    SettingItem::new(title, SettingField::number_input(options, get, set)).description(about)
}

fn text(page: &Entity<ProfilesPage>, title: &'static str, line: Line, cx: &App) -> SettingItem {
    let input = page.read(cx).lines[line as usize].clone();
    let field: SettingField<SharedString> = SettingField::render(move |options, _, _| {
        Input::new(&input)
            .small()
            .w_72()
            .disabled(options.is_disabled())
            .aria_label(line.label())
    });
    SettingItem::new(title, field)
}

fn program_item(page: &Entity<ProfilesPage>, lisp: CommonLisp, cx: &App) -> SettingItem {
    use gpui_kit::component::Disableable as _;
    let (input, page) = (
        page.read(cx).lines[Line::Program as usize].clone(),
        page.clone(),
    );
    let field: SettingField<SharedString> = SettingField::render(move |options, _, _| {
        let choose = page.clone();
        h_flex()
            .gap_2()
            .child(
                Input::new(&input)
                    .small()
                    .w_72()
                    .disabled(options.is_disabled())
                    .aria_label(Line::Program.label()),
            )
            .child(
                Button::new("choose-program")
                    .label("Choose…")
                    .accessibility_label("Choose the profile's program")
                    .small()
                    .disabled(options.is_disabled())
                    .on_click(move |_, window, cx| {
                        choose.update(cx, |page, cx| page.choose_program(window, cx));
                    }),
            )
    });
    SettingItem::new("Program", field).description(format!(
        "Leave it empty for the {} that Settings ▸ Lisp finds.",
        lisp.runtime().name()
    ))
}

fn environment_item(page: &Entity<ProfilesPage>, cx: &App) -> SettingItem {
    let input = page.read(cx).environment.clone();
    let field: SettingField<SharedString> = SettingField::render(move |options, _, _| {
        div().w_72().child(
            Textarea::new(&input)
                .small()
                .disabled(options.is_disabled())
                .aria_label("Profile's environment variables"),
        )
    });
    SettingItem::new("Environment", field).description(
        "One NAME=value on each line, for the session, startup images, clean tests and builds. \
         They are saved as plain text, so keep passwords and keys out.",
    )
}

/// Chooses which profile shows, and copies or deletes it.
fn profile_item(page: &Entity<ProfilesPage>, preset: bool, cx: &App) -> SettingItem {
    use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
    let this = page.read(cx);
    let profiles = this.profiles.as_ref().map(|p| p.read(cx));
    let info = profiles.and_then(Profiles::info);
    let names: Vec<String> = info
        .into_iter()
        .flat_map(all)
        .map(|p| p.name.clone())
        .collect();
    let shown = this.kept_name(cx).unwrap_or_default();
    let page = page.clone();
    let field: SettingField<SharedString> = SettingField::render(move |_, _, _| {
        let (names, now, show) = (names.clone(), shown.clone(), page.clone());
        let (copy, delete) = (page.clone(), page.clone());
        let choose = Button::new("shown-profile")
            .outline()
            .small()
            .label(shown.clone())
            .accessibility_label(format!("Profile: {shown}"))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                names.iter().fold(menu, |menu, name| {
                    let (show, turn_to) = (show.clone(), name.clone());
                    let item = PopupMenuItem::new(name.clone()).checked(*name == now);
                    menu.item(item.on_click(move |_, window, cx| {
                        let name = turn_to.clone();
                        show.update(cx, |page, cx| page.show(name, window, cx));
                    }))
                })
            });
        let copy = Button::new("copy-profile")
            .label("Copy")
            .small()
            .on_click(move |_, window, cx| copy.update(cx, |page, cx| page.copy(window, cx)));
        let delete = (!preset).then(|| {
            Button::new("delete-profile")
                .label("Delete…")
                .small()
                .danger()
                .on_click(move |_, window, cx| {
                    delete.update(cx, |page, cx| page.ask_to_delete(window, cx))
                })
        });
        h_flex().gap_2().child(choose).child(copy).children(delete)
    });
    SettingItem::new("Profile", field).description(if preset {
        "This one comes with ZParen and stays as it is. Copy it to make your own."
    } else {
        "Choose a profile for each project in the title bar."
    })
}

fn quiet(text: impl Into<SharedString>) -> SettingItem {
    let text = text.into();
    SettingItem::render(move |_, _, cx| {
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(text.clone())
    })
}

/// The Profiles page of Settings.
pub fn page(page: &Entity<ProfilesPage>, cx: &App) -> SettingPage {
    let pages = SettingPage::new("Profiles").icon(IconName::Settings2);
    let this = page.read(cx);
    let Some(profile) = this.profile(cx) else {
        return pages.group(SettingGroup::new().item(quiet("Loading…")));
    };
    let preset = this.is_preset(cx);
    let error = this.error.clone().map(|error| {
        SettingItem::render(move |_, _, cx| {
            v_flex()
                .id("profile-error")
                .role(Role::Alert)
                .aria_label(error.clone())
                .test_support()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(error.clone())
        })
    });
    let name = (!preset).then(|| text(page, "Name", Line::Name, cx));
    let chosen = SettingGroup::new()
        .item(profile_item(page, preset, cx))
        .items(name)
        .items(error);

    let sbcl = profile.lisp.is_none_or(|lisp| lisp == CommonLisp::Sbcl);
    let program = profile.lisp.map(|lisp| program_item(page, lisp, cx));
    let heap = number(
        page,
        "Heap in MB",
        "SBCL's dynamic space. 0 is as in Settings ▸ Lisp.",
        (1_048_576., 512.),
        |p| &mut p.heap_mb,
    );
    let init = choice(page, "Init file", "For SBCL.", &INIT_FILE, |p| {
        &mut p.load_userinit
    });
    let only_sbcl = [heap, init].into_iter().filter(|_| sbcl);
    let arguments = text(page, "Arguments", Line::Arguments, cx).description(match sbcl {
        true => {
            "More arguments for the session's Lisp, as in a shell, such as --control-stack-size \
             8MB for SBCL."
        }
        false => "More arguments for the session's Lisp, as in a shell.",
    });
    let lisp = [lisp_item(page)]
        .into_iter()
        .chain(program)
        .chain(only_sbcl)
        .chain([arguments, environment_item(page, cx)]);
    let compiler = [
        choice(
            page,
            "Debug level",
            "3 keeps locals and, in SBCL, stepping.",
            &DEBUG_LEVELS,
            |p| &mut p.levels.debug,
        ),
        choice(
            page,
            "Speed level",
            "At 3, SBCL also reports each place it could not optimize.",
            &LEVELS,
            |p| &mut p.levels.speed,
        ),
        choice(
            page,
            "Safety level",
            "0 leaves out checks, and a mistake can then crash Lisp.",
            &LEVELS,
            |p| &mut p.levels.safety,
        ),
        quiet(
            "For code compiled in the session. Compiled files are kept apart for each set of \
                 levels, so the first load after a change compiles again.",
        ),
    ];
    let debugger = [
        choice(
            page,
            "Stop at",
            "For code you run in the REPL. It takes effect at once. Style warnings never stop.",
            &BREAK_ON,
            |p| &mut p.break_on,
        ),
        number(
            page,
            "Most frames",
            "The most frames the debugger shows. 0 is 200.",
            (100_000., 50.),
            |p| &mut p.frames,
        ),
    ];
    let builds = [
        choice(
            page,
            "Build debug level",
            "These are for the program that Build makes, from the next build.",
            &LEVELS,
            |p| &mut p.build.levels.debug,
        ),
        choice(page, "Build speed level", "", &LEVELS, |p| {
            &mut p.build.levels.speed
        }),
        choice(page, "Build safety level", "", &LEVELS, |p| {
            &mut p.build.levels.safety
        }),
        text(page, "Build arguments", Line::BuildArguments, cx)
            .description("More arguments for the Lisp that builds."),
    ];
    let waits = this.profiles.as_ref().map(|p| p.read(cx));
    let waits = waits.is_some_and(Profiles::waits_for_restart);
    let restart = SettingGroup::new().item(SettingItem::render(move |_, _, cx| {
        let about = match waits {
            true => "Lisp started with other options than the project's profile has now.",
            false => "Lisp and compiler options apply the next time Lisp starts.",
        };
        h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(about),
            )
            .child(restart_button())
    }));
    let group = |title, items: &mut dyn Iterator<Item = SettingItem>| {
        let items = items.map(|item| item.disabled(preset));
        SettingGroup::new().title(title).items(items)
    };
    pages
        .group(chosen)
        .group(group("Lisp", &mut lisp.into_iter()))
        .group(group("Compiler", &mut compiler.into_iter()))
        .group(group("Debugger", &mut debugger.into_iter()))
        .group(group("Builds", &mut builds.into_iter()))
        .group(restart)
}

#[cfg(test)]
mod tests {
    use super::{environment_text, read_environment};

    #[test]
    fn environment_variables_are_lines() {
        let env = read_environment("A=1\n\n B =x=y \nC\n");
        let read: Vec<_> = env.iter().map(|v| (&*v.name, &*v.value)).collect();
        assert_eq!(read, [("A", "1"), ("B", "x=y "), ("C", "")]);
        assert_eq!(environment_text(&env), "A=1\nB=x=y \nC=");
    }
}
