//! A text by lines, and the places in it that Vim's motions go to.

use super::pattern::{symbol, word};
use crate::lisp::Dialect;
use crate::tree::{self, Node, NodeKind};
use std::ops::Range;
use std::rc::Rc;

pub struct Lines<'a> {
    pub text: &'a [char],
    starts: Vec<usize>,
}

fn blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

struct Word {
    from: usize,
    to: usize,
    line: usize,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a [char]) -> Self {
        let mut starts = vec![0];
        starts.extend(
            (0..text.len())
                .filter(|&at| text[at] == '\n')
                .map(|at| at + 1),
        );
        Self { text, starts }
    }

    pub fn count(&self) -> usize {
        self.starts.len()
    }

    pub fn last(&self) -> usize {
        self.starts.len() - 1
    }

    pub fn of(&self, at: usize) -> usize {
        self.starts.partition_point(|&start| start <= at) - 1
    }

    pub fn start(&self, line: usize) -> usize {
        self.starts[line.min(self.last())]
    }

    /// Where a line ends, before its newline.
    pub fn end(&self, line: usize) -> usize {
        match self.starts.get(line + 1) {
            Some(next) => next - 1,
            None => self.text.len(),
        }
    }

    pub fn len(&self, line: usize) -> usize {
        self.end(line) - self.start(line)
    }

    pub fn line(&self, line: usize) -> &'a [char] {
        &self.text[self.start(line)..self.end(line)]
    }

    pub fn column(&self, at: usize) -> usize {
        at - self.start(self.of(at))
    }

    /// The place in a column, or the line's end when it is shorter.
    pub fn at(&self, line: usize, column: usize) -> usize {
        let line = line.min(self.last());
        self.start(line).saturating_add(column).min(self.end(line))
    }

    /// The last place a Normal mode cursor can have on the line of `at`, or `at`.
    pub fn on_character(&self, at: usize) -> usize {
        let at = at.min(self.text.len());
        let line = self.of(at);
        let last = self.end(line).saturating_sub(1).max(self.start(line));
        at.min(last)
    }

    pub fn first_character(&self, line: usize) -> usize {
        let line = line.min(self.last());
        let blanks = self.line(line).iter().take_while(|&&c| blank(c)).count();
        self.start(line) + blanks
    }

    pub fn is_empty(&self, line: usize) -> bool {
        self.len(line) == 0
    }

    pub fn is_blank(&self, line: usize) -> bool {
        self.line(line).iter().all(|&c| c.is_whitespace())
    }

    fn find_word(
        &self,
        from: (usize, usize),
        forward: bool,
        big: bool,
        empty_is_word: bool,
    ) -> Option<Word> {
        let in_big = |c: char| !c.is_whitespace();
        let other = |c: char| !symbol(c) && !c.is_whitespace();
        let tests: &[&dyn Fn(char) -> bool] = if big { &[&in_big] } else { &[&symbol, &other] };
        let (mut line, column) = from;
        let mut at = column as isize;
        let step = if forward { 1 } else { -1 };
        let next = |line: usize| {
            let next = line.checked_add_signed(step)?;
            (next < self.count()).then_some(next)
        };
        let edge = |line: usize| if forward { 0 } else { self.len(line) as isize };
        if empty_is_word && self.is_empty(line) {
            line = next(line)?;
            at = edge(line);
        }
        loop {
            let chars = self.line(line);
            if empty_is_word && chars.is_empty() {
                let (from, to) = (0, 0);
                return Some(Word { from, to, line });
            }
            let hit = |test: &dyn Fn(char) -> bool, at: isize| {
                usize::try_from(at)
                    .ok()
                    .and_then(|at| chars.get(at))
                    .is_some_and(|&c| test(c))
            };
            let stop = if forward { chars.len() as isize } else { -1 };
            while at != stop {
                let Some(test) = tests.iter().find(|test| hit(test, at)) else {
                    at += step;
                    continue;
                };
                let start = at;
                while at != stop && hit(test, at) {
                    at += step;
                }
                // It started at the end of a word, so the next one counts.
                if start == column as isize && line == from.0 && at == start + step {
                    continue;
                }
                return Some(Word {
                    from: start.min(at + 1) as usize,
                    to: start.max(at) as usize,
                    line,
                });
            }
            line = next(line)?;
            at = edge(line);
        }
    }

    /// Where `w`, `e`, `b` and `ge` go. A Lisp symbol is one word.
    pub fn word(&self, at: usize, times: usize, forward: bool, end: bool, big: bool) -> usize {
        let line = self.of(at);
        let first = (line, at - self.start(line));
        let mut from = first;
        // A start going forward and an end going back can be the word it is in.
        let extra = forward != end;
        let times = times + usize::from(extra);
        let mut words = Vec::new();
        for _ in 0..times {
            let Some(word) = self.find_word(from, forward, big, !(forward && end)) else {
                let line = if forward { self.last() } else { 0 };
                let at = if forward { self.len(line) } else { 0 };
                words.push(Word {
                    line,
                    from: at,
                    to: at,
                });
                break;
            };
            let column = if forward {
                word.to.saturating_sub(1)
            } else {
                word.from
            };
            from = (word.line, column);
            words.push(word);
        }
        let complete = words.len() == times;
        let begins_here = {
            let word = &words[0];
            let edge = if forward { word.from } else { word.to };
            (word.line, edge) == first
        };
        if extra && complete && !begins_here && words.len() > 1 {
            words.pop();
        }
        let word = words.last().expect("at least one word");
        let column = match (forward, end) {
            (true, true) => word.to.saturating_sub(1),
            (false, true) => word.to,
            _ => word.from,
        };
        self.at(word.line, column)
    }

    pub fn paragraph(&self, at: usize, times: usize, forward: bool) -> usize {
        let mut line = self.of(at);
        for _ in 0..times {
            let mut inside = false;
            loop {
                inside |= !self.is_empty(line);
                let next = if forward {
                    line + 1
                } else {
                    line.wrapping_sub(1)
                };
                if next >= self.count() {
                    return if forward { self.text.len() } else { 0 };
                }
                line = next;
                if inside && self.is_empty(line) {
                    break;
                }
            }
        }
        self.start(line)
    }

    /// Where sentences start: after `.`, `!` or `?` with a blank, and around empty lines.
    fn sentences(&self) -> Vec<usize> {
        let mut starts = Vec::new();
        let mut fresh = true;
        let mut at = 0;
        while at < self.text.len() {
            let c = self.text[at];
            let empty = c == '\n' && (at == 0 || self.text[at - 1] == '\n');
            if empty {
                if at == 0 || !(at >= 2 && self.text[at - 2] == '\n') {
                    starts.push(at);
                }
                fresh = true;
            } else if fresh && !c.is_whitespace() {
                starts.push(at);
                fresh = false;
            } else if matches!(c, '.' | '!' | '?') {
                let mut end = at + 1;
                while matches!(self.text.get(end), Some(')' | ']' | '"' | '\'')) {
                    end += 1;
                }
                if self.text.get(end).is_none_or(|c| c.is_whitespace()) {
                    fresh = true;
                    at = end;
                    continue;
                }
            }
            at += 1;
        }
        starts
    }

    pub fn sentence(&self, at: usize, times: usize, forward: bool) -> usize {
        let starts = self.sentences();
        if forward {
            let next = starts.iter().filter(|&&start| start > at).nth(times - 1);
            next.copied().unwrap_or(self.text.len())
        } else {
            let before = starts.iter().rev().filter(|&&start| start < at);
            before.clone().nth(times - 1).copied().unwrap_or(0)
        }
    }

    pub fn sentence_around(&self, at: usize, around: bool) -> Range<usize> {
        let starts = self.sentences();
        let from = starts.iter().rfind(|&&start| start <= at).copied();
        let from = from.unwrap_or(0);
        let next = starts.iter().find(|&&start| start > at).copied();
        let next = next.unwrap_or(self.text.len());
        let mut end = next;
        while !around && end > from + 1 && self.text[end - 1].is_whitespace() {
            end -= 1;
        }
        from..end
    }

    /// `ip` and `ap`, as lines.
    pub fn paragraph_around(&self, line: usize, times: usize, around: bool) -> (usize, usize) {
        let empty = |line: usize| self.is_empty(line);
        let (mut first, mut last) = (line, line);
        while first > 0 && empty(first - 1) == empty(line) {
            first -= 1;
        }
        let grow = |last: &mut usize| {
            let kind = empty(*last);
            while *last < self.last() && empty(*last + 1) == kind {
                *last += 1;
            }
        };
        grow(&mut last);
        let more = if around { 2 * times - 1 } else { times - 1 };
        for _ in 0..more {
            if last < self.last() {
                last += 1;
                grow(&mut last);
            } else if around && !empty(line) {
                while first > 0 && empty(first - 1) {
                    first -= 1;
                }
            }
        }
        (first, last)
    }

    /// `iw` and `aw`. Here a hyphen ends a word, so `iw` can take a part of a symbol.
    pub fn word_around(
        &self,
        at: usize,
        around: bool,
        big: bool,
        times: usize,
    ) -> Option<Range<usize>> {
        let line = self.of(at);
        let (first, last) = (self.start(line), self.end(line));
        let text = self.text;
        let kind = |c: char| match c {
            c if c.is_whitespace() => 0,
            c if big || word(c) => 1,
            _ => 2,
        };
        let run = |at: usize| {
            (at..last)
                .find(|&i| kind(text[i]) != kind(text[at]))
                .unwrap_or(last)
        };
        let blank = |at: usize| at < last && kind(text[at]) == 0;
        let here = kind(*text[..last].get(at)?);
        let mut from = at;
        while from > first && kind(text[from - 1]) == here {
            from -= 1;
        }
        // `iw` takes a word or blanks. `aw` takes both.
        let mut to = at;
        let mut alone = true;
        for _ in 0..times.min(last - first) {
            if to == last {
                break;
            }
            let blanks = blank(to);
            to = run(to);
            if around && to < last && (blanks || blank(to)) {
                to = run(to);
                alone = false;
            }
        }
        if around && alone && here != 0 && times == 1 {
            let start = from;
            while from > first && kind(text[from - 1]) == 0 {
                from -= 1;
            }
            // The indentation stays.
            if from == first {
                from = start;
            }
        }
        Some(from..to)
    }

    pub fn quotes_around(&self, at: usize, quote: char, around: bool) -> Option<Range<usize>> {
        let line = self.of(at);
        let (first, chars) = (self.start(line), self.line(line));
        let mut marks = Vec::new();
        let mut escaped = false;
        for (column, &c) in chars.iter().enumerate() {
            if c == quote && !escaped {
                marks.push(first + column);
            }
            escaped = c == '\\' && !escaped;
        }
        let pair = marks.as_chunks::<2>().0.iter().find(|pair| at <= pair[1])?;
        Some(inside(pair[0]..pair[1] + 1, 1, around))
    }

    /// The bracket that matches the one at `at`, by counting.
    pub fn partner(&self, at: usize) -> Option<usize> {
        let c = *self.text.get(at)?;
        let pairs = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')];
        let (open, close) = pairs.into_iter().find(|&(o, cl)| c == o || c == cl)?;
        let forward = c == open;
        self.unmatched(at, open, close, forward, 1)
    }

    /// The nth bracket from `at` that has no partner on the way.
    pub fn unmatched(
        &self,
        at: usize,
        open: char,
        close: char,
        forward: bool,
        times: usize,
    ) -> Option<usize> {
        let (deeper, out) = if forward {
            (open, close)
        } else {
            (close, open)
        };
        let mut depth = times;
        // With fewer brackets than `times`, the last one.
        let mut far = None;
        let mut check = |i: usize| {
            let c = self.text[i];
            if c == deeper {
                depth += 1;
            } else if c == out {
                depth -= 1;
                if depth < times && far.is_none_or(|(least, _)| depth < least) {
                    far = Some((depth, i));
                }
            }
            depth == 0
        };
        let found = if forward {
            (at + 1..self.text.len()).find(|&i| check(i))
        } else {
            (0..at.min(self.text.len())).rev().find(|&i| check(i))
        };
        found.or(far.map(|(_, i)| i))
    }

    pub fn brackets_around(
        &self,
        at: usize,
        (open, close): (char, char),
        times: usize,
        around: bool,
    ) -> Option<Range<usize>> {
        let c = self.text.get(at).copied();
        let (mut from, mut times) = (at, times);
        if c == Some(open) {
            times -= 1;
        }
        if times > 0 {
            from = self.unmatched(at, open, close, false, times)?;
        }
        let to = self.unmatched(from, open, close, true, 1)?;
        Some(inside(from..to + 1, 1, around))
    }
}

