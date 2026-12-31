//! Going to places: definitions, references, search results, and back.

use super::*;
use gpui_kit::base::input::ShowDocumentHandler;

impl Workspace {
    /// The file being edited and the cursor in it.
    pub(super) fn here(&self, cx: &App) -> Option<(PathBuf, usize)> {
        let tab = self.tabs.get(self.active)?;
        Some((tab.path.clone(), tab.editor.read(cx).cursor()))
    }

    /// Goes to a place, and remembers this one for Back.
    pub(super) fn go_to(
        &mut self,
        path: PathBuf,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            if !Self::jump(&this, path.clone(), place, cx).await {
                let message = format!("Could not open {}", path.display());
                this.update(cx, |this, cx| this.fail(message, cx)).ok();
            }
        })
        .detach();
    }

    /// Shows `place` in the file at `path`. False, with nothing changed, when it cannot be read.
    pub(super) async fn jump(
        this: &WeakEntity<Self>,
        path: PathBuf,
        place: Place,
        cx: &mut AsyncWindowContext,
    ) -> bool {
        let Some(content) = Self::content_of(this, &path, cx).await else {
            return false;
        };
        this.update_in(cx, |this, window, cx| {
            this.remember_place(cx);
            this.add_tab(path, content, window, cx);
            this.reveal(|text| place.byte(text), window, cx);
        })
        .is_ok()
    }

    /// Keeps the place to come back to before a jump.
    pub(super) fn remember_place(&mut self, cx: &App) {
        if let Some(from) = self.here(cx) {
            self.jumps.back.push(from);
            let extra = self.jumps.back.len().saturating_sub(MAX_JUMPS);
            self.jumps.back.drain(..extra);
        }
        self.jumps.forward.clear();
    }

    /// The text of the file at `path`: the open one's as edited, or the one on disk.
    pub(super) async fn content_of(
        this: &WeakEntity<Self>,
        path: &Path,
        cx: &mut AsyncWindowContext,
    ) -> Option<String> {
        let open = |this: &mut Self, cx: &mut Context<Self>| {
            let tab = this.tabs.iter().find(|t| t.path == path)?;
            Some(tab.editor.read(cx).value().to_string())
        };
        if let Some(text) = this.update(cx, open).ok()? {
            return Some(text);
        }
        let read = Request::ReadFile {
            path: path.display().to_string(),
        };
        let reply = this.update(cx, |_, cx| core::request(read, cx)).ok()?;
        match reply.await {
            Ok(Response::File { content }) => Some(content),
            _ => None,
        }
    }

    /// Puts the cursor of the active file at a byte, with some lines above it.
    pub(super) fn reveal(
        &mut self,
        byte: impl FnOnce(&str) -> usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const ABOVE: usize = 8;
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let row = tab.editor.update(cx, |editor, cx| {
            let at = byte(&editor.value());
            editor.set_selected_range(at..at, cx);
            editor.focus(window, cx);
            editor.cursor_position().line as usize
        });
        // An editor that was just opened knows its line height after it is drawn.
        fn scroll(
            editor: WeakEntity<EditorState>,
            row: usize,
            tries: usize,
            window: &mut Window,
            cx: &mut App,
        ) {
            let drawn = editor
                .update(cx, |editor, cx| {
                    let Some(height) = editor.line_height().map(|h| f64::from(f32::from(h))) else {
                        return false;
                    };
                    let top = (-editor.scroll_y_f64() / height) as usize;
                    if row < top + 2 || row > top + 2 * ABOVE {
                        editor.set_scroll_y_f64(-(row.saturating_sub(ABOVE) as f64) * height, cx);
                    }
                    true
                })
                .unwrap_or(true);
            if !drawn && tries > 0 {
                window.on_next_frame(move |window, cx| scroll(editor, row, tries - 1, window, cx));
            }
        }
        scroll(tab.editor.downgrade(), row, 10, window, cx);
    }

    /// Selects the next code with a compiler's note, and says the note in the status bar.
    pub(super) fn next_problem(
        &mut self,
        _: &NextProblem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.step(Step::Over, cx) {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let selected = tab.editor.read(cx).selected_range();
        let noted = tab.noted.borrow().clone();
        let after = |(r, _): &&(Range<usize>, SharedString)| {
            r.start > selected.start || (r.start == selected.start && *r != selected)
        };
        let Some((range, message)) = noted.iter().find(after).or(noted.first()).cloned() else {
            return;
        };
        let first = message.lines().next().unwrap_or_default();
        self.message = first.to_string().into();
        self.reveal(|_| range.start, window, cx);
        self.tabs[self.active]
            .editor
            .update(cx, |editor, cx| editor.set_selected_range(range, cx));
        cx.notify();
    }

    pub(super) fn go_back(&mut self, _: &GoBack, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(to) = self.jumps.back.pop() {
            let from = self.here(cx);
            self.jumps.forward.extend(from);
            self.return_to(to, window, cx);
        }
    }

    pub(super) fn go_forward(
        &mut self,
        _: &GoForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(to) = self.jumps.forward.pop() {
            let from = self.here(cx);
            self.jumps.back.extend(from);
            self.return_to(to, window, cx);
        }
    }

    pub(super) fn return_to(
        &mut self,
        (path, byte): (PathBuf, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let content = Self::content_of(&this, &path, cx).await;
            this.update_in(cx, |this, window, cx| match content {
                Some(content) => {
                    this.add_tab(path, content, window, cx);
                    this.reveal(|text| byte.min(text.len()), window, cx);
                }
                None => this.fail(format!("Could not open {}", path.display()), cx),
            })
        })
        .detach_and_log_err(cx);
    }

    /// The name at `byte` of the active file, and the package it is read in.
    pub(super) fn name_at(&self, byte: usize, cx: &App) -> Option<(String, String)> {
        let tab = self.tabs.get(self.active)?;
        let text = tab.editor.read(cx).value().to_string();
        let reading = lisp::read(tab.dialect?, &text);
        let name = text[reading.name_at(byte)?].to_string();
        (!name.starts_with(':')).then(|| (name, lisp::package_at(&text, &reading, byte)))
    }

    pub(super) fn find_definition(
        &mut self,
        _: &FindDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, byte)) = self.here(cx) {
            self.definition_at(byte, window, cx);
        }
    }

    /// Goes to where the name at `byte` is defined: a local binding, else what Lisp
    /// recorded, else a defining form in this file, else one in the project's text.
    pub(super) fn definition_at(
        &mut self,
        byte: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, package)) = self.name_at(byte, cx) else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let (path, dialect) = (tab.path.clone(), tab.dialect.unwrap_or(Dialect::CommonLisp));
        let text = Text::new(&tab.editor.read(cx).value());
        let offset = |position: usize| Place::Offset(position as i64);
        let at = text.position_of(byte);
        let name_start = |found: &usize| {
            // The binding itself is not a place to go from here.
            !(*found..=*found + name.chars().count()).contains(&at)
        };
        if let Some(found) = scope::local_binding(dialect, &text, at).filter(name_start) {
            return self.go_to(path, offset(found), window, cx);
        }
        let in_file = source_tree::definition_of(dialect, &text, &name).map(offset);
        self.seek(name, package, in_file.map(|p| (path, p)), window, cx);
    }

    /// Goes to where Lisp says that `name` is defined, else to `in_file`, else to a defining
    /// form in the project's text.
    pub(super) fn seek(
        &mut self,
        name: String,
        package: String,
        in_file: Option<(PathBuf, Place)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recorded = core::lisp(
            Op::FindDefinitions {
                name: name.clone(),
                package,
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            // Lisp can be stopped or busy. The text still answers.
            let mut places = match recorded.await {
                Ok(Reply::Definitions { items }) => nav::best_first(items),
                _ => Vec::new(),
            };
            places.extend(in_file);
            for (path, place) in places {
                if Self::jump(&this, path, place, cx).await {
                    return Ok(());
                }
            }
            let query = nav::definition_query(&name);
            let found = this
                .update(cx, |_, cx| core::request(Request::Search { query }, cx))?
                .await;
            if let Ok(Response::Search(result)) = found {
                let lisp = |path: &str| Dialect::of(Path::new(path)).is_some();
                let file = result.files.iter().find(|f| lisp(&f.path));
                if let Some(file) = file.or(result.files.first()) {
                    let line = &file.lines[0];
                    let place = Place::Line(line.line, line.spans.first().map_or(0, |s| s.0));
                    if Self::jump(&this, PathBuf::from(&file.path), place, cx).await {
                        return Ok(());
                    }
                }
            }
            this.update(cx, |this, cx| {
                this.message = format!("No definition of {name} found").into();
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn find_references(
        &mut self,
        _: &FindReferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let named = self.here(cx).and_then(|(_, byte)| self.name_at(byte, cx));
        if let Some((name, package)) = named {
            self.references_to(name, package, window, cx);
        }
    }

    pub(super) fn references_to(
        &mut self,
        name: String,
        package: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ask = |kind| {
            let (name, package) = (name.clone(), package.clone());
            core::lisp(
                Op::Xref {
                    kind,
                    name,
                    package,
                },
                cx,
            )
        };
        let replies = [ask(XrefKind::Callers), ask(XrefKind::References)];
        cx.spawn_in(window, async move |this, cx| {
            let mut items = Vec::new();
            for reply in replies {
                match reply.await {
                    Ok(Reply::Definitions { items: more }) => items.extend(more),
                    Ok(_) => {}
                    Err(message) => {
                        return this.update(cx, |this, cx| this.fail(message, cx));
                    }
                }
            }
            this.update_in(cx, |this, window, cx| {
                this.show_sidebar(Sidebar::Search, cx);
                this.search.update(cx, |search, cx| {
                    search.show_references(name, items, window, cx)
                });
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn search_project(
        &mut self,
        _: &SearchProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_some() {
            self.show_sidebar(Sidebar::Search, cx);
            self.search
                .update(cx, |search, cx| search.focus(window, cx));
        }
    }

    pub(super) fn show_files(
        &mut self,
        _: &ShowFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_sidebar(Sidebar::Files, cx);
        self.focus_active(window, cx);
    }

    pub(super) fn replace_in_files(
        &mut self,
        request: Request,
        files: &[String],
        cx: &mut Context<Self>,
    ) {
        let unsaved = self.unsaved(|t| files.iter().any(|f| Path::new(f) == t.path));
        if !unsaved.is_empty() {
            let message = format!("Save {} before replacing.", unsaved.join(", "));
            return self.fail(message, cx);
        }
        self.request(request, cx, |this, response, cx| {
            if let Response::Replaced { count } = response {
                let matches = if count == 1 { "match" } else { "matches" };
                this.message = format!("Replaced {count} {matches}").into();
                this.search.update(cx, |search, cx| search.search(cx));
                cx.notify();
            }
        });
    }
}

/// Goes to the definition of the name behind a link the user followed in the file at `path`.
pub(super) fn follow_link(
    workspace: WeakEntity<Workspace>,
    editor: EntityId,
) -> ShowDocumentHandler {
    Rc::new(move |link, window, cx| {
        let Some(name) = link.selection else {
            return false;
        };
        let workspace = workspace.clone();
        // The editor is busy until this returns.
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |this, cx| {
                    let Some(tab) = this.position(editor).map(|ix| &this.tabs[ix]) else {
                        return;
                    };
                    let byte = tab.editor.read(cx).text().position_to_offset(&name.start);
                    this.definition_at(byte, window, cx);
                })
                .ok();
        });
        true
    })
}
