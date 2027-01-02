//! Making, renaming and trashing files in the file tree, and what follows a file that moved.

use super::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

/// The tree's row for a file or folder that has no name yet. No path has this id.
const UNNAMED: &str = "\0";

/// What the name is for.
#[derive(Clone, PartialEq)]
pub(super) enum Naming {
    /// A new file in this folder.
    File(String),
    /// A new folder in this folder.
    Folder(String),
    /// Another name for this path.
    Rename(String),
}

/// The box in the file tree that asks for a name.
pub(super) struct NameBox {
    naming: Naming,
    input: Entity<InputState>,
    _events: Subscription,
}

impl NameBox {
    /// The input, if `row` of the tree is the one that asks for a name.
    pub fn input_of(&self, row: &str) -> Option<&Entity<InputState>> {
        let asks = match &self.naming {
            Naming::Rename(path) => path == row,
            _ => row == UNNAMED,
        };
        asks.then_some(&self.input)
    }

    /// The row to add at the top of `folder`.
    pub fn row_in(&self, folder: &str) -> Option<TreeItem> {
        let (inside, is_folder) = match &self.naming {
            Naming::File(inside) => (inside, false),
            Naming::Folder(inside) => (inside, true),
            Naming::Rename(_) => return None,
        };
        (inside == folder).then(|| TreeItem::new(UNNAMED, "").folder(is_folder))
    }
}

/// Where `path` is now that `from` became `to`, if it was `from` or in it.
pub(super) fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.into()
    } else {
        to.join(rest)
    })
}

/// The part of a file's name that a new name replaces: all but the extension.
fn stem(name: &str) -> usize {
    name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len())
}

fn parent_of(path: &str) -> String {
    let parent = Path::new(path).parent();
    parent.map_or(String::new(), |p| p.display().to_string())
}

impl Workspace {
    fn root(&self) -> Option<String> {
        self.project.as_ref().map(|p| p.display().to_string())
    }