fn inside(range: Range<usize>, edge: usize, around: bool) -> Range<usize> {
    if around {
        range
    } else {
        range.start + edge..range.end - edge
    }
}

/// The lists around `at` with their parens, from the inside out. In Lisp code a paren in a
/// string or a comment does not count.
fn lists(nodes: &[Rc<Node>], text: &[char], at: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut level = nodes;
    while let Some(list) = level
        .iter()
        .find(|n| n.kind == NodeKind::List && n.start <= at && at < n.to)
    {
        if list.closed {
            let open = list.start + usize::from(text[list.start] == '#');
            if open <= at {
                found.insert(0, open..list.to);
            }
        }
        level = &list.children;
    }
    found
}

/// `%`, from the first bracket at or after the cursor on its line.
pub fn partner(lines: &Lines, dialect: Option<Dialect>, at: usize) -> Option<usize> {
    let end = lines.end(lines.of(at));
    let at = (at..end).find(|&i| "()[]{}".contains(lines.text[i]))?;
    if let Some(dialect) = dialect {
        let nodes = tree::parse(dialect, lines.text);
        for list in lists(&nodes, lines.text, at) {
            if list.start == at {
                return Some(list.end - 1);
            }
            if list.end - 1 == at {
                return Some(list.start);
            }
        }
    }
    lines.partner(at)
}

