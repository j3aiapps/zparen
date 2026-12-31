//! Vim's search patterns: `\v`, `\<`, `\(a\|b\)`, `\zs`, `\{-1,}` and the rest.
//!
//! They match over characters, line by line, and always end: a pattern that would try too much
//! finds nothing.

use std::ops::Range;

#[derive(Debug)]
enum Node {
    Char(char),
    Any,
    Set {
        not: bool,
        items: Vec<Item>,
    },
    Seq(Vec<Node>),
    Either(Vec<Node>),
    Group(usize, Box<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: usize,
        greedy: bool,
    },
    LineStart,
    LineEnd,
    WordStart,
    WordEnd,
    SymbolStart,
    SymbolEnd,
    Same(usize),
    MatchStart,
    MatchEnd,
    /// `\@=` and `\@!`: what comes next, without taking it.
    Ahead {
        node: Box<Node>,
        not: bool,
    },
}

#[derive(Debug, Clone)]
enum Item {
    Range(char, char),
    Class(char),
    Not(char),
}

#[derive(Debug)]
pub struct Pattern {
    node: Node,
    ignore_case: bool,
}

/// What a pattern found. The groups are the ones that took part.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub range: Range<usize>,
    pub groups: Vec<Option<Range<usize>>>,
}

#[derive(Clone)]
struct Found {
    groups: Vec<Option<Range<usize>>>,
    start: Option<usize>,
    end: Option<usize>,
}

const GROUPS: usize = 10;
/// Tries for a whole search, and for each character on top of that.
const STEPS: usize = 500_000;
const STEPS_EACH: usize = 20;
/// Repeats of something longer than a character, each of which nests a call.
const NESTED: usize = 500;

/// Characters with a meaning of their own at each level of "magic".
const VERY_MAGIC: &str = "^$.*[~+?=@%{(|)&<>";
const MAGIC: &str = "^$.*[~";
const NO_MAGIC: &str = "^$";

struct Parser<'a> {
    source: &'a [char],
    at: usize,
    magic: &'static str,
    groups: usize,
    ignore_case: Option<bool>,
}

