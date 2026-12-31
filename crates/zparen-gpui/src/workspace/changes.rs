//! What changed since the last commit: marks beside the lines and in the file tree, and the
//! committed lines shown above the ones that took their place.

use super::*;
use crate::git::{self, Chunk, Mark};
use crate::lisp::Reading;
use gpui_kit::component::input::{
    GutterColumn, GutterDecoration, GutterDecorationCollection, InputHitArea, LineDecoration,
    LineDecorationProvider,
};
use std::cell::RefCell;
use std::time::Duration;
use zparen_core::git::GitState;

/// The letter for a file in the tree, and what it means.
pub(super) fn letter(state: GitState) -> (&'static str, &'static str) {
    match state {
        GitState::Modified => ("M", "Changed since the last commit"),
        GitState::Added => ("A", "Added to the next commit"),
        GitState::Deleted => ("D", "Deleted"),
        GitState::Renamed => ("R", "Renamed"),
        GitState::Untracked => ("U", "Not in git yet"),
        GitState::Conflicted => ("!", "Has merge conflicts"),
    }
}

pub(super) fn state_color(state: GitState, cx: &App) -> Hsla {
    let theme = cx.theme();
    match state {
        GitState::Modified | GitState::Renamed => theme.warning,
        GitState::Added | GitState::Untracked => theme.success,
        GitState::Deleted | GitState::Conflicted => theme.danger,
    }
}

/// How git sees the files that differ from the last commit, by path.
#[derive(Default)]
pub(super) struct Statuses(BTreeMap<String, GitState>);

impl Statuses {
    /// A folder with a changed file in it counts as changed.
    pub(super) fn of(&self, path: &str, folder: bool) -> Option<GitState> {
        if !folder {
            return self.0.get(path).copied();
        }
        let inside = format!("{path}/");
        let (first, _) = self.0.range(inside.clone()..).next()?;
        first.starts_with(&inside).then_some(GitState::Modified)
    }
}

/// The lines that are new, tinted while the changes show.
#[derive(Default)]
struct Tint(RefCell<Vec<Range<usize>>>);

impl LineDecorationProvider for Tint {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let color = cx.theme().success.opacity(0.1);
        let lines = self.0.borrow();
        let seen = lines
            .iter()
            .flat_map(|lines| lines.start.max(rows.start)..lines.end.min(rows.end));
        seen.map(|row| LineDecoration::new(row).with_background(color))
            .collect()
    }
}

/// The committed text, with what is in it.
struct Base {
    text: String,
    reading: Reading,
}

/// What two tabs of one file share: the committed text, and whether the changes show.
pub(super) struct Shared(Option<Rc<Base>>, bool);

/// What changed in one open file.
pub(super) struct Changes {
    /// None for a file that is not in a commit.
    base: Option<Rc<Base>>,
    chunks: Vec<Chunk>,
    marks: BTreeMap<usize, Mark>,
    pub(super) shown: bool,
    strip: GutterDecorationCollection,
    words: TextDecorationCollection,
    tint: Rc<Tint>,
}

impl Changes {
    pub(super) fn new(editor: &Entity<EditorState>, cx: &mut App) -> Self {
        let tint = Rc::new(Tint::default());
        editor.update(cx, |editor, cx| {
            editor.create_line_decorations_collection(tint.clone(), cx);
            Self {
                base: None,
                chunks: Vec::new(),
                marks: BTreeMap::new(),
                shown: false,
                strip: editor.create_gutter_decorations_collection(Vec::new(), cx),
                words: editor.create_decorations_collection(Vec::new(), cx),
                tint,
            }
        })
    }

    pub(super) fn shown(&self) -> bool {
        self.shown
    }

    pub(super) fn base(&self) -> Shared {
        Shared(self.base.clone(), self.shown)
    }

    /// The empty rows for the committed lines, as the line they are above and their count.
    pub(super) fn rows(&self) -> Vec<(usize, usize)> {
        let shown = self.chunks.iter().filter(|_| self.shown);
        shown
            .filter(|chunk| !chunk.old.is_empty())
            .map(|chunk| (chunk.new.start, chunk.old.len()))
            .collect()
    }
}

/// Committed lines to draw: the line they are above, their text, and its colors.
struct Gone {
    above: usize,
    lines: Vec<(SharedString, Vec<TextRun>)>,
}

