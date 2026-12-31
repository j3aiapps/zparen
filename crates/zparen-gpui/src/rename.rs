//! What a rename changes. A local name is renamed in the form that binds it. A global one is
//! renamed in the project's files, after Lisp reads every token that could name it.
//! It is the web UI's `src/lisp/rename.ts` and `src/lisp/globalRename.ts`.

use crate::lisp::{self, Dialect};
use crate::scope::{self, Fixed};
use crate::tree::{Node, NodeKind, Text, forms, parse, path_at};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use zparen_core::search::LineMatch;

/// What the name at a place is. Positions count characters.
pub enum Target {
    Local(Local),
    /// No form here binds the token, so it can be a global name.
    Global(Range<usize>),
    /// Why it cannot be renamed.
    Refused(String),
}

/// A local variable or function, with every use of it.
pub struct Local {
    /// The name in lower case.
    name: String,
    /// The use that was asked about.
    pub at: Range<usize>,
    uses: Vec<Range<usize>>,
    /// The form that binds it.
    owner: Rc<Node>,
}

/// Whether a node is data, and how many backquotes around it are open.
#[derive(Clone, Copy, Default)]
struct Quoting {
    depth: usize,
    data: bool,
}

impl Quoting {
    /// The quoting after a node's reader prefixes.
    fn after(mut self, prefix: &str) -> Self {
        let mut chars = prefix.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '#' if chars.peek() == Some(&'\'') => {
                    chars.next();
                }
                '\'' => self.data = true,
                '`' => {
                    self.depth += 1;
                    self.data = true;
                }
                // A comma reads its form, even after a quote, as in `(list ',x).
                ',' if self.depth > 0 => {
                    self.data = self.depth > 1;
                    self.depth -= 1;
                }
                _ => {}
            }
        }
        self
    }
}

/// Collects the atoms that the evaluator reads, not quoted data.
fn code_atoms(text: &Text, nodes: &[Rc<Node>], outer: Quoting, out: &mut Vec<Rc<Node>>) {
    for node in nodes {
        let mut quoting = outer.after(&text.slice(node.from, node.start));
        match node.kind {
            NodeKind::List => {
                // `#(` starts a vector, which is data.
                quoting.data |= text.chars[node.start] == '#';
                code_atoms(text, &node.children, quoting, out);
            }
            NodeKind::Atom if !quoting.data => out.push(node.clone()),
            _ => {}
        }
    }
}

fn code_in(text: &Text, node: &Rc<Node>) -> Vec<Rc<Node>> {
    let mut atoms = Vec::new();
    code_atoms(
        text,
        std::slice::from_ref(node),
        Quoting::default(),
        &mut atoms,
    );
    atoms
}

/// The name at `position`, and what renaming it would change.
pub fn target(dialect: Dialect, text: &Text, position: usize) -> Target {
    let roots = parse(dialect, &text.chars);
    let path = path_at(&roots, position);
    let named = path
        .last()
        .and_then(|at| Some((*at, scope::symbol_name(text, at)?)));
    let Some((at, name)) = named else {
        return Target::Refused("Put the cursor on a symbol to rename it.".into());
    };
    let Some(found) = scope::binding_of(text, &path) else {
        return Target::Global(at.start..at.to);
    };
    match found.fixed {
        Some(Fixed::Keyword) => {
            return Target::Refused(format!(
                "{name} is a &key parameter. Its name is also the keyword callers pass, so renaming it would change how they call."
            ));
        }
        Some(Fixed::Slot) => {
            return Target::Refused(format!(
                "{name} is a slot name in WITH-SLOTS. Renaming it would read a different slot."
            ));
        }
        None => {}
    }
    // Lisp keeps functions and variables apart. The bindings here do not.
    if scope::binds(text, path[0], &name, !found.function) {
        return Target::Refused(format!(
            "{name} names both a local function and a variable in this form, so ZParen cannot tell its uses apart."
        ));
    }
    let same = |n: &Rc<Node>| {
        scope::symbol_name(text, n).as_ref() == Some(&name)
            && scope::binding_of(text, &path_at(&roots, n.start))
                .is_some_and(|b| Rc::ptr_eq(&b.node, &found.node))
    };
    let uses = code_in(text, &found.owner)
        .iter()
        .filter(|n| same(n))
        .map(|n| n.start..n.to)
        .collect();
    Target::Local(Local {
        name,
        at: at.start..at.to,
        uses,
        owner: found.owner,
    })
}

