//! What the REPL shows above its input: earlier inputs, and what Lisp printed for them.

use crate::colors::{self, Syntax};
use crate::lambda;
use crate::lisp::{self, Dialect, Kind};
use gpui_kit::base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::Rope;
use gpui_kit::{App, Context, HighlightStyle, Hsla, SharedString, Window};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    /// What the user typed at a prompt.
    Input,
    Output,
    Result,
    Notice,
    Error,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Paint {
    Prompt,
    Code(Kind),
    /// The symbol `lambda` in code.
    Lambda(Kind),
    Kind(EntryKind),
}

struct Input {
    /// Where its prompt starts.
    line: usize,
    code: Range<usize>,
}

/// The oldest text goes when there is more than this, and this much stays.
const LIMIT: usize = 4_000_000;
const KEEP: usize = 2_000_000;
const DROPPED: &str = "; Earlier output was dropped to keep the REPL fast.\n";

/// What is in the transcript, and what each part of it is. Places are bytes.
#[derive(Default)]
pub struct Transcript {
    /// The length of the text, with what waits.
    len: usize,
    /// Text for the end that the editor does not show yet.
    waiting: String,
    last: Option<EntryKind>,
    /// The text ends in a newline that is not written until more text follows it.
    newline: bool,
    /// The last character is a newline, or there is none.
    fresh: bool,
    inputs: Vec<Input>,
    paints: Vec<(Range<usize>, Paint)>,
    /// The results that Lisp keeps, with its numbers for them.
    values: Vec<(Range<usize>, i64)>,
    /// The number of the result that comes now.
    presenting: Option<i64>,
}

impl Transcript {
    /// Adds text. An input that was typed at a prompt has that prompt and is code in `dialect`.
    pub fn push(&mut self, kind: EntryKind, text: &str, prompt: Option<&str>, dialect: Dialect) {
        if text.is_empty() {
            return;
        }
        let grows = kind == EntryKind::Result && self.last == Some(kind);
        self.last = Some(kind);
        if self.newline || !(kind == EntryKind::Output || grows || self.fresh || self.len == 0) {
            self.write("\n");
            self.newline = false;
        }
        let line = self.len;
        match kind {
            EntryKind::Output => self.write_ending(text),
            EntryKind::Result => {
                self.write_ending(text);
                self.paint(line..self.len, Paint::Kind(kind));
                match (self.presenting, self.values.last_mut()) {
                    (Some(id), Some((range, last))) if *last == id => range.end = self.len,
                    (Some(id), _) => self.values.push((line..self.len, id)),
                    (None, _) => {}
                }
            }
            EntryKind::Notice | EntryKind::Error => {
                let lines: Vec<String> = text.lines().map(|l| format!("; {l}")).collect();
                self.write_ending(&(lines.join("\n") + "\n"));
                self.paint(line..self.len, Paint::Kind(kind));
            }
            EntryKind::Input => {
                if let Some(prompt) = prompt {
                    self.write(&format!("{prompt} "));
                    self.paint(line..self.len, Paint::Prompt);
                }
                let start = self.len;
                self.write(text);
                self.inputs.push(Input {
                    line,
                    code: start..self.len,
                });
                if prompt.is_some() {
                    for token in lisp::read(dialect, text).tokens {
                        let place = start + token.range.start..start + token.range.end;
                        let paint = match lambda::is_lambda(&text[token.range], token.kind) {
                            true => Paint::Lambda(token.kind),
                            false => Paint::Code(token.kind),
                        };
                        self.paint(place, paint);
                    }
                }
                self.newline = true;
            }
        }
    }

    fn write_ending(&mut self, text: &str) {
        let shown = text.strip_suffix('\n');
        self.newline = shown.is_some();
        self.write(shown.unwrap_or(text));
    }

    fn write(&mut self, text: &str) {
        self.waiting.push_str(text);
        self.len += text.len();
        if !text.is_empty() {
            self.fresh = text.ends_with('\n');
        }
    }

