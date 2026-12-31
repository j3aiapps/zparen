//! An installed app that finds a new release and becomes it. `tests/update` has the release, which
//! a key made only for it signed.

use crate::app::{App, BUILT, Folder, Start};
use serde_json::json;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

const KEY: &str = include_str!("../update/test.key.pub");
const SIGNATURE: &str = include_str!("../update/ZParen.app.tar.gz.sig");
const ARCHIVE: &[u8] = include_bytes!("../update/ZParen.app.tar.gz");

/// Serves the feed and `archive`, and returns the feed's address.
fn serve(version: &str, archive: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let site = format!("http://{}", listener.local_addr().unwrap());
    let download = json!({ "signature": SIGNATURE, "url": format!("{site}/app") });
    let feed = json!({
        "version": version,
        "notes": "",
        "platforms": { format!("darwin-{}", std::env::consts::ARCH): download },
    });
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
            let asked = lines.next().unwrap_or_default();
            lines.find(String::is_empty);
            let body = match asked.starts_with("GET /app ") {
                true => archive.clone(),
                false => feed.to_string().into_bytes(),
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            (&stream).write_all(&[head.as_bytes(), &body].concat()).ok();
        }
    });
    format!("{site}/latest.json")
}

/// A copy of the app in a bundle of its own, and its program.
fn install() -> (Folder, PathBuf) {
    let folder = Folder::new("apps");
    let program = folder.path().join("ZParen.app/Contents/MacOS/zparen");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::copy(BUILT, &program).unwrap();
    (folder, program)
}

fn start(name: &'static str, program: &Path, feed: &str) -> App {
    App::start(Start {
        name,
        files: &[("main.lisp", "(defun start () 1)\n")],
        program: Some(program),
        env: &[
            ("ZPAREN_UPDATE_URL", feed),
            ("ZPAREN_UPDATE_PUBKEY", KEY.trim()),
        ],
        ..Start::default()
    })
}

/// Asks for updates, and takes the one that is offered.
fn update(app: &mut App) {
    app.command("Check for Updates");
    app.does("wait 1500");
    // Install and Restart, the upper one of two buttons.
    app.does("click 600 411");
}

#[test]
fn an_update_takes_the_place_of_the_app() {
    let (_apps, program) = install();
    let feed = serve("99.0.0", ARCHIVE.to_vec());
    let mut app = start("update", &program, &feed);
    app.go_to("main.lisp");
    app.write(";; not saved\n");
    update(&mut app);
    // Save All, once the new version is here.
    app.does("wait 1500");
    app.answer(0);
    app.ends();
    let source = app.project.read("main.lisp");
    assert!(source.starts_with(";; not saved\n"), "{source}");
    let new = std::process::Command::new(&program).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&new.stdout), "ZParen 99\n");
}

#[test]
fn an_update_that_is_not_signed_as_announced_changes_nothing() {
    let (_apps, program) = install();
    let feed = serve("100.0.0", ARCHIVE.to_vec());
    let mut app = start("update-wrong", &program, &feed);
    update(&mut app);
    app.until("the download starts", |app| {
        app.transcript().contains("Downloading ZParen 100.0.0…")
    });
    app.does("wait 1500");
    let size = |path: &Path| std::fs::metadata(path).unwrap().len();
    assert_eq!(size(&program), size(Path::new(BUILT)));
}
