//! Vim's keys, without a window: keys and a text go in, and the text, the cursor and what the
//! rest of the app must do come out. `workspace/vim.rs` connects it to an editor.
//!
//! The current app uses codemirror-vim. `cases.json` has what that does, and a test compares.

mod ex;
mod forms;
pub mod keys;
mod lines;
mod operate;
mod pattern;

use crate::indent::{self, Specs};
use crate::lisp::Dialect;
use crate::structural::{self, Outcome};
use crate::tree;
use keys::{
    Action, App, Command, Find, InsertAt, Key, Motion, Object, Operator, Paredit, Parsed, Place,
    Shape, Target,
};
use lines::Lines;
use operate::Area;
use pattern::Pattern;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Normal,
    Insert,
    Overwrite,
    Visual(Shape),
}

impl Mode {
    /// As the status bar shows it.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Normal => "normal",
            Mode::Insert => "insert",
            Mode::Overwrite => "replace",
            Mode::Visual(Shape::Characters) => "visual",
            Mode::Visual(Shape::Lines) => "visual linewise",
            Mode::Visual(Shape::Block) => "visual blockwise",
        }
    }

    pub fn inserts(self) -> bool {
        matches!(self, Mode::Insert | Mode::Overwrite)
    }
}

/// The editor as a command finds it and leaves it.
pub struct View<'a> {
    pub text: Vec<char>,
    pub cursor: usize,
    pub dialect: Option<Dialect>,
    pub specs: &'a Specs,
    /// The lines on the screen.
    pub visible: Range<usize>,
    pub clipboard: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Ask for a line after `/`, `?` or `:`, with this in it.
    Prompt(char, String),
    App(App),
    Undo,
    Redo,
    ScrollLines(isize),
    ScrollTo(Place),
    Message(String),
    Copy(String),
    /// Keys to take one after the other. A command that fails ends its group.
    Play(Vec<Vec<Key>>),
    Save,
    SaveAndClose,
    /// Without `discard`, unsaved edits are asked about.
    Close {
        discard: bool,
    },
}

#[derive(Default, Debug)]
pub struct Reply {
    pub effects: Vec<Effect>,
    /// The command could not do its work, which ends a macro.
    pub failed: bool,
    /// Parinfer must leave this edit alone.
    pub by_command: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Register {
    text: String,
    shape: Shape,
}

struct Search {
    source: String,
    pattern: Pattern,
    forward: bool,
}

/// How much a command in Visual mode took, so `.` takes as much.
#[derive(Clone, Copy, Debug)]
struct Extent {
    shape: Shape,
    lines: usize,
    columns: usize,
}

#[derive(Clone, Debug)]
struct Change {
    command: Command,
    extent: Option<Extent>,
    typed: String,
}

/// What every editor shares.
#[derive(Default)]
pub struct Shared {
    registers: BTreeMap<char, Register>,
    search: Option<Search>,
    highlight: bool,
    find: Option<Find>,
    change: Option<Change>,
    /// A macro is text, so it can be pasted, changed and yanked again.
    recording: Option<(char, String)>,
    played: Option<char>,
    substitute: Option<ex::Substitute>,
    /// What was typed at the prompts, the last one at the end.
    searches: Vec<String>,
    lines: Vec<String>,
}

impl Shared {
    pub fn recording(&self) -> Option<char> {
        self.recording.as_ref().map(|(name, _)| *name)
    }

    pub fn history(&self, prompt: char) -> &[String] {
        if prompt == ':' {
            &self.lines
        } else {
            &self.searches
        }
    }

    /// Keeps a line that was typed at a prompt, though it was given up.
    pub fn remember_line(&mut self, prompt: char, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        let history = if prompt == ':' {
            &mut self.lines
        } else {
            &mut self.searches
        };
        history.retain(|old| old != line);
        history.push(line.into());
    }

    /// The pattern whose matches show.
    pub fn highlighted(&self) -> Option<&str> {
        let search = self.search.as_ref().filter(|_| self.highlight)?;
        Some(&search.source)
    }

    /// The matches to show, at most `limit`.
    pub fn matches(&self, text: &[char], limit: usize) -> Vec<Range<usize>> {
        let Some(search) = self.search.as_ref().filter(|_| self.highlight) else {
            return Vec::new();
        };
        let all = search.pattern.all(text, 0).map(|m| m.range);
        all.filter(|range| !range.is_empty()).take(limit).collect()
    }

    /// Where a search would go, while it is typed.
    pub fn preview(source: &str, forward: bool, view: &View) -> Option<Range<usize>> {
        let pattern = Pattern::new(source).ok()?;
        find(&pattern, &view.text, view.cursor, forward, 1)
    }

    fn note(&mut self, keys: &str) {
        if let Some((_, macro_keys)) = &mut self.recording {
            macro_keys.push_str(keys);
        }
    }

    /// Keeps what a command took. `name` is the register the user named.
    fn keep(&mut self, name: Option<char>, text: String, shape: Shape, yanked: bool) {
        let register = Register { text, shape };
        match name {
            Some('_') => return,
            Some(c) if c.is_ascii_uppercase() => {
                let old = self.registers.get(&c.to_ascii_lowercase()).cloned();
                let joined = match old {
                    Some(old) => {
                        let lines = old.shape == Shape::Lines || shape == Shape::Lines;
                        let newline = lines && !old.text.ends_with('\n');
                        Register {
                            text: old.text + if newline { "\n" } else { "" } + &register.text,
                            shape: if lines { Shape::Lines } else { old.shape },
                        }
                    }
                    None => register,
                };
                self.registers
                    .insert(c.to_ascii_lowercase(), joined.clone());
                self.registers.insert('"', joined);
                return;
            }
            Some(c) => {
                self.registers.insert(c, register.clone());
            }
            None if yanked => {
                self.registers.insert('0', register.clone());
            }
            None if shape == Shape::Lines || register.text.contains('\n') => {
                for n in ('1'..='8').rev() {
                    if let Some(old) = self.registers.get(&n).cloned() {
                        self.registers.insert((n as u8 + 1) as char, old);
                    }
                }
                self.registers.insert('1', register.clone());
            }
            None => {
                self.registers.insert('-', register.clone());
            }
        }
        self.registers.insert('"', register);
    }

