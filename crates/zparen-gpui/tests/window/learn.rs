use crate::app::{App, Start, installed};
use serde_json::json;
use std::process::Command;

fn git(folder: &std::path::Path, what: &[&str]) -> String {
    let mut git = Command::new("git");
    let done = git.arg("-C").arg(folder).args(what).output().unwrap();
    String::from_utf8(done.stdout).unwrap()
}

/// The Scheme course, because the one for Common Lisp gets FiveAM from the network.
#[test]
fn a_lesson_is_started_passed_and_finished() {
    if !installed("chez") {
        return;
    }
    let mut app = App::welcome("course", json!({}));
    app.click("role:button label:\"Learn Lisp…\"");
    app.click("role:tab label:\"Chez Scheme\"");
    let parent = app.project.path().display().to_string();
    app.click("label:Location");
    app.key(with_mod!("a"));
    app.write(&parent);
    app.click("role:button label:Create");
    let root = app.project.path().join("learn-scheme");
    app.click("role:button label:\"Start: Expressions and lists\"");
    app.until("the lesson has its branch", |_| {
        git(&root, &["branch", "--show-current"]).trim() == "lesson/01-expressions"
    });
    let file = "learn-scheme/src/01-expressions.ss";
    let exercises = ["The second element", "Swap the first two", "Wrap a value"];
    let passed = |_: &mut App| {
        let log = git(
            &root,
            &["log", "--format=%(trailers:key=Exercise,valueonly)"],
        );
        log.split_whitespace().count()
    };
    let answered = [
        ("(not-written-yet 'second-of)", "(car (cdr lst))"),
        (
            "(not-written-yet 'swap-first-two)",
            "(cons (car (cdr lst)) (cons (car lst) (cdr (cdr lst))))",
        ),
        ("(not-written-yet 'wrap)", "(list x)"),
    ];
    for (nth, (exercise, (stub, answer))) in exercises.iter().zip(answered).enumerate() {
        let code = app.project.read(file);
        assert!(code.contains(stub), "{code}");
        app.project.write(file, &code.replace(stub, answer));
        app.until("the editor follows the file", |app| {
            app.text("01-expressions.ss source").contains(answer)
        });
        let check = format!("role:button label:{:?}", format!("Check {exercise}"));
        // The exercises come after the lesson's text.
        scroll_to(&mut app, &check);
        app.click(&check);
        app.until("the pass is a commit", |app| passed(app) == nth + 1);
    }
    let finish = "role:button label:\"Finish Lesson\"";
    scroll_to(&mut app, finish);
    app.click(finish);
    app.until("the lesson is merged", |_| {
        git(&root, &["branch", "--show-current"]).trim() == "main"
            && root.join("src/02-let-lambda.ss").is_file()
    });
}

#[test]
fn a_course_opens_with_its_panel() {
    if !installed("chez") {
        return;
    }
    let files = [
        (".zparen-course", r#"{"course":"scheme"}"#),
        ("src/01-expressions.ss", "(define (wrap x) (list x))\n"),
    ];
    let mut app = App::start(Start {
        name: "course-opens",
        files: &files,
        env: &[("ZPAREN_MENU_BAR", "1")],
        ..Start::default()
    });
    let close = "label:\"Close the Learn panel\"";
    app.until("the panel shows", |app| app.shows(close));
    app.command("Toggle Learn Scheme");
    app.until("the panel goes", |app| !app.shows(close));
    app.click("role:button label:Help");
    app.click("label:\"Learn Scheme\"");
    app.until("the panel is back", |app| app.shows(close));
}

/// Scrolls the lesson down until it shows an element.
fn scroll_to(app: &mut App, selector: &str) {
    app.until(selector, |app| {
        let shown = app.shows(selector);
        if !shown {
            app.does("scroll 1056 600 0 -400");
        }
        shown
    });
}
