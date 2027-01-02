//! Earlier results in the REPL's input. Each shows as its printed text, and Lisp gets the object
//! itself, as with SLIME's presentations.

use crate::edits::Span;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
struct Value {
    range: Range<usize>,
    /// Lisp's number for the object.
    id: i64,
}

#[derive(Default)]
pub struct Values {
    /// The input, as of the last edit.
    text: String,
    values: Vec<Value>,
}

impl Values {
    /// Notes that `range` of `input` is a value.
    pub fn add(&mut self, input: &str, range: Range<usize>, id: i64) {
        self.text = input.into();
        self.values.push(Value { range, id });
        self.values.sort_by_key(|value| value.range.start);
    }

    pub fn clear(&mut self) {
        self.values.clear();
    }

    pub fn ranges(&self) -> impl Iterator<Item = &Range<usize>> {
        self.values.iter().map(|value| &value.range)
    }

    /// Follows an edit of the input. A value that was edited is only text from then on.
    pub fn follow(&mut self, span: &Span) {
        let end = span.at + span.old.len();
        if self.values.is_empty() || self.text.get(span.at..end).is_none() {
            return self.values.clear();
        }
        let old = self.text.clone();
        self.text.replace_range(span.at..end, &span.new);
        self.values.retain_mut(|Value { range, .. }| {
            if span.at >= range.end {
                return true;
            }
            // The span says only what differs. A "(" typed before "(1 2)" is also a "(" typed in
            // it, so what counts is that the text is still there.
            let moved = (range.start + span.new.len()).checked_sub(span.old.len());
            let same = |start: &usize| {
                self.text[..].get(*start..*start + range.len()) == old.get(range.clone())
            };
            let start = moved.filter(same).or(Some(range.start).filter(same));
            if let Some(start) = start {
                *range = start..start + range.len();
            }
            start.is_some()
        });
    }

    /// The input as Lisp reads it, with a lookup in place of each value.
    pub fn code(&self, input: &str) -> String {
        let (mut code, mut from) = (String::new(), 0);
        for Value { range, id } in &self.values {
            let Some(before) = input.get(from..range.start) else {
                continue;
            };
            code += before;
            // Lisp reads "f#.x" as one name.
            if before.ends_with(|c: char| !(c.is_whitespace() || "()'`,@\"".contains(c))) {
                code.push(' ');
            }
            code += &format!("#.(swank:lookup-presented-object-or-lose {id})");
            from = range.end;
        }
        code + input.get(from..).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{Span, Values};

    fn edit(values: &mut Values, old: &str, new: &str) -> String {
        if let Some(span) = Span::between(old, new) {
            values.follow(&span);
        }
        values.code(new)
    }

    #[test]
    fn lisp_gets_the_object() {
        let mut values = Values::default();
        values.add("(f #<λ> 5)", 9..10, 2);
        values.add("(f #<λ> 5)", 3..8, 1);
        let look = |id| format!("#.(swank:lookup-presented-object-or-lose {id})");
        let all = |head: &str| format!("({head} {} {})", look(1), look(2));
        assert_eq!(values.code("(f #<λ> 5)"), all("f"));
        assert_eq!(edit(&mut values, "(f #<λ> 5)", "(foo #<λ> 5)"), all("foo"));
        // A changed value is what it shows.
        let changed = edit(&mut values, "(foo #<λ> 5)", "(foo #<x> 5)");
        assert_eq!(changed, format!("(foo #<x> {})", look(2)));
        assert_eq!(edit(&mut values, "(foo #<x> 5)", ""), "");
        assert_eq!(values.ranges().count(), 0);
    }

    #[test]
    fn a_bracket_typed_before_a_list_is_not_in_it() {
        let look = "#.(swank:lookup-presented-object-or-lose 3)";
        let mut values = Values::default();
        values.add("(1 2)", 0..5, 3);
        assert_eq!(edit(&mut values, "(1 2)", "((1 2)"), format!("({look}"));
        assert_eq!(edit(&mut values, "((1 2)", "((1 2))"), format!("({look})"));
        assert_eq!(edit(&mut values, "((1 2))", "(1 2))"), format!("{look})"));
        assert_eq!(edit(&mut values, "(1 2))", "(1 3))"), "(1 3))");
    }

    #[test]
    fn text_beside_a_value_does_not_change_it() {
        let mut values = Values::default();
        values.add("55", 0..2, 7);
        assert_eq!(
            edit(&mut values, "55", "55 "),
            "#.(swank:lookup-presented-object-or-lose 7) "
        );
        assert_eq!(edit(&mut values, "55 ", "5x5 "), "5x5 ");
        assert_eq!(edit(&mut values, "5x5 ", "f(5)"), "f(5)");
        values.add("f(5)", 1..4, 2);
        assert_eq!(
            values.code("f(5)"),
            "f #.(swank:lookup-presented-object-or-lose 2)"
        );
        // Places that do not fit the text do no harm.
        values.clear();
        values.add("λ", 40..50, 1);
        assert_eq!(values.code("λ"), "λ");
    }
}
