//! The courses: lessons in Markdown, and what git says of the learner's progress in them.
//!
//! A lesson starts with front matter, then prose and examples. Each `## Exercise: Title` section
//! has one exercise: its task, then blocks marked `stub` or `fix`, `hint`, `solution` and
//! `check`. The learner's file starts with the stub. The check has what the test runs.

pub mod files;
pub mod report;
#[cfg(test)]
mod solutions;

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use zparen_core::course::CourseState;

/// Lesson files by name.
macro_rules! lessons {
    ($folder:literal: $($id:literal)*) => {
        &[$(($id, include_str!(concat!("../../../src/learn/", $folder, "/", $id, ".md")))),*]
    };
}

const LISP: &[(&str, &str)] = lessons!("lessons":
    "01-forms"
    "02-functions"
    "03-recursion"
    "04-iteration"
    "05-functional"
    "06-lists"
    "07-data"
    "08-control"
    "09-closures"
    "10-io"
    "11-symbols"
    "12-numbers"
    "13-macros"
    "14-conditions"
    "15-clos"
    "16-cells"
    "17-recalc"
    "18-compile"
    "19-speed"
    "20-bug-hunt"
    "21-clos-practice"
    "22-expect"
    "23-safe-macros"
    "24-deftest"
    "25-match"
    "26-queries"
    "27-compile-queries"
    "28-syntax"
);
const SCHEME: &[(&str, &str)] = lessons!("scheme":
    "01-expressions"
    "02-let-lambda"
    "03-conditionals"
    "04-recursion"
    "05-assignment"
    "06-tail-calls"
    "07-procedures"
    "08-mapping"
    "09-lists-vectors"
    "10-strings"
    "11-hashtables"
    "12-ports"
    "13-streams"
    "14-syntax-rules"
    "15-syntax-case"
    "16-continuations"
    "17-cps"
    "18-records"
    "19-conditions"
    "20-eval-apply"
    "21-derived-forms"
    "22-analyze"
    "23-lazy"
    "24-amb"
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Course {
    Lisp,
    Scheme,
}

pub struct Level {
    id: &'static str,
    pub title: &'static str,
    pub reading: &'static str,
}

const fn level(id: &'static str, title: &'static str, reading: &'static str) -> Level {
    Level { id, title, reading }
}

const LISP_LEVELS: [Level; 4] = [
    level("beginner", "Beginner", "ANSI Common Lisp, ch. 2–5"),
    level(
        "intermediate",
        "Intermediate",
        "ANSI Common Lisp, ch. 6–11 and 14",
    ),
    level(
        "advanced",
        "Advanced",
        "ANSI Common Lisp, ch. 11–14; On Lisp, ch. 2–5",
    ),
    level("master", "Master", "On Lisp, ch. 7–19"),
];

const SCHEME_LEVELS: [Level; 4] = [
    level("beginner", "Beginner", "TSPL4, ch. 2"),
    level("intermediate", "Intermediate", "TSPL4, ch. 3–7"),
    level("advanced", "Advanced", "TSPL4, ch. 3, 8, 9 and 11"),
    level("master", "Master", "SICP, ch. 4"),
];

impl Course {
    /// Every lesson, in order.
    pub fn lessons(self) -> &'static [Lesson] {
        static LISP_LESSONS: LazyLock<Vec<Lesson>> = LazyLock::new(|| read_all(LISP, Course::Lisp));
        static SCHEME_LESSONS: LazyLock<Vec<Lesson>> =
            LazyLock::new(|| read_all(SCHEME, Course::Scheme));
        match self {
            Course::Lisp => &LISP_LESSONS,
            Course::Scheme => &SCHEME_LESSONS,
        }
    }

    pub fn lesson(self, id: &str) -> Option<&'static Lesson> {
        self.lessons().iter().find(|l| l.id == id)
    }

    pub fn levels(self) -> &'static [Level] {
        match self {
            Course::Lisp => &LISP_LEVELS,
            Course::Scheme => &SCHEME_LEVELS,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Course::Lisp => "Lisp",
            Course::Scheme => "Scheme",
        }
    }

    /// What the menu and the panel call the course.
    pub fn learn(self) -> &'static str {
        match self {
            Course::Lisp => "Learn Lisp",
            Course::Scheme => "Learn Scheme",
        }
    }

    /// The name that a new project of the course gets.
    pub fn folder(self) -> &'static str {
        match self {
            Course::Lisp => "learn-lisp",
            Course::Scheme => "learn-scheme",
        }
    }

    /// The books to read online.
    pub fn books(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Course::Lisp => &[("On Lisp", "https://paulgraham.com/onlisp.html")],
            Course::Scheme => &[
                (
                    "The Scheme Programming Language",
                    "https://www.scheme.com/tspl4/",
                ),
                (
                    "SICP",
                    "https://sarabander.github.io/sicp/html/Chapter-4.xhtml",
                ),
            ],
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Course::Lisp => "lisp",
            Course::Scheme => "ss",
        }
    }
}

