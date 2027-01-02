//! Keeping Lisp and the problems up to date with the code: checks as the user types, and
//! compiles of the forms that a save or another program changed.

use super::Workspace;
use crate::core;
use crate::lisp::{self, Dialect, Reading};
use crate::repl::EntryKind;
use crate::settings;
use gpui_kit::*;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use zparen_core::ops::{Note, Op, Reply};
use zparen_core::workbench::SessionState;

/// How long typing stops before a check.
const PAUSE: Duration = Duration::from_millis(600);

#[derive(Default)]
struct Check {
    /// Waits for the typing to stop. A new edit replaces it.
    timer: Option<Task<()>>,
    running: bool,
    /// The text changed, or what it uses did, during the check.
    again: bool,
}

#[derive(Default)]
pub(super) struct Checks {
    files: HashMap<PathBuf, Check>,
    /// Per file, the text of each form that Lisp has.
    compiled: HashMap<PathBuf, HashSet<String>>,
    /// Per file, the text its changed forms last compiled from.
    last: HashMap<PathBuf, String>,
    /// Compiles run one after another. The watcher reports a save's own write, and that
    /// report must find the save's compile done.
    order: Arc<tokio::sync::Mutex<()>>,
}

impl Checks {
    /// Lisp has none of the forms any more: it started again, or the project changed.
    pub fn forget(&mut self) {
        self.compiled.clear();
        self.last.clear();
    }

    /// Lisp still has the forms of files that have another path now.
    pub fn moved(&mut self, place: impl Fn(&PathBuf) -> PathBuf) {
        let compiled = std::mem::take(&mut self.compiled).into_iter();
        self.compiled = compiled
            .map(|(path, forms)| (place(&path), forms))
            .collect();
        let last = std::mem::take(&mut self.last).into_iter();
        self.last = last.map(|(path, text)| (place(&path), text)).collect();
    }

    /// Lisp now has all the forms of `text`.
    pub fn compiled_all(&mut self, path: PathBuf, dialect: Dialect, text: &str) {
        let forms = lisp::read(dialect, text).forms;
        let forms = forms.into_iter().map(|f| text[f].to_string()).collect();
        self.compiled.insert(path, forms);
    }
}

struct Changed {
    form: Range<usize>,
    package: String,
}

/// The forms of `text` that Lisp does not have, in order.
fn changed_forms(
    text: &str,
    reading: &Reading,
    compiled: Option<&HashSet<String>>,
) -> Vec<Changed> {
    let names_package = |form: &Range<usize>| {
        let mut inside = reading
            .tokens
            .iter()
            .filter(|t| form.contains(&t.range.start));
        inside.nth(1).is_some_and(|t| {
            let head = text[t.range.clone()].to_ascii_lowercase();
            matches!(
                head.as_str(),
                "in-package" | "cl:in-package" | "common-lisp:in-package"
            )
        })
    };
    reading
        .forms
        .iter()
        .filter(|f| !compiled.is_some_and(|forms| forms.contains(&text[(*f).clone()])))
        .filter(|f| !names_package(f))
        .map(|f| Changed {
            form: f.clone(),
            package: lisp::package_at(text, reading, f.start),
        })
        .collect()
}

/// A form's name for a message: what it defines, or how it starts.
fn describe(text: &str, reading: &Reading, form: &Range<usize>) -> String {
    let defined = reading
        .tokens
        .iter()
        .filter(|t| form.contains(&t.range.start))
        .take(3)
        .find(|t| t.kind == lisp::Kind::Definition);
    match defined {
        Some(name) => text[name.range.clone()].to_lowercase(),
        None => {
            let words: Vec<_> = text[form.clone()].split_whitespace().collect();
            let start: String = words.join(" ").chars().take(24).collect();
            format!("{start}…")
        }
    }
}

/// A note about a package that the project defines but Lisp has not loaded says nothing
/// about the code.
fn package_missing(note: &Note) -> bool {
    let message = note.message.to_lowercase();
    note.severity == "read-error"
        && (message.contains("package") || message.contains("does not exist"))
}

