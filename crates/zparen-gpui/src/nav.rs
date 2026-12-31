//! Where to go: places in files, and how to pick a name's definition.

use std::path::PathBuf;
use zparen_core::ops::{Definition, SourceLocation};
use zparen_core::search::Query;

/// A place in a file, as Lisp and the search count it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// Characters from the start.
    Offset(i64),
    /// A line from 1, and characters into it.
    Line(u64, usize),
}

impl Place {
    pub fn byte(self, text: &str) -> usize {
        let (from, chars) = match self {
            Place::Offset(offset) => (0, offset.max(0) as usize),
            Place::Line(line, column) => {
                let start = text
                    .split_inclusive('\n')
                    .take(line.saturating_sub(1) as usize)
                    .map(str::len)
                    .sum();
                (start, column)
            }
        };
        text[from..]
            .char_indices()
            .nth(chars)
            .map_or(text.len(), |(i, _)| from + i)
    }
}

/// The file a location is in. A form compiled from an editor carries the file's path as its buffer.
pub fn file_of(location: &SourceLocation) -> Option<PathBuf> {
    let buffer = || location.buffer.as_ref().filter(|b| b.starts_with('/'));
    location.file.as_ref().or_else(buffer).map(PathBuf::from)
}

/// How directly a definition defines its name, lowest first: a function or a macro before its
/// methods, those before variables and types, and all before the compiler's own transforms.
fn rank(label: &str) -> u8 {
    let kind = label.trim_start_matches('(').split_whitespace().next();
    match kind.unwrap_or_default().to_uppercase().as_str() {
        "DEFUN" | "DEFMACRO" | "DEFGENERIC" | "DEFINE-SETF-EXPANDER" => 0,
        "DEFMETHOD" => 1,
        "DEFVAR" | "DEFPARAMETER" | "DEFCONSTANT" | "DEFCLASS" | "DEFSTRUCT"
        | "DEFINE-CONDITION" | "DEFTYPE" | "DEFPACKAGE" => 2,
        _ => 3,
    }
}

/// The places Lisp gives for a name, best first.
pub fn best_first(mut definitions: Vec<Definition>) -> Vec<(PathBuf, Place)> {
    definitions.sort_by_key(|d| rank(&d.label));
    definitions
        .iter()
        .filter_map(|d| {
            let location = d.location.as_ref()?;
            let place = Place::Offset(location.offset.unwrap_or(0));
            Some((file_of(location)?, place))
        })
        .collect()
}

/// A full name as Lisp prints it, without its package: GREET for APP::GREET.
pub fn short_name(full: &str) -> &str {
    let end = full.find(|c: char| c.is_whitespace() || "():\"|".contains(c));
    let Some(end) = end.filter(|at| *at > 0) else {
        return full;
    };
    let rest = &full[end..];
    let rest = rest.strip_prefix("::").or(rest.strip_prefix(':'));
    rest.filter(|name| !name.is_empty() && !name.starts_with(':'))
        .unwrap_or(full)
}

/// A name without its package, for a regular expression.
fn escaped(name: &str) -> String {
    let short = match name.rfind(':') {
        Some(i) if i > 0 && i + 1 < name.len() => &name[i + 1..],
        _ => name,
    };
    let mut escaped = String::new();
    for c in short.chars() {
        if ".*+?^${}()|[]\\".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// Finds a form that defines `name` in the project's text, for code Lisp has not loaded.
pub fn definition_query(name: &str) -> Query {
    defining(r"def[\w-]*", &format!(r"(?:setf\s+)?{}", escaped(name)))
}

/// Finds the form that defines a test.
pub fn test_query(name: &str) -> Query {
    defining("(?:test|def-test|deftest|define-test)", &escaped(name))
}

fn defining(head: &str, name: &str) -> Query {
    Query {
        pattern: format!(r"\((?:[\w.-]+:{{1,2}})?{head}\s+\(?{name}(?:[\s)]|$)"),
        regex: true,
        case_sensitive: false,
        whole_word: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_byte_of_a_place() {
        let text = "λ a\nλλ b\n";
        assert_eq!(Place::Offset(2).byte(text), 3);
        assert_eq!(Place::Offset(99).byte(text), text.len());
        assert_eq!(Place::Line(2, 1).byte(text), 7);
        assert_eq!(Place::Line(9, 0).byte(text), text.len());
    }

    #[test]
    fn functions_come_before_methods_variables_and_transforms() {
        let definition = |label: &str, file: Option<&str>| Definition {
            label: label.into(),
            location: Some(SourceLocation {
                file: file.map(Into::into),
                buffer: (file.is_none()).then(|| "/b.lisp".into()),
                offset: Some(1),
                snippet: None,
            }),
        };
        let found = best_first(vec![
            definition("(:DEFINE-SOURCE-TRANSFORM AREA)", Some("/t.lisp")),
            definition("(DEFMETHOD AREA (CIRCLE))", Some("/m.lisp")),
            definition("(DEFGENERIC AREA)", None),
        ]);
        let files: Vec<_> = found.iter().map(|(f, _)| f.to_str().unwrap()).collect();
        assert_eq!(files, ["/b.lisp", "/m.lisp", "/t.lisp"]);
    }

    #[test]
    fn a_short_name_has_no_package() {
        assert_eq!(short_name("APP::GREET"), "GREET");
        assert_eq!(short_name("APP:GREET"), "GREET");
        assert_eq!(short_name(":KEY"), ":KEY");
        assert_eq!(short_name("(SETF APP::X)"), "(SETF APP::X)");
        assert_eq!(short_name("APP:"), "APP:");
        assert_eq!(short_name("λ::É"), "É");
        assert_eq!(short_name(""), "");
    }

    #[test]
    fn searches_for_defining_forms() {
        let dir = std::env::temp_dir().join(format!("zparen-nav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.lisp"),
            "(area 1)\n(defun areas ())\n(cl:defun area (x) x)\n(defun (setf edge*) (v) v)\n",
        )
        .unwrap();
        let line = |name| {
            let found = zparen_core::search::search(&dir, &definition_query(name)).unwrap();
            found.files.first().map(|f| f.lines[0].line)
        };
        assert_eq!(line("shapes:area"), Some(3));
        assert_eq!(line("edge*"), Some(4));
        assert_eq!(line("missing"), None);
        std::fs::write(dir.join("a.lisp"), "(adds)\n(5am:test (adds :suite s) 1)\n").unwrap();
        let found = zparen_core::search::search(&dir, &test_query("APP::ADDS")).unwrap();
        assert_eq!(found.files[0].lines[0].line, 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
