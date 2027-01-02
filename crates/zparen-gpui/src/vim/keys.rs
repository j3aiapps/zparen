//! From keys to commands: `"a2d3w` is a register, a count, an operator, a count and a motion.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Escape,
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Find {
    pub target: char,
    pub forward: bool,
    pub till: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    /// `+`, `-` and `_`: to the first character of a line.
    NextLine,
    PreviousLine,
    ThisLine,
    LineStart,
    FirstCharacter,
    LineEnd,
    Column,
    Word {
        forward: bool,
        end: bool,
        big: bool,
    },
    Paragraph(bool),
    Sentence(bool),
    /// `gg` or `G`, to the line that the count names.
    Line {
        last: bool,
    },
    ScreenTop,
    ScreenMiddle,
    ScreenBottom,
    HalfPage(bool),
    Page(bool),
    Partner,
    Find(Find),
    FindAgain {
        same: bool,
    },
    Mark {
        name: char,
        line: bool,
    },
    Search {
        same: bool,
    },
    Symbol {
        forward: bool,
        whole: bool,
    },
    Unmatched {
        bracket: char,
        forward: bool,
    },
    /// `d)` and `d(`: to the edge of the enclosing list.
    ListEdge(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Object {
    Word {
        big: bool,
    },
    Brackets(char, char),
    Quotes(char),
    Paragraph,
    Sentence,
    Form {
        top: bool,
    },
    Element,
    /// `gn`: the next match.
    Match {
        forward: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Case {
    Swap,
    Lower,
    Upper,
    Rot13,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operator {
    Delete,
    Yank,
    Change,
    Indent { right: bool },
    Reindent,
    Case(Case),
    Comment,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Characters,
    Lines,
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InsertAt {
    Cursor,
    After,
    FirstCharacter,
    LineStart,
    LineEnd,
    LastInsert,
    SelectionStart,
    SelectionEnd,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paredit {
    SlurpForward,
    SlurpBackward,
    BarfForward,
    BarfBackward,
    Splice,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Top,
    Middle,
    Bottom,
}

/// What the rest of the app does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum App {
    Evaluate,
    CompileForm,
    CompileFile,
    ExpandMacro,
    ExpandAllMacros,
    /// What changed since the last commit.
    Changes,
    /// The documentation of the name at the cursor.
    /// The documentation in a box.
    Documentation,
    /// The documentation panel.
    Manual,
    Inspect,
    Definition,
    References,
    Rename,
    Breakpoint,
    Trace,
    Profile,
    Disassemble,
    Forward,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Insert(InsertAt),
    Open {
        below: bool,
    },
    Overwrite,
    Select(Shape),
    SelectAgain,
    OtherEnd {
        same_line: bool,
    },
    Replace(char),
    Paste {
        after: bool,
        indent: bool,
    },
    Join {
        spaces: bool,
    },
    Undo,
    Redo,
    Repeat,
    Record(char),
    Play(char),
    SetMark(char),
    Add(bool),
    ScrollLines(bool),
    ScrollTo {
        place: Place,
        first: bool,
    },
    Prompt(char),
    Paredit(Paredit),
    /// `<I` and `>I`: insert at an edge of the enclosing list.
    InsertInList {
        end: bool,
    },
    App(App),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Motion(Motion),
    Object {
        around: bool,
        object: Object,
    },
    /// The operator twice, as in `dd`.
    Lines,
    Selection,
    /// `gv`-like commands and everything without an operator.
    Action(Action),
    /// `d/`: the operator goes to what the prompt finds.
    Prompt(char),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Command {
    pub register: Option<char>,
    pub count: Option<usize>,
    pub operator: Option<Operator>,
    /// `D` in Visual mode takes whole lines.
    pub lines: bool,
    /// `D` on a block takes the lines from the block's left side.
    pub to_end: bool,
    pub target: Target,
}

impl Command {
    pub fn times(&self) -> usize {
        self.count.unwrap_or(1)
    }
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    /// The keys so far can go on.
    More,
    /// No command starts so.
    Bad,
    Command(Command),
}

struct Reader<'a> {
    keys: &'a [Key],
    at: usize,
}

/// `Err(true)` when more keys can follow, `Err(false)` when none can.
type Read<T> = Result<T, bool>;

const MORE: bool = true;
const BAD: bool = false;

pub fn parse(keys: &[Key], visual: bool) -> Parsed {
    let mut reader = Reader { keys, at: 0 };
    match reader.command(visual) {
        Ok(command) => Parsed::Command(command),
        Err(MORE) => Parsed::More,
        Err(BAD) => Parsed::Bad,
    }
}

impl Reader<'_> {
    fn key(&mut self) -> Read<Key> {
        let key = self.keys.get(self.at).copied().ok_or(MORE)?;
        self.at += 1;
        Ok(key)
    }

    fn char(&mut self) -> Read<char> {
        match self.key()? {
            Key::Char(c) => Ok(c),
            Key::Enter => Ok('\n'),
            Key::Tab => Ok('\t'),
            _ => Err(BAD),
        }
    }

    fn count(&mut self) -> Option<usize> {
        let mut count = None;
        while let Some(Key::Char(c)) = self.keys.get(self.at) {
            let Some(digit) = c.to_digit(10).filter(|d| *d > 0 || count.is_some()) else {
                break;
            };
            let next = count.unwrap_or(0usize).saturating_mul(10) + digit as usize;
            count = Some(next.min(100_000));
            self.at += 1;
        }
        count
    }

    fn command(&mut self, visual: bool) -> Read<Command> {
        let (mut register, mut count) = (None, self.count());
        while self.keys.get(self.at) == Some(&Key::Char('"')) {
            self.at += 1;
            register = Some(self.char()?);
            count = self.count().or(count);
        }
        let key = self.key()?;
        let mut command = Command {
            register,
            count,
            operator: None,
            lines: false,
            to_end: false,
            target: Target::Selection,
        };
        if visual {
            if self.visual(key, &mut command)? {
                return Ok(command);
            }
        } else if self.normal(key, &mut command)? {
            return Ok(command);
        }
        if let Some(operator) = self.operator(key)? {
            command.operator = Some(operator);
            if visual {
                return Ok(command);
            }
            let more = self.count();
            if more.is_some() {
                command.count = Some(command.times() * more.unwrap_or(1));
            }
            let start = self.at;
            let next = self.key()?;
            command.target = match (operator, next) {
                (Operator::Delete, Key::Char('s')) => {
                    if self.char()? != 'f' {
                        return Err(BAD);
                    }
                    command.operator = None;
                    Target::Action(Action::Paredit(Paredit::Splice))
                }
                (Operator::Indent { right }, Key::Char(c @ ('(' | ')'))) => {
                    command.operator = None;
                    Target::Action(Action::Paredit(match (right, c) {
                        (true, ')') => Paredit::SlurpForward,
                        (true, _) => Paredit::BarfBackward,
                        (false, ')') => Paredit::BarfForward,
                        (false, _) => Paredit::SlurpBackward,
                    }))
                }
                (Operator::Indent { right }, Key::Char('I')) => {
                    command.operator = None;
                    Target::Action(Action::InsertInList { end: right })
                }
                (_, Key::Char(')')) => Target::Motion(Motion::ListEdge(true)),
                (_, Key::Char('(')) => Target::Motion(Motion::ListEdge(false)),
                (Operator::Case(Case::Rot13), Key::Char('?')) => Target::Lines,
                (_, Key::Char(c @ ('/' | '?'))) => Target::Prompt(c),
                (_, Key::Char(c @ ('a' | 'i'))) => self.object(c == 'a')?,
                (_, Key::Char('g'))
                    if matches!(self.keys.get(self.at), Some(Key::Char('n' | 'N'))) =>
                {
                    let forward = self.char()? == 'n';
                    let object = Object::Match { forward };
                    let around = false;
                    Target::Object { around, object }
                }
                _ => {
                    self.at = start;
                    if self.doubled(operator)? {
                        Target::Lines
                    } else {
                        self.at = start + 1;
                        self.motion(next)?
                    }
                }
            };
            return Ok(command);
        }
        command.target = self.motion(key)?;
        Ok(command)
    }

    /// Whether the operator's key comes again, as `dd`, `gcc` and `gUU`.
    fn doubled(&mut self, operator: Operator) -> Read<bool> {
        let last = match operator {
            Operator::Delete => 'd',
            Operator::Yank => 'y',
            Operator::Change => 'c',
            Operator::Indent { right: true } => '>',
            Operator::Indent { right: false } => '<',
            Operator::Reindent => '=',
            Operator::Comment => 'c',
            Operator::Case(Case::Swap) => '~',
            Operator::Case(Case::Lower) => 'u',
            Operator::Case(Case::Upper) => 'U',
            Operator::Case(Case::Rot13) => '?',
        };
        let two = matches!(operator, Operator::Comment | Operator::Case(_));
        match self.key()? {
            Key::Char(c) if c == last => Ok(true),
            Key::Char('g') if two => {
                let start = self.at;
                let same = self.char()? == last;
                self.at = start;
                Ok(same)
            }
            _ => Ok(false),
        }
    }

    fn operator(&mut self, key: Key) -> Read<Option<Operator>> {
        let start = self.at;
        Ok(Some(match key {
            Key::Char('d') => Operator::Delete,
            Key::Char('y') => Operator::Yank,
            Key::Char('c') => Operator::Change,
            Key::Char('=') => Operator::Reindent,
            Key::Char('>') => Operator::Indent { right: true },
            Key::Char('<') => Operator::Indent { right: false },
            Key::Char('g') => match self.key()? {
                Key::Char('~') => Operator::Case(Case::Swap),
                Key::Char('u') => Operator::Case(Case::Lower),
                Key::Char('U') => Operator::Case(Case::Upper),
                Key::Char('?') => Operator::Case(Case::Rot13),
                Key::Char('c') => Operator::Comment,
                _ => {
                    self.at = start;
                    return Ok(None);
                }
            },
            _ => return Ok(None),
        }))
    }

    fn object(&mut self, around: bool) -> Read<Target> {
        let object = match self.char()? {
            'w' => Object::Word { big: false },
            'W' => Object::Word { big: true },
            '(' | ')' | 'b' => Object::Brackets('(', ')'),
            '[' | ']' => Object::Brackets('[', ']'),
            '{' | '}' | 'B' => Object::Brackets('{', '}'),
            '<' | '>' => Object::Brackets('<', '>'),
            c @ ('"' | '\'' | '`') => Object::Quotes(c),
            'p' => Object::Paragraph,
            's' => Object::Sentence,
            'f' => Object::Form { top: false },
            'F' => Object::Form { top: true },
            'e' => Object::Element,
            _ => return Err(BAD),
        };
        Ok(Target::Object { around, object })
    }

    /// Commands that only Normal mode has. False when the key is not one.
    fn normal(&mut self, key: Key, command: &mut Command) -> Read<bool> {
        use Action::*;
        let operator = |command: &mut Command, operator, motion| {
            command.operator = Some(operator);
            command.target = Target::Motion(motion);
        };
        match key {
            Key::Char('x') | Key::Delete => {
                operator(command, Operator::Delete, Motion::Right);
                return Ok(true);
            }
            Key::Char('X') => {
                operator(command, Operator::Delete, Motion::Left);
                return Ok(true);
            }
            Key::Char('s') => {
                operator(command, Operator::Change, Motion::Right);
                return Ok(true);
            }
            Key::Char('D') => {
                operator(command, Operator::Delete, Motion::LineEnd);
                return Ok(true);
            }
            Key::Char('C') => {
                operator(command, Operator::Change, Motion::LineEnd);
                return Ok(true);
            }
            Key::Char('~') => {
                operator(command, Operator::Case(Case::Swap), Motion::Right);
                return Ok(true);
            }
            Key::Char('Y' | 'S') => {
                let change = key == Key::Char('S');
                command.operator = Some(if change {
                    Operator::Change
                } else {
                    Operator::Yank
                });
                command.target = Target::Lines;
                return Ok(true);
            }
            _ => {}
        }
        let action = match key {
            Key::Char('i') => Insert(InsertAt::Cursor),
            Key::Char('a') => Insert(InsertAt::After),
            Key::Char('I') => Insert(InsertAt::FirstCharacter),
            Key::Char('A') => Insert(InsertAt::LineEnd),
            Key::Char('o') => Open { below: true },
            Key::Char('O') => Open { below: false },
            Key::Char('R') => Overwrite,
            Key::Char('u') => Undo,
            Key::Char('.') => Repeat,
            Key::Char('g') => match self.keys.get(self.at).ok_or(MORE)? {
                Key::Char('i') => Insert(InsertAt::LastInsert),
                Key::Char('I') => Insert(InsertAt::LineStart),
                _ => return self.shared(key, command),
            },
            _ => return self.shared(key, command),
        };
        command.target = Target::Action(action);
        Ok(true)
    }

    fn visual(&mut self, key: Key, command: &mut Command) -> Read<bool> {
        use Action::*;
        let lines = matches!(key, Key::Char('D' | 'X' | 'Y' | 'C' | 'S' | 'R'));
        command.to_end = matches!(key, Key::Char('D' | 'C'));
        let operator = match key {
            Key::Char('x' | 'X' | 'D') | Key::Delete | Key::Backspace => Operator::Delete,
            Key::Char('s' | 'S' | 'C' | 'R') => Operator::Change,
            Key::Char('Y') => Operator::Yank,
            Key::Char('~') => Operator::Case(Case::Swap),
            Key::Char('u') => Operator::Case(Case::Lower),
            Key::Char('U') => Operator::Case(Case::Upper),
            Key::Char('o') => {
                command.target = Target::Action(OtherEnd { same_line: false });
                return Ok(true);
            }
            Key::Char('O') => {
                command.target = Target::Action(OtherEnd { same_line: true });
                return Ok(true);
            }
            Key::Char('I') => {
                command.target = Target::Action(Insert(InsertAt::SelectionStart));
                return Ok(true);
            }
            Key::Char('A') => {
                command.target = Target::Action(Insert(InsertAt::SelectionEnd));
                return Ok(true);
            }
            Key::Char(c @ ('a' | 'i')) => {
                command.target = self.object(c == 'a')?;
                return Ok(true);
            }
            _ => return self.shared(key, command),
        };
        command.operator = Some(operator);
        command.lines = lines;
        Ok(true)
    }

    /// Commands that both modes have.
    fn shared(&mut self, key: Key, command: &mut Command) -> Read<bool> {
        use Action::*;
        let start = self.at;
        let action = match key {
            Key::Char('v') => Select(Shape::Characters),
            Key::Char('V') => Select(Shape::Lines),
            Key::Ctrl('v' | 'q') => Select(Shape::Block),
            Key::Char('r') => Replace(self.char()?),
            Key::Char('p') => Paste {
                after: true,
                indent: false,
            },
            Key::Char('P') => Paste {
                after: false,
                indent: false,
            },
            Key::Char('J') => Join { spaces: true },
            Key::Char('q') => Record(self.char()?),
            Key::Char('@') => Play(self.char()?),
            Key::Char('m') => SetMark(self.char()?),
            Key::Char(c @ ('/' | '?' | ':')) => Prompt(c),
            Key::Ctrl('r') => Redo,
            Key::Ctrl('a') => Add(true),
            Key::Ctrl('x') => Add(false),
            Key::Ctrl('e') => ScrollLines(true),
            Key::Ctrl('y') => ScrollLines(false),
            Key::Ctrl('i') | Key::Tab => App(self::App::Forward),
            Key::Ctrl('o') => App(self::App::Back),
            Key::Char('z') => {
                let (place, first) = match self.key()? {
                    Key::Char('z') => (Place::Middle, false),
                    Key::Char('.') => (Place::Middle, true),
                    Key::Char('t') => (Place::Top, false),
                    Key::Enter => (Place::Top, true),
                    Key::Char('b') => (Place::Bottom, false),
                    Key::Char('-') => (Place::Bottom, true),
                    _ => return Err(BAD),
                };
                ScrollTo { place, first }
            }
            Key::Char(c @ ('[' | ']')) if self.keys.get(self.at) == Some(&Key::Char('p')) => {
                self.at += 1;
                Paste {
                    after: c == ']',
                    indent: true,
                }
            }
            Key::Char('K') => App(self::App::Documentation),
            Key::Char(',') => App(match self.char()? {
                'e' => self::App::Evaluate,
                'c' => self::App::CompileForm,
                'l' => self::App::CompileFile,
                'm' => self::App::ExpandMacro,
                'M' => self::App::ExpandAllMacros,
                'h' => self::App::Manual,
                'i' => self::App::Inspect,
                'g' => self::App::Changes,
                'b' => self::App::Breakpoint,
                'r' => self::App::Rename,
                't' => self::App::Trace,
                'p' => self::App::Profile,
                'd' => self::App::Disassemble,
                _ => return Err(BAD),
            }),
            Key::Char('g') => match self.key()? {
                Key::Char('v') => SelectAgain,
                Key::Char('J') => Join { spaces: false },
                Key::Char('d') => App(self::App::Definition),
                Key::Char('r') => App(self::App::References),
                Key::Char(c @ ('n' | 'N')) => {
                    let object = Object::Match { forward: c == 'n' };
                    let around = false;
                    command.target = Target::Object { around, object };
                    return Ok(true);
                }
                _ => {
                    self.at = start;
                    return Ok(false);
                }
            },
            _ => return Ok(false),
        };
        command.target = Target::Action(action);
        Ok(true)
    }

    fn motion(&mut self, key: Key) -> Read<Target> {
        use Motion::*;
        let word = |forward, end, big| Word { forward, end, big };
        Ok(Target::Motion(match key {
            Key::Char('h') | Key::Left | Key::Backspace | Key::Ctrl('h') => Left,
            Key::Char('l' | ' ') | Key::Right => Right,
            Key::Char('j') | Key::Down | Key::Ctrl('n' | 'j') => Down,
            Key::Char('k') | Key::Up | Key::Ctrl('p') => Up,
            Key::Char('+') | Key::Enter => NextLine,
            Key::Char('-') => PreviousLine,
            Key::Char('_') => ThisLine,
            Key::Char('0') | Key::Home => LineStart,
            Key::Char('^') => FirstCharacter,
            Key::Char('$') | Key::End => LineEnd,
            Key::Char('|') => Column,
            Key::Char('w') => word(true, false, false),
            Key::Char('W') => word(true, false, true),
            Key::Char('e') => word(true, true, false),
            Key::Char('E') => word(true, true, true),
            Key::Char('b') => word(false, false, false),
            Key::Char('B') => word(false, false, true),
            Key::Char('{') => Paragraph(false),
            Key::Char('}') => Paragraph(true),
            Key::Char('(') => Sentence(false),
            Key::Char(')') => Sentence(true),
            Key::Char('G') => Line { last: true },
            Key::Char('H') => ScreenTop,
            Key::Char('M') => ScreenMiddle,
            Key::Char('L') => ScreenBottom,
            Key::Ctrl('d') => HalfPage(true),
            Key::Ctrl('u') => HalfPage(false),
            Key::Ctrl('f') | Key::PageDown => Page(true),
            Key::Ctrl('b') | Key::PageUp => Page(false),
            Key::Char('%') => Partner,
            Key::Char(c @ ('f' | 'F' | 't' | 'T')) => Find(self::Find {
                target: self.char()?,
                forward: c.is_lowercase(),
                till: c.eq_ignore_ascii_case(&'t'),
            }),
            Key::Char(';') => FindAgain { same: true },
            Key::Char(',') => FindAgain { same: false },
            Key::Char(c @ ('\'' | '`')) => Mark {
                name: self.char()?,
                line: c == '\'',
            },
            Key::Char('n') => Search { same: true },
            Key::Char('N') => Search { same: false },
            Key::Char(c @ ('*' | '#')) => Symbol {
                forward: c == '*',
                whole: true,
            },
            Key::Char(c @ ('[' | ']')) => {
                let bracket = self.char()?;
                if !"(){}[]".contains(bracket) {
                    return Err(BAD);
                }
                Unmatched {
                    bracket,
                    forward: c == ']',
                }
            }
            Key::Char('g') => match self.key()? {
                Key::Char('g') => Line { last: false },
                Key::Char('e') => word(false, true, false),
                Key::Char('E') => word(false, true, true),
                Key::Char('j') | Key::Down => Down,
                Key::Char('k') | Key::Up => Up,
                Key::Char('0') => LineStart,
                Key::Char('^') => FirstCharacter,
                Key::Char('$') => LineEnd,
                Key::Char(c @ ('*' | '#')) => Symbol {
                    forward: c == '*',
                    whole: false,
                },
                _ => return Err(BAD),
            },
            _ => return Err(BAD),
        }))
    }
}

/// Reads keys as Vim's documentation writes them: `ciwnew<Esc>`, `<C-d>`.
#[cfg(test)]
pub fn read(text: &str) -> Vec<Key> {
    let mut keys = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some((name, after)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
            let key = match name.to_lowercase().as_str() {
                "esc" => Some(Key::Escape),
                "cr" => Some(Key::Enter),
                "bs" => Some(Key::Backspace),
                "del" => Some(Key::Delete),
                "tab" => Some(Key::Tab),
                "space" => Some(Key::Char(' ')),
                "left" => Some(Key::Left),
                "right" => Some(Key::Right),
                "up" => Some(Key::Up),
                "down" => Some(Key::Down),
                "home" => Some(Key::Home),
                "end" => Some(Key::End),
                "lt" => Some(Key::Char('<')),
                name => match name
                    .strip_prefix("c-")
                    .map(|n| n.chars().collect::<Vec<_>>())
                {
                    Some(c) if c.len() == 1 => Some(Key::Ctrl(c[0])),
                    _ => None,
                },
            };
            if let Some(key) = key {
                keys.push(key);
                rest = after;
                continue;
            }
        }
        keys.push(Key::Char(c));
        rest = &rest[c.len_utf8()..];
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(keys: &str) -> Command {
        match parse(&read(keys), false) {
            Parsed::Command(command) => command,
            other => panic!("{keys}: {other:?}"),
        }
    }

    #[test]
    fn reads_counts_registers_and_operators() {
        let word = Target::Motion(Motion::Word {
            forward: true,
            end: false,
            big: false,
        });
        let read = command("\"a2d3w");
        assert_eq!(read.register, Some('a'));
        assert_eq!(read.count, Some(6));
        assert_eq!(read.operator, Some(Operator::Delete));
        assert_eq!(read.target, word);
        assert_eq!(command("10w").count, Some(10));
        assert_eq!(command("0").target, Target::Motion(Motion::LineStart));
        for lines in [
            "dd", "yy", ">>", "==", "gcc", "gUU", "gUgU", "Y", "g??", "guu",
        ] {
            assert_eq!(command(lines).target, Target::Lines, "{lines}");
        }
        assert_eq!(parse(&[], false), Parsed::More);
        for more in [
            "d", "2", "\"", "\"a", "g", "di", "f", "gU", "ds", ",", "dg", "z", "gUg",
        ] {
            assert_eq!(parse(&super::read(more), false), Parsed::More, "{more}");
        }
        for bad in ["Q", "dQ", "diQ", "zQ", ",Q", "dsQ", "gQ", "d<Esc>"] {
            assert_eq!(parse(&super::read(bad), false), Parsed::Bad, "{bad}");
        }
    }

    #[test]
    fn slurping_is_not_indenting() {
        let paredit = |keys| match command(keys).target {
            Target::Action(Action::Paredit(paredit)) => paredit,
            other => panic!("{other:?}"),
        };
        assert_eq!(paredit(">)"), Paredit::SlurpForward);
        assert_eq!(paredit("<)"), Paredit::BarfForward);
        assert_eq!(paredit("<("), Paredit::SlurpBackward);
        assert_eq!(paredit(">("), Paredit::BarfBackward);
        assert_eq!(paredit("dsf"), Paredit::Splice);
        assert_eq!(command("d)").target, Target::Motion(Motion::ListEdge(true)));
        assert_eq!(command(")").target, Target::Motion(Motion::Sentence(true)));
    }
}
