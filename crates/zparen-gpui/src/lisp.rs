//! Reads Lisp source as text: its tokens for coloring, its top-level forms,
//! and the package a place in it is read in. It never fails, since the text is
//! often half typed.

use std::ops::Range;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    CommonLisp,
    Scheme,
    Racket,
}

impl Dialect {
    /// The dialect of the file at `path`, or None when it is not Lisp.
    pub fn of(path: &Path) -> Option<Dialect> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "lisp" | "lsp" | "cl" | "asd" | "ros" | "ct" | "coal" => Some(Dialect::CommonLisp),
            "ss" | "sls" | "scm" | "sld" => Some(Dialect::Scheme),
            "rkt" => Some(Dialect::Racket),
            _ => None,
        }
    }

    /// The name an editor knows the dialect by.
    pub fn id(self) -> &'static str {
        match self {
            Dialect::CommonLisp => "common-lisp",
            Dialect::Scheme => "chez",
            Dialect::Racket => "racket",
        }
    }

    /// The Lisp that runs the dialect.
    pub fn lisp(self) -> &'static str {
        match self {
            Dialect::CommonLisp => "SBCL",
            Dialect::Scheme => "Chez Scheme",
            Dialect::Racket => "Racket",
        }
    }

    pub fn from_id(id: &str) -> Option<Dialect> {
        [Dialect::CommonLisp, Dialect::Scheme, Dialect::Racket]
            .into_iter()
            .find(|d| d.id() == id)
    }

    pub fn square_brackets(self) -> bool {
        self != Dialect::CommonLisp
    }

    fn delimiter(self, b: u8) -> bool {
        b.is_ascii_whitespace()
            || matches!(b, b'(' | b')' | b'"' | b';' | b'\'' | b'`' | b',')
            || (self.square_brackets() && matches!(b, b'[' | b']'))
    }

    fn special(self, name: &str) -> bool {
        match self {
            Dialect::CommonLisp => {
                CL_SPECIAL.contains(&name)
                    || ["with", "def", "do", "prog"]
                        .iter()
                        .any(|p| name.starts_with(p))
                    || ["case", "bind", "when", "unless"]
                        .iter()
                        .any(|s| name.ends_with(s))
            }
            _ => {
                SCHEME_SPECIAL.contains(&name)
                    || ["define", "with-", "call-with-", "for/"]
                        .iter()
                        .any(|p| name.starts_with(p))
            }
        }
    }

    fn constant(self, name: &str) -> bool {
        match self {
            Dialect::CommonLisp => {
                name.starts_with(':')
                    || name.eq_ignore_ascii_case("nil")
                    || name.eq_ignore_ascii_case("t")
            }
            _ => matches!(name, "#t" | "#f" | "#true" | "#false") || name.starts_with("#:"),
        }
    }
}

const CL_SPECIAL: &[&str] = &[
    "block",
    "let",
    "let*",
    "return-from",
    "catch",
    "load-time-value",
    "setq",
    "eval-when",
    "locally",
    "symbol-macrolet",
    "flet",
    "macrolet",
    "tagbody",
    "function",
    "multiple-value-call",
    "the",
    "go",
    "multiple-value-prog1",
    "throw",
    "if",
    "unwind-protect",
    "labels",
    "quote",
    "cond",
    "coalton-toplevel",
    "coalton",
    "declare",
    "match",
    "fn",
    "lisp",
    "rec",
    "for",
    "for*",
    "break",
    "continue",
    "return",
    "derive",
    "repr",
    "monomorphize",
    "specialize",
    "inline",
    "noinline",
    "handle",
    "protect",
    "resumable",
    "resume-to",
];

