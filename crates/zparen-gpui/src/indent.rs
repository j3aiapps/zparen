//! Lisp indentation, as SLIME's `slime-cl-indent.el` and Emacs's
//! `calculate-lisp-indent` do it, and Emacs's `scheme-mode` for Scheme and Racket.
//!
//! It is the web UI's `src/editor/indent.ts`, rule for rule. The names of the
//! rules, such as `lisp-indent-259`, are SLIME's.

use crate::lisp::Dialect;
use crate::tree::{Node, NodeKind, forms, parse, parse_range, space};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

/// A SLIME indentation spec. `Name` is a word such as `&body`, or a function such as `lisp-indent-do`.
#[derive(Debug, Clone, PartialEq)]
enum Spec {
    Nil,
    Column(i64),
    Name(String),
    List(Vec<Spec>),
}

impl Spec {
    fn read(value: &serde_json::Value) -> Option<Spec> {
        use serde_json::Value;
        match value {
            Value::Null => Some(Spec::Nil),
            Value::Number(n) => n.as_i64().map(Spec::Column),
            Value::String(s) if s.eq_ignore_ascii_case("nil") => Some(Spec::Nil),
            Value::String(s) => Some(Spec::Name(s.to_lowercase())),
            Value::Array(items) => items
                .iter()
                .map(Spec::read)
                .collect::<Option<_>>()
                .map(Spec::List),
            _ => None,
        }
    }

    fn is(&self, name: &str) -> bool {
        matches!(self, Spec::Name(n) if n == name)
    }
}

type Rules = HashMap<String, Spec>;

/// The rules by dialect. Racket's are added to Scheme's.
static RULES: LazyLock<HashMap<String, Rules>> = LazyLock::new(|| {
    let table: HashMap<String, HashMap<String, serde_json::Value>> =
        serde_json::from_str(include_str!("indent-rules.json"))
            .expect("the bundled rules are valid");
    table
        .into_iter()
        .map(|(dialect, rules)| {
            let rules = rules
                .iter()
                .filter_map(|(name, spec)| Some((name.clone(), Spec::read(spec)?)))
                .collect();
            (dialect, rules)
        })
        .collect()
});

static DEFUN: LazyLock<Vec<Spec>> = LazyLock::new(|| {
    vec![
        Spec::Column(4),
        Spec::Name("&lambda".into()),
        Spec::Name("&body".into()),
    ]
});

fn built_in(dialect: Dialect, name: &str) -> Option<&'static Spec> {
    let tables: &[&str] = match dialect {
        Dialect::CommonLisp => &["common-lisp"],
        Dialect::Scheme => &["scheme"],
        Dialect::Racket => &["racket", "scheme"],
    };
    tables.iter().find_map(|table| RULES.get(*table)?.get(name))
}

/// How the running Lisp says its macros indent, by lowercase name. They go before the built-in rules.
#[derive(Default)]
pub struct Specs(Rules);

impl gpui_kit::Global for Specs {}

impl Specs {
    pub fn add(&mut self, name: &str, spec: &serde_json::Value) {
        if let Some(spec) = Spec::read(spec).filter(|s| *s != Spec::Nil) {
            self.0.insert(name.to_lowercase(), spec);
        }
    }

    fn method<'a>(&'a self, dialect: Dialect, name: &str) -> Option<&'a Spec> {
        let mut name = name.to_string();
        for _ in 0..8 {
            let spec = self.0.get(&name).or_else(|| built_in(dialect, &name))?;
            match spec {
                Spec::Nil => return None,
                Spec::List(l) if l.len() > 1 && l[0].is("as") => match &l[1] {
                    Spec::Name(other) => name = other.clone(),
                    _ => return Some(spec),
                },
                _ => return Some(spec),
            }
        }
        None
    }
}

const MAX_BACKTRACKING: usize = 6;
const BODY_INDENT: i64 = 2;
const TAG_INDENT: i64 = 1;
const TAG_BODY_INDENT: i64 = 3;
const LAMBDA_PARAMETER_INDENT: i64 = 2;
const LOOP_CLAUSES_INDENT: i64 = 2;
const LOOP_BODY_FORMS_INDENT: i64 = 3;
const SIMPLE_LOOP_INDENT: i64 = 2;

fn blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// Whether a character can start a symbol.
fn symbol(c: Option<char>) -> bool {
    c.is_some_and(|c| {
        !space(c)
            && !matches!(
                c,
                '(' | ')' | '"' | '\'' | ';' | '`' | ',' | '#' | '|' | '\\'
            )
    })
}

/// One form as Emacs's motion by forms sees it, which SLIME's rules count in:
/// `#+feature` is a form of its own, unlike in the tree.
#[derive(Clone)]
struct Sexp {
    from: usize,
    to: usize,
    node: Option<Rc<Node>>,
    feature: bool,
}

impl Sexp {
    fn list(&self) -> Option<&Rc<Node>> {
        self.node.as_ref().filter(|n| n.kind == NodeKind::List)
    }
}

/// A list around the line being indented.
struct Level {
    /// Where its parenthesis is.
    open: usize,
    sexps: Rc<Vec<Sexp>>,
    /// How many of its forms end before the line.
    n: usize,
}

struct Source<'a> {
    dialect: Dialect,
    text: &'a [char],
    roots: Vec<Rc<Node>>,
    line_starts: Vec<usize>,
    /// Lines given another indentation since the text was read.
    given: HashMap<usize, i64>,
    sexps: RefCell<HashMap<*const Rc<Node>, Rc<Vec<Sexp>>>>,
}