impl Local {
    /// The places to put `new` in, or why it cannot be the name. No places when it is the same name.
    pub fn renamed(&self, text: &Text, new: &str) -> Result<&[Range<usize>], String> {
        if let Some(why) = bad_name(new) {
            return Err(why);
        }
        let lower = new.to_lowercase();
        if lower == self.name {
            return Ok(&[]);
        }
        // The renamed binding would capture a use of the new name, or the other way around.
        let taken = code_in(text, &self.owner)
            .iter()
            .any(|n| scope::symbol_name(text, n).as_ref() == Some(&lower));
        if taken {
            return Err(format!(
                "{new} is already used in this form. Renaming to it could change which binding a symbol means."
            ));
        }
        Ok(&self.uses)
    }

    /// The form that binds the name, with its reader prefixes.
    pub fn owner(&self) -> Range<usize> {
        self.owner.from..self.owner.to
    }
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn number(name: &str) -> bool {
    let sign = ['+', '-'];
    let body = name.strip_prefix(sign).unwrap_or(name);
    if let Some((over, under)) = body.split_once('/') {
        return digits(over) && digits(under);
    }
    let marker = |c: char| "edfsl".contains(c.to_ascii_lowercase());
    let (value, exponent) = match body.split_once(marker) {
        Some((value, exponent)) => (value, Some(exponent)),
        None => (body, None),
    };
    digits(&value.replacen('.', "", 1))
        && exponent.is_none_or(|e| digits(e.strip_prefix(sign).unwrap_or(e)))
}

/// Why `name` cannot be a new name.
pub fn bad_name(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("Type a name.".into());
    }
    if name.contains(|c: char| c.is_whitespace() || "()'\"`,;|\\#:".contains(c)) {
        return Some("A name cannot hold spaces or any of ( ) ' \" ` , ; | \\ # :".into());
    }
    if number(name) || name == "." {
        return Some(format!("{name} reads as a number, not a symbol."));
    }
    let keyword = name.starts_with('&');
    keyword.then(|| "Names starting with & are lambda list keywords.".into())
}

/// `text` with `new` in each of `places`, which are bytes in order.
pub fn replaced(text: &str, places: &[Range<usize>], new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for place in places {
        out.push_str(&text[done..place.start]);
        out.push_str(new);
        done = place.end;
    }
    out + &text[done..]
}

/// Where a cursor at `at` goes. One in a renamed place stays in the name.
pub fn follow(places: &[Range<usize>], new: &str, at: usize) -> usize {
    let mut moved = at;
    for place in places.iter().filter(|p| p.start < at) {
        if at < place.end {
            let into = at - place.start;
            return moved - into + new.floor_char_boundary(into);
        }
        moved = moved + new.len() - (place.end - place.start);
    }
    moved
}

/// A token that could name a global symbol.
#[derive(Debug, PartialEq)]
pub struct Candidate {
    /// The name's bytes, after any package prefix or `#:`. A rename replaces these.
    pub range: Range<usize>,
    pub token: String,
    pub package: String,
    /// In a DEFPACKAGE clause a token is a name to look up in the package. Elsewhere it is code read in it.
    pub designator: bool,
}

/// DEFPACKAGE clauses with names of the package itself.
const OWN: [&str; 4] = ["export", "shadow", "intern", "reexport"];
/// Clauses that name a package first, and then symbols from it.
const FROM: [&str; 2] = ["import-from", "shadowing-import-from"];

struct Finder<'a> {
    source: &'a str,
    text: Text,
    reading: lisp::Reading,
    /// The package of a file that names none.
    default: &'static str,
    want: String,
    out: Vec<Candidate>,
}

