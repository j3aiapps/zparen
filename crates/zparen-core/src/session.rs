use crate::sexp::Sexp;
use crate::swank::{Connection, Event, Thread};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use ts_rs::TS;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::Mutex;

/// The Lisp a session runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Runtime {
    #[default]
    Sbcl,
    /// Clozure CL.
    Ccl,
    Ecl,
    Chez,
    Racket,
}

impl Runtime {
    pub fn is_common_lisp(self) -> bool {
        matches!(self, Runtime::Sbcl | Runtime::Ccl | Runtime::Ecl)
    }

    pub fn name(self) -> &'static str {
        match self {
            Runtime::Sbcl => "SBCL",
            Runtime::Ccl => "Clozure CL",
            Runtime::Ecl => "ECL",
            Runtime::Chez => "Chez Scheme",
            Runtime::Racket => "Racket",
        }
    }

    /// A form whose value names the Lisp and its version.
    pub fn version_form(self) -> &'static str {
        match self {
            Runtime::Sbcl => "(lisp-implementation-version)",
            // "Version 1.14 darwinarm64"
            Runtime::Ccl => "(cl:let ((v (cl:lisp-implementation-version))) (cl:format cl:nil \"Clozure CL ~a\" (cl:subseq v 8 (cl:position #\\Space v :start 8))))",
            Runtime::Ecl => "(cl:format cl:nil \"ECL ~a\" (cl:lisp-implementation-version))",
            Runtime::Chez => "(scheme-version)",
            Runtime::Racket => "(string-append \"Racket v\" (version))",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub runtime: Runtime,
    pub sbcl: PathBuf,
    /// The Clozure CL program, for `Runtime::Ccl`.
    pub ccl: PathBuf,
    /// The ECL program, for `Runtime::Ecl`.
    pub ecl: PathBuf,
    /// The Chez Scheme program, for `Runtime::Chez`.
    pub chez: PathBuf,
    /// The Racket program, for `Runtime::Racket`.
    pub racket: PathBuf,
    /// SBCL_HOME for an SBCL that is not installed, such as the one bundled with the app.
    pub sbcl_home: Option<PathBuf>,
    /// An SBCL to fall back on, laid out as bin/sbcl and lib/sbcl.
    pub bundled_sbcl: Option<PathBuf>,
    /// The installed SBCL that the bundled one stands in for, and why.
    pub avoided_sbcl: Option<String>,
    pub resources: PathBuf,
    pub cwd: PathBuf,
    pub cache_dir: PathBuf,
    pub data_dir: PathBuf,
    /// Where the user's own configuration lives: `plugins/` in it.
    pub config_dir: PathBuf,
    /// Off by default: a user ~/.sbclrc can rebind *debugger-hook* or load
    /// systems that break Swank, and the IDE must still start.
    pub load_userinit: bool,
    /// SBCL's heap, `--dynamic-space-size`, in megabytes; None keeps SBCL's default.
    pub dynamic_space_mb: Option<u32>,
    /// Compile development code at debug 3, so stepping and locals work.
    pub debug_code: bool,
    /// The compiler levels a profile sets. `debug_code` holds a debug level of 3.
    pub levels: Levels,
    /// More arguments for the session's Lisp.
    pub args: Vec<String>,
    /// Environment variables for each Lisp that runs the project's code.
    pub env: Vec<(String, String)>,
    /// A saved image to start from instead of ZParen's cached core.
    pub core: Option<PathBuf>,
}

/// The compiler's levels, 0 to 3. A level that is not set stays Lisp's own.
#[derive(Debug, Clone, Default, Deserialize, Serialize, TS, PartialEq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Levels {
    pub debug: Option<u8>,
    pub speed: Option<u8>,
    pub safety: Option<u8>,
}

impl Levels {
    fn set(&self) -> impl Iterator<Item = (&'static str, u8)> {
        [("debug", self.debug), ("speed", self.speed), ("safety", self.safety)].into_iter().filter_map(|(name, n)| Some((name, n?)))
    }

    /// Such as `-speed2-safety0`; empty when no level is set.
    pub fn key(&self) -> String {
        self.set().map(|(name, n)| format!("-{name}{n}")).collect()
    }

    /// The optimization qualities to proclaim. Above speed 1 SBCL notes every
    /// place it could not optimize, dependencies included. Speed 2 leaves most of those
    /// notes to code that asks for speed 3 itself.
    pub fn qualities(&self) -> String {
        let quiet = (self.speed == Some(2)).then(|| "#+sbcl (sb-ext:inhibit-warnings 2)".to_string());
        self.set().map(|(name, n)| format!("(cl:{name} {n})")).chain(quiet).collect::<Vec<_>>().join(" ")
    }
}

impl SessionConfig {
    /// Uses the SBCL in `dir` (laid out as bin/sbcl and lib/sbcl) when none is
    /// installed, or when the installed one is a version that breaks ZParen.
    pub fn with_bundled_sbcl(mut self, dir: &std::path::Path) -> SessionConfig {
        self.bundled_sbcl = Some(dir.to_path_buf());
        self.resolve_sbcl();
        self
    }

