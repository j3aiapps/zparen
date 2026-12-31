//! What stands at the ends of lines: Lisp's answers and the problems. Also the box that shows
//! a problem in full.

use super::{FileTab, Workspace};
use crate::lisp::{self, Reading};
use crate::problems;
use crate::results::{Item, Shown};
use crate::settings;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{EditorState, Rope, RopeExt as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use std::collections::BTreeMap;
use std::ops::Range;
use zparen_core::ops::{Fix, Note};

/// The problem a line ends with: the worst that starts on it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LineProblem {
    /// The end of the line, where the message goes.
    end: usize,
    text: SharedString,
    error: bool,
    /// All the line's notes, by their places in the file's list.
    notes: Vec<usize>,
}

/// An answer after the form it is about, at the end of the line.
struct Chip {
    end: usize,
    text: SharedString,
    color: Hsla,
    background: Hsla,
}

/// The box with a line's problems in full.
pub(super) struct ProblemBox {
    at: Point<Pixels>,
    notes: Vec<Note>,
}

/// A message on one short line, without SBCL's "(during macroexpansion of ...)" before it.
fn short(message: &str) -> String {
    let expansion = ["(during macroexpansion of ", "(during expansion of "]
        .iter()
        .any(|lead| message.starts_with(lead));
    let body = match message.split_once("...))") {
        Some((_, rest)) if expansion => rest,
        _ => message,
    };
    let line = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 120 {
        let start: String = line.chars().take(119).collect();
        format!("{start}…")
    } else {
        line
    }
}

/// The problems of each line. `notes` has the worst first. SBCL's own remarks add no text.
pub(super) fn line_problems(rope: &Rope, reading: &Reading, notes: &[Note]) -> Vec<LineProblem> {
    let text = rope.to_string();
    let mut lines: BTreeMap<usize, LineProblem> = BTreeMap::new();
    for (ix, note) in notes.iter().enumerate() {
        let error = matches!(note.severity.as_str(), "error" | "read-error");
        if !error && !matches!(note.severity.as_str(), "warning" | "style-warning") {
            continue;
        }
        let Some(offset) = note.location.as_ref().and_then(|l| l.offset) else {
            continue;
        };
        let at = lisp::byte_offset(&text, offset);
        let start = problems::marked(&text, reading, at, &note.message).start;
        let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
        let line = lines.entry(end).or_insert_with(|| LineProblem {
            end,
            text: short(&note.message).into(),
            error,
            notes: Vec::new(),
        });
        line.notes.push(ix);
    }
    let mut lines: Vec<_> = lines.into_values().collect();
    for line in &mut lines {
        if line.notes.len() > 1 {
            line.text = format!("{}  +{}", line.text, line.notes.len() - 1).into();
        }
    }
    lines
}

