//! Keeps parens balanced while code is typed. The work is parinfer-rust's, from
//! `crates/parinfer-wasm`, which here is an ordinary Rust library.

use crate::edits::Span;
use crate::lisp::{Dialect, Kind, Reading};
use parinfer_wasm::types::{Change, Options, Request};
use parinfer_wasm::{parinfer, text_width};
use std::ops::Range;

/// Why Parinfer left the text as it is, and the byte the trouble starts at.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub message: String,
    pub at: usize,
}

/// What the user typed: the text after it, and the cursor before and after.
pub struct Typed<'a> {
    pub before: &'a str,
    pub cursor_before: usize,
    pub changes: &'a [Span],
    pub text: &'a str,
    pub selection: Range<usize>,
    pub cursor: usize,
}

/// The line of `at`, and its column as Parinfer counts them: wide characters are two columns
/// and tabs too, and a combining mark is none.
fn point(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let line = text[..start].matches('\n').count();
    (line, columns(&text[start..at]))
}

fn columns(text: &str) -> usize {
    if text.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        text.len()
    } else {
        text_width(text)
    }
}

/// The byte at column `x` of a line of `text`.
fn place(text: &str, line: usize, x: usize) -> usize {
    let mut start = 0;
    for _ in 0..line {
        match text[start..].find('\n') {
            Some(n) => start += n + 1,
            None => break,
        }
    }
    let line = chomp(text[start..].split('\n').next().unwrap_or_default());
    let ends = line.char_indices().map(|(at, _)| at).chain([line.len()]);
    start
        + ends
            .into_iter()
            .find(|at| columns(&line[..*at]) >= x)
            .unwrap_or(line.len())
}

fn chomp(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

fn options(dialect: Dialect) -> Options {
    Options {
        cursor_x: None,
        cursor_line: None,
        prev_cursor_x: None,
        prev_cursor_line: None,
        prev_text: None,
        selection_start_line: None,
        changes: Vec::new(),
        comment_char: ';',
        string_delimiters: vec!["\"".into()],
        lisp_vline_symbols: true,
        lisp_block_comments: true,
        guile_block_comments: false,
        // Without it, Parinfer reads the ; of #; as a line comment and skips the datum's parens.
        scheme_sexp_comments: dialect != Dialect::CommonLisp,
        janet_long_strings: false,
        hy_bracket_strings: false,
    }
}

fn run<T>(
    text: &str,
    options: Options,
    then: impl FnOnce(&str, Option<(usize, usize)>) -> T,
) -> Result<T, Refusal> {
    let request = Request {
        mode: "smart".into(),
        text: text.into(),
        options,
    };
    let answer = parinfer::process(&request);
    match answer.error {
        None => Ok(then(&answer.text, answer.cursor_line.zip(answer.cursor_x))),
        Some(e) => Err(Refusal {
            message: e.message,
            at: place(text, e.line_no, e.x),
        }),
    }
}

/// The edits that balance the text again, and where the cursor then is.
pub fn correct(dialect: Dialect, typed: &Typed) -> Result<(Vec<Span>, Option<usize>), Refusal> {
    let text = typed.text;
    let (line, x) = point(text, typed.cursor);
    let (prev_line, prev_x) = point(typed.before, typed.cursor_before.min(typed.before.len()));
    let changes = typed.changes.iter().map(|span| {
        let (line_no, x) = point(text, span.at);
        Change {
            x,
            line_no,
            old_text: span.old.clone(),
            new_text: span.new.clone(),
        }
    });
    let options = Options {
        cursor_x: Some(x),
        cursor_line: Some(line),
        prev_cursor_x: Some(prev_x),
        prev_cursor_line: Some(prev_line),
        // Parinfer drops to plain indent mode when this is set, so only a real selection sets it.
        selection_start_line: (!typed.selection.is_empty())
            .then(|| point(text, typed.selection.start).0),
        changes: changes.collect(),
        ..options(dialect)
    };
    run(text, options, |fixed, cursor| {
        let spans = line_spans(text, fixed);
        let fixed = Span::apply(text, &spans);
        let cursor = cursor.map(|(line, x)| place(&fixed, line, x));
        (spans, cursor)
    })
}

/// Whether Parinfer takes `text`. It refuses a lone quote in a comment, for example.
pub fn accepts(dialect: Dialect, text: &str) -> bool {
    run(text, options(dialect), |_, _| ()).is_ok()
}

/// What differs, line by line. Parinfer keeps the lines, so this leaves the others alone.
fn line_spans(old: &str, new: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let (mut at, mut news) = (0, new.split('\n'));
    for line in old.split('\n') {
        let line_text = chomp(line);
        let fixed = chomp(news.next().unwrap_or_default());
        if let Some(mut span) = Span::between(line_text, fixed) {
            span.at += at;
            spans.push(span);
        }
        at += line.len() - line_text.len() + fixed.len() + 1;
    }
    spans
}

/// The closing parens that end each line, a comment after them aside. These are the ones
/// Parinfer moves when the indentation changes.
pub fn paren_trails(text: &str, reading: &Reading) -> Vec<Range<usize>> {
    let mut trails = Vec::new();
    let mut trail: Option<Range<usize>> = None;
    let mut end = 0;
    for token in &reading.tokens {
        if text[end..token.range.start].contains('\n') {
            trails.extend(trail.take());
        }
        end = token.range.end;
        let closer = matches!(token.kind, Kind::Paren(_))
            && matches!(text.as_bytes()[token.range.start], b')' | b']');
        if closer {
            trail.get_or_insert(token.range.clone()).end = token.range.end;
        } else if token.kind != Kind::Comment {
            trail = None;
        }
    }
    trails.extend(trail);
    trails
}

#[cfg(test)]
mod tests {
    use super::{accepts, line_spans, paren_trails, place, point};
    use crate::edits::Span;
    use crate::lisp::{Dialect, read};

    #[test]
    fn columns_count_what_shows() {
        let text = "\"漢字\" (a\nb";
        assert_eq!(point(text, text.find('(').unwrap()), (0, 7));
        assert_eq!(place(text, 0, 7), text.find('(').unwrap());
        assert_eq!(place(text, 1, 1), text.len());
        assert_eq!(place(text, 9, 9), text.len());
    }

    #[test]
    fn only_the_changed_part_of_each_line_is_an_edit() {
        let old = "(foo)\r\n  bar\r\nbaz";
        let spans = line_spans(old, "(foo\n  bar)\nbaz");
        assert_eq!(spans.len(), 2);
        assert_eq!(Span::apply(old, &spans), "(foo\r\n  bar)\r\nbaz");
    }

    #[test]
    fn trails_are_the_closers_at_line_ends() {
        let trails = |text: &str| -> Vec<String> {
            let reading = read(Dialect::CommonLisp, text);
            let trails = paren_trails(text, &reading);
            trails.into_iter().map(|r| text[r].to_string()).collect()
        };
        assert_eq!(trails("(a (b) c\n  (d)) ; end )\n#\\)"), ["))"]);
        assert_eq!(trails("(a \")\")\n(b))"), [")", "))"]);
        assert_eq!(trails("(a ;)\n)"), [")"]);
    }

    #[test]
    fn a_lone_quote_in_a_comment_is_refused() {
        assert!(accepts(Dialect::CommonLisp, "(a) ; fine\n(b)"));
        assert!(!accepts(Dialect::CommonLisp, "(a) ; 5\" wide\n(b)"));
    }
}
