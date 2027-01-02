//! ZParen's helpers in real Clozure CL and ECL sessions. Each test skips a Lisp that is not installed.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;
use zparen_core::ops::{AutodocArg, CursorMarker, Op, Reply, TestRef, XrefKind};
use zparen_core::session::{Runtime, Session, SessionConfig};
use zparen_core::swank::{Connection, Debugger, Event};
use zparen_core::workbench::{AppEvent, CommonLisp, LispOptions, Request, Response, Workbench};

fn config(runtime: Runtime) -> Option<SessionConfig> {
    let mut cfg = SessionConfig::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources"));
    cfg.runtime = runtime;
    let program = if runtime == Runtime::Ecl { &cfg.ecl } else { &cfg.ccl };
    if !program.is_file() {
        eprintln!("skipped: {} is not installed", runtime.name());
        return None;
    }
    Some(cfg)
}

async fn ask(c: &Connection, op: Op) -> Result<Reply, String> {
    let shown = format!("{op:?}");
    let mut events = c.subscribe();
    match tokio::time::timeout(Duration::from_secs(30), op.run(c)).await {
        Ok(reply) => reply.map_err(|e| format!("{shown}: {e}")),
        Err(_) => {
            let mut opened = Vec::new();
            while let Ok(e) = events.try_recv() {
                if let Event::Debug(d) = e {
                    opened.push(format!("{} {:?}", d.condition, d.frames.iter().take(14).map(|f| &f.description).collect::<Vec<_>>()));
                }
            }
            Err(format!("{shown}: no answer. Debuggers: {opened:?}"))
        }
    }
}

async fn run(c: &Connection, op: Op) -> Reply {
    ask(c, op).await.unwrap()
}

fn user() -> String {
    "COMMON-LISP-USER".into()
}

fn eval(form: &str) -> Op {
    Op::Eval { form: form.into(), package: user() }
}

async fn value(c: &Connection, form: &str) -> String {
    let Reply::Evaluated { value, .. } = run(c, eval(form)).await else { panic!("{form}") };
    value
}

async fn next_debugger(events: &mut Receiver<Event>) -> Debugger {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Event::Debug(d) = events.recv().await.unwrap() {
                return d;
            }
        }
    })
    .await
    .expect("debugger event")
}