    /// Looks for SBCL again, so one installed while ZParen runs is found:
    /// an installed SBCL first, then the bundled one. `$ZPAREN_SBCL` is used
    /// whatever its version.
    pub fn resolve_sbcl(&mut self) {
        self.choose_sbcl(std::env::var_os("ZPAREN_SBCL").is_some());
    }

    /// `forced`: the user named the installed SBCL, so a broken version runs too.
    fn choose_sbcl(&mut self, forced: bool) {
        let installed = if self.sbcl.is_file() && self.sbcl_home.is_none() { self.sbcl.clone() } else { find_sbcl() };
        let bundled = self.bundled_sbcl.as_ref().map(|d| (d.join("bin/sbcl"), d.join("lib/sbcl"))).filter(|(program, _)| program.is_file());
        self.avoided_sbcl = match &bundled {
            Some((program, _)) if installed.is_file() && !forced => avoid(&installed, program),
            _ => None,
        };
        match bundled {
            Some((program, home)) if !installed.is_file() || self.avoided_sbcl.is_some() => {
                self.sbcl = program;
                self.sbcl_home = Some(home);
            }
            _ => {
                self.sbcl = installed;
                self.sbcl_home = None;
            }
        }
    }

    /// The program of the Common Lisp this config runs.
    pub fn program(&self) -> &Path {
        match self.runtime {
            Runtime::Ccl => &self.ccl,
            Runtime::Ecl => &self.ecl,
            _ => &self.sbcl,
        }
    }

    fn environment(&self) -> impl Iterator<Item = (&String, &String)> {
        self.env.iter().map(|(name, value)| (name, value))
    }

    /// A command that runs this config's SBCL on the project's code, with the profile's environment.
    pub fn project_command(&self) -> Command {
        let mut cmd = self.sbcl_command();
        cmd.envs(self.environment());
        cmd
    }

    /// Names how a session compiles. Fasls and startup images made in another way are kept apart by it.
    pub fn compile_key(&self) -> String {
        let base = if self.debug_code { "debug" } else { "plain" };
        format!("{base}{}", self.levels.key())
    }

    /// The arguments of `zparen::compile-as-session`.
    pub fn compile_arguments(&self) -> String {
        format!("{} '({}) {:?}", if self.debug_code { "cl:t" } else { "cl:nil" }, self.levels.qualities(), self.compile_key())
    }

    /// A command that runs this config's SBCL.
    pub fn sbcl_command(&self) -> Command {
        let mut cmd = Command::new(&self.sbcl);
        if let Some(home) = &self.sbcl_home {
            cmd.env("SBCL_HOME", home);
        }
        use_macos_ca_bundle(&mut cmd);
        cmd
    }

    /// Clozure CL or ECL with its options for a run without a terminal or an init
    /// file. Both then take `--load` and `--eval`, in order.
    fn plain_command(&self) -> Command {
        let mut cmd = match self.runtime {
            Runtime::Ecl => {
                let mut cmd = Command::new(&self.ecl);
                cmd.arg("--norc");
                cmd
            }
            _ => {
                let mut cmd = Command::new(&self.ccl);
                cmd.args(["--no-init", "--quiet", "--batch"]);
                cmd
            }
        };
        use_macos_ca_bundle(&mut cmd);
        cmd
    }

    /// A command that evaluates FORMS in a new Lisp of this config's kind and ends,
    /// with an error at the first form that signals one. With `helpers`, the Lisp has
    /// ZParen's helpers, as a session does. ARGS are more arguments for the Lisp.
    pub async fn script(&self, helpers: bool, args: &[String], forms: impl IntoIterator<Item = String>) -> Result<Command, StartError> {
        if self.runtime == Runtime::Sbcl {
            let mut cmd = self.project_command();
            if helpers {
                cmd.arg("--core").arg(ensure_core(self).await?);
            }
            // SBCL takes runtime options until the first other one, so ARGS go between the two kinds.
            cmd.arg("--noinform").args(args).args(["--non-interactive", "--no-userinit"]);
            for form in forms {
                cmd.arg("--eval").arg(form);
            }
            return Ok(cmd);
        }
        let mut cmd = self.plain_command();
        cmd.envs(self.environment()).args(args);
        if helpers || self.runtime == Runtime::Ecl {
            let fasls = ensure_fasls(self).await?;
            // The ASDF that ECL comes with builds no program once it finds a newer one.
            let asdf = fasls.join("asdf.fas");
            if helpers {
                boot(&mut cmd, self, &fasls);
            } else if asdf.is_file() {
                cmd.arg("--load").arg(asdf);
            }
        }
        // At an error these would wait for an answer on the terminal.
        let quit = if self.runtime == Runtime::Ecl { "(ext:quit 1)" } else { "(ccl:quit 1)" };
        for form in forms {
            cmd.arg("--eval").arg(format!(
                "(cl:handler-bind ((cl:serious-condition (cl:lambda (c) (cl:format cl:t \"~&Error: ~a~%\" c) (cl:finish-output) {quit}))) {form})"
            ));
        }
        cmd.arg("--eval").arg(quit.replace('1', "0"));
        Ok(cmd)
    }

