//! What Vim's operators do to a part of the text, and the commands that edit without one.

use super::keys::{Case, Command, Operator, Shape};
use super::lines::Lines;
use super::{Extent, Goal, Mode, Run, Vim};
use crate::indent;
use std::ops::Range;

/// CodeMirror's indent unit, which the current app has.
const INDENT: usize = 2;

/// What an operator takes. Lines are one piece, without the last newline. A block has a piece on
/// each line.
#[derive(Clone, Debug)]
pub struct Area {
    pub shape: Shape,
    pub pieces: Vec<Range<usize>>,
}

impl Area {
    pub fn characters(range: Range<usize>) -> Self {
        Self {
            shape: Shape::Characters,
            pieces: vec![range],
        }
    }

    pub fn lines(lines: &Lines, first: usize, last: usize) -> Self {
        let piece = lines.start(first)..lines.end(last);
        Self {
            shape: Shape::Lines,
            pieces: vec![piece],
        }
    }

    fn start(&self) -> usize {
        self.pieces[0].start
    }

    /// The lines it touches.
    fn rows(&self, lines: &Lines) -> Range<usize> {
        let last = &self.pieces[self.pieces.len() - 1];
        let end = match self.shape {
            Shape::Characters => last.end.saturating_sub(1).max(last.start),
            _ => last.end,
        };
        lines.of(self.start())..lines.of(end) + 1
    }
}

impl Vim {
    /// The first and the last column of a block, the last one not in it.
    pub(super) fn columns(&self, lines: &Lines, cursor: usize) -> (usize, usize) {
        let (a, b) = (lines.column(self.anchor), lines.column(cursor));
        if self.goal == Some(Goal::End) {
            return (a, usize::MAX);
        }
        (a.min(b), a.max(b) + 1)
    }

    /// What is selected in Visual mode.
    pub(super) fn area(&self, lines: &Lines, cursor: usize, shape: Shape) -> Area {
        let (from, to) = (self.anchor.min(cursor), self.anchor.max(cursor));
        let (first, last) = (lines.of(from), lines.of(to));
        match shape {
            Shape::Characters => {
                // A line's end is not in it, so `v$d` leaves the next line where it is.
                let end = lines.end(last);
                Area::characters(from..(to + 1).min(end).max(from))
            }
            Shape::Lines => Area::lines(lines, first, last),
            Shape::Block => {
                let (left, right) = self.columns(lines, cursor);
                let piece = |line| lines.at(line, left)..lines.at(line, right);
                Area {
                    shape,
                    pieces: (first..=last).map(piece).collect(),
                }
            }
        }
    }

    pub(super) fn extent(&self, lines: &Lines, cursor: usize) -> Extent {
        let (from, to) = (self.anchor.min(cursor), self.anchor.max(cursor));
        let count = lines.of(to) - lines.of(from) + 1;
        let shape = match self.mode {
            Mode::Visual(shape) => shape,
            _ => Shape::Characters,
        };
        let columns = match shape {
            Shape::Block => {
                let (left, right) = self.columns(lines, cursor);
                right - left
            }
            Shape::Characters if count == 1 => to - from + 1,
            _ => lines.column(to) + 1,
        };
        Extent {
            shape,
            lines: count,
            columns,
        }
    }

