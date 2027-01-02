//! Vim's keys in an editor: takes the keys, and shows what [`crate::vim`] makes of them.
//!
//! [`VimHost`] is a view with such editors: the window with its files, and the REPL.

use crate::edits::{self, By, Edits, Span, Stage};
use crate::indent::Specs;
use crate::lisp::Dialect;
use crate::settings;
use crate::vim::keys::{Key, Place as Row, Shape};
use crate::vim::{Effect, Mode, Reply, View, Vim};
use gpui_kit::component::input::{
    EditorState, Input, InputEvent, InputState, Rope, TextDecoration, TextDecorationCollection,
};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::*;
use std::ops::Range;
use std::time::{Duration, Instant};

type Selections = Vec<(Range<usize>, bool)>;

/// What every editor shares, such as the registers.
#[derive(Default)]
struct Engine(crate::vim::Shared);

impl Global for Engine {}

/// Vim's state for one editor. Places here are bytes; the engine counts characters.
pub struct Editor {
    pub vim: Vim,
    pub cursor: usize,
    /// The selections as last taken in, to tell a click from what a command did.
    shown: Selections,
    matches: TextDecorationCollection,
    /// What is marked, if anything is.
    marked: Option<Marked>,
}

#[derive(PartialEq)]
enum Marked {
    /// What the search being typed finds first.
    Preview,
    /// What a pattern finds in a text.
    Matches(Rope, String),
}

impl Editor {
    pub fn new(state: &Entity<EditorState>, cx: &mut App) -> Self {
        let matches = state.update(cx, |state, cx| {
            state.create_decorations_collection(Vec::new(), cx)
        });
        Self {
            vim: Vim::default(),
            cursor: 0,
            shown: vec![(0..0, false)],
            matches,
            marked: None,
        }
    }
}

/// Vim's keys in one view.
pub struct Keys {
    on: bool,
    prompt: Option<Prompt>,
    /// When the macro that runs now started.
    playing: Option<Instant>,
    _keys: Subscription,
}

/// The line under the editor for `/`, `?` and `:`.
struct Prompt {
    mark: char,
    editor: Entity<EditorState>,
    input: Entity<InputState>,
    /// The place in the history that shows, counted from its end, and what was typed before.
    recalled: usize,
    typed: String,
    /// Where the view was, for Escape.
    scroll: f64,
    _events: Subscription,
}

/// A macro can call itself without an end.
const LONGEST_MACRO: Duration = Duration::from_secs(5);
const DEEPEST_MACRO: usize = 50;
const MAX_MATCHES: usize = 1000;

