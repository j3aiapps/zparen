//! Makes lines comments, or code again.

use crate::edits::Span;
use std::ops::Range;

const MARK: &str = ";;";

/// The edits that comment out the lines that `selections` touch, or that take the marks away
/// when all of them are comments. They apply in order.
pub fn toggle(text: &str, selections: &[Range<usize>]) -> Vec<Span> {
    /// A line's start, its first character that is not blank, and its end.
    type Line = (usize, usize, usize);
    let mut lines: Vec<Line> = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        // A selection that ends at the start of a line leaves the line out.
        let touches = |s: &Range<usize>| {
            s.start <= end && (s.end > start || (s.is_empty() && s.start >= start))
        };
        if selections.iter().any(touches) {
            let blanks = line.len() - line.trim_start().len();
            lines.push((start, start + blanks, end));
        }
        start = end + 1;
    }
    if lines.len() > 1 {
        lines.retain(|(_, first, end)| first < end);
    }
    let commented = |(_, first, end): &Line| text[*first..*end].starts_with(MARK);
    let all = lines.iter().all(commented);
    let column = lines.iter().map(|(start, first, _)| first - start).min();
    let edit = |(start, first, end): &Line| {
        if all {
            let blank = text[first + MARK.len()..*end].starts_with(' ');
            let old = &text[*first..first + MARK.len() + usize::from(blank)];
            return Span {
                at: *first,
                old: old.into(),
                new: String::new(),
            };
        }
        // Blanks can be wider than one byte.
        let mut at = start + column.unwrap_or(0);
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        Span {
            at,
            old: String::new(),
            new: format!("{MARK} "),
        }
    };
    // From the last line up, so an edit does not move the others.
    lines.iter().rev().map(edit).collect()
}

#[cfg(test)]
mod tests {
    use super::toggle;
    use crate::edits::Span;

    /// `[` and `]` mark a selection, and `|` a cursor.
    fn run(marked: &str) -> String {
        let text = marked.replace(['[', ']', '|'], "");
        let selection = match (marked.find('['), marked.find(']')) {
            (Some(a), Some(b)) => a..b - 1,
            _ => {
                let at = marked.find('|').unwrap();
                at..at
            }
        };
        Span::apply(&text, &toggle(&text, std::slice::from_ref(&selection)))
    }

    #[test]
    fn comments_a_line_and_back() {
        assert_eq!(run("(a)\n  (b| c)\n"), "(a)\n  ;; (b c)\n");
        assert_eq!(run("(a)\n  ;; (b| c)\n"), "(a)\n  (b c)\n");
        assert_eq!(run(";;(b|)"), "(b)");
        assert_eq!(run("; (b|)"), ";; ; (b)");
        assert_eq!(run("(a)\n|"), "(a)\n;; ");
        assert_eq!(run("|"), ";; ");
    }

    #[test]
    fn comments_a_selection_at_its_least_indentation() {
        assert_eq!(run("[  (a\n\n    b)\n](c)"), "  ;; (a\n\n  ;;   b)\n(c)");
        assert_eq!(run("[;; é\n  ;;b]"), "é\n  b");
        assert_eq!(run("[;; a\nb]"), ";; ;; a\n;; b");
    }

    #[test]
    fn odd_text_never_panics() {
        for text in ["\u{3000}é\n x", "\r\n;;", "\n\n", ";;\u{a0}é\n;", "é"] {
            let ends: Vec<usize> = (0..=text.len())
                .filter(|i| text.is_char_boundary(*i))
                .collect();
            for &a in &ends {
                for &b in ends.iter().filter(|b| **b >= a) {
                    let selection = a..b;
                    let spans = toggle(text, std::slice::from_ref(&selection));
                    Span::apply(text, &spans);
                }
            }
        }
    }
}