fn read_all(files: &[(&'static str, &str)], course: Course) -> Vec<Lesson> {
    let lessons = files.iter().map(|(id, text)| parse(id, text, course));
    lessons
        .collect::<Result<_, _>>()
        .expect("the lessons are well formed")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Exercise {
    /// The lesson's number and the exercise's, as git's trailers have it: "03/1".
    pub key: String,
    /// "3.1", for the learner.
    pub label: String,
    pub index: usize,
    pub title: String,
    pub prompt: String,
    /// What the exercise defines. Its test has the same name.
    pub name: String,
    pub stub: String,
    /// It starts as code with a bug, not as a stub.
    pub fix: bool,
    pub hint: Option<String>,
    pub solution: String,
    pub check: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lesson {
    pub course: Course,
    /// Such as `03-recursion`. It names the lesson's files and its branch.
    pub id: &'static str,
    pub number: usize,
    pub title: String,
    level: String,
    pub reading: Option<String>,
    /// The program that the lesson adds to, such as "Spreadsheet".
    pub project: Option<String>,
    /// Code at the top of the lesson's file.
    pub given: Option<String>,
    pub body: String,
    pub exercises: Vec<Exercise>,
}

impl Lesson {
    pub fn is_in(&self, level: &Level) -> bool {
        self.level == level.id
    }

    pub fn branch(&self) -> String {
        format!("lesson/{}", self.id)
    }

    fn file_name(&self) -> String {
        format!("{}.{}", self.id, self.course.extension())
    }

    pub fn source(&self) -> String {
        format!("src/{}", self.file_name())
    }

    pub fn tests(&self) -> String {
        format!("tests/{}", self.file_name())
    }

    /// The number as git's trailers have it.
    fn nn(&self) -> String {
        format!("{:02}", self.number)
    }

    /// The lessons of its project, in order. None when it is not part of one.
    pub fn project_lessons(&self) -> Vec<&'static Lesson> {
        let all = self.course.lessons().iter();
        all.filter(|l| self.project.is_some() && l.project == self.project)
            .collect()
    }

    /// Whether it begins a project, which can start without the lessons before it.
    pub fn starts_project(&self) -> bool {
        self.project_lessons()
            .first()
            .is_some_and(|l| l.id == self.id)
    }

    /// The package of its code. A project has its own, such as `learn-lisp.query-engine`.
    pub fn package(&self, course: &str) -> String {
        let Some(project) = &self.project else {
            return course.into();
        };
        let mut name = String::new();
        for c in project.to_lowercase().chars() {
            match c {
                'a'..='z' | '0'..='9' => name.push(c),
                _ if name.ends_with('-') => {}
                _ => name.push('-'),
            }
        }
        format!("{course}.{name}")
    }

    pub fn finish_message(&self) -> String {
        let nn = self.nn();
        format!(
            "Finish lesson {}: {}\n\nLesson: {nn}",
            self.number, self.title
        )
    }

    pub fn add_message(&self) -> String {
        format!("Add lesson {}: {}", self.number, self.title)
    }

    pub fn progress_message(&self) -> String {
        format!("Work in progress on lesson {}", self.number)
    }
}

impl Exercise {
    pub fn pass_message(&self) -> String {
        format!(
            "Pass {}: {}\n\nExercise: {}",
            self.label, self.title, self.key
        )
    }

    /// Its test in `package`, as FiveAM names it.
    pub fn test_id(&self, package: &str) -> String {
        format!("{package}::{}", self.name).to_uppercase()
    }
}

/// The text of the blocks marked `kind`, and the rest of `text`.
fn take_blocks(text: &str, kind: &str) -> (Vec<String>, String) {
    let mut blocks = Vec::new();
    let mut rest = String::new();
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let fence = line.strip_prefix("```").map(str::trim_end);
        if fence != Some(kind) {
            rest.push_str(line);
            // Another block may have a line that looks like this fence.
            if fence.is_some() {
                for line in lines.by_ref() {
                    rest.push_str(line);
                    if line.trim_end() == "```" {
                        break;
                    }
                }
            }
            continue;
        }
        let inside = lines.by_ref().take_while(|l| l.trim_end() != "```");
        let block: String = inside.collect();
        blocks.push(block.strip_suffix('\n').unwrap_or(&block).into());
    }
    (blocks, rest)
}

fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || "()[]".contains(c)
}

/// What the first definition in `code` defines.
fn defined(code: &str, course: Course) -> Option<String> {
    let heads: &[&str] = match course {
        Course::Lisp => &["defun", "defmacro", "defgeneric"],
        Course::Scheme => &["define", "define-syntax"],
    };
    let after_parens = code.match_indices('(').map(|(at, _)| &code[at + 1..]);
    let mut names = after_parens.filter_map(|form| {
        let form = form.trim_start();
        let (head, rest) = form.split_at(form.find(is_delimiter)?);
        if !heads.iter().any(|h| head.eq_ignore_ascii_case(h)) {
            return None;
        }
        let mut rest = rest.trim_start();
        // Scheme writes (define (name …)).
        if course == Course::Scheme {
            rest = rest.strip_prefix('(').unwrap_or(rest).trim_start();
        }
        let name = &rest[..rest.find(is_delimiter).unwrap_or(rest.len())];
        (!name.is_empty()).then(|| name.to_string())
    });
    let name = names.next()?;
    Some(match course {
        Course::Lisp => name.to_lowercase(),
        Course::Scheme => name,
    })
}

fn parse(id: &'static str, text: &str, course: Course) -> Result<Lesson, String> {
    let number = id.split_once('-').and_then(|(n, _)| n.parse().ok());
    let number: usize = number.ok_or_else(|| format!("{id}: a lesson is named NN-name"))?;
    let text = text.replace("\r\n", "\n");
    let mut fields = HashMap::new();
    let mut rest = text.as_str();
    if let Some((front, after)) = text
        .strip_prefix("---\n")
        .and_then(|t| t.split_once("\n---\n"))
    {
        rest = after;
        let pairs = front.lines().filter_map(|line| line.split_once(':'));
        fields.extend(pairs.map(|(name, value)| (name, value.trim().to_string())));
    }
    let mut field = |name| fields.remove(name).filter(|value| !value.is_empty());
    let level = field("level").unwrap_or_else(|| "beginner".into());
    if !LISP_LEVELS.iter().any(|l| l.id == level) {
        return Err(format!("{id}: unknown level {level}"));
    }

    let mut sections = Vec::new();
    let mut prose = String::new();
    for line in rest.split_inclusive('\n') {
        match line.strip_prefix("## Exercise:") {
            Some(title) => sections.push((title.trim().to_string(), String::new())),
            None => match sections.last_mut() {
                Some((_, section)) => section.push_str(line),
                None => prose.push_str(line),
            },
        }
    }
    let (given, body) = take_blocks(&prose, "given");
    let mut exercises = Vec::new();
    for (ix, (title, section)) in sections.into_iter().enumerate() {
        let one = |blocks: Vec<String>, what: &str| {
            let [block] = <[String; 1]>::try_from(blocks)
                .map_err(|_| format!("{id}: exercise \"{title}\" needs one {what} block"))?;
            Ok::<_, String>(block)
        };
        let (mut starts, section) = take_blocks(&section, "stub");
        let (fixes, section) = take_blocks(&section, "fix");
        let (hints, section) = take_blocks(&section, "hint");
        let (solutions, section) = take_blocks(&section, "solution");
        let (checks, prompt) = take_blocks(&section, "check");
        let fix = !fixes.is_empty();
        starts.extend(fixes);
        let stub = one(starts, "stub or fix")?;
        let index = ix + 1;
        exercises.push(Exercise {
            key: format!("{number:02}/{index}"),
            label: format!("{number}.{index}"),
            index,
            prompt: prompt.trim().into(),
            name: defined(&stub, course)
                .ok_or_else(|| format!("{id}: the stub of \"{title}\" defines nothing"))?,
            stub,
            fix,
            hint: hints.into_iter().next(),
            solution: one(solutions, "solution")?,
            check: one(checks, "check")?,
            title,
        });
    }
    Ok(Lesson {
        course,
        id,
        number,
        title: field("title").unwrap_or_else(|| id.into()),
        level,
        reading: field("reading"),
        project: field("project"),
        given: (!given.is_empty()).then(|| given.join("\n\n")),
        body: body.trim().into(),
        exercises,
    })
}

/// How far the learner is, as git records it.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// The lessons whose files the project has, in order.
    pub reached: Vec<&'static Lesson>,
    finished: HashSet<&'static str>,
    passed: HashSet<String>,
    /// The lesson whose branch is checked out.
    pub on: Option<&'static Lesson>,
    /// The lesson to go on with.
    pub current: Option<&'static Lesson>,
}