/// One piece of the source: a character that means itself, or one with a meaning.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Piece {
    Plain(char),
    Special(char),
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<(Piece, usize)> {
        loop {
            let c = *self.source.get(self.at)?;
            if c != '\\' {
                let special = self.magic.contains(c);
                let piece = if special {
                    Piece::Special(c)
                } else {
                    Piece::Plain(c)
                };
                return Some((piece, 1));
            }
            let Some(&next) = self.source.get(self.at + 1) else {
                return Some((Piece::Plain('\\'), 1));
            };
            match next {
                'v' => self.magic = VERY_MAGIC,
                'm' => self.magic = MAGIC,
                'M' => self.magic = NO_MAGIC,
                'V' => self.magic = "",
                'c' => self.ignore_case = Some(true),
                'C' => self.ignore_case = Some(false),
                // A backslash turns the meaning around: `\(` in magic, `\(` in very magic.
                _ if VERY_MAGIC.contains(next) => {
                    let special = !self.magic.contains(next);
                    let piece = if special {
                        Piece::Special(next)
                    } else {
                        Piece::Plain(next)
                    };
                    return Some((piece, 2));
                }
                _ => return Some((Piece::Special(next), 2)),
            }
            self.at += 2;
        }
    }

    fn eat(&mut self, wanted: Piece) -> bool {
        match self.peek() {
            Some((piece, len)) if piece == wanted => {
                self.at += len;
                true
            }
            _ => false,
        }
    }

    fn either(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.sequence()?];
        while self.eat(Piece::Special('|')) {
            branches.push(self.sequence()?);
        }
        Ok(match branches.len() {
            1 => branches.remove(0),
            _ => Node::Either(branches),
        })
    }

    fn sequence(&mut self) -> Result<Node, String> {
        let mut nodes = Vec::new();
        while let Some((piece, len)) = self.peek() {
            if matches!(piece, Piece::Special('|' | ')')) {
                break;
            }
            self.at += len;
            let mut node = self.atom(piece, nodes.is_empty())?;
            while let Some(repeated) = self.repeat(&mut node)? {
                node = repeated;
            }
            nodes.push(node);
        }
        Ok(Node::Seq(nodes))
    }

    fn atom(&mut self, piece: Piece, first: bool) -> Result<Node, String> {
        let c = match piece {
            Piece::Plain(c) => return Ok(Node::Char(c)),
            Piece::Special(c) => c,
        };
        Ok(match c {
            '^' if first => Node::LineStart,
            '$' => match self.peek() {
                None | Some((Piece::Special('|' | ')'), _)) => Node::LineEnd,
                _ => Node::Char('$'),
            },
            '.' => Node::Any,
            '[' => self.set().unwrap_or(Node::Char('[')),
            '(' => {
                self.groups += 1;
                let number = self.groups;
                let node = self.either()?;
                if !self.eat(Piece::Special(')')) {
                    return Err("The group has no end".into());
                }
                Node::Group(number, Box::new(node))
            }
            '%' if self.eat(Piece::Special('(')) || self.eat(Piece::Plain('(')) => {
                let node = self.either()?;
                if !self.eat(Piece::Special(')')) {
                    return Err("The group has no end".into());
                }
                node
            }
            '<' => Node::WordStart,
            '>' => Node::WordEnd,
            '_' => match self.next() {
                Some('<') => Node::SymbolStart,
                Some('>') => Node::SymbolEnd,
                Some('^') => Node::LineStart,
                Some('$') => Node::LineEnd,
                Some('s') => class(' '),
                _ => return Err("Unknown pattern after \\_".into()),
            },
            'z' => match self.next() {
                Some('s') => Node::MatchStart,
                Some('e') => Node::MatchEnd,
                _ => return Err("Unknown pattern after \\z".into()),
            },
            'n' => Node::Char('\n'),
            't' => Node::Char('\t'),
            'r' => Node::Char('\r'),
            'e' => Node::Char('\x1b'),
            '1'..='9' => Node::Same(c as usize - '0' as usize),
            's' | 'S' | 'd' | 'D' | 'w' | 'W' | 'a' | 'A' | 'l' | 'L' | 'u' | 'U' | 'x' | 'X'
            | 'o' | 'O' | 'h' | 'H' | 'i' | 'k' => class(c),
            c => Node::Char(c),
        })
    }

    fn next(&mut self) -> Option<char> {
        let c = *self.source.get(self.at)?;
        self.at += 1;
        Some(c)
    }

    fn set(&mut self) -> Option<Node> {
        let end = {
            let mut end = self.at;
            let skip = |end: &mut usize, c| {
                if self.source.get(*end) == Some(&c) {
                    *end += 1;
                }
            };
            skip(&mut end, '^');
            skip(&mut end, ']');
            while *self.source.get(end)? != ']' {
                end += if self.source[end] == '\\' { 2 } else { 1 };
            }
            end
        };
        let mut at = self.at;
        self.at = end + 1;
        let not = self.source[at] == '^';
        at += usize::from(not);
        let mut items = Vec::new();
        let read = |at: &mut usize| {
            let c = self.source[*at];
            *at += 1;
            if c != '\\' || *at >= end {
                return (c, false);
            }
            let c = self.source[*at];
            *at += 1;
            match c {
                'n' => ('\n', false),
                't' => ('\t', false),
                _ => (c, c.is_ascii_alphabetic()),
            }
        };
        while at < end {
            let (from, is_class) = read(&mut at);
            if is_class {
                items.push(Item::Class(from));
            } else if at + 1 < end && self.source[at] == '-' {
                at += 1;
                let (to, _) = read(&mut at);
                items.push(Item::Range(from, to));
            } else {
                items.push(Item::Range(from, from));
            }
        }
        Some(Node::Set { not, items })
    }

    fn repeat(&mut self, node: &mut Node) -> Result<Option<Node>, String> {
        let Some((Piece::Special(c), len)) = self.peek() else {
            return Ok(None);
        };
        let (min, max, greedy) = match c {
            '*' => (0, usize::MAX, true),
            '+' => (1, usize::MAX, true),
            '?' | '=' => (0, 1, true),
            '{' | '@' => (0, 0, true),
            _ => return Ok(None),
        };
        self.at += len;
        let mut take = || Box::new(std::mem::replace(node, Node::Any));
        if c == '@' {
            let node = take();
            return match self.next() {
                Some('=') => Ok(Some(Node::Ahead { node, not: false })),
                Some('!') => Ok(Some(Node::Ahead { node, not: true })),
                _ => Err("Only \\@= and \\@! work here".into()),
            };
        }
        let (min, max, greedy) = if c == '{' {
            self.counts()?
        } else {
            (min, max, greedy)
        };
        let node = take();
        Ok(Some(Node::Repeat {
            node,
            min,
            max,
            greedy,
        }))
    }

    /// What is in `{2,4}`, `{-1,}`, `{3}`.
    fn counts(&mut self) -> Result<(usize, usize, bool), String> {
        let rest = &self.source[self.at..];
        let close = rest.iter().position(|&c| c == '}');
        let close = close.ok_or("The count has no }")?;
        let inside: String = rest[..close].iter().filter(|&&c| c != '\\').collect();
        self.at += close + 1;
        let (greedy, inside) = match inside.strip_prefix('-') {
            Some(inside) => (false, inside),
            None => (true, &inside[..]),
        };
        let number = |s: &str, empty| {
            if s.is_empty() {
                return Ok(empty);
            }
            s.parse()
                .map_err(|_| "The count is not a number".to_string())
        };
        Ok(match inside.split_once(',') {
            Some((min, max)) => (number(min, 0)?, number(max, usize::MAX)?, greedy),
            None if inside.is_empty() => (0, usize::MAX, greedy),
            None => (number(inside, 0)?, number(inside, 0)?, greedy),
        })
    }
}

