use crate::app::{App, Start};
use serde_json::json;

const FILES: &[(&str, &str)] = &[("main.lisp", ";; empty\n")];

fn ask(app: &mut App, question: &str) {
    app.click("label:\"Question for the assistant\"");
    app.write(question);
    app.click("role:button label:Send");
}

/// The saved conversations, as text.
fn saved(app: &App) -> String {
    let mut text = String::new();
    let mut folders = vec![app.data.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else if let Ok(more) = std::fs::read_to_string(entry.path()) {
                text.push_str(&more);
            }
        }
    }
    text
}

#[test]
fn claude_uses_the_image_and_its_code_goes_into_the_file() {
    let mut app = App::start(Start {
        name: "claude",
        files: FILES,
        settings: json!({}),
        server: true,
        ..Start::default()
    });
    app.go_to("main.lisp");
    app.key(with_mod!("l"));
    ask(&mut app, "What is six times seven?");
    app.click("role:button label:Insert");
    app.until("the code is in the file", |app| {
        app.text("main.lisp source")
            .contains("(defun answer () (* 6 7))")
    });
    app.click("role:button label:Eval");
    app.answers("ANSWER");
    app.until("the conversation is saved", |app| {
        saved(app).contains("six times seven")
    });
}

#[test]
fn claude_code_answers_with_its_own_login() {
    let mut app = App::start(Start {
        name: "claude-code",
        files: FILES,
        settings: json!({}),
        data: &[("assistant.json", r#"{"provider":"claudeCode"}"#)],
        ..Start::default()
    });
    app.key(with_mod!("l"));
    ask(&mut app, "What is six times seven?");
    app.until("it answers from the image", |app| {
        saved(app).contains("Claude Code says **42** (new).")
    });
    ask(&mut app, "And again?");
    app.until("its conversation goes on", |app| {
        saved(app).contains("Claude Code says **42** (resumed).")
    });
}

#[test]
fn codex_answers_with_its_own_login() {
    let mut app = App::start(Start {
        name: "codex",
        files: FILES,
        data: &[("assistant.json", r#"{"provider":"codex"}"#)],
        ..Start::default()
    });
    app.key(with_mod!("l"));
    ask(&mut app, "What is six times seven?");
    app.until("it answers from the image", |app| {
        saved(app).contains("Codex says **42** (new).")
    });
}

#[test]
fn stop_ends_the_turn_and_the_form_it_evaluates() {
    let mut app = App::start(Start {
        name: "stop",
        files: FILES,
        server: true,
        ..Start::default()
    });
    app.key(with_mod!("l"));
    ask(&mut app, "Sleep a while");
    // The REPL has a Stop too, and it comes first.
    app.until("the assistant works", |app| {
        app.labels("role:button label:Stop").len() == 2
    });
    app.does("wait 1500");
    app.click("role:button label:Stop nth=1");
    app.until("it stops", |app| {
        app.labels("role:button label:Stop").len() == 1
    });
    app.until("the form unwound", |app| {
        app.eval("(boundp 'cl-user::*unwound*)");
        app.does("wait 300");
        app.transcript().trim_end().ends_with("\nT")
    });
    ask(&mut app, "What is six times seven?");
    app.until("the next question is answered", |app| {
        app.shows("role:button label:Insert")
    });
}

#[test]
fn a_local_model_uses_the_image() {
    let mut app = App::start(Start {
        name: "local",
        files: FILES,
        data: &[(
            "assistant.json",
            r#"{"provider":"local","localUrl":"127.0.0.1:PORT","localModel":"qwen3:8b"}"#,
        )],
        server: true,
        ..Start::default()
    });
    app.key(with_mod!("l"));
    ask(&mut app, "What is six times seven?");
    app.until("it answers from the image", |app| {
        saved(app).contains("The local model says **42**.")
    });
}