const SCHEME_SPECIAL: &[&str] = &[
    "lambda",
    "case-lambda",
    "let",
    "let*",
    "letrec",
    "letrec*",
    "let-values",
    "let*-values",
    "let-syntax",
    "letrec-syntax",
    "named-lambda",
    "if",
    "cond",
    "case",
    "and",
    "or",
    "when",
    "unless",
    "do",
    "begin",
    "set!",
    "quote",
    "quasiquote",
    "unquote",
    "unquote-splicing",
    "syntax",
    "quasisyntax",
    "syntax-rules",
    "syntax-case",
    "identifier-syntax",
    "guard",
    "parameterize",
    "fluid-let",
    "delay",
    "delay-force",
    "make-promise",
    "assert",
    "import",
    "export",
    "library",
    "module",
    "module+",
    "module*",
    "require",
    "provide",
    "match",
    "match*",
    "match-define",
    "match-lambda",
    "struct",
    "for",
    "for*",
    "unwind-protect",
    "dynamic-wind",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Comment,
    String,
    Char,
    Number,
    Keyword,
    /// Reader syntax such as `#+sbcl` or `#:name`.
    Meta,
    Symbol,
    /// The head of a special form or a macro with a body.
    Special,
    /// The name a definition defines.
    Definition,
    /// A parenthesis, by how many lists are around it.
    Paren(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: Kind,
}

/// A text as read. All positions are byte offsets.
#[derive(Debug, Default)]
pub struct Reading {
    pub tokens: Vec<Token>,
    /// The top-level forms, each with its quotes, in order.
    pub forms: Vec<Range<usize>>,
    /// Whether every list, string and comment ends.
    pub complete: bool,
}

/// A list being read.
struct List {
    /// Its first name, without a package and in lower case.
    head: String,
    /// The forms read in it so far.
    count: usize,
    /// Whether the list itself is a defined name, such as `(setf foo)`.
    names: bool,
}

/// A name without its package, as heads are compared.
fn bare(dialect: Dialect, name: &str) -> String {
    if dialect != Dialect::CommonLisp {
        return name.to_string();
    }
    let short = match name.rfind(':') {
        Some(i) if i > 0 && i + 1 < name.len() => &name[i + 1..],
        _ => name,
    };
    short.to_lowercase()
}

fn definer(head: &str) -> bool {
    head.starts_with("def")
}

fn number(name: &str) -> bool {
    let digits = name.strip_prefix(['+', '-']).unwrap_or(name);
    if let Some(rest) = name.strip_prefix('#') {
        return rest.starts_with(['b', 'o', 'x', 'B', 'O', 'X'])
            && rest.len() > 1
            && rest[1..]
                .chars()
                .all(|c| c.is_ascii_hexdigit() || "+-/".contains(c));
    }
    if !digits
        .trim_start_matches('.')
        .starts_with(|c: char| c.is_ascii_digit())
    {
        return false;
    }
    if let Some((a, b)) = digits.split_once('/') {
        return !b.is_empty() && a.chars().chain(b.chars()).all(|c| c.is_ascii_digit());
    }
    let mantissa = digits.trim_end_matches(|c: char| c.is_ascii_digit() || c == '+' || c == '-');
    let plain =
        |s: &str| s.chars().all(|c| c.is_ascii_digit() || c == '.') && s.matches('.').count() <= 1;
    // What is left ends in an exponent marker, as in 1.0d0, or the number is plain.
    plain(digits)
        || (mantissa.ends_with(['e', 's', 'f', 'd', 'l', 'E', 'S', 'F', 'D', 'L'])
            && mantissa.len() < digits.len()
            && plain(&mantissa[..mantissa.len() - 1]))
}

/// The end of the character that starts at `i`.
fn next_char(text: &str, i: usize) -> usize {
    i + text[i..].chars().next().map_or(0, char::len_utf8)
}

pub fn read(dialect: Dialect, text: &str) -> Reading {
    let b = text.as_bytes();
    let mut out = Reading {
        complete: true,
        ..Reading::default()
    };
    let mut lists: Vec<List> = Vec::new();
    // Where the top-level form being read starts, with its quotes.
    let mut form: Option<usize> = None;
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b';' {
            i = text[i..].find('\n').map_or(b.len(), |n| i + n);
            out.tokens.push(Token {
                range: start..i,
                kind: Kind::Comment,
            });
            continue;
        }
        if text[i..].starts_with("#|") {
            let mut depth = 1;
            i += 2;
            while depth > 0 && i < b.len() {
                let (nested, length) = match &b[i..] {
                    [b'#', b'|', ..] => (1, 2),
                    [b'|', b'#', ..] => (-1, 2),
                    _ => (0, 1),
                };
                depth += nested;
                i += length;
            }
            out.complete &= depth == 0;
            out.tokens.push(Token {
                range: start..i,
                kind: Kind::Comment,
            });
            continue;
        }
        if lists.is_empty() && form.is_none() && c != b')' {
            form = Some(start);
        }
        // Quotes belong to the form after them.
        if matches!(c, b'\'' | b'`' | b',') {
            i += if text[i..].starts_with(",@") { 2 } else { 1 };
            continue;
        }
        if matches!(&b[i..], [b'#', b'\'' | b'`' | b',' | b';', ..]) {
            i += 2;
            continue;
        }
        if c == b'('
            || (dialect.square_brackets() && c == b'[')
            || matches!(&b[i..], [b'#', b'(', ..])
        {
            i += if c == b'#' { 2 } else { 1 };
            out.tokens.push(Token {
                range: start..i,
                kind: Kind::Paren(lists.len()),
            });
            let names = lists
                .last()
                .is_some_and(|l| l.count == 1 && definer(&l.head));
            lists.push(List {
                head: String::new(),
                count: 0,
                names,
            });
            continue;
        }
        if c == b')' || (dialect.square_brackets() && c == b']') {
            i += 1;
            let closed = lists.pop();
            out.tokens.push(Token {
                range: start..i,
                kind: Kind::Paren(lists.len()),
            });
            if closed.is_some() {
                finish(&mut lists, &mut form, &mut out, i);
            }
            continue;
        }
        if c == b'"' {
            i += 1;
            let mut ended = false;
            while i < b.len() && !ended {
                ended = b[i] == b'"';
                i = if b[i] == b'\\' && i + 1 < b.len() {
                    next_char(text, i + 1)
                } else {
                    i + 1
                };
            }
            out.complete &= ended;
            out.tokens.push(Token {
                range: start..i,
                kind: Kind::String,
            });
            finish(&mut lists, &mut form, &mut out, i);
            continue;
        }
        let character = text[i..].starts_with("#\\");
        if character {
            i += 2;
            if i < b.len() {
                i = next_char(text, i);
            }
        }
        let mut quoted = false;
        while i < b.len() && (quoted || !dialect.delimiter(b[i])) {
            quoted ^= b[i] == b'|';
            i = if b[i] == b'\\' && !character && i + 1 < b.len() {
                next_char(text, i + 1)
            } else {
                i + 1
            };
        }
        out.complete &= !quoted;
        let name = &text[start..i];
        // `#+feature` reads the form after it only on some Lisps; it is not a form itself.
        if dialect == Dialect::CommonLisp && (name.starts_with("#+") || name.starts_with("#-")) {
            out.tokens.push(Token {
                range: start..i,
                kind: Kind::Meta,
            });
            continue;
        }
        let mut kind = if character {
            Kind::Char
        } else if number(name) {
            Kind::Number
        } else if dialect.constant(name) {
            Kind::Keyword
        } else if name.starts_with('#') {
            Kind::Meta
        } else {
            Kind::Symbol
        };
        // `#S(…)` and `#1=(…)` are read with the list after them.
        if kind == Kind::Meta && matches!(b.get(i), Some(b'(' | b'"')) {
            out.tokens.push(Token {
                range: start..i,
                kind,
            });
            continue;
        }
        if let Some(list) = lists.last_mut() {
            let first = list.count == 0;
            if first {
                list.head = bare(dialect, name);
            }
            if kind == Kind::Symbol {
                if (list.names && (first || (list.count == 1 && list.head == "setf")))
                    || (list.count == 1 && definer(&list.head))
                {
                    kind = Kind::Definition;
                } else if first && dialect.special(&list.head) {
                    kind = Kind::Special;
                }
            }
        }
        out.tokens.push(Token {
            range: start..i,
            kind,
        });
        finish(&mut lists, &mut form, &mut out, i);
    }
    out.complete &= lists.is_empty() && form.is_none();
    if let Some(start) = form {
        out.forms.push(start..text.trim_end().len().max(start));
    }
    out
}