fn class(c: char) -> Node {
    let item = if c.is_uppercase() {
        Item::Not(c.to_ascii_lowercase())
    } else {
        Item::Class(c)
    };
    let items = vec![item];
    Node::Set { not: false, items }
}

/// Whether a Lisp symbol can have the character, as Vim's own Lisp support says.
pub fn symbol(c: char) -> bool {
    !c.is_whitespace() && !"()'\"`,;|".contains(c)
}

pub fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn in_class(class: char, c: char) -> bool {
    match class {
        's' => c == ' ' || c == '\t',
        ' ' => c.is_whitespace(),
        'd' => c.is_ascii_digit(),
        'w' => word(c),
        'a' => c.is_ascii_alphabetic(),
        'h' => c.is_ascii_alphabetic() || c == '_',
        'l' => c.is_lowercase(),
        'u' => c.is_uppercase(),
        'x' => c.is_ascii_hexdigit(),
        'o' => ('0'..='7').contains(&c),
        // Vim's keyword characters, which are the symbol's for Lisp.
        'i' | 'k' => symbol(c),
        _ => false,
    }
}

fn same(a: char, b: char, ignore_case: bool) -> bool {
    a == b || ignore_case && a.to_lowercase().eq(b.to_lowercase())
}

/// Goes on with the rest of the pattern.
type Rest<'r> = &'r mut dyn FnMut(usize, &mut Found) -> bool;

struct Matcher<'a> {
    text: &'a [char],
    ignore_case: bool,
    steps: std::cell::Cell<usize>,
}