/// The brackets around the cursor: `ib`, `a[` and the like.
pub fn brackets(
    lines: &Lines,
    dialect: Option<Dialect>,
    selected: Range<usize>,
    pair: (char, char),
    times: usize,
    around: bool,
) -> Option<Range<usize>> {
    let grown = selected.len() > 1;
    let covers = |range: &Range<usize>| {
        !grown
            || range.start <= selected.start
                && selected.end <= range.end
                && range.len() > selected.len()
    };
    if let (Some(dialect), '(' | '[') = (dialect, pair.0) {
        let nodes = tree::parse(dialect, lines.text);
        let found = lists(&nodes, lines.text, selected.start)
            .into_iter()
            .filter(|list| lines.text[list.start] == pair.0)
            .map(|list| inside(list, 1, around))
            .filter(covers)
            .nth(times - 1);
        if found.is_some() {
            return found;
        }
    }
    (times..times + 2)
        .filter_map(|times| lines.brackets_around(selected.start, pair, times, around))
        .find(covers)
        .or_else(|| {
            // Outside of any, the next one.
            let open = |i: &usize| lines.text[*i] == pair.0;
            let next = (selected.start..lines.text.len()).find(open);
            let next = next.filter(|_| !grown && times == 1)?;
            lines.brackets_around(next, pair, 1, around)
        })
}
