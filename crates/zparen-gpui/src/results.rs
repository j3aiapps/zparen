//! What Lisp answered about the code in a file: the value of a form, why it failed, or its
//! macros expanded. Each answer belongs to a form, goes where the form goes, and leaves when
//! the form changes.

use crate::edits::Span;
use crate::lisp::Dialect;
use crate::tree::{self, Text};
use std::ops::Range;

/// The most characters of an answer that stay on the form's line.
const ON_LINE: usize = 60;
/// The most lines of a block that show at once. The rest scrolls.
const LINES: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Pending(&'static str),
    Value(String),
    Error(String),
    /// A text under the form's last line.
    Block(String),
    Steps(Steps),
}

impl Shown {
    /// The text at the end of the form's line, or None for a block under it.
    pub fn on_line(&self) -> Option<String> {
        let (lead, text) = match self {
            Shown::Pending(text) => ("… ", *text),
            Shown::Value(text) => ("⇒ ", text.as_str()),
            Shown::Error(text) => ("", text.as_str()),
            Shown::Block(_) | Shown::Steps(_) => return None,
        };
        Some(format!("{lead}{}", one_line(text)))
    }

    /// The lines of a block's text, before it is cut to what shows at once.
    fn text(&self) -> Option<&str> {
        match self {
            Shown::Block(text) => Some(text),
            Shown::Steps(steps) => Some(&steps.shown.text),
            _ => None,
        }
    }

    /// The editor's rows that a block takes, with its head and the space around it.
    pub fn rows(&self) -> usize {
        let Some(text) = self.text() else { return 0 };
        let head = matches!(self, Shown::Steps(_)) as usize;
        text.split('\n').count().min(LINES) + head + 1
    }
}

fn one_line(text: &str) -> String {
    let mut words = text.split_whitespace();
    let mut line = String::new();
    let mut long = 0;
    while let Some(word) = words.next().filter(|_| long <= ON_LINE) {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        long = line.chars().count();
    }
    if long > ON_LINE {
        line = line.chars().take(ON_LINE - 1).collect();
        line.push('…');
    }
    line
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: u64,
    /// The bytes of the form it is about.
    pub range: Range<usize>,
    pub shown: Shown,
}

/// The answers in one file.
#[derive(Default)]
pub struct Results {
    items: Vec<Item>,
    last_id: u64,
}

impl Results {
    /// In the order that they show.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Shows an answer in place of the last one for the form that starts there.
    pub fn put(&mut self, range: Range<usize>, shown: Shown) -> u64 {
        self.last_id += 1;
        self.items.retain(|i| i.range.start != range.start);
        let at = self.items.partition_point(|i| i.range.end <= range.end);
        let id = self.last_id;
        self.items.insert(at, Item { id, range, shown });
        id
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Shown> {
        let item = self.items.iter_mut().find(|i| i.id == id)?;
        Some(&mut item.shown)
    }

    pub fn clear(&mut self) -> bool {
        !std::mem::take(&mut self.items).is_empty()
    }

    /// Moves the answers with the text. An edit in a form, or right beside it, ends its answer.
    pub fn follow(&mut self, spans: &[Span]) {
        for span in spans {
            let end = span.at + span.old.len();
            self.items
                .retain(|i| end < i.range.start || span.at > i.range.end);
            for item in &mut self.items {
                if end < item.range.start {
                    let moved = |at: usize| at - span.old.len() + span.new.len();
                    item.range = moved(item.range.start)..moved(item.range.end);
                }
            }
        }
    }
}

/// A macro form inside an expansion. `start` is the character where its list starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub name: String,
    pub start: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expansion {
    pub text: String,
    pub macros: Vec<Spot>,
}

impl Expansion {
    /// The form that starts at a character.
    pub fn form(&self, dialect: Dialect, start: usize) -> Option<String> {
        let text = Text::new(&self.text);
        let (from, to) = tree::form_from(dialect, &text, start)?;
        Some(text.slice(from, to))
    }

