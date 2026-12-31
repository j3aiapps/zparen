use crate::app::App;
use serde_json::json;

const SOURCE: &str = "main.lisp source";
const FILES: &[(&str, &str)] = &[
    (
        "main.lisp",
        "(defun twice (x)\n  (* 2 x))\n\n(defun main ()\n  (twice 21))\n",
    ),
    ("other.lisp", "(defun use-it ()\n  (twice 4))\n"),
];

const COMPILE: &str = if cfg!(target_os = "macos") {
    "cmd-b"
} else {
    "ctrl-shift-b"
};

#[test]
fn a_file_is_edited_evaluated_and_saved() {
    let mut app = App::open("edit", FILES, json!({}));
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "2 x");
    app.key("shift-right");
    app.write("3");
    let changed = "(defun twice (x)\n  (* 3 x))\n\n(defun main ()\n  (twice 21))\n";
    assert_eq!(app.text(SOURCE), changed);
    app.key(with_mod!("enter"));
    app.does("wait 500");
    app.key(with_mod!("s"));
    app.until("the file is saved", |app| {
        app.project.read("main.lisp") == changed
    });
    app.eval("(twice 5)");
    app.answers("\n15");

    app.click("label:\"main.lisp source\"");
    app.key(with_mod!("z"));
    assert_eq!(app.text(SOURCE), FILES[0].1);
    app.key(with_mod!("shift-z"));
    assert_eq!(app.text(SOURCE), changed);
}

#[test]
fn go_to_definition_crosses_files_and_back_returns() {
    let mut app = App::open("definition", FILES, json!({}));
    app.go_to("main.lisp");
    app.key(COMPILE);
    app.until("Lisp has the function", |app| {
        app.eval("(fboundp 'twice)");
        app.does("wait 300");
        app.transcript().ends_with("FUNCTION TWICE>")
    });
    app.go_to("other.lisp");
    app.cursor_at("other.lisp", "twice 4");
    app.key("f12");
    app.until("the definition's file opens", |app| {
        app.shows("label:\"main.lisp source\"")
    });
    app.key(if cfg!(target_os = "macos") {
        "ctrl-o"
    } else {
        "alt-left"
    });
    app.until("back returns", |app| {
        app.shows("label:\"other.lisp source\"")
    });
}

#[test]
fn vim_keys_edit_and_parinfer_keeps_the_parens() {
    let mut app = App::open("vim", FILES, json!({ "vim": true }));
    app.go_to("main.lisp");
    app.key("g g d d");
    assert!(app.text(SOURCE).starts_with("  (* 2 x)"));
    app.key("u");
    assert_eq!(app.text(SOURCE), FILES[0].1);
    app.key("G o ( l i s t space 1 escape");
    app.until("Parinfer closes the list", |app| {
        app.text(SOURCE).ends_with("\n(list 1)")
    });
    // Escape leaves the cursor on the 1.
    app.key("r 2");
    app.key(": w enter");
    app.until(":w saves", |app| {
        app.project.read("main.lisp").ends_with("\n(list 2)")
    });
}

#[test]
fn compiler_notes_come_with_a_compile_and_go_with_the_fix() {
    let files = [("bad.lisp", "(defun bad ()\n  (no-such-thing 1))\n")];
    let mut app = App::open("notes", &files, json!({}));
    app.go_to("bad.lisp");
    app.key(COMPILE);
    let note = "label:\"style-warning: undefined function: COMMON-LISP-USER::NO-SUCH-THING\"";
    app.until("Problems lists the note", |app| app.shows(note));
    app.cursor_at("bad.lisp", "no-such-thing");
    for _ in 0.."no-such-thing".len() {
        app.key("delete");
    }
    app.write("list");
    app.key(COMPILE);
    app.until("the note goes", |app| !app.shows(note));
}