impl Matcher<'_> {
    fn at(&self, node: &Node, at: usize) -> Option<Match> {
        let mut found = Found {
            groups: vec![None; GROUPS],
            start: None,
            end: None,
        };
        let mut end = None;
        self.run(node, at, &mut found, &mut |at, _| {
            end = Some(at);
            true
        });
        let end = end?;
        let start = found.start.unwrap_or(at);
        let range = start..found.end.unwrap_or(end).max(start);
        found.groups[0] = Some(range.clone());
        Some(Match {
            range,
            groups: found.groups,
        })
    }

    fn one(&self, node: &Node, at: usize) -> Option<bool> {
        let c = self.text.get(at).copied();
        Some(match node {
            Node::Char(wanted) => c.is_some_and(|c| same(c, *wanted, self.ignore_case)),
            Node::Any => c.is_some_and(|c| c != '\n'),
            Node::Set { not, items } => c.is_some_and(|c| {
                let hit = items.iter().any(|item| match item {
                    Item::Range(from, to) => {
                        (*from..=*to).contains(&c)
                            || self.ignore_case
                                && (c.to_lowercase().any(|c| (*from..=*to).contains(&c))
                                    || c.to_uppercase().any(|c| (*from..=*to).contains(&c)))
                    }
                    Item::Class(class) => in_class(*class, c),
                    Item::Not(class) => !in_class(*class, c) && c != '\n',
                });
                hit != *not && (c != '\n' || !*not)
            }),
            _ => return None,
        })
    }

    fn run(&self, node: &Node, at: usize, found: &mut Found, rest: Rest) -> bool {
        let steps = self.steps.get();
        if steps == 0 {
            return false;
        }
        self.steps.set(steps - 1);
        if let Some(hit) = self.one(node, at) {
            return hit && rest(at + 1, found);
        }
        let before = |test: fn(char) -> bool| at > 0 && test(self.text[at - 1]);
        let after = |test: fn(char) -> bool| self.text.get(at).is_some_and(|&c| test(c));
        let holds = match node {
            Node::LineStart => at == 0 || self.text[at - 1] == '\n',
            Node::LineEnd => at == self.text.len() || self.text[at] == '\n',
            Node::WordStart => !before(word) && after(word),
            Node::WordEnd => before(word) && !after(word),
            Node::SymbolStart => !before(symbol) && after(symbol),
            Node::SymbolEnd => before(symbol) && !after(symbol),
            Node::MatchStart => {
                let old = found.start.replace(at);
                return rest(at, found) || {
                    found.start = old;
                    false
                };
            }
            Node::MatchEnd => {
                let old = found.end.replace(at);
                return rest(at, found) || {
                    found.end = old;
                    false
                };
            }
            Node::Seq(nodes) => return self.sequence(nodes, at, found, rest),
            Node::Either(nodes) => {
                return nodes.iter().any(|node| self.run(node, at, found, rest));
            }
            Node::Group(number, node) => {
                let number = *number;
                return self.run(node, at, found, &mut |end, found| {
                    let Some(group) = found.groups.get_mut(number) else {
                        return rest(end, found);
                    };
                    let old = group.replace(at..end);
                    rest(end, found) || {
                        found.groups[number] = old;
                        false
                    }
                });
            }
            Node::Same(number) => {
                let Some(group) = found.groups.get(*number).cloned().flatten() else {
                    return rest(at, found);
                };
                let end = at + group.len();
                let equal = end <= self.text.len()
                    && (self.text[group].iter().zip(&self.text[at..end]))
                        .all(|(a, b)| same(*a, *b, self.ignore_case));
                return equal && rest(end, found);
            }
            Node::Ahead { node, not } => {
                self.run(node, at, &mut found.clone(), &mut |_, _| true) != *not
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                return self.repeat(node, (*min, *max, *greedy), at, found, rest);
            }
            _ => false,
        };
        holds && rest(at, found)
    }

    fn sequence(&self, nodes: &[Node], at: usize, found: &mut Found, rest: Rest) -> bool {
        match nodes.split_first() {
            None => rest(at, found),
            Some((first, others)) => self.run(first, at, found, &mut |at, found| {
                self.sequence(others, at, found, rest)
            }),
        }
    }

    fn repeat(
        &self,
        node: &Node,
        (min, max, greedy): (usize, usize, bool),
        at: usize,
        found: &mut Found,
        rest: Rest,
    ) -> bool {
        if self.one(node, at).is_some() {
            let most = (0..max)
                .take_while(|n| self.one(node, at + n) == Some(true))
                .count();
            self.steps.set(self.steps.get().saturating_sub(most));
            if most < min {
                return false;
            }
            let mut attempt = |n| {
                let steps = self.steps.get();
                self.steps.set(steps.saturating_sub(1));
                steps > 0 && rest(at + n, found)
            };
            return if greedy {
                (min..=most).rev().any(&mut attempt)
            } else {
                (min..=most).any(&mut attempt)
            };
        }
        self.nested(node, (min, max.min(NESTED), greedy), at, found, rest)
    }

    fn nested(
        &self,
        node: &Node,
        (min, max, greedy): (usize, usize, bool),
        at: usize,
        found: &mut Found,
        rest: Rest,
    ) -> bool {
        if min == 0 && !greedy && rest(at, found) {
            return true;
        }
        let more = max > 0
            && self.run(node, at, found, &mut |next, found| {
                // Without this, a repeat of nothing would not end.
                (next > at || min > 0)
                    && self.nested(
                        node,
                        (min.saturating_sub(1), max - 1, greedy),
                        next,
                        found,
                        rest,
                    )
            });
        more || min == 0 && greedy && rest(at, found)
    }
}

impl Pattern {
    /// Reads a pattern. As in Vim's `ignorecase` and `smartcase`, a pattern in small letters
    /// matches capitals too.
    pub fn new(source: &str) -> Result<Pattern, String> {
        let chars: Vec<char> = source.chars().collect();
        let mut parser = Parser {
            source: &chars,
            at: 0,
            magic: MAGIC,
            groups: 0,
            ignore_case: None,
        };
        let node = parser.either()?;
        if parser.at < chars.len() {
            return Err("Unexpected end of a group".into());
        }
        // The letter after a backslash is not text.
        let mut escaped = false;
        let capital = chars.iter().any(|&c| {
            let hit = !escaped && c.is_uppercase();
            escaped = !escaped && c == '\\';
            hit
        });
        Ok(Pattern {
            node,
            ignore_case: parser.ignore_case.unwrap_or(!capital),
        })
    }

    pub fn ignoring_case(mut self) -> Self {
        self.ignore_case = true;
        self
    }

    pub fn respecting_case(mut self) -> Self {
        self.ignore_case = false;
        self
    }

