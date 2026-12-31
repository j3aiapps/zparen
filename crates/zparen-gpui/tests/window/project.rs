use crate::app::{App, Start};
use serde_json::json;
use std::path::PathBuf;

#[test]
fn a_new_project_opens_with_its_system_and_can_close() {
    let mut app = App::welcome("new-project", json!({}));
    app.click("role:button label:\"New Project…\"");
    app.click("label:Location");
    app.key("escape");
    app.until("Escape closes the dialog", |app| {
        !app.shows("label:Location")
    });
    app.click("role:button label:\"New Project…\"");
    app.click("label:Name");
    app.write("zen-demo");
    let parent = app.project.path().display().to_string();
    app.click("label:Location");
    app.key(with_mod!("a"));
    app.write(&parent);
    app.click("role:button label:Create");
    app.until("the project opens", |app| {
        app.transcript().contains("; Opened zen-demo")
    });
    assert!(app.project.path().join("zen-demo/zen-demo.asd").is_file());
    app.click("role:button label:Load nth=0");
    app.until("the system loads", |app| {
        app.eval("(find-package \"ZEN-DEMO\")");
        app.does("wait 500");
        app.transcript().ends_with("#<PACKAGE \"ZEN-DEMO\">")
    });
    app.command("Close Project");
    app.until("the welcome screen is back", |app| {
        app.shows("role:button label:\"New Project…\"")
    });
}

#[test]
fn restart_gives_a_new_lisp() {
    let files = [("main.lisp", "()\n")];
    let mut app = App::open("restart", &files, json!({}));
    app.eval("(defvar *kept* 1)");
    app.answers("*KEPT*");
    app.command("Restart Lisp");
    app.until("a new Lisp is ready", |app| {
        app.transcript().matches("is ready.").count() == 2
    });
    app.eval("(boundp '*kept*)");
    app.answers("\nNIL");
}

const PLUGIN: &str = r#"(defpackage #:demo (:use #:cl) (:local-nicknames (#:zp #:zparen-plugin)))
(in-package #:demo)
(zp:define-command wrap-form (context) (:title "Wrap Form" :key "Mod-Alt-j")
  (let ((form (zp:context-form context)))
    (zp:replace-range (zp:form-start form) (zp:form-end form)
                      (format nil "(time ~a)" (zp:form-text form)))))
(zp:add-hook :before-save
  (lambda (path text)
    (declare (ignore path))
    (let ((at (search ";; todo" text))) (when at (zp:replace-range at (+ at 7) ";; done")))))
"#;

const IN_A_FOLDER: &str = r#"(zparen-plugin:add-hook :repl-input
  (lambda (input)
    (when (search ",zzf" input) (format t "from a folder~%") :handled)))
"#;
const SYSTEM: &str = r#"(asdf:defsystem "whole" :components ((:file "code")))"#;
const IN_A_SYSTEM: &str = r#"(zparen-plugin:add-hook :repl-input
  (lambda (input)
    (when (search ",zzs" input) (format t "from a system~%") :handled)))
"#;

#[test]
fn a_plugin_adds_a_command_and_a_save_hook() {
    let mut app = App::start(Start {
        name: "plugin",
        files: &[("main.lisp", ";; todo\n(+ 1 2)\n")],
        settings: json!({}),
        data: &[
            ("conf/plugins/demo.lisp", PLUGIN),
            ("conf/plugins/folder/init.lisp", IN_A_FOLDER),
            ("conf/plugins/whole/whole.asd", SYSTEM),
            ("conf/plugins/whole/code.lisp", IN_A_SYSTEM),
        ],
        ..Start::default()
    });
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "(+ 1 2)");
    app.command("Wrap Form");
    app.until("the command edits the file", |app| {
        app.text("main.lisp source").contains("(time (+ 1 2))")
    });
    app.key(with_mod!("s"));
    app.until("the hook edits what is saved", |app| {
        app.project.read("main.lisp") == ";; done\n(time (+ 1 2))\n"
    });
    // A plugin can be a folder with an init.lisp, or with a system.
    app.eval(",zzf");
    app.answers("from a folder");
    app.eval(",zzs");
    app.answers("from a system");
}

