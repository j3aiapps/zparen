//! Search in the project: the query, its results, replacing them, and the references to a name.

use crate::core;
use crate::nav::{self, Place};
use crate::rename::{self, Plan};
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;
use zparen_core::ops::Definition;
use zparen_core::search::{LineMatch, Query, SearchResult};
use zparen_core::workbench::{Request, Response};

pub enum SearchEvent {
    Open(PathBuf, Place),
    /// Replace every match in these files.
    Replace(Query, String, Vec<String>),
    /// Make the rename in the plan.
    Rename,
    Closed,
}

impl EventEmitter<SearchEvent> for SearchPanel {}

/// A row of the list.
#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Line(usize, usize),
    Reference(usize),
    PlanFile(usize),
    PlanSpot(usize, usize),
}

pub struct SearchPanel {
    pattern: Entity<InputState>,
    replacement: Entity<InputState>,
    replacing: bool,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
    root: PathBuf,
    result: Option<SearchResult>,
    error: Option<SharedString>,
    /// Files whose matches are hidden.
    collapsed: HashSet<String>,
    references: Option<(String, Vec<Definition>)>,
    /// A rename across the project that waits for the user. It takes the list's place.
    plan: Option<Plan>,
    rows: Vec<Row>,
    /// The search under way. A new one takes its place and stops it.
    searching: Task<()>,
    _events: Subscription,
}

