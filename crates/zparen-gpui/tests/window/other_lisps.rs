use crate::app::{App, Start, installed};
use serde_json::json;

const FILES: [(&str, &str); 2] = [
    (
        "demo.asd",
        "(defsystem \"demo\" :components ((:file \"demo\")))\n",
    ),
    (
        "demo.lisp",
        "(defpackage #:demo (:use #:cl))\n(in-package #:demo)\n\n(defun half (n)\n  (let ((zero 0))\n    (list (/ n zero))))\n",
    ),
];

/// A project works in a Lisp other than SBCL, and the window has nothing that needs SBCL.
fn runs(name: &'static str, program: &str, choice: &str, title: &str) {
    if !installed(program) {
        return;
    }
    let options = json!({ "commonLisp": choice }).to_string();
    let mut app = App::start(Start {
        name,
        files: &FILES,
        data: &[("lisp-options.json", &options)],
        ..Start::default()
    });
    let said = app.transcript();
    assert!(said.contains(title) && said.contains("is ready."), "{said}");

    app.click("role:button label:Load");
    app.until("the system is loaded", |app| {
        app.transcript().contains("load demo")
    });
    app.eval("(demo::half 3)");
    app.until("the call that failed is a frame", |app| {
        let rows = app.labels("role:button");
        rows.iter().any(|r| r.to_lowercase().contains("half 3"))
    });
    assert!(!app.shows("role:button label:\"Restart frame\""));
    app.click("role:button label:\"Close Debugger\"");
    app.eval("(+ 1 2)");
    app.answers("\n3");

    // Stop ends a loop, through the debugger.
    app.eval("(loop (sleep 0.01))");
    app.click("role:button label:Stop");
    app.click("role:button label:\"Close Debugger\"");
    app.eval("(+ 2 3)");
    app.answers("\n5");

    let tabs = app.labels("role:tab");
    assert!(tabs.contains(&"Tests".to_string()), "{tabs:?}");
    assert!(!tabs.contains(&"Trace".to_string()), "{tabs:?}");
    assert!(!tabs.contains(&"Profile".to_string()), "{tabs:?}");
    let buttons = app.labels("role:button");
    assert!(
        !buttons.iter().any(|b| b.contains("tartup image")),
        "{buttons:?}"
    );
}

#[test]
fn clozure_cl_runs_a_project() {
    runs("clozure-cl", "ccl", "ccl", "Clozure CL 1.");
}

#[test]
fn ecl_runs_a_project() {
    runs("ecl", "ecl", "ecl", "ECL ");
}
