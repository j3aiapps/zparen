//! Renaming the symbol at the cursor: a box at the symbol for the new name, Lisp's check of a
//! local rename, and the plan of a rename across the project.

use super::*;
use crate::rename::{self, Change, Local, Plan, PlanFile, Spot, Target};
use gpui_kit::component::input::{Input, InputState};
use zparen_core::search::Query;

/// The box that asks for the new name. It closes when the text under it changes.
pub(super) struct RenameBox {
    editor: Entity<EditorState>,
    /// The symbol's bytes, without its package.
    at: Range<usize>,
    what: What,
    input: Entity<InputState>,
    error: SharedString,
    /// The name that Lisp warned about. Return renames to it anyway.
    warned: Option<String>,
    /// Asks Lisp about the rename. It ends with the box.
    asking: Option<Task<()>>,
    _events: Subscription,
}

enum What {
    Local(Rc<Local>),
    /// The token with its package, and the package it is read in.
    Global {
        token: String,
        package: String,
    },
}

/// What Lisp says of the form after a local rename.
enum Verdict {
    Same,
    Different,
    Unchecked(String),
}

impl Workspace {
    pub(super) fn rename_symbol(
        &mut self,
        _: &RenameSymbol,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked(cx) {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.dialect != Some(Dialect::CommonLisp) {
            self.message = "Rename works in Common Lisp files".into();
            return cx.notify();
        }
        let editor = tab.editor.clone();
        let source = editor.read(cx).value().to_string();
        let cursor = editor.read(cx).cursor();
        let text = Text::new(&source);
        let (at, what) = match rename::target(Dialect::CommonLisp, &text, text.position_of(cursor))
        {
            Target::Local(local) => (
                text.byte_of(local.at.start)..text.byte_of(local.at.end),
                What::Local(Rc::new(local)),
            ),
            Target::Global(range) => {
                let token = text.slice(range.start, range.end);
                let name = token.rfind(':').map_or(0, |i| i + 1);
                let start = text.byte_of(range.start);
                let reading = lisp::read(Dialect::CommonLisp, &source);
                let package = lisp::package_at(&source, &reading, cursor);
                let at = start + name..start + token.len();
                (at, What::Global { token, package })
            }
            Target::Refused(why) => {
                self.message = why.into();
                return cx.notify();
            }
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(&source[at.clone()]));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let _events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.rename(window, cx),
            InputEvent::Change => {
                if let Some(asked) = &mut this.rename_box {
                    (asked.error, asked.warned) = (SharedString::default(), None);
                    cx.notify();
                }
            }
            InputEvent::Blur => {
                let idle = |asked: &RenameBox| asked.asking.is_none();
                if this.rename_box.as_ref().is_some_and(idle) {
                    this.rename_box = None;
                    cx.notify();
                }
            }
            _ => {}
        });
        self.problem_box = None;
        self.rename_box = Some(RenameBox {
            editor,
            at,
            what,
            input,
            error: SharedString::default(),
            warned: None,
            asking: None,
            _events,
        });
        cx.notify();
    }

    fn close_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(asked) = self.rename_box.take() {
            asked
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
            cx.notify();
        }
    }

    /// Shows why the rename stopped, in the box.
    fn refuse_rename(&mut self, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        if let Some(asked) = &mut self.rename_box {
            asked.error = why.into();
            asked.asking = None;
            cx.notify();
        }
    }

    /// Renames to the name in the box.
    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.rename_box.as_ref().filter(|b| b.asking.is_none()) else {
            return;
        };
        let new = asked.input.read(cx).value().trim().to_string();
        let local = match &asked.what {
            What::Local(local) => local.clone(),
            What::Global { token, package } => {
                let (token, package) = (token.clone(), package.clone());
                return self.rename_global(token, package, new, window, cx);
            }
        };
        let editor = asked.editor.clone();
        let source = editor.read(cx).value().to_string();
        let text = Text::new(&source);
        let bytes = |r: &Range<usize>| text.byte_of(r.start)..text.byte_of(r.end);
        let places: Vec<Range<usize>> = match local.renamed(&text, &new) {
            Ok(places) => places.iter().map(bytes).collect(),
            Err(why) => return self.refuse_rename(why, cx),
        };
        if places.is_empty() || asked.warned.as_ref() == Some(&new) {
            return self.put_renamed(&editor, &places, &new, window, cx);
        }
        let check = self.check_rename(&source, bytes(&local.owner()), &places, &new, cx);
        let task = cx.spawn_in(window, async move |this, cx| {
            let verdict = check.await;
            this.update_in(cx, |this, window, cx| match verdict {
                Verdict::Different => {
                    if let Some(asked) = &mut this.rename_box {
                        asked.warned = Some(new);
                    }
                    this.refuse_rename("Lisp expands the renamed code differently, so this rename could change what the code does. Press Return again to rename anyway.", cx);
                }
                Verdict::Same => this.put_renamed(&editor, &places, &new, window, cx),
                Verdict::Unchecked(why) => {
                    this.put_renamed(&editor, &places, &new, window, cx);
                    this.message = format!("Renamed. Lisp did not check it: {why}").into();
                }
            })
            .ok();
        });
        self.ask("Checking with Lisp…", task, cx);
    }

    fn ask(&mut self, doing: &'static str, task: Task<()>, cx: &mut Context<Self>) {
        if let Some(asked) = &mut self.rename_box {
            asked.error = doing.into();
            asked.asking = Some(task);
            cx.notify();
        }
    }

    /// Asks Lisp whether the form that binds the name is the same code once it is renamed.
    fn check_rename(
        &self,
        source: &str,
        owner: Range<usize>,
        places: &[Range<usize>],
        new: &str,
        cx: &App,
    ) -> Task<Verdict> {
        if !self.ready() {
            return Task::ready(Verdict::Unchecked("Lisp is not running.".into()));
        }
        let before = &source[owner.clone()];
        let inside = |p: &Range<usize>| p.start - owner.start..p.end - owner.start;
        let inside: Vec<_> = places.iter().map(inside).collect();
        let reading = lisp::read(Dialect::CommonLisp, source);
        let op = Op::CheckRename {
            before: before.into(),
            after: rename::replaced(before, &inside, new),
            package: lisp::package_at(source, &reading, owner.start),
        };
        let reply = core::lisp(op, cx);
        cx.background_spawn(async move {
            let Ok(Reply::Text { text }) = reply.await else {
                return Verdict::Unchecked("Lisp did not answer.".into());
            };
            match text.as_str() {
                "same" => Verdict::Same,
                "different" => Verdict::Different,
                why => Verdict::Unchecked(why.trim_start_matches("unchecked: ").into()),
            }
        })
    }

    /// Puts `new` in `places` as one step of undo, and closes the box.
    fn put_renamed(
        &mut self,
        editor: &Entity<EditorState>,
        places: &[Range<usize>],
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_rename(window, cx);
        self.edit_places(editor, places, new, window, cx);
    }

    fn edit_places(
        &mut self,
        editor: &Entity<EditorState>,
        places: &[Range<usize>],
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if places.is_empty() {
            return;
        }
        let state = editor.read(cx);
        let text = rename::replaced(&state.value(), places, new);
        let cursor = rename::follow(places, new, state.cursor());
        edits::put(editor, &text, cursor, window, cx);
        self.follow_editor(editor, By::Command, window, cx);
    }

    fn rename_global(
        &mut self,
        token: String,
        package: String,
        new: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.project.clone() else {
            return self.refuse_rename("Open a project to rename across it.", cx);
        };
        if !self.ready() {
            return self.refuse_rename(
                "Lisp is not running, and a rename across the project needs it to read the code.",
                cx,
            );
        }
        if let Some(why) = rename::bad_name(&new) {
            return self.refuse_rename(why, cx);
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            let plan = plan(&this, root, token, package, new, cx).await;
            this.update_in(cx, |this, window, cx| match plan {
                Ok(plan) => {
                    this.close_rename(window, cx);
                    this.show_sidebar(Sidebar::Search, cx);
                    this.search
                        .update(cx, |search, cx| search.show_plan(plan, cx));
                }
                Err(why) => this.refuse_rename(why, cx),
            })
            .ok();
        });
        self.ask("Finding every use in the project…", task, cx);
    }

    /// Writes the plan's files, unless one changed since the plan was made.
    pub(super) fn apply_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((changes, done)) = self.search.read(cx).plan().map(|plan| {
            let (places, files) = plan.ticked();
            let done = format!(
                "Renamed {} to {} in {} in {}",
                plan.symbol,
                plan.new,
                rename::count(places, "place"),
                rename::count(files, "file")
            );
            (plan.changes(), done)
        }) else {
            return;
        };
        let unsaved = self.unsaved(|t| changes.iter().any(|c| Path::new(&c.path) == t.path));
        if !unsaved.is_empty() {
            let message = format!("Save {} before renaming.", unsaved.join(", "));
            return self.fail(message, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let written = write(&this, &changes, cx).await;
            this.update_in(cx, |this, window, cx| {
                // The first files can be written when a later one fails.
                for change in &changes[..written.as_ref().map_or_else(|e| e.0, |_| changes.len())] {
                    this.take_renamed(change, window, cx);
                }
                match written {
                    Ok(()) => {
                        // Compiling the changed files soon puts its own message in the status bar.
                        this.repl
                            .update(cx, |repl, cx| repl.say(EntryKind::Notice, done.clone(), cx));
                        this.message = done.into();
                        this.search.update(cx, |search, cx| search.drop_plan(cx));
                    }
                    Err((_, why)) => this.fail(why, cx),
                }
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    /// Shows the rename in the open file, where one undo takes it back.
    fn take_renamed(&mut self, change: &Change, window: &mut Window, cx: &mut Context<Self>) {
        let path = Path::new(&change.path);
        let Some(tab) = self.tabs.iter().find(|t| t.path == path) else {
            return;
        };
        // Typing goes on while the files are written. The file on disk then differs.
        if tab.editor.read(cx).value() != change.before {
            return;
        }
        let editor = tab.editor.clone();
        for tab in self.tabs.iter_mut().filter(|t| t.path == path) {
            tab.saved = change.after.clone();
        }
        self.edit_places(&editor, &change.places, &change.new, window, cx);
    }

    pub(super) fn render_rename_box(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let asked = self.rename_box.as_ref()?;
        let editor = asked.editor.read(cx);
        let place = editor
            .range_to_bounds(&asked.at)
            .map_or(editor.input_bounds().origin, |b| b.bottom_left());
        let theme = cx.theme();
        let color = if asked.asking.is_some() {
            theme.muted_foreground
        } else {
            theme.danger
        };
        let panel = v_flex()
            .id("rename")
            .occlude()
            .gap_1()
            .p_1p5()
            .w(px(300.))
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_rename(window, cx);
            }))
            .child(
                div()
                    .font_family(theme.mono_font_family.clone())
                    .child(Input::new(&asked.input).small().aria_label("New name")),
            )
            .when(!asked.error.is_empty(), |panel| {
                panel.child(
                    div()
                        .px_1()
                        .text_xs()
                        .text_color(color)
                        .child(asked.error.clone()),
                )
            });
        Some(deferred(
            anchored()
                .position(place + point(px(0.), px(2.)))
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        ))
    }
}

