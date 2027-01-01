//! Runs ZParen with folders of its own, and drives its window. GPUI Kit's driver takes one command
//! on each line and answers each with a line of JSON.

use serde_json::{Value, json};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// How long a step may take. The first Lisp of a new build makes its core first.
const PATIENCE: Duration = Duration::from_secs(60);

pub const BUILT: &str = env!("CARGO_BIN_EXE_zparen-gpui");
pub const TRANSCRIPT: &str = "REPL transcript";
const INPUT: &str = "REPL input";

/// A folder that goes when the test ends.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let nth = MADE.fetch_add(1, Ordering::Relaxed);
        // Lisp knows a file by its real path, and /var is a link on a Mac.
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let folder = temp.join(format!("zparen-window-{}-{nth}/{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap_or_default()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(self.0.parent().unwrap()).ok();
    }
}

/// The settings of a test: no Vim keys, and nothing that compiles by itself.
fn settings() -> Value {
    json!({ "vim": false, "liveCheck": false, "compileOnSave": false, "compileOnChange": false })
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// Whether a program is where ZParen looks for it.
pub fn installed(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let usual = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from);
    let found = std::env::split_paths(&path)
        .chain(usual)
        .any(|folder| folder.join(program).is_file());
    if !found {
        eprintln!("not run: there is no {program}");
    }
    found
}

pub struct App {
    name: &'static str,
    process: Child,
    commands: ChildStdin,
    replies: Receiver<Value>,
    server: Option<Child>,
    pub data: Folder,
    pub project: Folder,
}

/// What a test starts with.
#[derive(Default)]
pub struct Start<'a> {
    pub name: &'static str,
    /// The project to open. Without files, the first screen shows.
    pub files: &'a [(&'a str, &'a str)],
    /// Settings that are not those of the other tests.
    pub settings: Value,
    /// Files of ZParen's data folder. Its configuration folder is `conf` there.
    /// `PORT` in them becomes the stand-in's port.
    pub data: &'a [(&'a str, &'a str)],
    /// Whether a stand-in for the assistants' servers answers.
    pub server: bool,
    /// The app to run in place of the one that was built.
    pub program: Option<&'a Path>,
    pub env: &'a [(&'a str, &'a str)],
}

impl App {
    /// Opens a project with these files. `settings` changes the settings of a test.
    pub fn open(name: &'static str, files: &[(&str, &str)], settings: Value) -> Self {
        Self::start(Start {
            name,
            files,
            settings,
            ..Start::default()
        })
    }

    /// Starts with no project. `project` is then an empty folder.
    pub fn welcome(name: &'static str, settings: Value) -> Self {
        Self::open(name, &[], settings)
    }

    /// The first app runs alone. Two Lisps that compile the same files into an empty cache at
    /// once delete each other's files, and one of them then does not start.
    pub fn start(start: Start) -> Self {
        static CACHE: OnceLock<()> = OnceLock::new();
        CACHE.get_or_init(|| {
            drop(Self::launch(Start {
                name: "first",
                files: &[("main.lisp", ";; empty\n")],
                ..Start::default()
            }));
        });
        Self::launch(start)
    }