    pub(super) fn ask_name(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let name = match &naming {
            Naming::File(_) => ".lisp".to_string(),
            Naming::Folder(_) => String::new(),
            Naming::Rename(path) => Path::new(path)
                .file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned()),
        };
        if let Naming::File(folder) | Naming::Folder(folder) = &naming
            && Some(folder) != self.root().as_ref()
        {
            self.expanded.insert(folder.clone());
            self.read_folder(folder.clone(), cx);
        }
        let end = stem(&name);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(0..end, cx);
        });
        let _events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.finish_naming(window, cx),
            InputEvent::Blur => {
                this.stop_naming(cx);
            }
            _ => {}
        });
        self.naming = Some(NameBox {
            naming,
            input,
            _events,
        });
        self.show_folders(cx);
        self.tree.update(cx, |tree, _| {
            if let Some(row) = tree.index_of(&UNNAMED.into()) {
                tree.scroll_to_item(row, ScrollStrategy::Nearest);
            }
        });
    }

    fn stop_naming(&mut self, cx: &mut Context<Self>) -> Option<NameBox> {
        let asked = self.naming.take()?;
        self.show_folders(cx);
        cx.notify();
        Some(asked)
    }

    pub(super) fn cancel_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_naming(cx);
        self.focus_active(window, cx);
    }

    fn finish_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.stop_naming(cx) else {
            return;
        };
        self.focus_active(window, cx);
        let name = asked.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        // Not `Path::join`, which would leave the folder for a name that starts with `/`.
        let (request, folder, path) = match asked.naming {
            Naming::File(folder) => {
                let path = format!("{folder}/{name}");
                (Request::CreateFile { path: path.clone() }, folder, path)
            }
            Naming::Folder(folder) => {
                let path = format!("{folder}/{name}");
                (Request::CreateDir { path: path.clone() }, folder, path)
            }
            Naming::Rename(from) => {
                let folder = parent_of(&from);
                let to = format!("{folder}/{name}");
                if to != from {
                    self.rename_path(from, to, window, cx);
                }
                return;
            }
        };
        let opens = matches!(request, Request::CreateFile { .. });
        let reply = core::request(request, cx);
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            this.update_in(cx, |this, window, cx| match reply {
                Ok(_) => {
                    this.read_folder(folder, cx);
                    if opens {
                        this.open_file(path.into(), window, cx);
                    }
                }
                Err(message) => this.fail(message, cx),
            })
        })
        .detach_and_log_err(cx);
    }

    fn rename_path(
        &mut self,
        from: String,
        to: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = Request::RenamePath {
            from: from.clone(),
            to: to.clone(),
        };
        let reply = core::request(request, cx);
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            this.update_in(cx, |this, window, cx| match reply {
                Ok(_) => this.path_moved(Path::new(&from), Path::new(&to), window, cx),
                Err(message) => this.fail(message, cx),
            })
        })
        .detach_and_log_err(cx);
    }

    /// Carries over all that is known of the file or the folder `from`, which is now `to`.
    fn path_moved(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let place = |path: &PathBuf| moved(path, from, to).unwrap_or_else(|| path.clone());
        self.previews = self.previews.iter().map(place).collect();
        for (path, _) in self.jumps.back.iter_mut().chain(&mut self.jumps.forward) {
            *path = place(path);
        }
        self.checks.moved(place);
        self.problems
            .update(cx, |problems, cx| problems.moved(place, cx));

        let mut other_language = Vec::new();
        for tab in &mut self.tabs {
            let Some(path) = moved(&tab.path, from, to) else {
                continue;
            };
            tab.path = path;
            // The watcher may have told of the old name first.
            if tab.conflict == Some(Conflict::Deleted) {
                tab.conflict = None;
                tab.changed = tab.edits.text() != tab.saved;
            }
            if Dialect::of(&tab.path) != tab.dialect {
                other_language.push(tab.editor.entity_id());
            }
        }
        self.breakpoints_moved(from, to, cx);
        self.reopen(other_language, window, cx);

        let folder = |path: &String| place(&PathBuf::from(path)).display().to_string();
        self.expanded = self.expanded.iter().map(folder).collect();
        self.folders
            .retain(|path, _| moved(Path::new(path), from, to).is_none());
        let unread = self
            .expanded
            .iter()
            .filter(|p| !self.folders.contains_key(*p));
        let old = parent_of(&from.display().to_string());
        let new = parent_of(&to.display().to_string());
        for folder in unread.cloned().chain([old, new]).collect::<BTreeSet<_>>() {
            if Path::new(&folder).is_dir() {
                self.read_folder(folder, cx);
            }
        }
        self.panes_changed(cx);
    }

    /// Opens files again whose new name makes them another language, with their edits.
    fn reopen(&mut self, keys: Vec<EntityId>, window: &mut Window, cx: &mut Context<Self>) {
        if keys.is_empty() {
            return;
        }
        let (shown, focused) = (self.active, self.panes.focused());
        let shown = self.tabs.get(shown).map(|t| t.path.clone());
        // A pane goes with its last tab, so all are looked up first.
        let mut files = Vec::new();
        for key in &keys {
            if let (Some(ix), Some(pane)) = (self.position(*key), self.panes.of(*key)) {
                let tab = &self.tabs[ix];
                let text = tab.edits.text().to_string();
                files.push((pane, tab.path.clone(), tab.saved.clone(), text));
            }
        }
        files.sort_by_key(|file| file.0);
        for key in keys {
            self.drop_tab(key, cx);
        }
        for (pane, path, saved, text) in files {
            if Dialect::of(&path).is_none() {
                self.problems
                    .update(cx, |problems, cx| problems.gone(|p| p == path, cx));
            }
            let twin = !self.tabs_of(&path).is_empty();
            self.add_tab_in(pane, path, saved.clone(), window, cx);
            if !twin && text != saved {
                let editor = self.tabs[self.active].editor.clone();
                edits::set_text(&editor, &text, window, cx);
                self.follow_editor(&editor, By::Command, window, cx);
            }
        }
        self.panes.focus(focused);
        self.panes_changed(cx);
        let open = shown.map_or(Vec::new(), |path| self.tabs_of(&path));
        let here = |ix: &&usize| self.panes.of(self.tabs[**ix].editor.entity_id()) == Some(focused);
        if let Some(ix) = open.iter().find(here) {
            self.show_tab(*ix, window, cx);
        }
    }

    fn ask_trash(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = Path::new(&path).file_name().unwrap_or_default();
        let detail = if Path::new(&path).is_dir() {
            "The folder and everything in it move to the Trash."
        } else if cfg!(target_os = "macos") {
            "You can restore it from the Trash in Finder."
        } else {
            "You can restore it from the Trash."
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Move {} to the Trash?", name.to_string_lossy()),
            Some(detail),
            &["Move to Trash", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return Ok(());
            }
            let request = Request::TrashPath { path: path.clone() };
            let reply = this.update(cx, |_, cx| core::request(request, cx))?.await;
            this.update_in(cx, |this, window, cx| match reply {
                Ok(_) => this.path_gone(&path, window, cx),
                Err(message) => this.fail(message, cx),
            })
        })
        .detach_and_log_err(cx);
    }

    fn path_gone(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let gone = |p: &Path| p.starts_with(path);
        let tabs = self.tabs.iter().filter(|t| gone(&t.path));
        for key in tabs.map(|t| t.editor.entity_id()).collect::<Vec<_>>() {
            self.drop_tab(key, cx);
        }
        self.problems
            .update(cx, |problems, cx| problems.gone(gone, cx));
        self.expanded.retain(|p| !gone(Path::new(p)));
        self.folders.retain(|p, _| !gone(Path::new(p)));
        self.read_folder(parent_of(path), cx);
        self.focus_active(window, cx);
    }

    fn read_folders_again(&mut self, cx: &mut Context<Self>) {
        let folders = self.expanded.iter().cloned().chain(self.root());
        for folder in folders.collect::<Vec<_>>() {
            self.read_folder(folder, cx);
        }
    }

    /// The buttons over the file tree.
    pub(super) fn render_file_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id, icon, tip| Button::new(id).ghost().xsmall().icon(icon).tooltip(tip);
        let new = |naming: fn(String) -> Naming| {
            cx.listener(move |this, _, window, cx| {
                if let Some(root) = this.root() {
                    this.ask_name(naming(root), window, cx);
                }
            })
        };
        h_flex()
            .flex_none()
            .child(
                button(
                    "new-file",
                    Icon::new(gpui_kit::assets::IconName::FilePlus),
                    "New file",
                )
                .on_click(new(Naming::File)),
            )
            .child(
                button(
                    "new-folder",
                    Icon::new(gpui_kit::assets::IconName::FolderPlus),
                    "New folder",
                )
                .on_click(new(Naming::Folder)),
            )
            .child(
                button(
                    "refresh-files",
                    Icon::new(gpui_kit::assets::IconName::RefreshCw),
                    "Refresh",
                )
                .on_click(cx.listener(|this, _, _, cx| this.read_folders_again(cx))),
            )
    }
}

