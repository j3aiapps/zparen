//! The commands after `:`.

use super::keys::{Command, Shape};
use super::operate::Area;
use super::pattern::Pattern;
use super::{App, Effect, Register, Run, Target, Vim};
use std::cmp::Ordering;
use std::ops::Range;

#[derive(Clone, Default)]
pub struct Substitute {
    pattern: String,
    replacement: String,
}

struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    fn blanks(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\t', ':']);
    }

    fn eat(&mut self, c: char) -> bool {
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn number(&mut self) -> Option<usize> {
        let end = self.rest.find(|c: char| !c.is_ascii_digit());
        let (digits, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        let number = digits.parse().ok()?;
        self.rest = rest;
        Some(number)
    }

    /// Text up to `end`, which a backslash can escape.
    fn until(&mut self, end: char) -> String {
        let mut text = String::new();
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            if c == end {
                self.rest = &self.rest[at + c.len_utf8()..];
                return text;
            }
            text.push(c);
            if c == '\\' {
                match chars.next() {
                    Some((_, next)) if next == end => {
                        text.pop();
                        text.push(next);
                    }
                    Some((_, next)) => text.push(next),
                    None => {}
                }
            }
        }
        self.rest = "";
        text
    }
}

impl Vim {
    /// The lines that an address such as `.`, `$`, `'a` or `/name/+2` stands for.
    fn address(&self, reader: &mut Reader, run: &Run) -> Result<Option<usize>, String> {
        let lines = run.lines();
        let here = lines.of(run.view.cursor);
        let mut line = if reader.eat('.') {
            Some(here)
        } else if reader.eat('$') {
            Some(lines.last())
        } else if reader.eat('\'') {
            let name = reader.rest.chars().next().ok_or("The mark has no name")?;
            reader.eat(name);
            let at = self.marks.get(&name).ok_or("The mark is not set")?;
            Some(lines.of((*at).min(run.view.text.len())))
        } else if let Some(c @ ('/' | '?')) = reader.rest.chars().next() {
            reader.eat(c);
            let pattern = Pattern::new(&reader.until(c))?;
            let end = lines.end(here);
            let at = if c == '/' { end } else { lines.start(here) };
            let found = super::find(&pattern, &run.view.text, at, c == '/', 1);
            Some(lines.of(found.ok_or("Pattern not found")?.start))
        } else {
            reader.number().map(|n| n.max(1) - 1)
        };
        while let Some(c @ ('+' | '-')) = reader.rest.chars().next() {
            reader.eat(c);
            let by = reader.number().unwrap_or(1);
            let from = line.unwrap_or(here);
            line = Some(if c == '+' {
                from + by
            } else {
                from.saturating_sub(by)
            });
        }
        Ok(line)
    }

    fn range(&self, reader: &mut Reader, run: &Run) -> Result<Option<(usize, usize)>, String> {
        let last = run.lines().last();
        if reader.eat('%') {
            return Ok(Some((0, last)));
        }
        let first = self.address(reader, run)?;
        reader.rest = reader.rest.trim_start_matches(' ');
        if !reader.eat(',') {
            return Ok(first.map(|line| (line.min(last), line.min(last))));
        }
        reader.rest = reader.rest.trim_start_matches(' ');
        let here = run.lines().of(run.view.cursor);
        let from = first.unwrap_or(here);
        let to = self.address(reader, run)?.unwrap_or(here);
        Ok(Some((from.min(to).min(last), from.max(to).min(last))))
    }

    pub(super) fn ex(&mut self, text: &str, run: &mut Run) {
        if let Err(message) = self.ex_line(text, run) {
            run.says(message);
            run.fail();
        }
    }

