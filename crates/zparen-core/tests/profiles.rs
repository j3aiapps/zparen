use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;
use zparen_core::ops::{Op, Reply};
use zparen_core::profiles::{BreakOn, BuildOptions, EnvVar, LispProfile, ProfilesInfo};
use zparen_core::session::{Levels, SessionConfig};
use zparen_core::swank::{Debugger, Event};
use zparen_core::workbench::{AppEvent, CommonLisp, LispOptions, Request, Response, SessionState, Workbench};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("zparen-prof-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A workbench with its own data folder and a new project, named NAME, open.
async fn project(name: &str) -> (Arc<Workbench>, PathBuf) {
    let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources");
    let mut cfg = SessionConfig::new(resources);
    cfg.data_dir = tmp(&format!("{name}-data"));
    let wb = Workbench::new(cfg);
    let parent = tmp(name).display().to_string();
    let Response::Project { project } = wb.handle(Request::NewProject { parent, name: name.into(), deps: Default::default(), language: Default::default() }).await.unwrap() else { panic!() };
    (wb, project.root.into())
}

async fn info(wb: &Arc<Workbench>, request: Request) -> ProfilesInfo {
    let Response::Profiles(info) = wb.handle(request).await.unwrap() else { panic!() };
    info
}

async fn save_and_choose(wb: &Arc<Workbench>, profile: LispProfile) -> ProfilesInfo {
    let name = profile.name.clone();
    info(wb, Request::SaveProfile { was: None, profile }).await;
    info(wb, Request::ChooseProfile { name }).await
}

async fn eval(wb: &Arc<Workbench>, form: &str) -> String {
    let op = Op::Eval { form: form.into(), package: "CL-USER".into() };
    let Response::Lisp { reply: Reply::Evaluated { value, .. } } = wb.handle(Request::Lisp { op }).await.unwrap() else { panic!() };
    value
}

async fn finish(rx: &mut Receiver<AppEvent>, task: &str) -> (bool, String) {
    let mut out = String::new();
    let ok = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            match rx.recv().await.unwrap() {
                AppEvent::TaskOutput { task: t, text } if t == task => out.push_str(&text),
                AppEvent::TaskFinished { task: t, ok, message } if t == task => {
                    out.push_str(&message);
                    return ok;
                }
                _ => {}
            }
        }
    })
    .await;
    (ok.unwrap_or_else(|_| panic!("{task} did not finish:\n{out}")), out)
}

/// The levels code compiles with, with `restrict-compiler-policy` counted in.
async fn levels(wb: &Arc<Workbench>) -> String {
    eval(wb, "(list (sb-c::policy sb-c::*policy* debug) (sb-c::policy sb-c::*policy* speed) (sb-c::policy sb-c::*policy* safety))").await
}

/// Where the session writes a file it compiles.
const FASL: &str = "(namestring (asdf:apply-output-translations \"/tmp/a.fasl\"))";