    pub fn new(resources: impl Into<PathBuf>) -> SessionConfig {
        SessionConfig {
            runtime: Runtime::Sbcl,
            sbcl: find_sbcl(),
            ccl: find_ccl(),
            ecl: find_ecl(),
            chez: find_chez(),
            racket: find_racket(),
            sbcl_home: None,
            bundled_sbcl: None,
            avoided_sbcl: None,
            resources: resources.into(),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
            cache_dir: default_cache_dir(),
            data_dir: default_data_dir(),
            config_dir: default_config_dir(),
            load_userinit: false,
            dynamic_space_mb: None,
            debug_code: true,
            levels: Levels::default(),
            args: Vec::new(),
            env: Vec::new(),
            core: None,
        }
    }
}

fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ZPAREN_DATA_DIR") {
        return PathBuf::from(dir);
    }
    platform_dir("Library/Application Support/ZParen", "XDG_DATA_HOME", ".local/share")
}

/// On macOS, `mac` in the home folder. Elsewhere `zparen` in `$xdg`, else in
/// `fallback` in the home folder, as the XDG base directories say.
fn platform_dir(mac: &str, xdg: &str, fallback: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    if cfg!(target_os = "macos") {
        return home.join(mac);
    }
    std::env::var_os(xdg).map(PathBuf::from).filter(|d| d.is_absolute()).unwrap_or_else(|| home.join(fallback)).join("zparen")
}

/// `$ZPAREN_CONFIG_DIR`, else `zparen` in `$XDG_CONFIG_HOME` or `~/.config`.
fn default_config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ZPAREN_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config")).join("zparen")
}

/// The plugins folder. Plugins once lived in the data folder, and move here
/// the first time, so a user's plugins and their settings carry over.
fn plugins_dir(cfg: &SessionConfig) -> PathBuf {
    let dir = cfg.config_dir.join("plugins");
    let old = cfg.data_dir.join("plugins");
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::create_dir_all(&cfg.config_dir);
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

fn default_cache_dir() -> PathBuf {
    platform_dir("Library/Caches/ZParen", "XDG_CACHE_HOME", ".cache")
}

/// ZParen was called ZenLisp. Its folders are copied to the new names once, so
/// keys, plugins, conversations and the web view's settings carry over. The
/// old folders stay for the old app. The core cache is rebuilt instead.
pub fn adopt_zenlisp_folders() {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    adopt(&home, &config);
}

fn adopt(home: &Path, config: &Path) {
    for (old, new) in [
        (home.join("Library/Application Support/ZenLisp"), home.join("Library/Application Support/ZParen")),
        (config.join("zenlisp"), config.join("zparen")),
        (home.join("Library/WebKit/dev.zenlisp.ide"), home.join("Library/WebKit/dev.zparen.ide")),
    ] {
        if !old.is_dir() || new.exists() {
            continue;
        }
        // A copy cut short is not mistaken for a finished one on the next start.
        let partial = new.with_extension("partial");
        let _ = std::fs::remove_dir_all(&partial);
        if copy_dir(&old, &partial).and_then(|()| std::fs::rename(&partial, &new)).is_err() {
            let _ = std::fs::remove_dir_all(&partial);
        }
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// SBCL versions that break ZParen, and how.
const BROKEN_SBCL: [(&str, &str); 1] = [("2.7.0", "stepping through code can loop forever")];

/// What is wrong with an SBCL that says it is `version`. A distribution adds its
/// name, as in 2.7.0.debian. A number there is a later development version.
fn broken_sbcl(version: &str) -> Option<&'static str> {
    BROKEN_SBCL.iter().find_map(|(broken, why)| {
        let rest = version.strip_prefix(broken)?;
        let same = rest.is_empty() || rest.strip_prefix('.').is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_digit()));
        same.then_some(*why)
    })
}

fn sbcl_version(program: &Path) -> Option<String> {
    let out = std::process::Command::new(program).arg("--version").output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().strip_prefix("SBCL ")?.to_string())
}

/// Why to run the `bundled` SBCL in place of the `installed` one, if there is a reason to.
fn avoid(installed: &Path, bundled: &Path) -> Option<String> {
    let version = sbcl_version(installed)?;
    let why = broken_sbcl(&version)?;
    let ours = sbcl_version(bundled).filter(|v| broken_sbcl(v).is_none())?;
    Some(format!("In SBCL {version} ({}), {why}, so ZParen uses its own SBCL {ours}.", installed.display()))
}

/// GUI apps on macOS start with a minimal PATH, so look in the usual places.
pub fn find_sbcl() -> PathBuf {
    if let Some(p) = std::env::var_os("ZPAREN_SBCL") {
        return PathBuf::from(p);
    }
    let candidates = ["/opt/homebrew/bin/sbcl", "/usr/local/bin/sbcl", "/opt/local/bin/sbcl"];
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("sbcl"))
        .chain(candidates.iter().map(PathBuf::from))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("sbcl"))
}

/// The Clozure CL program: `$ZPAREN_CCL`, else `ccl` or `ccl64` on the path or in the usual install folders.
pub fn find_ccl() -> PathBuf {
    find_program(Some("ZPAREN_CCL"), &["ccl", "ccl64"])
}

/// The ECL program: `$ZPAREN_ECL`, else `ecl` on the path or in the usual install folders.
pub fn find_ecl() -> PathBuf {
    find_program(Some("ZPAREN_ECL"), &["ecl"])
}