impl SearchPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pattern = cx.new(|cx| InputState::new(window, cx).placeholder("Search project"));
        let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace"));
        let _events = cx.subscribe(&pattern, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.plan = None;
                this.search(cx);
            }
        });
        Self {
            pattern,
            replacement,
            replacing: false,
            case_sensitive: false,
            whole_word: false,
            regex: false,
            root: PathBuf::new(),
            result: None,
            error: None,
            collapsed: HashSet::new(),
            references: None,
            plan: None,
            rows: Vec::new(),
            searching: Task::ready(()),
            _events,
        }
    }

    pub fn set_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.root = root;
        self.references = None;
        self.plan = None;
        self.search(cx);
    }

    pub fn show_plan(&mut self, plan: Plan, cx: &mut Context<Self>) {
        self.plan = Some(plan);
        self.list_rows(cx);
    }

    pub fn plan(&self) -> Option<&Plan> {
        self.plan.as_ref()
    }

    pub fn drop_plan(&mut self, cx: &mut Context<Self>) {
        self.plan = None;
        self.list_rows(cx);
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        [&self.pattern, &self.replacement]
            .into_iter()
            .any(|input| input.focus_handle(cx).is_focused(window))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.pattern.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    pub fn show_references(
        &mut self,
        name: String,
        items: Vec<Definition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pattern
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.references = Some((name, items));
        self.plan = None;
        self.search(cx);
    }

    fn query(&self, cx: &App) -> Query {
        Query {
            pattern: self.pattern.read(cx).value().to_string(),
            regex: self.regex,
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
        }
    }

    /// Searches again, once typing pauses.
    pub fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        if query.pattern.is_empty() {
            self.searching = Task::ready(());
            (self.result, self.error) = (None, None);
            return self.list_rows(cx);
        }
        self.searching = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let Ok(reply) = this.update(cx, |_, cx| core::request(Request::Search { query }, cx))
            else {
                return;
            };
            let reply = reply.await;
            this.update(cx, |this, cx| {
                match reply {
                    Ok(Response::Search(result)) => {
                        (this.result, this.error) = (Some(result), None)
                    }
                    Ok(_) => {}
                    Err(message) => this.error = Some(message.into()),
                }
                this.list_rows(cx);
            })
            .ok();
        });
    }

    fn list_rows(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        if let Some(plan) = &self.plan {
            for (f, file) in plan.files.iter().enumerate() {
                self.rows.push(Row::PlanFile(f));
                self.rows
                    .extend((0..file.spots.len()).map(|s| Row::PlanSpot(f, s)));
            }
        } else if let Some(result) = &self.result {
            for (f, file) in result.files.iter().enumerate() {
                self.rows.push(Row::File(f));
                if !self.collapsed.contains(&file.path) {
                    self.rows
                        .extend((0..file.lines.len()).map(|l| Row::Line(f, l)));
                }
            }
        } else if let Some((_, items)) = &self.references {
            self.rows.extend((0..items.len()).map(Row::Reference));
        }
        cx.notify();
    }

    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let Some(result) = &self.result else { return };
        let files = result.files.iter().map(|f| f.path.clone()).collect();
        let replacement = self.replacement.read(cx).value().to_string();
        cx.emit(SearchEvent::Replace(self.query(cx), replacement, files));
    }

    fn relative(&self, path: &str) -> String {
        Path::new(path)
            .strip_prefix(&self.root)
            .map_or_else(|_| path.into(), |p| p.display().to_string())
    }

    fn summary(&self) -> Option<String> {
        if let Some(plan) = &self.plan {
            let all = plan.files.iter().map(|f| f.spots.len()).sum();
            let more = if plan.truncated {
                ". The search stopped early, so some uses may be missing"
            } else {
                ""
            };
            return Some(format!(
                "Rename {} to {}: {} of {}{more}",
                plan.symbol,
                plan.new,
                plan.ticked().0,
                rename::count(all, "place")
            ));
        }
        if let Some(result) = &self.result {
            return Some(match result.matches {
                0 => "No results".into(),
                n => format!(
                    "{} in {}{}",
                    rename::count(n, "result"),
                    rename::count(result.files.len(), "file"),
                    if result.truncated {
                        " (stopped early)"
                    } else {
                        ""
                    }
                ),
            });
        }
        let (name, items) = self.references.as_ref()?;
        Some(format!("References to {name}: {}", items.len()))
    }

    fn render_row(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let row = h_flex()
            .id(ix)
            .w_full()
            .h(px(22.))
            .px_3()
            .gap_2()
            .text_sm()
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(|s| s.bg(theme.list_hover));
        let quiet = |text: String| {
            div()
                .flex_none()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let Some(kind) = self.rows.get(ix).copied() else {
            return row.into_any_element();
        };
        if let Some(plan) = &self.plan {
            return match kind {
                Row::PlanFile(f) => {
                    let file = &plan.files[f];
                    row.cursor_default()
                        .child(gpui_kit::component::Icon::new(IconName::File).xsmall())
                        .child(div().flex_1().truncate().child(self.relative(&file.path)))
                        .child(quiet(file.spots.len().to_string()))
                        .into_any_element()
                }
                Row::PlanSpot(f, s) => {
                    let file = &plan.files[f];
                    let spot = &file.spots[s];
                    let place = Place::Line(spot.line.line, spot.line.spans[0].0);
                    let path = PathBuf::from(&file.path);
                    let line = spot.line.line;
                    row.child(
                        Checkbox::new(("place", ix))
                            .checked(spot.checked)
                            .accessibility_label(format!("Rename line {line}"))
                            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                cx.stop_propagation();
                                if let Some(plan) = &mut this.plan {
                                    plan.files[f].spots[s].checked = *on;
                                }
                                cx.notify();
                            })),
                    )
                    .child(quiet(line.to_string()).w(px(30.)).text_right())
                    .child(marked(&spot.line, cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SearchEvent::Open(path.clone(), place))
                    }))
                    .into_any_element()
                }
                _ => row.into_any_element(),
            };
        }
        match (kind, &self.result, &self.references) {
            (Row::File(f), Some(result), _) => {
                let file = &result.files[f];
                let path = file.path.clone();
                let icon = if self.collapsed.contains(&path) {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                };
                row.role(Role::Button)
                    .aria_label(self.relative(&path))
                    .test_support()
                    .child(gpui_kit::component::Icon::new(icon).xsmall())
                    .child(div().flex_1().truncate().child(self.relative(&path)))
                    .child(quiet(file.lines.len().to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.remove(&path) {
                            this.collapsed.insert(path.clone());
                        }
                        this.list_rows(cx);
                    }))
                    .into_any_element()
            }
            (Row::Line(f, l), Some(result), _) => {
                let file = &result.files[f];
                let line = &file.lines[l];
                let place = Place::Line(line.line, line.spans.first().map_or(0, |s| s.0));
                let path = PathBuf::from(&file.path);
                row.role(Role::Button)
                    .aria_label(line.text.trim().to_string())
                    .test_support()
                    .child(quiet(line.line.to_string()).w(px(30.)).text_right())
                    .child(marked(line, cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SearchEvent::Open(path.clone(), place))
                    }))
                    .into_any_element()
            }
            (Row::Reference(i), _, Some((_, items))) => {
                let item = &items[i];
                let place = item.location.as_ref().and_then(|at| {
                    Some((nav::file_of(at)?, Place::Offset(at.offset.unwrap_or(0))))
                });
                let file = place.as_ref().map_or("no source".into(), |(path, _)| {
                    self.relative(&path.display().to_string())
                });
                row.role(Role::Button)
                    .aria_label(item.label.clone())
                    .test_support()
                    .child(div().flex_1().truncate().child(item.label.clone()))
                    .child(quiet(file))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Some((path, place)) = place.clone() {
                            cx.emit(SearchEvent::Open(path, place));
                        }
                    }))
                    .into_any_element()
            }
            _ => row.into_any_element(),
        }
    }
}