    fn launch(start: Start) -> Self {
        let project = Folder::new("demo");
        for (file, text) in start.files {
            project.write(file, text);
        }
        let data = Folder::new("data");
        let mut all = settings();
        let changes = start.settings.as_object().cloned().unwrap_or_default();
        all.as_object_mut().unwrap().extend(changes);
        data.write("settings.json", &all.to_string());
        data.write("tour.json", r#"{"dismissed":true}"#);
        data.write("conf/plugins/.keep", "");
        let stand_ins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../e2e");
        let path = std::env::var("PATH").unwrap_or_default();
        let log = std::fs::File::create(data.path().join("stderr.txt")).unwrap();
        // Nothing answers at port 9.
        let port = if start.server { free_port() } else { 9 };
        for (file, text) in start.data {
            data.write(file, &text.replace("PORT", &port.to_string()));
        }
        let server = start.server.then(|| {
            let script = stand_ins.join("mock-anthropic.mjs");
            let mut server = Command::new("node");
            server.arg(script).arg(port.to_string());
            server.spawn().expect("node runs")
        });
        let mut command = Command::new(start.program.unwrap_or(Path::new(BUILT)));
        for key in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "OPENAI_API_KEY",
        ] {
            command.env_remove(key);
        }
        if start.server {
            command.env("ANTHROPIC_API_KEY", "test");
        }
        let agents = stand_ins.join("fake-agents");
        command
            .env("ZPAREN_DATA_DIR", data.path())
            .env("ZPAREN_CONFIG_DIR", data.path().join("conf"))
            // Stand-ins for the claude and codex commands and for the servers, so a test never
            // uses the real ones or their logins.
            .env("PATH", format!("{}:{path}", agents.display()))
            .env("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{port}"))
            .env("OPENAI_BASE_URL", format!("http://127.0.0.1:{port}/v1"))
            .env("GPUI_KIT_DRIVER", "stdin")
            .env("GPUI_KIT_DRIVER_SIZE", "1200x800")
            .envs(start.env.iter().copied());
        if !start.files.is_empty() {
            command.arg(project.path());
        }
        let piped = command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut process = piped.stderr(log).spawn().unwrap();
        let commands = process.stdin.take().unwrap();
        let printed = BufReader::new(process.stdout.take().unwrap());
        let (send, replies) = channel();
        std::thread::spawn(move || {
            for line in printed.lines().map_while(Result::ok) {
                if let Ok(reply) = serde_json::from_str::<Value>(&line)
                    && reply.get("ok").is_some()
                    && send.send(reply).is_err()
                {
                    return;
                }
            }
        });
        let mut app = Self {
            name: start.name,
            process,
            commands,
            replies,
            server,
            data,
            project,
        };
        if !start.files.is_empty() {
            app.until("Lisp is ready", |app| {
                app.transcript().contains("is ready.")
            });
            app.until("the project is open", |app| {
                app.transcript().contains("; Opened demo")
            });
        }
        app
    }

    fn send(&mut self, command: &str) -> Result<Value, String> {
        writeln!(self.commands, "{command}").map_err(|e| e.to_string())?;
        let reply = match self.replies.recv_timeout(PATIENCE) {
            Ok(reply) => reply,
            // The app may end before it answers the key or the click that ends it. `ends` checks
            // how it ended, and any other command fails.
            Err(RecvTimeoutError::Disconnected) => return Ok(Value::Null),
            Err(RecvTimeoutError::Timeout) => return Err(format!("no answer to {command}")),
        };
        match reply["ok"].as_bool() {
            Some(true) => Ok(reply),
            _ => Err(format!("{command}: {}", reply["error"])),
        }
    }

    pub fn does(&mut self, command: &str) -> Value {
        self.send(command).unwrap_or_else(|e| panic!("{e}"))
    }

    /// Waits until `check` holds.
    #[track_caller]
    pub fn until(&mut self, what: &str, mut check: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + PATIENCE;
        while !check(self) {
            if Instant::now() > end {
                panic!("not so: {what}\nThe transcript:\n{}", self.transcript());
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }

    /// Waits for the second window, and goes to it. Its title is not a way to find it: on X11 the
    /// driver knows none.
    #[track_caller]
    pub fn other_window(&mut self) {
        self.until("a second window opens", |app| {
            let windows = app.does("windows");
            let mut all = windows["windows"].as_array().unwrap().iter();
            let Some(other) = all.find(|window| window["target"] != true) else {
                return false;
            };
            app.does(&format!("target {}", other["id"]));
            true
        });
    }

    /// The elements that match, such as `role:button label:Load`.
    pub fn find(&mut self, selector: &str) -> Vec<Value> {
        let reply = self.does(&format!("find {selector}"));
        reply["elements"].as_array().cloned().unwrap_or_default()
    }

    pub fn shows(&mut self, selector: &str) -> bool {
        self.find(selector).iter().any(|e| e["visible"] == true)
    }

    /// The labels of the elements that match, in order.
    pub fn labels(&mut self, selector: &str) -> Vec<String> {
        let found = self.find(selector).into_iter();
        found
            .filter_map(|e| Some(e["label"].as_str()?.to_string()))
            .collect()
    }

    /// Waits for an element, and clicks it.
    #[track_caller]
    pub fn click(&mut self, selector: &str) {
        self.until(selector, |app| app.shows(selector));
        self.does(&format!("click {selector}"));
    }

    /// Presses keys, one after the other. The driver sends the keys of one command at once, and
    /// the window then does not settle between them as it does when someone types.
    pub fn key(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.does(&format!("key {key}"));
        }
    }

    /// Clicks an answer of a question with three. GPUI draws these without labels.
    pub fn answer(&mut self, nth: usize) {
        self.does("wait 400");
        self.does(&format!("click 600 {}", 400 + 23 * nth));
    }

    /// As `answer`, for a question with two answers.
    pub fn answer_of_two(&mut self, nth: usize) {
        self.does("wait 400");
        self.does(&format!("click 600 {}", 411 + 23 * nth));
    }

    /// Puts text in at once, as pasting does.
    pub fn write(&mut self, text: &str) {
        self.does(&format!("type {}", serde_json::to_string(text).unwrap()));
    }

    /// The text of a field or an editor.
    pub fn text(&mut self, label: &str) -> String {
        let found = self.find(&format!("label:{label:?}"));
        let value = found.first().and_then(|e| e["value"].as_str());
        value.unwrap_or_default().to_string()
    }

    pub fn transcript(&mut self) -> String {
        self.text(TRANSCRIPT)
    }

    pub fn input(&mut self) -> String {
        self.text(INPUT)
    }

    /// The color of a point of the window, as red, green and blue.
    #[cfg(target_os = "macos")]
    pub fn color(&mut self, x: usize, y: usize) -> [u8; 3] {
        let [png, bmp] = ["png", "bmp"].map(|kind| self.data.path().join(format!("color.{kind}")));
        self.does(&format!("screenshot {}", png.display()));
        let mut sips = Command::new("sips");
        sips.args(["-s", "format", "bmp"]).arg(&png).arg("--out");
        assert!(sips.arg(&bmp).output().unwrap().status.success());
        let bmp = std::fs::read(&bmp).unwrap();
        let number = |at: usize| i32::from_le_bytes(bmp[at..at + 4].try_into().unwrap());
        let (start, width, height) = (number(10) as usize, number(18) as usize, number(22));
        let bytes = usize::from(bmp[28]) / 8;
        let line = (width * bytes).next_multiple_of(4);
        // The rows go up, unless the height is negative.
        let row = if height < 0 {
            y
        } else {
            height as usize - 1 - y
        };
        let at = start + row * line + x * bytes;
        [bmp[at + 2], bmp[at + 1], bmp[at]]
    }

    /// Runs a form in the REPL.
    #[track_caller]
    pub fn eval(&mut self, form: &str) {
        self.click(&format!("label:{INPUT:?}"));
        self.write(form);
        self.key("enter");
        self.until("the REPL took the input", |app| app.input().is_empty());
    }

    /// Waits until the transcript ends with `text`.
    #[track_caller]
    pub fn answers(&mut self, text: &str) {
        // Another REPL than the first ends its answers with a line break.
        self.until(text, |app| app.transcript().trim_end().ends_with(text));
    }

    /// Runs a command of the palette.
    #[track_caller]
    pub fn command(&mut self, name: &str) {
        self.key(with_mod!("shift-p"));
        self.does("wait 150");
        self.write(name);
        self.does("wait 150");
        self.key("enter");
    }

    /// Opens a file of the project with the box that finds files.
    #[track_caller]
    pub fn go_to(&mut self, file: &str) {
        self.key(with_mod!("p"));
        self.does("wait 400");
        self.write(file);
        self.does("wait 200");
        self.key("enter");
        let name = file.rsplit('/').next().unwrap();
        let source = format!("label:{:?}", format!("{name} source"));
        self.until(&source, |app| app.shows(&source));
    }

    /// Puts the editor's cursor before `text`, which must be on a line of its own editor's text.
    #[track_caller]
    pub fn cursor_at(&mut self, file: &str, text: &str) {
        let whole = self.text(&format!("{file} source"));
        let at = whole
            .find(text)
            .unwrap_or_else(|| panic!("{text} in\n{whole}"));
        let before = &whole[..at];
        let row = before.matches('\n').count();
        let column = before.rsplit('\n').next().unwrap().chars().count();
        self.key(if cfg!(target_os = "macos") {
            "cmd-up"
        } else {
            "ctrl-home"
        });
        for key in std::iter::repeat_n("down", row).chain(std::iter::repeat_n("right", column)) {
            self.key(key);
        }
    }

    /// Waits until the app has ended by itself, and not in a crash.
    #[track_caller]
    pub fn ends(&mut self) {
        let end = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.process.try_wait().unwrap() {
                return assert!(status.success(), "the app ended with {status}");
            }
            assert!(Instant::now() < end, "the app still runs");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl App {
    /// Writes what the threads of the app and of each Lisp are doing. A Lisp that hangs says
    /// nothing itself.
    fn sample(&self, folder: &Path) {
        let app = self.process.id().to_string();
        let lisps = Command::new("pgrep").args(["-P", &app]).output();
        let lisps = lisps.map(|found| String::from_utf8_lossy(&found.stdout).into_owned());
        for process in std::iter::once(&*app).chain(lisps.unwrap_or_default().lines()) {
            let file = folder.join(format!("{}-{process}.txt", self.name));
            // One that ended meanwhile has no sample, and the others still do.
            let sampled = Command::new("sample")
                .args([process, "1", "-file"])
                .arg(&file)
                .output();
            if sampled.is_ok_and(|sampled| sampled.status.success()) {
                eprintln!("Its threads: {}", file.display());
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("window");
            std::fs::create_dir_all(&folder).ok();
            let picture = folder.join(format!("{}.png", self.name));
            let taken = self.send(&format!("screenshot {}", picture.display()));
            // On Linux the driver cannot, so ImageMagick takes a picture of the screen.
            let taken = taken.is_ok() || {
                let mut import = Command::new("import");
                import.args(["-window", "root"]).arg(&picture);
                import.status().is_ok_and(|done| done.success())
            };
            if taken {
                eprintln!("The window: {}", picture.display());
            }
            eprintln!("The app said:\n{}", self.data.read("stderr.txt"));
            if cfg!(target_os = "macos") {
                self.sample(&folder);
            }
        }
        // It ends its Lisp when it quits.
        writeln!(self.commands, "quit").ok();
        let end = Instant::now() + Duration::from_secs(8);
        while matches!(self.process.try_wait(), Ok(None)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(30));
        }
        for process in std::iter::once(&mut self.process).chain(&mut self.server) {
            process.kill().ok();
            process.wait().ok();
        }
    }
}
