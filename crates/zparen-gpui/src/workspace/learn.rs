//! The steps of a course: starting, checking and finishing lessons, with git as the record of
//! the learner's progress.

use super::right::Side;
use super::*;
use crate::course::files as lesson_files;
use crate::course::report::{Outcome, Report};
use crate::course::{Course, Exercise, Lesson, Progress};
use crate::learn::{self, Checked, LearnEvent, NEEDS_GIT, OpenCourse, Status};
use tokio::sync::oneshot;
use zparen_core::assistant::EditorContext;
use zparen_core::course::{CourseGitOp, CourseGitReply, CourseState};
use zparen_core::ops::{TestKind, TestNode, TestRef, TestRun, TestStatus};

const COURSE_HISTORY: &str = "course history";
/// The lesson of the Lisp course on restarts, which the debugger's help leads to.
const RESTARTS: &str = "14-conditions";

type Done<T = ()> = Result<T, String>;

/// A series of steps in one course project. It ends when the project closes.
struct Steps<'a> {
    this: WeakEntity<Workspace>,
    at: OpenCourse,
    cx: &'a mut AsyncWindowContext,
}

/// The test called `name`, in any suite.
fn find_test<'a>(nodes: &'a [TestNode], name: &str) -> Option<&'a TestNode> {
    nodes.iter().find_map(|node| {
        let it = node.kind == TestKind::Test && node.name.eq_ignore_ascii_case(name);
        it.then_some(node)
            .or_else(|| find_test(&node.children, name))
    })
}

/// Why a test failed or was skipped: its own message and those of its checks.
fn reasons(test: &TestNode) -> String {
    let checks = test.children.iter().filter(|c| c.status == test.status);
    let all = test
        .message
        .iter()
        .chain(checks.filter_map(|c| c.message.as_ref()));
    let all: Vec<_> = all.map(String::as_str).collect();
    all.join("\n\n").trim().to_string()
}

/// Says where the running Lisp has `name`, from the files of its definitions, when that is of
/// use to a learner whose answer belongs in `source`.
fn defined_elsewhere(name: &str, source: &str, files: &[Option<String>]) -> Option<String> {
    let mut named = files.iter().flatten();
    if files.is_empty() {
        return None;
    }
    if named.clone().any(|f| Path::new(f).ends_with(source)) {
        return Some(format!(
            "{name} is in {source}. Something it uses may be defined only in your Lisp, for \
             example in the REPL."
        ));
    }
    if named.clone().next().is_none() {
        return Some(format!(
            "Your Lisp has {name} from the REPL, not from {source}."
        ));
    }
    let mut others: Vec<String> = Vec::new();
    for file in named.by_ref() {
        let file = crate::recent::name(Path::new(file));
        if !others.contains(&file) {
            others.push(file);
        }
    }
    Some(format!(
        "Your Lisp has {name} from {}, not from {source}.",
        others.join(", ")
    ))
}