impl<'a> Source<'a> {
    fn new(dialect: Dialect, text: &'a [char]) -> Self {
        let line_starts = std::iter::once(0)
            .chain(
                text.iter()
                    .enumerate()
                    .filter(|(_, c)| **c == '\n')
                    .map(|(i, _)| i + 1),
            )
            .collect();
        Self {
            dialect,
            text,
            roots: parse(dialect, text),
            line_starts,
            given: HashMap::new(),
            sexps: RefCell::default(),
        }
    }

    fn at(&self, position: usize) -> Option<char> {
        self.text.get(position).copied()
    }

    /// The character `back` places before `position`.
    fn before(&self, position: usize, back: usize) -> Option<char> {
        self.at(position.checked_sub(back)?)
    }

    /// Whether the text at `position` starts with `word`, in any case.
    fn starts(&self, position: usize, word: &str) -> bool {
        let mut i = position;
        word.chars().all(|w| {
            let same = self
                .at(i)
                .is_some_and(|c| c.to_lowercase().eq(w.to_lowercase()));
            i += 1;
            same
        })
    }

    /// Whether one of `words` is at `position`, after a `:` or `#:` if there is one.
    fn keyword(&self, position: usize, words: &[&str]) -> bool {
        let past = match (self.at(position), self.at(position + 1)) {
            (Some(':'), _) => position + 1,
            (Some('#'), Some(':')) => position + 2,
            _ => position,
        };
        words
            .iter()
            .any(|w| self.starts(position, w) || self.starts(past, w))
    }

    fn skip_blanks(&self, mut position: usize) -> usize {
        while self.at(position).is_some_and(blank) {
            position += 1;
        }
        position
    }

    /// The end of a run of blanks and then a `;`, or None when something else comes first.
    fn comment_after(&self, position: usize) -> Option<usize> {
        let end = self.skip_blanks(position);
        (self.at(end) == Some(';')).then_some(end)
    }

