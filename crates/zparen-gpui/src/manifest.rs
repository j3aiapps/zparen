//! Edits the lists of dependencies in an .asd file, a Racket info.rkt and a Chez Akku.manifest
//! as text, so the rest of the file stays as the user wrote it, with its comments and layout.

use crate::lisp::Dialect;
use crate::tree::{self, Node, NodeKind};
use crate::workspace::lisp_string;
use std::rc::Rc;

/// The list of a manifest that a package goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum List {
    /// `deps` in info.rkt, `depends` in Akku.manifest.
    Use,
    /// `build-deps`, or `depends/dev`.
    Develop,
}

impl List {
    pub const ALL: [List; 2] = [List::Use, List::Develop];

    pub fn name(self, racket: bool) -> &'static str {
        match (self, racket) {
            (List::Use, true) => "deps",
            (List::Develop, true) => "build-deps",
            (List::Use, false) => "depends",
            (List::Develop, false) => "depends/dev",
        }
    }
}

struct Source {
    text: Vec<char>,
    nodes: Vec<Rc<Node>>,
}

impl Source {
    fn new(dialect: Dialect, text: &str) -> Self {
        let text: Vec<char> = text.chars().collect();
        let nodes = tree::parse(dialect, &text);
        Self { text, nodes }
    }

    fn slice(&self, from: usize, to: usize) -> String {
        self.text[from..to].iter().collect()
    }

    /// A node without its reader prefixes.
    fn atom(&self, node: &Node) -> String {
        self.slice(node.start, node.to)
    }

    fn splice(&self, from: usize, to: usize, new: &str) -> String {
        self.slice(0, from) + new + &self.slice(to, self.text.len())
    }

    fn lists(&self) -> impl Iterator<Item = &Rc<Node>> {
        let list = |node: &&Rc<Node>| node.kind == NodeKind::List;
        self.nodes.iter().filter(list)
    }

    /// The text with `entry` after the last of the list's items.
    fn append(&self, list: &Node, entry: &str) -> String {
        let end = list.to - usize::from(list.closed);
        let gap = if tree::forms(&list.children).is_empty() {
            ""
        } else {
            " "
        };
        self.splice(end, end, &format!("{gap}{entry}"))
    }

    /// The text without an item of a list and the space before it, or after it when it is first.
    /// A comment in that space stays.
    fn without(&self, items: &[&Rc<Node>], ix: usize) -> String {
        let (from, to) = match (ix.checked_sub(1), items.get(ix + 1)) {
            (Some(before), _) => (items[before].to, items[ix].to),
            (None, Some(after)) => (items[ix].from, after.from),
            (None, None) => (items[ix].from, items[ix].to),
        };
        let item = (items[ix].from, items[ix].to);
        let blank = |from, to| self.text[from..to].iter().all(|c: &char| c.is_whitespace());
        if blank(from, item.0) && blank(item.1, to) {
            self.splice(from, to, "")
        } else {
            self.splice(item.0, item.1, "")
        }
    }
}

/// The name that a system designator names: "foo", #:foo, :foo or foo.
fn designated(text: &str) -> String {
    let name = text.strip_prefix('#').unwrap_or(text);
    let name = name.strip_prefix(':').unwrap_or(text);
    name.trim_matches('"').to_lowercase()
}

/// The `(defsystem NAME …)` form of a system.
struct System<'a> {
    name: &'a Node,
    args: Vec<&'a Rc<Node>>,
}

impl System<'_> {
    fn depends_on(&self, source: &Source) -> Option<&Rc<Node>> {
        let named = |pair: &&[&Rc<Node>]| {
            source.atom(pair[0]).eq_ignore_ascii_case(":depends-on")
                && pair[1].kind == NodeKind::List
        };
        self.args.windows(2).find(named).map(|pair| pair[1])
    }
}

fn system<'a>(source: &'a Source, wanted: &str) -> Option<System<'a>> {
    source.lists().find_map(|top| {
        let forms = tree::forms(&top.children);
        let [head, name, args @ ..] = forms.as_slice() else {
            return None;
        };
        let head = source.atom(head).to_lowercase();
        let found = matches!(head.as_str(), "defsystem" | "asdf:defsystem")
            && designated(&source.atom(name)) == wanted.to_lowercase();
        found.then(|| System {
            name,
            args: args.to_vec(),
        })
    })
}