    fn ex_line(&mut self, text: &str, run: &mut Run) -> Result<(), String> {
        let mut reader = Reader { rest: text };
        reader.blanks();
        let range = self.range(&mut reader, run)?;
        reader.blanks();
        let end = reader.rest.find(|c: char| !c.is_ascii_alphabetic());
        let (name, rest) = reader.rest.split_at(end.unwrap_or(reader.rest.len()));
        let (bang, rest) = match rest.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        // `:s/a/b/` can come right after its name, and `:sort` starts with it.
        let is = |full: &str, short: &str| name.starts_with(short) && full.starts_with(name);
        let here = run.lines().of(run.view.cursor);
        let (first, last) = range.unwrap_or((here, here));
        let argument = rest.trim();
        let one = argument.chars().next();
        let command = |register| Command {
            register,
            count: None,
            operator: None,
            lines: true,
            to_end: false,
            target: Target::Lines,
        };
        if name.is_empty() && rest.is_empty() {
            let Some((_, line)) = range else {
                return Ok(());
            };
            self.jump_from(run.view.cursor);
            run.view.cursor = run.lines().first_character(line);
        } else if name.is_empty() {
            return Err(format!("Not an editor command: {text}"));
        } else if is("write", "w") || name == "update" {
            run.does(Effect::Save);
        } else if name == "wq" || is("xit", "x") {
            run.does(Effect::SaveAndClose);
        } else if is("quit", "q") || is("close", "clo") {
            run.does(Effect::Close { discard: bang });
        } else if name == "make" {
            run.does(Effect::App(App::CompileFile));
        } else if is("nohlsearch", "noh") {
            run.shared.highlight = false;
        } else if is("undo", "u") {
            run.does(Effect::Undo);
        } else if is("redo", "red") {
            run.does(Effect::Redo);
        } else if is("startinsert", "start") {
            let at = run.view.cursor;
            self.start_insert(at, command(None), None, run);
        } else if is("substitute", "s") {
            self.substitute(range.unwrap_or((here, here)), rest, run)?;
        } else if is("global", "g") || is("vglobal", "v") {
            let all = range.unwrap_or((0, run.lines().last()));
            let not = bang || name.starts_with('v');
            self.global(all, rest, not, run)?;
        } else if is("delete", "d") || is("yank", "y") {
            let area = Area::lines(&run.lines(), first, last);
            let delete = name.starts_with('d');
            let operator = if delete {
                super::Operator::Delete
            } else {
                super::Operator::Yank
            };
            let change = run.shared.change.clone();
            let before = run.view.cursor;
            self.operate(operator, area, command(one), None, run);
            run.shared.change = change;
            if !delete {
                run.view.cursor = before;
            }
        } else if is("put", "pu") {
            let lines = run.lines();
            run.view.cursor = lines.start(last);
            let clipboard = &run.view.clipboard;
            let Some(old) = run.shared.register(one, clipboard) else {
                return Err("The register is empty".into());
            };
            let shape = Shape::Lines;
            let text = old.text.clone();
            run.shared
                .registers
                .insert('\u{1}', Register { text, shape });
            let change = run.shared.change.clone();
            self.paste(!bang, false, command(Some('\u{1}')), run);
            run.shared.registers.remove(&'\u{1}');
            run.shared.change = change;
        } else if is("join", "j") {
            let last = if first == last { last + 1 } else { last };
            run.view.cursor = run.lines().start(first);
            let mut join = command(None);
            join.count = Some(last - first + 1);
            let change = run.shared.change.clone();
            self.join(!bang, join, run);
            run.shared.change = change;
        } else if is("normal", "norm") {
            self.normal(range, rest.trim_start(), run);
        } else if is("sort", "sor") {
            let all = range.unwrap_or((0, run.lines().last()));
            self.sort(all, bang, argument, run)?;
        } else if is("registers", "reg") || is("display", "di") {
            run.says(registers(run, argument));
        } else if name == "marks" {
            let lines = run.lines();
            let marks = self.marks.iter().filter(|(c, _)| c.is_alphabetic());
            let marks = marks.map(|(c, at)| format!("{c} {}", lines.of(*at) + 1));
            let marks = marks.collect::<Vec<_>>().join(", ");
            run.says(if marks.is_empty() {
                "No marks".into()
            } else {
                format!("Marks and their lines: {marks}")
            });
        } else if is("delmarks", "delm") {
            if bang {
                self.marks.retain(|c, _| !c.is_lowercase());
            } else {
                self.marks.retain(|c, _| !argument.contains(*c));
            }
        } else {
            return Err(format!("Not an editor command: {name}"));
        }
        Ok(())
    }

