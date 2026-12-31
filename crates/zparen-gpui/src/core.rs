//! The connection to zparen-core, which runs on its own Tokio threads.

use crate::manual;
use gpui_kit::{App, AppContext as _, Global, Task};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::runtime::Runtime;
use tokio::sync::broadcast;
use url::Url;
use zparen_core::ops::{Op, Reply};
use zparen_core::session::SessionConfig;
use zparen_core::workbench::{AppEvent, Request, Response, Workbench};
use zparen_core::{docs, manuals};

pub struct Core {
    runtime: Runtime,
    workbench: Arc<Workbench>,
}

impl Global for Core {}

/// What the app carries.
#[derive(Debug, PartialEq)]
struct Carried {
    /// The Lisp and Scheme that ZParen runs.
    resources: PathBuf,
    /// The Community Spec.
    spec: PathBuf,
    /// An SBCL for a computer without one.
    sbcl: PathBuf,
}

impl Carried {
    /// What is beside an installed program: in Contents/Resources of a Mac app, and in
    /// ../lib/ZParen on Linux. None when the program is not installed.
    fn with(program: &Path) -> Option<Self> {
        let folder = program.parent()?.parent()?;
        let carried = ["Resources", "lib/ZParen"].map(|place| Self::at(&folder.join(place)));
        let has_lisp = |c: &Self| c.resources.join("lisp/zparen.lisp").is_file();
        carried.into_iter().find(has_lisp)
    }

    fn at(folder: &Path) -> Self {
        Self {
            resources: folder.join("resources"),
            spec: folder.join("clcs"),
            sbcl: folder.join("sbcl"),
        }
    }

    /// The source folder's, where scripts/bundle-clcs.sh and scripts/bundle-sbcl.sh put theirs.
    fn in_sources() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        Self {
            resources: root.join("resources"),
            ..Self::at(&root.join("src-tauri"))
        }
    }
}

/// Starts the core and returns ZParen's data folder.
pub fn init(cx: &mut App) -> PathBuf {
    let runtime = Runtime::new().expect("start Tokio");
    let program = std::env::current_exe().and_then(std::fs::canonicalize);
    let found = program.ok().and_then(|program| Carried::with(&program));
    let carried = found.unwrap_or_else(Carried::in_sources);
    zparen_core::docs::set_bundled(carried.spec);
    let config = SessionConfig::new(carried.resources).with_bundled_sbcl(&carried.sbcl);
    let data_dir = config.data_dir.clone();
    let workbench = {
        let _in_runtime = runtime.enter();
        Workbench::new(config)
    };
    let mcp = zparen_core::mcp::start(workbench.clone());
    runtime.spawn(async move {
        if let Err(e) = mcp.await {
            eprintln!("zparen: the MCP server did not start: {e}");
        }
    });
    cx.set_global(Core { runtime, workbench });
    // The Lisp process ends with the app.
    cx.on_app_quit(|cx| {
        let core = cx.global::<Core>();
        core.runtime.block_on(core.workbench.stop());
        async {}
    })
    .detach();
    data_dir
}

pub fn events(cx: &App) -> broadcast::Receiver<AppEvent> {
    cx.global::<Core>().workbench.subscribe()
}

pub fn request(request: Request, cx: &App) -> Task<Result<Response, String>> {
    let core = cx.global::<Core>();
    let workbench = core.workbench.clone();
    let reply = core
        .runtime
        .spawn(async move { workbench.handle(request).await });
    cx.background_spawn(async move { reply.await.map_err(|e| e.to_string())? })
}

/// Runs work that needs Tokio, such as a download.
pub fn fetch<T: Send + 'static>(
    work: impl Future<Output = Result<T, String>> + Send + 'static,
    cx: &App,
) -> Task<Result<T, String>> {
    let done = cx.global::<Core>().runtime.spawn(work);
    cx.background_spawn(async move { done.await.map_err(|e| e.to_string())? })
}

/// The HTML of a manual's page, or None when its site does not answer.
pub fn manual_page(url: &Url, cx: &App) -> Task<Option<String>> {
    let url = url.clone();
    let runtime = &cx.global::<Core>().runtime;
    let page = runtime.spawn(async move {
        let Some(path) = url.as_str().strip_prefix(manual::SPEC) else {
            return manuals::page(url.as_str()).await;
        };
        let (bytes, kind) = docs::read(path).await?;
        Some(if kind.contains("8859-1") {
            bytes.into_iter().map(char::from).collect()
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        })
    });
    cx.background_spawn(async move { page.await.ok().flatten() })
}

pub fn lisp(op: Op, cx: &App) -> Task<Result<Reply, String>> {
    let reply = request(Request::Lisp { op }, cx);
    cx.background_spawn(async move {
        match reply.await? {
            Response::Lisp { reply } => Ok(reply),
            other => Err(format!("unexpected reply: {other:?}")),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::Carried;

    #[test]
    fn an_installed_program_uses_what_is_beside_it() {
        let folder = std::env::temp_dir().join(format!("zparen-carried-{}", std::process::id()));
        for (program, place) in [
            (
                "ZParen.app/Contents/MacOS/zparen",
                "ZParen.app/Contents/Resources",
            ),
            ("usr/bin/zparen", "usr/lib/ZParen"),
        ] {
            let (program, place) = (folder.join(program), folder.join(place));
            assert_eq!(Carried::with(&program), None);
            std::fs::create_dir_all(place.join("resources/lisp")).unwrap();
            std::fs::write(place.join("resources/lisp/zparen.lisp"), "").unwrap();
            assert_eq!(Carried::with(&program), Some(Carried::at(&place)));
        }
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(
            Carried::in_sources()
                .resources
                .join("lisp/zparen.lisp")
                .is_file()
        );
    }
}