impl Finder<'_> {
    fn atom(&self, node: Option<&Rc<Node>>) -> Option<String> {
        let node = node.filter(|n| n.kind == NodeKind::Atom)?;
        Some(self.text.slice(node.start, node.to))
    }

    /// A clause's name without its `:` or `#:`.
    fn clause(&self, node: Option<&Rc<Node>>) -> Option<String> {
        let name = self.atom(node)?.to_lowercase();
        let bare = name.strip_prefix('#').unwrap_or(&name).strip_prefix(':')?;
        Some(bare.to_string())
    }

    /// A package as a DEFPACKAGE names it: `#:foo`, `:foo`, `foo` or `"FOO"`.
    fn package(&self, node: Option<&Rc<Node>>) -> Option<String> {
        let node = node?;
        let raw = self.text.slice(node.start, node.to);
        match node.kind {
            NodeKind::String => Some(raw.trim_matches('"').to_string()),
            NodeKind::Atom => {
                let name = raw.strip_prefix('#').unwrap_or(&raw);
                Some(name.strip_prefix(':').unwrap_or(name).to_uppercase())
            }
            _ => None,
        }
    }

    /// Takes the token if its name is the wanted one. `package` is None for code.
    fn add(&mut self, node: &Rc<Node>, package: Option<&str>) {
        let token = self.text.slice(node.start, node.to);
        if token.contains(['|', '\\']) {
            return;
        }
        let name = token.rfind(':').map_or(0, |i| i + 1);
        if token[name..].to_lowercase() != self.want {
            return;
        }
        let start = self.text.byte_of(node.start);
        self.out.push(Candidate {
            range: start + name..start + token.len(),
            package: package.map(String::from).unwrap_or_else(|| {
                lisp::named_package(self.source, &self.reading, start)
                    .unwrap_or_else(|| self.default.into())
            }),
            designator: package.is_some(),
            token,
        });
    }

    fn define_package(&mut self, parts: &[&Rc<Node>]) {
        let defined = self.package(parts.get(1).copied());
        for clause in parts.iter().skip(2).filter(|n| n.kind == NodeKind::List) {
            let inside = forms(&clause.children);
            let Some(kind) = self.clause(inside.first().copied()) else {
                continue;
            };
            let (package, names) = if OWN.contains(&kind.as_str()) {
                (defined.clone(), inside.get(1..))
            } else if FROM.contains(&kind.as_str()) {
                (self.package(inside.get(1).copied()), inside.get(2..))
            } else {
                continue;
            };
            let Some(package) = package else { continue };
            for name in names.unwrap_or_default() {
                if name.kind == NodeKind::Atom {
                    self.add(name, Some(&package));
                }
            }
        }
    }

    fn walk(&mut self, nodes: &[Rc<Node>]) {
        for node in nodes {
            match node.kind {
                NodeKind::Atom => {
                    // Outside DEFPACKAGE these are other symbols.
                    let token = self.text.slice(node.start, node.to);
                    if !token.starts_with(':') && !token.starts_with("#:") {
                        self.add(node, None);
                    }
                }
                NodeKind::List => {
                    let parts = forms(&node.children);
                    let head = self.atom(parts.first().copied()).unwrap_or_default();
                    let head = head.to_lowercase();
                    let (from, name) = head.split_once(':').unwrap_or(("", &head));
                    match (from, name) {
                        ("" | "cl" | "common-lisp" | "uiop" | "uiop/package", "defpackage")
                        | ("" | "cl" | "common-lisp" | "uiop" | "uiop/package", "define-package") => {
                            self.define_package(&parts)
                        }
                        // It names a package, not a symbol.
                        ("" | "cl" | "common-lisp", "in-package") => {}
                        _ => self.walk(&node.children),
                    }
                }
                _ => {}
            }
        }
    }
}

/// Every token of the file whose name, in any case, is `name`.
pub fn candidates(path: &Path, source: &str, name: &str) -> Vec<Candidate> {
    let dialect = Dialect::of(path).unwrap_or(Dialect::CommonLisp);
    let system = path.extension().is_some_and(|e| e == "asd");
    let mut finder = Finder {
        source,
        text: Text::new(source),
        reading: lisp::read(dialect, source),
        default: if system {
            "ASDF-USER"
        } else {
            lisp::USER_PACKAGE
        },
        want: name.to_lowercase(),
        out: Vec::new(),
    };
    let roots = parse(dialect, &finder.text.chars);
    finder.walk(&roots);
    finder.out
}