impl Progress {
    /// `sources` are the names of the files in the project's `src/`.
    pub fn read(course: Course, git: &CourseState, sources: &[String]) -> Self {
        let lessons = course.lessons();
        let has = |l: &&Lesson| sources.contains(&l.file_name());
        let reached: Vec<_> = lessons.iter().filter(has).collect();
        let finished: Vec<_> = lessons
            .iter()
            .filter(|l| git.finished.contains(&l.nn()))
            .collect();
        let is_done = |l: &Lesson| finished.iter().any(|f| f.id == l.id);
        let on = lessons
            .iter()
            .find(|l| git.branch.as_ref() == Some(&l.branch()));
        // A project can start ahead of the lessons before it, so several lessons can wait. The
        // one to go on with is the one checked out, else the last one started, else the one after
        // the last one finished, else the first.
        let open: Vec<_> = reached.iter().copied().filter(|l| !is_done(l)).collect();
        let started = open.iter().filter(|l| git.branches.contains(&l.branch()));
        let last_done = finished.last().map_or(0, |l| l.number);
        let current = on
            .filter(|l| !is_done(l))
            .or_else(|| started.copied().last())
            .or_else(|| open.iter().copied().find(|l| l.number > last_done))
            .or_else(|| open.first().copied());
        Self {
            reached,
            finished: finished.iter().map(|l| l.id).collect(),
            passed: git.passed.iter().cloned().collect(),
            on,
            current,
        }
    }