impl Workspace {
    /// Asks git again, after a moment: files often change several at a time.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        self.git_asking = cx.spawn(async move |this, cx| {
            let pause = Duration::from_millis(120);
            cx.background_executor().timer(pause).await;
            this.update(cx, |this, cx| this.ask_git(cx)).ok();
        });
    }

    fn ask_git(&mut self, cx: &mut Context<Self>) {
        self.request_or(Request::GitStatus, cx, |this, response, cx| {
            let files = match response {
                Ok(Response::GitStatus { files }) => files,
                _ => Vec::new(),
            };
            let states = files.into_iter().map(|f| (f.path, f.state)).collect();
            this.git = Rc::new(Statuses(states));
            cx.notify();
        });
        let paths: BTreeSet<_> = self.tabs.iter().map(|t| t.path.clone()).collect();
        for path in paths {
            let request = Request::GitHead {
                path: path.display().to_string(),
            };
            let reply = core::request(request, cx);
            cx.spawn(async move |this, cx| {
                let Ok(Response::GitHead { text }) = reply.await else {
                    return;
                };
                this.update(cx, |this, cx| {
                    for ix in this.tabs_of(&path) {
                        this.set_base(ix, text.clone(), cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn set_base(&mut self, ix: usize, text: Option<String>, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        if tab.git.base.as_ref().map(|base| &base.text) == text.as_ref() {
            return;
        }
        tab.git.shown &= text.is_some();
        tab.git.base = text.map(|text| {
            let reading = tab.dialect.map(|dialect| lisp::read(dialect, &text));
            Rc::new(Base {
                reading: reading.unwrap_or_default(),
                text,
            })
        });
        self.compare(ix, cx);
        self.make_room(ix, cx);
        cx.notify();
    }

    /// Gives a new tab what the file's other tab knows of the last commit.
    pub(super) fn share_base(&mut self, ix: usize, base: Shared, cx: &mut Context<Self>) {
        let git = &mut self.tabs[ix].git;
        (git.base, git.shown) = (base.0, base.1);
        self.compare(ix, cx);
        self.make_room(ix, cx);
    }

    /// Finds what differs from the commit, and marks it.
    pub(super) fn compare(&mut self, ix: usize, cx: &mut Context<Self>) {
        let changed = cx.global::<crate::themes::Palette>().get("syn-number");
        let theme = cx.theme();
        let (added, deleted) = (theme.success, theme.danger);
        let tab = &mut self.tabs[ix];
        let text = tab.edits.text();
        let git = &mut tab.git;
        let chunks = match &git.base {
            Some(base) => git::compare(&base.text, text),
            None => Vec::new(),
        };
        if chunks.is_empty() && git.chunks.is_empty() {
            return;
        }
        git.marks = git::marks(&chunks, text);
        git.chunks = chunks;
        let lines = Rope::from(text);
        let strip = git.marks.iter().map(|(line, mark)| {
            let start = lines.line_start_offset(*line);
            let (range, color) = match mark {
                Mark::Added => (start..lines.line_end_offset(*line), added),
                Mark::Changed => (
                    start..lines.line_end_offset(*line),
                    changed.unwrap_or(added),
                ),
                Mark::Deleted => (start..start, deleted),
            };
            // An empty range is a place between lines.
            let range = match mark {
                Mark::Deleted => range,
                _ => range.start..range.end.max(range.start + 1).min(text.len()),
            };
            GutterDecoration::new(range).with_color(color)
        });
        git.strip.set(strip.collect(), cx);
        self.draw_changes(ix, cx);
    }

    /// Tints the new lines and the words that differ, when the changes show.
    fn draw_changes(&mut self, ix: usize, cx: &mut Context<Self>) {
        let strong = HighlightStyle {
            background_color: Some(cx.theme().success.opacity(0.22)),
            ..Default::default()
        };
        let tab = &self.tabs[ix];
        let shown: Vec<_> = tab.git.chunks.iter().filter(|_| tab.git.shown).collect();
        let lines = shown.iter().map(|chunk| chunk.new.clone());
        tab.git.tint.0.replace(lines.collect());
        let words = shown.iter().filter(|chunk| chunk.alike);
        let words = words.flat_map(|chunk| &chunk.words);
        let words = words.flat_map(|(_, new)| git::visible(tab.edits.text(), new));
        let words = words.map(|word| TextDecoration::new(word, strong));
        tab.git.words.set(words.collect(), cx);
    }

    /// Shows or hides the changes since the last commit in the file itself.
    pub(super) fn toggle_changes(
        &mut self,
        _: &ToggleChanges,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ix = self.active;
        let Some(tab) = self.tabs.get_mut(ix) else {
            return;
        };
        if tab.git.base.is_none() {
            self.message = format!("{} is not in a git commit yet", tab.name()).into();
            return cx.notify();
        }
        tab.git.shown = !tab.git.shown;
        let (shown, some) = (tab.git.shown, !tab.git.chunks.is_empty());
        let path = tab.path.clone();
        self.message = match (shown, some) {
            (true, false) => "No changes since the last commit".into(),
            _ => SharedString::default(),
        };
        for ix in self.tabs_of(&path) {
            self.tabs[ix].git.shown = shown;
            self.draw_changes(ix, cx);
            self.make_room(ix, cx);
        }
        cx.notify();
    }

    /// A click on a line's change mark shows the changes.
    pub(super) fn click_change(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        let hit = tab.editor.read(cx).hit_test(event.position);
        let marked = hit.is_some_and(|hit| {
            let strip = matches!(
                hit.area,
                InputHitArea::Gutter {
                    column: Some(GutterColumn::Decorations),
                    ..
                }
            );
            strip && hit.row.is_some_and(|row| tab.git.marks.contains_key(&row))
        });
        if marked {
            self.toggle_changes(&ToggleChanges, window, cx);
        }
        marked
    }

    fn revert_change(&mut self, chunk: &Chunk, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked(cx) {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(base) = &tab.git.base else { return };
        if !tab.git.chunks.contains(chunk) {
            return;
        }
        let text = git::revert(&base.text, tab.edits.text(), chunk);
        let editor = tab.editor.clone();
        edits::set_text(&editor, &text, window, cx);
        self.follow_editor(&editor, By::Command, window, cx);
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    }

    /// The committed lines and the Revert buttons, to draw over the editor, which must come
    /// before this in the same parent.
    pub(super) fn render_changes(
        &self,
        tab: &FileTab,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let base = tab.git.base.as_ref().filter(|_| tab.git.shown)?;
        let mut buttons = Vec::new();
        let mut gone = Vec::new();
        for (ix, chunk) in tab.git.chunks.iter().enumerate() {
            let revert = {
                let chunk = chunk.clone();
                Button::new(("revert", ix))
                    .xsmall()
                    .outline()
                    .label("Revert")
                    .tooltip("Put back the committed lines")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.revert_change(&chunk, window, cx)
                    }))
            };
            buttons.push((
                chunk.new.start,
                chunk.old.len(),
                div().occlude().child(revert).into_any_element(),
            ));
            if !chunk.old.is_empty() {
                gone.push(self.gone(base, chunk, cx));
            }
        }
        let editor = tab.editor.clone();
        let theme = cx.theme();
        let (red, size) = (theme.danger.opacity(0.1), theme.mono_font_size);
        let prepaint = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let state = editor.read(cx);
            let (Some(high), Some(rows)) = (state.line_height(), state.visible_row_range()) else {
                return (Vec::new(), Vec::new(), Vec::new(), px(0.));
            };
            let last = state.text().lines_len().saturating_sub(1);
            let gutter = state.text_bounds().map_or(px(0.), |area| {
                area.origin.x + state.line_number_width() - bounds.origin.x
            });
            let left = rows.clone().find_map(|row| {
                let start = state.text().line_start_offset(row);
                Some(state.range_to_bounds(&(start..start))?.origin.x)
            });
            let left = left.unwrap_or(bounds.origin.x + gutter);
            // The top of the empty rows above a line, or under the last one.
            let top = |line: usize, count: usize| {
                if line > last {
                    return Some(state.row_bounds(last)?.bottom());
                }
                Some(state.row_bounds(line)?.origin.y - high * count as f32)
            };
            let mut bands = Vec::new();
            let mut texts = Vec::new();
            for gone in gone {
                let Some(top) = top(gone.above, gone.lines.len()) else {
                    continue;
                };
                let tall = high * gone.lines.len() as f32;
                let place = point(bounds.origin.x, top);
                bands.push(fill(
                    Bounds::new(place, gpui_kit::size(bounds.size.width, tall)),
                    red,
                ));
                for (ix, (text, runs)) in gone.lines.into_iter().enumerate() {
                    let y = top + high * ix as f32;
                    if y + high < bounds.top() || y > bounds.bottom() {
                        continue;
                    }
                    let line = window.text_system().shape_line(text, size, &runs, None);
                    texts.push((point(left, y), line, high));
                }
            }
            let mut placed = Vec::new();
            for (line, count, button) in buttons {
                if let Some(top) = top(line, count) {
                    placed.push((point(bounds.right() - px(84.), top), button));
                }
            }
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (at, button) in &mut placed {
                    let room = gpui_kit::size(px(72.), high);
                    button.prepaint_as_root(*at, room.into(), window, cx);
                }
            });
            (bands, texts, placed, gutter)
        };
        let paint = |bounds: Bounds<Pixels>,
                     (bands, texts, placed, gutter): (Vec<PaintQuad>, Vec<_>, Vec<_>, Pixels),
                     window: &mut Window,
                     cx: &mut App| {
            let mask = Some(ContentMask { bounds });
            window.with_content_mask(mask, |window| {
                for band in bands {
                    window.paint_quad(band);
                }
            });
            let code =
                Bounds::from_corners(bounds.origin + point(gutter, px(0.)), bounds.bottom_right());
            window.with_content_mask(Some(ContentMask { bounds: code }), |window| {
                for (at, line, high) in texts {
                    let line: ShapedLine = line;
                    line.paint_background(at, high, TextAlign::Left, None, window, cx)
                        .ok();
                    line.paint(at, high, TextAlign::Left, None, window, cx).ok();
                }
                for (_, mut button) in placed {
                    let button: &mut AnyElement = &mut button;
                    button.paint(window, cx);
                }
            });
        };
        Some(
            canvas(prepaint, paint)
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
    }

    /// The committed lines of a chunk, in the colors of code.
    fn gone(&self, base: &Base, chunk: &Chunk, cx: &App) -> Gone {
        let theme = cx.theme();
        let syntax = colors::syntax(cx);
        let font = font(theme.mono_font_family.clone());
        let strong = theme.danger.opacity(0.28);
        let words = std::iter::once(chunk).filter(|chunk| chunk.alike);
        let words: Vec<_> = words
            .flat_map(|chunk| &chunk.words)
            .flat_map(|(old, _)| git::visible(&base.text, old))
            .collect();
        let mut start = 0;
        let mut lines = Vec::new();
        for (ix, line) in base.text.split('\n').enumerate().take(chunk.old.end) {
            let range = start..start + line.len();
            start = range.end + 1;
            if ix < chunk.old.start {
                continue;
            }
            let tokens = &base.reading.tokens;
            let first = tokens.partition_point(|t| t.range.end <= range.start);
            let inside = tokens[first..]
                .iter()
                .take_while(|t| t.range.start < range.end)
                .map(|t| (t.range.clone(), syntax.color(t.kind)));
            let mut runs = Vec::new();
            for (part, style) in colors::covering(&range, inside) {
                // Splits it where a word that differs starts or ends.
                let mut cuts = vec![part.start, part.end];
                cuts.extend(words.iter().flat_map(|w| [w.start, w.end]));
                cuts.retain(|cut| part.start <= *cut && *cut <= part.end);
                cuts.sort();
                cuts.dedup();
                for cut in cuts.windows(2) {
                    let differs = words.iter().any(|w| w.start <= cut[0] && cut[1] <= w.end);
                    runs.push(TextRun {
                        len: cut[1] - cut[0],
                        font: font.clone(),
                        color: style.color.unwrap_or(theme.foreground),
                        background_color: differs.then_some(strong),
                        underline: None,
                        strikethrough: None,
                    });
                }
            }
            lines.push((SharedString::from(line.to_string()), runs));
        }
        Gone {
            above: chunk.new.start,
            lines,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GitState, Statuses};

    #[test]
    fn a_folder_with_a_changed_file_is_changed() {
        let files = [
            ("/p/src-b/x", GitState::Added),
            ("/p/src/a/x.lisp", GitState::Untracked),
        ];
        let files = files.map(|(path, state)| (path.to_string(), state));
        let statuses = Statuses(files.into());
        assert_eq!(statuses.of("/p/src", true), Some(GitState::Modified));
        assert_eq!(statuses.of("/p/src/a", true), Some(GitState::Modified));
        assert_eq!(statuses.of("/p/sr", true), None);
        assert_eq!(statuses.of("/p/src-b/x", false), Some(GitState::Added));
        assert_eq!(statuses.of("/p/y", false), None);
    }
}