/// Draws the messages over the editor, which must come before this in the same parent.
fn line_ends(
    editor: Entity<EditorState>,
    chips: Vec<Chip>,
    lines: Vec<LineProblem>,
    workspace: WeakEntity<Workspace>,
) -> impl IntoElement {
    let prepaint = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let theme = cx.theme();
        let (danger, warning) = (theme.danger, theme.warning);
        let size = theme.mono_font_size * 0.92;
        let font = font(theme.mono_font_family.clone());
        let shape = |text: &SharedString, color: Hsla, window: &Window| {
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let system = window.text_system();
            system.shape_line(text.clone(), size, &[run], None)
        };
        let end_of = |end: usize, cx: &App| {
            let end = editor.read(cx).range_to_bounds(&(end..end))?;
            (end.origin.y < bounds.bottom()).then_some(end)
        };
        // How far the chips on a line reach.
        let mut taken: BTreeMap<usize, Pixels> = BTreeMap::new();
        let mut answers = Vec::new();
        for chip in chips {
            let Some(end) = end_of(chip.end, cx) else {
                continue;
            };
            let text = shape(&chip.text, chip.color, window);
            let left = taken.get(&chip.end).copied().unwrap_or(end.origin.x) + size;
            let place = Bounds::new(
                point(left, end.origin.y),
                gpui_kit::size(text.width + size, end.size.height),
            );
            taken.insert(chip.end, place.right());
            answers.push((place, text, chip.background));
        }
        let mut shown = Vec::new();
        for line in lines {
            let Some(end) = end_of(line.end, cx) else {
                continue;
            };
            let color = if line.error { danger } else { warning }.opacity(0.85);
            let text = shape(&line.text, color, window);
            let left = taken.get(&line.end).copied().unwrap_or(end.origin.x) + size * 2.;
            let place = Bounds::new(
                point(left, end.origin.y),
                gpui_kit::size(text.width, end.size.height),
            );
            let hitbox = window.insert_hitbox(place, HitboxBehavior::BlockMouse);
            shown.push((line, text, place, hitbox));
        }
        (answers, shown)
    };
    canvas(prepaint, move |bounds, (answers, shown), window, cx| {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (place, text, background) in answers {
                let mut chip = place;
                chip.origin.y += px(1.);
                chip.size.height -= px(2.);
                window.paint_quad(fill(chip, background).corner_radii(px(5.)));
                let at = place.origin + point((place.size.width - text.width) / 2., px(0.));
                text.paint(at, place.size.height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            for (line, text, place, hitbox) in shown {
                text.paint(
                    place.origin,
                    place.size.height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
                window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                let workspace = workspace.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    let at = place.bottom_left();
                    workspace
                        .update(cx, |this, cx| this.open_problem_box(&line, at, window, cx))
                        .ok();
                });
            }
        });
    })
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl Workspace {
    fn open_problem_box(
        &mut self,
        line: &LineProblem,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let notes = self.problems.read(cx).of(&tab.path);
        let notes: Vec<Note> = line
            .notes
            .iter()
            .filter_map(|ix| notes.get(*ix).cloned())
            .collect();
        tab.editor.update(cx, |editor, cx| {
            editor.set_selected_range(line.end..line.end, cx);
            editor.focus(window, cx);
        });
        self.problem_box = Some(ProblemBox { at, notes });
        cx.notify();
    }

    pub(super) fn close_problem_box(&mut self, cx: &mut Context<Self>) {
        if self.problem_box.take().is_some() {
            cx.notify();
        }
    }

    /// Makes an edit the compiler suggests, if the code it is for is still there.
    fn apply_fix(&mut self, fix: &Fix, window: &mut Window, cx: &mut Context<Self>) {
        self.close_problem_box(cx);
        if self.locked(cx) {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let applied = tab.editor.update(cx, |editor, cx| {
            let text = editor.value().to_string();
            let Some(range) = fix_range(&text, fix) else {
                return false;
            };
            editor.set_selected_range(range, cx);
            editor.replace(fix.text.clone(), window, cx);
            editor.focus(window, cx);
            true
        });
        if !applied {
            self.message = "The code changed, so the fix does not apply".into();
            cx.notify();
        }
    }

    pub(super) fn render_problem_box(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let ProblemBox { at, notes } = self.problem_box.as_ref()?;
        let theme = cx.theme();
        let rows = notes.iter().enumerate().map(|(ix, note)| {
            let (message, asked) = (note.message.clone(), note.clone());
            let color = match note.severity.as_str() {
                "error" | "read-error" => theme.danger,
                _ => theme.warning,
            };
            let fixes = note.fixes.iter().enumerate().map(|(n, fix)| {
                let fix = fix.clone();
                Button::new(SharedString::from(format!("fix-{ix}-{n}")))
                    .xsmall()
                    .primary()
                    .label(fix.label.clone())
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.apply_fix(&fix, window, cx)),
                    )
            });
            v_flex()
                .gap_2()
                .pl_2()
                .border_l_2()
                .border_color(color)
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(note.message.clone()),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new(("copy-problem", ix))
                                .xsmall()
                                .label("Copy")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        message.clone(),
                                    ));
                                    this.close_problem_box(cx);
                                })),
                        )
                        .child(
                            Button::new(("fix-problem", ix))
                                .xsmall()
                                .label("Ask AI to Fix")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.close_problem_box(cx);
                                    this.fix_note(&asked, cx);
                                })),
                        )
                        .children(fixes),
                )
        });
        let panel = v_flex()
            .id("problem")
            .occlude()
            .gap_3()
            .p_3()
            .max_w(px(560.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_problem_box(cx)))
            .children(rows);
        Some(deferred(
            anchored()
                .position(*at)
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        ))
    }

    /// What to draw at the ends of a tab's lines. The settings can hide the problems.
    pub(super) fn render_line_ends(
        &self,
        tab: &FileTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let problems = if settings::get(cx).inline_problems {
            tab.line_problems.clone()
        } else {
            Vec::new()
        };
        let theme = cx.theme();
        let text = tab.editor.read(cx).text();
        let chip = |item: &Item| {
            let color = match item.shown {
                Shown::Error(_) => theme.danger,
                Shown::Pending(_) => theme.muted_foreground,
                _ => theme.primary,
            };
            let row = text.offset_to_point(item.range.end).row;
            Some(Chip {
                end: text.line_end_offset(row),
                text: item.shown.on_line()?.into(),
                color,
                background: color.opacity(0.12),
            })
        };
        let chips = tab.results.items().iter().filter_map(chip).collect();
        line_ends(tab.editor.clone(), chips, problems, cx.weak_entity())
    }
}