    pub fn has(&self, lesson: &Lesson) -> bool {
        self.reached.iter().any(|l| l.id == lesson.id)
    }

    pub fn is_on(&self, lesson: &Lesson) -> bool {
        self.on.is_some_and(|l| l.id == lesson.id)
    }

    pub fn done(&self, lesson: &Lesson) -> bool {
        self.finished.contains(lesson.id)
    }

    pub fn passed(&self, exercise: &Exercise) -> bool {
        self.passed.contains(&exercise.key)
    }

    /// How many of the lesson's exercises passed.
    pub fn passes(&self, lesson: &Lesson) -> usize {
        lesson.exercises.iter().filter(|e| self.passed(e)).count()
    }

    /// The lesson that an update brought, for a learner who finished all that the project has.
    pub fn waiting(&self, course: Course) -> Option<&'static Lesson> {
        let all_done = !self.reached.is_empty() && self.reached.iter().all(|l| self.done(l));
        let mut lessons = course.lessons().iter();
        lessons.find(|l| all_done && self.current.is_none() && !self.has(l))
    }
}

#[cfg(test)]
mod tests {
    use super::{Course, Lesson, Progress, defined, parse, take_blocks};
    use std::collections::HashSet;
    use zparen_core::course::CourseState;

    pub(super) const LESSON: &str = "---
title: Sample
level: beginner
reading: ANSI Common Lisp, 2.1
---
Some prose.

```lisp
(+ 1 2)
```

## Exercise: Double it

Define `(double x)`.

```stub
(defun double (x)
  (not-written-yet 'double))
```

```hint
Multiply.
```

```solution
(defun double (x) (* 2 x))
```

```check
(is (equal 4 (double 2)))
```
";