#[tokio::test]
async fn a_profile_starts_lisp_with_its_own_options_after_a_restart() {
    let (wb, _) = project("startup-zen").await;
    let first = info(&wb, Request::Profiles).await;
    assert_eq!((first.chosen.as_str(), first.restart), ("Default", false));
    assert_eq!(levels(&wb).await, "(3 1 1)", "the default profile compiles as ZParen always has");

    assert!(info(&wb, Request::ChooseProfile { name: "Fast".into() }).await.restart);
    assert_eq!(levels(&wb).await, "(3 1 1)", "the running Lisp stays as it is");
    wb.handle(Request::RestartSession).await.unwrap();
    assert!(!info(&wb, Request::Profiles).await.restart);
    assert_eq!(levels(&wb).await, "(1 2 1)");
    let cache = eval(&wb, FASL).await;
    assert!(cache.contains("/plain-debug1-speed2/"), "its fasls are kept apart: {cache}");

    let mine = LispProfile {
        name: "Mine".into(),
        heap_mb: 700,
        args: "--control-stack-size 5MB --eval '(defvar cl-user::*early* 1)'".into(),
        env: vec![EnvVar { name: "ZEN_MODE".into(), value: "a b".into() }],
        levels: Levels { safety: Some(3), ..Levels::default() },
        ..LispProfile::default()
    };
    assert!(save_and_choose(&wb, mine).await.restart);
    wb.handle(Request::RestartSession).await.unwrap();
    assert_eq!(levels(&wb).await, "(3 1 3)", "a level the profile leaves out is as in Settings");
    let got = eval(&wb, "(list (floor (sb-ext:dynamic-space-size) 1048576) (floor (extern-alien \"thread_control_stack_size\" (unsigned 32)) 1048576) cl-user::*early* (uiop:getenv \"ZEN_MODE\"))").await;
    assert_eq!(got, "(700 5 1 \"a b\")");

    assert!(info(&wb, Request::DeleteProfile { name: "Mine".into() }).await.restart, "the project is back on the default");
    wb.handle(Request::SetLispOptions { options: LispOptions { debug_code: false, ..LispOptions::default() } }).await.unwrap();
    wb.handle(Request::RestartSession).await.unwrap();
    assert_eq!(levels(&wb).await, "(1 1 1)", "the default follows Settings");
    assert!(eval(&wb, FASL).await.contains("/plain/tmp/"));
    wb.stop().await;
}

async fn next_debugger(rx: &mut Receiver<AppEvent>, wait: u64) -> Option<Debugger> {
    tokio::time::timeout(Duration::from_secs(wait), async {
        loop {
            if let AppEvent::Lisp { event: Event::Debug(d) } = rx.recv().await.unwrap() {
                return d;
            }
        }
    })
    .await
    .ok()
}

#[tokio::test]
async fn break_on_stops_repl_code_at_a_handled_error_and_nothing_else() {
    let (wb, _) = project("break-zen").await;
    let handled = || Op::ReplEval { input: "(handler-case (error \"inner\") (error () :handled))".into(), package: "CL-USER".into() };
    let stopping = LispProfile { name: "Stopping".into(), break_on: BreakOn::Errors, frames: 3, ..LispProfile::default() };
    assert!(!save_and_choose(&wb, stopping).await.restart, "the debugger's options need no restart");

    let mut rx = wb.subscribe();
    let running = tokio::spawn({
        let (wb, op) = (wb.clone(), handled());
        async move { wb.handle(Request::Lisp { op }).await }
    });
    let d = next_debugger(&mut rx, 20).await.expect("the handled error stops");
    assert!(d.condition.contains("inner"), "{}", d.condition);
    let _ = wb.handle(Request::Lisp { op: Op::EvalInFrame { thread: d.thread, frame: 0, form: "(ignore-errors (error \"asked\"))".into(), package: "CL-USER".into() } }).await.unwrap();
    let Response::Lisp { reply: Reply::Frames { items } } = wb.handle(Request::Lisp { op: Op::Backtrace { thread: d.thread, start: 0, end: 5 } }).await.unwrap() else { panic!() };
    assert!(!items.is_empty());
    let form = "(length (ignore-errors (error \"inside a request\")))";
    assert_eq!(eval(&wb, form).await, "0", "ZParen's own requests do not stop");
    // Swank reports a request that leaves the debugger as aborted.
    let _ = wb.handle(Request::Lisp { op: Op::DebuggerContinue { thread: d.thread } }).await;
    tokio::time::timeout(Duration::from_secs(20), running).await.expect("the code goes on").unwrap().unwrap();
    assert!(next_debugger(&mut rx, 1).await.is_none(), "nothing else stopped");

    info(&wb, Request::ChooseProfile { name: "Default".into() }).await;
    tokio::time::timeout(Duration::from_secs(20), wb.handle(Request::Lisp { op: handled() })).await.expect("it no longer stops").unwrap();
    eval(&wb, "(setf *break-on-signals* 'type-error)").await;
    wb.handle(Request::Lisp { op: Op::ReplEval { input: "(defvar *seen* *break-on-signals*)".into(), package: "CL-USER".into() } }).await.unwrap();
    assert_eq!(eval(&wb, "cl-user::*seen*").await, "TYPE-ERROR", "without a profile's choice, the user's own holds");
    wb.stop().await;
}