    /// Puts `inner`, the expansion of the form at `start`, in place of that form. Lisp prints
    /// it from column 0, so its later lines move to the form's column.
    pub fn step_in(&self, dialect: Dialect, start: usize, inner: &Expansion) -> Option<Expansion> {
        let text = Text::new(&self.text);
        let (_, end) = tree::form_from(dialect, &text, start)?;
        let column = text.chars[..start]
            .iter()
            .rev()
            .take_while(|c| **c != '\n')
            .count();
        let put = inner
            .text
            .replace('\n', &format!("\n{}", " ".repeat(column)));
        let longer = put.chars().count();
        let lines_before = |at: usize| inner.text.chars().take(at).filter(|c| *c == '\n').count();
        let moved = |spot: &Spot, start| Spot {
            name: spot.name.clone(),
            start,
        };
        let before = self.macros.iter().filter(|m| m.start < start).cloned();
        let inside = inner
            .macros
            .iter()
            .map(|m| moved(m, start + m.start + column * lines_before(m.start)));
        let after = self
            .macros
            .iter()
            .filter(|m| m.start >= end)
            .map(|m| moved(m, m.start + longer - (end - start)));
        Some(Expansion {
            macros: before.chain(inside).chain(after).collect(),
            text: text.slice(0, start) + &put + &text.slice(end, text.chars.len()),
        })
    }

    /// The bytes of each macro's name in the text, in order, with the macro.
    pub fn operators(&self) -> Vec<(Range<usize>, &Spot)> {
        let mut spots: Vec<_> = self.macros.iter().collect();
        spots.sort_by_key(|m| m.start);
        let mut places = self.text.char_indices();
        let mut at = 0;
        let mut found = Vec::new();
        for spot in spots {
            // The name comes after the list's paren.
            let Some(skip) = (spot.start + 1).checked_sub(at) else {
                continue;
            };
            let Some((from, _)) = places.nth(skip) else {
                break;
            };
            at = spot.start + 2;
            let ends = |c: char| tree::space(c) || "()[]'\"`,".contains(c);
            let long = self.text[from..].find(ends);
            let to = long.map_or(self.text.len(), |n| from + n);
            if to > from {
                found.push((from..to, spot));
            }
        }
        found
    }
}

/// An expansion whose macros expand in place, and the steps to go back.
#[derive(Debug, Clone, PartialEq)]
pub struct Steps {
    pub dialect: Dialect,
    /// The package the forms are read in.
    pub package: String,
    pub shown: Expansion,
    past: Vec<Expansion>,
    /// Why the last step failed.
    pub problem: Option<String>,
}

impl Steps {
    pub fn new(dialect: Dialect, package: String, first: Expansion) -> Self {
        Self {
            dialect,
            package,
            shown: first,
            past: Vec::new(),
            problem: None,
        }
    }