    #[test]
    fn a_lesson_has_prose_and_exercises() {
        let lesson = parse("04-sample", LESSON, Course::Lisp).unwrap();
        assert_eq!((lesson.number, lesson.title.as_str()), (4, "Sample"));
        assert_eq!(lesson.reading.as_deref(), Some("ANSI Common Lisp, 2.1"));
        assert!(lesson.body.contains("```lisp\n(+ 1 2)\n```"));
        let [exercise] = &lesson.exercises[..] else {
            panic!()
        };
        assert_eq!(
            (exercise.key.as_str(), exercise.label.as_str()),
            ("04/1", "4.1")
        );
        assert_eq!(exercise.name, "double");
        assert_eq!(exercise.prompt, "Define `(double x)`.");
        assert_eq!(exercise.hint.as_deref(), Some("Multiply."));
        assert_eq!(exercise.check, "(is (equal 4 (double 2)))");
        assert_eq!(exercise.test_id("p"), "P::DOUBLE");
        assert_eq!(
            exercise.pass_message(),
            "Pass 4.1: Double it\n\nExercise: 04/1"
        );
    }

    #[test]
    fn a_lesson_that_lacks_something_says_what() {
        let broken = LESSON.replace("```check", "```text");
        let why = parse("01-x", &broken, Course::Lisp).unwrap_err();
        assert!(why.contains("one check block"), "{why}");
        let twice = LESSON.replace("```hint", "```fix\n(defun f ())\n```\n\n```hint");
        let why = parse("01-x", &twice, Course::Lisp).unwrap_err();
        assert!(why.contains("one stub or fix"), "{why}");
        assert!(parse("x", LESSON, Course::Lisp).is_err());
    }

    #[test]
    fn blocks_of_one_kind_are_taken_out() {
        let text = "a\n```given\n(x)\n```\nb\n```text\n```given\n```\n";
        let (blocks, rest) = take_blocks(text, "given");
        assert_eq!(blocks, ["(x)"]);
        assert_eq!(rest, "a\nb\n```text\n```given\n```\n");
    }

    #[test]
    fn an_exercise_is_named_by_what_it_defines() {
        let lisp = |code| defined(code, Course::Lisp);
        let scheme = |code| defined(code, Course::Scheme);
        let point = "(defstruct point x y)\n(defun Point-distance (a b) nil)";
        assert_eq!(lisp(point).as_deref(), Some("point-distance"));
        assert_eq!(
            lisp("(defmacro while (test) nil)").as_deref(),
            Some("while")
        );
        assert_eq!(lisp("(print 1)"), None);
        assert_eq!(
            scheme("(define (count-leaves t) 0)").as_deref(),
            Some("count-leaves")
        );
        assert_eq!(
            scheme("(define make-ticker\n 0)").as_deref(),
            Some("make-ticker")
        );
        assert_eq!(scheme("(define-syntax swap! 0)").as_deref(), Some("swap!"));
        for odd in ["(", "(defun", "(defun ", "(define (", "é(defun é"] {
            lisp(odd);
            scheme(odd);
        }
    }

