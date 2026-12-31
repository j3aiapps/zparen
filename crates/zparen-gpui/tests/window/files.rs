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

const SAVE_ALL: usize = 0;
const CANCEL: usize = 2;

#[test]
fn quit_asks_about_unsaved_files() {
    let mut app = App::open("quit", FILES, json!({}));
    app.go_to("main.lisp");
    app.write(";; new\n");
    app.key(with_mod!("q"));
    app.answer(CANCEL);
    assert!(app.text("main.lisp source").starts_with(";; new"));
    app.key(with_mod!("q"));
    app.answer(SAVE_ALL);
    app.ends();
    assert!(app.project.read("main.lisp").starts_with(";; new"));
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