/// A line of code with its matches marked.
fn marked(line: &LineMatch, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (text, marks) = excerpt(line);
    let mark = HighlightStyle {
        background_color: Some(theme.warning.opacity(0.35)),
        ..Default::default()
    };
    let text = StyledText::new(text).with_highlights(marks.into_iter().map(|m| (m, mark)));
    div()
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .child(text)
}

/// A line without its indentation, cut so its first match shows, with the matches in it.
fn excerpt(line: &LineMatch) -> (String, Vec<Range<usize>>) {
    let chars: Vec<char> = line.text.chars().collect();
    let first = line.spans.first().map_or(0, |s| s.0);
    let indent = chars.iter().take_while(|c| c.is_whitespace()).count();
    // The sidebar is narrow, so little goes before the match.
    let from = if first > indent + 20 {
        first - 12
    } else {
        indent.min(first)
    };
    let mut out = String::from(if from > indent { "…" } else { "" });
    let mut marks: Vec<Range<usize>> = Vec::new();
    for (i, c) in chars.iter().enumerate().skip(from).take(240) {
        let start = out.len();
        out.push(*c);
        if line.spans.iter().any(|(a, b)| (*a..*b).contains(&i)) {
            match marks.last_mut().filter(|m| m.end == start) {
                Some(mark) => mark.end = out.len(),
                None => marks.push(start..out.len()),
            }
        }
    }
    (out, marks)
}