/// Counts a form that ends at `end` in the list around it, or as a top-level form.
fn finish(lists: &mut [List], form: &mut Option<usize>, out: &mut Reading, end: usize) {
    match lists.last_mut() {
        Some(list) => list.count += 1,
        None => out.forms.extend(form.take().map(|start| start..end)),
    }
}

impl Reading {
    /// The top-level form at `offset`, or the last one before it.
    pub fn form_at(&self, offset: usize) -> Option<Range<usize>> {
        self.forms
            .iter()
            .take_while(|f| f.start <= offset)
            .last()
            .cloned()
    }

    /// The name or keyword that touches `offset`.
    pub fn name_at(&self, offset: usize) -> Option<Range<usize>> {
        let named = |k| {
            matches!(
                k,
                Kind::Symbol | Kind::Special | Kind::Definition | Kind::Keyword
            )
        };
        self.tokens
            .iter()
            .find(|t| t.range.start <= offset && offset <= t.range.end && named(t.kind))
            .map(|t| t.range.clone())
    }

    pub fn in_text(&self, offset: usize) -> bool {
        self.tokens.iter().any(|t| {
            matches!(t.kind, Kind::Comment | Kind::String)
                && t.range.start < offset
                && offset < t.range.end
        })
    }
}

pub const USER_PACKAGE: &str = "COMMON-LISP-USER";

