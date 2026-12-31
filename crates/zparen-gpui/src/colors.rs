//! The colors of Lisp code, and the highlighter that uses them.

use crate::lisp::{self, Dialect, Kind, Reading};
use crate::themes::Palette;
use gpui_kit::base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory,
};
use gpui_kit::component::input::Rope;
use gpui_kit::{App, Context, HighlightStyle, Hsla, SharedString, Window};
use std::ops::Range;
use std::rc::Rc;

/// The colors of Lisp code, from the theme that shows.
#[derive(Clone, Copy)]
pub struct Syntax {
    comment: Hsla,
    string: Hsla,
    number: Hsla,
    keyword: Hsla,
    special: Hsla,
    definition: Hsla,
    symbol: Hsla,
    meta: Hsla,
    parens: [Hsla; 6],
}

impl Syntax {
    pub fn color(&self, kind: Kind) -> Hsla {
        match kind {
            Kind::Comment => self.comment,
            Kind::String | Kind::Char => self.string,
            Kind::Number => self.number,
            Kind::Keyword => self.keyword,
            Kind::Special => self.special,
            Kind::Definition => self.definition,
            Kind::Symbol => self.symbol,
            Kind::Meta => self.meta,
            Kind::Paren(depth) => self.parens[depth % self.parens.len()],
        }
    }
}

pub fn syntax(cx: &App) -> Syntax {
    let palette = cx.global::<Palette>();
    let of = |name: &str| palette.get(name).unwrap_or_default();
    Syntax {
        comment: of("syn-comment"),
        string: of("syn-string"),
        number: of("syn-number"),
        keyword: of("syn-keyword-arg"),
        special: of("syn-special"),
        definition: of("syn-def"),
        symbol: of("syn-symbol"),
        meta: of("syn-meta"),
        parens: [
            of("paren-0"),
            of("paren-1"),
            of("paren-2"),
            of("paren-3"),
            of("paren-4"),
            of("paren-5"),
        ],
    }
}

/// The colored parts of `range` in order, with plain text between them.
pub fn covering(
    range: &Range<usize>,
    parts: impl Iterator<Item = (Range<usize>, Hsla)>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut runs = Vec::new();
    let mut at = range.start;
    for (part, color) in parts {
        let (from, to) = (part.start.max(range.start), part.end.min(range.end));
        if at < from {
            runs.push((at..from, HighlightStyle::default()));
        }
        runs.push((
            from..to,
            HighlightStyle {
                color: Some(color),
                ..Default::default()
            },
        ));
        at = to;
    }
    if at < range.end {
        runs.push((at..range.end, HighlightStyle::default()));
    }
    runs
}

struct LispHighlighter {
    dialect: Dialect,
    reading: Reading,
    colors: Syntax,
}

impl InputHighlighter for LispHighlighter {
    fn language(&self) -> SharedString {
        self.dialect.id().into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let text = text.to_string();
        self.reading = lisp::read(self.dialect, &text);
        self.colors = syntax(cx);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let first = self
            .reading
            .tokens
            .partition_point(|t| t.range.end <= range.start);
        let tokens = self.reading.tokens[first..]
            .iter()
            .take_while(|t| t.range.start < range.end)
            .map(|t| (t.range.clone(), self.colors.color(t.kind)));
        covering(range, tokens)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// Makes the highlighter an editor asks for by its language's name. Other languages show plain.
pub fn highlighter_factory(cx: &App) -> InputHighlighterFactory {
    let colors = syntax(cx);
    Rc::new(move |id| {
        let dialect = Dialect::from_id(id)?;
        Some(Box::new(LispHighlighter {
            dialect,
            reading: Reading::default(),
            colors,
        }))
    })
}