fn folder(name: &str, runtime: Runtime) -> PathBuf {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("zparen-{name}-{runtime:?}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn editor(runtime: Runtime) {
    let Some(cfg) = config(runtime) else { return };
    let s = Session::start(&cfg).await.expect("the Lisp starts");
    let c = &s.conn;
    let version = value(c, runtime.version_form()).await;
    assert!(version.trim_matches('"').starts_with(runtime.name()), "{version}");
    let mut events = c.subscribe();

    assert_eq!(run(c, eval("(progn (princ \"hi\") (+ 1 2))")).await, Reply::Evaluated { output: "hi".into(), value: "3".into() });
    run(c, Op::ReplEval { input: "(progn (princ \"é\") (* 6 7))".into(), package: user() }).await;
    let mut printed = String::new();
    while let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(400), events.recv()).await {
        if let Event::Output { text, .. } = e {
            printed.push_str(&text);
        }
    }
    assert!(printed.contains('é') && printed.contains("42"), "{printed:?}");

    let dir = folder("editor", runtime);
    let file = dir.join("shapes.lisp");
    let text = "(in-package #:cl-user)\n\n(defun square (x)\n  \"The square of X, x².\"\n  (* x x))\n\n(defmacro twice (form)\n  `(progn ,form ,form))\n\n(defun area (w &key (h 1))\n  (* (square w) h))\n";
    std::fs::write(&file, text).unwrap();
    let path = file.display().to_string();
    let compiled = run(c, Op::CompileFile { path: path.clone(), load: true }).await;
    assert!(matches!(compiled, Reply::Compiled { success: true, .. }), "{compiled:?}");
    assert_eq!(value(c, "(area 3 :h 2)").await, "18");

    let Reply::Definitions { items } = run(c, Op::FindDefinitions { name: "area".into(), package: user() }).await else { panic!() };
    let at = items.first().and_then(|d| d.location.as_ref()).expect("area has a place");
    assert_eq!(at.file.as_deref(), Some(path.as_str()));
    let start = text[..text.find("(defun area").unwrap()].chars().count();
    assert_eq!(at.offset, Some(start as i64), "a character place, though the text before it has one of two bytes");

    let form = "(defun cube (x)\n  (let ((unused 1))\n    (* x (square x))))";
    let compiled = run(c, Op::CompileForm { form: form.into(), package: user(), buffer: "shapes.lisp".into(), file: Some(path.clone()), offset: 1 }).await;
    assert!(matches!(compiled, Reply::Compiled { success: true, .. }), "{compiled:?}");
    assert_eq!(value(c, "(cube 3)").await, "27");
    let Reply::Definitions { items } = run(c, Op::FindDefinitions { name: "cube".into(), package: user() }).await else { panic!() };
    let at = items.first().and_then(|d| d.location.as_ref()).expect("cube has a place");
    assert_eq!((at.file.as_deref(), at.offset), (Some(path.as_str()), Some(1)), "a compiled form is found where the buffer had it");

    let Reply::Completions { items } = run(c, Op::Complete { prefix: "squa".into(), package: user(), form: None }).await else { panic!() };
    assert_eq!(items.first().map(|i| i.label.as_str()), Some("square"), "{items:?}");

    let token = |t: &str| AutodocArg::Token(t.into());
    let doc = run(c, Op::Autodoc { form: vec![token("area"), token("2"), token(""), AutodocArg::Cursor(CursorMarker { cursor: true })], package: user() }).await;
    let Reply::Arglist { text: args, .. } = &doc else { panic!("{doc:?}") };
    assert!(args.to_lowercase().contains("area w"), "{args}");

    let Reply::Text { text: about } = run(c, Op::Describe { symbol: "square".into(), package: user() }).await else { panic!() };
    assert!(about.to_lowercase().contains("square"), "{about}");

    let names = ["let", "twice", "square", "nope-nope"].map(String::from).to_vec();
    let Reply::Names { items } = run(c, Op::ClassifySymbols { names, package: user() }).await else { panic!() };
    assert_eq!(items, ["special", "macro", "function", ""]);

    let Reply::Text { text: expanded } = run(c, Op::Macroexpand { form: "(twice (square 2))".into(), package: user(), all: false }).await else { panic!() };
    assert!(expanded.to_lowercase().starts_with("(progn"), "{expanded}");

    let checked = run(c, Op::CheckText { text: "(defun checked (x)\n  (+ x y-free))\n".into(), package: user(), file: None }).await;
    let Reply::Compiled { notes, .. } = &checked else { panic!("{checked:?}") };
    assert!(notes.iter().any(|n| n.message.to_lowercase().contains("y-free")), "{notes:?}");
    assert_eq!(value(c, "(fboundp 'checked)").await, "NIL", "a check defines nothing");
    let checked = run(c, Op::CheckText { text: "(defun ok (x) x)\n(oops".into(), package: user(), file: None }).await;
    let Reply::Compiled { success: false, notes, .. } = &checked else { panic!("{checked:?}") };
    assert!(notes.iter().any(|n| n.location.as_ref().and_then(|l| l.offset) == Some(17)), "a note points at the unclosed form: {notes:?}");

    let xref = ask(c, Op::Xref { kind: XrefKind::Callers, name: "square".into(), package: user() }).await;
    if runtime == Runtime::Ecl {
        assert!(xref.unwrap_err().contains("keeps no record"));
    } else {
        let Ok(Reply::Definitions { items }) = xref else { panic!("{xref:?}") };
        assert_eq!(items.len(), 2, "area and cube call square: {items:?}");
    }

    let Reply::Expansion { text: step, .. } = run(c, Op::Macrostep { form: "(twice (square 2))".into(), package: user() }).await else { panic!() };
    assert!(step.to_lowercase().starts_with("(progn"), "{step}");
    if runtime == Runtime::Ccl {
        let Reply::Text { text: code } = run(c, Op::Disassemble { name: "square".into(), package: user() }).await else { panic!() };
        assert!(code.contains("nargs"), "{code}");
    }
    let Reply::Names { items } = run(c, Op::ListPackages).await else { panic!() };
    assert!(items.iter().any(|p| p == "COMMON-LISP-USER"), "{items:?}");
    assert!(matches!(run(c, Op::ListThreads).await, Reply::Threads { items } if !items.is_empty()));

    let page = run(c, Op::Inspect { form: "(list 1 \"two\" 'three)".into(), package: user() }).await;
    assert!(format!("{page:?}").contains("two"), "{page:?}");
    assert!(matches!(run(c, Op::InspectPart { index: 0 }).await, Reply::Inspector(_)));
    assert!(matches!(run(c, Op::InspectorBack).await, Reply::Inspector(_)));

    assert_eq!(run(c, Op::DesignatorAt { text: "(in-package #:cl-u".into() }).await, Reply::Text { text: "package".into() });
    let rename = |after: &str| Op::CheckRename { before: "(let ((a 1)) (+ a 1))".into(), after: after.into(), package: user() };
    let (same, different) = (run(c, rename("(let ((b 1)) (+ b 1))")).await, run(c, rename("(let ((b 1)) (+ a 1))")).await);
    if runtime == Runtime::Ecl {
        assert!(matches!(&same, Reply::Text { text } if text.starts_with("unchecked: ")), "ECL does not expand a whole form: {same:?}");
    } else {
        assert_eq!((same, different), (Reply::Text { text: "same".into() }, Reply::Text { text: "different".into() }));
    }
    assert_eq!(run(c, Op::RenameTarget { token: "square".into(), package: user() }).await, Reply::Text { text: "COMMON-LISP-USER\nSQUARE".into() });
    let tokens = "COMMON-LISP-USER\t\tsquare\nCOMMON-LISP-USER\t\tarea".into();
    assert_eq!(run(c, Op::RenameMatches { home: user(), name: "SQUARE".into(), tokens }).await, Reply::Text { text: "yn".into() });
    assert!(matches!(run(c, Op::PluginManifest).await, Reply::Text { text } if text.contains("\"plugins\":")));
    assert!(matches!(run(c, Op::ReloadPlugins).await, Reply::Text { text } if text.contains("\"plugins\":")));

    while let Ok(e) = events.try_recv() {
        assert!(!matches!(e, Event::Debug(_)), "{e:?}");
    }
    s.stop().await;
    std::fs::remove_dir_all(&dir).ok();
}