    fn line_of(&self, position: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= position) - 1
    }

    fn line_start(&self, position: usize) -> usize {
        self.line_starts[self.line_of(position)]
    }

    fn line_end(&self, position: usize) -> usize {
        (position..self.text.len())
            .find(|&i| self.text[i] == '\n')
            .unwrap_or(self.text.len())
    }

    fn indentation_end(&self, position: usize) -> usize {
        self.skip_blanks(self.line_start(position))
    }

    fn same_line(&self, a: usize, b: usize) -> bool {
        self.line_of(a) == self.line_of(b)
    }

    fn column(&self, position: usize) -> i64 {
        let line = self.line_of(position);
        let start = self.line_starts[line];
        let shift = self
            .given
            .get(&line)
            .map_or(0, |now| now - (self.skip_blanks(start) - start) as i64);
        (position - start) as i64 + shift
    }

    fn open_paren(&self, list: &Node) -> usize {
        list.start + usize::from(self.at(list.start) == Some('#'))
    }

    /// The forms among `children`, a list's or the top level's.
    fn sexps(&self, children: &[Rc<Node>]) -> Rc<Vec<Sexp>> {
        if children.is_empty() {
            return Rc::default();
        }
        let key = children.as_ptr();
        if let Some(known) = self.sexps.borrow().get(&key) {
            return known.clone();
        }
        let split = Rc::new(self.split(children));
        self.sexps.borrow_mut().insert(key, split.clone());
        split
    }

    /// Emacs reads `#+(or a b)` as the symbol `+` after a `#`, then a list. So the list
    /// is a form of its own, and lines inside it indent as a list.
    fn split(&self, children: &[Rc<Node>]) -> Vec<Sexp> {
        let mut out = Vec::new();
        for child in forms(children) {
            let mut prefix = None;
            let mut i = child.from;
            while i < child.start {
                let c = self.text[i];
                // Like Emacs's motion, a prefix joins only a form that it touches.
                if space(c) {
                    i += 1;
                    prefix = None;
                } else if c == ';' {
                    i = self.line_end(i).min(child.start);
                    prefix = None;
                } else if c == '#' && matches!(self.at(i + 1), Some('+' | '-')) {
                    let list = (self.at(i + 2) == Some('('))
                        .then(|| parse_range(self.dialect, self.text, i + 2, child.start))
                        .and_then(|nodes| nodes.into_iter().next())
                        .filter(|n| n.kind == NodeKind::List);
                    let feature = |to| Sexp {
                        from: i,
                        to,
                        node: None,
                        feature: true,
                    };
                    if let Some(list) = list {
                        out.push(feature(i + 2));
                        i = list.to;
                        out.push(Sexp {
                            from: list.from,
                            to: list.to,
                            node: Some(list),
                            feature: false,
                        });
                    } else {
                        let mut to = i + 2;
                        while to < child.start
                            && !(space(self.text[to])
                                || matches!(self.text[to], '(' | ')' | '"' | ';'))
                        {
                            to += 1;
                        }
                        out.push(feature(to));
                        i = to;
                    }
                } else {
                    prefix.get_or_insert(i);
                    let pair = (c == ',' && self.at(i + 1) == Some('@'))
                        || (c == '#' && self.at(i + 1) == Some('\''));
                    i += if pair { 2 } else { 1 };
                }
            }
            out.push(Sexp {
                from: prefix.unwrap_or(child.start),
                to: child.to,
                node: Some(child.clone()),
                feature: false,
            });
        }
        out
    }

    /// Where Emacs says a form starts: after its reader prefixes.
    fn sexp_start(&self, sexp: &Sexp) -> usize {
        let mut i = sexp.from;
        while matches!(self.at(i), Some('#' | '\'' | '`' | ','))
            || (self.at(i) == Some('@') && self.before(i, 1) == Some(','))
        {
            i += 1;
        }
        if i < sexp.to { i } else { sexp.from }
    }

    /// The lists around the line that starts at `line`, outermost first,
    /// or None when it starts inside a string or a comment.
    fn lists_around(&self, line: usize) -> Option<Vec<Rc<Node>>> {
        let contains = |n: &Node| n.start < line && (line < n.to || !n.closed);
        let mut out: Vec<Rc<Node>> = Vec::new();
        loop {
            let level: &[Rc<Node>] = match out.last() {
                Some(list) => &list.children,
                None => &self.roots,
            };
            let after = level.partition_point(|n| n.start < line);
            let hit = after.checked_sub(1).map(|i| &level[i]);
            let mut inner = hit
                .filter(|n| n.kind == NodeKind::List && contains(n))
                .cloned();
            if let Some(hit) = hit.filter(|_| inner.is_none())
                && matches!(hit.kind, NodeKind::String | NodeKind::BlockComment)
            {
                let ends = hit.to - hit.start >= 2 && self.text[hit.to - 1] == '"';
                let open_string =
                    hit.kind == NodeKind::String && hit.to == self.text.len() && !ends;
                if line < hit.to || open_string {
                    return None;
                }
            }
            if inner.is_none() {
                // The line can be inside the feature expression before the next form.
                let next = level[after..].iter().find(|n| !n.kind.is_comment());
                if let Some(next) = next.filter(|n| n.from < line) {
                    inner = self
                        .sexps(level)
                        .iter()
                        .filter_map(Sexp::list)
                        .find(|n| !Rc::ptr_eq(n, next) && contains(n))
                        .cloned();
                }
            }
            match inner {
                Some(list) => out.push(list),
                None => return Some(out),
            }
        }
    }

    /// The column for the line that starts at `line`, or None to leave it as it is.
    fn line_indent(&self, specs: &Specs, line: usize) -> Option<i64> {
        let first = self.skip_blanks(line);
        let lists = self.lists_around(line)?;
        if self.starts(first, ";;;") {
            return None;
        }
        if lists.is_empty() {
            return Some(0);
        }
        let levels: Vec<Level> = lists
            .iter()
            .rev()
            .take(MAX_BACKTRACKING)
            .map(|list| {
                let sexps = self.sexps(&list.children);
                Level {
                    open: self.open_paren(list),
                    n: sexps.partition_point(|s| s.to < line),
                    sexps,
                }
            })
            .collect();
        let inner = &levels[0];
        let paren = self.column(inner.open);
        if inner.n == 0 {
            return Some(paren + 1);
        }
        let last = &inner.sexps[inner.n - 1];
        let head = &inner.sexps[0];
        let mut normal;
        // SLIME, but not Emacs's own fallback, aligns under the comma of ,(…).
        let mut splice = None;
        if let Some(list) = head.list() {
            normal = self.open_paren(list);
            let comma = self.before(normal, 1) == Some(',')
                || (self.before(normal, 1) == Some('@') && self.before(normal, 2) == Some(','));
            if comma {
                let mut q = normal;
                while matches!(self.before(q, 1), Some(',' | '@' | '\'')) {
                    q -= 1;
                }
                splice = (self.at(q) == Some(',')).then_some(q);
            }
        } else if self.same_line(head.from, last.from) {
            let spaced = self.at(inner.open + 1).is_some_and(blank);
            normal = if inner.n == 1 || spaced {
                head.from
            } else {
                inner.sexps[1].from
            };
        } else {
            let start = self.line_start(last.from);
            let last_start = self.sexp_start(last);
            normal = start;
            while normal < last_start
                && matches!(
                    self.text[normal],
                    ' ' | '\t' | ')' | '\'' | '`' | ',' | '@' | '#'
                )
            {
                normal += 1;
            }
            while normal > start && matches!(self.text[normal - 1], '\'' | '`' | ',' | '@' | '#') {
                normal -= 1;
            }
        }
        let line = Line {
            src: self,
            specs,
            start: line,
            first,
            paren,
            levels,
        };
        line.common_lisp_indent(self.column(splice.unwrap_or(normal)))
            .or_else(|| line.keyword_under_keyword())
            .or_else(|| Some(self.column(normal)))
    }
}

/// The line being indented.
struct Line<'a> {
    src: &'a Source<'a>,
    specs: &'a Specs,
    start: usize,
    /// Its first character that is not blank.
    first: usize,
    /// The column of the innermost list's parenthesis.
    paren: i64,
    /// The lists around it, innermost first.
    levels: Vec<Level>,
}