/// The Chez Scheme program: `$ZPAREN_CHEZ`, else `chez` or `scheme` on the path
/// or in the usual install folders.
pub fn find_chez() -> PathBuf {
    let chez = find_program(Some("ZPAREN_CHEZ"), &["chez", "chezscheme"]);
    if chez.is_file() || std::env::var_os("ZPAREN_CHEZ").is_some() {
        return chez;
    }
    // Other Schemes, such as MIT Scheme, install a `scheme` too. Chez's prints only its version number.
    let scheme = find_program(None, &["scheme"]);
    let is_chez = std::process::Command::new(&scheme)
        .arg("--version")
        .output()
        .is_ok_and(|o| [o.stdout, o.stderr].concat().first().is_some_and(u8::is_ascii_digit));
    if is_chez { scheme } else { chez }
}

/// The Racket program: `$ZPAREN_RACKET`, else `racket` on the path or in the usual install folders.
pub fn find_racket() -> PathBuf {
    find_program(Some("ZPAREN_RACKET"), &["racket"])
}

/// The program in `$VAR`, else the first of NAMES on the path or in the usual install folders.
pub fn find_program(var: Option<&str>, names: &[&str]) -> PathBuf {
    if let Some(p) = var.and_then(std::env::var_os) {
        return PathBuf::from(p);
    }
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .chain(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin"].iter().map(PathBuf::from))
        .collect();
    names
        .iter()
        .flat_map(|name| dirs.iter().map(move |d| d.join(name)))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(names[0]))
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("could not start {sbcl}: {source}")]
    Spawn { sbcl: String, source: std::io::Error },
    #[error("building the ZParen SBCL core failed. Output:\n{0}")]
    CoreBuild(String),
    #[error("ZParen's helpers did not compile in {lisp}. Output:\n{output}")]
    HelperBuild { lisp: &'static str, output: String },
    #[error("{lisp} exited before Swank started. Output:\n{output}")]
    EarlyExit { lisp: &'static str, output: String },
    #[error("{lisp} did not start Swank within {after:?}. Output:\n{output}")]
    Timeout { lisp: &'static str, after: Duration, output: String },
    #[error("could not connect to Swank: {0}")]
    Connect(std::io::Error),
    #[error("{lisp} did not answer. Output:\n{output}")]
    NoAnswer { lisp: &'static str, output: String },
    #[error("{lisp} was not found at {path}. Install it with {install}, or set its path in Settings ▸ Lisp.")]
    Missing { lisp: &'static str, path: String, install: &'static str },
}

/// The command that installs a runtime on this system.
fn install_command(runtime: Runtime) -> &'static str {
    match (runtime, cfg!(target_os = "macos")) {
        (Runtime::Ccl, true) => "brew install clozure-cl",
        (Runtime::Ccl, false) => "the archive from ccl.clozure.com",
        (Runtime::Ecl, true) => "brew install ecl",
        (Runtime::Ecl, false) => "sudo apt install ecl",
        (Runtime::Racket, true) => "brew install minimal-racket",
        (Runtime::Racket, false) => "sudo apt install racket",
        (_, true) => "brew install chezscheme",
        (_, false) => "sudo apt install chezscheme",
    }
}

pub struct Session {
    pub conn: Connection,
    pub pid: Option<u32>,
    child: Arc<Mutex<Child>>,
    stdin: std::sync::Mutex<Option<ChildStdin>>,
    /// The last lines SBCL wrote to its own stdout and stderr, for saying why it died.
    tail: Tail,
    /// The tasks that read those lines. Each ends when its pipe closes.
    readers: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

type Tail = Arc<std::sync::Mutex<std::collections::VecDeque<String>>>;

const TAIL_LINES: usize = 40;

const START_TIMEOUT: Duration = Duration::from_secs(120);

/// A Scheme server loads no image, so it answers at once or not at all.
const SERVER_START_TIMEOUT: Duration = Duration::from_secs(15);

impl Session {
    pub async fn start(cfg: &SessionConfig) -> Result<Session, StartError> {
        match cfg.runtime {
            Runtime::Sbcl => Session::start_sbcl(cfg).await,
            Runtime::Ccl | Runtime::Ecl => Session::start_from_fasls(cfg).await,
            Runtime::Chez | Runtime::Racket => Session::start_server(cfg).await,
        }
    }

    /// Chez and Racket run ZParen's server for them, which speaks Swank on its stdin and stdout.
    async fn start_server(cfg: &SessionConfig) -> Result<Session, StartError> {
        let (program, lisp) = match cfg.runtime {
            Runtime::Racket => (&cfg.racket, "Racket"),
            _ => (&cfg.chez, "Chez Scheme"),
        };
        let mut cmd = Command::new(program);
        if cfg.runtime == Runtime::Racket {
            cmd.arg(cfg.resources.join("scheme/racket/zparen.rkt"));
        } else {
            cmd.arg("--script").arg(cfg.resources.join("scheme/chez/zparen.ss"));
            if !cfg.debug_code {
                cmd.arg("--no-debug-code");
            }
        }
        cmd.current_dir(&cfg.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|source| match source.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
                StartError::Missing { lisp, path: program.display().to_string(), install: install_command(cfg.runtime) }
            }
            _ => StartError::Spawn { sbcl: program.display().to_string(), source },
        })?;
        let conn = Connection::over(child.stdout.take().expect("piped stdout"), child.stdin.take().expect("piped stdin"));
        let tail = Tail::default();
        let stderr = BufReader::new(child.stderr.take().expect("piped stderr")).lines();
        let readers = vec![forward_lines(stderr, conn.clone(), tail.clone())];
        let hello = Sexp::parse("(swank:connection-info)").expect("static form");
        let answered = tokio::time::timeout(SERVER_START_TIMEOUT, conn.rex(hello, "COMMON-LISP-USER", Thread::T)).await;
        if !matches!(answered, Ok(Ok(_))) {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(1), futures::future::join_all(readers)).await;
            let output = tail.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
            return Err(StartError::NoAnswer { lisp, output });
        }
        Ok(Session {
            conn,
            pid: child.id(),
            child: Arc::new(Mutex::new(child)),
            stdin: std::sync::Mutex::new(None),
            tail,
            readers: std::sync::Mutex::new(readers),
        })
    }

    async fn start_sbcl(cfg: &SessionConfig) -> Result<Session, StartError> {
        let core = match &cfg.core {
            Some(image) => image.clone(),
            None => ensure_core(cfg).await?,
        };
        let mut cmd = cfg.project_command();
        cmd.arg("--core").arg(&core);
        // A runtime option, so it goes before the toplevel ones.
        if let Some(mb) = cfg.dynamic_space_mb {
            cmd.arg("--dynamic-space-size").arg(format!("{mb}MB"));
        }
        // SBCL takes runtime options until the first other one, so the profile's go between the two kinds.
        cmd.arg("--noinform").args(&cfg.args).arg("--disable-debugger");
        if !cfg.load_userinit {
            cmd.arg("--no-userinit");
        }
        cmd.arg("--eval").arg(start_form(cfg));
        Session::start_swank(cfg, cmd, |source| StartError::Spawn { sbcl: cfg.sbcl.display().to_string(), source }).await
    }

    /// Clozure CL and ECL load ZParen's helpers from fasls, for they have no core or start from it slowly.
    async fn start_from_fasls(cfg: &SessionConfig) -> Result<Session, StartError> {
        let fasls = ensure_fasls(cfg).await?;
        let mut cmd = cfg.plain_command();
        cmd.envs(cfg.environment()).args(&cfg.args);
        boot(&mut cmd, cfg, &fasls);
        cmd.arg("--eval").arg(start_form(cfg));
        Session::start_swank(cfg, cmd, |source| missing(cfg, source)).await
    }

    /// Runs CMD, whose Lisp ends in `zparen:start-server`, and connects to the Swank it announces.
    async fn start_swank(cfg: &SessionConfig, mut cmd: Command, failed: impl Fn(std::io::Error) -> StartError) -> Result<Session, StartError> {
        let lisp = cfg.runtime.name();
        cmd.current_dir(&cfg.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = cmd.spawn().map_err(failed)?;
        let stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        let stderr = BufReader::new(child.stderr.take().expect("piped stderr")).lines();

        let mut transcript = String::new();
        let port = tokio::time::timeout(START_TIMEOUT, async {
            while let Ok(Some(line)) = stdout.next_line().await {
                if let Some(p) = line.strip_prefix("ZPAREN-PORT ") {
                    return p.trim().parse::<u16>().ok();
                }
                transcript.push_str(&line);
                transcript.push('\n');
            }
            None
        })
        .await;
        let port = match port {
            Ok(Some(p)) => p,
            Ok(None) => {
                let mut err = stderr;
                while let Ok(Some(l)) = err.next_line().await {
                    transcript.push_str(&l);
                    transcript.push('\n');
                }
                return Err(StartError::EarlyExit { lisp, output: transcript });
            }
            Err(_) => return Err(StartError::Timeout { lisp, after: START_TIMEOUT, output: transcript }),
        };

        let conn = Connection::connect(port).await.map_err(StartError::Connect)?;
        let tail = Tail::default();
        let readers = std::sync::Mutex::new(vec![forward_lines(stdout, conn.clone(), tail.clone()), forward_lines(stderr, conn.clone(), tail.clone())]);
        let repl = Sexp::parse(r#"(swank-repl:create-repl nil :coding-system "utf-8-unix")"#).expect("static form");
        conn.rex(repl, "COMMON-LISP-USER", Thread::T).await.map_err(|e| StartError::Connect(std::io::Error::other(e)))?;
        Ok(Session { conn, pid: child.id(), child: Arc::new(Mutex::new(child)), stdin: std::sync::Mutex::new(Some(stdin)), tail, readers })
    }

    pub fn close_stdin_for_test(&self) {
        self.stdin.lock().unwrap().take();
    }

    pub async fn stop(&self) {
        let _ = self.child.lock().await.kill().await;
    }

    pub async fn exited(&self) -> bool {
        matches!(self.child.lock().await.try_wait(), Ok(Some(_)))
    }

    /// Why SBCL ended, as a sentence, then its last output on the lines after it.
    /// It waits briefly for the process to be reaped, and then for its last
    /// output to be read.
    pub async fn exit_report(&self) -> String {
        let mut status = None;
        for _ in 0..20 {
            if let Ok(Some(s)) = self.child.lock().await.try_wait() {
                status = Some(s);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let how = match status {
            Some(s) if s.code().is_some() => format!("Exit code {}.", s.code().unwrap_or_default()),
            Some(s) => {
                use std::os::unix::process::ExitStatusExt;
                match s.signal() {
                    Some(9) => "Killed (signal 9), often because the system ran out of memory.".to_string(),
                    Some(11) => "Crashed (signal 11).".to_string(),
                    Some(n) => format!("Ended on signal {n}."),
                    None => "Ended.".to_string(),
                }
            }
            None => "Lisp closed its connection.".to_string(),
        };
        if status.is_some() {
            // The pipes can still hold output after the process ends. A child
            // process that keeps a pipe open must not hold the report, so the wait is short.
            let readers = std::mem::take(&mut *self.readers.lock().unwrap());
            let _ = tokio::time::timeout(Duration::from_secs(1), futures::future::join_all(readers)).await;
        }
        let tail: Vec<String> = self.tail.lock().unwrap().iter().cloned().collect();
        if tail.is_empty() { how } else { format!("{how}\n{}", tail.join("\n")) }
    }
}

/// Text SBCL writes to its own stdout or stderr, such as output from threads
/// that Swank does not redirect, shows up as "inferior" output.
fn forward_lines<R>(mut lines: tokio::io::Lines<BufReader<R>>, conn: Connection, tail: Tail) -> tokio::task::JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        while let Ok(Some(mut line)) = lines.next_line().await {
            {
                let mut t = tail.lock().unwrap();
                if t.len() == TAIL_LINES {
                    t.pop_front();
                }
                t.push_back(line.clone());
            }
            line.push('\n');
            conn.emit(Event::Output { text: line, target: Some("inferior".into()) });
        }
    })
}

/// The form that starts Swank. It names no package when read, as ZParen's is not there yet then.
fn start_form(cfg: &SessionConfig) -> String {
    format!(
        "(cl:funcall (cl:find-symbol \"START-SERVER\" \"ZPAREN\") :compile (cl:list {}) :plugins {})",
        cfg.compile_arguments(),
        Sexp::Str(format!("{}/", plugins_dir(cfg).display()))
    )
}

fn missing(cfg: &SessionConfig, source: std::io::Error) -> StartError {
    let program = cfg.program();
    match source.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
            StartError::Missing { lisp: cfg.runtime.name(), path: program.display().to_string(), install: install_command(cfg.runtime) }
        }
        _ => StartError::Spawn { sbcl: program.display().to_string(), source },
    }
}

