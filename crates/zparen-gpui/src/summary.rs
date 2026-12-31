//! The debugger in plain words, as Lisp's `zparen::debugger-summary` gives it, and how the
//! panel arranges it: restarts by what they do, and the user's own frames with the rest folded.

use serde::Deserialize;
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use zparen_core::swank::Debugger;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Abort,
    Retry,
    Continue,
    /// Asks for a value.
    Value,
    /// The program's own.
    Other,
    /// Swank's.
    Internal,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Restart {
    pub index: i64,
    pub role: Role,
    pub label: String,
    /// What to ask for, for a restart that takes a value.
    pub prompt: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Owner {
    /// The project's code, or defined at the REPL.
    Yours,
    /// Another file.
    Library,
    /// SBCL, Swank and the evaluator.
    System,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Frame {
    pub index: i64,
    /// The call, such as `(greet "Lisp")`.
    pub call: String,
    pub owner: Owner,
    pub name: String,
    pub restartable: bool,
    /// The function was defined again after this frame started.
    pub stale: bool,
    pub file: Option<String>,
    pub line: Option<u64>,
    /// The function's argument names, for the user's frames.
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Condition {
    Error,
    Warning,
    Signal,
    Breakpoint,
    Step,
    Interrupt,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Summary {
    pub kind: Condition,
    /// One line, with code in backticks.
    pub title: String,
    pub detail: Option<String>,
    /// Defined names close to one that is not defined.
    #[serde(default)]
    pub suggestions: Vec<String>,
    /// A function name that is not defined.
    pub define: Option<String>,
    pub restarts: Vec<Restart>,
    pub frames: Vec<Frame>,
}

/// None when the thread left the debugger before it answered.
pub fn parse(text: &str) -> Option<Summary> {
    serde_json::from_str(text).ok()
}

/// A text without its backticks, and where the code in it is.
pub fn code_parts(text: &str) -> (String, Vec<Range<usize>>) {
    let mut plain = String::new();
    let mut code = Vec::new();
    for (i, part) in text.split('`').enumerate() {
        let start = plain.len();
        plain.push_str(part);
        if i % 2 == 1 && !part.is_empty() {
            code.push(start..plain.len());
        }
    }
    (plain, code)
}

/// The restarts to show as buttons, abort apart, and Swank's own for a More list.
#[derive(Debug, Default, PartialEq)]
pub struct Restarts<'a> {
    pub abort: Option<&'a Restart>,
    pub main: Vec<&'a Restart>,
    pub more: Vec<&'a Restart>,
}

pub fn restart_groups(restarts: &[Restart]) -> Restarts<'_> {
    let mut groups = Restarts::default();
    for restart in restarts {
        match restart.role {
            Role::Abort => groups.abort = groups.abort.or(Some(restart)),
            Role::Internal => groups.more.push(restart),
            _ => groups.main.push(restart),
        }
    }
    // The program's own ways on come before a retry.
    groups
        .main
        .sort_by_key(|r| (r.role == Role::Retry, r.index));
    groups
}

#[derive(Debug, PartialEq)]
pub enum Row<'a> {
    Frame(&'a Frame),
    /// Frames to skip. The first one's index names the fold.
    Fold(&'a [Frame]),
}

/// The backtrace with the frames to skip folded. With frames of the user's own, every other
/// frame folds. With none, a library's frames show. With neither, all show.
pub fn frame_rows<'a>(frames: &'a [Frame], opened: &HashSet<i64>) -> Vec<Row<'a>> {
    let any = |owner| frames.iter().any(|f| f.owner == owner);
    let (yours, library) = (any(Owner::Yours), any(Owner::Library));
    let shown = |f: &Frame| match f.owner {
        Owner::Yours => true,
        Owner::Library => !yours,
        Owner::System => !yours && !library,
    };
    let mut rows = Vec::new();
    for run in frames.chunk_by(|a, b| shown(a) == shown(b)) {
        if shown(&run[0]) || opened.contains(&run[0].index) {
            rows.extend(run.iter().map(Row::Frame));
        } else {
            rows.push(Row::Fold(run));
        }
    }
    rows
}

/// What a fold says, such as "3 library frames".
pub fn fold_label(frames: &[Frame]) -> String {
    let all = |owner| frames.iter().all(|f| f.owner == owner);
    let what = if all(Owner::System) {
        "SBCL and Swank"
    } else if all(Owner::Library) {
        "library"
    } else {
        "other"
    };
    let n = frames.len();
    format!("{n} {what} frame{}", if n == 1 { "" } else { "s" })
}

/// The user's innermost frame, which opens first.
pub fn first_frame(frames: &[Frame]) -> Option<&Frame> {
    frames.iter().find(|f| f.owner == Owner::Yours)
}

/// The user's innermost frame that runs an old definition and can run the new one.
pub fn stale_frame(frames: &[Frame]) -> Option<&Frame> {
    frames
        .iter()
        .find(|f| f.stale && f.restartable && f.owner == Owner::Yours)
}

/// A local's name without the package Swank prints it with, in lower case.
pub fn bare_name(name: &str) -> String {
    let short = match name.find(':') {
        Some(at) if at > 0 && !name.starts_with("#:") => name[at..].trim_start_matches(':'),
        _ => name,
    };
    short.to_lowercase()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    Argument,
    Local,
    /// Made by the compiler, such as `#:G2`.
    Temporary,
}

pub fn local_kind(name: &str, args: &[String]) -> LocalKind {
    if name.starts_with("#:") {
        LocalKind::Temporary
    } else if args.contains(&bare_name(name)) {
        LocalKind::Argument
    } else {
        LocalKind::Local
    }
}

/// The most frames of an error that go with a question.
const FRAMES: usize = 6;

/// A file as a path from the project, when it is inside.
pub fn from_root(path: &str, root: Option<&Path>) -> String {
    let inside = root.and_then(|root| Path::new(path).strip_prefix(root).ok());
    inside.map_or_else(|| path.into(), |path| path.display().to_string())
}

/// The question about an error, with the frames of the user's own code.
pub fn question(debugger: &Debugger, summary: Option<&Summary>, root: Option<&Path>) -> String {
    let condition = debugger.condition.trim();
    let title = match summary {
        Some(summary) => summary.title.replace('`', ""),
        None => condition.lines().next().unwrap_or_default().into(),
    };
    let mut text = format!(
        "Explain this Lisp error in plain words and suggest a fix. Use the debugger tools to look at \
         the frames if that helps.\n\n{title}\n\n{condition}"
    );
    let frames = summary.iter().flat_map(|summary| &summary.frames);
    let own: Vec<_> = frames
        .filter(|frame| frame.owner == Owner::Yours)
        .take(FRAMES)
        .collect();
    if !own.is_empty() {
        text.push_str("\n\nMy frames:");
    }
    for frame in own {
        text.push_str(&format!("\n- {}", frame.call));
        if let Some(file) = &frame.file {
            let line = frame.line.map_or(String::new(), |line| format!(":{line}"));
            text.push_str(&format!(" ({}{line})", from_root(file, root)));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use zparen_core::swank::Thread;

    fn frame(index: i64, owner: Owner) -> Frame {
        Frame {
            index,
            call: format!("(f{index})"),
            owner,
            name: format!("f{index}"),
            restartable: true,
            stale: false,
            file: None,
            line: None,
            args: Vec::new(),
        }
    }

    fn rows(frames: &[Frame], opened: &[i64]) -> Vec<String> {
        frame_rows(frames, &opened.iter().copied().collect())
            .iter()
            .map(|row| match row {
                Row::Frame(f) => f.index.to_string(),
                Row::Fold(run) => fold_label(run),
            })
            .collect()
    }

    #[test]
    fn reads_only_a_summary() {
        assert_eq!(parse("null"), None);
        assert_eq!(parse(r#"{"title":"x"}"#), None);
        let summary = parse(
            r#"{"level":1,"kind":"error","title":"x","detail":null,"suggestions":[],"define":null,
            "restarts":[{"index":0,"role":"value","label":"Use a value…","prompt":"A value"}],
            "frames":[{"index":1,"call":"(f)","owner":"yours","name":"f","restartable":true,
            "stale":false,"file":null,"line":null,"args":["x"]}]}"#,
        )
        .unwrap();
        assert_eq!(summary.restarts[0].role, Role::Value);
        assert_eq!(summary.frames[0].args, ["x"]);
    }

    #[test]
    fn finds_the_code_in_a_title() {
        let (text, code) = code_parts("`gret` is not `ü`");
        assert_eq!(text, "gret is not ü");
        assert_eq!(code, [0..4, 12..14]);
        assert!(code_parts("Division by zero").1.is_empty());
    }

    #[test]
    fn groups_restarts_by_what_they_do() {
        use Role::*;
        let roles = [Continue, Value, Retry, Abort, Internal, Other];
        let restarts: Vec<_> = (0..)
            .zip(roles)
            .map(|(index, role)| Restart {
                index,
                role,
                label: String::new(),
                prompt: None,
            })
            .collect();
        let groups = restart_groups(&restarts);
        let indexes = |list: &[&Restart]| list.iter().map(|r| r.index).collect::<Vec<_>>();
        assert_eq!(groups.abort.map(|r| r.index), Some(3));
        assert_eq!(indexes(&groups.main), [0, 1, 5, 2]);
        assert_eq!(indexes(&groups.more), [4]);
    }

    #[test]
    fn folds_the_frames_that_are_not_the_users() {
        use Owner::*;
        let owners = [System, Yours, System, Library, Yours, System];
        let frames: Vec<_> = (0..).zip(owners).map(|(i, o)| frame(i, o)).collect();
        let one = "1 SBCL and Swank frame";
        assert_eq!(rows(&frames, &[]), [one, "1", "2 other frames", "4", one]);
        assert_eq!(rows(&frames, &[2]), [one, "1", "2", "3", "4", one]);
        let library = [frame(0, System), frame(1, Library), frame(2, System)];
        assert_eq!(rows(&library, &[]), [one, "1", one]);
        assert_eq!(rows(&[frame(0, System), frame(1, System)], &[]), ["0", "1"]);
    }

    #[test]
    fn picks_the_first_and_the_stale_frame() {
        let mut frames = [frame(0, Owner::System), frame(1, Owner::Yours)];
        assert_eq!(first_frame(&frames).map(|f| f.index), Some(1));
        assert_eq!(stale_frame(&frames), None);
        frames[1].stale = true;
        assert_eq!(stale_frame(&frames).map(|f| f.index), Some(1));
        frames[1].restartable = false;
        assert_eq!(stale_frame(&frames), None);
    }

    #[test]
    fn tells_arguments_from_locals_and_temporaries() {
        let args = ["n".to_string()];
        assert_eq!(local_kind("ZEN-DEMO::N", &args), LocalKind::Argument);
        assert_eq!(local_kind("SUM", &args), LocalKind::Local);
        assert_eq!(local_kind("#:G2", &args), LocalKind::Temporary);
        assert_eq!(bare_name("#:G2"), "#:g2");
        assert_eq!(bare_name("A::*B*"), "*b*");
    }

    #[test]
    fn an_error_goes_with_the_users_frames() {
        let debugger = Debugger {
            thread: Thread::Id(1),
            level: 1,
            condition: "The variable X is unbound.\nmore\n".into(),
            condition_type: String::new(),
            restarts: Vec::new(),
            frames: Vec::new(),
            stepping: false,
        };
        let summary: Summary = serde_json::from_str(
            r#"{"kind": "error", "title": "`X` has no value", "detail": null, "define": null,
                "restarts": [], "frames": [
                {"index": 0, "call": "(eval x)", "owner": "system", "name": "eval",
                 "restartable": true, "stale": false, "file": null, "line": null},
                {"index": 1, "call": "(f 1)", "owner": "yours", "name": "f",
                 "restartable": true, "stale": false, "file": "/p/src/a.lisp", "line": 3}]}"#,
        )
        .unwrap();
        let text = question(&debugger, Some(&summary), Some(Path::new("/p")));
        assert!(text.ends_with(
            "\n\nX has no value\n\nThe variable X is unbound.\nmore\n\nMy frames:\n- (f 1) (src/a.lisp:3)"
        ));
        let bare = question(&debugger, None, None);
        assert!(
            bare.contains("\n\nThe variable X is unbound.\n\nThe variable X is unbound.\nmore")
        );
        assert!(!bare.contains("My frames"));
    }
}