/// A rename across the project, for the user to look over.
pub struct Plan {
    pub symbol: String,
    pub new: String,
    /// The search stopped early, so some uses can be missing.
    pub truncated: bool,
    pub files: Vec<PlanFile>,
}

pub struct PlanFile {
    pub path: String,
    /// The text the places are in. The file must still have it when the rename is made.
    pub text: String,
    pub spots: Vec<Spot>,
}

pub struct Spot {
    range: Range<usize>,
    pub line: LineMatch,
    /// Lisp read it as the symbol. For any other place Lisp could not tell.
    pub sure: bool,
    pub checked: bool,
}

impl Spot {
    pub fn new(text: &str, range: Range<usize>, sure: bool) -> Self {
        let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let line = text[start..].lines().next().unwrap_or_default();
        let column = text[start..range.start].chars().count();
        let end = column + text[range.clone()].chars().count();
        Self {
            line: LineMatch {
                line: text[..start].matches('\n').count() as u64 + 1,
                text: line.to_string(),
                spans: vec![(column, end)],
            },
            range,
            sure,
            checked: sure,
        }
    }
}

impl PlanFile {
    fn change(&self, new: &str) -> Option<Change> {
        let ticked = self.spots.iter().filter(|s| s.checked);
        let places: Vec<_> = ticked.map(|s| s.range.clone()).collect();
        (!places.is_empty()).then(|| Change {
            path: self.path.clone(),
            before: self.text.clone(),
            after: replaced(&self.text, &places, new),
            places,
            new: new.into(),
        })
    }
}

/// A file to write: what it must have now, and what it then gets.
pub struct Change {
    pub path: String,
    pub before: String,
    pub after: String,
    /// The bytes of `before` that become `new`.
    pub places: Vec<Range<usize>>,
    pub new: String,
}

impl Plan {
    /// How many places are ticked, and in how many files.
    pub fn ticked(&self) -> (usize, usize) {
        let counts = self.files.iter().map(|f| {
            let ticked = f.spots.iter().filter(|s| s.checked);
            ticked.count()
        });
        counts.fold((0, 0), |(places, files), n| {
            (places + n, files + usize::from(n > 0))
        })
    }

    pub fn changes(&self) -> Vec<Change> {
        let change = |file: &PlanFile| file.change(&self.new);
        self.files.iter().filter_map(change).collect()
    }
}

