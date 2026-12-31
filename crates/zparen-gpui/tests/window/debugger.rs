use crate::app::App;
use serde_json::json;

const FILES: &[(&str, &str)] = &[(
    "main.lisp",
    "(defun fails (n)\n  (error \"nope ~a\" n))\n\n(defun add (a b)\n  (+ a b))\n",
)];
const DEBUGGER: &str = "label:\"Close Debugger\"";

#[test]
fn a_frame_can_return_a_value_in_place_of_the_error() {
    let mut app = App::open("frame", FILES, json!({}));
    app.eval("(load \"main.lisp\")");
    app.answers("\nT");
    app.eval("(list (fails 7))");
    app.until("the user's frame shows", |app| {
        app.shows("role:button label:\"(fails 7)\"")
    });
    app.click("label:\"Form for the frame\"");
    app.write("42");
    app.click("role:button label:\"Return value\"");
    app.until("the value replaces the error", |app| {
        app.transcript().ends_with("\n(42)")
    });
    assert!(!app.shows(DEBUGGER));
}

#[test]
fn a_symbol_opens_in_the_inspector() {
    let files = [("main.lisp", "(defvar *things* (list 1 2))\n")];
    let mut app = App::open("inspect", &files, json!({}));
    app.eval("(load \"main.lisp\")");
    app.answers("\nT");
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "*things*");
    app.key(with_mod!("i"));
    app.until("the inspector shows the list", |app| {
        let title = app.labels("role:heading");
        title
            .first()
            .is_some_and(|t| t.contains("CONS") || t.contains("(1 2)"))
    });
}

#[test]
fn traced_calls_are_listed() {
    let mut app = App::open("trace", FILES, json!({}));
    app.eval("(load \"main.lisp\")");
    app.answers("\nT");
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "add (a b)");
    app.key(if cfg!(target_os = "macos") {
        "cmd-alt-t"
    } else {
        "ctrl-alt-shift-t"
    });
    app.does("wait 800");
    app.click("role:tab label:REPL");
    app.eval("(add 20 22)");
    app.answers("\n42");
    app.click("role:tab label:Trace");
    app.does("wait 500");
    app.until("the call shows", |app| {
        app.shows("role:button label:\"Inspect argument 20\"")
    });
    // Only the last calls are kept.
    app.click("role:tab label:REPL");
    app.eval("(dotimes (i 1500 :done) (add i 7000))");
    app.answers(":DONE");
    app.click("role:tab label:Trace");
    app.until("the last call shows", |app| {
        app.does("scroll 700 700 0 -100000");
        app.shows("role:button label:\"Inspect argument 1499\"")
    });
}

#[test]
fn a_breakpoint_stops_a_call_until_it_continues() {
    let mut app = App::open("breakpoint", FILES, json!({}));
    app.eval("(load \"main.lisp\")");
    app.answers("\nT");
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "(+ a b)");
    app.key(with_mod!("f8"));
    app.does("wait 800");
    app.eval("(add 20 22)");
    app.until("the call stops", |app| {
        app.shows("role:button label:Continue")
    });
    app.key("f9");
    app.answers("\n42");
}

#[test]
fn the_profiler_lists_what_took_the_time() {
    let spin = "(defun spin ()\n  (let ((end (+ (get-internal-real-time) internal-time-units-per-second)))\n    (loop while (< (get-internal-real-time) end) count t)))\n\n(spin)\n";
    let mut app = App::open("profile", &[("main.lisp", spin)], json!({}));
    app.eval("(defun spin () (let ((end (+ (get-internal-real-time) internal-time-units-per-second))) (loop while (< (get-internal-real-time) end) count t)))");
    app.answers("SPIN");
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "(spin)");
    app.key(with_mod!("alt-p"));
    app.until("the function is listed", |app| {
        let rows = app.labels("role:button");
        rows.iter().any(|r| r.to_uppercase().ends_with("SPIN"))
    });
}