#[tokio::test]
async fn images_and_builds_of_different_levels_are_kept_apart() {
    let (wb, root) = project("apart-zen").await;
    let main = root.join("src/main.lisp");
    let text = std::fs::read_to_string(&main).unwrap();
    // The binary says which levels it was compiled with.
    std::fs::write(&main, text.replace("(defun main", "(defmacro compiled-speed () (sb-c::policy sb-c::*policy* speed))\n(defun main").replace("(greet \"world\")", "(format nil \"speed ~a ~a\" (compiled-speed) (uiop:getenv \"ZEN_MODE\"))")).unwrap();
    let mut rx = wb.subscribe();
    let has_image = async || {
        let Response::Image { image } = wb.handle(Request::Image).await.unwrap() else { panic!() };
        image
    };
    wb.handle(Request::SaveImage { systems: vec!["apart-zen".into()] }).await.unwrap();
    let (ok, out) = finish(&mut rx, "save startup image").await;
    assert!(ok, "{out}");
    let first = has_image().await.expect("an image");

    let quick = LispProfile {
        name: "Quick".into(),
        levels: Levels { speed: Some(3), ..Levels::default() },
        build: BuildOptions { levels: Levels { speed: Some(3), debug: Some(0), safety: None }, args: "--dynamic-space-size 900MB".into() },
        ..LispProfile::default()
    };
    save_and_choose(&wb, quick).await;
    assert_eq!(has_image().await, None, "the image of other levels is not this profile's");
    wb.handle(Request::SaveImage { systems: vec!["apart-zen".into()] }).await.unwrap();
    let (ok, out) = finish(&mut rx, "save startup image").await;
    assert!(ok, "{out}");
    let second = has_image().await.expect("an image of its own");
    assert!(second.used && second.path != first.path, "{second:?}");
    wb.handle(Request::RestartSession).await.unwrap();
    assert_eq!(eval(&wb, "(and (asdf:component-loaded-p \"apart-zen\") t)").await, "T", "Lisp starts from it");
    assert_eq!(levels(&wb).await, "(3 3 1)");

    let build = async |rx: &mut Receiver<AppEvent>| {
        wb.handle(Request::Build { system: "apart-zen".into() }).await.unwrap();
        let (ok, out) = finish(rx, "build apart-zen").await;
        assert!(ok, "{out}");
        let run = std::process::Command::new(root.join("bin/apart-zen")).env("ZEN_MODE", "here").output().unwrap();
        String::from_utf8_lossy(&run.stdout).trim().to_string()
    };
    assert_eq!(build(&mut rx).await, "speed 3 here");
    info(&wb, Request::ChooseProfile { name: "Default".into() }).await;
    assert_eq!(has_image().await.map(|i| i.path), Some(first.path), "the first image is still there");
    assert_eq!(build(&mut rx).await, "speed 1 here", "an ordinary build does not take the other's fasls");
    wb.stop().await;
}