impl Render for SearchPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let toggle = |id: &'static str, label: &'static str, tip: &'static str, on: bool| {
            Toggle::new(id)
                .label(label)
                .tooltip(tip)
                .xsmall()
                .checked(on)
        };
        let toggles = h_flex()
            .gap_0p5()
            .child(
                toggle("case", "Aa", "Match case", self.case_sensitive).on_click(cx.listener(
                    |this, on: &bool, _, cx| {
                        this.case_sensitive = *on;
                        this.search(cx);
                    },
                )),
            )
            .child(
                toggle("word", "ab", "Match whole word", self.whole_word).on_click(cx.listener(
                    |this, on: &bool, _, cx| {
                        this.whole_word = *on;
                        this.search(cx);
                    },
                )),
            )
            .child(
                toggle("regex", ".*", "Use a regular expression", self.regex).on_click(
                    cx.listener(|this, on: &bool, _, cx| {
                        this.regex = *on;
                        this.search(cx);
                    }),
                ),
            );
        let found = self.result.as_ref().is_some_and(|r| r.matches > 0);
        let replace_row = self.replacing.then(|| {
            h_flex()
                .gap_1()
                .pl(px(26.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.replacement).small().aria_label("Replace")),
                )
                .child(
                    Button::new("replace-all")
                        .small()
                        .label("All")
                        .tooltip("Replace every match")
                        .disabled(!found)
                        .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                )
        });
        let plan = self.plan.as_ref().map(|plan| {
            let (places, files) = plan.ticked();
            let unsure = plan.files.iter().any(|f| f.spots.iter().any(|s| !s.sure));
            v_flex()
                .gap_1()
                .children(unsure.then(|| {
                    div().text_xs().text_color(theme.muted_foreground).child("Unticked places are ones Lisp could not read, such as code in a package that is not loaded. Tick them to rename them too.")
                }))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("rename-all")
                                .small()
                                .primary()
                                .label(format!("Rename {places} in {}", rename::count(files, "file")))
                                .disabled(places == 0)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(SearchEvent::Rename))),
                        )
                        .child(
                            Button::new("cancel-rename")
                                .small()
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| this.drop_plan(cx))),
                        ),
                )
        });
        let icon = if self.replacing {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let this = cx.entity();
        v_flex()
            .size_full()
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(SearchEvent::Closed);
            }))
            .child(
                v_flex()
                    .flex_none()
                    .gap_1()
                    .px_2()
                    .pb_2()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("show-replace")
                                    .ghost()
                                    .xsmall()
                                    .icon(icon)
                                    .tooltip("Show or hide Replace")
                                    .accessibility_label("Show or hide Replace")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.replacing = !this.replacing;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.pattern)
                                        .small()
                                        .suffix(toggles)
                                        .aria_label("Search project"),
                                ),
                            ),
                    )
                    .children(replace_row)
                    .children(
                        self.error
                            .clone()
                            .map(|e| div().text_xs().text_color(theme.danger).child(e)),
                    )
                    .children(self.summary().filter(|_| self.error.is_none()).map(|s| {
                        div()
                            .pt_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(s)
                    }))
                    .children(plan),
            )
            .when(!self.rows.is_empty(), |panel| {
                panel.child(
                    uniform_list("found", self.rows.len(), move |range, _, cx| {
                        this.update(cx, |this, cx| {
                            range.map(|ix| this.render_row(ix, cx)).collect::<Vec<_>>()
                        })
                    })
                    .flex_1()
                    .min_h_0(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{LineMatch, excerpt};

    fn line(text: &str, spans: &[(usize, usize)]) -> LineMatch {
        LineMatch {
            line: 1,
            text: text.into(),
            spans: spans.into(),
        }
    }

    #[test]
    fn marks_matches_in_a_line_without_its_indentation() {
        let (text, marks) = excerpt(&line("  (λ area area)", &[(5, 9), (10, 14)]));
        assert_eq!(text, "(λ area area)");
        let marked: Vec<_> = marks.into_iter().map(|m| &text[m]).collect();
        assert_eq!(marked, ["area", "area"]);
    }

    #[test]
    fn cuts_a_long_line_so_its_first_match_shows() {
        let long = format!("{}needle", "x".repeat(100));
        let (text, marks) = excerpt(&line(&long, &[(100, 106)]));
        assert!(text.starts_with('…') && text.len() < 50);
        assert_eq!(&text[marks[0].clone()], "needle");
    }

    #[test]
    fn keeps_a_match_in_the_indentation() {
        let (text, marks) = excerpt(&line("    x", &[(1, 2)]));
        assert_eq!((text.as_str(), marks.len()), ("   x", 1));
        assert_eq!(marks[0], 0..1);
    }
}