    fn matcher<'a>(&self, text: &'a [char]) -> Matcher<'a> {
        Matcher {
            text,
            ignore_case: self.ignore_case,
            steps: (STEPS + STEPS_EACH * text.len()).into(),
        }
    }

    /// Every match, in order. They do not overlap.
    pub fn all<'a>(&'a self, text: &'a [char], from: usize) -> impl Iterator<Item = Match> + 'a {
        let matcher = self.matcher(text);
        let mut at = from;
        std::iter::from_fn(move || {
            while at <= text.len() && matcher.steps.get() > 0 {
                let hit = matcher.at(&self.node, at);
                at = match &hit {
                    Some(hit) => hit.range.end.max(at + 1).max(hit.range.start + 1),
                    None => at + 1,
                };
                if hit.is_some() {
                    return hit;
                }
            }
            None
        })
    }
}

/// The text as a pattern that matches only it.
pub fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "\\^$.*[]~/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The text before `end`, which a backslash or a set such as `[/]` can hide.
pub fn until(source: &str, end: char) -> String {
    let (mut hidden, mut set) = (false, false);
    let stop = source.char_indices().find(|&(_, c)| {
        let here = c == end && !hidden && !set;
        set = !hidden && (c == '[' || set && c != ']');
        hidden = c == '\\' && !hidden;
        here
    });
    source[..stop.map_or(source.len(), |(at, _)| at)].to_string()
}

#[cfg(test)]
mod tests {
    use super::{Pattern, escape};

    fn all(pattern: &str, text: &str) -> Vec<String> {
        let text: Vec<char> = text.chars().collect();
        let pattern = Pattern::new(pattern).unwrap();
        pattern
            .all(&text, 0)
            .map(|m| text[m.range].iter().collect())
            .collect()
    }

    #[test]
    fn matches_as_vim_does() {
        for (pattern, text, expected) in [
            (r"gre", "(greet Gre)", &["gre", "Gre"][..]),
            (r"Gre", "(greet Gre)", &["Gre"]),
            (r"\Cgre", "(greet Gre)", &["gre"]),
            (
                r"\v<(greet|main)>",
                "(greet) mainly (main)",
                &["greet", "main"],
            ),
            (r"gr\(ee\)t\ze ", "(greet) (greet x)", &["greet"]),
            (r"defun \zs\S\+", "(defun half (n))", &["half"]),
            (r"a\+", "a aa b", &["a", "aa"]),
            (r"a+", "a+ aa", &["a+"]),
            (r"\va+", "a+ aa", &["a", "aa"]),
            (r"[a-c]*x", "abcx dx", &["abcx", "x"]),
            (r"[^a]", "ab\na", &["b"]),
            (r"\d\{2}", "1 23 456", &["23", "45"]),
            (r"\vb{-1,}", "bbb", &["b", "b", "b"]),
            (r"^(", "(a\n (b\n(c", &["(", "("]),
            (r")$", "(a)\n(b) c", &[")"]),
            (r"\(.\)\1", "aab cc", &["aa", "cc"]),
            (r"foo\(bar\)\@!", "foobar foo", &["foo"]),
            (r"foo\(bar\)\@=", "foobar foo", &["foo"]),
            (r"\V(a.b)", "(a.b) (axb)", &["(a.b)"]),
            (
                r"\_<rect\_>",
                "rect rect-shape my-rect 'rect",
                &["rect", "rect"],
            ),
            (r"a\nb", "a\nb", &["a\nb"]),
            (r"\v(a|b)*c", "abac", &["abac"]),
            (r"\va{2,3}", "aaaaa", &["aaa", "aa"]),
            (r"[[:x]", "[:x", &["[", ":", "x"]),
        ] {
            assert_eq!(all(pattern, text), expected, "{pattern} in {text:?}");
        }
        assert_eq!(all(&escape("a.b*[c]"), "a.b*[c] axb"), ["a.b*[c]"]);
    }

    #[test]
    fn refuses_a_pattern_without_its_end() {
        assert!(Pattern::new(r"\(a").is_err());
        assert!(Pattern::new(r"a\)").is_err());
        assert!(Pattern::new(r"a\{2").is_err());
        // While it is typed, a pattern can end anywhere.
        let source = r"\v<(gr[a-z\]]{1,2}|\d)>@=\zs\_x";
        for end in 0..source.len() {
            let _ = Pattern::new(&source[..end]).map(|p| p.all(&['a', ' '], 0).next());
        }
    }

    #[test]
    fn a_costly_pattern_ends() {
        let text = "a".repeat(3000);
        assert!(all(r"\v(a*)*b", &text).is_empty());
        assert!(all(r"\v((a|aa)+)+$b", &text[..300]).is_empty());
    }
}
