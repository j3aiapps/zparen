//! Shows the symbol `lambda` as λ, as Emacs's prettify-symbols-mode does. The text keeps
//! `lambda`, so it saves, copies and compiles as typed. A `lambda` that a cursor touches shows as
//! typed. The editor cannot draw text narrower than it is, so the text after a λ stays in its
//! column.

use crate::colors;
use crate::lisp::{self, Dialect, Kind};
use crate::settings;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{
    EditorState, Rope, RopeExt as _, TextDecoration, TextDecorationCollection,
};
use gpui_kit::*;
use std::ops::Range;
use std::rc::Rc;

const NAME: &str = "lambda";

/// Where a `lambda` is, and what its color is for.
pub type Place = (Range<usize>, Kind);

pub fn is_lambda(name: &str, kind: Kind) -> bool {
    matches!(kind, Kind::Symbol | Kind::Special) && name.eq_ignore_ascii_case(NAME)
}

/// Each `lambda` in code and quoted data. Strings, comments and longer names have none.
fn places(dialect: Dialect, text: &str) -> Vec<Place> {
    let tokens = lisp::read(dialect, text).tokens.into_iter();
    tokens
        .filter(|t| is_lambda(&text[t.range.clone()], t.kind))
        .map(|t| (t.range, t.kind))
        .collect()
}

/// The places that no cursor or selection touches.
fn untouched(places: &[Place], selections: &[(Range<usize>, bool)]) -> Vec<Place> {
    let touched = |place: &Range<usize>| {
        let touches = |s: &Range<usize>| s.end >= place.start && s.start <= place.end;
        selections.iter().any(|(selected, _)| touches(selected))
    };
    let kept = places.iter().filter(|(place, _)| !touched(place));
    kept.cloned().collect()
}

/// The λs of one editor.
pub struct Lambdas {
    /// Hides the text under each λ.
    hidden: TextDecorationCollection,
    shown: Rc<Vec<Place>>,
    /// Each `lambda` of the text that was read last.
    found: Vec<Place>,
    read: Option<(Rope, Dialect)>,
}

impl Lambdas {
    pub fn new(editor: &Entity<EditorState>, cx: &mut App) -> Self {
        let hidden = editor.update(cx, |editor, cx| {
            editor.create_decorations_collection(Vec::new(), cx)
        });
        Self {
            hidden,
            shown: Rc::default(),
            found: Vec::new(),
            read: None,
        }
    }

    /// Follows the text of an editor that holds code, its cursors, and the setting.
    pub fn follow(&mut self, editor: &Entity<EditorState>, dialect: Dialect, cx: &mut App) {
        if settings::get(cx).show_lambda {
            let state = editor.read(cx);
            let now = Some((state.text().clone(), dialect));
            if self.read != now {
                self.found = places(dialect, &state.value());
                self.read = now;
            }
        }
        let found = std::mem::take(&mut self.found);
        self.show(editor, &found, cx);
        self.found = found;
    }

    /// Shows a λ at each of these places that no cursor touches.
    pub fn show(&mut self, editor: &Entity<EditorState>, places: &[Place], cx: &mut App) {
        let shown = match settings::get(cx).show_lambda {
            true => untouched(places, &editor.read(cx).selections()),
            false => Vec::new(),
        };
        if shown == *self.shown {
            return;
        }
        let style = HighlightStyle {
            // A transparent color would blend with the text's own.
            fade_out: Some(1.),
            ..Default::default()
        };
        let hide = shown
            .iter()
            .map(|(place, _)| TextDecoration::new(place.clone(), style));
        self.hidden.set(hide.collect(), cx);
        self.shown = Rc::new(shown);
    }

    /// The λs, to lay over the editor.
    pub fn render(
        &self,
        editor: &Entity<EditorState>,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        if self.shown.is_empty() {
            return None;
        }
        let (editor, shown, syntax) = (editor.clone(), self.shown.clone(), colors::syntax(cx));
        let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, cx: &mut App| {
            let (size, family) = (
                cx.theme().mono_font_size,
                cx.theme().mono_font_family.clone(),
            );
            let state = editor.read(cx);
            let Some(rows) = state.visible_row_range() else {
                return;
            };
            let text = state.text();
            let from = text.line_start_offset(rows.start);
            let to = text.line_start_offset(rows.end);
            let first = shown.partition_point(|(place, _)| place.start < from);
            let places: Vec<_> = shown[first..]
                .iter()
                .take_while(|(place, _)| place.start < to || rows.end >= text.lines_len())
                .filter_map(|(place, kind)| {
                    Some((state.range_to_bounds(place)?, syntax.color(*kind)))
                })
                .collect();
            // The gutter is not their place when the text is scrolled sideways.
            let left = point(state.line_number_width(), px(0.));
            let mask = ContentMask {
                bounds: Bounds::from_corners(bounds.origin + left, bounds.bottom_right()),
            };
            window.with_content_mask(Some(mask), |window| {
                for (at, color) in places {
                    let run = TextRun {
                        len: "λ".len(),
                        font: font(family.clone()),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let text = window.text_system();
                    let sign = text.shape_line("λ".into(), size, &[run], None);
                    sign.paint(at.origin, at.size.height, TextAlign::Left, None, window, cx)
                        .ok();
                }
            });
        };
        let signs = canvas(|_, _, _| {}, paint);
        Some(signs.absolute().top_0().left_0().size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::{places, untouched};
    use crate::lisp::Dialect;

    fn found(dialect: Dialect, source: &str) -> Vec<&str> {
        let places = places(dialect, source).into_iter();
        places.map(|(place, _)| &source[place]).collect()
    }

    #[test]
    fn each_lambda_in_code_and_quoted_data_counts_in_any_case() {
        let source = "(mapcar (lambda (x) x) '(lambda)) #'(LAMBDA () 1)";
        let expected = ["lambda", "lambda", "LAMBDA"];
        assert_eq!(found(Dialect::CommonLisp, source), expected);
        let source = "(map (lambda [x] x) xs)";
        assert_eq!(found(Dialect::Racket, source), ["lambda"]);
    }

    #[test]
    fn strings_comments_and_longer_names_do_not() {
        let source = "\"lambda\" ; lambda\n#| lambda |# lambda-list my-lambda :lambda \
                      (f lambda- x) (é \"lambda";
        assert!(found(Dialect::CommonLisp, source).is_empty());
    }

    #[test]
    fn a_lambda_shows_as_typed_where_a_cursor_touches_it() {
        let places = places(Dialect::CommonLisp, "(lambda () (lambda ()))");
        let left = |from: usize, to: usize| untouched(&places, &[(from..to, false)]).len();
        assert_eq!(left(0, 0), 2);
        assert_eq!([left(1, 1), left(4, 4), left(7, 7)], [1, 1, 1]);
        assert_eq!(left(8, 11), 2);
        assert_eq!((left(8, 12), left(3, 14)), (1, 0));
    }
}
