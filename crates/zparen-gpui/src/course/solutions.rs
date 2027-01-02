//! Runs every lesson's tests against the lesson's own answers, with SBCL and FiveAM or with Chez,
//! as the Learn panel does. Stubs must skip. Wrong answers must fail, and solutions must pass.
//! Code to fix must fail with every other exercise solved. A project can start on its own, so
//! its solutions must also pass with only its own lessons.
//!
//! They need SBCL, ocicl and Chez Scheme, so they run only when asked:
//! `cargo test -p zparen-gpui solutions -- --ignored`. The first run gets FiveAM with ocicl.

use super::files::{self, stub_with_variables};
use super::report::{Outcome, Report};
use super::{Course, Exercise, Lesson};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

const PACKAGE: &str = "learn-lisp";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Answers {
    Stubs,
    Wrong,
    Solutions,
    /// Solutions, but the code to fix is as the learner gets it.
    Unfixed,
}
use Answers::*;

/// The stub with NIL or #f in place of each call that says it is not written yet.
fn wrong(course: Course, stub: &str) -> String {
    let (stub, nothing) = match course {
        Course::Lisp => (stub_with_variables(stub), "nil"),
        Course::Scheme => (stub.to_string(), "#f"),
    };
    let mut out = String::new();
    let mut rest = stub.as_str();
    while let Some(at) = rest.find("(not-written-yet '") {
        let end = at + rest[at..].find(')').expect("the call ends");
        out += &rest[..at];
        out += nothing;
        rest = &rest[end + 1..];
    }
    out + rest
}

fn answered(lesson: &Lesson, answers: Answers) -> Lesson {
    let mut lesson = lesson.clone();
    for e in &mut lesson.exercises {
        match answers {
            Stubs => {}
            Wrong => e.stub = wrong(lesson.course, &e.stub),
            Unfixed if e.fix => {}
            Solutions | Unfixed => e.stub = e.solution.clone(),
        }
    }
    lesson
}

fn wanted(exercise: &Exercise, answers: Answers) -> &'static [Outcome] {
    match answers {
        // Code to fix may meet an earlier lesson's stub.
        Stubs if exercise.fix => &[Outcome::Skipped, Outcome::Failed],
        Stubs => &[Outcome::Skipped],
        Wrong => &[Outcome::Failed],
        Unfixed if exercise.fix => &[Outcome::Failed],
        Solutions | Unfixed => &[Outcome::Passed],
    }
}

struct Folder(PathBuf);

impl Folder {
    /// A course project with these lessons.
    fn with(course: Course, lessons: &[Lesson]) -> Self {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let nth = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("zparen-solutions-{}-{nth}", std::process::id());
        // SBCL knows a file by its real path, and /var is a link on a Mac.
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let folder = Self(temp.join(name));
        let reached: Vec<&Lesson> = lessons.iter().collect();
        let start = files::starting(course, PACKAGE).into_iter();
        let start = start.map(|file| (file.path, file.content));
        let more = lessons.iter().flat_map(|l| files::of(PACKAGE, l, &reached));
        for (path, text) in start.chain(more) {
            let path = folder.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        folder
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn output(command: &mut Command) -> String {
    let done = command.stdin(Stdio::null()).output().expect("it starts");
    let printed = String::from_utf8_lossy(&done.stdout).into_owned();
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{printed}\n{said}");
    printed
}

/// A folder with FiveAM and what it needs.
fn fiveam() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/zparen-learn");
        let folder = root.join("ocicl");
        let ready = || {
            let mut all = std::fs::read_dir(&folder).into_iter().flatten().flatten();
            all.any(|e| e.file_name().to_string_lossy().starts_with("fiveam"))
        };
        if !ready() {
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("ocicl.csv"), "").unwrap();
            output(
                Command::new("ocicl")
                    .args(["install", "fiveam"])
                    .current_dir(&root),
            );
            assert!(ready(), "ocicl did not install FiveAM");
        }
        std::fs::canonicalize(folder).unwrap()
    })
}