    fn paint(&mut self, range: Range<usize>, paint: Paint) {
        match self.paints.last_mut() {
            Some((last, same)) if *same == paint && last.end == range.start => last.end = range.end,
            _ if range.is_empty() => {}
            _ => self.paints.push((range, paint)),
        }
    }

    /// What comes until this is None is the result with this number.
    pub fn present(&mut self, id: Option<i64>) {
        self.presenting = id;
    }

    /// Lisp ended, and its values with it.
    pub fn forget_values(&mut self) {
        self.values.clear();
        self.presenting = None;
    }

    /// The result at `at`, and Lisp's number for it.
    pub fn value_at(&self, at: usize) -> Option<(Range<usize>, i64)> {
        let ix = self.values.partition_point(|(range, _)| range.start <= at);
        let (range, id) = self.values[..ix].last()?;
        (at <= range.end).then(|| (range.clone(), *id))
    }

    pub fn value(&self, id: i64) -> Option<Range<usize>> {
        let found = self.values.iter().rfind(|(_, value)| *value == id);
        found.map(|(range, _)| range.clone())
    }

    /// The printed result at `at`, also when Lisp does not keep its value.
    pub fn result_at(&self, at: usize) -> Option<Range<usize>> {
        let ix = self.paints.partition_point(|(range, _)| range.start <= at);
        let (range, paint) = self.paints[..ix].last()?;
        (at <= range.end && *paint == Paint::Kind(EntryKind::Result)).then(|| range.clone())
    }

    /// Each `lambda` that was typed, in the first `len` bytes.
    pub fn lambdas(&self, len: usize) -> Vec<lambda::Place> {
        let paints = self.paints.iter().take_while(|(range, _)| range.end <= len);
        let found = paints.filter_map(|(range, paint)| match paint {
            Paint::Lambda(kind) => Some((range.clone(), *kind)),
            _ => None,
        });
        found.collect()
    }

    /// The last errors in `text`, the transcript as shown, without their `; `.
    pub fn last_errors(&self, text: &str, most: usize) -> Vec<String> {
        let errors = self.paints.iter().rev();
        let errors = errors.filter(|(_, paint)| *paint == Paint::Kind(EntryKind::Error));
        let mut last: Vec<_> = errors
            .filter_map(|(range, _)| {
                let lines = text.get(range.clone())?.lines();
                let lines = lines.map(|line| line.strip_prefix("; ").unwrap_or(line));
                Some(lines.collect::<Vec<_>>().join("\n"))
            })
            .take(most)
            .collect();
        last.reverse();
        last
    }

    /// The text to add at the end, once.
    pub fn take_waiting(&mut self) -> String {
        std::mem::take(&mut self.waiting)
    }

    /// The input whose text or prompt has `at` in it.
    pub fn input_at(&self, at: usize) -> Option<Range<usize>> {
        let ix = self.inputs.partition_point(|input| input.line <= at);
        let input = self.inputs[..ix].last()?;
        (at <= input.code.end).then(|| input.code.clone())
    }

    /// Drops the oldest lines of `text`, which is all of the transcript, when it is too long.
    /// Returns the new text.
    pub fn trimmed(&mut self, text: &str) -> Option<String> {
        self.trimmed_to(text, LIMIT, KEEP)
    }

    fn trimmed_to(&mut self, text: &str, limit: usize, keep: usize) -> Option<String> {
        if text.len() <= limit {
            return None;
        }
        let mut cut = text.len() - keep;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        cut += text[cut..].find('\n')? + 1;
        self.inputs.retain(|input| input.line >= cut);
        self.paints.retain(|(range, _)| range.end > cut);
        self.values.retain(|(range, _)| range.start >= cut);
        let moved = |at: usize| at.saturating_sub(cut) + DROPPED.len();
        for input in &mut self.inputs {
            input.line = moved(input.line);
            input.code = moved(input.code.start)..moved(input.code.end);
        }
        for (range, _) in &mut self.values {
            *range = moved(range.start)..moved(range.end);
        }
        for (range, _) in &mut self.paints {
            *range = moved(range.start)..moved(range.end);
        }
        let notice = 0..DROPPED.len() - 1;
        self.paints
            .insert(0, (notice, Paint::Kind(EntryKind::Notice)));
        let kept = format!("{DROPPED}{}", &text[cut..]);
        self.len = kept.len() + self.waiting.len();
        Some(kept)
    }

