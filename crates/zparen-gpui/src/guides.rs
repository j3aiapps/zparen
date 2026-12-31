//! Thin lines in the indentation, one under the open paren of each form that spans lines.
//! In Lisp a body lines up under its form, so a guide shows which lines are in that form. The
//! guide of the form around the cursor takes its paren's color.

use crate::colors;
use crate::lisp::{Dialect, Kind};
use crate::themes::Palette;
use crate::tree::{self, Node, NodeKind, Text};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{EditorState, RopeExt as _};
use gpui_kit::*;
use std::ops::Range;
use std::rc::Rc;

/// A guide down some lines in a row. Lines and columns count from 0.
#[derive(Debug, Clone, PartialEq)]
struct Guide {
    column: usize,
    lines: Range<usize>,
    /// Its form, in [`Guides::forms`].
    form: usize,
}

/// A form that spans lines.
#[derive(Debug, Clone, PartialEq)]
struct Form {
    range: Range<usize>,
    depth: usize,
}

/// The guides of one text.
#[derive(Debug, Default, PartialEq)]
pub struct Guides {
    guides: Vec<Guide>,
    forms: Vec<Form>,
}

struct Line {
    start: usize,
    /// How many characters its indentation has.
    indent: usize,
    blank: bool,
    /// Where the string or the comment opens that the line starts in: from there on, its
    /// spaces are text.
    text_from: usize,
}

struct Reader<'a> {
    text: &'a Text,
    lines: Vec<Line>,
    found: Guides,
}

impl Reader<'_> {
    fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|l| l.start <= at) - 1
    }

    fn column(&self, at: usize) -> usize {
        at - self.lines[self.line_of(at)].start
    }

    /// Notes the lines that start in a string or a comment.
    fn read_texts(&mut self, nodes: &[Rc<Node>]) {
        for node in nodes {
            match node.kind {
                NodeKind::List => self.read_texts(&node.children),
                NodeKind::String | NodeKind::BlockComment => {
                    let column = self.column(node.start);
                    let first = self.line_of(node.start) + 1;
                    let last = self.lines.partition_point(|l| l.start < node.to);
                    for line in self.lines.get_mut(first..last).unwrap_or_default() {
                        line.text_from = column;
                    }
                }
                _ => {}
            }
        }
    }

    fn read_forms(&mut self, nodes: &[Rc<Node>], depth: usize) {
        for node in nodes.iter().filter(|n| n.kind == NodeKind::List) {
            let (first, last) = (self.line_of(node.start), self.line_of(node.to));
            if first == last {
                continue;
            }
            // The paren itself, after the # of a vector.
            let vector = self.text.chars.get(node.start) == Some(&'#');
            let column = self.column(node.start) + usize::from(vector);
            let form = self.found.forms.len();
            self.found.forms.push(Form {
                range: node.start..node.to,
                depth,
            });
            let mut run: Option<Range<usize>> = None;
            for n in first + 1..=last {
                let line = &self.lines[n];
                let inside = if line.blank {
                    n < last
                } else {
                    line.indent > column
                };
                if inside && column < line.text_from {
                    run.get_or_insert(n..n).end = n + 1;
                } else {
                    let lines = run.take();
                    self.found.guides.extend(lines.map(|lines| Guide {
                        column,
                        lines,
                        form,
                    }));
                }
            }
            self.found.guides.extend(run.map(|lines| Guide {
                column,
                lines,
                form,
            }));
            self.read_forms(&node.children, depth + 1);
        }
    }
}

impl Guides {
    pub fn read(dialect: Dialect, source: &str) -> Self {
        let text = Text::new(source);
        let nodes = tree::parse(dialect, &text.chars);
        let mut lines = Vec::new();
        let mut start = 0;
        for line in text.chars.split(|c| *c == '\n') {
            let indent = line.iter().take_while(|c| **c == ' ').count();
            lines.push(Line {
                start,
                indent,
                blank: line.iter().all(|c| c.is_whitespace()),
                text_from: usize::MAX,
            });
            start += line.len() + 1;
        }
        let mut reader = Reader {
            text: &text,
            lines,
            found: Guides::default(),
        };
        reader.read_texts(&nodes);
        reader.read_forms(&nodes, 0);
        reader.found
    }

    /// The innermost form around a character that spans lines.
    fn around(&self, position: usize) -> Option<usize> {
        self.forms.iter().rposition(|f| f.range.contains(&position))
    }
}

