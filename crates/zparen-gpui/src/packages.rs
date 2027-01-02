//! The Packages panel of the sidebar: what the project depends on, where each part comes from
//! and in which version, and what each one needs in turn.

use crate::core;
use crate::systems::{Edit, Manifest, Pick, Systems, SystemsEvent};
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::PathBuf;
use zparen_core::catalogs::DepNode;
use zparen_core::workbench::{DepSource, Dependency, Request, Response, SystemInfo};

/// The versions that ocicl offers for one dependency.
struct Versions {
    of: String,
    /// None until ocicl answers.
    found: Option<Result<Vec<String>, String>>,
}

/// What each package needs.
#[derive(Default)]
struct Tree {
    /// None until the core answers. Then None when the Akku index cannot be reached.
    roots: Option<Option<Vec<DepNode>>>,
    /// The paths of the open nodes.
    open: HashSet<String>,
}

pub struct Packages {
    systems: Entity<Systems>,
    /// What `systems` had when this looked last.
    seen: (Option<PathBuf>, Vec<Dependency>),
    /// The system that gets a new dependency, when it is not the main one.
    target: Option<String>,
    versions: Option<Versions>,
    /// None while the list shows.
    tree: Option<Tree>,
    /// Where raco pkg installs from, in order.
    catalogs: Vec<String>,
    scroll: ScrollHandle,
    _systems: Subscription,
}

fn source(dependency: &Dependency) -> &'static str {
    match dependency.source {
        DepSource::Raco | DepSource::Akku if !dependency.installed => "not installed",
        DepSource::Ocicl => "ocicl",
        DepSource::Quicklisp => "Quicklisp",
        DepSource::Local => "local",
        DepSource::Missing => "missing",
        DepSource::Raco => "raco pkg",
        DepSource::Akku => "Akku",
    }
}

/// What the tooltip says of a dependency.
fn state(d: &Dependency) -> String {
    let wants = match d.source {
        _ if d.version.is_empty() => String::new(),
        DepSource::Raco => format!("info.rkt asks for {} or later", d.version),
        _ => format!("Akku.manifest asks for {}", d.version),
    };
    match d.source {
        DepSource::Raco | DepSource::Akku => {
            let has = match (d.installed, d.installed_version.as_str()) {
                (false, _) => "Not installed. Install installs it".to_string(),
                (true, "") => "Installed".into(),
                (true, version) => format!("Installed: {version}"),
            };
            match wants.as_str() {
                "" => has,
                wants => format!("{has}. {wants}"),
            }
        }
        DepSource::Missing => "Nothing provides it yet. Load fetches it if the manager can".into(),
        _ if d.loaded => "Loaded".into(),
        _ if d.installed => "Installed, not loaded".into(),
        _ => "Not downloaded yet".into(),
    }
}

/// The Racket release that a catalog is for, such as 8.13 in …/releases/8.13/catalog/.
fn catalog_release(url: &str) -> Option<&str> {
    let url = url.strip_suffix('/').unwrap_or(url);
    let (before, release) = url.strip_suffix("/catalog")?.rsplit_once('/')?;
    before.ends_with("/releases").then_some(release)
}

