//! The files of a course project: a file for each lesson, its tests, and what loads them.

use super::{Course, Exercise, Lesson};
use zparen_core::course::{CourseFile, MARKER};

const NOT_WRITTEN: &str = include_str!("not-written.ss");
const SUPPORT: &str = include_str!("support.ss");
/// How wide the text of a comment is.
const WIDTH: usize = 68;

/// The files that `lesson` brings to a project that then has the lessons in `reached`, as a path
/// in the project and the text.
pub fn of(package: &str, lesson: &Lesson, reached: &[&Lesson]) -> Vec<(String, String)> {
    let lists_lessons = match lesson.course {
        Course::Lisp => (format!("{package}.asd"), system(package, reached)),
        Course::Scheme => ("tests/run.ss".into(), run(reached)),
    };
    vec![
        (lesson.source(), source(package, lesson)),
        (lesson.tests(), tests(package, lesson)),
        lists_lessons,
    ]
}

/// The files of a new project, with its first lesson.
pub fn starting(course: Course, package: &str) -> Vec<CourseFile> {
    let first = &course.lessons()[0];
    let mut marker = serde_json::json!({ "version": 1, "package": package });
    let more: Vec<(&str, String)> = match course {
        Course::Lisp => vec![
            ("README.md", lisp_readme(package)),
            ("src/package.lisp", package_file(package)),
            ("src/not-written.lisp", not_written(package)),
            ("tests/support.lisp", support(package)),
        ],
        Course::Scheme => {
            marker["course"] = "scheme".into();
            vec![
                ("README.md", scheme_readme(package)),
                (".gitignore", "*.so\n*.wpo\n".into()),
                ("src/not-written.ss", NOT_WRITTEN.into()),
                ("tests/support.ss", SUPPORT.into()),
            ]
        }
    };
    let more = more.into_iter().map(|(path, text)| (path.into(), text));
    let files = std::iter::once((MARKER.to_string(), format!("{marker}\n")))
        .chain(more)
        .chain(of(package, first, &[first]));
    files
        .map(|(path, content)| CourseFile { path, content })
        .collect()
}

/// A task without its Markdown marks, as `;;;` lines. A block of code keeps its lines.
fn comment(text: &str) -> String {
    let mut lines = Vec::new();
    let mut part = String::new();
    let mut in_code = false;
    for line in text.lines().chain([""]) {
        let fence = line.starts_with("```");
        if in_code && !fence {
            lines.push(format!("  {line}"));
        } else if fence || line.trim().is_empty() {
            lines.extend(wrapped(&plain(&std::mem::take(&mut part))));
            in_code ^= fence;
        } else {
            part.push_str(line);
            part.push('\n');
        }
    }
    let lines = lines.iter().map(|line| format!(";;; {line}"));
    let lines = lines.map(|line| line.trim_end().to_string());
    lines.collect::<Vec<_>>().join("\n")
}

fn wrapped(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let count = |text: &str| text.chars().count();
        match lines.last_mut() {
            Some(line) if count(line) + count(word) < WIDTH => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.into()),
        }
    }
    lines
}

/// Text without the marks of inline code and of emphasis. A `*` in code stays.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['`', '*']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let marks = ["`", "**", "*"].into_iter().find(|m| rest.starts_with(m));
        let mark = marks.unwrap_or_default();
        let inside = rest[mark.len()..].split_once(mark);
        match inside.filter(|(text, _)| !text.is_empty()) {
            Some((text, after)) => {
                out.push_str(text);
                rest = after;
            }
            None => {
                out.push_str(mark);
                rest = &rest[mark.len()..];
            }
        }
    }
    out + rest
}

