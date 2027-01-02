//! The inputs run in any REPL, and the box that searches them. They are kept in `history.json`
//! in ZParen's data folder.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// As many inputs as the file keeps, and as a search shows.
const KEPT: usize = 500;
const SHOWN: usize = 12;

const CONTEXT: &str = "HistorySearch";

actions!(history, [Older, Newer, CloseSearch]);

#[derive(Default)]
struct History {
    file: PathBuf,
    /// Oldest first. In a session it only grows, so a REPL can keep its place in it.
    inputs: Vec<String>,
}

impl Global for History {}

pub fn init(data_dir: &Path, cx: &mut App) {
    let file = data_dir.join("history.json");
    let text = std::fs::read(&file).unwrap_or_default();
    let inputs = serde_json::from_slice(&text).unwrap_or_default();
    cx.set_global(History { file, inputs });
    // The input would take these for itself.
    let at = Some("HistorySearch > Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-r", Older, at),
        KeyBinding::new("down", Older, at),
        KeyBinding::new("ctrl-s", Newer, at),
        KeyBinding::new("up", Newer, at),
        KeyBinding::new("escape", CloseSearch, at),
    ]);
}

pub fn inputs(cx: &App) -> &[String] {
    cx.try_global::<History>().map_or(&[], |h| &h.inputs)
}

pub fn remember(input: &str, cx: &mut App) {
    let history = cx.default_global::<History>();
    if history.inputs.last().is_some_and(|last| last == input) {
        return;
    }
    history.inputs.push(input.into());
    let kept = &history.inputs[history.inputs.len().saturating_sub(KEPT)..];
    let written = serde_json::to_vec(kept)
        .map_err(std::io::Error::other)
        .and_then(|text| std::fs::write(&history.file, text));
    if let Err(e) = written {
        eprintln!("zparen: cannot write {}: {e}", history.file.display());
    }
}

/// The inputs with `query` in them, newest first, each once.
fn find(inputs: &[String], query: &str) -> Vec<String> {
    let query = query.to_lowercase();
    let mut seen = HashSet::new();
    let found = inputs.iter().rev();
    let found = found.filter(|i| i.to_lowercase().contains(&query) && seen.insert(*i));
    found.take(SHOWN).cloned().collect()
}

/// Where `query` is in `line`, in any case.
fn matched(line: &str, query: &str) -> Option<Range<usize>> {
    let (lower, query) = (line.to_lowercase(), query.to_lowercase());
    // Some letters change their length with their case, and then no place is right.
    if query.is_empty() || lower.len() != line.len() {
        return None;
    }
    let at = lower.find(&query)?;
    let place = at..at + query.len();
    line.get(place.clone()).map(|_| place)
}

pub enum SearchEvent {
    /// Put this in the input, and run it if `run`.
    Pick {
        input: String,
        run: bool,
    },
    Close,
}

/// Finds an earlier input, as a shell's reverse search does.
pub struct HistorySearch {
    query: Entity<InputState>,
    found: Vec<String>,
    at: usize,
    scroll: ScrollHandle,
    _events: Subscription,
}

impl EventEmitter<SearchEvent> for HistorySearch {}

impl Focusable for HistorySearch {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl HistorySearch {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type part of an earlier input"));
        query.update(cx, |query, cx| query.focus(window, cx));
        let _events = cx.subscribe(&query, |this, _, event, cx| match event {
            InputEvent::Change => this.look(cx),
            InputEvent::PressEnter { secondary, .. } => this.pick(this.at, *secondary, cx),
            InputEvent::Blur => cx.emit(SearchEvent::Close),
            _ => {}
        });
        let mut this = Self {
            query,
            found: Vec::new(),
            at: 0,
            scroll: ScrollHandle::new(),
            _events,
        };
        this.look(cx);
        this
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        self.found = find(inputs(cx), &self.query.read(cx).value());
        self.go(0, cx);
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = at.min(self.found.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.at);
        cx.notify();
    }

    fn pick(&mut self, at: usize, run: bool, cx: &mut Context<Self>) {
        cx.emit(match self.found.get(at).cloned() {
            Some(input) => SearchEvent::Pick { input, run },
            None => SearchEvent::Close,
        });
    }

    fn render_row(&self, ix: usize, query: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let input = &self.found[ix];
        let line = input.lines().next().unwrap_or_default().to_string();
        let mark = HighlightStyle {
            color: Some(theme.primary),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let marks = matched(&line, query).map(|place| (place, mark));
        h_flex()
            .id(ix)
            .role(Role::Button)
            .aria_label(line.clone())
            .test_support()
            .flex_none()
            .px_3()
            .py_0p5()
            .cursor_pointer()
            .when(ix == self.at, |row| row.bg(theme.list_active))
            .hover(|row| row.bg(theme.list_hover))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(StyledText::new(line).with_highlights(marks)),
            )
            .children(input.contains('\n').then(|| {
                div()
                    .flex_none()
                    .text_color(theme.muted_foreground)
                    .child(" …")
            }))
            // A click must not take the focus first, because that closes the box.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.pick(ix, false, cx);
                }),
            )
    }
}

impl Render for HistorySearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.query.read(cx).value();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let run = if cfg!(target_os = "macos") {
            "↩ use · ⌘↩ run · ⌃R older"
        } else {
            "Enter use · Ctrl+Enter run · Ctrl+R older"
        };
        let none = self.found.is_empty().then(|| {
            div()
                .px_3()
                .py_1()
                .text_color(muted)
                .child(if inputs(cx).is_empty() {
                    "Nothing run yet."
                } else {
                    "No earlier input matches."
                })
        });
        let rows = (0..self.found.len()).map(|ix| self.render_row(ix, &query, cx));
        v_flex()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Older, _, cx| this.go(this.at + 1, cx)))
            .on_action(cx.listener(|this, _: &Newer, _, cx| this.go(this.at.saturating_sub(1), cx)))
            .on_action(cx.listener(|_, _: &CloseSearch, _, cx| cx.emit(SearchEvent::Close)))
            .max_h_full()
            .bg(theme.popover)
            .border_t_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .child(div().text_color(muted).child("Search history"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.query).small().aria_label("Search history")),
                    )
                    .child(div().text_xs().text_color(muted).child(run)),
            )
            .children(none)
            .child(
                v_flex()
                    .id("found")
                    .min_h_0()
                    .pb_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .children(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SHOWN, find, matched};

    #[test]
    fn a_search_gives_each_input_once_with_the_newest_first() {
        let inputs = ["(LOAD a)", "(f)", "(load b)", "(LOAD a)"].map(String::from);
        assert_eq!(find(&inputs, "load"), ["(LOAD a)", "(load b)"]);
        assert_eq!(find(&inputs, "").len(), 3);
        assert!(find(&inputs, "none").is_empty());
        let many: Vec<_> = (0..50).map(|n| n.to_string()).collect();
        assert_eq!(find(&many, "").len(), SHOWN);
    }

    #[test]
    fn the_match_is_marked_in_any_case() {
        assert_eq!(matched("(Load λ)", "load"), Some(1..5));
        assert_eq!(matched("(f λ)", "Λ"), Some(3..5));
        assert_eq!(matched("(f)", ""), None);
        // This letter is longer in lower case.
        assert_eq!(matched("İ load", "load"), None);
    }
}