fn is_error(note: &Note) -> bool {
    matches!(note.severity.as_str(), "error" | "read-error")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn lisp_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The lines of a Lisp string as it prints: in quotes, with `"` and `\` escaped.
fn printed_lines(value: &str) -> Vec<String> {
    let inside = value.trim_matches('"');
    let mut text = String::new();
    let mut chars = inside.chars();
    while let Some(c) = chars.next() {
        text.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    text.lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Whether the file holds code that compiles by itself. A system definition does not.
fn is_source(path: &Path) -> bool {
    path.extension().is_none_or(|x| x != "asd" && x != "ros")
}

impl Workspace {
    pub(super) fn ready(&self) -> bool {
        matches!(self.session, SessionState::Ready { .. })
    }

    pub(super) fn in_project(&self, path: &Path) -> bool {
        self.project
            .as_ref()
            .is_some_and(|root| path.starts_with(root))
    }

    /// Checks a file's code after `pause`. Its text compiles but does not load.
    fn check_after(&mut self, path: PathBuf, pause: Duration, cx: &mut Context<Self>) {
        let runs_here =
            is_source(&path) && Dialect::of(&path) == Some(self.repl.read(cx).dialect());
        if !settings::get(cx).live_check || !runs_here || !self.in_project(&path) || !self.ready() {
            return;
        }
        let file = path.clone();
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            this.update(cx, |this, cx| this.check_now(path, cx)).ok();
        });
        self.checks.files.entry(file).or_default().timer = Some(timer);
    }

    pub(super) fn check_soon(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.check_after(path, PAUSE, cx);
    }

    /// Checks the open files again after what they use changed.
    pub(super) fn check_open_files(&mut self, cx: &mut Context<Self>) {
        let paths: BTreeSet<_> = self.tabs.iter().map(|t| t.path.clone()).collect();
        for path in paths {
            self.check_after(path, Duration::ZERO, cx);
        }
    }

    fn check_now(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|t| t.path == path) else {
            return;
        };
        let text = tab.noted_text.clone();
        let check = self.checks.files.entry(path.clone()).or_default();
        if check.running {
            check.again = true;
            return;
        }
        check.running = true;
        let op = Op::CheckText {
            text: text.to_string(),
            package: lisp::USER_PACKAGE.into(),
            file: Some(path.display().to_string()),
        };
        // A check that fails has nothing to tell the user.
        let reply = core::lisp(op, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                let tabs = this.tabs_of(&path);
                if let (Ok(Reply::Compiled { mut notes, .. }), Some(ix)) = (reply, tabs.first())
                    && this.tabs[*ix].noted_text == text
                {
                    notes.retain(|n| !package_missing(n));
                    let file = path.clone();
                    this.problems
                        .update(cx, |problems, cx| problems.compiled(file, None, notes, cx));
                    for ix in tabs {
                        this.mark_notes(ix, cx);
                    }
                    cx.notify();
                }
                let check = this.checks.files.entry(path.clone()).or_default();
                check.running = false;
                if std::mem::take(&mut check.again) {
                    this.check_now(path, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Records the project's files that Lisp has loaded, as they are on disk.
    pub(super) fn track_loaded_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.project.clone() else {
            return;
        };
        if !self.ready() || self.repl.read(cx).dialect() != Dialect::CommonLisp {
            return;
        }
        let order = self.checks.order.clone();
        let form = format!(
            "(zparen::loaded-source-files {})",
            lisp_string(&root.display().to_string())
        );
        cx.spawn(async move |this, cx| {
            let _turn = order.lock().await;
            let op = Op::Eval {
                form,
                package: lisp::USER_PACKAGE.into(),
            };
            let Ok(reply) = this.update(cx, |_, cx| core::lisp(op, cx)) else {
                return;
            };
            let Ok(Reply::Evaluated { value, .. }) = reply.await else {
                return;
            };
            let files = cx
                .background_spawn(async move {
                    let paths = printed_lines(&value).into_iter().map(|p| root.join(p));
                    paths
                        .filter_map(|p| Some((std::fs::read_to_string(&p).ok()?, p)))
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, _| {
                for (text, path) in files {
                    this.checks.compiled_all(path, Dialect::CommonLisp, &text);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Compiles what changed in a file that was just saved.
    pub(super) fn compile_saved(&mut self, path: PathBuf, text: String, cx: &mut Context<Self>) {
        if settings::get(cx).compile_on_save {
            self.compile_changes(path, Some(text), cx);
        }
    }

    /// Compiles what another program changed in the files that Lisp has loaded. A file with
    /// unsaved edits is left to the question it raises.
    pub(super) fn compile_outside_changes(&mut self, paths: &[String], cx: &mut Context<Self>) {
        if !settings::get(cx).compile_on_change {
            return;
        }
        for path in paths.iter().map(PathBuf::from) {
            let edited = self.tabs.iter().any(|t| t.path == path && t.changed);
            if !edited && self.checks.compiled.contains_key(&path) {
                self.compile_changes(path, None, cx);
            }
        }
    }

    /// Compiles the changed forms of `text`, or of the file on disk.
    fn compile_changes(&mut self, path: PathBuf, text: Option<String>, cx: &mut Context<Self>) {
        if Dialect::of(&path) != Some(Dialect::CommonLisp)
            || !is_source(&path)
            || self.repl.read(cx).dialect() != Dialect::CommonLisp
            || !self.in_project(&path)
            || !self.ready()
        {
            return;
        }
        let order = self.checks.order.clone();
        cx.spawn(async move |this, cx| {
            let _turn = order.lock().await;
            compile_changes(this, path, text, cx).await;
        })
        .detach();
    }
}

async fn compile_changes(
    this: WeakEntity<Workspace>,
    path: PathBuf,
    saved: Option<String>,
    cx: &mut AsyncApp,
) -> Option<()> {
    let outside = saved.is_none();
    let text = match saved {
        Some(text) => text,
        None => std::fs::read_to_string(&path).ok()?,
    };
    let reading = lisp::read(Dialect::CommonLisp, &text);
    let changed = this
        .read_with(cx, |this, _| {
            // The watcher reports a save's own write, which was just compiled.
            if outside && this.checks.last.get(&path) == Some(&text) {
                return Vec::new();
            }
            changed_forms(&text, &reading, this.checks.compiled.get(&path))
        })
        .ok()?;
    let first = changed.first()?;
    let run = async |op: Op, cx: &mut AsyncApp| -> Option<Reply> {
        let reply = this.update(cx, |_, cx| core::lisp(op, cx)).ok()?;
        reply.await.ok()
    };
    // Without its package, the file needs another file of the project loaded first.
    let find = format!("(and (find-package {}) t)", lisp_string(&first.package));
    let op = Op::Eval {
        form: find,
        package: lisp::USER_PACKAGE.into(),
    };
    if !matches!(run(op, cx).await?, Reply::Evaluated { value, .. } if value == "T") {
        return None;
    }

    let file = path.display().to_string();
    let source = if outside { " from disk" } else { "" };
    let mut failed = HashSet::new();
    let mut done = Vec::new();
    // Coalton reads a .coal file whole: its forms are not Lisp forms alone.
    let whole = path.extension().is_some_and(|x| x == "coal");
    let message = if whole {
        let op = Op::CompileFile {
            path: file,
            load: true,
        };
        let Reply::Compiled { success, notes, .. } = run(op, cx).await? else {
            return None;
        };
        this.update(cx, |this, cx| {
            this.take_notes(&path, &text, None, notes, cx)
        })
        .ok()?;
        if success {
            Ok(format!("Compiled {}{source}", file_name(&path)))
        } else {
            failed.extend(reading.forms.iter().map(|f| &text[f.clone()]));
            Err(format!(
                "{} did not compile. See Problems.",
                file_name(&path)
            ))
        }
    } else {
        for Changed { form, package } in &changed {
            let code = &text[form.clone()];
            let offset = lisp::char_offset(&text, form.start);
            let op = Op::CompileForm {
                form: code.into(),
                package: package.clone(),
                buffer: file.clone(),
                file: Some(file.clone()),
                offset,
            };
            let compiled = match run(op, cx).await {
                Some(Reply::Compiled { success, notes, .. }) => {
                    let ok = success && !notes.iter().any(is_error);
                    let range = offset..=offset + code.chars().count() as i64;
                    this.update(cx, |this, cx| {
                        this.take_notes(&path, &text, Some(range), notes, cx)
                    })
                    .ok()?;
                    ok
                }
                _ => false,
            };
            if compiled {
                done.push(describe(&text, &reading, form));
            } else {
                failed.insert(code);
            }
        }
        match failed.len() {
            0 => Ok(format!("Compiled {}{source}", done.join(", "))),
            1 => Err("1 changed form did not compile. See Problems.".to_string()),
            n => Err(format!("{n} changed forms did not compile. See Problems.")),
        }
    };
    let forms = reading.forms.iter().map(|f| &text[f.clone()]);
    let has = forms
        .filter(|f| !failed.contains(f))
        .map(String::from)
        .collect();
    drop(failed);
    this.update(cx, |this, cx| {
        this.checks.compiled.insert(path.clone(), has);
        this.checks.last.insert(path.clone(), text);
        this.code_compiled(&path, cx);
        match message {
            Ok(message) => this.message = message.into(),
            Err(message) => {
                this.repl.update(cx, |repl, cx| {
                    repl.say(EntryKind::Error, message.clone(), cx)
                });
                this.message = message.into();
            }
        }
        // What other files use may have just been defined.
        this.check_open_files(cx);
        cx.notify();
    })
    .ok()
}

#[cfg(test)]
mod tests {
    use super::{changed_forms, describe, printed_lines};
    use crate::lisp::{Dialect, read};
    use std::collections::HashSet;

    const TEXT: &str = "(in-package :shapes)\n(defun area (r) (* r r))\n(defvar *n* 1)\n(print 1)";

    #[test]
    fn only_forms_lisp_lacks_compile() {
        let reading = read(Dialect::CommonLisp, TEXT);
        let all = changed_forms(TEXT, &reading, None);
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|c| c.package == "SHAPES"));
        let compiled = HashSet::from(["(defvar *n* 1)".to_string(), "(print 1)".to_string()]);
        let changed = changed_forms(TEXT, &reading, Some(&compiled));
        assert_eq!(changed.len(), 1);
        assert_eq!(&TEXT[changed[0].form.clone()], "(defun area (r) (* r r))");
    }

    #[test]
    fn forms_are_named_by_what_they_define() {
        let reading = read(Dialect::CommonLisp, TEXT);
        let names: Vec<_> = reading
            .forms
            .iter()
            .map(|f| describe(TEXT, &reading, f))
            .collect();
        assert_eq!(names[1..], ["area", "*n*", "(print 1)…"]);
    }

    #[test]
    fn printed_paths_read_back() {
        assert_eq!(
            printed_lines("\"src/a.lisp\nsrc/\\\"b\\\\.lisp\""),
            ["src/a.lisp", "src/\"b\\.lisp"]
        );
        assert!(printed_lines("\"\"").is_empty());
    }
}