impl Line<'_> {
    /// Emacs's own fallback: a keyword goes under a keyword that starts the line of the form before.
    fn keyword_under_keyword(&self) -> Option<i64> {
        let src = self.src;
        if src.at(self.first) != Some(':') {
            return None;
        }
        let Level { open, sexps, n } = &self.levels[0];
        let blank_between =
            |from: usize, to: usize| from >= to || src.text[from..to].iter().all(|&c| space(c));
        let first_on_line = |s: &Sexp| {
            blank_between(src.line_start(s.from), s.from) || blank_between(open + 1, s.from)
        };
        let mut j = n - 1;
        while j > 0 && !first_on_line(&sexps[j]) {
            j -= 1;
        }
        (j > 0 && src.at(sexps[j].from) == Some(':')).then(|| src.column(sexps[j].from))
    }

    fn common_lisp_indent(&self, mut normal: i64) -> Option<i64> {
        let src = self.src;
        let common_lisp = src.dialect == Dialect::CommonLisp;
        let mut path: Vec<usize> = Vec::new();
        let mut tentative = None;
        for (depth, level) in self.levels.iter().enumerate() {
            path.insert(0, level.n);
            let mut method = None;
            let mut name = None;
            let head = level
                .sexps
                .first()
                .and_then(|s| s.node.as_ref())
                .filter(|n| n.kind == NodeKind::Atom && symbol(src.at(n.start)));
            if let Some(head) = head {
                let mut text: String = src.text[head.start..head.to].iter().collect();
                if common_lisp {
                    text = text.to_lowercase();
                }
                method = self.specs.method(src.dialect, &text).cloned();
                if method.is_none()
                    && common_lisp
                    && let Some(short) = unqualified(&text)
                {
                    method = self.specs.method(src.dialect, short).cloned();
                    text = short.into();
                }
                name = Some(text);
            }
            let mut like_defun = false;
            if let Some(name) = name.filter(|_| method.is_none() && depth == 0) {
                let defines = name.starts_with("def");
                if !common_lisp {
                    // Emacs's scheme-mode indents a def… form with one special argument.
                    if defines {
                        method = Some(Spec::Column(1));
                    }
                } else if defines
                    && !["default", "definition", "definer"]
                        .iter()
                        .any(|p| name.starts_with(p))
                {
                    like_defun = true;
                } else if ["with-", "without-", "do-"]
                    .iter()
                    .any(|p| name.starts_with(p))
                {
                    // SLIME's guess for macros it does not know.
                    method = Some(Spec::List(DEFUN[1..].to_vec()));
                }
            }

            let mut calculated = self.feature_expression();
            let quote = src.before(level.open, 1);
            if quote == Some('#') || (quote == Some('\'') && src.before(level.open, 2) != Some('#'))
            {
                calculated = Some(self.paren + 1);
            } else {
                match &method {
                    None if like_defun => {
                        normal = self
                            .indent_259(&DEFUN, &path, depth, normal)
                            .unwrap_or(normal);
                        tentative = Some(normal);
                    }
                    None => calculated = self.keyword_argument().or(calculated),
                    Some(Spec::Column(count)) => {
                        calculated = Some(self.special_form(*count, &path, normal))
                    }
                    Some(spec) => calculated = self.call(spec, &path, depth, normal),
                }
            }
            if calculated.is_some() {
                return calculated;
            }
        }
        tentative.or_else(|| self.fallback())
    }

    /// Lines after a `#+feature` line up with it.
    fn feature_expression(&self) -> Option<i64> {
        let Level { sexps, n, .. } = &self.levels[0];
        if sexps[n - 1].feature {
            return Some(self.src.column(sexps[n - 1].from));
        }
        let mut j = n.checked_sub(2).filter(|&j| sexps[j].feature)?;
        let line = self.src.line_of(sexps[j].from);
        while j >= 2 && sexps[j - 2].feature && self.src.line_of(sexps[j - 2].from) == line {
            j -= 2;
        }
        Some(self.src.column(sexps[j].from))
    }

    /// In a call with no rule, a keyword argument goes under the first keyword.
    fn keyword_argument(&self) -> Option<i64> {
        let Level { sexps, n, .. } = &self.levels[0];
        let colon = |i: usize| self.src.at(sexps[i].from) == Some(':');
        let keyword = |mut i: usize| {
            while i < sexps.len() {
                if colon(i) {
                    return true;
                }
                if !sexps[i].feature {
                    return false;
                }
                i += 1;
            }
            false
        };
        fn back(sexps: &[Sexp], colon: &dyn Fn(usize) -> bool, i: usize) -> Option<usize> {
            let mut i = i.checked_sub(2)?;
            if sexps[i].feature {
                if i >= 2 && sexps[i - 2].feature {
                    i = back(sexps, colon, i).unwrap_or(i);
                } else if i >= 1 && colon(i - 1) {
                    i -= 1;
                }
            }
            Some(i)
        }
        if sexps.get(*n)?.from != self.first || !keyword(*n) {
            return None;
        }
        let mut column = None;
        let mut i = *n;
        while let Some(earlier) = back(sexps, &colon, i) {
            i = earlier;
            if keyword(i) {
                column = Some(self.src.column(sexps[i].from));
            }
        }
        column
    }

    /// Emacs's last resort, when no rule applies.
    fn fallback(&self) -> Option<i64> {
        let src = self.src;
        let Level { open, sexps, .. } = &self.levels[0];
        if matches!(src.at(src.skip_blanks(open + 1)), None | Some('\n' | ';')) {
            return Some(src.column(open + 1));
        }
        let second = sexps.get(1)?;
        if self.first != second.from {
            return Some(src.column(second.from));
        }
        src.comment_after(sexps[0].to)
            .map(|_| src.column(sexps[0].to) + 1)
    }

    /// A form whose first `count` arguments are special: they indent by 4, and its body by 2.
    fn special_form(&self, count: i64, path: &[usize], normal: i64) -> i64 {
        let n = path[0] as i64;
        if path.len() > 1 {
            normal
        } else if n <= count {
            self.paren + 4
        } else if n == count + 1 {
            self.paren + BODY_INDENT
        } else {
            normal
        }
    }

    fn call(&self, spec: &Spec, path: &[usize], depth: usize, normal: i64) -> Option<i64> {
        match spec {
            Spec::List(list) => self.indent_259(list, path, depth, normal),
            Spec::Name(name) => self.function(name, path, depth, normal),
            _ => Some(normal),
        }
    }

    fn function(&self, name: &str, path: &[usize], depth: usize, normal: i64) -> Option<i64> {
        let level = &self.levels[depth];
        let deep = path.len() > 1;
        match name {
            "defun" => self.indent_259(&DEFUN, path, depth, normal),
            "lisp-indent-tagbody" => Some(self.tag_body(TAG_BODY_INDENT, path, normal)),
            // A named let has one more special argument than a plain one.
            "scheme-let-indent" => {
                let named = level
                    .sexps
                    .get(1)
                    .and_then(|s| s.node.as_ref())
                    .is_some_and(|n| n.kind == NodeKind::Atom);
                Some(self.special_form(if named { 2 } else { 1 }, path, normal))
            }
            "lisp-indent-do" if path[0] >= 3 => Some(self.tag_body(BODY_INDENT, path, normal)),
            "lisp-indent-do" => {
                let (whole, rest) = (Spec::Name("&whole".into()), Spec::Name("&rest".into()));
                let spec = [
                    Spec::List(vec![whole.clone(), Spec::Nil, rest.clone()]),
                    Spec::List(vec![whole, Spec::Nil, rest, Spec::Column(1)]),
                ];
                self.indent_259(&spec, path, depth, normal)
            }
            "lisp-indent-defsetf" => {
                let n = path[0];
                if n == 2 && deep {
                    return Some(self.lambda_list());
                }
                let third = self.levels[0].sexps.get(2);
                let long = deep
                    || third.is_some_and(|s| {
                        self.src.at(s.from) == Some('(') || self.src.starts(s.from, "nil")
                    });
                let special = n == 1 || n == 2 || (long && n == 3);
                Some(self.paren + if special { 4 } else { 2 })
            }
            "lisp-indent-defmethod" => match self.method_qualifiers(depth) {
                Some(skip) => {
                    let mut spec = vec![Spec::Column(4); skip];
                    spec.extend_from_slice(&DEFUN[1..]);
                    self.indent_259(&spec, path, depth, normal)
                }
                None => {
                    let defun = self.specs.method(self.src.dialect, "defun").cloned();
                    self.call(
                        &defun.unwrap_or(Spec::List(DEFUN.clone())),
                        path,
                        depth,
                        normal,
                    )
                }
            },
            "lisp-indent-function-lambda-hack" => {
                if deep || path[0] > 3 {
                    return Some(normal);
                }
                let in_function = self.levels.get(1).filter(|parent| {
                    let mut at = parent.open + 1;
                    if self.src.starts(at, "lisp:") {
                        at += 5;
                        while self.src.at(at) == Some(':') {
                            at += 1;
                        }
                    }
                    self.src.starts(at, "function") && self.src.at(at + 8).is_some()
                });
                Some(match in_function {
                    Some(parent) => self.src.column(parent.open + 1) + BODY_INDENT - 1,
                    None => self.paren + BODY_INDENT,
                })
            }
            "lisp-indent-loop" => Some(if deep {
                normal
            } else {
                match self.loop_type(level) {
                    LoopType::Extended | LoopType::ExtendedSplit => self.loop_macro(level),
                    simple => self.loop_part(level, simple),
                }
            }),
            "common-lisp-indent-if*" => Some(self.if_star()),
            _ => Some(normal),
        }
    }

    /// SLIME's `lisp-indent-259`: follows a spec along `path`.
    fn indent_259(&self, spec: &[Spec], path: &[usize], depth: usize, normal: i64) -> Option<i64> {
        let level = &self.levels[depth];
        let mut path_left = &path[1..];
        let mut n = path[0] as i64 - 1;
        let mut spec = spec;
        let mut i = 0;
        let mut tail = false;
        let body = |deep: bool| {
            Some(if deep {
                normal
            } else {
                self.paren + BODY_INDENT
            })
        };
        loop {
            let deep = !path_left.is_empty();
            let part = spec.get(i).unwrap_or(&Spec::Nil);
            if part.is("&body") {
                return body(deep);
            }
            if part.is("&rest") {
                tail = n > 0;
                n = 0;
                i += 1;
                continue;
            }
            if n > 0 {
                n -= 1;
                i += 1;
                continue;
            }
            match part {
                Spec::Nil => return Some(normal),
                Spec::Name(name) if name == "&lambda" => {
                    // A closed list here is a lambda list, and anything else is not.
                    let list = level
                        .sexps
                        .get(level.n)
                        .and_then(Sexp::list)
                        .filter(|l| l.closed);
                    let Some(list) = list else {
                        return body(deep);
                    };
                    return Some(if self.in_default_value(list) {
                        normal
                    } else if deep {
                        self.lambda_list()
                    } else {
                        self.paren + 4
                    });
                }
                Spec::Column(column) => {
                    return Some(if deep { normal } else { self.paren + column });
                }
                Spec::Name(name) => return self.function(name, path, depth, normal),
                Spec::List(list) if deep => {
                    spec = list;
                    i = 2;
                    n = path_left[0] as i64;
                    path_left = &path_left[1..];
                    tail = false;
                }
                Spec::List(list) => {
                    let arg = list.get(1).unwrap_or(&Spec::Nil);
                    if tail {
                        let word = self.src.at(self.first).is_some_and(char::is_alphanumeric);
                        return Some(match arg {
                            Spec::Column(c) if list[0].is("&whole") && word => self.paren + c,
                            _ => normal,
                        });
                    }
                    return match arg {
                        Spec::Nil => Some(normal),
                        Spec::Column(column) => Some(self.paren + column),
                        other => self.call(other, path, depth, normal),
                    };
                }
            }
        }
    }

    fn lambda_list(&self) -> i64 {
        if self.lambda_keyword(self.first) {
            return self.paren + 1;
        }
        let Level { sexps, n, .. } = &self.levels[0];
        let mut indent = None;
        for s in sexps[..*n].iter().rev() {
            let column = self.src.column(s.from);
            if self.whole_word(s.from, &["&whole", "&environment"]) {
                return column;
            }
            if self.lambda_keyword(s.from) {
                return column + LAMBDA_PARAMETER_INDENT;
            }
            indent = Some(column);
        }
        indent.unwrap_or(self.paren + 1)
    }

    fn whole_word(&self, position: usize, words: &[&str]) -> bool {
        words.iter().any(|w| {
            let end = self.src.at(position + w.len());
            self.src.starts(position, w)
                && !end.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    }

    fn lambda_keyword(&self, position: usize) -> bool {
        self.whole_word(
            position,
            &[
                "&optional",
                "&rest",
                "&key",
                "&allow-other-keys",
                "&aux",
                "&whole",
                "&body",
                "&environment",
                "&more",
            ],
        )
    }

    /// Whether the line is inside the default value of an &optional, &key or &aux parameter of `list`.
    fn in_default_value(&self, list: &Rc<Node>) -> bool {
        #[derive(PartialEq)]
        enum State {
            Outside,
            Keyword,
            Variable,
            Form,
        }
        let src = self.src;
        let target = self.first;
        let mut sexps = src.sexps(&list.children);
        let mut position = src.open_paren(list) + 1;
        let mut next = 0;
        let mut state = State::Outside;
        while position < target {
            // SLIME looks for these without the word's end, as in &keys.
            if ["&key", "&optional", "&aux"]
                .iter()
                .any(|w| src.starts(position, w))
            {
                state = State::Keyword;
            } else if self.lambda_keyword(position) {
                state = State::Outside;
            }
            let Some(passed) = sexps.get(next).cloned() else {
                break;
            };
            next += 1;
            position = sexps.get(next).map_or(passed.to, |s| s.from);
            if position > target {
                if state == State::Variable {
                    state = State::Outside;
                }
                let Some(inner) = sexps[next - 1..].iter().find_map(Sexp::list).cloned() else {
                    break;
                };
                let inside = src.open_paren(&inner) + 1;
                if inside > target {
                    position = inside - 1;
                } else {
                    if state == State::Keyword {
                        state = State::Variable;
                    }
                    sexps = src.sexps(&inner.children);
                    position = inside;
                    next = 0;
                }
            } else if state == State::Variable {
                state = State::Form;
            }
        }
        state == State::Form
    }

    fn tag_body(&self, body: i64, path: &[usize], normal: i64) -> i64 {
        if path.len() > 1 {
            normal
        } else if symbol(self.src.at(self.first)) {
            self.paren + TAG_INDENT
        } else {
            self.paren + body
        }
    }

    /// How many arguments come before the lambda list of the method around the line.
    fn method_qualifiers(&self, depth: usize) -> Option<usize> {
        let src = self.src;
        for level in &self.levels[depth..] {
            let defmethod = src.starts(level.open, "(defmethod");
            if !defmethod && !src.starts(level.open, "(:method") {
                continue;
            }
            let sexps = &level.sexps;
            let mut i = if defmethod { 2 } else { 1 };
            let mut count = i - 1;
            let mut position = sexps.get(i - 1)?.to;
            while let Some(s) = sexps.get(i)
                && src.text[position..s.from]
                    .iter()
                    .all(|&c| blank(c) || c == '\n')
                && symbol(src.at(s.from))
            {
                count += 1;
                position = s.to;
                i += 1;
            }
            return Some(count);
        }
        None
    }

    fn loop_type(&self, level: &Level) -> LoopType {
        let src = self.src;
        let mut may_split = true;
        let mut comment_splits = false;
        if let Some(head) = level.sexps.first() {
            let mut i = src.skip_blanks(head.to);
            while src.at(i) == Some('\n') {
                i += 1;
            }
            if src.at(i) == Some(';') {
                may_split = !src.same_line(i, level.open);
                comment_splits = may_split;
            }
        }
        let Some(clause) = level.sexps.get(1) else {
            return if comment_splits {
                LoopType::SimpleSplit
            } else {
                LoopType::Simple
            };
        };
        let same_line = !may_split || src.same_line(clause.from, level.open);
        match (src.at(clause.from) == Some('('), same_line) {
            (true, true) => LoopType::Simple,
            (true, false) => LoopType::SimpleSplit,
            (false, true) => LoopType::Extended,
            (false, false) => LoopType::ExtendedSplit,
        }
    }

    /// The column of a comment that ends the line of the form before.
    fn trailing_comment(&self) -> Option<i64> {
        let Level { sexps, n, .. } = &self.levels[0];
        let comment = self.src.comment_after(sexps.get(n.checked_sub(1)?)?.to)?;
        Some(self.src.column(comment))
    }

    fn loop_part(&self, level: &Level, kind: LoopType) -> i64 {
        let src = self.src;
        let base = src.column(level.open);
        if kind == LoopType::SimpleSplit {
            return base + SIMPLE_LOOP_INDENT;
        }
        base + 6
    }

    /// Past the next word and the blanks after it: the place, and its column unless the line ended.
    fn past_word(&self, mut position: usize) -> (usize, Option<i64>) {
        let src = self.src;
        while src.at(position).is_some_and(|c| !c.is_alphanumeric()) {
            position += 1;
        }
        while src.at(position).is_some_and(char::is_alphanumeric) {
            position += 1;
        }
        position = src.skip_blanks(position);
        let ended = matches!(src.at(position), None | Some('\n'));
        (position, (!ended).then(|| src.column(position)))
    }

    fn loop_macro(&self, level: &Level) -> i64 {
        const BODY: &[&str] = &["do", "finally", "initially"];
        const PREFIX: &[&str] = &["and", "else"];
        let src = self.src;
        let mut first_clause = self.past_word(level.open).0;
        if matches!(src.at(first_clause), None | Some('\n')) {
            let next_line = src.line_end(first_clause) + 1;
            if self.start <= src.line_end(next_line) {
                return src.column(level.open) + LOOP_CLAUSES_INDENT;
            }
            first_clause = src.skip_blanks(next_line);
        }
        let previous = src.sexp_start(&level.sexps[level.n - 1]);
        let mut default = src.column(first_clause);
        let mut clause = default + 2;
        let mut in_body = false;
        let body;
        if src.keyword(previous, BODY) {
            in_body = true;
            body = self.past_word(previous).1.unwrap_or_else(|| {
                let (line, keyword) = (
                    src.column(src.indentation_end(previous)),
                    src.column(previous),
                );
                if line != keyword {
                    line + 2
                } else {
                    keyword + LOOP_BODY_FORMS_INDENT
                }
            });
        } else {
            let mut q = src.indentation_end(previous).max(first_clause);
            while src.keyword(q, PREFIX) {
                let (past, column) = self.past_word(q);
                if column.is_none() {
                    q = src.indentation_end(q);
                    break;
                }
                q = past;
            }
            if src.at(q) == Some('(') {
                in_body = true;
                body = src.column(q);
            } else if src.keyword(q, BODY) {
                in_body = true;
                body = src.column(self.past_word(q).0);
            } else {
                if src.keyword(q, &["when", "unless", "if"]) || src.keyword(q, PREFIX) {
                    default = src.column(q) + 2;
                }
                clause = src.column(q) + 2;
                body = src.column(previous);
            }
        }
        match src.at(self.first) {
            Some('(') => return body,
            None | Some('\n' | ';') if in_body => return body,
            None | Some('\n') => return default,
            Some(';') => return self.trailing_comment().unwrap_or(default),
            _ => {}
        }
        // SLIME means FROM and TO here too, but its pattern matches them only with a parenthesis.
        const SUBCLAUSE: &[&str] = &[
            "up(from",
            "down(from",
            "(from",
            "below",
            "above",
            "in",
            "on",
            "=",
            "across",
            "being",
            "each",
            "of",
            "using",
            "symbol",
            "present-symbol",
            "external-symbol",
            "fixnum",
            "float",
            "t",
            "nil",
        ];
        if src.keyword(self.first, SUBCLAUSE) {
            return clause;
        }
        if src.keyword(self.first, &["and"]) {
            for line in (0..src.line_of(self.start)).rev() {
                if src.line_starts[line] <= first_clause {
                    break;
                }
                let mut q = src.skip_blanks(src.line_starts[line]);
                if src.column(q) < body && self.word_or_keyword(q) {
                    if src.keyword(q, &["else"]) {
                        q = self.past_word(q).0;
                    }
                    return src.column(q);
                }
            }
        }
        default
    }

    fn word_or_keyword(&self, position: usize) -> bool {
        let word = |i| self.src.at(i).is_some_and(char::is_alphanumeric);
        word(position)
            || (self.src.at(position) == Some(':') && word(position + 1))
            || (self.src.starts(position, "#:") && word(position + 2))
    }

    fn if_star(&self) -> i64 {
        let src = self.src;
        let level = &self.levels[0];
        // SLIME spells one of them "threnret", so THENRET is read as THEN.
        let keyword = |position| {
            ["threnret", "elseif", "then", "else"]
                .into_iter()
                .find(|w| src.starts(position, w))
        };
        let first_clause = self.past_word(level.open).0;
        let previous = src.sexp_start(&level.sexps[level.n - 1]);
        let q = src.indentation_end(previous).max(first_clause);
        let mut in_body = true;
        let body = if keyword(q).is_some() {
            src.column(self.past_word(q).0)
        } else if matches!(src.at(q), Some('\'' | '(')) || src.starts(q, "#'") {
            src.column(q)
        } else {
            in_body = false;
            src.column(previous)
        };
        if matches!(src.at(self.first), None | Some('\n' | ';')) {
            return if in_body {
                body
            } else {
                src.column(first_clause)
            };
        }
        match keyword(self.first) {
            Some(word) => 7 + src.column(level.open) - word.len() as i64,
            None => body,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LoopType {
    Simple,
    SimpleSplit,
    Extended,
    ExtendedSplit,
}

/// The name after a package and its colons.
fn unqualified(name: &str) -> Option<&str> {
    name.char_indices()
        .filter(|(_, c)| *c == ':')
        .map(|(i, _)| &name[i + 1..])
        .find(|rest| !rest.is_empty() && !rest.starts_with(':'))
}

/// The column for a new line broken at `position`: what is after it goes on that line.
pub fn new_line_column(dialect: Dialect, text: &[char], position: usize, specs: &Specs) -> usize {
    let mut broken = text[..position].to_vec();
    broken.push('\n');
    broken.extend_from_slice(&text[position..]);
    let column = Source::new(dialect, &broken).line_indent(specs, position + 1);
    column.unwrap_or(0).max(0) as usize
}

/// The lines that touch `range`, with their new indentation: the characters to
/// replace, from the first line's start to the last line's end, and the new text.
pub fn reindent(
    dialect: Dialect,
    text: &[char],
    range: Range<usize>,
    specs: &Specs,
) -> (Range<usize>, String) {
    let mut src = Source::new(dialect, text);
    let (first, last) = (src.line_of(range.start), src.line_of(range.end));
    let from = src.line_starts[first];
    let mut out = String::new();
    let mut to = from;
    for line in first..=last {
        let start = src.line_starts[line];
        to = src.line_end(start);
        let content = src.skip_blanks(start);
        let blank_line = text[start..to].iter().all(|&c| space(c));
        if line > first {
            out.push('\n');
        }
        if blank_line {
            src.given.insert(line, 0);
            continue;
        }
        match src.line_indent(specs, start) {
            Some(column) => {
                src.given.insert(line, column);
                out.extend(std::iter::repeat_n(' ', column.max(0) as usize));
                out.extend(&text[content..to]);
            }
            None => out.extend(&text[start..to]),
        }
    }
    (from..to, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reindented(dialect: Dialect, text: &str, specs: &Specs) -> String {
        let chars: Vec<char> = text.chars().collect();
        reindent(dialect, &chars, 0..chars.len(), specs).1
    }

    fn flat(text: &str) -> String {
        let lines: Vec<_> = text
            .split('\n')
            .map(|l| l.trim_start_matches([' ', '\t']))
            .collect();
        lines.join("\n")
    }

    /// SLIME's own cases, from its `slime-cl-indent-test.txt`: each form must come back
    /// after its indentation is taken away. Cases for options ZParen does not have are left out.
    #[test]
    fn indents_slimes_test_forms() {
        const DEFAULTS: &[(&str, &str)] = &[
            ("lisp-lambda-list-keyword-parameter-alignment", "nil"),
            ("lisp-lambda-list-keyword-alignment", "nil"),
            ("lisp-loop-indent-subclauses", "t"),
            ("lisp-loop-indent-forms-like-keywords", "nil"),
            ("lisp-align-keywords-in-calls", "t"),
            ("lisp-lambda-list-indentation", "t"),
            ("lisp-loop-indent-body-forms-relative-to-loop-start", "nil"),
            ("lisp-loop-clauses-indentation", "2"),
            ("lisp-loop-body-forms-indentation", "3"),
        ];
        let mut specs = Specs::default();
        specs.add(
            "complex-indent.1",
            &json!([
                [
                    "&whole",
                    4,
                    ["&whole", 1, 1, 1, 1, ["&whole", 1, 1], "&rest", 1],
                    "&body"
                ],
                "&body"
            ]),
        );
        specs.add(
            "complex-indent.2",
            &json!([4, ["&whole", 4, "&rest", 1], "&body"]),
        );
        specs.add("complex-indent.3", &json!([4, "&body"]));

        let corpus: Vec<char> =
            include_str!("../../../src/editor/fixtures/slime-cl-indent-test.txt")
                .chars()
                .collect();
        let (mut name, mut supported, mut ran) = (None, true, 0);
        for node in parse(Dialect::CommonLisp, &corpus) {
            let text: String = corpus[node.from..node.to].iter().collect();
            if node.kind == NodeKind::Comment {
                if let Some(test) = text.strip_prefix(";;; Test: ") {
                    (name, supported) = (Some(test.trim().to_string()), true);
                } else if let Some((key, value)) = text.trim_start_matches(';').split_once(':') {
                    // Emacs's comment settings do not change where forms go.
                    let (key, value) = (key.trim(), value.trim());
                    supported &= !key.starts_with("lisp-") || DEFAULTS.contains(&(key, value));
                }
            } else if let Some(name) = name.take()
                && supported
            {
                ran += 1;
                assert_eq!(
                    reindented(Dialect::CommonLisp, &flat(&text), &specs),
                    text,
                    "{name}"
                );
            }
        }
        assert_eq!(ran, 55);
    }

    #[test]
    fn indents_a_scheme_library_as_emacs_does() {
        let emacs = include_str!("../../../src/editor/fixtures/scheme-indent.scm");
        assert_eq!(
            reindented(Dialect::Scheme, &flat(emacs), &Specs::default()),
            emacs
        );
    }

    #[test]
    fn indents_schemes_and_rackets_own_forms() {
        for (dialect, text) in [
            (Dialect::Scheme, "(let loop ([i 0])\n  (loop i))"),
            (Dialect::Scheme, "(let\n    ([i 0])\n  (f i))"),
            (Dialect::Scheme, "(Define (f x)\n        x)"),
            (
                Dialect::Racket,
                "(for/fold ([acc 0])\n    ([x xs])\n  (+ acc x))",
            ),
        ] {
            assert_eq!(reindented(dialect, &flat(text), &Specs::default()), text);
        }
    }

    #[test]
    fn follows_what_lisp_says_about_a_macro() {
        let text = "(my-macro (a b)\n(c)\n(d))";
        let mut specs = Specs::default();
        let plain = reindented(Dialect::CommonLisp, text, &specs);
        assert_eq!(plain, "(my-macro (a b)\n          (c)\n          (d))");
        specs.add("MY-MACRO", &json!([4, "&body"]));
        let known = reindented(Dialect::CommonLisp, text, &specs);
        assert_eq!(known, "(my-macro (a b)\n  (c)\n  (d))");
    }

    #[test]
    fn keeps_strings_and_section_comments_and_empties_blank_lines() {
        let text = "(defun f ()\n\"One\n   two.\"\n   \n;; note\n;;; section\nt)";
        assert_eq!(
            reindented(Dialect::CommonLisp, text, &Specs::default()),
            "(defun f ()\n  \"One\n   two.\"\n\n  ;; note\n;;; section\n  t)"
        );
    }

    #[test]
    fn reindents_only_the_lines_asked_for() {
        let text: Vec<char> = "(a)\n(progn\n(b))\n(c\nd)".chars().collect();
        let form = 4..15;
        let (range, new) = reindent(Dialect::CommonLisp, &text, form, &Specs::default());
        assert_eq!((range, new.as_str()), (4..15, "(progn\n  (b))"));
    }

    #[test]
    fn finds_the_column_of_a_new_line() {
        let column = |text: &str| {
            let at = text.find('|').unwrap();
            let chars: Vec<char> = text.replace('|', "").chars().collect();
            new_line_column(Dialect::CommonLisp, &chars, at, &Specs::default())
        };
        assert_eq!(column("(defun foo (x)\n  (let ((y x))|"), 4);
        assert_eq!(column("(when (ready) |(go))"), 2);
        assert_eq!(column("(list 1|)"), 6);
        assert_eq!(column("(f)|"), 0);
        assert_eq!(column("(f \"a|b\")"), 0);
    }
}
