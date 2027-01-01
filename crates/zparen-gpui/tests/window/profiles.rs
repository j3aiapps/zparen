use crate::app::{App, installed};
use serde_json::{Value, json};

const FILES: [(&str, &str); 2] = [
    (
        "demo.asd",
        "(defsystem \"demo\" :components ((:file \"demo\")))\n",
    ),
    ("demo.lisp", "(defpackage #:demo (:use #:cl))\n"),
];

const NAME: &str = "label:\"Profile name\"";

/// The user's first own profile, as the core keeps it.
fn kept(app: &App) -> Value {
    let all: Value = serde_json::from_str(&app.data.read("profiles.json")).unwrap_or_default();
    all["profiles"][0].clone()
}

impl App {
    /// Puts `text` in place of what the field has.
    fn fill(&mut self, field: &str, text: &str) {
        self.click(field);
        self.key(with_mod!("a"));
        self.write(text);
    }

    fn choose(&mut self, option: &str, value: &str) {
        self.click(&format!("role:button label:{option:?}"));
        self.does("wait 200");
        self.click(&format!("role:menuitem label:{value:?}"));
    }

    fn use_profile(&mut self, now: &str, name: &str) {
        self.choose(&format!("Profile: {now}"), name);
    }

    fn picture(&mut self, name: &str) {
        if let Ok(folder) = std::env::var("ZPAREN_PICTURES") {
            self.does("wait 300");
            self.does(&format!("screenshot {folder}/{name}.png"));
        }
    }
}

#[test]
fn a_profile_changes_how_lisp_starts_compiles_and_stops() {
    let mut app = App::open("profiles", &FILES, json!({}));
    let main = app.does("windows")["windows"][0]["id"].clone();
    app.use_profile("Default", "Fast");
    app.answer("Later");
    app.use_profile("Fast · restart to apply", "Edit Profiles…");

    // A copy of one that comes with ZParen is the user's own to change.
    app.other_window();
    app.until("the project's profile shows", |app| {
        app.shows("role:button label:\"Profile: Fast\"")
    });
    app.picture("settings-preset");
    assert!(!app.shows(NAME));
    app.click("role:button label:Copy");
    app.until("the copy shows", |app| {
        app.text("Profile name") == "Fast copy"
    });
    app.fill(NAME, "default");
    app.key("enter");
    app.until("a name that is taken is refused", |app| {
        let said = app.labels("role:alert");
        said.iter().any(|label| label.contains("already"))
    });
    app.picture("settings-refused");
    // Straight from one field to the next keeps both.
    app.fill(NAME, "Strict");
    app.fill(
        "label:\"Profile's arguments\"",
        "--eval '(defvar cl-user::*early* 1)'",
    );
    app.fill(
        "label:\"Profile's environment variables\"",
        "ZEN_MODE=strict one",
    );
    app.choose("Speed level: 2", "3");
    app.choose("Safety level: Lisp's own", "3");
    app.choose(
        "Stop at: Only errors nothing handles",
        "Every error, handled or not",
    );
    app.until("all of it is kept", |app| {
        let kept = kept(app);
        kept["name"] == "Strict"
            && kept["env"] == json!([{ "name": "ZEN_MODE", "value": "strict one" }])
            && kept["args"] == "--eval '(defvar cl-user::*early* 1)'"
            && kept["levels"] == json!({ "debug": 1, "speed": 3, "safety": 3 })
            && kept["breakOn"] == "errors"
    });
    app.picture("settings-own");

    app.does(&format!("target {main}"));
    app.use_profile("Fast · restart to apply", "Strict");
    app.answer("Restart Lisp");
    app.until("Lisp runs with it", |app| {
        app.shows("role:button label:\"Profile: Strict\"")
    });
    app.eval(
        "(list cl-user::*early* (uiop:getenv \"ZEN_MODE\") (sb-c::policy sb-c::*policy* speed) \
         (sb-c::policy sb-c::*policy* safety))",
    );
    app.answers("(1 \"strict one\" 3 3)");
    app.eval("(ignore-errors (error \"handled one\"))");
    app.click("role:button label:\"Close Debugger\"");

    // Without it the project is back on Default, and the debugger's part at once.
    app.command("Lisp Profiles");
    app.other_window();
    app.click("role:button label:\"Delete…\"");
    app.picture("delete");
    app.answer("Delete");
    app.until("it is gone", |app| {
        app.shows("role:button label:\"Profile: Default\"")
    });
    assert!(kept(&app).is_null());
    app.does(&format!("target {main}"));
    app.until("the title bar knows", |app| {
        app.shows("role:button label:\"Profile: Default · restart to apply\"")
    });
    app.eval("(list :went (ignore-errors (error \"quiet one\")))");
    app.answers("(:WENT NIL)");
}

#[test]
fn a_profile_changes_the_lisp() {
    if !installed("ecl") {
        return;
    }
    let mut app = App::open("profile-lisp", &FILES, json!({}));
    let main = app.does("windows")["windows"][0]["id"].clone();
    app.command("Lisp Profiles");
    app.other_window();
    app.click("role:button label:Copy");
    app.until("the copy shows", |app| {
        app.text("Profile name") == "Default copy"
    });
    app.choose("Lisp: As in Settings ▸ Lisp", "ECL");
    app.until("it is kept", |app| kept(app)["lisp"] == "ecl");
    assert!(
        !app.shows("label:\"Heap in MB\""),
        "the heap is an option of SBCL"
    );
    app.picture("settings-ecl");
    app.fill("label:\"Profile's arguments\"", "--c-stack 8388608");
    app.key("enter");
    app.until("the arguments are kept", |app| {
        kept(app)["args"] == "--c-stack 8388608"
    });
    app.does(&format!("target {main}"));
    app.command("Use Profile: Default copy");
    app.answer("Restart Lisp");
    app.until("ECL runs", |app| {
        app.transcript().contains("ECL ")
            && app.shows("role:button label:\"Profile: Default copy\"")
    });
    app.eval("(lisp-implementation-type)");
    app.answers("\"ECL\"");
}
