//! The user's profiles: named sets of options for Lisp, its compiler, the debugger and builds.
//! The core keeps them and each project's choice. This is what the title bar, the palette and the
//! Settings window show of them.

use crate::core;
use crate::workspace::{LispProfiles as OpenProfiles, RestartLisp, UseProfile};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::*;
use zparen_core::profiles::{LispProfile, ProfilesInfo};
use zparen_core::project::ProjectLanguage;
use zparen_core::workbench::{AppEvent, Request, Response, SessionState, Status};

/// The profiles are not as they were.
pub struct Changed;

pub struct Profiles {
    /// None until the core answers.
    info: Option<ProfilesInfo>,
    /// The open project, if it is one that uses a profile, and whether its Lisp runs.
    project: Option<String>,
    running: bool,
}

impl EventEmitter<Changed> for Profiles {}

/// The profiles, for the Settings window.
struct Current(WeakEntity<Profiles>);

impl Global for Current {}

pub fn current(cx: &App) -> Option<Entity<Profiles>> {
    cx.try_global::<Current>()?.0.upgrade()
}

pub fn all(info: &ProfilesInfo) -> impl Iterator<Item = &LispProfile> {
    info.presets.iter().chain(&info.own)
}

/// A free name for a copy of the profile of this name.
pub fn copy_name(name: &str, info: &ProfilesInfo) -> String {
    let taken = |copy: &String| all(info).any(|p| p.name.to_lowercase() == copy.to_lowercase());
    let mut names = (1..).map(|n| match n {
        1 => format!("{name} copy"),
        _ => format!("{name} copy {n}"),
    });
    names.find(|copy| !taken(copy)).expect("one is free")
}

impl Profiles {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.set_global(Current(cx.weak_entity()));
        let mut profiles = Self {
            info: None,
            project: None,
            running: false,
        };
        profiles.refresh(cx);
        profiles
    }

    pub fn info(&self) -> Option<&ProfilesInfo> {
        self.info.as_ref()
    }

    /// The profiles that the open project can use, when one is open that uses any.
    pub fn of_project(&self) -> Option<&ProfilesInfo> {
        self.info.as_ref().filter(|_| self.project.is_some())
    }

    /// Whether the running Lisp started with other options than the next one will.
    pub fn waits_for_restart(&self) -> bool {
        self.running && self.info.as_ref().is_some_and(|info| info.restart)
    }

    pub fn app_event(&mut self, event: &AppEvent, cx: &mut Context<Self>) {
        let AppEvent::Status(Status { session, project }) = event else {
            return;
        };
        let common_lisp = project
            .as_ref()
            .filter(|p| p.language == ProjectLanguage::CommonLisp);
        let project = common_lisp.map(|p| p.root.clone());
        let running = matches!(session, SessionState::Ready { .. });
        if (&project, running) != (&self.project, self.running) {
            (self.project, self.running) = (project, running);
            self.refresh(cx);
            cx.notify();
        }
    }

    /// Asks the core again, after something else changed the options.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        // A Lisp that is too broken to start says so itself.
        self.send(Request::Profiles, cx).detach();
    }

    /// Sends a request that the core answers with the profiles.
    pub fn send(&mut self, request: Request, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let reply = core::request(request, cx);
        cx.spawn(async move |this, cx| {
            let info = match reply.await? {
                Response::Profiles(info) => info,
                other => return Err(format!("unexpected reply: {other:?}")),
            };
            this.update(cx, |this, cx| {
                if this.info.as_ref() != Some(&info) {
                    this.info = Some(info);
                    cx.emit(Changed);
                    cx.notify();
                }
            })
            .map_err(|e| e.to_string())
        })
    }

    /// The project's profile in the title bar, and the menu that changes it.
    pub fn render_button(&self) -> Option<AnyElement> {
        let info = self.of_project()?.clone();
        let restart = self.waits_for_restart();
        let (label, about) = if restart {
            (
                format!("{} · restart to apply", info.chosen),
                "Lisp started with other options. Restart it to use this profile's.",
            )
        } else {
            (
                info.chosen.clone(),
                "The profile: options for Lisp, its compiler, the debugger and builds",
            )
        };
        let button = Button::new("lisp-profile")
            .ghost()
            .xsmall()
            .accessibility_label(format!("Profile: {label}"))
            .label(label)
            .dropdown_caret(true)
            .tooltip(about)
            .dropdown_menu(move |menu, _, _| {
                let menu = all(&info).fold(menu.label("Profile for This Project"), |menu, p| {
                    let item = PopupMenuItem::new(p.name.clone())
                        .checked(p.name == info.chosen)
                        .action(Box::new(UseProfile(p.name.clone())));
                    menu.item(item)
                });
                let menu = menu.separator();
                let menu = match restart {
                    true => menu.menu("Restart Lisp to Apply", Box::new(RestartLisp)),
                    false => menu,
                };
                menu.menu("Edit Profiles…", Box::new(OpenProfiles))
            });
        Some(button.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::copy_name;
    use zparen_core::profiles::{LispProfile, ProfilesInfo, presets};

    #[test]
    fn a_copy_gets_a_name_that_is_free() {
        let named = |name: &str| LispProfile {
            name: name.into(),
            ..LispProfile::default()
        };
        let info = |own: &[&str]| ProfilesInfo {
            presets: presets(),
            own: own.iter().map(|name| named(name)).collect(),
            chosen: "Default".into(),
            restart: false,
        };
        assert_eq!(copy_name("Fast", &info(&[])), "Fast copy");
        let taken = info(&["fast Copy", "Fast copy 2"]);
        assert_eq!(copy_name("Fast", &taken), "Fast copy 3");
    }
}