    fn register(&self, name: Option<char>, clipboard: &Option<String>) -> Option<Register> {
        let name = name.unwrap_or('"').to_ascii_lowercase();
        let characters = |text: String| Register {
            text,
            shape: Shape::Characters,
        };
        match name {
            '+' | '*' => clipboard.clone().map(|text| Register {
                shape: if text.ends_with('\n') {
                    Shape::Lines
                } else {
                    Shape::Characters
                },
                text,
            }),
            '/' => self.search.as_ref().map(|s| characters(s.source.clone())),
            ':' => self.lines.last().cloned().map(characters),
            _ => self.registers.get(&name).cloned(),
        }
    }
}

/// The nth match after or before `at`, round the end of the text when needed.
fn find(
    pattern: &Pattern,
    text: &[char],
    at: usize,
    forward: bool,
    times: usize,
) -> Option<Range<usize>> {
    let all: Vec<_> = pattern.all(text, 0).map(|m| m.range).collect();
    if all.is_empty() {
        return None;
    }
    let len = all.len();
    let ix = if forward {
        let next = all.partition_point(|range| range.start <= at);
        (next + times - 1) % len
    } else {
        let before = all.partition_point(|range| range.start < at);
        (before + len * times - times) % len
    };
    Some(all[ix].clone())
}

/// Text being typed in Insert mode, for `.` and for a count.
struct Insertion {
    /// Where the typed text starts, and that text without Parinfer's corrections.
    start: usize,
    typed: Vec<char>,
    times: usize,
    /// It is on a line that `o` or `O` made.
    opened: bool,
    /// The other lines of a block, and the column there.
    block: Option<(Range<usize>, usize)>,
    /// What Replace mode typed over.
    replaced: Vec<Option<char>>,
    command: Command,
    extent: Option<Extent>,
}

impl Insertion {
    /// Takes in an edit. `typed` is false for one that Parinfer made.
    fn follow(&mut self, at: usize, removed: usize, new: &[char], typed: bool) {
        let end = self.start + self.typed.len();
        let inside = at >= self.start && (at < end || at == end && typed);
        if inside {
            let from = at - self.start;
            let to = (from + removed).min(self.typed.len());
            self.typed.splice(from..to, new.iter().copied());
        } else if at + removed <= self.start && at < self.start {
            self.start = self.start + new.len() - removed;
        } else if at < self.start {
            let taken = (at + removed - self.start).min(self.typed.len());
            self.typed.splice(..taken, new.iter().copied());
            self.start = at;
        } else if typed {
            self.start = at;
            self.typed = new.to_vec();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Goal {
    Column(usize),
    End,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Exclusive,
    Inclusive,
    Whole,
}

/// Vim's state for one editor.
pub struct Vim {
    pub mode: Mode,
    keys: Vec<Key>,
    /// Insert mode waits for a register's name, after Ctrl-R.
    names_register: bool,
    /// The other end of the selection from the cursor. Both are characters in it.
    anchor: usize,
    goal: Option<Goal>,
    marks: BTreeMap<char, usize>,
    insertion: Option<Insertion>,
    selected: Option<(Shape, usize, usize)>,
    /// A command that waits for its prompt.
    asked: Option<Command>,
    /// What a macro typed at it.
    line: String,
    /// Insert mode comes back after one command.
    once: bool,
    repeating: bool,
}

/// The text, what editors share, and the answer, while a command runs.
struct Run<'r, 'v> {
    view: &'r mut View<'v>,
    shared: &'r mut Shared,
    reply: Reply,
}

impl Run<'_, '_> {
    fn lines(&self) -> Lines<'_> {
        Lines::new(&self.view.text)
    }

    fn fail(&mut self) {
        self.reply.failed = true;
    }

    fn does(&mut self, effect: Effect) {
        self.reply.effects.push(effect);
    }

    fn says(&mut self, message: impl Into<String>) {
        self.does(Effect::Message(message.into()));
    }
}

impl Default for Vim {
    fn default() -> Self {
        Self {
            mode: Mode::Normal,
            keys: Vec::new(),
            names_register: false,
            anchor: 0,
            goal: None,
            marks: BTreeMap::new(),
            insertion: None,
            selected: None,
            asked: None,
            line: String::new(),
            once: false,
            repeating: false,
        }
    }
}

impl Vim {
    /// The keys of a command that is not complete.
    pub fn pending(&self) -> String {
        let name = |key: &Key| match key {
            Key::Char(c) => c.to_string(),
            Key::Ctrl(c) => format!("^{}", c.to_ascii_uppercase()),
            _ => String::new(),
        };
        self.keys.iter().map(name).collect()
    }

    /// Whether the command so far names the clipboard.
    pub fn wants_clipboard(&self) -> bool {
        let named =
            |pair: &[Key]| pair[0] == Key::Char('"') && matches!(pair[1], Key::Char('+' | '*'));
        self.names_register || self.keys.windows(2).any(named)
    }

    /// What the editor shows as selected, the part with the cursor first. True when the cursor
    /// is at its start.
    pub fn selections(&self, view: &View) -> Vec<(Range<usize>, bool)> {
        let cursor = view.cursor;
        let Mode::Visual(shape) = self.mode else {
            return vec![(cursor..cursor, false)];
        };
        let back = cursor < self.anchor;
        let lines = Lines::new(&view.text);
        let pieces = self.area(&lines, cursor, shape).pieces;
        if back {
            pieces.iter().cloned().map(|p| (p, true)).collect()
        } else {
            pieces.iter().rev().cloned().map(|p| (p, false)).collect()
        }
    }

    /// Takes in a selection that did not come from here, such as a click.
    pub fn selection_changed(&mut self, selected: Range<usize>, back: bool, view: &mut View) {
        self.keys.clear();
        self.goal = None;
        if self.mode.inserts() {
            return;
        }
        if selected.is_empty() {
            self.mode = Mode::Normal;
            view.cursor = Lines::new(&view.text).on_character(selected.start);
        } else {
            self.mode = Mode::Visual(Shape::Characters);
            let (first, last) = (selected.start, selected.end - 1);
            (self.anchor, view.cursor) = if back { (last, first) } else { (first, last) };
        }
    }

    /// Where the cursor goes when something else put it at `at`: Normal mode keeps it on a character.
    pub fn settle(&self, text: &[char], at: usize) -> usize {
        if self.mode == Mode::Normal {
            Lines::new(text).on_character(at)
        } else {
            at
        }
    }

    /// Whether a letter typed now goes into the text.
    pub fn types(&self) -> bool {
        self.mode == Mode::Insert && !self.names_register
    }

    /// Whether a prompt is open for a command.
    pub fn asks(&self) -> bool {
        self.asked.is_some()
    }

    /// Whether Escape has nothing to end, so it can close something else.
    pub fn is_at_rest(&self) -> bool {
        self.mode == Mode::Normal && self.keys.is_empty() && !self.once
    }

    /// Takes in an edit that did not come from here. `typed` is true for the user's typing.
    pub fn follow(&mut self, at: usize, removed: usize, new: &[char], typed: bool) {
        if let Some(insertion) = &mut self.insertion {
            insertion.follow(at, removed, new, typed);
        }
        self.move_places(at, removed, new.len());
    }

    fn move_places(&mut self, at: usize, removed: usize, new: usize) {
        let follow = |place: &mut usize| {
            if *place >= at + removed && *place > at {
                *place = *place - removed + new;
            } else if *place > at {
                *place = at;
            }
        };
        self.marks.values_mut().for_each(follow);
        if let Some((_, anchor, head)) = &mut self.selected {
            follow(anchor);
            follow(head);
        }
    }

    /// Replaces a part of the text.
    fn splice(&mut self, run: &mut Run, range: Range<usize>, new: &[char]) {
        self.move_places(range.start, range.len(), new.len());
        self.marks.insert('.', range.start);
        if let Some(insertion) = &mut self.insertion {
            insertion.follow(range.start, range.len(), new, true);
        }
        run.view.text.splice(range, new.iter().copied());
    }

    /// Makes the text `new`, changing only what differs.
    fn put(&mut self, run: &mut Run, new: Vec<char>) {
        let old = &run.view.text;
        let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let ends = old[start..].iter().rev().zip(new[start..].iter().rev());
        let end = ends.take_while(|(a, b)| a == b).count();
        let range = start..old.len() - end;
        if !range.is_empty() || new.len() != old.len() {
            let new = new[start..new.len() - end].to_vec();
            self.splice(run, range, &new);
        }
    }

    /// Takes a key. Returns None for one that is not Vim's, which the editor then has.
    pub fn key(&mut self, key: Key, view: &mut View, shared: &mut Shared) -> Option<Reply> {
        let mut run = Run {
            view,
            shared,
            reply: Reply::default(),
        };
        let taken = if self.mode.inserts() {
            self.insert_key(key, &mut run)
        } else {
            self.command_key(key, &mut run)
        };
        taken.then_some(run.reply)
    }

    fn command_key(&mut self, key: Key, run: &mut Run) -> bool {
        let visual = matches!(self.mode, Mode::Visual(_));
        // A letter that a command waits for can be an escape only as its end.
        if matches!(key, Key::Escape | Key::Ctrl('[' | 'c')) {
            self.keys.clear();
            if visual {
                self.leave_visual(run);
            }
            if self.once {
                self.back_to_insert(run);
            }
            return true;
        }
        let stops = self.keys.is_empty() && key == Key::Char('q');
        if stops && self.stop_recording(run) {
            return true;
        }
        self.keys.push(key);
        let command = match keys::parse(&self.keys, visual) {
            Parsed::More => return true,
            Parsed::Bad => {
                // A Ctrl key that is not Vim's is the app's.
                let ours = self.keys.len() > 1 || !matches!(key, Key::Ctrl(_));
                self.keys.clear();
                run.fail();
                return ours;
            }
            Parsed::Command(command) => command,
        };
        for key in std::mem::take(&mut self.keys) {
            run.shared.note(&write(key));
        }
        self.run(command, run);
        if self.once && !self.mode.inserts() && self.asked.is_none() && !self.is_visual() {
            self.back_to_insert(run);
        }
        true
    }

    fn is_visual(&self) -> bool {
        matches!(self.mode, Mode::Visual(_))
    }

    fn back_to_insert(&mut self, run: &mut Run) {
        self.once = false;
        let command = Command {
            register: None,
            count: None,
            operator: None,
            lines: false,
            to_end: false,
            target: Target::Action(Action::Insert(InsertAt::Cursor)),
        };
        let at = run.view.cursor;
        self.start_insert(at, command, None, run);
    }

    /// Ends a macro that records.
    fn stop_recording(&mut self, run: &mut Run) -> bool {
        let Some((name, text)) = run.shared.recording.take() else {
            return false;
        };
        let shape = Shape::Characters;
        run.shared.registers.insert(name, Register { text, shape });
        true
    }

    fn insert_key(&mut self, key: Key, run: &mut Run) -> bool {
        if std::mem::take(&mut self.names_register) {
            let Key::Char(name) = key else { return true };
            let Some(register) = run.shared.register(Some(name), &run.view.clipboard) else {
                run.fail();
                return true;
            };
            let new: Vec<char> = register.text.chars().collect();
            let at = run.view.cursor;
            self.splice(run, at..at, &new);
            run.view.cursor = at + new.len();
            return true;
        }
        let at = run.view.cursor;
        let line = run.lines().of(at);
        let start = run.lines().start(line);
        match key {
            Key::Escape | Key::Ctrl('[' | 'c') => self.finish_insert(run),
            Key::Ctrl('w') => {
                // At the start of a line it joins the line before.
                let from = if at == start {
                    at.saturating_sub(1)
                } else {
                    run.lines().word(at, 1, false, false, false).max(start)
                };
                self.splice(run, from..at, &[]);
                run.view.cursor = from;
            }
            Key::Ctrl('u') => {
                self.splice(run, start..at, &[]);
                run.view.cursor = start;
            }
            Key::Ctrl('r') => self.names_register = true,
            Key::Ctrl('t' | 'd') => {
                let before = run.view.text.len();
                self.indent_lines(line..line + 1, 1, key == Key::Ctrl('t'), run);
                run.view.cursor = (at + run.view.text.len()).saturating_sub(before).max(start);
            }
            Key::Ctrl('o') => {
                self.finish_insert(run);
                run.view.cursor = at;
                self.once = true;
            }
            _ if self.mode == Mode::Overwrite => return self.overwrite_key(key, run),
            _ => return false,
        }
        true
    }

    fn overwrite_key(&mut self, key: Key, run: &mut Run) -> bool {
        let at = run.view.cursor;
        let new = match key {
            Key::Char(c) => c,
            Key::Enter => '\n',
            Key::Tab => '\t',
            Key::Backspace => {
                let Some(insertion) = &mut self.insertion else {
                    return true;
                };
                if let Some(old) = insertion.replaced.pop() {
                    let old: Vec<char> = old.into_iter().collect();
                    self.splice(run, at - 1..at, &old);
                    // The old character is not typed.
                    if let Some(insertion) = &mut self.insertion {
                        let typed = insertion.replaced.len();
                        insertion.typed.truncate(typed);
                    }
                }
                run.view.cursor = at.saturating_sub(1);
                return true;
            }
            _ => return false,
        };
        let old = run.view.text.get(at).copied().filter(|c| *c != '\n');
        let old = old.filter(|_| new != '\n');
        self.splice(run, at..at + usize::from(old.is_some()), &[new]);
        if let Some(insertion) = &mut self.insertion {
            insertion.replaced.push(old);
        }
        run.view.cursor = at + 1;
        true
    }

    /// Takes a key of a macro. There it also types, in Insert mode and at a prompt.
    pub fn play_key(&mut self, key: Key, view: &mut View, shared: &mut Shared) -> Reply {
        if self.asked.is_some() {
            match key {
                Key::Enter => {
                    let line = std::mem::take(&mut self.line);
                    return self.answer(&line, view, shared);
                }
                Key::Escape => self.cancel_prompt(),
                Key::Char(c) => self.line.push(c),
                _ => {}
            }
            return Reply::default();
        }
        if let Some(mut reply) = self.key(key, view, shared) {
            reply.effects.retain(|effect| match effect {
                Effect::Prompt(_, start) => {
                    self.line = start.clone();
                    false
                }
                _ => true,
            });
            return reply;
        }
        let mut run = Run {
            view,
            shared,
            reply: Reply::default(),
        };
        match key {
            Key::Char(c) => self.type_text(&c.to_string(), &mut run),
            Key::Enter => self.type_text("\n", &mut run),
            Key::Tab => self.type_text("\t", &mut run),
            _ => {}
        }
        run.reply
    }

    fn type_text(&mut self, text: &str, run: &mut Run) {
        if self.mode == Mode::Overwrite {
            for c in text.chars() {
                self.overwrite_key(Key::Char(c), run);
            }
        } else {
            let new: Vec<char> = text.chars().collect();
            let at = run.view.cursor;
            self.splice(run, at..at, &new);
            run.view.cursor = at + new.len();
        }
    }

    fn start_insert(&mut self, at: usize, command: Command, extent: Option<Extent>, run: &mut Run) {
        self.mode = Mode::Insert;
        self.goal = None;
        run.view.cursor = at;
        self.insertion = Some(Insertion {
            start: at,
            typed: Vec::new(),
            times: 1,
            opened: false,
            block: None,
            replaced: Vec::new(),
            command,
            extent,
        });
    }

    fn finish_insert(&mut self, run: &mut Run) {
        let overwrote = self.mode == Mode::Overwrite;
        self.mode = Mode::Normal;
        self.goal = None;
        let Some(insertion) = self.insertion.take() else {
            run.view.cursor = run.lines().on_character(run.view.cursor);
            return;
        };
        let typed: String = insertion.typed.iter().collect();
        if !self.repeating {
            run.shared.note(&format!("{typed}\x1b"));
        }
        let end = insertion.start + insertion.typed.len();
        let mut at = run.view.cursor;
        if insertion.times > 1 && !insertion.typed.is_empty() {
            let mut more = Vec::new();
            for _ in 1..insertion.times {
                if insertion.opened {
                    let lines = run.lines();
                    let line = lines.of(insertion.start);
                    more.push('\n');
                    more.extend(&run.view.text[lines.start(line)..insertion.start]);
                }
                more.extend(&insertion.typed);
            }
            let rest = run.lines().end(run.lines().of(end)) - end;
            let over = if overwrote { rest.min(more.len()) } else { 0 };
            self.splice(run, end..end + over, &more);
            at = end + more.len();
        }
        if let Some((others, column)) = &insertion.block {
            if !insertion.typed.contains(&'\n') {
                for line in others.clone().rev() {
                    let (start, len) = (run.lines().start(line), run.lines().len(line));
                    let after = matches!(
                        insertion.command.target,
                        Target::Action(Action::Insert(InsertAt::SelectionEnd))
                    );
                    if *column > len && !after {
                        continue;
                    }
                    let to_end = *column == usize::MAX;
                    let column = if to_end { len } else { *column };
                    let mut new = vec![' '; column.saturating_sub(len)];
                    new.extend(&insertion.typed);
                    let place = start + column.min(len);
                    self.splice(run, place..place, &new);
                }
            }
            at = insertion.start + 1;
        }
        let lines = run.lines();
        let line = lines.of(at);
        // The indentation of a new line goes when nothing was typed there.
        if insertion.opened && insertion.typed.is_empty() && lines.is_blank(line) {
            let range = lines.start(line)..lines.end(line);
            at = range.start;
            self.splice(run, range, &[]);
        }
        self.marks.insert('^', at);
        self.marks.insert('[', insertion.start.min(at));
        self.marks.insert(']', at);
        let lines = run.lines();
        let start = lines.start(lines.of(at));
        run.view.cursor = if at > start { at - 1 } else { at };
        if !self.repeating {
            if !typed.is_empty() {
                let register = Register {
                    text: typed.clone(),
                    shape: Shape::Characters,
                };
                run.shared.registers.insert('.', register);
            }
            run.shared.change = Some(Change {
                command: insertion.command,
                extent: insertion.extent,
                typed,
            });
        }
    }

    fn run(&mut self, command: Command, run: &mut Run) {
        let vertical = matches!(
            command.target,
            Target::Motion(Motion::Up | Motion::Down | Motion::LineEnd)
                | Target::Motion(Motion::HalfPage(_) | Motion::Page(_))
        );
        let keeps = vertical && command.operator.is_none();
        let moves = matches!(command.target, Target::Motion(_) | Target::Object { .. });
        if moves && !keeps {
            self.goal = None;
        }
        self.run_target(command, run);
        if !moves {
            self.goal = None;
        }
    }

    fn run_target(&mut self, command: Command, run: &mut Run) {
        match (command.target, command.operator) {
            (Target::Action(action), _) => self.act(action, command, run),
            (Target::Prompt(prompt), _) => {
                self.asked = Some(command);
                run.does(Effect::Prompt(prompt, String::new()));
            }
            (Target::Motion(motion), None) => self.go(motion, command, run),
            (Target::Motion(motion), Some(operator)) => {
                self.operate_to(operator, motion, command, run)
            }
            (Target::Object { around, object }, None) => {
                self.select_object(around, object, command, run)
            }
            (Target::Object { around, object }, Some(operator)) => {
                let at = run.view.cursor;
                let from = at..at + 1;
                match self.object(around, object, from, command.times(), run) {
                    Some((range, lines)) => {
                        let area = if lines {
                            Area::lines(&run.lines(), range.start, range.end)
                        } else {
                            Area::characters(range)
                        };
                        self.operate(operator, area, command, None, run);
                    }
                    None => run.fail(),
                }
            }
            (Target::Lines, operator) => {
                let lines = run.lines();
                let first = lines.of(run.view.cursor);
                let last = first + command.times() - 1;
                let last = last.min(lines.last());
                let area = Area::lines(&lines, first, last);
                let operator = operator.unwrap_or(Operator::Yank);
                self.operate(operator, area, command, None, run);
            }
            (Target::Selection, Some(operator)) => {
                let Mode::Visual(shape) = self.mode else {
                    return;
                };
                let block = shape == Shape::Block && command.to_end;
                if block {
                    self.goal = Some(Goal::End);
                }
                let shape = if command.lines && !block {
                    Shape::Lines
                } else {
                    shape
                };
                let lines = run.lines();
                let extent = self.extent(&lines, run.view.cursor);
                let area = self.area(&lines, run.view.cursor, shape);
                self.leave_visual(run);
                self.operate(operator, area, command, Some(extent), run);
            }
            (Target::Selection, None) => run.fail(),
        }
    }

    fn go(&mut self, motion: Motion, command: Command, run: &mut Run) {
        let from = run.view.cursor;
        let Some((to, _)) = self.motion(motion, command.count, false, run) else {
            return run.fail();
        };
        if jumps(motion) {
            self.jump_from(from);
        }
        let visual = self.is_visual();
        let lines = run.lines();
        let stays = matches!(motion, Motion::Up | Motion::Down);
        // `v` goes one past the last character with `l`, and not with `$`.
        let past = visual && motion == Motion::Right;
        let to = if past { to } else { lines.on_character(to) };
        run.view.cursor = to;
        if stays && lines_same(run, from, to) {
            run.fail();
        }
    }

    fn jump_from(&mut self, at: usize) {
        self.marks.insert('\'', at);
        self.marks.insert('`', at);
    }

    /// Where a motion goes, and what an operator takes on the way.
    fn motion(
        &mut self,
        motion: Motion,
        count: Option<usize>,
        operating: bool,
        run: &mut Run,
    ) -> Option<(usize, Kind)> {
        use Kind::*;
        let at = run.view.cursor;
        let times = count.unwrap_or(1);
        let lines = Lines::new(&run.view.text);
        let line = lines.of(at);
        let (start, end) = (lines.start(line), lines.end(line));
        let column = |goal: &mut Option<Goal>| *goal.get_or_insert(Goal::Column(at - start));
        let on = |line: usize, goal| match goal {
            Goal::Column(column) => lines.on_character(lines.at(line, column)),
            Goal::End => lines.on_character(lines.end(line)),
        };
        let first = |line: usize| Some((lines.first_character(line), Whole));
        Some(match motion {
            Motion::Left => {
                if at == start && !operating {
                    return None;
                }
                (at.saturating_sub(times).max(start), Exclusive)
            }
            Motion::Right => {
                let last = if operating || self.is_visual() {
                    end
                } else {
                    lines.on_character(end)
                };
                if at >= last && !(operating && start < end) {
                    return None;
                }
                ((at + times).min(last), Exclusive)
            }
            Motion::Up | Motion::Down => {
                let down = motion == Motion::Down;
                let to = if down {
                    line + times
                } else {
                    line.saturating_sub(times)
                };
                if operating && (to > lines.last() || !down && line < times) {
                    return None;
                }
                let goal = column(&mut self.goal);
                (on(to.min(lines.last()), goal), Whole)
            }
            Motion::HalfPage(down) | Motion::Page(down) => {
                let half = matches!(motion, Motion::HalfPage(_));
                let rows = run.view.visible.len().max(2);
                let rows = match count {
                    Some(count) if half => count,
                    _ if half => rows / 2,
                    _ => rows.saturating_sub(2).max(1) * times,
                };
                let to = if down {
                    (line + rows).min(lines.last())
                } else {
                    line.saturating_sub(rows)
                };
                let goal = column(&mut self.goal);
                let to = on(to, goal);
                let rows = rows as isize;
                run.does(Effect::ScrollLines(if down { rows } else { -rows }));
                (to, Whole)
            }
            Motion::NextLine | Motion::PreviousLine | Motion::ThisLine => {
                let to = match motion {
                    Motion::NextLine => line + times,
                    Motion::ThisLine => line + times - 1,
                    _ => line.checked_sub(times)?,
                };
                if to > lines.last() {
                    return None;
                }
                return first(to);
            }
            Motion::LineStart => (start, Exclusive),
            Motion::FirstCharacter => (lines.first_character(line), Exclusive),
            Motion::LineEnd => {
                self.goal = Some(Goal::End);
                let to = (line + times - 1).min(lines.last());
                (lines.end(to), Exclusive)
            }
            Motion::Column => (lines.at(line, times - 1), Exclusive),
            Motion::Word { forward, end, big } => {
                let to = lines.word(at, times, forward, end, big);
                // On the last character `de` takes that one.
                if to == at && !(operating && forward) {
                    return None;
                }
                (to, if end { Inclusive } else { Exclusive })
            }
            Motion::Paragraph(forward) => (lines.paragraph(at, times, forward), Exclusive),
            Motion::Sentence(forward) => (lines.sentence(at, times, forward), Exclusive),
            Motion::Line { last } => {
                let to = match count {
                    Some(count) => count - 1,
                    None if last => lines.last(),
                    None => 0,
                };
                return first(to.min(lines.last()));
            }
            Motion::ScreenTop | Motion::ScreenMiddle | Motion::ScreenBottom => {
                let rows = &run.view.visible;
                let bottom = rows.end.min(lines.count()).max(rows.start + 1) - 1;
                let to = match motion {
                    Motion::ScreenTop => (rows.start + times - 1).min(bottom),
                    Motion::ScreenMiddle => (rows.start + bottom) / 2,
                    _ => bottom.saturating_sub(times - 1).max(rows.start),
                };
                return first(to);
            }
            Motion::Partner => {
                if let Some(percent) = count {
                    let to = (percent.min(100) * lines.count()).div_ceil(100);
                    return first(to.max(1) - 1);
                }
                let to = lines::partner(&lines, run.view.dialect, at)?;
                (to, Inclusive)
            }
            Motion::Find(find) => {
                run.shared.find = Some(find);
                let kind = if find.forward { Inclusive } else { Exclusive };
                (find_on_line(&lines, at, find, times, false)?, kind)
            }
            Motion::FindAgain { same } => {
                let mut find = run.shared.find?;
                find.forward ^= !same;
                let kind = if find.forward { Inclusive } else { Exclusive };
                (find_on_line(&lines, at, find, times, true)?, kind)
            }
            Motion::Mark { name, line } => {
                let first_jump = matches!(name, '\'' | '`').then_some(0);
                let to = self.marks.get(&name).copied().or(first_jump)?;
                let to = to.min(run.view.text.len());
                if line {
                    return first(lines.of(to));
                }
                (to, Exclusive)
            }
            Motion::Search { same } => {
                let search = run.shared.search.as_ref()?;
                let forward = search.forward == same;
                let found = find(&search.pattern, &run.view.text, at, forward, times)?;
                run.shared.highlight = true;
                (found.start, Exclusive)
            }
            Motion::Symbol { forward, whole } => {
                let (from, source) = symbol_at(&lines, at, whole)?;
                let pattern = Pattern::new(&source).ok()?;
                let found = find(&pattern, &run.view.text, from, forward, times)?;
                run.shared.searches.push(source.clone());
                run.shared.search = Some(Search {
                    source,
                    pattern,
                    forward,
                });
                run.shared.highlight = true;
                (found.start, Exclusive)
            }
            Motion::Unmatched { bracket, forward } => {
                let (open, close) = match bracket {
                    '(' | ')' => ('(', ')'),
                    '[' | ']' => ('[', ']'),
                    _ => ('{', '}'),
                };
                let to = lines.unmatched(at, open, close, forward, times)?;
                (to, Exclusive)
            }
            Motion::ListEdge(end) => {
                let nodes = tree::parse(run.view.dialect?, &run.view.text);
                let inside = inside_list(&nodes, &run.view.text, at);
                let path = tree::path_at(&nodes, inside);
                let list = path.into_iter().rfind(|n| n.kind == tree::NodeKind::List)?;
                let to = if end {
                    forms::body_end(list)
                } else {
                    forms::body_start(&run.view.text, list)
                };
                (to, Exclusive)
            }
        })
    }

    fn operate_to(&mut self, operator: Operator, motion: Motion, command: Command, run: &mut Run) {
        let at = run.view.cursor;
        let Some((to, kind)) = self.motion(motion, command.count, true, run) else {
            // `x` and `s` on an empty line have nothing to take, but `s` still inserts.
            if operator == Operator::Change && motion == Motion::Right {
                let area = Area::characters(at..at);
                return self.operate(operator, area, command, None, run);
            }
            return run.fail();
        };
        if jumps(motion) {
            self.jump_from(at);
        }
        let lines = run.lines();
        let (from, mut to) = (at.min(to), at.max(to));
        let area = match kind {
            Kind::Whole => Area::lines(&lines, lines.of(from), lines.of(to)),
            Kind::Inclusive => {
                // An empty line has no character to take.
                let end = lines.end(lines.of(to));
                Area::characters(from..(to + 1).min(end))
            }
            Kind::Exclusive => {
                if to > at || matches!(motion, Motion::Search { .. }) {
                    to = clip_to_line(&lines, from, to);
                    let word = matches!(motion, Motion::Word { .. });
                    if word && operator == Operator::Change {
                        let taken = &run.view.text[from..to];
                        let blanks = taken.iter().rev().take_while(|c| c.is_whitespace());
                        let blanks = blanks.count();
                        to -= if blanks < taken.len() { blanks } else { 0 };
                    }
                }
                Area::characters(from..to)
            }
        };
        self.operate(operator, area, command, None, run);
    }

    /// The text of an object, or its first and last line and true.
    fn object(
        &mut self,
        around: bool,
        object: Object,
        from: Range<usize>,
        times: usize,
        run: &mut Run,
    ) -> Option<(Range<usize>, bool)> {
        let lines = run.lines();
        let text = &run.view.text;
        let dialect = run.view.dialect;
        let nodes = || Some(tree::parse(dialect?, text));
        let range = match object {
            Object::Word { big } => lines.word_around(from.start, around, big, times)?,
            Object::Brackets(open, close) => {
                lines::brackets(&lines, dialect, from, (open, close), times, around)?
            }
            Object::Quotes(quote) => {
                let string = nodes().filter(|_| quote == '"').and_then(|nodes| {
                    let path = tree::path_at(&nodes, from.start);
                    let string = *path.last()?;
                    let here = string.kind == tree::NodeKind::String
                        && from.start < string.to
                        && string.to - string.start > 1;
                    here.then_some(string.start..string.to)
                });
                match string {
                    Some(all) if around => all,
                    Some(all) => all.start + 1..all.end - 1,
                    None => lines.quotes_around(from.start, quote, around)?,
                }
            }
            Object::Paragraph => {
                let first = lines.of(from.start);
                let (first, last) = lines.paragraph_around(first, times, around);
                return Some((first..last, true));
            }
            Object::Sentence => lines.sentence_around(from.start, around),
            Object::Form { top } => forms::form(text, &nodes()?, from, around, top)?,
            Object::Element => forms::element(text, &nodes()?, from, around)?,
            Object::Match { forward } => {
                let search = run.shared.search.as_ref()?;
                let all: Vec<_> = search.pattern.all(text, 0).map(|m| m.range).collect();
                let at = from.start;
                let next = all.iter().find(|m| m.end > at).or(all.first());
                let before = all.iter().rfind(|m| m.start <= at).or(all.last());
                if forward { next } else { before }?.clone()
            }
        };
        Some((range, false))
    }

    fn select_object(&mut self, around: bool, object: Object, command: Command, run: &mut Run) {
        let at = run.view.cursor;
        let from = if self.is_visual() {
            self.anchor.min(at)..self.anchor.max(at) + 1
        } else {
            at..at + 1
        };
        let Some((range, lines)) = self.object(around, object, from, command.times(), run) else {
            return run.fail();
        };
        if lines {
            self.mode = Mode::Visual(Shape::Lines);
            let all = run.lines();
            let first = if self.is_visual() && self.anchor < at {
                self.anchor.min(all.start(range.start))
            } else {
                all.start(range.start)
            };
            let last = all.start(range.end);
            self.anchor = first;
            run.view.cursor = last;
        } else if range.is_empty() {
            run.fail();
        } else {
            self.mode = Mode::Visual(Shape::Characters);
            self.anchor = range.start;
            run.view.cursor = range.end - 1;
        }
    }

    fn leave_visual(&mut self, run: &mut Run) {
        if let Mode::Visual(shape) = self.mode {
            let (anchor, head) = (self.anchor, run.view.cursor);
            self.selected = Some((shape, anchor, head));
            self.marks.insert('<', anchor.min(head));
            self.marks.insert('>', anchor.max(head));
            self.mode = Mode::Normal;
            run.view.cursor = run.lines().on_character(head);
        }
        self.goal = None;
    }

    fn act(&mut self, action: Action, command: Command, run: &mut Run) {
        let times = command.times();
        let at = run.view.cursor;
        match action {
            Action::Insert(place) => self.insert(place, command, run),
            Action::Open { below } => {
                let lines = run.lines();
                let line = lines.of(at);
                let place = if below || line == 0 {
                    if below { lines.end(line) } else { 0 }
                } else {
                    lines.end(line - 1)
                };
                let indent = self.new_line(place, below || line > 0, run);
                let start = if below || line > 0 { place + 1 } else { 0 };
                self.start_insert(start + indent, command, None, run);
                if let Some(insertion) = &mut self.insertion {
                    insertion.opened = true;
                    insertion.times = times;
                }
            }
            Action::Overwrite => {
                self.start_insert(at, command, None, run);
                self.mode = Mode::Overwrite;
                if let Some(insertion) = &mut self.insertion {
                    insertion.times = times;
                }
            }
            Action::Select(shape) => match self.mode {
                Mode::Visual(now) if now == shape => self.leave_visual(run),
                Mode::Visual(_) => self.mode = Mode::Visual(shape),
                _ => {
                    self.anchor = at;
                    self.mode = Mode::Visual(shape);
                    if times > 1 && shape == Shape::Lines {
                        let lines = run.lines();
                        let line = (lines.of(at) + times - 1).min(lines.last());
                        run.view.cursor = lines.start(line);
                    } else if times > 1 {
                        let lines = run.lines();
                        let to = lines.on_character(lines.at(lines.of(at), usize::MAX));
                        run.view.cursor = (at + times - 1).min(to);
                    }
                }
            },
            Action::SelectAgain => {
                let Some((shape, anchor, head)) = self.selected else {
                    return run.fail();
                };
                if self.is_visual() {
                    self.leave_visual(run);
                }
                let last = run.view.text.len();
                self.mode = Mode::Visual(shape);
                self.anchor = anchor.min(last);
                run.view.cursor = head.min(last);
            }
            Action::OtherEnd { same_line } => {
                let lines = run.lines();
                if same_line && self.mode == Mode::Visual(Shape::Block) {
                    let (a, h) = (self.anchor, at);
                    let head = lines.at(lines.of(h), lines.column(a));
                    self.anchor = lines.at(lines.of(a), lines.column(h));
                    run.view.cursor = head;
                } else {
                    run.view.cursor = self.anchor;
                    self.anchor = at;
                }
            }
            Action::Replace(c) => self.replace(c, command, run),
            Action::Paste { after, indent } => self.paste(after, indent, command, run),
            Action::Join { spaces } => self.join(spaces, command, run),
            Action::Undo => (0..times).for_each(|_| run.does(Effect::Undo)),
            Action::Redo => (0..times).for_each(|_| run.does(Effect::Redo)),
            Action::Repeat => self.repeat(command.count, run),
            Action::Record(name) => {
                run.shared.recording = Some((name.to_ascii_lowercase(), String::new()));
            }
            Action::Play(name) => self.play(name, times, run),
            Action::SetMark(name) => {
                self.marks.insert(name, at);
                if name == '\'' || name == '`' {
                    self.jump_from(at);
                }
            }
            Action::Add(more) => self.add(more, command, run),
            Action::ScrollLines(down) => {
                let by = times as isize;
                run.does(Effect::ScrollLines(if down { by } else { -by }));
                // The cursor stays on the screen.
                let rows = run.view.visible.clone();
                let lines = run.lines();
                let line = lines.of(at);
                let (top, bottom) = if down {
                    (rows.start + times, usize::MAX)
                } else {
                    (0, rows.end.saturating_sub(1 + times))
                };
                let to = line.max(top).min(bottom.max(top)).min(lines.last());
                if to != line {
                    run.view.cursor = lines.on_character(lines.at(to, lines.column(at)));
                }
            }
            Action::ScrollTo { place, first } => {
                let lines = run.lines();
                let line = command.count.map_or(lines.of(at), |n| n - 1);
                let line = line.min(lines.last());
                if first {
                    run.view.cursor = lines.first_character(line);
                } else if line != lines.of(at) {
                    run.view.cursor = lines.on_character(lines.at(line, lines.column(at)));
                }
                run.does(Effect::ScrollTo(place));
            }
            Action::Prompt(prompt) => {
                let start = match (prompt, self.is_visual(), command.count) {
                    (':', true, _) => "'<,'>".to_string(),
                    (':', false, Some(1)) => ".".into(),
                    (':', false, Some(count)) => format!(".,.+{}", count - 1),
                    _ => String::new(),
                };
                if prompt == ':' && self.is_visual() {
                    self.leave_visual(run);
                }
                self.asked = Some(command);
                run.does(Effect::Prompt(prompt, start));
            }
            Action::Paredit(paredit) => self.paredit(paredit, command, run),
            Action::InsertInList { end } => {
                let motion = Motion::ListEdge(end);
                match self.motion(motion, None, true, run) {
                    Some((to, _)) => self.start_insert(to, command, None, run),
                    None => run.fail(),
                }
            }
            Action::App(app) => run.does(Effect::App(app)),
        }
    }

    fn insert(&mut self, place: InsertAt, command: Command, run: &mut Run) {
        let at = run.view.cursor;
        if let Mode::Visual(shape) = self.mode {
            let lines = run.lines();
            let extent = self.extent(&lines, at);
            let area = self.area(&lines, at, shape);
            let start = place == InsertAt::SelectionStart;
            let (first, last) = (area.pieces[0].clone(), area.pieces.last().cloned());
            let last = last.unwrap_or(first.clone());
            let (first_line, last_line) = (lines.of(first.start), lines.of(last.end));
            let mut column = None;
            let mut padding = 0;
            let to = match shape {
                Shape::Block => {
                    let (_, right) = self.columns(&lines, at);
                    let to_end = self.goal == Some(Goal::End);
                    let left = lines.column(self.anchor).min(lines.column(at));
                    let wanted = if start {
                        left
                    } else if to_end {
                        usize::MAX
                    } else {
                        right
                    };
                    column = Some(wanted);
                    let len = lines.len(first_line);
                    if !start && !to_end {
                        padding = wanted.saturating_sub(len);
                    }
                    lines.at(first_line, wanted)
                }
                Shape::Lines if start => lines.start(first_line),
                Shape::Lines => lines.end(last_line),
                Shape::Characters if start => first.start,
                Shape::Characters => first.end,
            };
            self.leave_visual(run);
            if padding > 0 {
                self.splice(run, to..to, &vec![' '; padding]);
            }
            self.start_insert(to + padding, command, Some(extent), run);
            if let Some(insertion) = &mut self.insertion {
                insertion.block = column.map(|column| (first_line + 1..last_line + 1, column));
            }
            return;
        }
        let lines = run.lines();
        let line = lines.of(at);
        let to = match place {
            InsertAt::After => (at + 1).min(lines.end(line)),
            InsertAt::FirstCharacter => lines.first_character(line),
            InsertAt::LineStart => lines.start(line),
            InsertAt::LineEnd => lines.end(line),
            InsertAt::LastInsert => {
                let last = self.marks.get(&'^').copied().unwrap_or(at);
                last.min(run.view.text.len())
            }
            _ => at,
        };
        self.start_insert(to, command, None, run);
        if let Some(insertion) = &mut self.insertion {
            insertion.times = command.times();
        }
    }

    /// Breaks the line at `place`, and indents the new one. Returns how far.
    fn new_line(&mut self, place: usize, newline_first: bool, run: &mut Run) -> usize {
        let text = &run.view.text;
        let column = match run.view.dialect {
            Some(dialect) if newline_first => {
                indent::new_line_column(dialect, text, place, run.view.specs)
            }
            Some(_) => 0,
            None => {
                let lines = Lines::new(text);
                let line = lines.of(run.view.cursor);
                lines.first_character(line) - lines.start(line)
            }
        };
        let mut new = vec![' '; column];
        if newline_first {
            new.insert(0, '\n');
        } else {
            new.push('\n');
        }
        self.splice(run, place..place, &new);
        column
    }

    fn repeat(&mut self, count: Option<usize>, run: &mut Run) {
        let Some(mut change) = run.shared.change.clone() else {
            return run.fail();
        };
        if count.is_some() {
            change.command.count = count;
        }
        if let Some(extent) = change.extent {
            let at = run.view.cursor;
            let lines = run.lines();
            let last = (lines.of(at) + extent.lines - 1).min(lines.last());
            self.anchor = at;
            let column = match extent.shape {
                Shape::Block => lines.column(at).saturating_add(extent.columns - 1),
                Shape::Characters if extent.lines == 1 => {
                    lines.column(at).saturating_add(extent.columns - 1)
                }
                _ => extent.columns - 1,
            };
            let to = lines.at(last, column);
            run.view.cursor = to.min(lines.end(last).max(lines.start(last)));
            if extent.shape != Shape::Block {
                run.view.cursor = run.lines().on_character(to);
            }
            self.mode = Mode::Visual(extent.shape);
        }
        self.repeating = true;
        self.run(change.command, run);
        if self.mode.inserts() {
            self.type_text(&change.typed, run);
            self.finish_insert(run);
        }
        self.repeating = false;
        run.shared.change = Some(change);
    }

    fn play(&mut self, name: char, times: usize, run: &mut Run) {
        let name = if name == '@' {
            run.shared.played
        } else {
            Some(name)
        };
        let Some(name) = name else { return run.fail() };
        run.shared.played = Some(name);
        let keys = if name == ':' {
            let Some(line) = run.shared.lines.last().cloned() else {
                return run.fail();
            };
            read(&format!(":{line}\r"))
        } else {
            let Some(register) = run.shared.register(Some(name), &run.view.clipboard) else {
                return run.fail();
            };
            read(&register.text)
        };
        let all = std::iter::repeat_n(keys, times.min(10_000)).flatten();
        run.does(Effect::Play(vec![all.collect()]));
    }

    /// What was typed at a prompt.
    pub fn answer(&mut self, text: &str, view: &mut View, shared: &mut Shared) -> Reply {
        let mut run = Run {
            view,
            shared,
            reply: Reply::default(),
        };
        let Some(command) = self.asked.take() else {
            return run.reply;
        };
        run.shared.note(&format!("{text}\r"));
        let prompt = match command.target {
            Target::Prompt(c) | Target::Action(Action::Prompt(c)) => c,
            _ => return run.reply,
        };
        if prompt == ':' {
            if !text.trim().is_empty() {
                run.shared.remember_line(prompt, text);
                self.ex(text, &mut run);
            }
        } else if let Err(message) = self.search(prompt == '/', text, &mut run) {
            run.says(message);
            run.fail();
        } else {
            let command = Command {
                target: Target::Motion(Motion::Search { same: true }),
                ..command
            };
            self.run(command, &mut run);
            if run.reply.failed {
                run.says(format!("Pattern not found: {text}"));
            }
        }
        if self.once && !self.mode.inserts() {
            self.back_to_insert(&mut run);
        }
        run.reply
    }

    /// Ends a command that could not be done, with nothing typed of the next one.
    pub fn stop(&mut self) {
        self.mode = Mode::Normal;
        self.keys.clear();
        self.names_register = false;
        self.insertion = None;
        self.once = false;
        self.cancel_prompt();
    }

    pub fn cancel_prompt(&mut self) {
        self.line.clear();
        self.asked = None;
    }

    fn search(&mut self, forward: bool, source: &str, run: &mut Run) -> Result<(), String> {
        // What follows a second `/` is an offset, which this does not have.
        let end = if forward { '/' } else { '?' };
        let source = &pattern::until(source, end);
        let source = match (&source[..], &run.shared.search) {
            ("", Some(search)) => search.source.clone(),
            ("", None) => return Err("There is no previous search".into()),
            _ => source.to_string(),
        };
        let pattern = Pattern::new(&source)?;
        run.shared.remember_line('/', &source);
        run.shared.search = Some(Search {
            source,
            pattern,
            forward,
        });
        run.shared.highlight = true;
        Ok(())
    }

    fn paredit(&mut self, paredit: Paredit, command: Command, run: &mut Run) {
        let Some(dialect) = run.view.dialect else {
            return run.fail();
        };
        let at = run.view.cursor;
        let nodes = tree::parse(dialect, &run.view.text);
        let inside = inside_list(&nodes, &run.view.text, at);
        let edit = match paredit {
            Paredit::SlurpForward => structural::Command::SlurpForward,
            Paredit::SlurpBackward => structural::Command::SlurpBackward,
            Paredit::BarfForward => structural::Command::BarfForward,
            Paredit::BarfBackward => structural::Command::BarfBackward,
            Paredit::Splice => structural::Command::Splice,
        };
        let outcome = structural::run(dialect, &run.view.text, inside, edit, run.view.specs);
        let Some(Outcome::Edit(text, cursor)) = outcome else {
            return run.fail();
        };
        self.put(run, text);
        // A cursor on a paren stays there.
        let to = if inside == at { cursor } else { at };
        run.view.cursor = run.lines().on_character(to);
        run.reply.by_command = true;
        self.remember(command, None, run);
    }

    fn remember(&mut self, command: Command, extent: Option<Extent>, run: &mut Run) {
        if !self.repeating {
            run.shared.change = Some(Change {
                command,
                extent,
                typed: String::new(),
            });
        }
    }
}

/// Vim's cursor on a list's paren or prefix means that list, so this is a place just inside.
fn inside_list(nodes: &[Rc<tree::Node>], text: &[char], at: usize) -> usize {
    let path = tree::path_at(nodes, at);
    let list = path.into_iter().rfind(|n| n.kind == tree::NodeKind::List);
    let level = list.map_or(nodes, |list| &list.children);
    let here = tree::forms(level)
        .into_iter()
        .find(|n| n.from <= at && at <= n.to);
    match here {
        Some(n) if n.kind == tree::NodeKind::List => at.max(forms::body_start(text, n)).min(n.to),
        _ => at,
    }
}

fn lines_same(run: &Run, a: usize, b: usize) -> bool {
    let lines = run.lines();
    lines.of(a) == lines.of(b)
}

fn jumps(motion: Motion) -> bool {
    matches!(
        motion,
        Motion::Line { .. }
            | Motion::Partner
            | Motion::Paragraph(_)
            | Motion::Search { .. }
            | Motion::Symbol { .. }
            | Motion::Mark { .. }
            | Motion::ScreenTop
            | Motion::ScreenMiddle
            | Motion::ScreenBottom
            | Motion::Unmatched { .. }
    )
}

/// `again` is for `;`, which does not stay before a letter that `t` is at.
fn find_on_line(lines: &Lines, at: usize, find: Find, times: usize, again: bool) -> Option<usize> {
    let line = lines.of(at);
    let skip = usize::from(again && find.till);
    let hit = |i: &usize| lines.text[*i] == find.target;
    if find.forward {
        let found = (at + 1 + skip..lines.end(line))
            .filter(hit)
            .nth(times - 1)?;
        Some(found - usize::from(find.till))
    } else {
        let end = at.saturating_sub(skip).max(lines.start(line));
        let found = (lines.start(line)..end).rev().filter(hit).nth(times - 1)?;
        Some(found + usize::from(find.till))
    }
}

/// `dw` on the last word of a line leaves the line's end.
fn clip_to_line(lines: &Lines, from: usize, to: usize) -> usize {
    let mut line = lines.of(to);
    let first = lines.of(from);
    let before = &lines.text[lines.start(line)..to];
    if line == first || !before.iter().all(|c| c.is_whitespace()) {
        return to;
    }
    line -= 1;
    while line > first && !lines.is_empty(line) && lines.is_blank(line) {
        line -= 1;
    }
    let start = lines.start(line).max(from);
    if start == lines.end(line) {
        // An empty line is a word, so it goes with its newline.
        lines.start(line + 1)
    } else {
        lines.end(line)
    }
}

/// What `*` looks for: the symbol at the cursor or after it on the line, and where it starts.
fn symbol_at(lines: &Lines, at: usize, whole: bool) -> Option<(usize, String)> {
    let line = lines.of(at);
    let (start, end) = (lines.start(line), lines.end(line));
    let other = |c: char| !pattern::symbol(c) && !c.is_whitespace();
    let is_symbol = (at..end).find(|&i| pattern::symbol(lines.text[i]));
    let (at, test): (usize, &dyn Fn(char) -> bool) = match is_symbol {
        Some(at) => (at, &pattern::symbol),
        None => ((at..end).find(|&i| other(lines.text[i]))?, &other),
    };
    let from = (start..at).rev().take_while(|&i| test(lines.text[i]));
    let from = from.last().unwrap_or(at);
    let to = (at..end).take_while(|&i| test(lines.text[i])).last()? + 1;
    let text = pattern::escape(&lines.text[from..to].iter().collect::<String>());
    let source = if whole && is_symbol.is_some() {
        format!("\\c\\_<{text}\\_>")
    } else {
        format!("\\c{text}")
    };
    Some((from, source))
}

fn write(key: Key) -> String {
    match key {
        Key::Char(c) => c.to_string(),
        Key::Ctrl(c) => char::from(c as u8 & 0x1f).to_string(),
        Key::Escape => "\x1b".into(),
        Key::Enter => "\r".into(),
        Key::Tab => "\t".into(),
        Key::Backspace | Key::Left => "h".into(),
        Key::Delete => "x".into(),
        Key::Right => "l".into(),
        Key::Up => "k".into(),
        Key::Down => "j".into(),
        Key::Home => "0".into(),
        Key::End => "$".into(),
        Key::PageUp => "\x02".into(),
        Key::PageDown => "\x06".into(),
    }
}

fn read(text: &str) -> Vec<Key> {
    let key = |c: char| match c {
        '\x1b' => Key::Escape,
        '\n' | '\r' => Key::Enter,
        '\t' => Key::Tab,
        c if (c as u32) < 0x20 => Key::Ctrl(char::from(c as u8 | 0x60)),
        c => Key::Char(c),
    };
    text.chars().map(key).collect()
}

#[cfg(test)]
mod tests;