/// Has CMD, Clozure CL or ECL, load Swank and ZParen's helpers from FASLS.
fn boot(cmd: &mut Command, cfg: &SessionConfig, fasls: &Path) {
    cmd.env("ZPAREN_SWANK_DIR", dir_string(&cfg.resources.join("swank")))
        .env("ZPAREN_LISP_DIR", dir_string(&cfg.resources.join("lisp")))
        .env("ZPAREN_FASL_DIR", dir_string(fasls))
        .env_remove("ZPAREN_COMPILE")
        .env_remove("ZPAREN_ASDF")
        .arg("--load")
        .arg(cfg.resources.join("lisp/boot.lisp"));
}

/// The folder of fasls that Clozure CL or ECL starts from, made on first use.
/// Like a core, it is named for the Lisp and the files it is made of, and is
/// renamed into place when it is complete, so no session loads half of it.
async fn ensure_fasls(cfg: &SessionConfig) -> Result<PathBuf, StartError> {
    let failed = |source| missing(cfg, source);
    let mut version = Command::new(if cfg.runtime == Runtime::Ecl { &cfg.ecl } else { &cfg.ccl });
    let version = version.arg("--version").stdin(Stdio::null()).output().await.map_err(failed)?;
    let asdf = crate::project::quicklisp_setup().map(|setup| setup.with_file_name("asdf.lisp")).filter(|p| cfg.runtime == Runtime::Ecl && p.is_file());
    let mut key = Fnv::default();
    key.write(&version.stdout);
    if let Some(asdf) = &asdf {
        key.write(&std::fs::read(asdf).map_err(failed)?);
    }
    write_lisp_files(&mut key, cfg).map_err(failed)?;
    let prefix = if cfg.runtime == Runtime::Ecl { "ecl" } else { "ccl" };
    let fasls = cfg.cache_dir.join(format!("{prefix}-{:016x}", key.0));
    if fasls.is_dir() {
        return Ok(fasls);
    }
    std::fs::create_dir_all(&cfg.cache_dir).map_err(failed)?;
    let tmp = tempdir(&cfg.cache_dir).map_err(failed)?;
    let mut cmd = cfg.plain_command();
    boot(&mut cmd, cfg, &tmp);
    cmd.env("ZPAREN_COMPILE", "1").stdin(Stdio::null()).kill_on_drop(true);
    if let Some(asdf) = &asdf {
        cmd.env("ZPAREN_ASDF", asdf);
    }
    let out = cmd.output().await.map_err(failed)?;
    let mut output = String::from_utf8_lossy(&out.stdout).into_owned();
    if !output.contains("ZPAREN-BUILT") {
        let _ = std::fs::remove_dir_all(&tmp);
        output.push_str(&String::from_utf8_lossy(&out.stderr));
        let last: Vec<&str> = output.lines().rev().take(TAIL_LINES).collect();
        return Err(StartError::HelperBuild { lisp: cfg.runtime.name(), output: last.into_iter().rev().collect::<Vec<_>>().join("\n") });
    }
    // Another session can have made it meanwhile.
    if std::fs::rename(&tmp, &fasls).is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    // One for each version in use, as for the cores.
    prune(&cfg.cache_dir, 2, &format!("{prefix}-"), "");
    if fasls.is_dir() { Ok(fasls) } else { Err(failed(std::io::Error::other(format!("could not write {}", fasls.display())))) }
}