/// `1 place`, `2 places`.
pub fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::{Plan, PlanFile, Spot, Target, candidates, follow, replaced, target};
    use crate::lisp::Dialect;
    use crate::tree::Text;
    use std::path::Path;

    /// `source` with the symbol at `|` renamed to `new`, or why not.
    fn rename(source: &str, new: &str) -> String {
        let at = source.find('|').unwrap();
        let at = source[..at].chars().count();
        let source = source.replacen('|', "", 1);
        let text = Text::new(&source);
        let local = match target(Dialect::CommonLisp, &text, at) {
            Target::Local(local) => local,
            Target::Global(range) => {
                return format!("global {}", text.slice(range.start, range.end));
            }
            Target::Refused(why) => return format!("refused: {why}"),
        };
        match local.renamed(&text, new) {
            Ok(places) => {
                let bytes = |p: &std::ops::Range<usize>| text.byte_of(p.start)..text.byte_of(p.end);
                replaced(&source, &places.iter().map(bytes).collect::<Vec<_>>(), new)
            }
            Err(why) => format!("refused: {why}"),
        }
    }

    #[test]
    fn renames_a_parameter_and_its_uses_from_any_of_them() {
        let want = "(defun f (n y) (+ n y (* n 2)))";
        assert_eq!(rename("(defun f (|x y) (+ x y (* x 2)))", "n"), want);
        assert_eq!(rename("(defun f (x y) (+ |x y (* x 2)))", "n"), want);
        assert_eq!(rename("(defun é (|x) x)", "ñ"), "(defun é (ñ) ñ)");
    }

    #[test]
    fn leaves_other_bindings_of_the_name_alone() {
        assert_eq!(
            rename("(let ((|x 1)) (list x (let ((x 2)) x) x))", "a"),
            "(let ((a 1)) (list a (let ((x 2)) x) a))"
        );
        assert_eq!(
            rename("(let ((x 1)) (list x (let ((|x 2)) x) x))", "a"),
            "(let ((x 1)) (list x (let ((a 2)) a) x))"
        );
        assert_eq!(
            rename("(defun f (|x) (let ((x (1+ x))) x))", "n"),
            "(defun f (n) (let ((x (1+ n))) x))"
        );
        assert_eq!(
            rename("(defun f (|x) x) (defun g (x) x)", "n"),
            "(defun f (n) n) (defun g (x) x)"
        );
    }

    #[test]
    fn renames_code_and_not_data() {
        assert_eq!(
            rename("(defun f (|x) (list 'x :x \"x\" #(x) x))", "n"),
            "(defun f (n) (list 'x :x \"x\" #(x) n))"
        );
        assert_eq!(
            rename("(defmacro m (|x) `(list x ,x ',x))", "n"),
            "(defmacro m (n) `(list x ,n ',n))"
        );
    }

    #[test]
    fn renames_local_functions_and_loop_variables() {
        assert_eq!(
            rename("(labels ((|walk (n) (walk n))) (walk 1) #'walk)", "visit"),
            "(labels ((visit (n) (visit n))) (visit 1) #'visit)"
        );
        assert_eq!(
            rename("(loop for |k in ks collect k)", "key"),
            "(loop for key in ks collect key)"
        );
        assert_eq!(
            rename("(dolist (|i is) (print i))", "item"),
            "(dolist (item is) (print item))"
        );
        assert_eq!(
            rename("(destructuring-bind (a |b) l (list a b))", "c"),
            "(destructuring-bind (a c) l (list a c))"
        );
    }

    #[test]
    fn refuses_what_could_change_the_code() {
        let refused = |source: &str, new: &str, why: &str| {
            let got = rename(source, new);
            assert!(
                got.starts_with(&format!("refused: {why}")),
                "{source}: {got}"
            );
        };
        refused("(defun f (|x y) (+ x y))", "y", "y is already used");
        refused("(defun f (|x) (+ x *l*))", "*L*", "*L* is already used");
        refused("(defun f (&key |size) size)", "n", "size is a &key");
        refused("(flet ((f (&key |x) x)) (f :x 1))", "n", "x is a &key");
        refused("(with-slots (|width) box width)", "w", "width is a slot");
        refused(
            "(flet ((f () 1)) (let ((|f 2)) (+ f (f))))",
            "g",
            "f names both",
        );
        refused("(defun f (x) \"a|b\")", "g", "Put the cursor on a symbol");
        for (name, why) in [
            ("a b", "A name cannot hold"),
            ("12", "12 reads as a number"),
            ("-1/2", "-1/2 reads as a number"),
            ("1.5e-3", "1.5e-3 reads as a number"),
            (".5", ".5 reads as a number"),
            (".", ". reads as a number"),
            ("&rest", "Names starting with &"),
            ("", "Type a name."),
        ] {
            refused("(defun f (|x) x)", name, why);
        }
        for name in ["1+", "-", "e5", "1/x", "x1"] {
            assert_eq!(
                rename("(defun f (|x) x)", name),
                format!("(defun f ({name}) {name})")
            );
        }
    }

    #[test]
    fn renames_a_variable_with_its_own_keyword() {
        assert_eq!(
            rename("(defun f (&key ((:size |size))) size)", "n"),
            "(defun f (&key ((:size n))) n)"
        );
        assert_eq!(
            rename("(with-slots ((|w width)) box w)", "x"),
            "(with-slots ((x width)) box x)"
        );
    }

    #[test]
    fn a_name_that_nothing_here_binds_is_global() {
        assert_eq!(rename("(defun f (x) (a:|print x))", "p"), "global a:print");
        assert_eq!(rename("(defun f (|x) x)", "X"), "(defun f (x) x)");
    }

    fn found(source: &str, path: &str) -> Vec<String> {
        candidates(Path::new(path), source, "area")
            .into_iter()
            .map(|c| {
                assert_eq!(source[c.range].to_lowercase(), "area");
                let kind = if c.designator { "name" } else { "code" };
                format!("{kind} {} {}", c.package, c.token)
            })
            .collect()
    }

    #[test]
    fn code_is_read_in_the_package_there() {
        let source = "(in-package #:shapes) ; é\n(defun area (s) s)\n(list 'AREA #'area shapes::area (area-of x))\n(in-package #:client)\n(shapes:area 1)";
        assert_eq!(
            found(source, "/p/a.lisp"),
            [
                "code SHAPES area",
                "code SHAPES AREA",
                "code SHAPES area",
                "code SHAPES shapes::area",
                "code CLIENT shapes:area",
            ]
        );
        assert_eq!(found("(area)", "/p/a.lisp"), ["code COMMON-LISP-USER area"]);
        assert_eq!(found("(area)", "/p/a.asd"), ["code ASDF-USER area"]);
        assert_eq!(
            found("(package shapes)\n(area)", "/p/a.coal"),
            ["code SHAPES area"]
        );
    }

    #[test]
    fn names_in_defpackage_are_names_in_their_package() {
        let source = "(defpackage #:shapes (:use #:cl) (:export #:area :perimeter))\n(uiop:define-package :client (:import-from \"SHAPES\" #:area) (:shadow area) (:nicknames area))";
        assert_eq!(
            found(source, "/p/a.lisp"),
            [
                "name SHAPES #:area",
                "name SHAPES #:area",
                "name CLIENT area"
            ]
        );
        for odd in [
            "(defpackage)",
            "(defpackage a (:import-from))",
            "(defpackage a ())",
        ] {
            assert!(found(odd, "/p/a.lisp").is_empty());
        }
    }

    #[test]
    fn other_tokens_are_no_candidates() {
        let source = "(f :area \"area\" #:area |area|) ; area\n(in-package area)";
        assert!(found(source, "/p/a.lisp").is_empty());
    }

    #[test]
    fn a_plan_writes_only_the_ticked_places() {
        let text = "(é area)\n(area area)";
        let spot = |from: usize, sure| Spot::new(text, from..from + 4, sure);
        let mut plan = Plan {
            symbol: "S::AREA".into(),
            new: "size".into(),
            truncated: false,
            files: vec![PlanFile {
                path: "/p/a.lisp".into(),
                text: text.into(),
                spots: vec![spot(4, true), spot(11, false), spot(16, true)],
            }],
        };
        let line = &plan.files[0].spots[2].line;
        assert_eq!((line.line, line.spans[0]), (2, (6, 10)));
        assert_eq!(plan.files[0].spots[0].line.spans[0], (3, 7));
        assert_eq!(plan.ticked(), (2, 1));
        assert_eq!(plan.changes()[0].after, "(é size)\n(area size)");
        for spot in &mut plan.files[0].spots {
            spot.checked = false;
        }
        assert_eq!((plan.ticked(), plan.changes().len()), ((0, 0), 0));
    }

    #[test]
    fn the_cursor_stays_in_the_name() {
        let (source, places) = ("(f xx (g xx) é)", [3..5, 9..11]);
        let new = "λong";
        let after = replaced(source, &places, new);
        let at = |cursor| &after[follow(&places, new, cursor)..];
        assert_eq!(after, "(f λong (g λong) é)");
        assert_eq!(at(0), after);
        assert_eq!(at(3), "λong (g λong) é)");
        assert_eq!(at(9), "λong) é)");
        assert_eq!(at(11), ") é)");
        assert_eq!(at(12), " é)");
        assert_eq!(at(4), "λong (g λong) é)");
        assert_eq!(follow(&places, "a", 4), 4);
        assert_eq!(follow(&places, "", 4), 3);
    }

    #[test]
    fn half_typed_code_never_stops_it() {
        let source = "(defpackage #:a (:export #:b\n(let ((x `(,x ',@ #'x #(x \"λ\n(flet ((f (&key";
        let text = Text::new(source);
        for at in 0..=text.chars.len() {
            if let Target::Local(local) = target(Dialect::CommonLisp, &text, at) {
                local.renamed(&text, "new").ok();
            }
            let cut = text.slice(0, at);
            candidates(Path::new("a.lisp"), &cut, "x");
        }
    }
}