impl Packages {
    pub fn new(systems: Entity<Systems>, cx: &mut Context<Self>) -> Self {
        Self {
            _systems: cx.observe(&systems, |this, _, cx| this.follow(cx)),
            systems,
            seen: (None, Vec::new()),
            target: None,
            versions: None,
            tree: None,
            catalogs: Vec::new(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Takes in a change of the project or of its dependencies.
    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let systems = self.systems.read(cx);
        let root = systems.root();
        let other = self.seen.0.as_deref() != root;
        if !other && self.seen.1 == systems.dependencies() {
            return;
        }
        self.seen = (root.map(Into::into), systems.dependencies().to_vec());
        let racket = systems.manifest().is_some_and(|m| m.racket);
        if other {
            (self.target, self.versions, self.tree) = (None, None, None);
            self.catalogs.clear();
        }
        if racket {
            self.ask(Request::PackageCatalogs, cx, |this, reply| {
                if let Ok(Response::PackageCatalogs { catalogs }) = reply {
                    this.catalogs = catalogs;
                }
            });
        }
        if self.tree.is_some() {
            self.read_tree(cx);
        }
    }

    /// Asks the core for something of this project.
    fn ask(
        &self,
        request: Request,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<Response, String>) + 'static,
    ) {
        let root = self.seen.0.clone();
        let reply = core::request(request, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                if this.seen.0 == root {
                    done(this, reply);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn read_tree(&mut self, cx: &mut Context<Self>) {
        self.ask(Request::DependencyTree, cx, |this, reply| {
            let Some(tree) = &mut this.tree else { return };
            let roots = match reply {
                Ok(Response::DependencyTree { roots }) => roots,
                _ => None,
            };
            if tree.roots.is_none() {
                let names = roots.iter().flatten().map(|node| node.name.clone());
                tree.open = names.collect();
            }
            tree.roots = Some(roots);
        });
    }

    fn toggle_tree(&mut self, cx: &mut Context<Self>) {
        self.tree = match self.tree {
            Some(_) => None,
            None => Some(Tree::default()),
        };
        if self.tree.is_some() {
            self.read_tree(cx);
        }
        cx.notify();
    }

    fn toggle_versions(&mut self, name: String, cx: &mut Context<Self>) {
        if self.versions.take_if(|v| v.of == name).is_none() {
            let of = name.clone();
            self.versions = Some(Versions { of, found: None });
            let request = Request::DependencyVersions { name: name.clone() };
            self.ask(request, cx, move |this, reply| {
                if let Some(versions) = this.versions.as_mut().filter(|v| v.of == name) {
                    versions.found = Some(match reply {
                        Ok(Response::DependencyVersions { versions }) => Ok(versions),
                        Ok(_) => Err("ocicl did not answer.".into()),
                        Err(message) => Err(message),
                    });
                }
            });
        }
        cx.notify();
    }

    fn emit(&self, event: SystemsEvent, cx: &mut Context<Self>) {
        self.systems.update(cx, |_, cx| cx.emit(event));
    }

    fn ask_to_remove(
        &self,
        name: &str,
        detail: String,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = format!("Remove {name}?");
        let buttons = &["Remove", "Cancel"];
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), buttons, cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| this.emit(SystemsEvent::Edit(edit), cx))
                    .ok();
            }
        })
        .detach();
    }

    /// The system that gets a new dependency: the chosen one, or the one named as the project.
    fn target<'a>(&self, list: &'a [SystemInfo]) -> Option<&'a SystemInfo> {
        let named = |name: &str| list.iter().find(|s| s.name == name);
        let chosen = self.target.as_deref().and_then(named);
        chosen.or_else(|| main_system(self.seen.0.as_ref(), list))
    }

    /// Chooses the system that Add is for, when there are more than one.
    fn render_target(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let list = self.systems.read(cx).list();
        if list.len() < 2 {
            return None;
        }
        let names: Vec<String> = list.iter().map(|s| s.name.clone()).collect();
        let current = self.target(list)?.name.clone();
        let this = cx.weak_entity();
        Some(
            Button::new("target")
                .outline()
                .xsmall()
                .label(current.clone())
                .dropdown_caret(true)
                .tooltip("Add to this system")
                .dropdown_menu(move |menu, _, _| {
                    names.iter().fold(menu, |menu, name| {
                        let (this, chosen) = (this.clone(), name.clone());
                        menu.item(
                            PopupMenuItem::new(name.clone())
                                .checked(*name == current)
                                .on_click(move |_, _, cx| {
                                    let choose = |this: &mut Self, cx: &mut Context<Self>| {
                                        this.target = Some(chosen.clone());
                                        cx.notify();
                                    };
                                    this.update(cx, choose).ok();
                                }),
                        )
                    })
                }),
        )
    }

    fn render_bar(&self, manifest: Option<&Manifest>, cx: &mut Context<Self>) -> Div {
        let systems = self.systems.read(cx);
        let pick = match manifest {
            Some(manifest) => Some(Pick::Manifest(manifest.clone())),
            None => self.target(systems.list()).cloned().map(Pick::System),
        };
        let missing = systems.dependencies().iter().any(|d| !d.installed);
        let update = match systems.updates_one() {
            true => "Update every dependency to its latest release",
            false => "Update the Quicklisp dists",
        };
        let icon = |id, icon, about| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(Icon::new(icon))
                .tooltip(about)
        };
        let add = Button::new("add")
            .outline()
            .xsmall()
            .icon(IconName::Plus)
            .label("Add")
            .disabled(pick.is_none())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(pick) = pick.clone() {
                    this.emit(SystemsEvent::Pick(pick), cx);
                }
            }));
        let bar = h_flex()
            .flex_none()
            .flex_wrap()
            .gap_1()
            .px_2()
            .pb_1p5()
            .children(self.render_target(cx))
            .child(add);
        let bar = if manifest.is_some() {
            let about = match self.tree {
                Some(_) => "Show the list",
                None => "Show the tree of what each package needs",
            };
            bar.child(
                Button::new("install")
                    .outline()
                    .xsmall()
                    .icon(Icon::new(Icons::Download))
                    .label("Install")
                    .disabled(!missing)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.systems.update(cx, |systems, cx| systems.install(cx))
                    })),
            )
            .child(div().flex_1())
            .child(
                icon("tree", Icons::ListTree, about)
                    .selected(self.tree.is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_tree(cx))),
            )
        } else {
            bar.child(div().flex_1()).child(
                icon("update-all", Icons::CircleArrowUp, update).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.systems
                            .update(cx, |systems, cx| systems.update_all(cx))
                    },
                )),
            )
        };
        bar.child(icon("refresh", Icons::RefreshCw, "Refresh").on_click(
            cx.listener(|this, _, _, cx| {
                this.systems.update(cx, |systems, cx| systems.refresh(cx))
            }),
        ))
    }

    /// Warns when raco pkg takes packages from the catalog of another Racket.
    fn render_warning(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let (_, running) = self.systems.read(cx).runtime()?;
        let mut releases = self.catalogs.iter().filter_map(|url| catalog_release(url));
        let other = releases.find(|release| release != running)?;
        let theme = cx.theme();
        let catalogs = self.catalogs.join("\n");
        Some(
            v_flex()
                .id("catalog-warning")
                .flex_none()
                .gap_1()
                .mx_2()
                .mb_2()
                .p_2()
                .rounded(theme.radius)
                .bg(theme.warning.opacity(0.12))
                .text_xs()
                .child(div().font_semibold().child(format!("Packages come from the Racket {other} catalog.")))
                .child(format!(
                    "This is Racket {running}. A package from that catalog can be compiled for {other}, \
                     and then it cannot load. Racket's own settings name that catalog. To use the \
                     {running} catalog, run:"
                ))
                .child(div().font_family(theme.mono_font_family.clone()).child(format!(
                    "raco pkg config --set catalogs \
                     https://download.racket-lang.org/releases/{running}/catalog/ \"\""
                )))
                .tooltip(move |window, cx| {
                    let text = format!("raco pkg asks these catalogs, in order:\n{catalogs}");
                    Tooltip::new(text).build(window, cx)
                }),
        )
    }

    fn render_versions(&self, d: &Dependency, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let versions = self.versions.as_ref().filter(|v| v.of == d.name)?;
        let list = v_flex().pl_4().pt_1().items_start().text_xs();
        let said = |text: String| div().text_color(cx.theme().muted_foreground).child(text);
        Some(match &versions.found {
            None => list.child(said("Asking ocicl…".into())),
            Some(Err(message)) => list.child(said(message.clone())),
            Some(Ok(found)) if found.is_empty() => {
                list.child(said("ocicl lists no versions.".into()))
            }
            Some(Ok(found)) => list.children(found.iter().enumerate().map(|(ix, version)| {
                let pinned = *version == d.version;
                let (name, version) = (d.name.clone(), version.clone());
                let label = match pinned {
                    true => format!("{version} (pinned)"),
                    false => version.clone(),
                };
                Button::new(("version", ix))
                    .ghost()
                    .xsmall()
                    .label(label)
                    .selected(pinned)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.versions = None;
                        if !pinned {
                            this.systems.update(cx, |systems, cx| {
                                systems.pin(name.clone(), version.clone(), cx)
                            });
                        }
                        cx.notify();
                    }))
            })),
        })
    }

    fn render_dependency(
        &self,
        ix: usize,
        d: &Dependency,
        manifest: Option<&Manifest>,
        cx: &mut Context<Self>,
    ) -> Div {
        let systems = self.systems.read(cx);
        let (pins, updates) = (systems.pins(), systems.updates_one());
        let list = systems.list();
        let users = list.iter().filter(|s| s.depends_on.contains(&d.name));
        let users: Vec<&str> = users.map(|s| s.name.as_str()).collect();
        let main = main_system(self.seen.0.as_ref(), list).map(|s| s.name.as_str());
        let by_others = !users.is_empty() && users.as_slice() != main.as_slice();
        let used_by = by_others.then(|| format!("used by {}", users.join(", ")));
        let (detail, edit) = match manifest {
            Some(manifest) => (
                format!(
                    "It goes from {}. It stays installed, for other projects.",
                    manifest.name()
                ),
                Edit::RemovePackage(d.name.clone()),
            ),
            None => {
                let pin = if pins { ", and from ocicl.csv" } else { "" };
                (
                    format!("It goes from {}{pin}.", users.join(", ")),
                    Edit::RemoveFromAll(d.name.clone()),
                )
            }
        };
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let color = match manifest {
            Some(_) if d.installed && d.problem.is_empty() => theme.success,
            Some(_) => danger,
            None if d.loaded => theme.success,
            None if d.source == DepSource::Missing => danger,
            None => muted.opacity(0.5),
        };
        let about = match d.problem.as_str() {
            "" => state(d),
            problem => problem.into(),
        };
        let version = match (
            d.installed,
            d.installed_version.as_str(),
            d.version.as_str(),
        ) {
            (true, installed, _) if !installed.is_empty() => installed.to_string(),
            (_, _, "") => "no version".into(),
            (_, _, asked) => asked.into(),
        };
        let icon = |id: &'static str, icon: Icon, about: String| {
            Button::new((id, ix))
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(about)
        };
        let name = d.name.clone();
        let updated = d.name.clone();
        let versions = d.name.clone();
        let removed = d.name.clone();
        let open = self.versions.as_ref().is_some_and(|v| v.of == d.name);
        let actions = h_flex()
            .flex_none()
            .when(
                manifest.is_none() && (updates || d.source == DepSource::Ocicl),
                |row| {
                    let about = format!("Update {name} to its latest release");
                    row.child(
                        icon("update", Icon::new(Icons::CircleArrowUp), about).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.systems.update(cx, |systems, cx| {
                                    systems.update_one(updated.clone(), cx)
                                })
                            }),
                        ),
                    )
                },
            )
            .when(manifest.is_none() && pins, |row| {
                let chevron = match open {
                    true => IconName::ChevronDown,
                    false => IconName::ChevronRight,
                };
                let about = format!("Choose the version of {name}");
                row.child(icon("versions", Icon::new(chevron), about).on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_versions(versions.clone(), cx)),
                ))
            })
            .child(
                icon(
                    "remove",
                    Icon::new(IconName::Close),
                    format!("Remove {name}"),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ask_to_remove(&removed, detail.clone(), edit.clone(), window, cx)
                })),
            );
        v_flex()
            .px_2()
            .py_1()
            .child(
                h_flex()
                    .gap_1p5()
                    .text_sm()
                    .child(
                        div()
                            .id(("state", ix))
                            .flex_none()
                            .size_1p5()
                            .rounded_full()
                            .bg(color)
                            .tooltip(move |window, cx| {
                                Tooltip::new(about.clone()).build(window, cx)
                            }),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(d.name.clone()))
                    .child(actions),
            )
            .child(
                div()
                    .pl_3()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("{version} · {}", source(d)))
                    .children(used_by),
            )
            .when(!d.problem.is_empty(), |row| {
                row.child(
                    div()
                        .pl_3()
                        .text_xs()
                        .text_color(danger)
                        .child(d.problem.clone()),
                )
            })
            .children(self.render_versions(d, cx))
    }

    fn render_tree(&self, tree: &Tree, racket: bool, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let note = |text: &'static str| div().px_2().py_1().text_xs().text_color(muted).child(text);
        let roots = match &tree.roots {
            None => return note("Reading what each package needs…"),
            Some(None) => {
                return note("The Akku index cannot be reached, so the tree cannot show.");
            }
            Some(Some(roots)) => roots,
        };
        let about = match racket {
            true => {
                "From each installed package's info.rkt. A package that is not installed shows \
                 nothing under it."
            }
            false => "From the Akku index, at each package's latest version.",
        };
        let mut rows = Vec::new();
        let nodes = |nodes: &[DepNode], path: &str, depth: usize| -> Vec<_> {
            let row = |node: &DepNode| (format!("{path}/{}", node.name), depth, node.clone());
            nodes.iter().rev().map(row).collect()
        };
        let mut left = nodes(roots, "", 0);
        // The paths of the roots have no slash before them in `open`.
        while let Some((path, depth, node)) = left.pop() {
            let open = tree.open.contains(path.trim_start_matches('/'));
            if open {
                left.extend(nodes(&node.children, &path, depth + 1));
            }
            rows.push(self.render_node(rows.len(), path, depth, open, &node, cx));
        }
        v_flex().child(note(about)).children(rows)
    }

    fn render_node(
        &self,
        ix: usize,
        path: String,
        depth: usize,
        open: bool,
        node: &DepNode,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let color = if node.installed {
            theme.success
        } else {
            theme.danger
        };
        let (chevron, verb) = match open {
            true => (IconName::ChevronDown, "Hide"),
            false => (IconName::ChevronRight, "Show"),
        };
        let toggle = Button::new(("node", ix))
            .ghost()
            .xsmall()
            .icon(chevron)
            .tooltip(format!("{verb} what {} needs", node.name))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(tree) = &mut this.tree {
                    let path = path.trim_start_matches('/');
                    if !tree.open.remove(path) {
                        tree.open.insert(path.into());
                    }
                    cx.notify();
                }
            }));
        h_flex()
            .h_6()
            .gap_1p5()
            .pl(px(8.) + px(14.) * depth)
            .pr_2()
            .text_sm()
            .child(
                div()
                    .flex_none()
                    .w_5()
                    .when(!node.children.is_empty(), |slot| slot.child(toggle)),
            )
            .child(div().flex_none().size_1p5().rounded_full().bg(color))
            .child(div().min_w_0().truncate().child(node.name.clone()))
            .when(node.repeated, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("shown above"),
                )
            })
    }
}