/// The package the last `in-package` before `offset` names.
pub fn package_at(text: &str, reading: &Reading, offset: usize) -> String {
    named_package(text, reading, offset).unwrap_or_else(|| USER_PACKAGE.into())
}

/// The package the text itself puts `offset` in, or None when it names none before there.
pub fn named_package(text: &str, reading: &Reading, offset: usize) -> Option<String> {
    let parts = |form: &Range<usize>| {
        let inner = text[form.clone()].strip_prefix('(')?.strip_suffix(')')?;
        let (head, rest) = inner.trim().split_once(char::is_whitespace)?;
        Some((bare(Dialect::CommonLisp, head), rest.trim()))
    };
    let named = |name: &str| {
        name.trim_start_matches(['#', ':', '\''])
            .trim_matches('"')
            .to_uppercase()
    };
    let last = reading
        .forms
        .iter()
        .take_while(|f| f.start < offset)
        .filter_map(parts)
        .filter(|(head, _)| head == "in-package")
        .last();
    if let Some((_, name)) = last {
        return Some(named(name));
    }
    // A file in Coalton's own syntax starts with a form that names its package.
    let (head, rest) = parts(reading.forms.first()?)?;
    let name = rest.split(char::is_whitespace).next()?;
    (head == "package").then(|| named(name))
}

/// Lisp counts characters where the editor counts bytes.
pub fn char_offset(text: &str, byte: usize) -> i64 {
    text[..byte].chars().count() as i64
}

