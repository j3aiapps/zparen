use crate::app::{App, TRANSCRIPT};
use serde_json::json;

const MAIN: &[(&str, &str)] = &[("main.lisp", "(defun main () :hello)\n")];

#[test]
fn forms_answer_and_the_prompt_follows_the_package() {
    let mut app = App::open("repl", MAIN, json!({}));
    app.eval("(+ 1 2)");
    app.answers("CL-USER> (+ 1 2)\n3");

    // Enter inside a form adds a line. Parinfer closes the form.
    app.click("label:\"REPL input\"");
    app.write("(defun twice (x)");
    app.key("enter");
    app.write("(* 2 x");
    app.until("Parinfer closes the form", |app| {
        app.input() == "(defun twice (x)\n  (* 2 x))"
    });
    app.key(with_mod!("enter"));
    app.answers("TWICE");
    app.eval("(twice 21)");
    app.answers("\n42");

    app.eval("(read-line)");
    app.eval("hello there");
    app.answers("\"hello there\"\nNIL");

    app.eval("(in-package :keyword)");
    app.until("the prompt follows", |app| {
        app.shows("label:KEYWORD role:button")
    });
    app.eval("(cl:package-name cl:*package*)");
    app.answers("KEYWORD> (cl:package-name cl:*package*)\n\"KEYWORD\"");
}

#[test]
fn earlier_inputs_come_back() {
    let mut app = App::open("history", MAIN, json!({}));
    app.eval("(+ 1 2)");
    app.answers("\n3");
    app.eval("(* 111 3)");
    app.answers("\n333");
    app.key("up");
    assert_eq!(app.input(), "(* 111 3)");
    app.key("up");
    assert_eq!(app.input(), "(+ 1 2)");
    app.key("down");
    assert_eq!(app.input(), "(* 111 3)");
    app.key("enter");
    app.answers("(* 111 3)\n333");

    app.key("ctrl-r");
    app.does("wait 300");
    app.write("+ 1");
    app.does("wait 300");
    app.key("enter");
    app.until("the search gives the input", |app| app.input() == "(+ 1 2)");
}

#[test]
fn an_error_opens_the_debugger_and_abort_leaves_it() {
    let mut app = App::open("debugger", MAIN, json!({}));
    let debugger = "label:\"Close Debugger\"";
    app.eval("(error \"broken ~a\" 42)");
    app.until("the debugger opens", |app| app.shows(debugger));
    assert!(app.transcript().contains("broken 42"));
    app.click("label:\"Abort  q\"");
    app.until("the debugger closes", |app| !app.shows(debugger));

    // Errors in the debugger nest. Close leaves all levels.
    for n in 1..=12 {
        app.eval(&format!("(error \"deep {n}\")"));
        app.until("the next level", |app| {
            app.transcript().ends_with(&format!("; deep {n}"))
        });
    }
    app.click(debugger);
    app.until("every level closes", |app| !app.shows(debugger));
    app.eval("(* 111 5)");
    app.answers("\n555");

    app.eval("(sleep 30)");
    app.key("ctrl-c");
    app.until("Ctrl-C stops the form", |app| app.shows(debugger));
    app.click(debugger);
    app.until("the debugger closes", |app| !app.shows(debugger));

    app.click("label:Clear role:button");
    app.until("Clear empties the transcript", |app| {
        app.text(TRANSCRIPT).is_empty()
    });
    app.eval("(* 111 4)");
    app.answers("\n444");
}

#[test]
fn history_search_runs_what_it_finds() {
    let mut app = App::open("history", &[("main.lisp", "()\n")], json!({}));
    app.eval("(* 6 7)");
    app.answers("\n42");
    app.eval("(+ 1 1)");
    app.answers("\n2");
    app.key("ctrl-r");
    app.does("wait 200");
    app.write("6 7");
    app.until("it lists the input", |app| {
        app.shows("role:button label:\"(* 6 7)\"")
    });
    app.key(with_mod!("enter"));
    app.answers("\n42");
}

#[test]
fn a_second_repl_answers_while_the_first_is_busy() {
    let mut app = App::open("repls", &[("main.lisp", "()\n")], json!({}));
    app.eval("(progn (sleep 4) :slept)");
    app.click("label:\"New REPL, in a thread of its own\"");
    app.does("wait 500");
    app.eval("(+ 40 2)");
    app.answers("\n42");
    assert!(!app.transcript().contains("slept"));
    app.click("label:Main");
    app.answers("\n:SLEPT");
    app.click("label:\"Close REPL 2 and end its thread\"");
    app.until("one REPL is left", |app| !app.shows("label:Main"));
}