    #[test]
    fn every_lesson_file_is_in_its_course() {
        for (course, folder) in [(Course::Lisp, "lessons"), (Course::Scheme, "scheme")] {
            let folder = format!("{}/../../src/learn/{folder}", env!("CARGO_MANIFEST_DIR"));
            assert_eq!(
                std::fs::read_dir(folder).unwrap().count(),
                course.lessons().len()
            );
            for (ix, lesson) in course.lessons().iter().enumerate() {
                assert_eq!(lesson.number, ix + 1);
                assert!(!lesson.exercises.is_empty());
            }
            let names = course.lessons().iter().flat_map(|l| {
                let package = l.package("c");
                l.exercises
                    .iter()
                    .map(move |e| format!("{package} {}", e.name))
            });
            let names: Vec<_> = names.collect();
            let unique: HashSet<_> = names.iter().collect();
            assert_eq!(names.len(), unique.len());
        }
    }

    #[test]
    fn a_project_has_its_own_package() {
        let query = |l: &&Lesson| l.project.as_deref() == Some("Query engine");
        let lessons: Vec<_> = Course::Lisp.lessons().iter().filter(query).collect();
        assert_eq!(lessons[0].package("learn-lisp"), "learn-lisp.query-engine");
        assert_eq!(
            Course::Lisp.lessons()[0].package("learn-lisp"),
            "learn-lisp"
        );
        assert!(lessons[0].starts_project() && !lessons[1].starts_project());
        assert!(!Course::Lisp.lessons()[0].starts_project());
    }

    fn files(lessons: &[&Lesson]) -> Vec<String> {
        lessons.iter().map(|l| l.file_name()).collect()
    }

    fn texts(all: &[&str]) -> Vec<String> {
        all.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn progress_comes_from_git() {
        let [one, two, three, ..] = Course::Lisp.lessons() else {
            panic!()
        };
        let mut git = CourseState {
            branch: Some(two.branch()),
            branches: vec![one.branch(), two.branch()],
            finished: texts(&["01"]),
            passed: texts(&["01/1", "02/1"]),
            ..Default::default()
        };
        let read =
            |git: &CourseState, has: &[&Lesson]| Progress::read(Course::Lisp, git, &files(has));
        let progress = read(&git, &[one, two]);
        assert!(progress.done(one) && !progress.done(two));
        assert!(progress.is_on(two) && progress.current == Some(two));
        assert_eq!(
            (progress.passes(two), progress.waiting(Course::Lisp)),
            (1, None)
        );

        git.branch = Some("main".into());
        git.finished = texts(&["01", "02"]);
        assert_eq!(read(&git, &[one, two, three]).current, Some(three));
        let all_done = read(&git, &[one, two]);
        assert_eq!(all_done.waiting(Course::Lisp), Some(three));
        assert!(Progress::default().waiting(Course::Lisp).is_none());
    }

    #[test]
    fn a_project_started_ahead_goes_on() {
        let sheet = |l: &&Lesson| l.project.as_deref() == Some("Spreadsheet");
        let project: Vec<_> = Course::Lisp.lessons().iter().filter(sheet).collect();
        let (one, first, second) = (&Course::Lisp.lessons()[0], project[0], project[1]);
        let mut git = CourseState {
            branches: vec![first.branch()],
            ..Default::default()
        };
        let read = |git: &CourseState, has: &[&Lesson]| {
            Progress::read(Course::Lisp, git, &files(has)).current
        };
        assert_eq!(read(&git, &[one, first]), Some(first));
        git.finished = vec![first.number.to_string()];
        assert_eq!(read(&git, &[one, first, second]), Some(second));
        assert_eq!(read(&CourseState::default(), &[one, first]), Some(one));
    }
}