/// A profile can also change the Lisp itself, whose options then apply to that Lisp.
async fn another_lisp(lisp: CommonLisp, args: &str) {
    let cfg = SessionConfig { runtime: lisp.runtime(), ..SessionConfig::new("") };
    if !cfg.program().is_file() {
        eprintln!("skipped: {} is not installed", lisp.runtime().name());
        return;
    }
    let name = format!("{lisp:?}-zen").to_lowercase();
    let (wb, root) = project(&name).await;
    let main = root.join("src/main.lisp");
    let text = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, text.replace("(greet \"world\")", "(uiop:getenv \"ZEN_MODE\")")).unwrap();
    eval(&wb, "1").await;
    let other = LispProfile {
        name: "Other".into(),
        lisp: Some(lisp),
        program: cfg.program().display().to_string(),
        heap_mb: 700,
        args: args.into(),
        env: vec![EnvVar { name: "ZEN_MODE".into(), value: "a b".into() }],
        levels: Levels { debug: Some(1), speed: Some(2), safety: Some(3) },
        break_on: BreakOn::Errors,
        frames: 3,
        build: BuildOptions { levels: Levels { speed: Some(2), ..Levels::default() }, args: String::new() },
        ..LispProfile::default()
    };
    assert!(save_and_choose(&wb, other).await.restart, "another Lisp needs a restart");
    wb.handle(Request::RestartSession).await.unwrap();
    let Response::Status(status) = wb.handle(Request::Status).await.unwrap() else { panic!() };
    assert!(matches!(status.session, SessionState::Ready { runtime, .. } if runtime == lisp.runtime()), "{status:?}");
    assert!(!info(&wb, Request::Profiles).await.restart);
    assert_eq!(eval(&wb, "(list cl-user::*early* (uiop:getenv \"ZEN_MODE\"))").await, "(1 \"a b\")");
    assert!(eval(&wb, FASL).await.contains("/plain-debug1-speed2-safety3/"));
    let levels = match lisp {
        CommonLisp::Ccl => "(list (ccl::debug-optimize-quantity nil) (ccl::speed-optimize-quantity nil) (ccl::safety-optimize-quantity nil))",
        _ => "(mapcar 'c::cmp-env-optimization '(debug speed safety))",
    };
    assert_eq!(eval(&wb, levels).await, "(1 2 3)");

    let mut rx = wb.subscribe();
    let handled = Op::ReplEval { input: "(handler-case (error \"inner\") (error () :handled))".into(), package: "CL-USER".into() };
    let running = tokio::spawn({
        let (wb, op) = (wb.clone(), handled.clone());
        async move { wb.handle(Request::Lisp { op }).await }
    });
    let d = next_debugger(&mut rx, 20).await.expect("the handled error stops");
    assert!(d.condition.contains("inner"), "{}", d.condition);
    let Response::Lisp { reply: Reply::Frames { items } } = wb.handle(Request::Lisp { op: Op::Backtrace { thread: d.thread, start: 0, end: 5 } }).await.unwrap() else { panic!() };
    assert!(!items.is_empty());
    assert_eq!(eval(&wb, "(length (ignore-errors (error \"inside a request\")))").await, "0", "ZParen's own requests do not stop");
    let _ = wb.handle(Request::Lisp { op: Op::DebuggerContinue { thread: d.thread } }).await;
    tokio::time::timeout(Duration::from_secs(20), running).await.expect("the code goes on").unwrap().unwrap();
    assert!(next_debugger(&mut rx, 1).await.is_none(), "nothing else stopped");

    wb.handle(Request::Build { system: name.clone() }).await.unwrap();
    let (ok, out) = finish(&mut rx, &format!("build {name}")).await;
    assert!(ok, "{out}");
    let run = std::process::Command::new(root.join("bin").join(&name)).env("ZEN_MODE", "here").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "here", "{out}");

    assert!(info(&wb, Request::ChooseProfile { name: "Default".into() }).await.restart);
    wb.handle(Request::RestartSession).await.unwrap();
    assert_eq!(eval(&wb, "(lisp-implementation-type)").await, "\"SBCL\"");
    wb.stop().await;
}

#[tokio::test]
async fn a_profile_runs_clozure_cl() {
    another_lisp(CommonLisp::Ccl, "--stack-size 4M --eval '(defvar cl-user::*early* 1)'").await;
}

#[tokio::test]
async fn a_profile_runs_ecl() {
    another_lisp(CommonLisp::Ecl, "--c-stack 8388608 --eval '(defvar cl-user::*early* 1)'").await;
}