#[test]
fn one_file_in_two_panes_has_one_text() {
    let mut app = App::open("split", FILES, json!({}));
    app.go_to("main.lisp");
    app.key(with_mod!("\\"));
    app.until("two editors show", |app| {
        app.find("label:\"main.lisp source\"").len() == 2
    });
    app.write(";; both\n");
    app.until("both have the text", |app| {
        let panes = app.find("label:\"main.lisp source\"");
        let with = |e: &serde_json::Value| e["value"].as_str().unwrap().contains(";; both");
        panes.len() == 2 && panes.iter().all(with)
    });
    app.command("Join Editor Panes");
    app.until("one editor is left", |app| {
        app.find("label:\"main.lisp source\"").len() == 1
    });
}

#[test]
fn search_finds_and_replaces_in_the_project() {
    let mut app = App::open("search", FILES, json!({}));
    app.key(with_mod!("shift-f"));
    app.does("wait 300");
    app.write("twice");
    app.key("enter");
    app.click("role:button label:\"(twice 4))\"");
    app.until("the match opens", |app| {
        app.shows("label:\"other.lisp source\"")
    });
    app.click("label:\"Show or hide Replace\"");
    app.click("label:Replace");
    app.write("double");
    app.click("role:button label:All");
    app.until("the files change", |app| {
        app.project.read("main.lisp").contains("(defun double (x)")
            && app.project.read("other.lisp").contains("(double 4)")
    });
}

#[test]
fn a_file_is_checked_while_it_is_typed() {
    let files = [("live.lisp", "(defun fine () 1)\n")];
    let mut app = App::open("live", &files, json!({ "liveCheck": true }));
    app.go_to("live.lisp");
    app.click("role:tab label:Problems");
    app.click("label:\"live.lisp source\"");
    app.key(with_mod!("a"));
    app.write("(defun broken () (no-such-thing 1))\n");
    app.until("Problems lists it", |app| {
        let rows = app.labels("role:button");
        rows.iter().any(|r| r.contains("NO-SUCH-THING"))
    });
}

#[test]
fn a_rename_goes_through_the_project() {
    let mut app = App::open("rename", FILES, json!({}));
    app.eval("(progn (load \"main.lisp\") (load \"other.lisp\"))");
    app.answers("\nT");
    app.go_to("main.lisp");
    app.key(with_mod!("\\"));
    app.until("the file is in two panes", |app| {
        app.find("label:\"main.lisp source\"").len() == 2
    });
    app.cursor_at("main.lisp", "twice (x)");
    app.key("f2");
    app.until("the box opens", |app| app.shows("label:\"New name\""));
    app.key(with_mod!("a"));
    app.write("two-times");
    app.key("enter");
    app.click("role:button label:\"Rename 3 in 2 files\"");
    app.until("the files change", |app| {
        app.project.read("main.lisp").contains("(two-times 21)")
            && app.project.read("other.lisp").contains("(two-times 4)")
    });
    let panes = app.find("label:\"main.lisp source\"");
    let texts: Vec<_> = panes.iter().map(|e| e["value"].as_str()).collect();
    let saved = app.project.read("main.lisp");
    assert_eq!(texts, [Some(saved.as_str()); 2]);
}

