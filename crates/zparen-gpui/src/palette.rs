//! The palette: a field over the list of what it finds, which is commands, files or definitions.

use crate::settings::Settings;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use std::rc::Rc;

/// As many as anyone looks through before typing more.
const SHOWN: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Commands,
    Files,
    Definitions,
    Packages,
}

impl Mode {
    fn placeholder(self) -> &'static str {
        match self {
            Mode::Commands => "Type a command…",
            Mode::Files => "Go to file…",
            Mode::Definitions => "Go to definition in file…",
            Mode::Packages => "The REPL's package…",
        }
    }
}

/// What an item of the palette does.
pub enum Choice {
    Run(Box<dyn Action>),
    Set(fn(&mut Settings)),
    Open(PathBuf),
    /// Goes to a character of the active file.
    GoTo(usize),
    /// Puts the REPL in a package.
    Package(String),
}

pub struct Item {
    pub label: SharedString,
    /// The key that does the same, or what the item is.
    pub hint: SharedString,
    pub choice: Choice,
}

pub enum PaletteEvent {
    Chosen(Rc<Item>),
}

impl EventEmitter<PaletteEvent> for Palette {}

/// How well the letters of `query` match `text` in their order. None when one is missing.
fn score(query: &str, text: &str) -> Option<f64> {
    let text: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let starts = |at: usize| {
        at == 0
            || matches!(text[at - 1], '/' | ':' | '.' | '_' | '-')
            || text[at - 1].is_whitespace()
    };
    let (mut score, mut from) = (0., 0);
    for wanted in query.chars().flat_map(char::to_lowercase) {
        let at = from + text[from..].iter().position(|c| *c == wanted)?;
        score += if at == from { 3. } else { 1. };
        if starts(at) {
            score += 2.;
        }
        from = at + 1;
    }
    // Of two equal matches, the shorter text is nearer to what was typed.
    let short = if query.is_empty() { 0. } else { 0.01 };
    Some(score - text.len() as f64 * short)
}

fn best(query: &str, items: &[Rc<Item>]) -> Vec<Rc<Item>> {
    let scored = items
        .iter()
        .filter_map(|i| Some((score(query, &i.label)?, i)));
    let mut scored: Vec<_> = scored.collect();
    scored.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    scored.truncate(SHOWN);
    scored.into_iter().map(|(_, item)| item.clone()).collect()
}

pub struct Palette {
    mode: Mode,
    items: Vec<Rc<Item>>,
    found: Vec<Rc<Item>>,
    command: Entity<CommandState>,
}

impl Palette {
    pub fn new(mode: Mode, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let command = cx.new(|cx| CommandState::new(window, cx));
        let mut palette = Self {
            mode,
            items: Vec::new(),
            found: Vec::new(),
            command,
        };
        palette.set_items(items, cx);
        palette
    }

    pub fn set_items(&mut self, items: Vec<Item>, cx: &mut Context<Self>) {
        self.items = items.into_iter().map(Rc::new).collect();
        let query = self.command.read(cx).query(cx);
        self.find(&query, cx);
    }

    fn find(&mut self, query: &str, cx: &mut Context<Self>) {
        self.found = best(query, &self.items);
        cx.notify();
    }
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.command.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.found.iter().map(|item| {
            let (label, hint) = (item.label.clone(), item.hint.clone());
            CommandItem::new().label(label.clone()).child(move |_, cx| {
                h_flex()
                    .w_full()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .when(!hint.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(hint.clone()),
                        )
                    })
            })
        });
        let (query, confirm) = (cx.weak_entity(), cx.weak_entity());
        div().w(px(620.)).max_w(relative(0.9)).child(
            Command::new(&self.command)
                .shadow_lg()
                .items(rows)
                .filterable(false)
                .placeholder(self.mode.placeholder())
                .max_h(window.viewport_size().height * 0.5)
                .empty(|_, _, _| div().p_3().text_sm().child("No matches"))
                .on_query(move |text, _, cx| {
                    query.update(cx, |this, cx| this.find(text, cx)).ok();
                })
                .on_confirm(move |at: IndexPath, _, cx| {
                    let choose = |this: &mut Self, cx: &mut Context<Self>| {
                        if let Some(item) = this.found.get(at.row) {
                            cx.emit(PaletteEvent::Chosen(item.clone()));
                        }
                    };
                    confirm.update(cx, choose).ok();
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, Item, best, score};
    use std::rc::Rc;

    fn found(query: &str, labels: &[&str]) -> Vec<String> {
        let item = |label: &&str| {
            Rc::new(Item {
                label: label.to_string().into(),
                hint: "".into(),
                choice: Choice::GoTo(0),
            })
        };
        let items: Vec<_> = labels.iter().map(item).collect();
        let labels = best(query, &items).into_iter();
        labels.map(|i| i.label.to_string()).collect()
    }

    #[test]
    fn letters_match_in_their_order() {
        assert!(score("svf", "Save File").is_some());
        assert_eq!(score("fs", "Save File"), None);
        assert_eq!(score("sS", "Save File"), None);
        assert_eq!(score("", "Save File"), Some(0.));
        assert!(score("éa", "ÉA İ").is_some());
    }

    #[test]
    fn runs_and_the_starts_of_words_come_first() {
        let commands = ["Structure: Slurp Forward", "Close Project", "Close"];
        assert_eq!(found("close", &commands), ["Close", "Close Project"]);
        assert_eq!(found("slurp f", &commands), ["Structure: Slurp Forward"]);
        let files = ["src/domain.lisp", "src/main.lisp"];
        assert_eq!(found("main", &files)[0], "src/main.lisp");
    }

    #[test]
    fn without_a_query_the_order_stays_and_the_list_is_short() {
        let names: Vec<_> = (0..90).map(|n| format!("{}{n}", "x".repeat(n))).collect();
        let labels: Vec<_> = names.iter().map(String::as_str).collect();
        assert_eq!(found("", &labels), names[..60]);
    }
}