#[test]
fn a_missing_sbcl_is_explained() {
    let mut app = App::start(Start {
        name: "no-sbcl",
        settings: json!({}),
        data: &[("lisp-options.json", r#"{"sbcl":"/nowhere/sbcl"}"#)],
        ..Start::default()
    });
    app.until("the first screen offers ways on", |app| {
        app.shows("role:button label:\"Choose sbcl…\"")
    });
}

/// Whether Quicklisp has this system on the computer, so that a test loads nothing from the net.
fn in_quicklisp(system: &str) -> bool {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let found = ["quicklisp", ".quicklisp"].iter().any(|folder| {
        let systems = home.join(folder).join("dists/quicklisp/installed/systems");
        systems.join(format!("{system}.txt")).is_file()
    });
    if !found {
        eprintln!("not run: Quicklisp has no {system}");
    }
    found
}

/// Runs a system's tests, of which `right` passes and `wrong` fails, and then the failed one again.
fn tests_show_as_a_tree(framework: &'static str, define: &str, run: &str) {
    if !in_quicklisp(framework) {
        return;
    }
    let system = format!(
        r#"(asdf:defsystem "demo" :depends-on ("{framework}") :components ((:file "tests"))
  :perform (asdf:test-op (o c) {run}))"#
    );
    let code = format!(
        "(defpackage #:demo (:use #:cl #:{framework}))\n(in-package #:demo)\n(defvar *answer* 41)\n\n{define}"
    );
    let files = [("demo.asd", system.as_str()), ("tests.lisp", &code)];
    let mut app = App::open(framework, &files, json!({}));
    app.click("role:button label:Test");
    let went = |app: &mut App, name: &str, how: &str| {
        let row = format!("{name} {how}");
        app.labels("role:button")
            .iter()
            .any(|label| label.eq_ignore_ascii_case(&row))
    };
    app.until("the tests are listed", |app| went(app, "wrong", "failed"));
    assert!(went(&mut app, "right", "passed"));
    let row = app.labels("role:button");
    let row = row
        .iter()
        .find(|label| label.eq_ignore_ascii_case("wrong failed"));
    app.click(&format!("label:{:?}", row.unwrap()));
    app.until("the test's file opens", |app| {
        app.shows("label:\"tests.lisp source\"")
    });
    app.click("role:tab label:REPL");
    app.eval("(setf demo::*answer* 42)");
    app.click("role:tab label:Tests");
    app.click("label:\"Rerun failed\"");
    // Rove cannot report one test, so all of the system's run.
    let alone = framework != "rove";
    app.until("the failed test runs again, and passes", |app| {
        went(app, "wrong", "passed") && went(app, "right", "passed") != alone
    });
}

#[test]
fn fiveam_tests_show_as_a_tree() {
    tests_show_as_a_tree(
        "fiveam",
        "(def-suite all)\n(in-suite all)\n(test right (is (= 41 (1- 42))))\n(test wrong (is (= 42 *answer*)))\n",
        r#"(uiop:symbol-call :fiveam :run! (find-symbol "ALL" "DEMO"))"#,
    );
}

#[test]
fn parachute_tests_show_as_a_tree() {
    tests_show_as_a_tree(
        "parachute",
        "(define-test right (is = 41 (1- 42)))\n(define-test wrong (is = 42 *answer*))\n",
        "(uiop:symbol-call :parachute :test :demo)",
    );
}

#[test]
fn rove_tests_show_as_a_tree() {
    tests_show_as_a_tree(
        "rove",
        "(deftest right (ok (= 41 (1- 42))))\n(deftest wrong (ok (= 42 *answer*)))\n",
        // Given the system, Rove finds none of its tests here, in plain SBCL too.
        r#"(uiop:symbol-call :rove :run-tests
             (mapcar (lambda (name) (find-symbol name "DEMO")) '("RIGHT" "WRONG")))"#,
    );
}

#[test]
fn a_dependency_is_added_and_removed() {
    if !in_quicklisp("split-sequence") {
        return;
    }
    let files = [
        (
            "demo.asd",
            "(asdf:defsystem \"demo\" :components ((:file \"main\")))\n",
        ),
        ("main.lisp", "(print 1)\n"),
    ];
    let mut app = App::open("packages", &files, json!({}));
    app.click("role:button label:Packages");
    app.click("role:button label:Add");
    app.does("wait 400");
    app.write("split-seq");
    app.until("the system is found", |app| {
        app.shows("label:split-sequence")
    });
    app.key("enter");
    app.until("the system names it", |app| {
        app.project
            .read("demo.asd")
            .contains(":depends-on (\"split-sequence\")")
    });
    app.click("role:button label:\"Remove split-sequence\"");
    app.does("wait 400");
    // Remove, the upper one of two buttons.
    app.does("click 600 411");
    app.until("the system names it no more", |app| {
        !app.project.read("demo.asd").contains("split-sequence")
    });
}

#[test]
fn a_startup_image_is_saved_gets_old_and_goes() {
    let files = [
        (
            "demo.asd",
            "(asdf:defsystem \"demo\" :components ((:file \"main\")))\n",
        ),
        ("main.lisp", "(defun now () 1)\n"),
    ];
    let mut app = App::open("image", &files, json!({}));
    app.click("role:button label:\"Save startup image\"");
    app.until("a new image needs no notice", |app| {
        let mut labels = app.labels("role:button");
        labels.extend(app.labels("role:label"));
        !labels.iter().any(|label| label.contains("tartup image"))
    });
    app.does("wait 1500");
    app.project.write("main.lisp", "(defun now () 2)\n");
    let old = "role:button label:\"Startup image out of date\"";
    app.until("a changed file makes it old", |app| app.shows(old));
    app.key(with_mod!(","));
    app.other_window();
    app.click("label:Lisp");
    app.click("label:\"Startup images\"");
    app.click("label:Delete");
    app.until("the image is gone", |app| {
        app.shows("label:\"Save Startup Image\"")
    });
}