fn indent(text: &str, by: &str) -> String {
    let lines = text.split('\n').map(|line| match line {
        "" => String::new(),
        line => format!("{by}{line}"),
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn source(package: &str, lesson: &Lesson) -> String {
    let Lesson { number, title, .. } = lesson;
    let reading = lesson.reading.as_ref();
    let reading = reading.map_or(String::new(), |r| format!(" {r}."));
    let project = lesson.project.as_ref().map(|p| p.to_lowercase());
    let mut parts = vec![format!(
        ";;;; Lesson {number}: {title}\n;;;; Read the lesson in ZParen's Learn panel.{reading}\n"
    )];
    if lesson.course == Course::Lisp {
        if lesson.starts_project() {
            parts.push(project_package(package, lesson));
        }
        parts.push(format!("(in-package #:{})\n", lesson.package(package)));
    }
    if let Some(given) = &lesson.given {
        let whose = project.map_or(String::new(), |p| format!(" for the {p}"));
        parts.push(format!(
            ";;; Provided code{whose}. Read it: the exercises below use it.\n\
             ;;; Change it only where an exercise asks you to.\n\n{given}\n"
        ));
    }
    parts.extend(lesson.exercises.iter().map(|e| {
        let fix = if e.fix { " (fix this code)" } else { "" };
        let mut text = format!(";;; Exercise {}: {}{fix}\n", e.label, e.title);
        let task = comment(&e.prompt);
        if !task.is_empty() {
            text += &format!("{task}\n");
        }
        let passes_variables = lesson.course == Course::Lisp && !e.fix;
        let stub = match passes_variables {
            true => stub_with_variables(&e.stub),
            false => e.stub.clone(),
        };
        format!("{text}{stub}\n")
    }));
    parts.join("\n")
}

fn tests(package: &str, lesson: &Lesson) -> String {
    let Lesson { number, title, .. } = lesson;
    let mut parts = Vec::new();
    match lesson.course {
        Course::Lisp => {
            let own = lesson.package(package);
            // A project's tests are read in its package, so they name the course's helpers in full.
            let course = match own == package {
                true => String::new(),
                false => format!("{package}::"),
            };
            parts.push(format!(
                "(in-package #:{own})\n\n(fiveam:def-suite lesson-{number:02} :in {course}course \
                 :description \"Lesson {number}: {title}\")\n(fiveam:in-suite lesson-{number:02})\n"
            ));
            parts.extend(lesson.exercises.iter().map(|e| {
                let Exercise {
                    name, label, title, ..
                } = e;
                let checks = indent(&qualified(&e.check), "    ");
                format!(
                    "(fiveam:test {name}\n  \"Exercise {label}: {title}\"\n  \
                     ({course}checking {name}\n{checks}))\n"
                )
            }));
        }
        Course::Scheme => {
            parts.push(format!(
                ";;;; Lesson {number}: {title}. The checks of its exercises.\n"
            ));
            parts.extend(lesson.exercises.iter().map(|e| {
                let checks = indent(&e.check, "  ");
                format!(
                    ";; Exercise {}: {}\n(deftest {}\n{checks})\n",
                    e.label, e.title, e.name
                )
            }));
        }
    }
    parts.join("\n")
}

/// The checks with FiveAM's names in full, since the lesson's package does not use FiveAM.
fn qualified(check: &str) -> String {
    let names = ["is", "is-true", "is-false", "signals", "finishes"];
    let mut out = String::new();
    let mut rest = check;
    while let Some(at) = rest.find('(') {
        let (before, after) = rest.split_at(at + 1);
        out.push_str(before);
        let end = after.find(|c: char| c.is_whitespace() || c == ')');
        if end.is_some_and(|end| names.contains(&&after[..end])) {
            out.push_str("fiveam:");
        }
        rest = after;
    }
    out + rest
}

/// The byte after the list that starts at `start`.
fn list_end(code: &str, start: usize) -> Option<usize> {
    let mut depth = 0;
    for (at, c) in code[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 1 => return Some(start + at + 1),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The variables that a lambda list binds: `(a &optional (b 1))` gives a and b.
fn variables(list: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut depth = 0;
    let mut first = false;
    let mut start = None;
    for (at, c) in list.char_indices() {
        if c.is_whitespace() || c == '(' || c == ')' {
            if let Some(from) = start.take() {
                let word = &list[from..at];
                if !word.starts_with('&') && (depth == 1 || first) {
                    found.push(word);
                }
                first = false;
            }
            match c {
                '(' => {
                    depth += 1;
                    first = depth > 1;
                }
                ')' => depth -= 1,
                _ => {}
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    found
}

/// A stub that passes the function's variables to NOT-WRITTEN-YET, so none goes unused. A stub
/// macro expands into the call: an error while it expands would reach a check as an error of the
/// compiler, not as a stub to skip.
pub(super) fn stub_with_variables(stub: &str) -> String {
    const CALL: &str = "(not-written-yet '";
    let mut out = String::new();
    let mut rest = stub;
    while let Some(call) = rest.find(CALL) {
        let Some(end) = rest[call..].find(')').map(|end| call + end) else {
            break;
        };
        let target = &rest[call + CALL.len()..end];
        let definition = rest[..call].rfind("(def").and_then(|at| {
            let list = at + rest[at..call].find(' ')?;
            let kind = &rest[at + 1..list];
            let list = at + rest[at + 1..call].find('(')? + 1;
            Some((kind, variables(&rest[list..list_end(rest, list)?])))
        });
        out.push_str(&rest[..call]);
        match definition {
            Some(("defmacro", names)) => {
                let quoted = names.iter().map(|name| format!(" ',{name}"));
                out += &format!("`{CALL}{target}{})", quoted.collect::<String>());
            }
            Some((_, names)) => {
                let names = names.iter().map(|name| format!(" {name}"));
                out += &format!("{CALL}{target}{})", names.collect::<String>());
            }
            None => out += &rest[call..=end],
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

/// The package that a project's first lesson defines.
fn project_package(package: &str, lesson: &Lesson) -> String {
    let name = lesson.project.as_deref().unwrap_or_default().to_lowercase();
    let lessons = lesson.project_lessons();
    let (first, last) = (lesson.number, lessons.last().map_or(0, |l| l.number));
    format!(
        ";;; The {name} has a package of its own, as a program would (lesson 11).
;;; The project's later lessons are in it too.
(defpackage #:{}
  (:use #:cl)
  (:import-from #:{package} #:not-written-yet)
  (:documentation \"The {name} project, lessons {first} to {last}.\"))
",
        lesson.package(package)
    )
}

fn system(package: &str, reached: &[&Lesson]) -> String {
    let files = |first: &[&str]| {
        let names = first.iter().copied().chain(reached.iter().map(|l| l.id));
        let files = names.map(|name| format!("(:file \"{name}\")"));
        files
            .collect::<Vec<_>>()
            .join("\n                             ")
    };
    let (sources, tests) = (files(&["package", "not-written"]), files(&["support"]));
    format!(
        ";;;; Written by ZParen's Learn panel, which adds each lesson here as you reach it.

(defsystem \"{package}\"
  :description \"A course in Common Lisp, after ANSI Common Lisp and On Lisp\"
  :serial t
  :components ((:module \"src\"
                :serial t
                :components ({sources})))
  :in-order-to ((test-op (test-op \"{package}/tests\"))))

(defsystem \"{package}/tests\"
  :depends-on (\"{package}\" \"fiveam\")
  :serial t
  :components ((:module \"tests\"
                :serial t
                :components ({tests})))
  :perform (test-op (o c) (symbol-call :fiveam :run! (find-symbol* :course :{package}))))
"
    )
}

fn package_file(package: &str) -> String {
    format!(
        "(defpackage #:{package}
  (:use #:cl)
  (:documentation \"Your answers to the course's exercises, one file per lesson.\"))
"
    )
}

/// The key that runs the tests.
fn test_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘U"
    } else {
        "Ctrl+Shift+T"
    }
}

fn not_written(package: &str) -> String {
    let key = test_key();
    format!(
        "(in-package #:{package})

;;; Each exercise starts as a stub that signals NOT-WRITTEN-YET. The tests
;;; skip an exercise while it does, so {key} shows what is left to write.

(define-condition not-written-yet (error)
  ((name :initarg :name :reader not-written-name))
  (:report (lambda (c stream)
             (format stream \"~(~a~) is not written yet. Write it in this lesson's file, then evaluate it.\"
                     (not-written-name c)))))

(defun not-written-yet (name &rest arguments)
  \"Signals that NAME is still a stub. The stub passes its ARGUMENTS, so none goes unused.\"
  (declare (ignore arguments))
  (error 'not-written-yet :name name))
"
    )
}

fn support(package: &str) -> String {
    format!(
        "(in-package #:{package})

(fiveam:def-suite course :description \"Every lesson's tests.\")

(defmacro checking (name &body checks)
  \"Runs CHECKS with a time limit. While NAME is a stub the test is skipped,
and an error, an endless loop or a stack overflow fails it.
Only SBCL has the time limit.\"
  `(handler-case (#+sbcl sb-ext:with-timeout #+sbcl 5 #-sbcl progn ,@checks)
     (not-written-yet ()
       (fiveam:skip \"~(~a~) is not written yet.\" ',name))
     #+sbcl
     (sb-ext:timeout ()
       (fiveam:fail \"~(~a~) did not finish in 5 seconds. Is there an endless loop?\" ',name))
     (serious-condition (e)
       (fiveam:fail \"~a\" e))))
"
    )
}

fn lisp_readme(package: &str) -> String {
    let key = test_key();
    format!(
        "# {package}

A course in Common Lisp, made by [ZParen](https://github.com/j3aiapps/zparen).
It follows the order of Paul Graham's *ANSI Common Lisp* and *On Lisp*.

Open the Learn panel (Help ▸ Learn Lisp) to read each lesson.

- `src/` holds a file per lesson. Each exercise starts as a stub; replace it
  with your answer and evaluate it.
- `tests/` holds the FiveAM tests that check each exercise. Read them: they
  say exactly what each function must do. {key} runs them all.
- Git records your progress. Each lesson is a branch, `lesson/NN-name`; each
  passed exercise is a commit with an `Exercise:` trailer; a finished lesson
  is merged into `main`, and the next lesson's files are added there.
"
    )
}

fn scheme_readme(package: &str) -> String {
    format!(
        "# {package}

A course in Scheme, made by [ZParen](https://github.com/j3aiapps/zparen).
It follows R. Kent Dybvig's *The Scheme Programming Language* (4th edition),
and chapter 4 of *Structure and Interpretation of Computer Programs*.

Open the Learn panel (Help ▸ Learn Lisp) to read each lesson.

- `src/` holds a file per lesson. Each exercise starts as a stub; replace it
  with your answer and evaluate it.
- `tests/` holds the checks for each exercise. Read them: they say exactly
  what each procedure must do. From this folder, run them all with:

      chez --script tests/run.ss

  or only some of them, by name: `chez --script tests/run.ss our-length`.
- Git records your progress. Each lesson is a branch, `lesson/NN-name`; each
  passed exercise is a commit with an `Exercise:` trailer; a finished lesson
  is merged into `main`, and the next lesson's files are added there.
"
    )
}

/// The file that loads the lessons reached and runs their tests.
fn run(reached: &[&Lesson]) -> String {
    let names = reached.iter().map(|l| format!("\"{}\"", l.id));
    let names = names.collect::<Vec<_>>().join("\n   ");
    format!(
        ";;;; Written by ZParen's Learn panel, which adds each lesson here as you reach it.
;;;; From the project's folder, run every test with
;;;;   chez --script tests/run.ss
;;;; or only some, by name: chez --script tests/run.ss our-length

(load \"tests/support.ss\")

(run-course
 '({names}))
"
    )
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::super::tests::LESSON;
    use super::{Course, Lesson, comment, of, plain, starting, stub_with_variables, variables};

    fn sample(course: Course, text: &str) -> Lesson {
        parse("04-sample", text, course).unwrap()
    }

    #[test]
    fn a_lessons_file_has_its_stubs_under_their_tasks() {
        let lesson = sample(Course::Lisp, LESSON);
        let files = of("learn-lisp", &lesson, &[&lesson]);
        let [(source, stubs), (tests, checks), (system, asd)] = &files[..] else {
            panic!()
        };
        assert_eq!(
            (source.as_str(), tests.as_str(), system.as_str()),
            (
                "src/04-sample.lisp",
                "tests/04-sample.lisp",
                "learn-lisp.asd"
            )
        );
        assert!(stubs.contains("(in-package #:learn-lisp)"));
        assert!(stubs.contains(
            ";;; Exercise 4.1: Double it\n;;; Define (double x).\n(defun double (x)\n  \
             (not-written-yet 'double x))"
        ));
        assert!(checks.contains(
            "(fiveam:test double\n  \"Exercise 4.1: Double it\"\n  (checking double\n    \
             (fiveam:is (equal 4 (double 2)))))"
        ));
        assert!(asd.contains("(:file \"04-sample\")"));
    }

    #[test]
    fn a_projects_first_lesson_makes_its_package() {
        let query = |l: &&Lesson| l.project.as_deref() == Some("Query engine");
        let lessons: Vec<_> = Course::Lisp.lessons().iter().filter(query).collect();
        let first = &of("learn-lisp", lessons[0], &lessons)[0].1;
        let made = first.find(
            "(defpackage #:learn-lisp.query-engine\n  (:use #:cl)\n  \
             (:import-from #:learn-lisp #:not-written-yet)",
        );
        assert!(made < first.find("(in-package #:learn-lisp.query-engine)"));
        let second = of("learn-lisp", lessons[1], &lessons);
        assert!(!second[0].1.contains("(defpackage"));
        assert!(second[1].1.contains(":in learn-lisp::course"));
        assert!(second[1].1.contains("(learn-lisp::checking "));
    }

    #[test]
    fn a_new_project_has_the_first_lesson_only() {
        let files = starting(Course::Lisp, "my-course");
        assert_eq!(files[0].path, ".zparen-course");
        assert_eq!(
            files[0].content,
            "{\"version\":1,\"package\":\"my-course\"}\n"
        );
        let in_src = files.iter().filter(|f| f.path.starts_with("src/"));
        assert_eq!(in_src.count(), 3);

        let files = starting(Course::Scheme, "learn-scheme");
        assert!(files[0].content.contains("\"course\":\"scheme\""));
        assert!(files.iter().any(|f| f.path == "tests/run.ss"));
        let lisp = |path: &str| path.ends_with(".lisp") || path.ends_with(".asd");
        assert!(!files.iter().any(|f| lisp(&f.path)));
    }

    #[test]
    fn a_scheme_lesson_has_deftests() {
        let text = LESSON
            .replace("(defun double (x)", "(define (double x)")
            .replace("(is (equal ", "(is (equal? ");
        let lesson = sample(Course::Scheme, &text);
        let files = of("learn-scheme", &lesson, &[&lesson]);
        assert!(
            files[1]
                .1
                .contains("(deftest double\n  (is (equal? 4 (double 2))))")
        );
        assert!(files[0].1.contains("(not-written-yet 'double))"));
        assert!(files[2].1.contains("'(\"04-sample\"))"));
    }

    #[test]
    fn a_stub_passes_its_variables_on() {
        let stub = |head: &str, name: &str| {
            stub_with_variables(&format!("{head}\n  (not-written-yet '{name}))"))
        };
        assert_eq!(
            stub("(defun double (x)", "double"),
            "(defun double (x)\n  (not-written-yet 'double x))"
        );
        assert!(
            stub("(defun f (a &optional (b 1) &key c)", "f").contains("(not-written-yet 'f a b c)")
        );
        assert!(stub("(defstruct point x y)\n(defun g ()", "g").ends_with("(not-written-yet 'g))"));
        assert!(
            stub("(defmethod area ((s circle) scale)", "area")
                .contains("(not-written-yet 'area s scale)")
        );
        assert!(
            stub("(defmacro my-while (test &body body)", "my-while")
                .contains("`(not-written-yet 'my-while ',test ',body)")
        );
        assert_eq!(variables("(list &rest more)"), ["list", "more"]);
        for odd in ["(not-written-yet '", "(def (not-written-yet 'é)", "é"] {
            assert!(!stub_with_variables(odd).is_empty());
        }
    }

    #[test]
    fn a_task_is_a_comment_without_marks() {
        assert_eq!(
            plain("Use `(* a b)`, **not** *this*."),
            "Use (* a b), not this."
        );
        assert_eq!(plain("2 * 3 `é"), "2 * 3 `é");
        let long = comment(&format!("{}\n\nEnd.", "word ".repeat(20)));
        assert_eq!(
            comment("So:\n```lisp\n(f\n  *x*)\n```\nThen."),
            ";;; So:\n;;;   (f\n;;;     *x*)\n;;; Then."
        );
        let lines: Vec<_> = long.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| l.len() <= 72));
        assert_eq!(lines[2], ";;; End.");
    }
}
