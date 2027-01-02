use crate::app::{App, installed};
use serde_json::json;

#[test]
fn chez_answers_and_its_errors_open_the_debugger() {
    if !installed("chez") {
        return;
    }
    let files = [("main.ss", "(import (rnrs))\n")];
    let mut app = App::open("chez", &files, json!({}));
    app.eval("(define (f x) (car x))");
    app.eval("(f 5)");
    app.until("the call that failed is a frame", |app| {
        app.shows("role:button label:\"(f 5)\"")
    });
    app.click("role:button label:\"Close Debugger\"");
    app.eval("(+ 1 2)");
    app.answers("\n3");
    let tabs = app.labels("role:tab");
    assert!(!tabs.contains(&"Trace".to_string()), "{tabs:?}");
}

#[test]
fn racket_runs_a_module_and_its_tests() {
    if !installed("racket") {
        return;
    }
    let code = "#lang racket/base\n(define (secret) 41)\n\n(module+ test\n  (require rackunit)\n  (test-case \"right\" (check-equal? (secret) 41))\n  (test-case \"wrong\" (check-equal? (secret) 42)))\n";
    let files = [
        ("main.rkt", code),
        ("info.rkt", "#lang info\n(define collection \"demo\")\n"),
    ];
    let mut app = App::open("racket", &files, json!({}));
    app.go_to("main.rkt");
    app.key(if cfg!(target_os = "macos") {
        "cmd-b"
    } else {
        "ctrl-shift-b"
    });
    app.until("the module's private function answers", |app| {
        app.eval("(secret)");
        app.does("wait 500");
        app.transcript().ends_with("\n41")
    });
    app.key(if cfg!(target_os = "macos") {
        "cmd-u"
    } else {
        "ctrl-shift-t"
    });
    app.click("role:tab label:Tests");
    app.until("the failed test is listed", |app| {
        let rows = app.labels("role:button");
        rows.iter().any(|r| r.ends_with(" failed"))
    });
}