/// Adds every Lisp file ZParen brings to KEY.
fn write_lisp_files(key: &mut Fnv, cfg: &SessionConfig) -> std::io::Result<()> {
    for dir in ["lisp", "swank", "swank/swank", "swank/contrib"] {
        let mut files: Vec<_> = std::fs::read_dir(cfg.resources.join(dir))?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_file()).collect();
        files.sort();
        for f in files {
            key.write(f.file_name().unwrap().as_encoded_bytes());
            key.write(&std::fs::read(&f)?);
        }
    }
    Ok(())
}

/// Returns a cached core with Swank preloaded, building it on first use.
/// The cache key covers the SBCL build and every bundled Lisp file, so an
/// upgrade of either rebuilds. Builds write to a temp file and rename it, so
/// concurrent starts never load a half-written core.
pub async fn ensure_core(cfg: &SessionConfig) -> Result<PathBuf, StartError> {
    let spawn_err = |source| StartError::Spawn { sbcl: cfg.sbcl.display().to_string(), source };
    let core = core_path(cfg).await?;
    if core.is_file() {
        return Ok(core);
    }
    std::fs::create_dir_all(&cfg.cache_dir).map_err(spawn_err)?;
    let tmp = tempdir(&cfg.cache_dir).map_err(spawn_err)?;
    let out = cfg.sbcl_command()
        .args(["--noinform", "--non-interactive", "--no-userinit", "--load"])
        .arg(cfg.resources.join("lisp/build-core.lisp"))
        .env("ZPAREN_SWANK_DIR", dir_string(&cfg.resources.join("swank")))
        .env("ZPAREN_LISP_DIR", dir_string(&cfg.resources.join("lisp")))
        .env("ZPAREN_FASL_DIR", dir_string(&tmp.join("fasl")))
        .env("ZPAREN_CORE_OUT", tmp.join("zparen.core"))
        .output()
        .await
        .map_err(spawn_err)?;
    let built = tmp.join("zparen.core");
    let result = if built.is_file() {
        let done = std::fs::rename(&built, &core).map_err(spawn_err).map(|_| core);
        prune_cores(&cfg.cache_dir, 2);
        done
    } else {
        let mut log = String::from_utf8_lossy(&out.stdout).into_owned();
        log.push_str(&String::from_utf8_lossy(&out.stderr));
        Err(StartError::CoreBuild(log))
    };
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// Where the core for this SBCL and these bundled Lisp files is cached, built or not.
pub async fn core_path(cfg: &SessionConfig) -> Result<PathBuf, StartError> {
    let spawn_err = |source| StartError::Spawn { sbcl: cfg.sbcl.display().to_string(), source };
    let sbcl = cfg.sbcl_command()
        .args(["--noinform", "--no-sysinit", "--no-userinit", "--non-interactive", "--eval"])
        .arg("(format t \"~a~%~a\" (lisp-implementation-version) (sb-ext:native-namestring sb-ext:*core-pathname*))")
        .output()
        .await
        .map_err(spawn_err)?;
    let said = String::from_utf8_lossy(&sbcl.stdout);
    let (version, own_core) = said.split_once('\n').unwrap_or((&said, ""));
    let mut key = Fnv::default();
    key.write(version.as_bytes());
    key.write(&core_header(Path::new(own_core)));
    write_lisp_files(&mut key, cfg).map_err(spawn_err)?;
    Ok(cfg.cache_dir.join(format!("zparen-{:016x}.core", key.0)))
}

/// The start of an SBCL core, which holds the ID of the build that made it. SBCL
/// refuses a core from another build, even one of the same version.
fn core_header(core: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut head = Vec::new();
    if let Ok(f) = std::fs::File::open(core) {
        let _ = f.take(512).read_to_end(&mut head);
    }
    head
}

/// Deletes all but the `keep` newest cores. Each is about 40 MB, and every
/// change to SBCL or the bundled Lisp makes a new one. A running SBCL has
/// already read its core, so deleting it is safe.
fn prune_cores(dir: &std::path::Path, keep: usize) {
    prune(dir, keep, "zparen-", ".core")
}

/// Deletes all but the KEEP newest files or folders in DIR with names that start and end so.
fn prune(dir: &std::path::Path, keep: usize, start: &str, end: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut cores: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(start) && n.ends_with(end)))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    cores.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in cores.into_iter().skip(keep) {
        let _ = if old.is_dir() { std::fs::remove_dir_all(old) } else { std::fs::remove_file(old) };
    }
}