    /// The painted parts that touch `range`.
    fn painted(&self, range: &Range<usize>) -> impl Iterator<Item = &(Range<usize>, Paint)> {
        let first = self.paints.partition_point(|(p, _)| p.end <= range.start);
        let end = range.end;
        self.paints[first..]
            .iter()
            .take_while(move |(p, _)| p.start < end)
    }
}

#[derive(Clone, Copy)]
struct Colors {
    code: Syntax,
    prompt: Hsla,
    result: Hsla,
    error: Hsla,
    output: Hsla,
}

impl Colors {
    fn of(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            code: colors::syntax(cx),
            prompt: theme.muted_foreground,
            result: theme.primary,
            error: theme.danger,
            output: theme.foreground,
        }
    }

    fn color(&self, paint: Paint) -> Hsla {
        match paint {
            Paint::Code(kind) | Paint::Lambda(kind) => self.code.color(kind),
            Paint::Prompt | Paint::Kind(EntryKind::Notice) => self.prompt,
            Paint::Kind(EntryKind::Result) => self.result,
            Paint::Kind(EntryKind::Error) => self.error,
            Paint::Kind(EntryKind::Input | EntryKind::Output) => self.output,
        }
    }
}

struct Highlighter {
    transcript: Rc<RefCell<Transcript>>,
    colors: Colors,
}