/// Lisp's answer in text.
async fn ask_lisp(
    this: &WeakEntity<Workspace>,
    op: Op,
    cx: &mut AsyncWindowContext,
) -> Result<Reply, String> {
    let reply = this.update(cx, |_, cx| core::lisp(op, cx));
    reply.map_err(|e| e.to_string())?.await
}

async fn ask_text(
    this: &WeakEntity<Workspace>,
    op: Op,
    cx: &mut AsyncWindowContext,
) -> Result<String, String> {
    match ask_lisp(this, op, cx).await? {
        Reply::Text { text } => Ok(text),
        _ => Ok(String::new()),
    }
}

/// Finds every use of the symbol that `token` names in `package`, or why it cannot be renamed.
async fn plan(
    this: &WeakEntity<Workspace>,
    root: PathBuf,
    token: String,
    package: String,
    new: String,
    cx: &mut AsyncWindowContext,
) -> Result<Plan, String> {
    let op = Op::RenameTarget {
        token: token.clone(),
        package: package.clone(),
    };
    let named = ask_text(this, op, cx).await?;
    let Some((home, name)) = named.split_once('\n') else {
        let why = named.trim_start_matches("error: ");
        return Err(if why.is_empty() {
            "Lisp could not name the symbol.".into()
        } else {
            why.into()
        });
    };

    let op = Op::FindDefinitions {
        name: token.clone(),
        package,
    };
    let files: Vec<PathBuf> = match ask_lisp(this, op, cx).await? {
        Reply::Definitions { items } => {
            let places = items.iter().filter_map(|d| d.location.as_ref());
            places.filter_map(nav::file_of).collect()
        }
        _ => Vec::new(),
    };
    if files.is_empty() {
        return Err(format!(
            "Lisp has no record of where {token} is defined. Load the system that defines it first."
        ));
    }
    let real = |path: &Path| path.canonicalize().unwrap_or(path.into());
    if let Some(far) = files.iter().find(|f| !real(f).starts_with(real(&root))) {
        return Err(format!(
            "{token} is also defined in {}, outside this project, so ZParen does not rename it.",
            far.display()
        ));
    }

    let op = Op::RenameConflict {
        home: home.into(),
        name: name.into(),
        new_name: new.clone(),
    };
    let conflict = ask_text(this, op, cx).await?;
    if !conflict.is_empty() {
        return Err(conflict);
    }

    let query = Query {
        pattern: name.into(),
        regex: false,
        case_sensitive: false,
        whole_word: false,
    };
    let search = this.update(cx, |_, cx| core::request(Request::Search { query }, cx));
    let Response::Search(found) = search.map_err(|e| e.to_string())?.await? else {
        return Err("The project search failed.".into());
    };
    let mut texts = Vec::new();
    for file in &found.files {
        if let Some(text) = Workspace::content_of(this, Path::new(&file.path), cx).await {
            texts.push((file.path.clone(), text));
        }
    }
    let wanted = name.to_string();
    let files = cx.background_spawn(async move {
        let read = |(path, text): (String, String)| {
            let found = rename::candidates(Path::new(&path), &text, &wanted);
            (path, text, found)
        };
        texts.into_iter().map(read).collect::<Vec<_>>()
    });
    let files = files.await;
    let line = |c: &rename::Candidate| {
        let designator = u8::from(c.designator);
        format!("{}\t{designator}\t{}", c.package, c.token)
    };
    let lines: Vec<String> = files.iter().flat_map(|f| f.2.iter().map(line)).collect();
    let verdicts = if lines.is_empty() {
        String::new()
    } else {
        let op = Op::RenameMatches {
            home: home.into(),
            name: name.into(),
            tokens: lines.join("\n"),
        };
        ask_text(this, op, cx).await?
    };
    let mut verdicts = verdicts.chars();
    let mut planned = Vec::new();
    for (path, text, found) in files {
        let spots: Vec<Spot> = found
            .into_iter()
            .filter_map(|c| match verdicts.next() {
                Some('y') => Some(Spot::new(&text, c.range, true)),
                Some('?') => Some(Spot::new(&text, c.range, false)),
                _ => None,
            })
            .collect();
        if !spots.is_empty() {
            planned.push(PlanFile { path, text, spots });
        }
    }
    let symbol = format!("{home}::{name}");
    if planned.is_empty() {
        return Err(format!("Found no uses of {symbol} in the project."));
    }
    Ok(Plan {
        symbol,
        new,
        truncated: found.truncated,
        files: planned,
    })
}

/// Writes the files, after a check that each still has the text of the plan.
/// An error has how many files it had written.
async fn write(
    this: &WeakEntity<Workspace>,
    changes: &[Change],
    cx: &mut AsyncWindowContext,
) -> Result<(), (usize, String)> {
    let mut ask = async |request| {
        let reply = this.update(cx, |_, cx| core::request(request, cx));
        reply.map_err(|e| e.to_string())?.await
    };
    for change in changes {
        let path = change.path.clone();
        let now = ask(Request::ReadFile { path }).await;
        if !matches!(now, Ok(Response::File { content }) if content == change.before) {
            let name = Path::new(&change.path).file_name().unwrap_or_default();
            let name = name.to_string_lossy();
            let why = format!("{name} changed since the preview. Press F2 to rename again.");
            return Err((0, why));
        }
    }
    for (written, change) in changes.iter().enumerate() {
        let request = Request::WriteFile {
            path: change.path.clone(),
            content: change.after.clone(),
        };
        ask(request).await.map_err(|why| (written, why))?;
    }
    Ok(())
}