pub fn byte_offset(text: &str, chars: i64) -> usize {
    text.char_indices()
        .nth(chars.max(0) as usize)
        .map_or(text.len(), |(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(dialect: Dialect, text: &str) -> Vec<(&str, Kind)> {
        read(dialect, text)
            .tokens
            .into_iter()
            .map(|t| (&text[t.range], t.kind))
            .collect()
    }

    fn forms(text: &str) -> Vec<&str> {
        read(Dialect::CommonLisp, text)
            .forms
            .into_iter()
            .map(|f| &text[f])
            .collect()
    }

    #[test]
    fn colors_a_definition() {
        assert_eq!(
            kinds(Dialect::CommonLisp, "(defun add (x) (+ x 1.5d0 :k)) ; sum"),
            [
                ("(", Kind::Paren(0)),
                ("defun", Kind::Special),
                ("add", Kind::Definition),
                ("(", Kind::Paren(1)),
                ("x", Kind::Symbol),
                (")", Kind::Paren(1)),
                ("(", Kind::Paren(1)),
                ("+", Kind::Symbol),
                ("x", Kind::Symbol),
                ("1.5d0", Kind::Number),
                (":k", Kind::Keyword),
                (")", Kind::Paren(1)),
                (")", Kind::Paren(0)),
                ("; sum", Kind::Comment),
            ]
        );
    }

    #[test]
    fn colors_the_names_that_setf_and_scheme_definitions_define() {
        let named = |d, text| {
            kinds(d, text)
                .into_iter()
                .filter(|(_, k)| *k == Kind::Definition)
                .map(|(t, _)| t.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            named(Dialect::CommonLisp, "(defun (setf area) (v s) v)"),
            ["setf", "area"]
        );
        assert_eq!(
            named(Dialect::Scheme, "(define (square x) (* x x))"),
            ["square"]
        );
        assert_eq!(named(Dialect::Racket, "(define [cube x] x)"), ["cube"]);
    }

    #[test]
    fn numbers_and_names_that_look_like_them() {
        let is = |text| kinds(Dialect::CommonLisp, text)[0].1;
        for n in ["42", "-1", "3/4", "1.", ".5", "1e10", "2.5d-3", "#xFF"] {
            assert_eq!(is(n), Kind::Number, "{n}");
        }
        for n in ["1+", "-", "+", "...", "a1", "1/x"] {
            assert_eq!(is(n), Kind::Symbol, "{n}");
        }
    }

    #[test]
    fn parens_in_strings_comments_characters_and_bars_are_not_lists() {
        assert_eq!(
            forms("(a \")\" #\\) #\\( |)| #| ) #| ( |# |# ; )\n b) (c)").len(),
            2
        );
        assert!(read(Dialect::CommonLisp, "(a #\\))").complete);
    }

    #[test]
    fn forms_keep_their_quotes_and_survive_stray_parens() {
        assert_eq!(forms("'(a b) #'car ) x"), ["'(a b)", "#'car", "x"]);
        assert_eq!(
            forms("#+sbcl (a) #S(p :x 1) #(1 2)"),
            ["#+sbcl (a)", "#S(p :x 1)", "#(1 2)"]
        );
        assert_eq!(forms("(open (b)\n"), ["(open (b)"]);
    }

    #[test]
    fn knows_when_input_is_complete() {
        let complete = |text| read(Dialect::CommonLisp, text).complete;
        assert!(complete("(+ 1 2)") && complete("x") && complete("") && complete("; note"));
        assert!(
            !complete("(+ 1")
                && !complete("\"abc")
                && !complete("#| x")
                && !complete("'")
                && !complete("|a")
        );
    }

    #[test]
    fn finds_the_form_and_name_at_a_place() {
        let text = "(one)\n\n(two λx)\n";
        let r = read(Dialect::CommonLisp, text);
        assert_eq!(&text[r.form_at(1).unwrap()], "(one)");
        assert_eq!(&text[r.form_at(6).unwrap()], "(one)");
        assert_eq!(&text[r.form_at(9).unwrap()], "(two λx)");
        assert_eq!(&text[r.name_at(12).unwrap()], "λx");
        assert_eq!(r.name_at(0), None);
    }

    #[test]
    fn finds_the_package_of_a_place() {
        let text = "(car x)\n(in-package :app)\n(cl:in-package \"Other\")\n; (in-package :no)\n(f)";
        let r = read(Dialect::CommonLisp, text);
        let at = |needle: &str| package_at(text, &r, text.find(needle).unwrap());
        assert_eq!(at("(car"), USER_PACKAGE);
        assert_eq!(at("(cl:in"), "APP");
        assert_eq!(at("(f)"), "OTHER");
    }

    #[test]
    fn offsets_count_characters() {
        let text = "λ(x)";
        assert_eq!(char_offset(text, 2), 1);
        assert_eq!(byte_offset(text, 1), 2);
        assert_eq!(byte_offset(text, 99), text.len());
    }

    #[test]
    fn never_fails_on_cut_text() {
        let text = "(defun f (λ) #| c |# \"s\\\"\" #\\( |a b| `(,@x #'y #+z 1)) #\\λ";
        for (i, _) in text.char_indices() {
            for d in [Dialect::CommonLisp, Dialect::Scheme, Dialect::Racket] {
                read(d, &text[..i]);
                read(d, &text[i..]);
            }
        }
    }
}