    /// `:s/pattern/replacement/flags`
    fn substitute(
        &mut self,
        (first, last): (usize, usize),
        rest: &str,
        run: &mut Run,
    ) -> Result<(), String> {
        let mut reader = Reader {
            rest: rest.trim_start(),
        };
        let mut flags = reader.rest.to_string();
        let separator = reader.rest.chars().next();
        let mut rule = match separator.filter(|c| !c.is_alphanumeric() && *c != '&') {
            Some(separator) => {
                reader.eat(separator);
                let pattern = reader.until(separator);
                let replacement = reader.until(separator);
                flags = reader.rest.to_string();
                Substitute {
                    pattern,
                    replacement,
                }
            }
            None => run
                .shared
                .substitute
                .clone()
                .ok_or("There is no previous :s")?,
        };
        if rule.pattern.is_empty() {
            let search = run.shared.search.as_ref();
            rule.pattern = search.ok_or("There is no previous search")?.source.clone();
        }
        let digits = flags.find(|c: char| c.is_ascii_digit());
        let (flags, count) = flags.split_at(digits.unwrap_or(flags.len()));
        let (first, last) = match count.trim().parse::<usize>() {
            Ok(count) => (last, last + count.max(1) - 1),
            Err(_) => (first, last),
        };
        if let Some(flag) = flags.chars().find(|c| !"giIne& ".contains(*c)) {
            return Err(format!(":s has no flag {flag} here"));
        }
        let mut pattern = Pattern::new(&rule.pattern)?;
        if flags.contains('i') {
            pattern = pattern.ignoring_case();
        }
        if flags.contains('I') {
            pattern = pattern.respecting_case();
        }
        let every = flags.contains('g');
        let lines = run.lines();
        let last = last.min(lines.last());
        let (start, end) = (lines.start(first), lines.end(last));
        let mut line_before = None;
        let found: Vec<_> = pattern
            .all(&run.view.text, start)
            .take_while(|m| m.range.start <= end)
            .filter(|m| {
                let line = lines.of(m.range.start);
                every || line_before.replace(line) != Some(line)
            })
            .collect();
        let line = found.last().map(|m| lines.of(m.range.start));
        self.search(true, &rule.pattern, run)?;
        run.shared.substitute = Some(rule.clone());
        if flags.contains('n') {
            run.says(format!("{} matches", found.len()));
            return Ok(());
        }
        let Some(line) = line else {
            return if flags.contains('e') {
                Ok(())
            } else {
                Err(format!("Pattern not found: {}", rule.pattern))
            };
        };
        let old = run.view.text.clone();
        let mut text = Vec::with_capacity(old.len());
        let mut from = 0;
        let mut more = 0;
        for found in &found {
            text.extend_from_slice(&old[from..found.range.start]);
            let new = replacement(&rule.replacement, &old, &found.groups);
            let count = |text: &[char]| text.iter().filter(|c| **c == '\n').count() as isize;
            more += count(&new) - count(&old[found.range.clone()]);
            text.extend(new);
            from = found.range.end;
        }
        text.extend_from_slice(&old[from..]);
        self.put(run, text);
        let lines = run.lines();
        run.view.cursor = lines.first_character(line.saturating_add_signed(more));
        if found.len() > 1 {
            run.says(format!("{} substitutions", found.len()));
        }
        Ok(())
    }

    /// `:g/pattern/command`
    fn global(
        &mut self,
        (first, last): (usize, usize),
        rest: &str,
        not: bool,
        run: &mut Run,
    ) -> Result<(), String> {
        let mut reader = Reader {
            rest: rest.trim_start(),
        };
        let separator = reader.rest.chars().next().ok_or("There is no pattern")?;
        reader.eat(separator);
        let source = reader.until(separator);
        let command = reader.rest.trim().to_string();
        if command.starts_with(['g', 'v']) || command.starts_with("norm") {
            return Err(format!(":g cannot run :{command} here"));
        }
        if !source.is_empty() {
            self.search(true, &source, run)?;
        }
        let pattern = Pattern::new(&source)?;
        let lines = run.lines();
        let hits: Vec<usize> = (first..=last)
            .filter(|&line| pattern.all(lines.line(line), 0).next().is_some() != not)
            .map(|line| lines.start(line))
            .collect();
        if hits.is_empty() {
            return Err(format!("Pattern not found: {source}"));
        }
        // An edit moves the lines after it.
        let mut shift = 0isize;
        for at in hits {
            let before = run.view.text.len() as isize;
            run.view.cursor = at.saturating_add_signed(shift).min(run.view.text.len());
            // A line where `:s` finds nothing does not stop the rest.
            if !command.is_empty()
                && let Err(message) = self.ex_line(&command, run)
                && !message.starts_with("Pattern not found")
            {
                return Err(message);
            }
            shift += run.view.text.len() as isize - before;
        }
        run.reply
            .effects
            .retain(|e| !matches!(e, Effect::Message(_)));
        Ok(())
    }