    /// Takes the answer for the form at `start` of `asked`. The user may have stepped since.
    pub fn answer(&mut self, asked: &Expansion, start: usize, answer: Result<Expansion, String>) {
        if self.shown != *asked {
            return;
        }
        match answer {
            Ok(inner) => {
                if let Some(next) = asked.step_in(self.dialect, start, &inner) {
                    self.past.push(std::mem::replace(&mut self.shown, next));
                    self.problem = None;
                }
            }
            Err(message) => self.problem = Some(message),
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn back(&mut self) {
        if let Some(last) = self.past.pop() {
            self.shown = last;
            self.problem = None;
        }
    }

    pub fn hint(&self) -> &str {
        match &self.problem {
            Some(problem) => problem,
            None if self.shown.macros.is_empty() => "No macros left to expand.",
            None => "Click a highlighted macro to expand it in place.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Expansion, Results, Shown, Spot, Steps};
    use crate::edits::Span;
    use crate::lisp::Dialect;

    fn expansion(text: &str, macros: &[(&str, usize)]) -> Expansion {
        let spot = |(name, start): &(&str, usize)| Spot {
            name: (*name).into(),
            start: *start,
        };
        Expansion {
            text: text.into(),
            macros: macros.iter().map(spot).collect(),
        }
    }

    fn value(text: &str) -> Shown {
        Shown::Value(text.into())
    }

    fn places(results: &Results) -> Vec<(usize, usize)> {
        let place = |i: &super::Item| (i.range.start, i.range.end);
        results.items().iter().map(place).collect()
    }

    #[test]
    fn an_answer_moves_with_its_form_and_leaves_when_the_form_changes() {
        let mut results = Results::default();
        results.put(10..15, value("b"));
        results.put(0..5, value("a"));
        assert_eq!(places(&results), [(0, 5), (10, 15)]);

        let edit = |old: &str, new: &str| [Span::between(old, new).unwrap()];
        results.follow(&edit("(a b)\n\n;; (c d)", "(a b)\n\n;;; é (c d)"));
        assert_eq!(places(&results), [(0, 5), (14, 19)]);
        results.follow(&edit("(a b)\n\n;;; é (c d)", "(a x)\n\n;;; é (c d)"));
        assert_eq!(places(&results), [(14, 19)]);
        results.follow(&edit("(a x)\n\n;;; é (c d)", "(a x)\n\n;;; é (c d)e"));
        assert!(results.items().is_empty(), "text beside the form joins it");
    }

    #[test]
    fn a_new_answer_replaces_the_one_for_the_same_form() {
        let mut results = Results::default();
        let first = results.put(0..5, Shown::Pending("evaluating"));
        let second = results.put(0..5, value("1"));
        assert_eq!(places(&results), [(0, 5)]);
        assert!(results.get_mut(first).is_none());
        assert!(results.get_mut(second).is_some());
        assert!(results.clear());
        assert!(!results.clear());
    }

    #[test]
    fn a_long_value_is_cut_to_one_short_line() {
        assert_eq!(value("(1\n  2)").on_line().unwrap(), "⇒ (1 2)");
        assert_eq!(
            Shown::Pending("compiling").on_line().unwrap(),
            "… compiling"
        );
        let long = value(&"é".repeat(100_000)).on_line().unwrap();
        assert_eq!(long.chars().count(), 62);
        assert!(long.ends_with('…'));
        assert_eq!(Shown::Block("a".into()).on_line(), None);
    }

    #[test]
    fn a_block_takes_the_rows_of_its_text_up_to_a_limit() {
        assert_eq!(value("a\nb").rows(), 0);
        assert_eq!(Shown::Block("a\nb".into()).rows(), 3);
        assert_eq!(Shown::Block("a\n".repeat(100)).rows(), 21);
        let steps = Steps::new(Dialect::CommonLisp, "P".into(), expansion("(a)", &[]));
        assert_eq!(Shown::Steps(steps).rows(), 3);
    }

    #[test]
    fn a_step_indents_the_expansion_and_keeps_every_macro_findable() {
        let outer = expansion(
            "(IF X\n    (INCF X)\n    (WHEN Y 1))",
            &[("INCF", 10), ("WHEN", 23)],
        );
        let inner = expansion("(SETQ X\n (+ 1 X))", &[]);
        let next = outer.step_in(Dialect::CommonLisp, 10, &inner).unwrap();
        assert_eq!(
            next.text,
            "(IF X\n    (SETQ X\n     (+ 1 X))\n    (WHEN Y 1))"
        );
        let names: Vec<_> = next.operators().into_iter().map(|(r, _)| r).collect();
        assert_eq!(names.len(), 1);
        assert_eq!(&next.text[names[0].clone()], "WHEN");

        let outer = expansion("(A \"é\"\n  (M))", &[("M", 9)]);
        let inner = expansion("(LET ()\n  (UNLESS Z))", &[("UNLESS", 10)]);
        let next = outer.step_in(Dialect::CommonLisp, 9, &inner).unwrap();
        let (place, spot) = next.operators().remove(0);
        assert_eq!(&next.text[place], "UNLESS");
        assert_eq!(
            next.form(Dialect::CommonLisp, spot.start).unwrap(),
            "(UNLESS Z)"
        );
    }

    #[test]
    fn a_step_into_a_scheme_form_beside_one_with_brackets() {
        let outer = expansion(
            "(if a\n    (let* ([x (f)]) x)\n    (when b 1))",
            &[("when", 33)],
        );
        let inner = expansion("(if b (begin 1))", &[]);
        let next = outer.step_in(Dialect::Racket, 33, &inner).unwrap();
        assert_eq!(
            next.text,
            "(if a\n    (let* ([x (f)]) x)\n    (if b (begin 1)))"
        );
    }

    #[test]
    fn steps_go_back_and_an_old_answer_changes_nothing() {
        let first = expansion("(when a b)", &[("when", 0)]);
        let mut steps = Steps::new(Dialect::CommonLisp, "P".into(), first.clone());
        steps.answer(&first, 0, Err("no".into()));
        assert_eq!(steps.hint(), "no");
        steps.answer(&first, 0, Ok(expansion("(if a b)", &[])));
        assert_eq!(steps.shown.text, "(if a b)");
        assert_eq!(steps.hint(), "No macros left to expand.");
        steps.answer(&first, 0, Ok(expansion("(late)", &[])));
        assert_eq!(steps.shown.text, "(if a b)");
        assert!(steps.can_go_back());
        steps.back();
        assert_eq!(steps.shown, first);
        assert!(!steps.can_go_back());
    }

    #[test]
    fn odd_places_never_panic() {
        for text in ["", "(", "é(", "(a", "(a)\n", "()", "(é"] {
            for start in 0..6 {
                let odd = expansion(text, &[("m", start), ("m", start), ("n", 1)]);
                odd.operators();
                odd.form(Dialect::CommonLisp, start);
                odd.step_in(Dialect::Scheme, start, &expansion("(x\n(y))", &[("y", 9)]));
            }
        }
    }
}
