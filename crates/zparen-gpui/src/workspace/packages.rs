//! Adds and removes dependencies: the box that finds one, and the change of the files that list them.

use super::*;
use crate::manifest;
use crate::package_picker::{PackagePicker, Picked};
use crate::systems::{Edit, Pick};
use zparen_core::workbench::SystemInfo;

/// One change of a file. None when the file has no form to change.
type Change = Box<dyn Fn(&str) -> Option<String>>;

impl Workspace {
    pub(super) fn show_packages(
        &mut self,
        _: &ShowPackages,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.systems.read(cx).has_dependencies() {
            self.show_sidebar(Sidebar::Packages, cx);
        }
    }

    pub(super) fn install_dependencies(
        &mut self,
        _: &InstallDependencies,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.systems.update(cx, |systems, cx| systems.install(cx));
    }

    pub(super) fn pick_dependency(
        &mut self,
        pick: &Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.new(|cx| PackagePicker::new(pick.clone(), window, cx));
        let events = cx.subscribe_in(&picker, window, |this, _, Picked(edit), window, cx| {
            this.close_overlay(window, cx);
            this.edit_dependencies(edit.clone(), window, cx);
        });
        self.open_overlay(picker, None, Some(events), window, cx);
    }

    /// The files that `edit` changes, how, and what to say when one has no form to change.
    fn changes_of(&self, edit: &Edit, cx: &App) -> Vec<(PathBuf, Change, String)> {
        let systems = self.systems.read(cx);
        let of_system = |system: &SystemInfo, change: Change| {
            let file = PathBuf::from(&system.file);
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let why = format!(
                "{name} does not define {} in a form ZParen can edit.",
                system.name
            );
            (file, change, why)
        };
        let remove = |system: &SystemInfo, dep: &str| {
            let (name, dep) = (system.name.clone(), dep.to_string());
            of_system(
                system,
                Box::new(move |text| manifest::remove_dependency(text, &name, &dep)),
            )
        };
        let of_manifest = |change: fn(&str, bool, &Edit) -> Option<String>| {
            let edit = edit.clone();
            let list = systems.manifest().into_iter();
            list.map(|manifest| {
                let why = format!("{} has no form ZParen can edit.", manifest.name());
                let edit = edit.clone();
                let change: Change = Box::new(move |text| change(text, manifest.racket, &edit));
                (manifest.path, change, why)
            })
            .collect()
        };
        match edit {
            Edit::Add { system, dep } => {
                let (name, dep) = (system.name.clone(), dep.clone());
                vec![of_system(
                    system,
                    Box::new(move |text| manifest::add_dependency(text, &name, &dep)),
                )]
            }
            Edit::Remove { system, dep } => vec![remove(system, dep)],
            Edit::RemoveFromAll(dep) => {
                let users = systems.list().iter();
                let users = users.filter(|s| s.depends_on.contains(dep));
                users.map(|system| remove(system, dep)).collect()
            }
            Edit::AddPackage { .. } => of_manifest(|text, racket, edit| {
                let Edit::AddPackage {
                    name,
                    version,
                    list,
                } = edit
                else {
                    return None;
                };
                manifest::add_package(text, racket, name, version, *list)
            }),
            Edit::RemovePackage(_) => of_manifest(|text, racket, edit| {
                let Edit::RemovePackage(name) = edit else {
                    return None;
                };
                Some(manifest::remove_package(text, racket, name))
            }),
        }
    }

    pub(super) fn edit_dependencies(
        &mut self,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changes = self.changes_of(&edit, cx);
        let root = self.project.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut done = Ok(());
            for (path, change, why) in &changes {
                done = rewrite(&this, path, change, why, cx).await;
                if done.is_err() {
                    break;
                }
            }
            this.update(cx, |this, cx| {
                if this.project != root {
                    return;
                }
                match done {
                    Ok(()) => this
                        .systems
                        .update(cx, |systems, cx| systems.edited(&edit, cx)),
                    Err(why) => this.fail(why, cx),
                }
            })
        })
        .detach_and_log_err(cx);
    }
}

/// Changes a file and writes it. An open file shows the change, where undo takes it back, and
/// is saved with its other edits.
async fn rewrite(
    this: &WeakEntity<Workspace>,
    path: &Path,
    change: &Change,
    why: &str,
    cx: &mut AsyncWindowContext,
) -> Result<(), String> {
    let gone = |_| "The window is closed.".to_string();
    let read = Workspace::content_of(this, path, cx).await;
    let read = read.ok_or_else(|| format!("Cannot read {}.", path.display()))?;
    let text = change(&read).ok_or(why)?;
    if text == read {
        return Ok(());
    }
    let show = |this: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
        let tab = this.tabs.iter().find(|t| t.path == path);
        let Some(editor) = tab.map(|t| t.editor.clone()) else {
            return Some(text);
        };
        // The user may have typed since.
        let text = change(&editor.read(cx).value())?;
        edits::set_text(&editor, &text, window, cx);
        this.follow_editor(&editor, By::Command, window, cx);
        Some(text)
    };
    let text = this.update_in(cx, show).map_err(gone)?.ok_or(why)?;
    let write = Request::WriteFile {
        path: path.display().to_string(),
        content: text.clone(),
    };
    let written = this.update(cx, |_, cx| core::request(write, cx));
    written.map_err(gone)?.await?;
    let saved = |this: &mut Workspace, cx: &mut Context<Workspace>| {
        this.saved_as(path, &text);
        cx.notify();
    };
    this.update(cx, saved).map_err(gone)
}