/// The question that asks the assistant for a hint.
fn question(lesson: &Lesson, exercise: &Exercise, last: Option<&Checked>) -> String {
    let (course, checks) = match lesson.course {
        Course::Lisp => ("Lisp course", "FiveAM test is"),
        Course::Scheme => ("Scheme course (Chez Scheme)", "checks are"),
    };
    let said = last.filter(|last| last.status != Status::Passed);
    let said = said.map(|last| format!("The last check said:\n{}", last.message));
    let parts = [
        Some(format!(
            "I'm working through ZParen's {course}, lesson {} ({}), exercise {}: \"{}\".",
            lesson.number, lesson.title, exercise.label, exercise.title
        )),
        Some(format!("The task: {}", exercise.prompt)),
        said,
        Some(format!(
            "My answer is the definition of {} in {}, and its {checks} in {}.",
            exercise.name,
            lesson.source(),
            lesson.tests()
        )),
        Some(
            "Please give me a hint, not the answer. Read my code and the test with your tools, \
             and point me at what to think about next."
                .into(),
        ),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n")
}

fn failed(status: Status, message: impl Into<String>) -> Checked {
    Checked {
        status,
        message: message.into(),
    }
}

const PASSED: Checked = Checked {
    status: Status::Passed,
    message: String::new(),
};

impl Steps<'_> {
    /// Fails when the project is no longer the course.
    fn update<R>(
        &mut self,
        change: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> Done<R> {
        let root = &self.at.root;
        let done = self.this.update_in(self.cx, |this, window, cx| {
            let same = this.project.as_ref() == Some(root);
            same.then(|| change(this, window, cx))
        });
        let done = done.ok().flatten();
        done.ok_or_else(|| "The course project closed.".into())
    }

    fn learn<R>(
        &mut self,
        change: impl FnOnce(&mut learn::Learn, &mut Context<learn::Learn>) -> R,
    ) -> Done<R> {
        self.update(|this, _, cx| this.learn.update(cx, change))
    }

    async fn request(&mut self, request: Request) -> Done<Response> {
        self.update(|_, _, cx| core::request(request, cx))?.await
    }

    async fn lisp(&mut self, op: Op) -> Done<Reply> {
        self.update(|_, _, cx| core::lisp(op, cx))?.await
    }

    async fn git(&mut self, op: CourseGitOp) -> Done<CourseGitReply> {
        match self.request(Request::CourseGit { op }).await? {
            Response::CourseGit { reply } => Ok(reply),
            _ => Err("git did not answer".into()),
        }
    }

    async fn state(&mut self) -> Done<CourseState> {
        match self.git(CourseGitOp::State).await? {
            CourseGitReply::State(state) if state.git => Ok(state),
            _ => Err(NEEDS_GIT.into()),
        }
    }

    async fn switch(&mut self, branch: &str, create: bool) -> Done {
        let branch = branch.into();
        self.git(CourseGitOp::Switch { branch, create }).await?;
        self.follow_disk(&[])
    }

    async fn commit(&mut self, message: String, paths: Vec<String>, allow_empty: bool) -> Done {
        let commit = CourseGitOp::Commit {
            message,
            paths,
            allow_empty,
        };
        self.git(commit).await?;
        self.update(|this, _, cx| this.refresh_git(cx))
    }

    /// Shows what a step changed in the open files and in the file tree.
    fn follow_disk(&mut self, new: &[String]) -> Done {
        let new: Vec<_> = new.iter().map(|file| self.at.path(file)).collect();
        self.update(|this, window, cx| {
            let paths = this.tabs.iter().map(|t| t.path.clone()).chain(new);
            let paths = paths.map(|p| p.display().to_string()).collect();
            this.files_changed(paths, window, cx);
            this.refresh_git(cx);
        })
    }

    async fn save_all(&mut self) -> Done {
        match Workspace::save_changed(&self.this, self.cx).await {
            true => Ok(()),
            false => Err("A file could not be saved.".into()),
        }
    }

    async fn open(&mut self, file: &str) -> Done {
        let path = self.at.path(file);
        let Some(content) = Workspace::content_of(&self.this, &path, self.cx).await else {
            return Err(format!("Could not open {file}"));
        };
        self.update(|this, window, cx| {
            // An open file has its own saved text; this one is used for a file that is not open.
            this.add_tab(path, content, window, cx)
        })
    }

    /// Before the branch changes: saves the open files, and commits what is left on a branch of
    /// the course, so no work is lost. False when the user stays.
    async fn leave_branch(&mut self, to: &str) -> Done<bool> {
        self.save_all().await?;
        let git = self.state().await?;
        let branch = git.branch.unwrap_or_default();
        let of_course = branch == "main" || branch.starts_with("lesson/");
        if !of_course && !branch.is_empty() {
            let answer = self.update(|_, window, cx| {
                window.prompt(
                    PromptLevel::Info,
                    &format!("Switch to {to}?"),
                    Some(&format!("You are on {branch}. Your work there is kept.")),
                    &["Switch", "Cancel"],
                    cx,
                )
            })?;
            return Ok(answer.await == Ok(0));
        }
        if of_course && git.dirty {
            let lessons = self.at.course.lessons();
            let lesson = lessons.iter().find(|l| l.branch() == branch);
            let message = lesson.map(Lesson::progress_message);
            let message = message.unwrap_or_else(|| "Work in progress".into());
            self.commit(message, Vec::new(), false).await?;
        }
        Ok(true)
    }

    /// Goes to `main`. False when the user stays.
    async fn go_to_main(&mut self) -> Done<bool> {
        if self.state().await?.branch.as_deref() != Some("main") {
            if !self.leave_branch("main").await? {
                return Ok(false);
            }
            self.switch("main", false).await?;
        }
        Ok(true)
    }

    /// The lessons whose files the project has.
    fn reached(&self) -> Vec<&'static Lesson> {
        let git = CourseState::default();
        Progress::read(self.at.course, &git, &self.at.sources()).reached
    }

    /// Loads the course's code in the running Lisp. A file that does not compile is reported,
    /// and the debugger does not open.
    async fn load(&mut self) -> Done {
        let loaded = match self.at.course {
            Course::Lisp => self.load_lisp().await,
            Course::Scheme => self.load_scheme().await,
        };
        self.update(|this, _, cx| this.code_loaded(cx))?;
        loaded.map_err(|why| format!("The course did not load: {why}"))
    }

    async fn load_lisp(&mut self) -> Done {
        // ASDF counts write dates in whole seconds, so a file changed in the second that its
        // fasl was written would load that fasl, with the old definitions.
        let tests = lisp_string(&format!("{}/tests", self.at.package));
        let form = format!(
            "(handler-case (progn (zparen::drop-unsure-fasls {tests}) (asdf:load-system {tests}) \
             :ok)\n  (error (e) (format t \"~a\" e) :failed))"
        );
        let package = "COMMON-LISP-USER".into();
        match self.lisp(Op::Eval { form, package }).await? {
            Reply::Evaluated { value, .. } if value.trim() == ":OK" => Ok(()),
            Reply::Evaluated { output, .. } => Err(match output.trim() {
                "" => "Lisp does not say why.".into(),
                why => why.into(),
            }),
            _ => Err("Lisp did not answer.".into()),
        }
    }

    /// Compiles the course's files into the running Chez, in order.
    async fn load_scheme(&mut self) -> Done {
        let lessons = self.reached().into_iter().map(Lesson::source);
        let files: Vec<_> = std::iter::once("src/not-written.ss".to_string())
            .chain(lessons)
            .collect();
        for file in files {
            let path = self.at.path(&file).display().to_string();
            let op = Op::CompileFile { path, load: true };
            match self.lisp(op).await? {
                Reply::Compiled { success: true, .. } => {}
                _ => return Err(format!("{file} did not load.")),
            }
        }
        Ok(())
    }

    /// The package that has the lesson's code in the running Lisp: the project's own, or else
    /// the course's. None when the course is not loaded. Lisp stops in the debugger on a
    /// package that it does not have.
    async fn loaded_package(&mut self, lesson: Option<&Lesson>) -> Done<Option<String>> {
        if self.at.course == Course::Scheme {
            return Ok(None);
        }
        let Reply::Names { items } = self.lisp(Op::ListPackages).await? else {
            return Ok(None);
        };
        let course = &self.at.package;
        let own = lesson.map(|l| l.package(course));
        let mut names = own.iter().chain([course]);
        let has = |name: &&String| items.iter().any(|p| p.eq_ignore_ascii_case(name));
        Ok(names.find(has).cloned())
    }

    /// The package that the lesson's code belongs in.
    fn package_of(&self, lesson: Option<&Lesson>) -> String {
        let course = &self.at.package;
        lesson.map_or_else(|| course.clone(), |l| l.package(course))
    }

    /// Loads the course unless Lisp has the lesson's package.
    async fn load_if_needed(&mut self, lesson: Option<&Lesson>) -> Done {
        if self.loaded_package(lesson).await? != Some(self.package_of(lesson)) {
            self.load().await?;
        }
        Ok(())
    }

    /// Puts the REPL in the lesson's package, if Lisp has it.
    async fn use_package(&mut self, lesson: Option<&Lesson>) -> Done {
        if let Some(name) = self.loaded_package(lesson).await? {
            let enter = |this: &mut Workspace, _: &mut Window, cx: &mut Context<Workspace>| {
                this.enter_package(name.to_uppercase(), cx)
            };
            self.update(enter)?.await?;
        }
        Ok(())
    }

    /// Goes to the lesson's branch, which is made from `main` when it is new, opens its file and
    /// loads the course.
    async fn enter(&mut self, lesson: &'static Lesson) -> Done {
        let (git, branch) = (self.state().await?, lesson.branch());
        if git.branch.as_ref() != Some(&branch) {
            if !self.leave_branch(&branch).await? {
                return Ok(());
            }
            let create = !git.branches.contains(&branch);
            self.switch(&branch, create).await?;
        }
        self.learn(|learn, cx| learn.show(Some(lesson), cx))?;
        self.open(&lesson.source()).await?;
        self.load().await?;
        self.use_package(Some(lesson)).await
    }

    /// Writes the lesson's files on `main` and commits them, unless they are there.
    async fn add(&mut self, lesson: &'static Lesson) -> Done {
        let mut reached = self.reached();
        if reached.iter().any(|l| l.id == lesson.id) {
            return Ok(());
        }
        reached.push(lesson);
        reached.sort_by_key(|l| l.number);
        let files = lesson_files::of(&self.at.package, lesson, &reached);
        let paths: Vec<_> = files.iter().map(|(path, _)| path.clone()).collect();
        for (path, content) in files {
            let path = self.at.path(&path).display().to_string();
            self.request(Request::WriteFile { path, content }).await?;
        }
        self.commit(lesson.add_message(), paths.clone(), false)
            .await?;
        self.follow_disk(&paths)?;
        self.learn(|learn, _| learn.arrived = Some(lesson.id))
    }

    /// Adds a lesson that starts a project, without the lessons before it, and goes there.
    async fn start_project(&mut self, first: &'static Lesson) -> Done {
        if self.go_to_main().await? {
            self.add(first).await?;
            self.enter(first).await?;
        }
        Ok(())
    }

    async fn add_waiting(&mut self, lesson: &'static Lesson) -> Done {
        if !self.go_to_main().await? {
            return Ok(());
        }
        self.add(lesson).await?;
        self.learn(|learn, cx| learn.show(Some(lesson), cx))?;
        self.load().await
    }

    /// Merges the lesson into `main` and adds the next one there.
    async fn finish(&mut self, lesson: &'static Lesson) -> Done {
        if !self.leave_branch("main").await? {
            return Ok(());
        }
        self.switch("main", false).await?;
        let merge = CourseGitOp::Merge {
            branch: lesson.branch(),
            message: lesson.finish_message(),
        };
        let merged = self.git(merge).await;
        self.follow_disk(&[])?;
        merged?;
        if let Some(next) = lesson.course.lessons().get(lesson.number) {
            self.add(next).await?;
        }
        self.load().await
    }

    /// Makes the running Lisp ready for the lesson, as Start Lesson does.
    async fn follow(&mut self, lesson: &'static Lesson) -> Done {
        match self.at.course {
            Course::Lisp => self.load_if_needed(Some(lesson)).await?,
            Course::Scheme => self.load().await?,
        }
        self.use_package(Some(lesson)).await
    }

    /// Compiles the lesson's file into the running Lisp. Its notes show in Problems.
    async fn compile(&mut self, lesson: &Lesson) -> Done<bool> {
        let path = self.at.path(&lesson.source());
        let (done, compiled) = oneshot::channel();
        self.update(|this, _, cx| {
            let op = Op::CompileFile {
                path: path.display().to_string(),
                load: true,
            };
            this.run_compiler(path, None, op, cx, move |_, result, _| {
                let _ = done.send(result.map(|compiled| !compiled.failed));
            });
        })?;
        let compiled = compiled.await;
        compiled.unwrap_or_else(|_| Err("Lisp did not answer.".into()))
    }

    async fn save(&mut self, lesson: &Lesson) -> Done {
        let path = self.at.path(&lesson.source());
        let (done, saved) = oneshot::channel();
        let waits = self.update(|this, _, cx| {
            let changed = this.tabs.iter().any(|t| t.path == path && t.changed);
            if changed {
                this.save_tab(path, cx, move |_, _| {
                    let _ = done.send(());
                });
            }
            changed
        })?;
        if waits && saved.await.is_err() {
            return Err(format!("{} could not be saved.", lesson.source()));
        }
        Ok(())
    }

    /// Records a pass in git. It is recorded once, even when an earlier pass committed the same
    /// code.
    async fn record(&mut self, lesson: &Lesson, exercise: &Exercise) -> Done<Checked> {
        let known = self.learn(|learn, _| learn.progress.passed(exercise))?;
        self.commit(exercise.pass_message(), vec![lesson.source()], !known)
            .await?;
        Ok(PASSED)
    }

    async fn check(&mut self, lesson: &Lesson, exercise: &Exercise) -> Done<Checked> {
        self.save(lesson).await?;
        match self.at.course {
            Course::Lisp => self.check_lisp(lesson, exercise).await,
            Course::Scheme => self.check_scheme(lesson, exercise).await,
        }
    }

    /// Loads the course, runs the exercise's test, and records a pass that the files alone give
    /// too.
    async fn check_lisp(&mut self, lesson: &Lesson, exercise: &Exercise) -> Done<Checked> {
        let loaded = self.load_lisp().await;
        // ASDF counts write dates in whole seconds, so an edit saved just after the last load
        // could be skipped. The lesson's own file always compiles, for its notes too.
        let compiled = self.compile(lesson).await?;
        if let Some(why) = loaded.clone().err().or((!compiled).then(String::new)) {
            let why = if why.is_empty() {
                why
            } else {
                format!("\n{why}")
            };
            let message = format!("Your file did not compile.{why}\nProblems shows where.");
            return Ok(failed(Status::Error, message));
        }
        let package = self.loaded_package(Some(lesson)).await?;
        let package = package.unwrap_or_else(|| self.package_of(Some(lesson)));
        let tests = vec![TestRef {
            framework: "fiveam".into(),
            id: exercise.test_id(&package),
        }];
        let op = Op::RerunTests {
            tests: tests.clone(),
        };
        let Reply::Tests(run) = self.lisp(op).await? else {
            return Err("The test did not run.".into());
        };
        let system = format!("{}/tests", self.at.package);
        self.update(|this, _, cx| {
            this.testing
                .update(cx, |testing, cx| testing.ran(system, run.clone(), cx));
            this.code_loaded(cx);
        })?;
        let Some(test) = find_test(&run.tests, &exercise.name) else {
            return Err(format!("No test named {} ran.", exercise.name));
        };
        let status = match test.status {
            TestStatus::Passed => {
                let unclean = self.in_new_lisp(lesson, exercise, tests, &package).await?;
                return match unclean {
                    Some(unclean) => Ok(unclean),
                    None => self.record(lesson, exercise).await,
                };
            }
            TestStatus::Failed => Status::Failed,
            TestStatus::Skipped => Status::Skipped,
        };
        Ok(failed(status, why(reasons(test), status, exercise)))
    }

    /// Runs the test again in a new Lisp that has only the project's files. A definition that
    /// only the running Lisp has, from the REPL or since deleted from the file, cannot pass
    /// there. None when the test passes there too.
    async fn in_new_lisp(
        &mut self,
        lesson: &Lesson,
        exercise: &Exercise,
        tests: Vec<TestRef>,
        package: &str,
    ) -> Done<Option<Checked>> {
        let system = format!("{}/tests", self.at.package);
        let run: TestRun = match self.request(Request::CleanTests { system, tests }).await {
            Ok(Response::Lisp {
                reply: Reply::Tests(run),
            }) => run,
            Ok(_) => return Err("The check from your files alone did not run.".into()),
            Err(why) => {
                return Err(format!(
                    "Your Lisp passes the test, but a new Lisp could not load your files:\n{why}"
                ));
            }
        };
        let test = find_test(&run.tests, &exercise.name);
        if test.is_some_and(|t| t.status == TestStatus::Passed) {
            return Ok(None);
        }
        let find = Op::FindDefinitions {
            name: exercise.name.clone(),
            package: package.to_uppercase(),
        };
        let files: Vec<_> = match self.lisp(find).await {
            Ok(Reply::Definitions { items }) => items
                .into_iter()
                .map(|d| d.location.and_then(|l| l.file))
                .collect(),
            _ => Vec::new(),
        };
        let mut lines = vec![
            "Your Lisp passes the test, but a new Lisp with only your files does not, so the pass \
             is not recorded."
                .to_string(),
        ];
        lines.extend(defined_elsewhere(&exercise.name, &lesson.source(), &files));
        lines.push(match test {
            Some(test) => reasons(test),
            None => format!("No test named {} ran there.", exercise.name),
        });
        lines.retain(|line| !line.is_empty());
        Ok(Some(failed(Status::Failed, lines.join("\n\n"))))
    }

    /// Loads the lesson's file, runs its test in a new Chez that has only the project's files,
    /// and records a pass.
    async fn check_scheme(&mut self, lesson: &Lesson, exercise: &Exercise) -> Done<Checked> {
        if !self.compile(lesson).await? {
            let message = "Your file did not load.\nProblems shows where.";
            return Ok(failed(Status::Error, message));
        }
        let args = vec![exercise.name.clone()];
        let Response::CourseCheck { output } = self.request(Request::CourseCheck { args }).await?
        else {
            return Err("The test did not run.".into());
        };
        let report = Report::read(&output);
        let unloaded = report.unloaded.iter();
        let unloaded = unloaded.map(|(file, why)| format!("{file} did not load: {why}"));
        let unloaded = unloaded.collect::<Vec<_>>().join("\n\n");
        let mut tests = report.tests.into_iter();
        let test = tests.rfind(|(name, ..)| *name == exercise.name);
        let Some((_, outcome, said)) = test else {
            return Err(match (unloaded.as_str(), output.trim()) {
                ("", "") => format!("No test named {} ran.", exercise.name),
                ("", output) => output.into(),
                (unloaded, _) => unloaded.into(),
            });
        };
        let status = match outcome {
            Outcome::Passed => return self.record(lesson, exercise).await,
            Outcome::Failed => Status::Failed,
            Outcome::Skipped => Status::Skipped,
        };
        let said = [why(said, status, exercise), unloaded];
        let said = said.into_iter().filter(|text| !text.is_empty());
        Ok(failed(status, said.collect::<Vec<_>>().join("\n\n")))
    }

    async fn show_history(&mut self) -> Done {
        let CourseGitReply::Log { text } = self.git(CourseGitOp::Log).await? else {
            return Ok(());
        };
        self.update(|this, _, cx| {
            let tasks = this.systems.read(cx).tasks.clone();
            tasks.update(cx, |tasks, cx| {
                tasks.start(COURSE_HISTORY, cx);
                tasks.print(COURSE_HISTORY, &text, cx);
                tasks.finish(COURSE_HISTORY, true, cx);
            });
            this.show_panel(Panel::Output, cx);
        })
    }

    /// Runs an example in the REPL, in the package of the lesson that shows.
    async fn run_example(&mut self, code: String) -> Done {
        if self.at.course == Course::Lisp {
            let lesson = self.learn(|learn, _| learn.lesson)?;
            // An example that needs nothing of the course still runs when it does not load.
            let loaded = self.load_if_needed(lesson).await;
            self.use_package(lesson).await?;
            if let Err(why) = loaded {
                self.learn(|learn, cx| {
                    learn.error = Some(why.into());
                    cx.notify();
                })?;
            }
        }
        self.update(|this, _, cx| {
            this.show_repl(None, cx);
            this.repl
                .update(cx, |repl, cx| repl.evaluate_then(code, cx, |_| {}));
        })
    }

    async fn go_to_code(&mut self, lesson: &Lesson, exercise: &Exercise) -> Done {
        let path = self.at.path(&lesson.source());
        let content = Workspace::content_of(&self.this, &path, self.cx).await;
        let Some(content) = content else {
            return Err(format!("Could not open {}", lesson.source()));
        };
        let dialect = Dialect::of(&path).unwrap_or(Dialect::CommonLisp);
        let at = source_tree::definition_of(dialect, &Text::new(&content), &exercise.name);
        self.update(|this, window, cx| match at {
            Some(at) => this.go_to(path, Place::Offset(at as i64), window, cx),
            None => this.open_file(path, window, cx),
        })
    }

    async fn ask_for_hint(&mut self, lesson: &'static Lesson, exercise: &Exercise) -> Done {
        self.save_all().await?;
        let package = match self.at.course {
            Course::Scheme => "COMMON-LISP-USER".into(),
            Course::Lisp => {
                let loaded = self.loaded_package(Some(lesson)).await.ok().flatten();
                let package = loaded.unwrap_or_else(|| self.package_of(Some(lesson)));
                package.to_uppercase()
            }
        };
        let context = EditorContext {
            file: Some(self.at.path(&lesson.source()).display().to_string()),
            package: Some(package),
            form: None,
            form_label: None,
        };
        self.update(|this, _, cx| {
            let text = question(lesson, exercise, this.learn.read(cx).result(exercise));
            this.show_assistant(cx);
            this.chat.update(cx, |chat, cx| {
                chat.lesson = Some(lesson);
                chat.ask(text, Some(context), cx);
            });
        })
    }
}