    fn keep(&mut self, area: &Area, name: Option<char>, yanked: bool, run: &mut Run) {
        let text = &run.view.text;
        let pieces = area.pieces.iter();
        let mut kept = pieces
            .map(|piece| text[piece.clone()].iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        if area.shape == Shape::Lines {
            kept.push('\n');
        }
        if matches!(name, Some('+' | '*')) {
            run.does(super::Effect::Copy(kept.clone()));
        }
        run.shared.keep(name, kept, area.shape, yanked);
    }

    pub(super) fn operate(
        &mut self,
        operator: Operator,
        area: Area,
        command: Command,
        extent: Option<Extent>,
        run: &mut Run,
    ) {
        let start = area.start();
        let rows = area.rows(&run.lines());
        let before = run.view.cursor;
        match operator {
            Operator::Yank => {
                self.keep(&area, command.register, true, run);
                let lines = run.lines();
                // As in the current app, `yiw` leaves the cursor where it is.
                let to = if extent.is_none() { before } else { start };
                run.view.cursor = lines.on_character(to);
                let end = area.pieces.last().map_or(start, |p| p.end);
                self.marks.insert('[', start);
                self.marks.insert(']', end.saturating_sub(1).max(start));
                return;
            }
            Operator::Delete => {
                self.keep(&area, command.register, false, run);
                if area.shape == Shape::Lines {
                    let piece = area.pieces[0].clone();
                    let range = if piece.end < run.view.text.len() {
                        piece.start..piece.end + 1
                    } else {
                        piece.start.saturating_sub(1)..piece.end
                    };
                    self.splice(run, range, &[]);
                    let lines = run.lines();
                    run.view.cursor =
                        lines.on_character(lines.first_character(rows.start.min(lines.last())));
                } else {
                    for piece in area.pieces.iter().rev() {
                        self.splice(run, piece.clone(), &[]);
                    }
                    run.view.cursor = run.lines().on_character(start);
                }
            }
            Operator::Change => {
                self.keep(&area, command.register, false, run);
                let mut to = start;
                if area.shape == Shape::Lines {
                    // The indentation of the first line stays.
                    let end = area.pieces[0].end;
                    to = run.lines().first_character(rows.start).min(end);
                    self.splice(run, to..end, &[]);
                } else {
                    for piece in area.pieces.iter().rev() {
                        self.splice(run, piece.clone(), &[]);
                    }
                }
                let column = run.lines().column(to);
                self.start_insert(to, command, extent, run);
                if let Some(insertion) = &mut self.insertion {
                    insertion.block =
                        (area.shape == Shape::Block).then_some((rows.start + 1..rows.end, column));
                }
                return;
            }
            Operator::Indent { right } => {
                // In Visual mode the count is how far.
                let times = if extent.is_some() { command.times() } else { 1 };
                if area.shape == Shape::Block {
                    self.shift_block(&area, times, right, run);
                    run.view.cursor = start;
                    return self.remember(command, extent, run);
                }
                self.indent_lines(rows.clone(), times, right, run);
                run.view.cursor = run.lines().first_character(rows.start);
            }
            Operator::Reindent => {
                self.reindent_lines(rows.clone(), run);
                run.view.cursor = run.lines().first_character(rows.start);
                run.reply.by_command = true;
            }
            Operator::Case(case) => {
                for piece in &area.pieces {
                    let new = change_case(&run.view.text[piece.clone()], case);
                    self.splice(run, piece.clone(), &new);
                }
                let one = case == Case::Swap
                    && matches!(command.target, super::Target::Motion(super::Motion::Right));
                let to = match area.shape {
                    // `~` goes on to the next character.
                    Shape::Characters if one => area.pieces[0].end,
                    Shape::Lines if extent.is_none() && rows.len() == 1 => {
                        run.lines().first_character(rows.start)
                    }
                    Shape::Lines => before,
                    _ => start,
                };
                run.view.cursor = run.lines().on_character(to);
            }
            Operator::Comment => {
                self.comment_lines(rows.clone(), run);
                run.view.cursor = run.lines().first_character(rows.start);
                run.reply.by_command = true;
            }
        }
        let on = run.lines().on_character(run.view.cursor);
        run.view.cursor = on;
        self.remember(command, extent, run);
    }

    pub(super) fn indent_lines(
        &mut self,
        rows: Range<usize>,
        times: usize,
        right: bool,
        run: &mut Run,
    ) {
        let by = INDENT * times.min(100);
        for row in rows.rev() {
            let lines = run.lines();
            if lines.is_empty(row) {
                continue;
            }
            let start = lines.start(row);
            if right {
                self.splice(run, start..start, &vec![' '; by]);
            } else {
                let blanks = lines.first_character(row) - start;
                self.splice(run, start..start + blanks.min(by), &[]);
            }
        }
    }

    fn shift_block(&mut self, area: &Area, times: usize, right: bool, run: &mut Run) {
        let by = INDENT * times.min(100);
        for piece in area.pieces.iter().rev().filter(|piece| !piece.is_empty()) {
            let at = piece.start;
            if right {
                self.splice(run, at..at, &vec![' '; by]);
            } else {
                let rest = run.view.text[at..].iter().take(by);
                let blanks = rest.take_while(|c| **c == ' ').count();
                self.splice(run, at..at + blanks, &[]);
            }
        }
    }

    pub(super) fn reindent_lines(&mut self, rows: Range<usize>, run: &mut Run) {
        let Some(dialect) = run.view.dialect else {
            return;
        };
        let lines = run.lines();
        let range = lines.start(rows.start)..lines.end(rows.end - 1);
        let (range, new) = indent::reindent(dialect, &run.view.text, range, run.view.specs);
        let mut text = run.view.text.clone();
        text.splice(range, new.chars());
        self.put(run, text);
    }

    /// Makes the lines comments, or code again when all of them are comments.
    pub(super) fn comment_lines(&mut self, rows: Range<usize>, run: &mut Run) {
        const MARK: [char; 3] = [';', ';', ' '];
        let lines = run.lines();
        let full: Vec<usize> = rows.filter(|&row| !lines.is_blank(row)).collect();
        let first = |row: usize| lines.first_character(row);
        let commented = full
            .iter()
            .all(|&row| run.view.text[first(row)..].starts_with(&MARK[..2]));
        let column = full.iter().map(|&row| first(row) - lines.start(row)).min();
        let places: Vec<Range<usize>> = full
            .iter()
            .map(|&row| {
                if commented {
                    let blank = run.view.text.get(first(row) + 2) == Some(&' ');
                    first(row)..first(row) + 2 + usize::from(blank)
                } else {
                    let at = lines.start(row) + column.unwrap_or(0);
                    at..at
                }
            })
            .collect();
        for place in places.into_iter().rev() {
            self.splice(run, place, if commented { &[] } else { &MARK });
        }
    }

    pub(super) fn replace(&mut self, new: char, command: Command, run: &mut Run) {
        let at = run.view.cursor;
        if let Mode::Visual(shape) = self.mode {
            let lines = run.lines();
            let extent = self.extent(&lines, at);
            let area = self.area(&lines, at, shape);
            self.leave_visual(run);
            for piece in &area.pieces {
                for i in piece.clone() {
                    if run.view.text[i] != '\n' {
                        self.splice(run, i..i + 1, &[new]);
                    }
                }
            }
            run.view.cursor = run.lines().on_character(area.start());
            return self.remember(command, Some(extent), run);
        }
        let end = run.lines().end(run.lines().of(at));
        let times = command.times();
        if at + times > end {
            return run.fail();
        }
        if new == '\n' {
            self.splice(run, at..at + times, &[]);
            let after = &run.view.text[at..];
            let blanks = after.iter().take_while(|c| **c == ' ').count();
            self.splice(run, at..at + blanks, &[]);
            let indent = self.new_line(at, true, run);
            run.view.cursor = at + 1 + indent;
        } else {
            self.splice(run, at..at + times, &vec![new; times]);
            run.view.cursor = at + times - 1;
        }
        self.remember(command, None, run);
    }

    pub(super) fn paste(&mut self, after: bool, indent: bool, command: Command, run: &mut Run) {
        let Some(register) = run.shared.register(command.register, &run.view.clipboard) else {
            return run.fail();
        };
        let times = command.times();
        let mut extent = None;
        let mut after = after;
        if let Mode::Visual(shape) = self.mode {
            let lines = run.lines();
            let at = run.view.cursor;
            extent = Some(self.extent(&lines, at));
            let area = self.area(&lines, at, shape);
            self.leave_visual(run);
            self.keep(&area, None, false, run);
            for piece in area.pieces.iter().rev() {
                self.splice(run, piece.clone(), &[]);
            }
            let start = area.start();
            run.view.cursor = start;
            if register.shape == Shape::Lines {
                // Whole lines need a line of their own.
                let mut text = register.text.trim_end_matches('\n').to_string();
                for _ in 1..times {
                    text.push('\n');
                    text.push_str(register.text.trim_end_matches('\n'));
                }
                if shape != Shape::Lines {
                    text = format!("\n{text}\n");
                }
                let new: Vec<char> = text.chars().collect();
                self.splice(run, start..start, &new);
                let first = start + usize::from(shape != Shape::Lines);
                let lines = run.lines();
                run.view.cursor = lines.on_character(lines.first_character(lines.of(first)));
                return self.remember(command, extent, run);
            }
            after = false;
        }
        let at = run.view.cursor;
        let lines = run.lines();
        let line = lines.of(at);
        match register.shape {
            Shape::Characters => {
                let text = register.text.repeat(times);
                let new: Vec<char> = text.chars().collect();
                let place = if after {
                    (at + 1).min(lines.end(line))
                } else {
                    at
                };
                self.splice(run, place..place, &new);
                let to = if new.contains(&'\n') {
                    place
                } else {
                    // As in the current app, `P` leaves the cursor after the text.
                    (place + new.len()).saturating_sub(usize::from(after || extent.is_some()))
                };
                run.view.cursor = run.lines().on_character(to);
            }
            Shape::Lines => {
                let mut text = register.text.trim_end_matches('\n').to_string();
                if register.text.ends_with("\n\n") {
                    text = register.text[..register.text.len() - 1].to_string();
                }
                if indent {
                    text = moved_to(&text, lines.first_character(line) - lines.start(line));
                }
                let all = vec![text; times].join("\n");
                let (place, all) = if after {
                    (lines.end(line), format!("\n{all}"))
                } else {
                    (lines.start(line), format!("{all}\n"))
                };
                let new: Vec<char> = all.chars().collect();
                self.splice(run, place..place, &new);
                let lines = run.lines();
                let first = if after { line + 1 } else { line };
                run.view.cursor = lines.on_character(lines.first_character(first));
            }
            Shape::Block => {
                let rows: Vec<Vec<char>> = register
                    .text
                    .split('\n')
                    .map(|row| row.repeat(times).chars().collect())
                    .collect();
                let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                let empty = lines.is_empty(line);
                let column = lines.column(at) + usize::from(after && !empty);
                for (i, row) in rows.iter().enumerate() {
                    if line + i >= run.lines().count() {
                        let end = run.view.text.len();
                        self.splice(run, end..end, &['\n']);
                    }
                    let len = run.lines().len(line + i);
                    let place = run.lines().at(line + i, column);
                    let mut new = vec![' '; column.saturating_sub(len)];
                    new.extend(row);
                    if column < len {
                        new.resize(new.len() + width - row.len(), ' ');
                    }
                    self.splice(run, place..place, &new);
                }
                run.view.cursor = run.lines().at(line, column);
            }
        }
        self.remember(command, extent, run);
    }

    pub(super) fn join(&mut self, spaces: bool, command: Command, run: &mut Run) {
        let at = run.view.cursor;
        let lines = run.lines();
        let mut extent = None;
        let (first, last) = if let Mode::Visual(shape) = self.mode {
            extent = Some(self.extent(&lines, at));
            let rows = self.area(&lines, at, shape).rows(&lines);
            (rows.start, (rows.end - 1).max(rows.start + 1))
        } else {
            let line = lines.of(at);
            (line, line + command.times().max(2) - 1)
        };
        if first == lines.last() {
            self.leave_visual(run);
            return run.fail();
        }
        let last = last.min(lines.last());
        self.leave_visual(run);
        for _ in first..last {
            let lines = run.lines();
            let end = lines.end(first);
            let next = if spaces {
                lines.first_character(first + 1)
            } else {
                end + 1
            };
            let glued = matches!(run.view.text.get(next), Some(')' | '\n') | None);
            let blank =
                end == lines.start(first) || run.view.text[..end].last().is_some_and(|c| *c == ' ');
            let new: &[char] = if spaces && !glued && !blank {
                &[' ']
            } else {
                &[]
            };
            self.splice(run, end..next, new);
            run.view.cursor = end;
        }
        run.view.cursor = run.lines().on_character(run.view.cursor);
        self.remember(command, extent, run);
    }

    /// Ctrl-A and Ctrl-X: the number at the cursor, or the next one on the line.
    pub(super) fn add(&mut self, more: bool, command: Command, run: &mut Run) {
        let at = run.view.cursor;
        let lines = run.lines();
        let (start, end) = (lines.start(lines.of(at)), lines.end(lines.of(at)));
        let text = &run.view.text;
        let by = command.times() as i64 * if more { 1 } else { -1 };
        let mut i = start;
        while i < end {
            if !text[i].is_ascii_digit() {
                i += 1;
                continue;
            }
            let hex = text[i] == '0'
                && matches!(text.get(i + 1), Some('x' | 'X'))
                && text.get(i + 2).is_some_and(|c| c.is_ascii_hexdigit());
            let digits = if hex { i + 2 } else { i };
            let radix = if hex { 16 } else { 10 };
            let mut to = digits;
            while to < end && text[to].is_digit(radix) {
                to += 1;
            }
            if to <= at {
                i = to;
                continue;
            }
            let negative = !hex && i > start && text[i - 1] == '-';
            let from = i - usize::from(negative);
            let number: String = text[digits..to].iter().collect();
            let Ok(number) = i64::from_str_radix(&number, radix) else {
                return run.fail();
            };
            let number = if negative { -number } else { number }.saturating_add(by);
            let width = to - digits;
            let new = match (hex, text[digits] == '0' && width > 1) {
                (true, _) => format!("0x{number:0width$x}"),
                (false, true) => {
                    let sign = if number < 0 { "-" } else { "" };
                    format!("{sign}{:0width$}", number.abs())
                }
                (false, false) => number.to_string(),
            };
            let new: Vec<char> = new.chars().collect();
            self.splice(run, from..to, &new);
            run.view.cursor = from + new.len() - 1;
            return self.remember(command, None, run);
        }
        run.fail();
    }
}

fn change_case(text: &[char], case: Case) -> Vec<char> {
    let turned = |c: char| {
        let base = if c.is_ascii_lowercase() { b'a' } else { b'A' };
        if c.is_ascii_alphabetic() {
            char::from((c as u8 - base + 13) % 26 + base)
        } else {
            c
        }
    };
    let mut new = Vec::with_capacity(text.len());
    for &c in text {
        let upper = match case {
            Case::Swap => !c.is_uppercase(),
            Case::Lower => false,
            Case::Upper => true,
            Case::Rot13 => {
                new.push(turned(c));
                continue;
            }
        };
        if upper {
            new.extend(c.to_uppercase());
        } else {
            new.extend(c.to_lowercase());
        }
    }
    new
}

/// The lines, moved together so the first one starts at `column`.
fn moved_to(text: &str, column: usize) -> String {
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let first = text.lines().next().map_or(0, indent);
    let moved = text.split('\n').map(|line| {
        if line.trim().is_empty() {
            return line.to_string();
        }
        let to = (indent(line) + column).saturating_sub(first);
        " ".repeat(to) + &line[indent(line)..]
    });
    moved.collect::<Vec<_>>().join("\n")
}