impl Keys {
    pub fn new<H: VimHost>(window: &Window, cx: &mut Context<H>) -> Self {
        let (this, view_window) = (cx.weak_entity(), window.window_handle());
        // Before the key bindings, so a letter in Normal mode is a command and not text.
        let _keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != view_window {
                return;
            }
            let taken = this.update(cx, |this, cx| {
                this.first_keystroke(event, window, cx) || this.vim_keystroke(event, window, cx)
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        Self {
            on: settings::get(cx).vim,
            prompt: None,
            playing: None,
            _keys,
        }
    }

    /// Whether the cursor is a block over a character, not a bar between two.
    pub fn block_cursor(&self, editor: &Editor) -> bool {
        self.on && !editor.vim.mode.inserts()
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// The mode, the keys of a command that is not complete, and the macro being recorded.
    pub fn render_mode(&self, editor: &Editor, cx: &App) -> Option<impl IntoElement + use<>> {
        let vim = self.on.then_some(&editor.vim)?;
        let theme = cx.theme();
        let color = if vim.mode.inserts() {
            theme.success
        } else {
            theme.foreground
        };
        let engine = cx.try_global::<Engine>();
        let recording = engine.and_then(|engine| engine.0.recording());
        Some(
            h_flex()
                .gap_2()
                .child(div().text_color(color).child(vim.mode.name()))
                .children(recording.map(|name| format!("recording @{name}")))
                .children(Some(vim.pending()).filter(|keys| !keys.is_empty())),
        )
    }

    pub fn render_prompt(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let prompt = self.prompt.as_ref()?;
        let theme = cx.theme();
        let label = match prompt.mark {
            '/' => "Search",
            '?' => "Search backwards",
            _ => "Vim command",
        };
        Some(
            h_flex()
                .flex_none()
                .px_2()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.background)
                .font_family(theme.mono_font_family.clone())
                .child(prompt.mark.to_string())
                .child(
                    Input::new(&prompt.input)
                        .small()
                        .appearance(false)
                        .aria_label(label),
                ),
        )
    }

    /// The block that covers the character at the cursor, outside Insert mode.
    pub fn render_cursor(
        &self,
        editor: &Entity<EditorState>,
        edits: &Edits,
        vim: &Editor,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let mode = self.on.then_some(vim.vim.mode)?;
        let block = mode == Mode::Visual(Shape::Block);
        if mode.inserts() || edits.selections().len() > 1 && !block {
            return None;
        }
        let at = vim.cursor;
        let c = edits.text().get(at..)?.chars().next();
        let c = c.filter(|c| *c != '\n' && *c != '\r');
        let editor = editor.clone();
        let focused = editor.focus_handle(cx).is_focused(window);
        // At its end a selection has the editor's own cursor, which this covers.
        let covers = matches!(vim.shown.first(), Some((range, false)) if !range.is_empty());
        let prepaint = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let theme = cx.theme();
            let size = theme.mono_font_size;
            let font = font(theme.mono_font_family.clone());
            let run = |len| TextRun {
                len,
                font: font.clone(),
                color: theme.background,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shape = |text: SharedString| {
                let run = run(text.len());
                window.text_system().shape_line(text, size, &[run], None)
            };
            let state = editor.read(cx);
            let start = state.range_to_bounds(&(at..at))?;
            let next = c.and_then(|c| state.range_to_bounds(&(at..at + c.len_utf8())));
            let blank = shape("0".into()).width;
            let width = match next {
                // A tab, and a character whose line wraps after it, get a plain block.
                Some(next) if next.origin.y == start.origin.y && c != Some('\t') => next.size.width,
                _ => blank,
            };
            let width = if width > px(0.) { width } else { blank };
            let extra = if covers { px(2.) } else { px(0.) };
            let block = Bounds::new(
                start.origin,
                gpui_kit::size(width + extra, start.size.height),
            );
            let letter = c
                .filter(|c| c.is_ascii_graphic())
                .map(|c| shape(c.to_string().into()));
            // Another character shows through, since its own glyph can need its neighbors.
            let shows = letter.is_some() || c.is_none_or(|c| c.is_whitespace());
            let color = if shows {
                theme.caret
            } else {
                theme.caret.opacity(0.5)
            };
            bounds.intersects(&block).then_some((block, letter, color))
        };
        let paint = move |bounds,
                          drawn: Option<(Bounds<Pixels>, Option<ShapedLine>, Hsla)>,
                          window: &mut Window,
                          cx: &mut App| {
            let Some((block, letter, color)) = drawn else {
                return;
            };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                if !focused {
                    window.paint_quad(outline(block, color, BorderStyle::Solid));
                    return;
                }
                window.paint_quad(fill(block, color));
                if let Some(letter) = letter {
                    let height = block.size.height;
                    letter
                        .paint(block.origin, height, TextAlign::Left, None, window, cx)
                        .ok();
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
}

/// Whether the app itself has the key in every place, as it has Ctrl-O on macOS.
pub fn is_window_key(key: &Keystroke, contexts: &[KeyContext], cx: &App) -> bool {
    let keymap = cx.key_bindings();
    let (bindings, more) = keymap
        .borrow()
        .bindings_for_input(std::slice::from_ref(key), contexts);
    more || !bindings.is_empty()
}

/// The key as Vim knows it, or None for one that Vim leaves alone.
fn vim_key(event: &KeystrokeEvent, inserts: bool, cx: &App) -> Option<Key> {
    let stroke = &event.keystroke;
    let mods = stroke.modifiers;
    let mut typed = stroke.key_char.iter().flat_map(|text| text.chars());
    let typed = typed.next().filter(|_| typed.next().is_none());
    if mods.platform {
        return None;
    }
    if event.input_preference == InputPreference::CharacterInput && (mods.alt || mods.control) {
        return typed.map(Key::Char);
    }
    if mods.alt {
        // Option types letters such as ß, which must not go into the text in Normal mode.
        let free = !inserts && !is_window_key(stroke, &event.context_stack, cx);
        return typed.filter(|_| free).map(Key::Char);
    }
    let mut letters = stroke.key.chars();
    let letter = letters.next().filter(|_| letters.next().is_none());
    if mods.control {
        let free = !mods.shift && !is_window_key(stroke, &[], cx);
        return letter.filter(|_| free).map(Key::Ctrl);
    }
    let named = match stroke.key.as_str() {
        "escape" => Key::Escape,
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "space" => Key::Char(' '),
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        _ => {
            let shifted = |c: char| {
                if mods.shift {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            };
            return typed.or(letter.map(shifted)).map(Key::Char);
        }
    };
    // With Shift, these select text, and Tab takes indentation away.
    let selects = !matches!(
        named,
        Key::Escape | Key::Enter | Key::Backspace | Key::Delete | Key::Char(_)
    );
    (!mods.shift || !selects).then_some(named)
}

fn position(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

fn byte(chars: &[char], position: usize) -> usize {
    chars[..position].iter().map(|c| c.len_utf8()).sum()
}

/// The selections in bytes. A block can have as many as the file has lines.
fn in_bytes(chars: &[char], selections: Selections) -> Selections {
    let mut places = Vec::with_capacity(chars.len() + 1);
    let mut at = 0;
    for c in chars {
        places.push(at);
        at += c.len_utf8();
    }
    places.push(at);
    let bytes =
        |(range, back): (Range<usize>, bool)| (places[range.start]..places[range.end], back);
    selections.into_iter().map(bytes).collect()
}

fn head(selections: &[(Range<usize>, bool)]) -> usize {
    match selections.first() {
        Some((range, true)) => range.start,
        Some((range, false)) => range.end,
        None => 0,
    }
}

/// The edit that ended at `cursor`. Of the same letters in a row, any can be the typed one.
fn typed_at(before: &str, span: &Span, cursor: usize) -> usize {
    let Some(at) = cursor
        .checked_sub(span.new.len())
        .filter(|at| *at < span.at)
    else {
        return span.at;
    };
    let after = Span::apply(before, std::slice::from_ref(span));
    let same = before.get(..at) == after.get(..at)
        && before.get(at + span.old.len()..) == after.get(cursor..);
    if same { at } else { span.at }
}

/// An editor as [`VimHost`] works on it.
pub struct Target<'a> {
    pub state: Entity<EditorState>,
    pub edits: &'a mut Edits,
    pub vim: &'a mut Editor,
    pub dialect: Option<Dialect>,
    /// The text cannot change. Commands that change it do nothing.
    pub fixed: bool,
}

impl Target<'_> {
    fn view<'a>(&self, cx: &'a mut App) -> View<'a> {
        let text = self.edits.text();
        View {
            text: text.chars().collect(),
            cursor: position(text, self.vim.cursor),
            dialect: self.dialect,
            visible: self.state.read(cx).visible_row_range().unwrap_or(0..1),
            clipboard: None,
            specs: cx.default_global::<Specs>(),
        }
    }
}

/// A view with editors that Vim's keys work in. It numbers them as it likes.
pub trait VimHost: Sized + 'static {
    fn vim_keys(&mut self) -> &mut Keys;

    fn vim_target(&mut self, ix: usize) -> Option<Target<'_>>;

    fn vim_find(&self, editor: &Entity<EditorState>) -> Option<usize>;

    /// The editor with the keyboard.
    fn vim_focused(&self, window: &Window, cx: &App) -> Option<usize>;

    /// Takes in what [`edits::put`] wrote, through [`Edits::follow`].
    fn vim_wrote(&mut self, ix: usize, by: By, window: &mut Window, cx: &mut Context<Self>);

    /// Undoes or redoes one of Vim's commands. Returns false when there is none.
    fn vim_undo(
        &mut self,
        ix: usize,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool;

    /// Does [`Effect::App`], [`Effect::Save`] and the like. Returns false when a macro must end.
    fn vim_effect(
        &mut self,
        ix: usize,
        effect: Effect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool;

    fn vim_say(&mut self, message: String, cx: &mut Context<Self>);

    /// Takes a key ahead of Vim. Returns whether the key is done, or None when it is Vim's.
    fn vim_before(
        &mut self,
        _ix: usize,
        _key: Key,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<bool> {
        None
    }

    /// Takes a key before Vim does, also when Vim's keys are off.
    fn first_keystroke(
        &mut self,
        _event: &KeystrokeEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }

    /// Insert mode was asked for in a text that cannot change.
    fn vim_refused(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Takes a key before the editor does. Returns whether it was Vim's.
    fn vim_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = self.vim_keys();
        if !keys.on {
            return false;
        }
        if let Some(prompt) = &keys.prompt
            && prompt.input.focus_handle(cx).is_focused(window)
        {
            return self.prompt_keystroke(event, window, cx);
        }
        let Some(ix) = self.vim_focused(window, cx) else {
            return false;
        };
        let Some(target) = self.vim_target(ix) else {
            return false;
        };
        let state = target.state.read(cx);
        if state.is_composing() {
            return false;
        }
        let selected = !state.selected_range().is_empty();
        let inserts = target.vim.vim.mode.inserts();
        let Some(key) = vim_key(event, inserts, cx) else {
            return false;
        };
        if let Some(done) = self.vim_before(ix, key, window, cx) {
            return done;
        }
        let Some(target) = self.vim_target(ix) else {
            return false;
        };
        let left = match key {
            Key::Escape => target.vim.vim.is_at_rest(),
            // There, Ctrl also copies and cuts.
            Key::Ctrl('c' | 'x') if !cfg!(target_os = "macos") => selected,
            Key::Ctrl(_) => false,
            _ => target.vim.vim.types(),
        };
        if left {
            return false;
        }
        self.vim_say(String::new(), cx);
        let step = |vim: &mut Vim, view: &mut View, shared: &mut crate::vim::Shared| {
            vim.key(key, view, shared)
        };
        match self.run_vim(ix, step, window, cx) {
            Some(reply) => {
                self.vim_effects(ix, reply.effects, 0, window, cx);
                true
            }
            None => false,
        }
    }

    /// Runs one step of the engine on an editor, and shows its text and its cursor.
    fn run_vim(
        &mut self,
        ix: usize,
        step: impl FnOnce(&mut Vim, &mut View, &mut crate::vim::Shared) -> Option<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Reply> {
        let playing = self.vim_keys().playing.is_some();
        let target = self.vim_target(ix)?;
        let wanted = target.vim.vim.wants_clipboard() || target.vim.vim.asks();
        let clipboard = wanted.then(|| cx.read_from_clipboard()?.text()).flatten();
        // The view borrows the app, so the shared state leaves it for a moment.
        let mut engine = std::mem::take(cx.default_global::<Engine>());
        let mut view = target.view(cx);
        view.clipboard = clipboard;
        let reply = step(&mut target.vim.vim, &mut view, &mut engine.0);
        let View { text, cursor, .. } = view;
        cx.set_global(engine);
        let reply = reply?;
        let inserts = target.vim.vim.mode.inserts();
        let changed = !target.edits.text().chars().eq(text.iter().copied());
        if target.fixed && (changed || inserts) {
            target.vim.vim.stop();
            self.show_in_vim(ix, cx);
            if inserts {
                self.vim_refused(window, cx);
            } else {
                self.vim_say("This text cannot be changed".into(), cx);
            }
            return Some(reply);
        }
        // `u` takes back what was typed in Insert mode with the command that started it.
        if inserts || playing {
            target.edits.hold();
        }
        let state = target.state.clone();
        let cursor = byte(&text, cursor);
        for effect in &reply.effects {
            // The view goes first, or the editor scrolls to the cursor too.
            if let Effect::ScrollLines(lines) = effect {
                state.update(cx, |state, cx| {
                    let line = state.line_height().map_or(0., f32::from);
                    state.scroll_by_y_f64(-f64::from(line) * *lines as f64, cx);
                });
            }
        }
        if changed {
            let new: String = text.iter().collect();
            edits::put(&state, &new, cursor, window, cx);
            let parinfer = !reply.by_command;
            self.vim_wrote(ix, By::Vim { parinfer }, window, cx);
        } else {
            target.vim.cursor = cursor;
        }
        if !inserts && !playing {
            self.vim_target(ix)?.edits.release();
        }
        self.show_in_vim(ix, cx);
        self.mark_matches(ix, cx);
        Some(reply)
    }

    /// Selects in the editor what Vim has selected.
    fn show_in_vim(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        let view = target.view(cx);
        let selections = in_bytes(&view.text, target.vim.vim.selections(&view));
        target.vim.shown = target.state.update(cx, |state, cx| {
            if state.selections() != selections {
                state.set_selections(selections, cx);
            }
            state.selections()
        });
        target.edits.selected(target.vim.shown.clone());
        cx.notify();
    }

    /// Takes in what [`crate::vim`] did not do itself: typing, Parinfer's corrections, clicks,
    /// and the app's own commands. `typed_to` is where the cursor was after the typing.
    fn follow_in_vim(
        &mut self,
        ix: usize,
        stages: &[Stage],
        by: By,
        typed_to: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.vim_keys().on {
            return;
        }
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        let Editor {
            vim, cursor, shown, ..
        } = target.vim;
        let by_vim = matches!(by, By::Vim { .. });
        for (nth, stage) in stages.iter().enumerate().skip(usize::from(by_vim)) {
            let typed = by == By::User && nth == 0;
            let mut text = stage.before.clone();
            for span in &stage.spans {
                let at = if typed && stage.spans.len() == 1 {
                    typed_at(&text, span, typed_to)
                } else {
                    span.at
                };
                let new: Vec<char> = span.new.chars().collect();
                let removed = span.old.chars().count();
                vim.follow(position(&text, at), removed, &new, typed);
                text.replace_range(span.at..span.at + span.old.len(), &span.new);
            }
        }
        let now = target.edits.selections().to_vec();
        if by_vim {
            let text: Vec<char> = target.edits.text().chars().collect();
            let at = position(target.edits.text(), head(&now));
            *cursor = byte(&text, vim.settle(&text, at));
            return;
        }
        if stages.is_empty() && now == *shown {
            return;
        }
        // The old place can be past the end of the new text.
        *cursor = head(&now);
        cx.notify();
        if vim.mode.inserts() || now.len() > 1 {
            if stages.is_empty() && vim.mode.inserts() {
                // What is typed at another place is another command to undo.
                target.edits.release();
                target.edits.hold();
            }
            *shown = now;
            return;
        }
        self.select_in_vim(ix, cx);
    }

    /// Takes over the editor's own selection, in Normal and Visual mode.
    fn select_in_vim(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        let mut view = target.view(cx);
        let Some((range, back)) = target.edits.selections().first().cloned() else {
            return;
        };
        let text = target.edits.text();
        let selected = position(text, range.start)..position(text, range.end);
        target.vim.vim.selection_changed(selected, back, &mut view);
        target.vim.cursor = byte(&view.text, view.cursor);
        if target.vim.vim.mode == Mode::Normal {
            self.show_in_vim(ix, cx);
        } else {
            // What Vim would show can be less, and Shift with an arrow could then not go on.
            target.vim.shown = target.edits.selections().to_vec();
        }
    }

    /// Undo leaves a cursor and no selection, as in Vim.
    fn follow_undo_in_vim(&mut self, ix: usize, stages: &[Stage], cx: &mut Context<Self>) {
        if !self.vim_keys().on {
            return;
        }
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        if !target.vim.vim.mode.inserts() {
            let at = target
                .edits
                .selections()
                .iter()
                .map(|(range, _)| range.start);
            let at = at.min().unwrap_or(0);
            target.edits.selected(vec![(at..at, false)]);
        }
        self.follow_in_vim(ix, stages, By::Command, 0, cx);
    }

    /// Does what the engine cannot. Returns false when a macro must end.
    fn vim_effects(
        &mut self,
        ix: usize,
        effects: Vec<Effect>,
        depth: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for effect in effects {
            let goes_on = match effect {
                Effect::ScrollLines(_) => true,
                Effect::Prompt(mark, start) => {
                    self.open_prompt(ix, mark, start, window, cx);
                    true
                }
                Effect::Undo | Effect::Redo => {
                    let redo = effect == Effect::Redo;
                    let done = self.vim_undo(ix, redo, window, cx);
                    if !done {
                        let what = if redo { "redo" } else { "undo" };
                        self.vim_say(format!("There is nothing to {what}"), cx);
                    }
                    done
                }
                Effect::ScrollTo(place) => {
                    if let Some(target) = self.vim_target(ix) {
                        let above = &target.edits.text()[..target.vim.cursor];
                        scroll_row(&target.state, above.matches('\n').count(), place, cx);
                    }
                    true
                }
                Effect::Message(message) => {
                    self.vim_say(message, cx);
                    true
                }
                Effect::Copy(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    true
                }
                Effect::Play(groups) => self.play(ix, groups, depth, window, cx),
                effect => self.vim_effect(ix, effect, window, cx),
            };
            if !goes_on {
                return false;
            }
        }
        cx.notify();
        true
    }

    /// Plays groups of keys. A command that fails ends its group, and with one group, the macro.
    fn play(
        &mut self,
        ix: usize,
        groups: Vec<Vec<Key>>,
        depth: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let first = self.vim_keys().playing.is_none();
        let started = *self.vim_keys().playing.get_or_insert_with(Instant::now);
        let single = groups.len() == 1;
        let mut played = true;
        'groups: for keys in groups {
            for key in keys {
                if depth > DEEPEST_MACRO || started.elapsed() > LONGEST_MACRO {
                    self.vim_say("The macro did not end, so it was stopped".into(), cx);
                    played = false;
                    break 'groups;
                }
                let step = |vim: &mut Vim, view: &mut View, shared: &mut crate::vim::Shared| {
                    Some(vim.play_key(key, view, shared))
                };
                let Some(reply) = self.run_vim(ix, step, window, cx) else {
                    played = false;
                    break 'groups;
                };
                let failed = reply.failed;
                if !self.vim_effects(ix, reply.effects, depth + 1, window, cx) || failed {
                    played = !single;
                    break;
                }
            }
        }
        if first {
            self.vim_keys().playing = None;
            if let Some(target) = self.vim_target(ix)
                && !target.vim.vim.mode.inserts()
            {
                target.edits.release();
            }
        }
        played
    }

    fn open_prompt(
        &mut self,
        ix: usize,
        mark: char,
        start: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        let editor = target.state.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(start.clone()));
        input.update(cx, |input, cx| {
            input.set_selected_range(start.len()..start.len(), cx);
            input.focus(window, cx);
        });
        let _events = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::Change => this.preview_search(cx),
            InputEvent::Blur => this.close_prompt(window, cx),
            _ => {}
        });
        self.vim_keys().prompt = Some(Prompt {
            mark,
            scroll: editor.read(cx).scroll_y_f64(),
            editor,
            input,
            recalled: 0,
            typed: start,
            _events,
        });
        cx.notify();
    }

    fn prompt_keystroke(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(prompt) = &mut self.vim_keys().prompt else {
            return false;
        };
        let input = prompt.input.read(cx);
        if input.is_composing() {
            return false;
        }
        let empty = input.value().is_empty();
        let selected = !input.selected_range().is_empty();
        match vim_key(event, true, cx) {
            Some(Key::Ctrl('c')) if selected && !cfg!(target_os = "macos") => return false,
            Some(Key::Backspace) if !empty => return false,
            Some(Key::Escape | Key::Ctrl('[' | 'c') | Key::Backspace) => {
                let editor = prompt.editor.clone();
                editor.update(cx, |editor, cx| editor.focus(window, cx));
                self.close_prompt(window, cx);
            }
            Some(Key::Enter) => {
                let text = input.value().to_string();
                let (editor, scroll) = (prompt.editor.clone(), prompt.scroll);
                self.vim_keys().prompt = None;
                editor.update(cx, |editor, cx| {
                    // The search starts from the cursor, and shows from there too.
                    editor.set_scroll_y_f64(scroll, cx);
                    editor.focus(window, cx);
                });
                let Some(ix) = self.vim_find(&editor) else {
                    return true;
                };
                let step = |vim: &mut Vim, view: &mut View, shared: &mut crate::vim::Shared| {
                    Some(vim.answer(&text, view, shared))
                };
                if let Some(reply) = self.run_vim(ix, step, window, cx) {
                    self.vim_effects(ix, reply.effects, 0, window, cx);
                }
            }
            Some(key @ (Key::Up | Key::Down | Key::Ctrl('p' | 'n'))) => {
                let older = matches!(key, Key::Up | Key::Ctrl('p'));
                if prompt.recalled == 0 {
                    prompt.typed = input.value().to_string();
                }
                // Only lines that start with what was typed.
                let engine = cx.try_global::<Engine>();
                let history = engine.map_or(&[][..], |engine| engine.0.history(prompt.mark));
                let starts = |line: &&String| line.starts_with(&prompt.typed);
                let found: Vec<&String> = history.iter().rev().filter(starts).collect();
                prompt.recalled = if older {
                    (prompt.recalled + 1).min(found.len())
                } else {
                    prompt.recalled.saturating_sub(1)
                };
                let line = match prompt.recalled {
                    0 => prompt.typed.clone(),
                    nth => found[nth - 1].clone(),
                };
                prompt.input.clone().update(cx, |input, cx| {
                    let end = line.len();
                    input.set_value(line, window, cx);
                    input.set_selected_range(end..end, cx);
                });
                self.preview_search(cx);
            }
            _ => return false,
        }
        true
    }

    /// Gives up what was typed at the prompt.
    fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.vim_keys().prompt.take() else {
            return;
        };
        cx.notify();
        let line = prompt.input.read(cx).value();
        let engine = &mut cx.default_global::<Engine>().0;
        engine.remember_line(prompt.mark, &line);
        prompt.editor.update(cx, |editor, cx| {
            editor.set_scroll_y_f64(prompt.scroll, cx);
        });
        let Some(ix) = self.vim_find(&prompt.editor) else {
            return;
        };
        let focused = self.vim_focused(window, cx) == Some(ix);
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        let vim = &mut target.vim.vim;
        vim.cancel_prompt();
        // After Ctrl-O, Insert mode comes back.
        if focused && vim.mode == Mode::Normal && !vim.is_at_rest() {
            let step = |vim: &mut Vim, view: &mut View, shared: &mut crate::vim::Shared| {
                vim.key(Key::Escape, view, shared)
            };
            self.run_vim(ix, step, window, cx);
        }
        self.mark_matches(ix, cx);
    }

    /// Shows where the search typed so far goes.
    fn preview_search(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.vim_keys().prompt.as_ref().filter(|p| p.mark != ':') else {
            return;
        };
        let (source, scroll) = (prompt.input.read(cx).value().to_string(), prompt.scroll);
        let (forward, editor) = (prompt.mark == '/', prompt.editor.clone());
        let Some(ix) = self.vim_find(&editor) else {
            return;
        };
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        let view = target.view(cx);
        let found = (!source.is_empty())
            .then(|| crate::vim::Shared::preview(&source, forward, &view))
            .flatten();
        let found = found.map(|range| byte(&view.text, range.start)..byte(&view.text, range.end));
        target.vim.marked = Some(Marked::Preview);
        let style = match_style(cx);
        let marked = found.iter().filter(|range| !range.is_empty());
        let marked = marked.map(|range| TextDecoration::new(range.clone(), style));
        target.vim.matches.set(marked.collect(), cx);
        let row = found.map(|range| {
            let above = &target.edits.text()[..range.start];
            above.matches('\n').count()
        });
        let on_screen = editor.read(cx).visible_row_range().unwrap_or(0..0);
        match row {
            Some(row) if on_screen.contains(&row) => {}
            Some(row) => scroll_row(&editor, row, Row::Middle, cx),
            None => editor.update(cx, |editor, cx| editor.set_scroll_y_f64(scroll, cx)),
        }
    }

    /// Marks what the last search finds, until `:noh`.
    fn mark_matches(&mut self, ix: usize, cx: &mut Context<Self>) {
        let keys = self.vim_keys();
        if keys.prompt.is_some() {
            return;
        }
        let on = keys.on;
        let Some(target) = self.vim_target(ix) else {
            return;
        };
        let engine = cx.try_global::<Engine>().filter(|_| on);
        let engine = engine.map(|engine| &engine.0);
        let Some((engine, pattern)) = engine.and_then(|e| Some((e, e.highlighted()?))) else {
            // A change of the marks comes back here.
            if target.vim.marked.take().is_some() {
                target.vim.matches.clear(cx);
            }
            return;
        };
        let text = target.state.read(cx).text().clone();
        let now = Marked::Matches(text, pattern.to_string());
        if target.vim.marked.as_ref() == Some(&now) {
            return;
        }
        target.vim.marked = Some(now);
        let chars: Vec<char> = target.edits.text().chars().collect();
        let found = engine.matches(&chars, MAX_MATCHES);
        let found = in_bytes(&chars, found.into_iter().map(|m| (m, false)).collect());
        let style = match_style(cx);
        let marks = found
            .into_iter()
            .map(|(range, _)| TextDecoration::new(range, style));
        target.vim.matches.set(marks.collect(), cx);
    }

    /// Follows the setting in the first `editors` editors. Returns whether it changed.
    fn apply_vim(&mut self, editors: usize, cx: &mut Context<Self>) -> bool {
        let on = settings::get(cx).vim;
        let keys = self.vim_keys();
        if on == keys.on {
            return false;
        }
        keys.on = on;
        keys.prompt = None;
        for ix in 0..editors {
            if let Some(target) = self.vim_target(ix) {
                target.vim.vim = Vim::default();
                target.edits.release();
            }
            if on {
                self.select_in_vim(ix, cx);
            }
            self.mark_matches(ix, cx);
        }
        true
    }
}

fn match_style(cx: &App) -> HighlightStyle {
    HighlightStyle {
        background_color: Some(cx.theme().warning.opacity(0.3)),
        ..Default::default()
    }
}

/// Scrolls until a row is where `place` says.
fn scroll_row(editor: &Entity<EditorState>, row: usize, place: Row, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let Some(line) = editor.line_height() else {
            return;
        };
        let view = editor.input_bounds();
        let wanted = match place {
            Row::Top => px(0.),
            Row::Middle => (view.size.height - line) / 2.,
            Row::Bottom => view.size.height - line,
        };
        match editor.row_bounds(row) {
            Some(now) => {
                let by = wanted - (now.origin.y - view.origin.y);
                editor.scroll_by_y_f64(f64::from(f32::from(by)), cx);
            }
            // Without its layout, a row counts as one line.
            None => {
                let y = f64::from(f32::from(wanted)) - row as f64 * f64::from(f32::from(line));
                editor.set_scroll_y_f64(y.min(0.), cx);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Span, byte, in_bytes, position, typed_at};

    #[test]
    fn a_letter_typed_among_the_same_letters_is_where_it_was_typed() {
        let typed = |before: &str, after: &str, cursor| {
            typed_at(before, &Span::between(before, after).unwrap(), cursor)
        };
        assert_eq!(typed("(aab)", "(aaab)", 2), 1);
        assert_eq!(typed("(aab)", "(aaab)", 4), 3);
        assert_eq!(typed("aaa", "aa", 1), 1);
        assert_eq!(typed("ab", "axb", 2), 1);
        assert_eq!(typed("éé", "ééé", 2), 0);
        assert_eq!(typed("ab", "b", 0), 0);
    }

    #[test]
    fn places_count_characters_in_the_engine_and_bytes_in_the_editor() {
        let text = "aéλ(b)";
        let chars: Vec<char> = text.chars().collect();
        assert_eq!((position(text, 5), byte(&chars, 3)), (3, 5));
        assert_eq!(
            in_bytes(&chars, vec![(1..3, true), (6..6, false)]),
            [(1..5, true), (8..8, false)]
        );
    }
}
