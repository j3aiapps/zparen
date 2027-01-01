use crate::app::App;
use serde_json::json;

const FILES: &[(&str, &str)] = &[("main.lisp", "(defun main () 1)\n"), ("src/a.lisp", "()\n")];

#[test]
fn the_tree_makes_files_and_follows_the_disk() {
    let mut app = App::open("tree", FILES, json!({}));
    app.until("the tree has the files", |app| {
        app.labels("role:treeitem") == ["src", "main.lisp"]
    });
    app.click("role:treeitem label:src");
    app.until("the folder opens", |app| {
        app.shows("role:treeitem label:a.lisp")
    });
    app.project.write("later.lisp", "()\n");
    app.until("a new file shows", |app| {
        app.shows("role:treeitem label:later.lisp")
    });

    app.click("role:treeitem label:main.lisp");
    app.until("the file opens", |app| {
        app.shows("label:\"main.lisp source\"")
    });
    app.project.write("main.lisp", "(defun main () 2)\n");
    app.until("the editor follows the disk", |app| {
        app.text("main.lisp source") == "(defun main () 2)\n"
    });
}

#[test]
fn quit_asks_about_unsaved_files() {
    let mut app = App::open("quit", FILES, json!({}));
    app.go_to("main.lisp");
    app.write(";; new\n");
    app.key(with_mod!("q"));
    app.answer("Cancel");
    assert!(app.text("main.lisp source").starts_with(";; new"));
    app.key(with_mod!("q"));
    app.answer("Save All");
    app.ends();
    assert!(app.project.read("main.lisp").starts_with(";; new"));
}

#[test]
fn keys_answer_a_question() {
    let mut app = App::open("question", FILES, json!({}));
    app.go_to("main.lisp");
    app.write(";; new\n");
    let asks = "role:button label:\"Save All\" within=question";
    app.key(with_mod!("q"));
    app.until("it asks", |app| app.shows(asks));
    // The question has the keys and the mouse to itself.
    app.write("x");
    app.does("click 600 200");
    app.key(with_mod!("q"));
    assert!(app.shows(asks));
    app.key("escape");
    app.until("the question goes", |app| !app.shows(asks));
    app.write(";; more\n");
    let source = app.text("main.lisp source");
    assert!(source.starts_with(";; new\n;; more\n"), "{source}");
    // Cancel is the last of the three answers, and Save All the first.
    app.key(with_mod!("q"));
    app.until("it asks", |app| app.shows(asks));
    app.key("tab tab enter");
    app.until("the question goes", |app| !app.shows(asks));
    app.key(with_mod!("q"));
    app.until("it asks", |app| app.shows(asks));
    app.key("enter");
    app.ends();
    let saved = app.project.read("main.lisp");
    assert!(saved.starts_with(";; new\n;; more\n"), "{saved}");
}

#[test]
fn the_tree_makes_files_and_editors_follow_the_disk() {
    let mut app = App::open("tree", &[("main.lisp", "(+ 1 1)\n")], json!({}));
    app.go_to("main.lisp");
    app.click("label:\"New file\"");
    app.until("it asks for a name", |app| app.shows("label:Name"));
    app.write("more.lisp");
    app.key("enter");
    app.until("the file opens", |app| {
        app.shows("label:\"more.lisp source\"")
    });
    assert!(app.project.path().join("more.lisp").is_file());
    app.go_to("main.lisp");
    app.project.write("main.lisp", "(+ 2 2)\n");
    app.until("the editor has the new text", |app| {
        app.text("main.lisp source") == "(+ 2 2)\n"
    });
}