fn tempdir(parent: &std::path::Path) -> std::io::Result<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = parent.join(format!("build-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// FNV-1a, so cache keys stay stable across Rust releases.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf29ce484222325)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}

fn dir_string(p: &std::path::Path) -> String {
    let mut s = p.display().to_string();
    if !s.ends_with('/') {
        s.push('/');
    }
    s
}

/// CA bundles in the order ocicl should use them. Homebrew's comes first because
/// macOS's holds a root that ocicl cannot parse and warns about on every run.
pub const CA_BUNDLES: [&str; 3] = [
    "/opt/homebrew/etc/ca-certificates/cert.pem",
    "/usr/local/etc/ca-certificates/cert.pem",
    "/etc/ssl/cert.pem",
];

/// ocicl looks for a Linux CA bundle unless told where macOS keeps one. Lisp
/// passes this on to the ocicl it runs to fetch a missing system.
pub fn use_macos_ca_bundle(cmd: &mut Command) {
    if !cfg!(target_os = "macos") || std::env::var_os("SSL_CERT_FILE").is_some() {
        return;
    }
    if let Some(bundle) = CA_BUNDLES.iter().find(|b| Path::new(b).is_file()) {
        cmd.env("SSL_CERT_FILE", bundle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_bundled_sbcl_stands_in_for_a_broken_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("zparen-broken-{}", std::process::id()));
        let sbcl = |name: &str, version: &str| {
            let program = dir.join(name).join("bin/sbcl");
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(&program, format!("#!/bin/sh\necho 'SBCL {version}'\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            program
        };
        let (good, bad) = (sbcl("good", "2.6.11"), sbcl("bad", "2.7.0.debian"));
        let choose = |installed: &Path, bundle: &str, forced: bool| {
            let bundled_sbcl = Some(dir.join(bundle));
            let mut cfg = SessionConfig { sbcl: installed.to_path_buf(), bundled_sbcl, ..SessionConfig::new(&dir) };
            cfg.choose_sbcl(forced);
            (cfg.sbcl, cfg.sbcl_home, cfg.avoided_sbcl)
        };
        let resolved = |installed: &Path, bundle: &str| choose(installed, bundle, false);
        let (program, home, why) = resolved(&bad, "good");
        assert_eq!((program, home), (good.clone(), Some(dir.join("good/lib/sbcl"))));
        let why = why.expect("a reason");
        assert!(why.contains("SBCL 2.7.0.debian") && why.contains("its own SBCL 2.6.11"), "{why}");
        assert_eq!(resolved(&good, "bad"), (good.clone(), None, None), "a working SBCL that is installed comes first");
        assert_eq!(resolved(&bad, "bad"), (bad.clone(), None, None), "another broken one is no better");
        assert_eq!(resolved(&bad, "none"), (bad.clone(), None, None), "with nothing bundled, the installed one runs");
        assert_eq!(choose(&bad, "good", true), (bad.clone(), None, None), "$ZPAREN_SBCL is used whatever its version");
        assert!(broken_sbcl("2.7.0.12-abc").is_none() && broken_sbcl("2.7.01").is_none() && broken_sbcl("2.7.1").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn two_builds_of_one_sbcl_version_do_not_share_a_core() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("zparen-builds-{}", std::process::id()));
        let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources");
        let mut cores = Vec::new();
        for build in ["one", "two"] {
            let home = dir.join(build);
            std::fs::create_dir_all(&home).unwrap();
            std::fs::write(home.join("sbcl.core"), format!("LCBS build {build}")).unwrap();
            let program = home.join("sbcl");
            std::fs::write(&program, format!("#!/bin/sh\nprintf '2.6.11\\n%s' '{}'\n", home.join("sbcl.core").display())).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let cfg = SessionConfig { sbcl: program, ..SessionConfig::new(&resources) };
            let core = core_path(&cfg).await.unwrap();
            assert_eq!(core, core_path(&cfg).await.unwrap(), "the same build finds its core again");
            cores.push(core);
        }
        assert_ne!(cores[0], cores[1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zenlisp_folders_are_copied_once_and_kept() {
        let home = std::env::temp_dir().join(format!("zparen-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let config = home.join(".config");
        let old = home.join("Library/Application Support/ZenLisp");
        std::fs::create_dir_all(old.join("themes")).unwrap();
        std::fs::write(old.join("mcp-token"), "t").unwrap();
        std::fs::write(old.join("themes/paper.json"), "{}").unwrap();
        std::fs::create_dir_all(config.join("zenlisp/plugins")).unwrap();
        std::fs::write(config.join("zenlisp/plugins/p.lisp"), "(p)").unwrap();
        adopt(&home, &config);
        let new = home.join("Library/Application Support/ZParen");
        assert_eq!(std::fs::read_to_string(new.join("mcp-token")).unwrap(), "t");
        assert!(new.join("themes/paper.json").is_file());
        assert_eq!(std::fs::read_to_string(config.join("zparen/plugins/p.lisp")).unwrap(), "(p)");
        assert!(old.join("mcp-token").is_file(), "the old folder stays");
        assert!(!home.join("Library/WebKit/dev.zparen.ide").exists(), "nothing to copy, nothing made");
        std::fs::write(new.join("mcp-token"), "mine").unwrap();
        adopt(&home, &config);
        assert_eq!(std::fs::read_to_string(new.join("mcp-token")).unwrap(), "mine", "a second start copies nothing");
        let _ = std::fs::remove_dir_all(&home);
    }
}