async fn debugger(runtime: Runtime) {
    let Some(cfg) = config(runtime) else { return };
    let s = Session::start(&cfg).await.expect("the Lisp starts");
    let c = s.conn.clone();
    let mut events = c.subscribe();
    let dir = folder("debugger", runtime);
    let file = dir.join("broken.lisp");
    std::fs::write(&file, "(in-package #:cl-user)\n\n(defun half (n)\n  (let ((d 0))\n    (list (/ n d))))\n\n(defun outer (n)\n  (list (half (+ n 1))))\n").unwrap();
    run(&c, Op::CompileFile { path: file.display().to_string(), load: true }).await;

    let pending = tokio::spawn({
        let c = c.clone();
        async move { eval("(outer 3)").run(&c).await }
    });
    let d = next_debugger(&mut events).await;
    let half = d.frames.iter().position(|f| f.description.to_lowercase().contains("half")).unwrap_or_else(|| panic!("half has a frame: {d:?}"));
    assert!(d.frames[half + 1].description.to_lowercase().contains("outer"), "{:?}", d.frames);
    assert!(half <= 4, "the debugger's own frames are not shown: {:?}", d.frames);
    let half = half as i64;
    let thread = d.thread;
    let text = run(&c, Op::DebuggerSummary { thread, root: Some(dir.display().to_string()) }).await;
    let Reply::Text { text } = text else { panic!("{text:?}") };
    let summary: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(summary["title"].as_str().is_some_and(|h| !h.is_empty()), "{summary}");
    let Reply::Locals { items } = run(&c, Op::FrameLocals { thread, frame: half }).await else { panic!() };
    assert_eq!((items[0].name.as_str(), items[0].value.as_str()), ("N", "4"), "{items:?}");
    let Reply::Location { location: Some(at) } = run(&c, Op::FrameSource { thread, frame: half }).await else { panic!() };
    assert_eq!(at.file, Some(file.display().to_string()));
    let sum = run(&c, Op::EvalInFrame { thread, frame: half, form: "(+ n 1)".into(), package: user() }).await;
    assert!(matches!(&sum, Reply::Text { text } if text.starts_with("=> 5")), "{sum:?}");
    // Every frame answers, whoever's code it is.
    for f in &d.frames {
        for op in [Op::FrameLocals { thread, frame: f.index }, Op::FrameSource { thread, frame: f.index }] {
            if let Err(e) = ask(&c, op).await {
                assert!(!e.contains("no answer"), "{e}");
            }
        }
    }
    let _ = ask(&c, Op::DebuggerTopLevel { thread }).await;
    assert!(tokio::time::timeout(Duration::from_secs(20), pending).await.expect("the request ends").unwrap().is_err());

    // Evaluating again after a fix runs the new code.
    let pending = tokio::spawn({
        let c = c.clone();
        async move { eval("(outer 3)").run(&c).await }
    });
    let d = next_debugger(&mut events).await;
    eval("(defun half (n) (list (/ n 2)))").run(&c).await.unwrap();
    let index = d.restarts.iter().position(|r| r.name == "RETRY").expect("the restart is listed") as i64;
    let _ = ask(&c, Op::InvokeRestart { thread: d.thread, level: d.level, index }).await;
    let reply = tokio::time::timeout(Duration::from_secs(20), pending).await.expect("the request ends").unwrap().unwrap();
    assert_eq!(reply, Reply::Evaluated { output: String::new(), value: "((2))".into() });

    // A restart that takes a value.
    let pending = tokio::spawn({
        let c = c.clone();
        async move { eval("(+ 1 (restart-case (error \"no number\") (use-value (v) :interactive (lambda () (list 0)) v)))").run(&c).await }
    });
    let d = next_debugger(&mut events).await;
    let index = d.restarts.iter().position(|r| r.name.to_uppercase().contains("USE-VALUE")).expect("the restart is listed") as i64;
    let _ = ask(&c, Op::InvokeRestartWithValue { thread: d.thread, level: d.level, index, form: "(* 4 10)".into(), package: user() }).await;
    let reply = tokio::time::timeout(Duration::from_secs(20), pending).await.expect("the request ends").unwrap().unwrap();
    assert_eq!(reply, Reply::Evaluated { output: String::new(), value: "41".into() });

    // Interrupt stops a loop.
    let pending = tokio::spawn({
        let c = c.clone();
        async move { Op::ReplEval { input: "(loop)".into(), package: user() }.run(&c).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    run(&c, Op::Interrupt).await;
    let d = next_debugger(&mut events).await;
    let _ = ask(&c, Op::DebuggerTopLevel { thread: d.thread }).await;
    let _ = tokio::time::timeout(Duration::from_secs(20), pending).await.expect("the loop ends").unwrap();
    assert_eq!(value(&c, "(+ 1 1)").await, "2");
    s.stop().await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn clozure_cl_answers_the_editor() {
    editor(Runtime::Ccl).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ecl_answers_the_editor() {
    editor(Runtime::Ecl).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn clozure_cl_errors_open_the_debugger() {
    debugger(Runtime::Ccl).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ecl_errors_open_the_debugger() {
    debugger(Runtime::Ecl).await;
}

async fn finish(rx: &mut Receiver<AppEvent>, task: &str) -> (bool, String) {
    let mut out = String::new();
    let done = tokio::time::timeout(Duration::from_secs(150), async {
        loop {
            match rx.recv().await.unwrap() {
                AppEvent::TaskOutput { task: t, text } if t == task => out.push_str(&text),
                AppEvent::Lisp { event: Event::Output { text, .. } } => out.push_str(&text),
                AppEvent::Lisp { event: Event::Debug(d) } => out.push_str(&format!("\n[debugger] {}\n{:#?}\n", d.condition, d.frames.iter().take(12).map(|f| &f.description).collect::<Vec<_>>())),
                AppEvent::TaskFinished { task: t, ok, message } if t == task => {
                    out.push_str(&message);
                    return ok;
                }
                _ => {}
            }
        }
    })
    .await;
    (done.unwrap_or_else(|_| panic!("{task} did not finish. Output so far:\n{out}")), out)
}

async fn ask_wb(wb: &Arc<Workbench>, request: Request) -> Result<Response, String> {
    let shown = format!("{request:?}");
    let mut rx = wb.subscribe();
    let limit = if matches!(request, Request::CleanTests { .. }) { 120 } else { 60 };
    let Ok(reply) = tokio::time::timeout(Duration::from_secs(limit), wb.handle(request)).await else {
        let mut seen = String::new();
        while let Ok(e) = rx.try_recv() {
            match e {
                AppEvent::Lisp { event: Event::Output { text, .. } } => seen.push_str(&text),
                AppEvent::Lisp { event: Event::Debug(d) } => seen.push_str(&format!("[debugger] {} {:#?}", d.condition, d.frames.iter().take(20).map(|f| &f.description).collect::<Vec<_>>())),
                _ => {}
            }
        }
        panic!("{shown} did not return. Lisp said:\n{seen}");
    };
    reply
}

/// The choice in Settings starts the Lisp, and a project loads, tests and builds in it.
async fn project(runtime: Runtime) {
    let Some(mut cfg) = config(runtime) else { return };
    cfg.runtime = Runtime::Sbcl;
    let dir = folder("project", runtime);
    cfg.data_dir = dir.join("data");
    let wb = Workbench::new(cfg);
    let mut rx = wb.subscribe();
    let common_lisp = if runtime == Runtime::Ecl { CommonLisp::Ecl } else { CommonLisp::Ccl };
    ask_wb(&wb, Request::SetLispOptions { options: LispOptions { common_lisp, ..Default::default() } }).await.unwrap();
    let new = Request::NewProject { parent: dir.display().to_string(), name: "hello-zen".into(), deps: Default::default(), language: Default::default() };
    let Response::Project { project } = ask_wb(&wb, new).await.unwrap() else { panic!() };
    let op = |form: &str| Request::Lisp { op: eval(form) };
    let Response::Lisp { reply: Reply::Evaluated { value, .. } } = ask_wb(&wb, op(runtime.version_form())).await.unwrap() else { panic!() };
    assert!(value.contains(runtime.name()), "{value}");

    let Response::Systems { systems } = ask_wb(&wb, Request::ProjectSystems).await.unwrap() else { panic!() };
    assert_eq!(systems.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["hello-zen", "hello-zen/tests"]);
    ask_wb(&wb, Request::LoadSystem { name: "hello-zen".into() }).await.unwrap();
    let (ok, out) = finish(&mut rx, "load hello-zen").await;
    assert!(ok, "{out}");
    ask_wb(&wb, Request::TestSystem { name: "hello-zen".into() }).await.unwrap();
    let (ok, out) = finish(&mut rx, "test hello-zen").await;
    assert!(ok && out.contains("All tests passed."), "{out}");
    assert!(ask_wb(&wb, Request::SaveImage { systems: vec!["hello-zen".into()] }).await.unwrap_err().contains("Only SBCL"));

    ask_wb(&wb, Request::Build { system: "hello-zen".into() }).await.unwrap();
    let (ok, out) = finish(&mut rx, "build hello-zen").await;
    assert!(ok, "{out}");
    let run = std::process::Command::new(PathBuf::from(&project.root).join("bin/hello-zen")).output().expect("the built program runs");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "Hello, world!\n", "{}\n{out}", String::from_utf8_lossy(&run.stderr));

    if zparen_core::project::quicklisp_setup().is_some() {
        let root = dir.join("ct");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ct.asd"), "(defsystem \"ct\" :depends-on (\"fiveam\") :components ((:file \"ct\")))").unwrap();
        let source = "(defpackage #:ct (:use #:cl #:fiveam))\n(in-package #:ct)\n(def-suite ct)\n(in-suite ct)\n(test uses-helper (is (= 7 (helper))))\n(test plain (is (= 1 1)))\n";
        std::fs::write(root.join("ct.lisp"), source).unwrap();
        ask_wb(&wb, Request::OpenProject { root: root.display().to_string() }).await.unwrap();
        ask_wb(&wb, Request::LoadSystem { name: "ct".into() }).await.unwrap();
        let (ok, out) = finish(&mut rx, "load ct").await;
        assert!(ok, "{out}");
        ask_wb(&wb, op("(defun ct::helper () 7)")).await.unwrap();
        let tests: Vec<_> = ["CT::USES-HELPER", "CT::PLAIN"].map(|id| TestRef { framework: "fiveam".into(), id: id.into() }).into();
        let run = |r: Response| match r {
            Response::Lisp { reply: Reply::Tests(run) } => (run.passed, run.failed),
            other => panic!("{other:?}"),
        };
        let live = ask_wb(&wb, Request::Lisp { op: Op::RerunTests { tests: tests.clone() } }).await.unwrap();
        assert_eq!(run(live), (2, 0), "the running Lisp passes on the REPL's definition");
        let clean = ask_wb(&wb, Request::CleanTests { system: "ct".into(), tests: tests.clone() }).await.unwrap();
        assert_eq!(run(clean), (1, 1), "a fresh Lisp has only the files");
        std::fs::write(root.join("ct.lisp"), format!("{source}(defun helper (\n")).unwrap();
        let err = ask_wb(&wb, Request::CleanTests { system: "ct".into(), tests }).await.unwrap_err();
        println!("{runtime:?} a file that does not load: {err}");
        assert!(!err.is_empty(), "a file that does not load says why");
    }

    // The way back.
    ask_wb(&wb, Request::SetLispOptions { options: LispOptions::default() }).await.unwrap();
    ask_wb(&wb, Request::RestartSession).await.unwrap();
    let Response::Lisp { reply: Reply::Evaluated { value, .. } } = ask_wb(&wb, op("(cl:lisp-implementation-type)")).await.unwrap() else { panic!() };
    assert_eq!(value, "\"SBCL\"");
    wb.stop().await;
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn clozure_cl_runs_a_project() {
    project(Runtime::Ccl).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ecl_runs_a_project() {
    project(Runtime::Ecl).await;
}