/// The bytes a fix replaces, if they still hold what it was made for.
fn fix_range(text: &str, fix: &Fix) -> Option<Range<usize>> {
    let start = lisp::byte_offset(text, fix.offset);
    let range = start..start + fix.old.len();
    (text.get(range.clone()) == Some(fix.old.as_str())).then_some(range)
}

#[cfg(test)]
mod tests {
    use super::{fix_range, line_problems, short};
    use crate::lisp::{Dialect, read};
    use gpui_kit::component::input::Rope;
    use zparen_core::ops::{Fix, Note, SourceLocation};

    fn note(severity: &str, message: &str, offset: i64) -> Note {
        Note {
            message: message.into(),
            severity: severity.into(),
            location: Some(SourceLocation {
                file: None,
                buffer: None,
                offset: Some(offset),
                snippet: None,
            }),
            fixes: Vec::new(),
        }
    }

    #[test]
    fn a_line_ends_with_its_worst_problem() {
        let text = "(defun é ()\n  (car x))\n(b)";
        let notes = [
            note("error", "undefined function: B", 24),
            note("warning", "undefined variable: X", 0),
            note("style-warning", "about X too", 0),
            note("note", "slow", 0),
        ];
        let reading = read(Dialect::CommonLisp, text);
        let lines = line_problems(&Rope::from(text), &reading, &notes);
        let found: Vec<_> = lines
            .iter()
            .map(|l| (&text[..l.end], l.text.as_ref(), l.error))
            .collect();
        assert_eq!(
            found,
            [
                ("(defun é ()", "about X too", false),
                ("(defun é ()\n  (car x))", "undefined variable: X", false),
                (text, "undefined function: B", true),
            ]
        );
    }

    #[test]
    fn messages_become_one_short_line() {
        assert_eq!(
            short("(during macroexpansion of (LOOP FOR ...)) bad\n  clause"),
            "bad clause"
        );
        assert_eq!(short("a ...)) b"), "a ...)) b");
        assert_eq!(short(&"x".repeat(300)).chars().count(), 120);
    }

    #[test]
    fn a_fix_needs_the_code_it_is_for() {
        let fix = Fix {
            label: "Rename".into(),
            offset: 3,
            old: "foo".into(),
            text: "bar".into(),
        };
        assert_eq!(fix_range("é (foo)", &fix), Some(4..7));
        assert_eq!(fix_range("é (fob)", &fix), None);
        assert_eq!(fix_range("é", &fix), None);
    }
}