    /// `:normal` plays keys on the cursor's line, or at the start of each line of a range.
    fn normal(&mut self, range: Option<(usize, usize)>, keys: &str, run: &mut Run) {
        // An insert at the end is complete.
        let once = |line: &str| super::read(&format!("{line}{keys}\x1b"));
        let all = match range {
            None => vec![once("")],
            // A command that adds lines moves the rest, so it goes from the last line up.
            Some((first, last)) => (first..=last)
                .rev()
                .map(|line| once(&format!("{}G0", line + 1)))
                .collect(),
        };
        run.does(Effect::Play(all));
    }

    fn sort(
        &mut self,
        (first, last): (usize, usize),
        reverse: bool,
        flags: &str,
        run: &mut Run,
    ) -> Result<(), String> {
        if let Some(flag) = flags.chars().find(|c| !"iun ".contains(*c)) {
            return Err(format!(":sort has no flag {flag} here"));
        }
        let lines = run.lines();
        let range: Range<usize> = lines.start(first)..lines.end(last);
        let text: String = run.view.text[range.clone()].iter().collect();
        let mut rows: Vec<&str> = text.split('\n').collect();
        let numeric = flags.contains('n');
        let ignore_case = flags.contains('i');
        let number = |row: &str| {
            let start = row.find(|c: char| c.is_ascii_digit())?;
            let digits: String = row[start..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            let number: i64 = digits.parse().ok()?;
            Some(if row[..start].ends_with('-') {
                -number
            } else {
                number
            })
        };
        let compare = |a: &&str, b: &&str| -> Ordering {
            if numeric {
                number(a).cmp(&number(b))
            } else if ignore_case {
                a.to_lowercase().cmp(&b.to_lowercase())
            } else {
                a.cmp(b)
            }
        };
        rows.sort_by(compare);
        if reverse {
            rows.reverse();
        }
        if flags.contains('u') {
            rows.dedup_by(|a, b| compare(a, b) == Ordering::Equal);
        }
        let new: Vec<char> = rows.join("\n").chars().collect();
        self.splice(run, range.clone(), &new);
        run.view.cursor = range.start;
        Ok(())
    }
}

/// The replacement with `&`, `\1` and `\n` filled in, and `\u`, `\U`, `\l`, `\L` up to `\E`.
fn replacement(source: &str, text: &[char], groups: &[Option<Range<usize>>]) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    let (mut next, mut all): (Option<bool>, Option<bool>) = (None, None);
    let mut push = |c: char, next: &mut Option<bool>, all: Option<bool>| match next.take().or(all) {
        Some(true) => out.extend(c.to_uppercase()),
        Some(false) => out.extend(c.to_lowercase()),
        None => out.push(c),
    };
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        let group = match c {
            '&' => Some(0),
            '\\' => match chars.next() {
                Some(digit @ '0'..='9') => Some(digit as usize - '0' as usize),
                Some('n' | 'r') => {
                    push('\n', &mut next, None);
                    continue;
                }
                Some('t') => {
                    push('\t', &mut next, None);
                    continue;
                }
                Some(c @ ('u' | 'l')) => {
                    next = Some(c == 'u');
                    continue;
                }
                Some(c @ ('U' | 'L')) => {
                    all = Some(c == 'U');
                    continue;
                }
                Some('E' | 'e') => {
                    (next, all) = (None, None);
                    continue;
                }
                Some(c) => {
                    push(c, &mut next, all);
                    continue;
                }
                None => {
                    push('\\', &mut next, all);
                    continue;
                }
            },
            _ => None,
        };
        match group {
            Some(group) => {
                let range = groups.get(group).cloned().flatten().unwrap_or(0..0);
                for &c in &text[range] {
                    push(c, &mut next, all);
                }
            }
            None => push(c, &mut next, all),
        }
    }
    out
}

fn registers(run: &Run, wanted: &str) -> String {
    let shown =
        run.shared.registers.iter().filter(|(name, _)| {
            !name.is_control() && (wanted.is_empty() || wanted.contains(**name))
        });
    let shown = shown.map(|(name, register)| {
        let text: String = register.text.chars().take(30).collect();
        format!("\"{name} {}", text.replace('\n', "⏎"))
    });
    let shown = shown.collect::<Vec<_>>().join("   ");
    if shown.is_empty() {
        "The registers are empty".into()
    } else {
        shown
    }
}