/// Draws the guides over the editor, which must come before this in the same parent.
pub fn render(
    editor: &Entity<EditorState>,
    guides: Rc<Guides>,
    cursor: usize,
    cx: &App,
) -> impl IntoElement + use<> {
    let faint = cx.global::<Palette>().get("text-faint");
    let faint = faint.unwrap_or(cx.theme().border).opacity(0.35);
    let syntax = colors::syntax(cx);
    let around = guides.around(cursor);
    let active = around.map(|f| {
        syntax
            .color(Kind::Paren(guides.forms[f].depth))
            .opacity(0.75)
    });
    let editor = editor.clone();
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let state = editor.read(cx);
            let Some(rows) = state.visible_row_range() else {
                return;
            };
            let theme = cx.theme();
            let fonts = window.text_system();
            let code = fonts.resolve_font(&font(theme.mono_font_family.clone()));
            let Ok(cell) = fonts.advance(code, theme.mono_font_size, ' ') else {
                return;
            };
            let Some(left) = rows.clone().find_map(|row| {
                let start = state.text().line_start_offset(row);
                Some(state.range_to_bounds(&(start..start))?.origin.x)
            }) else {
                return;
            };
            let mut lines = Vec::new();
            for guide in &guides.guides {
                let color = active.filter(|_| Some(guide.form) == around);
                let from = guide.lines.start.max(rows.start);
                for row in from..guide.lines.end.min(rows.end) {
                    if let Some(at) = state.row_bounds(row) {
                        let x = left + cell.width * (guide.column as f32 + 0.5);
                        let line = Bounds::new(point(x, at.origin.y), size(px(1.), at.size.height));
                        lines.push(fill(line, color.unwrap_or(faint)));
                    }
                }
            }
            // The gutter is not the guides' place when the text is scrolled sideways.
            let gutter = state.line_number_width();
            let place =
                Bounds::from_corners(bounds.origin + point(gutter, px(0.)), bounds.bottom_right());
            window.with_content_mask(Some(ContentMask { bounds: place }), |window| {
                for line in lines {
                    window.paint_quad(line);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::Guides;
    use crate::lisp::Dialect;

    /// The text with a | at each guide's column.
    fn draw(source: &str) -> String {
        let guides = Guides::read(Dialect::CommonLisp, source).guides;
        let line = |(n, text): (usize, &str)| {
            let mut chars: Vec<char> = text.chars().collect();
            for guide in guides.iter().filter(|g| g.lines.contains(&n)) {
                chars.resize(chars.len().max(guide.column + 1), ' ');
                chars[guide.column] = '|';
            }
            chars.iter().collect::<String>().trim_end().to_string()
        };
        let lines: Vec<_> = source.split('\n').enumerate().map(line).collect();
        lines.join("\n")
    }

    #[test]
    fn guides_run_down_from_each_open_paren_in_the_indentation() {
        assert_eq!(
            draw("(defun f (x)\n  (let ((a 1)\n        (b 2))\n    (when a\n      (print b))))"),
            "(defun f (x)\n| (let ((a 1)\n| |    |(b 2))\n| | (when a\n| | | (print b))))"
        );
        assert_eq!(draw("(a (b c)\n   d)"), "(a (b c)\n|  d)");
        assert_eq!(draw("(a\n)"), "(a\n)");
        assert_eq!(draw("#(a\n   b)"), "#(a\n | b)");
    }

    #[test]
    fn guides_go_through_blank_lines_inside_a_form() {
        assert_eq!(
            draw("(a\n  (b\n\n    c))\n\n(d)"),
            "(a\n| (b\n| |\n| | c))\n\n(d)"
        );
        assert_eq!(draw("(a\n  b)\n\n(d)"), "(a\n| b)\n\n(d)");
    }

    #[test]
    fn guides_stop_where_a_string_opens() {
        assert_eq!(
            draw("(defun f ()\n  \"Doc\n   more\"\n  1)"),
            "(defun f ()\n| \"Doc\n|  more\"\n| 1)"
        );
        assert_eq!(
            draw("(a\n  (b \"x\n      y\"))"),
            "(a\n| (b \"x\n| |   y\"))"
        );
    }

    #[test]
    fn the_cursors_guide_is_its_innermost_form_that_spans_lines() {
        let text = "(é\n  (b\n    (c d)))";
        let guides = Guides::read(Dialect::CommonLisp, text);
        let at = |c: char| {
            let position = text.chars().position(|x| x == c).unwrap();
            guides.around(position).map(|f| guides.forms[f].range.start)
        };
        assert_eq!(at('d'), Some(5));
        assert_eq!(at('é'), Some(0));
        assert_eq!(Guides::read(Dialect::CommonLisp, "(a b)").around(1), None);
    }

    #[test]
    fn odd_text_never_panics() {
        for text in [
            "",
            "(",
            "(\n",
            "\"\n(",
            "#|\n\n",
            "(\n\n\t(\r\n",
            ")\n)",
            "#(\n",
        ] {
            for dialect in [Dialect::CommonLisp, Dialect::Scheme, Dialect::Racket] {
                Guides::read(dialect, text).around(1);
            }
        }
    }
}