/// The place in `items` of the dependency `wanted`.
fn position(source: &Source, items: &[&Rc<Node>], wanted: &str) -> Option<usize> {
    items.iter().position(|item| {
        matches!(item.kind, NodeKind::String | NodeKind::Atom)
            && designated(&source.slice(item.from, item.to)) == wanted.to_lowercase()
    })
}

/// The text with `dep` in the `:depends-on` of the system `name`. None when no form defines it.
pub fn add_dependency(text: &str, name: &str, dep: &str) -> Option<String> {
    let source = Source::new(Dialect::CommonLisp, text);
    let system = system(&source, name)?;
    if let Some(list) = system.depends_on(&source) {
        let there = position(&source, &tree::forms(&list.children), dep).is_some();
        return Some(match there {
            true => text.into(),
            false => source.append(list, &lisp_string(dep)),
        });
    }
    // On its own line after the name, indented as the next argument is.
    let indent = system.args.first().map_or(2, |next| {
        let before = &source.text[..next.from];
        before.iter().rev().take_while(|c| **c != '\n').count()
    });
    let entry = format!("\n{}:depends-on ({})", " ".repeat(indent), lisp_string(dep));
    Some(source.splice(system.name.to, system.name.to, &entry))
}

/// The text without `dep` in the `:depends-on` of the system. None when no form defines it.
pub fn remove_dependency(text: &str, name: &str, dep: &str) -> Option<String> {
    let source = Source::new(Dialect::CommonLisp, text);
    let system = system(&source, name)?;
    let items = system.depends_on(&source);
    let items = items.map_or(Vec::new(), |list| tree::forms(&list.children));
    Some(match position(&source, &items, dep) {
        Some(ix) => source.without(&items, ix),
        None => text.into(),
    })
}

