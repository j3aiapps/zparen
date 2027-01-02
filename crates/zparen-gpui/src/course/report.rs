//! What a Scheme course's `tests/run.ss --zparen` prints: how each test went, and the files that
//! did not load.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Passed,
    Failed,
    /// The answer is not written yet.
    Skipped,
}

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    /// The name of each test, how it went, and why.
    pub tests: Vec<(String, Outcome, String)>,
    /// The files that did not load, and why.
    pub unloaded: Vec<(String, String)>,
}

impl Report {
    pub fn read(output: &str) -> Self {
        let mut report = Self::default();
        for line in output.lines() {
            if let Some(rest) = line.strip_prefix("ZPAREN-RESULT ") {
                report.tests.extend(test(rest));
            } else if let Some(rest) = line.strip_prefix("ZPAREN-LOAD ") {
                report.unloaded.extend(unloaded(rest));
            }
        }
        report
    }
}

/// Reads `(name passed "why")`.
fn test(line: &str) -> Option<(String, Outcome, String)> {
    let (name, rest) = line.strip_prefix('(')?.split_once(' ')?;
    let (outcome, rest) = rest.split_once(' ')?;
    let outcome = match outcome {
        "passed" => Outcome::Passed,
        "failed" => Outcome::Failed,
        "skipped" => Outcome::Skipped,
        _ => return None,
    };
    let (why, rest) = string(rest)?;
    (rest == ")").then(|| (name.into(), outcome, why))
}

/// Reads `("file" "why")`.
fn unloaded(line: &str) -> Option<(String, String)> {
    let (file, rest) = string(line.strip_prefix('(')?)?;
    let (why, rest) = string(rest.strip_prefix(' ')?)?;
    (rest == ")").then_some((file, why))
}

/// Reads a string as Chez writes it, and gives the text after it too.
fn string(text: &str) -> Option<(String, &str)> {
    let mut chars = text.strip_prefix('"')?.chars();
    let mut string = String::new();
    loop {
        string.push(match chars.next()? {
            '"' => return Some((string, chars.as_str())),
            '\\' => match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'a' => '\u{7}',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'v' => '\u{b}',
                '0' => '\0',
                'x' => {
                    let (code, rest) = chars.as_str().split_once(';')?;
                    chars = rest.chars();
                    char::from_u32(u32::from_str_radix(code, 16).ok()?)?
                }
                other => other,
            },
            other => other,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, Report};

    #[test]
    fn a_report_has_how_each_test_went() {
        let report = Report::read(
            r#"noise
ZPAREN-LOAD ("src/02-a.ss" "Exception: variable x is not bound")
ZPAREN-RESULT (flip-list failed "(flip-list '(1 2)) gave (1 2), not (2 1).\nsecond \"line\" \x3bb;")
ZPAREN-RESULT (wrap passed "")
ZPAREN-RESULT (tree-sum skipped "tree-sum is not written yet.")"#,
        );
        let test = |name: &str, outcome, why: &str| (name.to_string(), outcome, why.to_string());
        assert_eq!(
            report.tests,
            [
                test(
                    "flip-list",
                    Outcome::Failed,
                    "(flip-list '(1 2)) gave (1 2), not (2 1).\nsecond \"line\" λ"
                ),
                test("wrap", Outcome::Passed, ""),
                test("tree-sum", Outcome::Skipped, "tree-sum is not written yet."),
            ]
        );
        let unloaded = ("src/02-a.ss", "Exception: variable x is not bound");
        let unloaded = (unloaded.0.to_string(), unloaded.1.to_string());
        assert_eq!(report.unloaded, [unloaded]);
    }

    #[test]
    fn lines_that_are_cut_off_are_not_results() {
        for line in [
            "ZPAREN-RESULT ",
            "ZPAREN-RESULT (",
            "ZPAREN-RESULT (a passed \"",
            "ZPAREN-RESULT (a passed \"\\",
            "ZPAREN-RESULT (a passed \"\\xzz;\")",
            "ZPAREN-RESULT (a passed \"\\x3bb",
            "ZPAREN-RESULT (a maybe \"\")",
            "ZPAREN-LOAD (\"é",
        ] {
            assert_eq!(Report::read(line), Report::default(), "{line}");
        }
    }
}