const RUN_LISP: &str = r#"
(let ((by-name (make-hash-table :test 'equal)))
  (dolist (r (fiveam:run (find-symbol "COURSE" "LEARN-LISP")))
    (let ((name (let ((s (fiveam::name (fiveam::test-case r))))
                  (format nil "~a::~a" (package-name (symbol-package s)) (symbol-name s))))
          (kind (typecase r
                  (fiveam::test-failure :failed)
                  (fiveam::test-skipped :skipped)
                  (fiveam::test-passed :passed))))
      (push (cons kind (ignore-errors (fiveam::reason r))) (gethash name by-name))))
  (maphash (lambda (name results)
             (let ((kinds (mapcar #'car results)))
               (format t "~&RESULT ~a ~(~a~) ~s~%" name
                       (cond ((member :failed kinds) :failed)
                             ((member :passed kinds) :passed)
                             (t :skipped))
                       (cdr (find :failed results :key #'car)))))
           by-name))"#;

type Results = HashMap<String, (Outcome, String)>;

fn run_lisp(lessons: &[Lesson]) -> Results {
    let folder = Folder::with(Course::Lisp, lessons);
    let registry = format!(
        "(asdf:initialize-source-registry '(:source-registry (:tree {:?}) (:directory {:?}) \
         :ignore-inherited-configuration))",
        format!("{}/", fiveam().display()),
        format!("{}/", folder.0.display())
    );
    let load = format!(
        "(handler-bind ((warning #'muffle-warning)) (asdf:load-system \"{PACKAGE}/tests\"))"
    );
    let mut sbcl = Command::new("sbcl");
    sbcl.args(["--noinform", "--non-interactive", "--no-userinit"]);
    for form in ["(require :asdf)", &registry, &load, RUN_LISP] {
        sbcl.args(["--eval", form]);
    }
    let printed = output(&mut sbcl);
    let line = |line: &str| {
        let mut parts = line.strip_prefix("RESULT ")?.splitn(3, ' ');
        let name = parts.next()?.to_string();
        let outcome = match parts.next()? {
            "passed" => Outcome::Passed,
            "failed" => Outcome::Failed,
            _ => Outcome::Skipped,
        };
        Some((name, (outcome, parts.next()?.to_string())))
    };
    printed.lines().filter_map(line).collect()
}

fn chez() -> &'static str {
    let runs = |name: &&str| {
        let version = Command::new(name).arg("--version").output();
        version.is_ok_and(|v| v.status.success())
    };
    let found = ["chez", "chezscheme", "scheme"].into_iter().find(runs);
    found.expect("Chez Scheme is installed")
}

fn run_scheme(lessons: &[Lesson]) -> Results {
    let folder = Folder::with(Course::Scheme, lessons);
    let mut run = Command::new(chez());
    run.args(["--script", "tests/run.ss", "--zparen"]);
    // It ends with an error when a test fails.
    let done = run.current_dir(&folder.0).stdin(Stdio::null()).output();
    let report = Report::read(&String::from_utf8_lossy(&done.unwrap().stdout));
    assert_eq!(report.unloaded, []);
    let tests = report.tests.into_iter();
    tests.map(|(name, how, why)| (name, (how, why))).collect()
}

fn check(lessons: &[&Lesson], answers: Answers) {
    let course = lessons[0].course;
    let written: Vec<Lesson> = lessons.iter().map(|l| answered(l, answers)).collect();
    let results = match course {
        Course::Lisp => run_lisp(&written),
        Course::Scheme => run_scheme(&written),
    };
    let mut wrong = Vec::new();
    for lesson in lessons {
        for e in &lesson.exercises {
            let name = match course {
                Course::Lisp => e.test_id(&lesson.package(PACKAGE)),
                Course::Scheme => e.name.clone(),
            };
            let got = results.get(&name);
            if !got.is_some_and(|(how, _)| wanted(e, answers).contains(how)) {
                wrong.push(format!("{} {name}: {got:?}", e.label));
            }
        }
    }
    assert!(wrong.is_empty(), "{answers:?}:\n{}", wrong.join("\n"));
}

fn check_all(course: Course, answers: Answers) {
    check(&course.lessons().iter().collect::<Vec<_>>(), answers);
}

fn check_projects(course: Course) {
    let firsts = course.lessons().iter().filter(|l| l.starts_project());
    let projects: Vec<_> = firsts.map(Lesson::project_lessons).collect();
    assert!(!projects.is_empty());
    for lessons in projects {
        check(&lessons, Solutions);
    }
}

macro_rules! runs {
    ($($name:ident: $check:expr;)*) => {
        $(
            #[test]
            #[ignore = "needs SBCL and ocicl, or Chez Scheme"]
            fn $name() {
                $check;
            }
        )*
    };
}

runs! {
    lisp_stubs_are_skipped: check_all(Course::Lisp, Stubs);
    lisp_wrong_answers_fail: check_all(Course::Lisp, Wrong);
    lisp_solutions_pass: check_all(Course::Lisp, Solutions);
    lisp_code_to_fix_fails: check_all(Course::Lisp, Unfixed);
    lisp_projects_pass_on_their_own: check_projects(Course::Lisp);
    scheme_stubs_are_skipped: check_all(Course::Scheme, Stubs);
    scheme_wrong_answers_fail: check_all(Course::Scheme, Wrong);
    scheme_solutions_pass: check_all(Course::Scheme, Solutions);
    scheme_code_to_fix_fails: check_all(Course::Scheme, Unfixed);
    scheme_projects_pass_on_their_own: check_projects(Course::Scheme);
}

/// The names that a lesson's code defines at the top level.
fn defined(lesson: &Lesson) -> Vec<String> {
    let solutions = lesson.exercises.iter().map(|e| e.solution.as_str());
    let code = lesson.given.as_deref().into_iter().chain(solutions);
    let name = |line: &str| {
        let (kind, rest) = line.strip_prefix('(')?.split_once(char::is_whitespace)?;
        if !["define", "define-syntax", "define-record-type"].contains(&kind) {
            return None;
        }
        let rest = rest.trim_start().trim_start_matches('(').trim_start();
        let end = rest.find(|c: char| c.is_whitespace() || "()[]".contains(c));
        Some(rest[..end.unwrap_or(rest.len())].to_string())
    };
    code.flat_map(|code| code.lines().filter_map(name))
        .collect()
}

/// The lessons share one top level.
#[test]
#[ignore = "needs Chez Scheme"]
fn scheme_lessons_define_only_new_names() {
    let mut seen: HashMap<String, &str> = HashMap::new();
    for lesson in Course::Scheme.lessons() {
        for name in defined(lesson) {
            let first = *seen.entry(name.clone()).or_insert(lesson.id);
            assert_eq!(first, lesson.id, "{name} is in both");
        }
    }
    assert!(seen.len() > 50, "{}", seen.len());
    let names: Vec<_> = seen.keys().map(|name| format!("|{name}|")).collect();
    let script = format!(
        "(for-each (lambda (s) (when (top-level-bound? s (scheme-environment)) (display s) \
         (newline))) '({}))",
        names.join(" ")
    );
    let file = std::env::temp_dir().join(format!("zparen-names-{}.ss", std::process::id()));
    std::fs::write(&file, script).unwrap();
    let printed = output(Command::new(chez()).arg("--script").arg(&file));
    std::fs::remove_file(&file).ok();
    assert_eq!(printed, "", "Chez has these names");
}

/// Each test uses its lesson's macro when it loads, so it needs that lesson's file before it.
#[test]
#[ignore = "needs Chez Scheme"]
fn scheme_lessons_load_before_any_test() {
    let first = &Course::Scheme.lessons()[0];
    let lessons: Vec<Lesson> = (1..=8)
        .map(|n| {
            let mut lesson = first.clone();
            lesson.id = Box::leak(format!("{n:02}-order").into_boxed_str());
            lesson.given = None;
            lesson.exercises.truncate(1);
            let e = &mut lesson.exercises[0];
            e.name = format!("order-macro-{n}");
            e.stub = format!(
                "(define-syntax {} (syntax-rules () [(_ x) (list x {n})]))",
                e.name
            );
            e.check = format!("(is (equal? '(a {n}) ({} 'a)))", e.name);
            lesson
        })
        .collect();
    let results = run_scheme(&lessons);
    assert_eq!(results.len(), 8);
    assert!(
        results.values().all(|(how, _)| *how == Outcome::Passed),
        "{results:?}"
    );
}