/// The name of a package's entry: "name", ("name" #:version "1.0") or ((srfi s1) "^1.0").
fn entry_name(source: &Source, entry: &Rc<Node>) -> String {
    let first = match entry.kind {
        NodeKind::List => tree::forms(&entry.children).first().copied(),
        _ => Some(entry),
    };
    let Some(first) = first else {
        return String::new();
    };
    let text = source.atom(first);
    match first.kind {
        // Names have no escapes.
        NodeKind::String => text.trim_matches('"').into(),
        _ => text.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

/// The list of a manifest, and how many of its items come before the packages.
fn manifest_list(source: &Source, list: List, racket: bool) -> Option<(&Rc<Node>, usize)> {
    let is = |node: Option<&&Rc<Node>>, text: &str| node.is_some_and(|n| source.atom(n) == text);
    let key = list.name(racket);
    if racket {
        return source.lists().find_map(|top| {
            let forms = tree::forms(&top.children);
            let value = forms.get(2).filter(|v| v.kind == NodeKind::List)?;
            let found = is(forms.first(), "define") && is(forms.get(1), key);
            found.then_some((*value, 0))
        });
    }
    let package = akku_package(source)?;
    let mut lists = package.children.iter();
    let found =
        |n: &&Rc<Node>| n.kind == NodeKind::List && is(tree::forms(&n.children).first(), key);
    lists.find(found).map(|list| (list, 1))
}

fn akku_package(source: &Source) -> Option<&Rc<Node>> {
    source.lists().find(|top| {
        let forms = tree::forms(&top.children);
        let head = forms.first();
        head.is_some_and(|head| source.atom(head) == "akku-package")
    })
}

fn dialect(racket: bool) -> Dialect {
    if racket {
        Dialect::Racket
    } else {
        Dialect::Scheme
    }
}

/// The manifest with a package at the end of `list`, which is made when it is not there. It
/// stays as it is when either list has the package. `version` is the latest one, for Akku.
/// None when the file has no form to put it in.
pub fn add_package(
    text: &str,
    racket: bool,
    name: &str,
    version: &str,
    list: List,
) -> Option<String> {
    let source = Source::new(dialect(racket), text);
    let has = |list| {
        let (list, skip) = manifest_list(&source, list, racket)?;
        let items = tree::forms(&list.children);
        let mut names = items.iter().skip(skip).map(|e| entry_name(&source, e));
        Some(names.any(|n| n == name))
    };
    let there = List::ALL.into_iter().any(|l| has(l).unwrap_or(false));
    let key = list.name(racket);
    let entry = if racket {
        lisp_string(name)
    } else {
        // As `akku add` writes it. A name in parentheses, such as (srfi s1), has no quotes.
        let name = match name.starts_with('(') {
            true => name.to_string(),
            false => lisp_string(name),
        };
        let range = match version.is_empty() {
            true => "*".to_string(),
            false => format!("^{version}"),
        };
        format!("({name} {})", lisp_string(&range))
    };
    if !racket {
        akku_package(&source)?;
    }
    if there {
        return Some(text.into());
    }
    if let Some((list, _)) = manifest_list(&source, list, racket) {
        return Some(source.append(list, &entry));
    }
    if racket {
        return Some(format!("{}\n(define {key} '({entry}))\n", text.trim_end()));
    }
    let package = akku_package(&source)?;
    let end = package.to - usize::from(package.closed);
    Some(source.splice(end, end, &format!("\n  ({key} {entry})")))
}

/// The manifest without the package, in either list.
pub fn remove_package(text: &str, racket: bool, name: &str) -> String {
    let mut text = text.to_string();
    // Each turn takes one entry away, as an entry moves the ones after it.
    loop {
        let source = Source::new(dialect(racket), &text);
        let next = List::ALL.into_iter().find_map(|list| {
            let (list, skip) = manifest_list(&source, list, racket)?;
            let items = tree::forms(&list.children);
            let mut entries = items.iter().enumerate().skip(skip);
            let (ix, _) = entries.find(|(_, e)| entry_name(&source, e) == name)?;
            Some(source.without(&items, ix))
        });
        match next {
            Some(next) => text = next,
            None => return text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{List, add_dependency, add_package, remove_dependency, remove_package};

    const ASD: &str = r#"(defsystem "app"
  :version "0.1.0"
  :depends-on ("alexandria") ; utilities
  :components ((:file "main")))

(defsystem "app/tests"
  :depends-on ("app")
  :components ((:file "tests")))
"#;

    #[test]
    fn a_dependency_goes_to_the_list_of_its_system() {
        let out = add_dependency(ASD, "app", "cl-ppcre").unwrap();
        let list = r#"("alexandria" "cl-ppcre") ; utilities"#;
        assert_eq!(out, ASD.replace(r#"("alexandria") ; utilities"#, list));
        assert_eq!(add_dependency(ASD, "other", "x"), None);
    }

    #[test]
    fn a_system_without_a_list_gets_one() {
        let bare = "(defsystem #:tiny\n  :components ((:file \"a\")))";
        let with = "(defsystem #:tiny\n  :depends-on (\"str\")\n  :components ((:file \"a\")))";
        assert_eq!(add_dependency(bare, "tiny", "str").unwrap(), with);
        let short = "(defsystem \"é\")";
        let with = "(defsystem \"é\"\n  :depends-on (\"str\"))";
        assert_eq!(add_dependency(short, "é", "str").unwrap(), with);
    }

    #[test]
    fn a_dependency_that_is_there_stays_as_it_is_written() {
        let text = "(asdf:defsystem :x :depends-on (#:Alexandria))";
        assert_eq!(add_dependency(text, "x", "alexandria").unwrap(), text);
    }

    #[test]
    fn a_removed_dependency_takes_its_space() {
        let two = add_dependency(ASD, "app", "cl-ppcre").unwrap();
        assert_eq!(remove_dependency(&two, "app", "cl-ppcre").unwrap(), ASD);
        let one = remove_dependency(&two, "app", "alexandria").unwrap();
        assert!(one.contains(r#":depends-on ("cl-ppcre") ; utilities"#));
        assert_eq!(remove_dependency(ASD, "app", "no-such").unwrap(), ASD);
        assert_eq!(remove_dependency(ASD, "other", "app"), None);
    }

    const INFO: &str = r#"#lang info
(define collection "app")
;; What the app needs.
(define deps '("base" ("gui-lib" #:version "1.3")))
(define build-deps '("rackunit-lib"))
"#;

    fn racket(text: &str, name: &str, list: List) -> String {
        add_package(text, true, name, "", list).unwrap()
    }

    #[test]
    fn a_racket_package_goes_to_the_end_of_its_list() {
        let json = INFO.replace(r#""1.3"))"#, r#""1.3") "json")"#);
        assert_eq!(racket(INFO, "json", List::Use), json);
        let doc = racket(INFO, "doc-coverage", List::Develop);
        assert!(doc.contains(r#"'("rackunit-lib" "doc-coverage")"#));
        assert_eq!(racket(INFO, "rackunit-lib", List::Use), INFO);
        assert_eq!(racket(INFO, "gui-lib", List::Develop), INFO);
        let bare = "#lang info\n(define collection \"app\")\n";
        let with = format!("{bare}(define deps '(\"base\"))\n");
        assert_eq!(racket(bare, "base", List::Use), with);
    }

    #[test]
    fn a_racket_package_goes_from_either_list() {
        let without = |name| remove_package(INFO, true, name);
        assert!(without("gui-lib").contains(r#"(define deps '("base"))"#));
        assert!(without("base").contains(r#"(define deps '(("gui-lib" #:version "1.3")))"#));
        assert!(without("rackunit-lib").contains("(define build-deps '())"));
        assert_eq!(without("no-such"), INFO);
    }

    const AKKU: &str = r##"#!r6rs ; -*- mode: scheme -*-
(akku-package ("app" "0.1.0")
  (synopsis "An app")
  (depends ("chez-srfi" "^0.0.0-akku") ((arvyy interface) "^1.0.0"))
  (depends/dev ("chibi-test" "*")))
"##;

    #[test]
    fn an_akku_package_has_its_range() {
        let add = |name, version, list| add_package(AKKU, false, name, version, list).unwrap();
        let fmt = add("wak-fmt", "0.0.0", List::Use);
        assert!(fmt.contains(r#"((arvyy interface) "^1.0.0") ("wak-fmt" "^0.0.0"))"#));
        let srfi = add("(srfi s1)", "", List::Develop);
        assert!(srfi.contains(r#"(depends/dev ("chibi-test" "*") ((srfi s1) "*"))"#));
        assert_eq!(add("(arvyy interface)", "2", List::Develop), AKKU);
        let bare = "(akku-package (\"app\" \"0.1.0\")\n  (synopsis \"An app\"))\n";
        let with = "(akku-package (\"app\" \"0.1.0\")\n  (synopsis \"An app\")\n  \
                    (depends (\"chez-srfi\" \"^1.0\")))\n";
        let made = add_package(bare, false, "chez-srfi", "1.0", List::Use);
        assert_eq!(made.unwrap(), with);
        let other = add_package("(define x 1)", false, "chez-srfi", "1.0", List::Use);
        assert_eq!(other, None);
    }

    #[test]
    fn an_akku_package_goes_from_either_form() {
        let without = |name| remove_package(AKKU, false, name);
        assert!(without("chez-srfi").contains(r#"(depends ((arvyy interface) "^1.0.0"))"#));
        assert!(without("(arvyy interface)").contains(r#"(depends ("chez-srfi" "^0.0.0-akku"))"#));
        assert!(without("chibi-test").contains("(depends/dev))"));
    }

    #[test]
    fn a_comment_beside_a_removed_entry_stays() {
        let text = "(define deps '(\"a\" ; the first\n  \"b\"))";
        let without = |name| remove_package(text, true, name);
        assert_eq!(without("b"), "(define deps '(\"a\" ; the first\n  ))");
        assert_eq!(without("a"), "(define deps '( ; the first\n  \"b\"))");
    }

    #[test]
    fn odd_text_does_not_stop_the_app() {
        let cut = |text: &str| -> Vec<String> {
            let ends = text.char_indices().map(|(at, _)| at);
            ends.map(|at| text[..at].to_string()).collect()
        };
        for text in cut(ASD) {
            add_dependency(&text, "app", "x");
            remove_dependency(&text, "app", "alexandria");
        }
        for (racket, text) in [(true, INFO), (false, AKKU)] {
            for text in cut(text) {
                add_package(&text, racket, "x", "", List::Use);
                remove_package(&text, racket, "base");
                remove_package(&text, racket, "chez-srfi");
            }
        }
    }
}