#[test]
fn a_change_since_the_commit_can_be_put_back() {
    let mut app = App::open("changes", FILES, json!({}));
    let root = app.project.path().to_path_buf();
    let git = |what: &[&str]| {
        let mut git = std::process::Command::new("git");
        let name = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let done = git.arg("-C").arg(&root).args(name).args(what).output();
        assert!(done.unwrap().status.success(), "{what:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    app.go_to("main.lisp");
    app.write(";; added\n");
    app.does("wait 500");
    app.command("Show Changes");
    let revert = "role:button label:Revert";
    app.until("the change shows", |app| app.shows(revert));
    app.click(revert);
    app.until("the committed text is back", |app| {
        app.text(SOURCE) == FILES[0].1
    });
}

#[test]
fn completion_puts_in_the_chosen_name() {
    let mut app = App::open("completion", &[("main.lisp", "")], json!({}));
    app.go_to("main.lisp");
    for key in [
        "(", "m", "u", "l", "t", "i", "p", "l", "e", "-", "v", "a", "l", "u", "e", "-", "c",
    ] {
        app.write(key);
    }
    // The list has no elements that a test can find.
    app.does("wait 1500");
    app.key("enter");
    app.until("the name is whole", |app| {
        app.text(SOURCE).contains("multiple-value-call")
    });
}

#[test]
fn documentation_is_searched_and_follows_the_cursor() {
    let mut app = App::open("docs", FILES, json!({}));
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "defun twice");
    app.key(with_mod!("shift-d"));
    app.until("the panel has the symbol", |app| {
        app.labels("role:heading") == ["defun"]
    });
    app.click("label:\"Search documentation\"");
    app.write("multiple-value-bin");
    app.click("role:button label:multiple-value-bind");
    app.until("it shows the name", |app| {
        app.labels("role:heading") == ["multiple-value-bind"]
    });
}

#[test]
fn a_tab_is_dragged_within_its_bar() {
    let mut app = App::open("tabs", FILES, json!({}));
    app.go_to("main.lisp");
    app.go_to("other.lisp");
    let files = |app: &mut App| {
        let mut tabs = app.labels("role:tab");
        tabs.retain(|t| t.ends_with(".lisp"));
        tabs
    };
    assert_eq!(files(&mut app), ["main.lisp", "other.lisp"]);
    app.does("drag role:tab label:other.lisp role:tab label:main.lisp");
    app.until("the tabs change places", |app| {
        files(app) == ["other.lisp", "main.lisp"]
    });
}

/// Every key works on the whole text. Run it with `--nocapture` to see what a key takes.
#[test]
fn vim_and_parinfer_work_in_a_long_file() {
    let form = "(defun f (x)\n  (let ((y (* x 2)))\n    (list x y)))\n\n";
    for forms in [5, 2500] {
        let files = [("main.lisp", form.repeat(forms))];
        let files = files.each_ref().map(|(name, text)| (*name, text.as_str()));
        let mut app = App::open("long", &files, json!({ "vim": true }));
        app.go_to("main.lisp");
        app.key("G k k");
        let started = std::time::Instant::now();
        let keys = "O ( l i s t space 1 escape 0 w j k x u";
        app.key(keys);
        let each = started.elapsed() / keys.split(' ').count() as u32;
        eprintln!("a key takes {each:?} in {} lines", 4 * forms);
        assert_eq!(app.text(SOURCE).matches("(list 1)").count(), 1);
    }
}

#[test]
fn a_tab_is_dragged_to_the_other_pane() {
    let mut app = App::open("drag", FILES, json!({}));
    app.go_to("main.lisp");
    app.key(with_mod!("\\"));
    app.until("two editors show", |app| {
        app.find("label:\"main.lisp source\"").len() == 2
    });
    app.go_to("other.lisp");
    let files = |app: &mut App| {
        let mut tabs = app.labels("role:tab");
        tabs.retain(|t| t.ends_with(".lisp"));
        tabs
    };
    assert_eq!(files(&mut app), ["main.lisp", "main.lisp", "other.lisp"]);
    app.does("drag role:tab label:other.lisp role:tab label:main.lisp nth=0");
    app.until("the tab goes before the one it is dropped on", |app| {
        files(app) == ["other.lisp", "main.lisp", "main.lisp"]
    });
}

#[test]
fn a_macro_expands_step_by_step() {
    let code =
        "(defmacro twice (x) `(list ,x ,x))\n(defmacro four (x) `(twice (twice ,x)))\n(four 1)\n";
    let mut app = App::open("macro", &[("main.lisp", code)], json!({}));
    app.eval("(load \"main.lisp\")");
    app.answers("\nT");
    app.go_to("main.lisp");
    app.cursor_at("main.lisp", "(four 1)");
    app.key(with_mod!("shift-m"));
    let first = "role:label label:\"(TWICE (TWICE 1))\"";
    app.until("one step shows", |app| app.shows(first));
    // The name in the expansion is a macro too.
    let place = app.find(first)[0]["bounds"].clone();
    let [x, y] = ["x", "y"].map(|side| place[side].as_f64().unwrap());
    app.does(&format!("click {} {}", x + 20., y + 9.));
    app.until("the outer macro expands in place", |app| {
        app.shows("role:label label:\"(LIST (TWICE 1) (TWICE 1))\"")
    });
    app.click("label:\"Step back\"");
    app.until("the first step is back", |app| app.shows(first));
}