/// What to tell of a test that did not pass, when it may not say why.
fn why(said: String, status: Status, exercise: &Exercise) -> String {
    match (said.is_empty(), status) {
        (false, _) => said,
        (true, Status::Skipped) => format!("{} is not written yet.", exercise.name),
        (true, _) => "A check failed.".into(),
    }
}

impl Workspace {
    /// Takes steps in the open course. The panel shows why one failed.
    fn course_steps(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl AsyncFnOnce(&mut Steps<'_>) -> Done + 'static,
    ) {
        self.take_steps(false, window, cx, run);
    }

    /// `busy` is for steps that the panel says it is busy with, until they end.
    fn take_steps(
        &mut self,
        busy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl AsyncFnOnce(&mut Steps<'_>) -> Done + 'static,
    ) {
        let Some(at) = self.learn.read(cx).open.clone() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let mut steps = Steps { this, at, cx };
            let result = run(&mut steps).await;
            // Another project's panel does not get this one's end.
            let Ok(refreshed) = steps.learn(|learn, cx| learn.refresh(cx)) else {
                return;
            };
            refreshed.await;
            let _ = steps.learn(|learn, cx| {
                if busy {
                    learn.busy = None;
                    learn.checking = None;
                }
                if let Err(message) = result {
                    learn.error = Some(message.into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// As `course_steps`, with the panel saying what goes on. One goes on at a time.
    fn busy_steps(
        &mut self,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl AsyncFnOnce(&mut Steps<'_>) -> Done + 'static,
    ) {
        let learn = self.learn.read(cx);
        if learn.busy.is_some() || learn.checking.is_some() {
            return;
        }
        self.learn.update(cx, |learn, cx| {
            learn.busy = Some(label.into());
            learn.error = None;
            cx.notify();
        });
        self.take_steps(true, window, cx, run);
    }

    pub(super) fn learn_event(
        &mut self,
        event: &LearnEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.clone() {
            LearnEvent::Closed => {
                self.right.shown = None;
                cx.notify();
            }
            LearnEvent::NewCourse => self.ask_project(true, window, cx),
            LearnEvent::OpenCourse(root) => self.open_course(root, window, cx),
            LearnEvent::History => {
                self.course_steps(window, cx, async move |steps| steps.show_history().await)
            }
            LearnEvent::OpenFile(file) => {
                if let Some(root) = &self.project {
                    self.go_to_file_of(root.join(file), window, cx);
                }
            }
            LearnEvent::Continue => self.continue_lesson(window, cx),
            LearnEvent::Start(lesson) => self.start_lesson(lesson, window, cx),
            LearnEvent::StartProject(lesson) => {
                let project = lesson.project.as_deref().unwrap_or_default();
                let label = format!("Starting the {} project…", project.to_lowercase());
                self.busy_steps(label, window, cx, async move |steps| {
                    steps.start_project(lesson).await
                });
            }
            LearnEvent::Add(lesson) => {
                let label = format!("Adding lesson {}…", lesson.number);
                self.busy_steps(label, window, cx, async move |steps| {
                    steps.add_waiting(lesson).await
                });
            }
            LearnEvent::Finish(lesson) => {
                let label = format!("Finishing lesson {}…", lesson.number);
                self.busy_steps(label, window, cx, async move |steps| {
                    steps.finish(lesson).await
                });
            }
            LearnEvent::AbortMerge => {
                let label = "Aborting the merge…".into();
                self.busy_steps(label, window, cx, async move |steps| {
                    steps.git(CourseGitOp::AbortMerge).await?;
                    steps.follow_disk(&[])
                });
            }
            LearnEvent::Check(lesson, exercise) => {
                self.check_exercise(lesson, exercise, window, cx)
            }
            LearnEvent::GoToCode(lesson, exercise) => {
                self.course_steps(window, cx, async move |steps| {
                    steps.go_to_code(lesson, exercise).await
                })
            }
            LearnEvent::AskForHint(lesson, exercise) => {
                if !self.chat.read(cx).busy() {
                    self.course_steps(window, cx, async move |steps| {
                        steps.ask_for_hint(lesson, exercise).await
                    });
                }
            }
            LearnEvent::Run(code) => {
                self.course_steps(window, cx, async move |steps| steps.run_example(code).await)
            }
        }
    }

    fn go_to_file_of(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_place(cx);
        self.open_file(path, window, cx);
    }

    fn check_exercise(
        &mut self,
        lesson: &'static Lesson,
        exercise: &'static Exercise,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let learn = self.learn.read(cx);
        if learn.busy.is_some() || learn.checking.is_some() {
            return;
        }
        self.learn.update(cx, |learn, cx| {
            learn.checking = Some(exercise.key.clone());
            learn.error = None;
            cx.notify();
        });
        self.take_steps(true, window, cx, async move |steps| {
            let checked = steps.check(lesson, exercise).await;
            let checked = checked.unwrap_or_else(|why| failed(Status::Error, why));
            steps.learn(|learn, cx| learn.checked(exercise, checked, cx))
        });
    }

    fn start_lesson(
        &mut self,
        lesson: &'static Lesson,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = format!("Starting lesson {}…", lesson.number);
        self.busy_steps(label, window, cx, async move |steps| {
            steps.enter(lesson).await
        });
    }

    /// Goes on with the lesson in progress, and starts it when its branch is not checked out.
    fn continue_lesson(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let progress = &self.learn.read(cx).progress;
        let Some(lesson) = progress.current else {
            return;
        };
        if !progress.is_on(lesson) {
            return self.start_lesson(lesson, window, cx);
        }
        self.learn
            .update(cx, |learn, cx| learn.show(Some(lesson), cx));
        self.go_on_with(lesson, window, cx);
    }

    /// Opens the lesson's file, and loads the course once Lisp runs.
    fn go_on_with(&mut self, lesson: &'static Lesson, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = &self.project {
            self.open_file(root.join(lesson.source()), window, cx);
        }
        if self.ready() {
            self.course_steps(window, cx, async move |steps| steps.follow(lesson).await);
        } else {
            self.learn.update(cx, |learn, _| learn.waits = Some(lesson));
        }
    }

    /// Lisp started or stopped. A lesson that waited for it loads.
    pub(super) fn course_follows_lisp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.ready();
        let waits = self.learn.update(cx, |learn, cx| {
            learn.set_ready(ready, cx);
            learn.waits.take_if(|_| ready)
        });
        if let Some(lesson) = waits {
            self.course_steps(window, cx, async move |steps| steps.follow(lesson).await);
        }
    }

    /// Opens a course where the learner left it. No lesson starts.
    fn open_course(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.as_ref() == Some(&root) {
            return self.arrive_in_course(window, cx);
        }
        self.leave_project(window, cx, |this, window, cx| {
            this.open_project_then(root, window, cx, |this, window, cx| {
                this.arrive_in_course(window, cx)
            })
        });
    }

    fn arrive_in_course(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_learn(cx);
        let read = self.learn.update(cx, |learn, cx| learn.refresh(cx));
        cx.spawn_in(window, async move |this, cx| {
            read.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(lesson) = this.learn.read(cx).progress.on {
                    this.go_on_with(lesson, window, cx);
                }
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn show_learn(&mut self, cx: &mut Context<Self>) {
        self.right.show(Side::Learn);
        self.learn.update(cx, |learn, cx| learn.opened(cx));
        cx.notify();
    }

    /// Whether the project's language has a course.
    pub(super) fn teaches(&self, cx: &App) -> bool {
        self.repl.read(cx).dialect() != Dialect::Racket
    }

    pub(super) fn toggle_learn(
        &mut self,
        _: &ToggleLearn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.right.shown == Some(Side::Learn) {
            self.right.shown = None;
            cx.notify();
        } else if self.project.is_none() {
            self.continue_course(&ContinueCourse, window, cx);
        } else if self.teaches(cx) {
            self.show_learn(cx);
        } else {
            cx.propagate();
        }
    }

    /// In a course, goes on with its lesson. Elsewhere, opens the course opened last, or offers
    /// a new one.
    pub(super) fn continue_course(
        &mut self,
        _: &ContinueCourse,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.learn.read(cx).open.is_some() {
            self.show_learn(cx);
            let read = self.learn.update(cx, |learn, cx| learn.refresh(cx));
            cx.spawn_in(window, async move |this, cx| {
                read.await;
                this.update_in(cx, |this, window, cx| this.continue_lesson(window, cx))
            })
            .detach_and_log_err(cx);
            return;
        }
        let found = learn::find(cx);
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| match found {
                Some(found) => this.open_course(found.root, window, cx),
                None => this.ask_project(true, window, cx),
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn new_course(
        &mut self,
        _: &NewCourse,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_project(true, window, cx);
    }

    /// Shows the lesson on restarts, from the debugger's help.
    pub(super) fn show_restarts(&mut self, cx: &mut Context<Self>) {
        self.show_learn(cx);
        self.learn.update(cx, |learn, cx| {
            learn.show(Course::Lisp.lesson(RESTARTS), cx)
        });
    }

    /// Leaves the assistant for the lesson that it was asked about.
    pub(super) fn back_to_lesson(&mut self, cx: &mut Context<Self>) {
        let lesson = self.chat.update(cx, |chat, _| chat.lesson.take());
        self.show_learn(cx);
        // The lesson that still shows stays at the exercise that the question was about.
        if lesson.map(|l| l.id) != self.learn.read(cx).lesson.map(|l| l.id) {
            self.learn.update(cx, |learn, cx| learn.show(lesson, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Course, RESTARTS, defined_elsewhere, find_test, question, reasons};
    use crate::learn::{Checked, Status};
    use zparen_core::ops::{TestKind, TestNode, TestStatus};

    fn node(name: &str, kind: TestKind, message: &str, children: Vec<TestNode>) -> TestNode {
        TestNode {
            id: None,
            framework: "fiveam".into(),
            name: name.into(),
            kind,
            status: TestStatus::Failed,
            message: (!message.is_empty()).then(|| message.into()),
            children,
        }
    }

    #[test]
    fn a_test_in_a_suite_says_why_it_failed() {
        let mut passed = node("c", TestKind::Check, "fine", vec![]);
        passed.status = TestStatus::Passed;
        let checks = vec![
            node("a", TestKind::Check, "one", vec![]),
            passed,
            node("b", TestKind::Check, "two ", vec![]),
        ];
        let test = node("TWICE", TestKind::Test, "", checks);
        let suites = [node("twice", TestKind::Suite, "", vec![test])];
        let test = find_test(&suites, "twice").unwrap();
        assert_eq!(test.kind, TestKind::Test);
        assert_eq!(reasons(test), "one\n\ntwo");
        assert!(find_test(&suites, "thrice").is_none());
    }

    #[test]
    fn a_definition_from_somewhere_else_is_named() {
        let source = "src/01-forms.lisp";
        let say = |files: &[Option<&str>]| {
            let files: Vec<_> = files.iter().map(|f| f.map(str::to_string)).collect();
            defined_elsewhere("twice", source, &files).unwrap_or_default()
        };
        assert_eq!(say(&[]), "");
        assert!(say(&[Some("/p/src/01-forms.lisp")]).starts_with("twice is in src/01-forms.lisp."));
        assert_eq!(
            say(&[None]),
            "Your Lisp has twice from the REPL, not from src/01-forms.lisp."
        );
        assert_eq!(
            say(&[Some("/p/a.lisp"), Some("/q/a.lisp"), Some("/p/b.lisp")]),
            "Your Lisp has twice from a.lisp, b.lisp, not from src/01-forms.lisp."
        );
    }

    #[test]
    fn a_question_has_the_last_check_only_when_it_failed() {
        let lesson = &Course::Lisp.lessons()[0];
        let checked = |status| Checked {
            status,
            message: "TWICE 2 gave 6".into(),
        };
        let ask = |checked: Option<&Checked>| question(lesson, &lesson.exercises[0], checked);
        let failed = checked(Status::Failed);
        assert!(ask(Some(&failed)).contains("The last check said:\nTWICE 2 gave 6"));
        let passed = checked(Status::Passed);
        assert_eq!(ask(Some(&passed)), ask(None));
        assert!(ask(None).contains("in src/01-forms.lisp, and its FiveAM test is in tests/"));
    }

    #[test]
    fn the_debuggers_help_leads_to_a_lesson() {
        assert!(Course::Lisp.lesson(RESTARTS).is_some());
    }
}