fn main_system<'a>(root: Option<&PathBuf>, list: &'a [SystemInfo]) -> Option<&'a SystemInfo> {
    let project = root.and_then(|root| root.file_name());
    let named = |s: &&SystemInfo| project.is_some_and(|name| *name == *s.name);
    list.iter().find(named).or(list.first())
}

impl Render for Packages {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let systems = self.systems.read(cx);
        let manifest = systems.manifest();
        let runtime = systems
            .runtime()
            .map(|(name, version)| format!("{name} {version}"));
        let empty = match &manifest {
            Some(manifest) => format!("{} lists no packages yet. Add one.", manifest.name()),
            None => {
                let next = match systems.pins() {
                    true => "ocicl pins its version in ocicl.csv",
                    false => "Quicklisp fetches it as it loads",
                };
                format!("No dependencies yet. Add one, and {next}.")
            }
        };
        let dependencies = systems.dependencies().to_vec();
        let muted = cx.theme().muted_foreground;
        let racket = manifest.as_ref().is_some_and(|m| m.racket);
        let list = match &self.tree {
            _ if dependencies.is_empty() => {
                div().px_2().py_1().text_sm().text_color(muted).child(empty)
            }
            Some(tree) => self.render_tree(tree, racket, cx),
            None => {
                let rows: Vec<_> = dependencies
                    .iter()
                    .enumerate()
                    .map(|(ix, d)| self.render_dependency(ix, d, manifest.as_ref(), cx))
                    .collect();
                v_flex().children(rows)
            }
        };
        v_flex()
            .size_full()
            .child(self.render_bar(manifest.as_ref(), cx))
            .children(runtime.map(|runtime| {
                div()
                    .flex_none()
                    .px_2()
                    .pb_1()
                    .text_xs()
                    .text_color(muted)
                    .child(runtime)
            }))
            .children(self.render_warning(cx).filter(|_| racket))
            .child(
                div()
                    .id("packages")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .child(list),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::catalog_release;

    #[test]
    fn a_catalog_says_its_release() {
        let of = |url| catalog_release(url);
        let url = "https://download.racket-lang.org/releases/8.13/catalog/";
        assert_eq!(of(url), Some("8.13"));
        assert_eq!(of(url.trim_end_matches('/')), Some("8.13"));
        assert_eq!(of("https://pkgs.racket-lang.org"), None);
        assert_eq!(of("https://example.org/8.13/catalog/"), None);
        assert_eq!(of(""), None);
    }
}