impl InputHighlighter for Highlighter {
    fn language(&self) -> SharedString {
        "transcript".into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        _: &Rope,
        _: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.colors = Colors::of(cx);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let transcript = self.transcript.borrow();
        let painted = transcript.painted(range);
        let runs = painted.map(|(place, paint)| (place.clone(), self.colors.color(*paint)));
        colors::covering(range, runs)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

pub fn highlighter_factory(
    transcript: Rc<RefCell<Transcript>>,
    cx: &App,
) -> InputHighlighterFactory {
    let colors = Colors::of(cx);
    Rc::new(move |_| {
        Some(Box::new(Highlighter {
            transcript: transcript.clone(),
            colors,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::{DROPPED, EntryKind, Paint, Transcript};
    use crate::lisp::Dialect;

    struct Shown(Transcript, String);

    #[test]
    fn a_report_has_the_last_errors() {
        let mut shown = Shown::new();
        for (kind, text) in [
            (EntryKind::Error, "one"),
            (EntryKind::Output, "; not an error\n"),
            (EntryKind::Error, "TYPE-ERROR\né is not a number"),
            (EntryKind::Notice, "ready"),
            (EntryKind::Error, "three"),
        ] {
            shown.0.push(kind, text, None, Dialect::CommonLisp);
        }
        let text = shown.0.take_waiting();
        let last = ["TYPE-ERROR\né is not a number", "three"];
        assert_eq!(shown.0.last_errors(&text, 2), last);
        assert_eq!(shown.0.last_errors(&text, 9).len(), 3);
        assert!(shown.0.last_errors("", 9).is_empty());
    }

    impl Shown {
        fn new() -> Self {
            Self(Transcript::default(), String::new())
        }

        fn push(&mut self, kind: EntryKind, text: &str) -> &mut Self {
            let prompt = (kind == EntryKind::Input).then_some("CL-USER>");
            self.0.push(kind, text, prompt, Dialect::CommonLisp);
            self.1.push_str(&self.0.take_waiting());
            assert_eq!(self.0.len, self.1.len());
            self
        }

        fn painted(&self, wanted: Paint) -> Vec<&str> {
            let paints = self.0.paints.iter().filter(|(_, paint)| *paint == wanted);
            paints.map(|(range, _)| &self.1[range.clone()]).collect()
        }
    }

    #[test]
    fn an_entry_starts_its_own_line_and_the_last_newline_waits() {
        let mut shown = Shown::new();
        shown
            .push(EntryKind::Input, "(f)")
            .push(EntryKind::Output, "a")
            .push(EntryKind::Output, "b\n\n")
            .push(EntryKind::Result, "1")
            .push(EntryKind::Result, "\n")
            .push(EntryKind::Input, "(g)")
            .push(EntryKind::Output, "half")
            .push(EntryKind::Error, "TYPE-ERROR\nnot a number");
        assert_eq!(
            shown.1,
            "CL-USER> (f)\nab\n\n1\nCL-USER> (g)\nhalf\n; TYPE-ERROR\n; not a number"
        );
        assert_eq!(shown.painted(Paint::Prompt), ["CL-USER> ", "CL-USER> "]);
        assert_eq!(shown.painted(Paint::Kind(EntryKind::Result)), ["1"]);
        assert_eq!(
            shown.painted(Paint::Kind(EntryKind::Error)),
            ["; TYPE-ERROR\n; not a number"]
        );
    }

    #[test]
    fn an_input_is_found_from_its_prompt_to_its_end() {
        let mut shown = Shown::new();
        shown
            .push(EntryKind::Output, "é\n")
            .push(EntryKind::Input, "(f\n  1)")
            .push(EntryKind::Result, "1\n");
        let found = |at| shown.0.input_at(at).map(|range| &shown.1[range]);
        let line = shown.1.find("CL").unwrap();
        let end = shown.1.find(')').unwrap() + 1;
        assert_eq!(found(line - 1), None);
        assert_eq!(found(line), Some("(f\n  1)"));
        assert_eq!(found(end), Some("(f\n  1)"));
        assert_eq!(found(end + 1), None);
    }

    #[test]
    fn a_result_that_lisp_keeps_has_its_number() {
        let mut shown = Shown::new();
        shown.push(EntryKind::Input, "(values 1 2)");
        for (id, parts) in [(7, vec!["(1", " λ)"]), (8, vec!["2"])] {
            shown.0.present(Some(id));
            for part in parts {
                shown.push(EntryKind::Result, part);
            }
            shown.0.present(None);
            shown.push(EntryKind::Result, "\n");
        }
        shown.push(EntryKind::Input, "(f)");
        let text = shown.1.clone();
        let found = |at| shown.0.value_at(at).map(|(range, id)| (&text[range], id));
        let at = text.find("(1").unwrap();
        assert_eq!(found(at), Some(("(1 λ)", 7)));
        assert_eq!(found(at + 6), Some(("(1 λ)", 7)));
        assert_eq!(found(at + 7), Some(("2", 8)));
        assert_eq!(found(at - 1), None);
        assert_eq!(found(text.len()), None);
        assert_eq!(shown.0.value(7).map(|range| &text[range]), Some("(1 λ)"));
        shown.0.forget_values();
        assert_eq!(shown.0.value_at(at), None);
        assert!(shown.0.result_at(at).is_some());
        assert_eq!(shown.0.result_at(0), None);
    }

    #[test]
    fn the_oldest_lines_go_when_the_text_is_too_long() {
        let mut shown = Shown::new();
        for _ in 0..20 {
            shown
                .push(EntryKind::Input, "(λ)")
                .push(EntryKind::Result, "one\n");
        }
        let text = shown.1.clone();
        assert_eq!(shown.0.trimmed_to(&text, 1000, 40), None);
        shown.1 = shown.0.trimmed_to(&text, 100, 40).unwrap();
        assert!(shown.1.starts_with(DROPPED) && text.ends_with(&shown.1[DROPPED.len()..]));
        assert_eq!(shown.0.len, shown.1.len());
        shown.push(EntryKind::Input, "(last)");
        assert!(shown.1.ends_with("one\nCL-USER> (last)"));
        for input in &shown.0.inputs {
            assert!(shown.1[input.line..].starts_with("CL-USER> ("));
            assert!(["(λ)", "(last)"].contains(&&shown.1[input.code.clone()]));
        }
        assert!(
            shown
                .painted(Paint::Prompt)
                .iter()
                .all(|p| *p == "CL-USER> ")
        );
    }
}