/// The menu for `target` in the file tree, a path and whether it is a folder, or for the
/// space under the files.
pub(super) fn file_menu(
    workspace: &Entity<Workspace>,
    target: Option<(String, bool)>,
    menu: PopupMenu,
    cx: &App,
) -> PopupMenu {
    let this = workspace.read(cx);
    let Some(root) = this.root() else { return menu };
    if target.as_ref().is_some_and(|(path, _)| path == UNNAMED) {
        return menu;
    }
    let folder = match &target {
        Some((path, true)) => path.clone(),
        Some((path, false)) => parent_of(path),
        None => root,
    };
    let name = |label: &'static str, naming: Naming| {
        let workspace = workspace.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let (workspace, naming) = (workspace.clone(), naming.clone());
            // The menu gives back the focus as it closes, and the box must have it.
            window.defer(cx, move |window, cx| {
                workspace.update(cx, |this, cx| this.ask_name(naming, window, cx));
            });
        })
    };
    let menu = menu
        .item(name("New File…", Naming::File(folder.clone())))
        .item(name("New Folder…", Naming::Folder(folder)));
    let Some((path, _)) = target else { return menu };
    let reveal = if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else {
        "Show in Folder"
    };
    let (shown, copied, trashed) = (path.clone(), path.clone(), path.clone());
    let workspace = workspace.clone();
    menu.separator()
        .item(name("Rename…", Naming::Rename(path)))
        .item(
            PopupMenuItem::new(reveal).on_click(move |_, _, cx| cx.reveal_path(Path::new(&shown))),
        )
        .item(PopupMenuItem::new("Copy Path").on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
        }))
        .separator()
        .item(
            PopupMenuItem::new("Move to Trash").on_click(move |_, window, cx| {
                workspace.update(cx, |this, cx| this.ask_trash(trashed.clone(), window, cx))
            }),
        )
}

/// The box for a name, in a row of the tree.
pub(super) fn render_name(
    workspace: &Entity<Workspace>,
    input: &Entity<InputState>,
) -> impl IntoElement + use<> {
    let workspace = workspace.clone();
    div()
        .flex_1()
        .min_w_0()
        // A click in the box is not one on the row.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_action(move |_: &Escape, window, cx| {
            cx.stop_propagation();
            workspace.update(cx, |this, cx| this.cancel_naming(window, cx));
        })
        .child(Input::new(input).xsmall().aria_label("Name"))
}

#[cfg(test)]
mod tests {
    use super::{Path, PathBuf, moved, stem};

    #[test]
    fn what_is_in_a_folder_moves_with_it() {
        let to = |path| moved(Path::new(path), Path::new("/p/src"), Path::new("/p/lib"));
        assert_eq!(to("/p/src"), Some(PathBuf::from("/p/lib")));
        assert_eq!(to("/p/src/a/b.lisp"), Some("/p/lib/a/b.lisp".into()));
        assert_eq!(to("/p/src-old/a.lisp"), None);
        assert_eq!(to("/p"), None);
        let file = to("/p/src").unwrap().display().to_string();
        assert!(!file.ends_with('/'));
    }

    #[test]
    fn a_new_name_keeps_the_extension() {
        assert_eq!(stem("util.lisp"), 4);
        assert_eq!(stem("a.b.lisp"), 3);
        assert_eq!(stem("Makefile"), 8);
        assert_eq!(stem(".lisp"), 5);
        assert_eq!(stem(""), 0);
    }
}
