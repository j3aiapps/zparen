//! New releases of ZParen: finds one, checks its signature, and puts it in the place of the
//! running app. The files are those that scripts/update-archive.sh makes.

use crate::core;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use gpui_kit::{App, AppContext as _, Task};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where releases are announced, and the public half of the key that signs them.
#[derive(Clone)]
struct Source {
    feed: Url,
    key: String,
}

impl Source {
    /// The source that the build was given. A driven window takes one when it starts.
    fn known() -> Option<Self> {
        let of = |built: Option<&str>, name| match cfg!(feature = "driver") {
            true => std::env::var(name).ok(),
            false => built.map(String::from),
        };
        let feed = of(option_env!("ZPAREN_UPDATE_URL"), "ZPAREN_UPDATE_URL")?;
        let key = of(option_env!("ZPAREN_UPDATE_PUBKEY"), "ZPAREN_UPDATE_PUBKEY")?;
        Self::new(&feed, key)
    }

    fn new(feed: &str, key: String) -> Option<Self> {
        let feed = Url::parse(feed).ok()?;
        let safe = feed.scheme() == "https" || cfg!(feature = "driver");
        (safe && !key.is_empty()).then_some(Self { feed, key })
    }

    /// The page for people: .../releases/latest for .../releases/latest/download/latest.json.
    fn page(&self) -> String {
        let feed = self.feed.as_str();
        let page = feed.strip_suffix("/download/latest.json");
        page.unwrap_or(feed).into()
    }
}

/// What a check found.
pub enum News {
    /// This build has no source.
    Off,
    /// This copy came from a .deb or an .rpm. A new one is at the page.
    Package(String),
    Current,
    Found(Release),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    url: Url,
    signature: String,
}

#[derive(Deserialize)]
struct Feed {
    version: String,
    #[serde(default)]
    notes: String,
    platforms: HashMap<String, Download>,
}

#[derive(Deserialize)]
struct Download {
    url: Url,
    signature: String,
}

/// This platform's name in the feed.
fn platform() -> String {
    let arch = std::env::consts::ARCH;
    match cfg!(target_os = "macos") {
        true => format!("darwin-{arch}"),
        false => format!("linux-{arch}-appimage"),
    }
}

/// The release that `feed` announces, when it is newer than `running`.
fn newer(feed: &str, running: &str, platform: &str) -> Result<Option<Release>, String> {
    let mut feed: Feed = serde_json::from_str(feed).map_err(|e| e.to_string())?;
    if version(&feed.version)? <= version(running)? {
        return Ok(None);
    }
    let download = feed.platforms.remove(platform);
    let download = download.ok_or_else(|| {
        let version = &feed.version;
        format!("ZParen {version} has no download for {platform}.")
    })?;
    Ok(Some(Release {
        version: feed.version,
        notes: feed.notes,
        url: download.url,
        signature: download.signature,
    }))
}

fn version(text: &str) -> Result<Version, String> {
    let number = text.strip_prefix('v').unwrap_or(text);
    Version::parse(number).map_err(|e| format!("{text} is not a version: {e}"))
}

/// Whether `data` is what the key's owner signed as this version. The feed itself has no
/// signature, so without the version it could offer an old release as a new one.
fn verify(data: &[u8], release: &Release, key: &str) -> Result<(), String> {
    let text = |encoded: &str| {
        let bytes = BASE64_STANDARD.decode(encoded.trim()).ok()?;
        String::from_utf8(bytes).ok()
    };
    let key = text(key).and_then(|key| PublicKey::decode(&key).ok());
    let key = key.ok_or("This build's update key is not valid.")?;
    let signature = text(&release.signature).and_then(|s| Signature::decode(&s).ok());
    let signature = signature.ok_or("The update has no valid signature.")?;
    key.verify(data, &signature, false)
        .map_err(|_| "The update is not signed with ZParen's key.")?;
    let comment = signature.trusted_comment();
    let signed = comment.split('\t').find_map(|f| f.strip_prefix("version:"));
    if signed.and_then(|v| version(v).ok()) != version(&release.version).ok() {
        let announced = &release.version;
        return Err(format!("The update is not signed as version {announced}."));
    }
    Ok(())
}

/// What an update replaces: the app's bundle on a Mac, and the AppImage on Linux.
fn installed() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let program = std::fs::canonicalize(std::env::current_exe().ok()?).ok()?;
        bundle_of(&program).map(Path::to_path_buf)
    } else {
        std::env::var_os("APPIMAGE").map(PathBuf::from)
    }
}

fn bundle_of(program: &Path) -> Option<&Path> {
    let bundle = program.parent()?.parent()?.parent()?;
    let inside = program.parent()?.ends_with("Contents/MacOS");
    (inside && bundle.extension()? == "app").then_some(bundle)
}

/// Whether this copy of ZParen can replace itself.
pub fn enabled() -> bool {
    Source::known().is_some() && installed().is_some()
}

async fn get(url: Url, patience: Duration) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .user_agent("ZParen")
        .timeout(patience)
        .build();
    let said = |e: reqwest::Error| {
        let mut said = e.to_string();
        let mut cause = std::error::Error::source(&e);
        while let Some(e) = cause {
            said = format!("{said}: {e}");
            cause = e.source();
        }
        said
    };
    let reply = client.map_err(said)?.get(url).send().await;
    let reply = reply.and_then(|r| r.error_for_status()).map_err(said)?;
    Ok(reply.bytes().await.map_err(said)?.into())
}

pub fn check(cx: &App) -> Task<News> {
    let Some(source) = Source::known() else {
        return Task::ready(News::Off);
    };
    if installed().is_none() {
        return Task::ready(match cfg!(target_os = "macos") {
            true => News::Off,
            false => News::Package(source.page()),
        });
    }
    let feed = core::fetch(get(source.feed, Duration::from_secs(30)), cx);
    cx.background_spawn(async move {
        let found = feed.await.and_then(|feed| {
            let feed = String::from_utf8_lossy(&feed);
            newer(&feed, VERSION, &platform())
        });
        match found {
            Ok(Some(release)) => News::Found(release),
            Ok(None) => News::Current,
            Err(e) => News::Failed(e),
        }
    })
}

/// The release's file, its signature checked.
pub fn download(release: Release, cx: &App) -> Task<Result<Vec<u8>, String>> {
    let Some(source) = Source::known() else {
        return Task::ready(Err("This build has no update source.".into()));
    };
    let data = core::fetch(get(release.url.clone(), Duration::from_secs(60 * 60)), cx);
    cx.background_spawn(async move {
        let data = data.await?;
        verify(&data, &release, &source.key)?;
        Ok(data)
    })
}

/// Puts the downloaded file in the place of this app, and returns that place.
pub fn install(data: Vec<u8>, cx: &App) -> Task<Result<PathBuf, String>> {
    cx.background_spawn(async move {
        let app = installed().ok_or("ZParen does not know where it is installed.")?;
        match replace(&app, &data) {
            Ok(()) => Ok(app),
            Err(e) if e.kind() == io::ErrorKind::ReadOnlyFilesystem => Err(
                "ZParen runs from a place that cannot change. Move it to the Applications folder, and open it there."
                    .into(),
            ),
            Err(e) => Err(e.to_string()),
        }
    })
}

/// Writes the AppImage beside the old one, so that one rename replaces it.
#[cfg(not(target_os = "macos"))]
fn replace(app: &Path, data: &[u8]) -> io::Result<()> {
    let folder = app.parent().unwrap_or(Path::new("/"));
    let new = tempfile::NamedTempFile::new_in(folder)?;
    std::fs::write(new.path(), data)?;
    std::fs::set_permissions(new.path(), std::fs::metadata(app)?.permissions())?;
    new.persist(app)?;
    Ok(())
}

#[cfg(target_os = "macos")]
use mac::replace;

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::CString;
    use std::io;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// Unpacks the archive's app and exchanges it with `app`.
    pub fn replace(app: &Path, archive: &[u8]) -> io::Result<()> {
        // Only a rename within one volume is instant and whole.
        let volume = std::fs::symlink_metadata(app)?.dev();
        let beside = app.parent().unwrap_or(Path::new("/")).to_path_buf();
        let near = [std::env::temp_dir(), beside.clone()]
            .into_iter()
            .find(|folder| folder.metadata().is_ok_and(|m| m.dev() == volume));
        let staging = tempfile::Builder::new()
            .prefix("zparen-update")
            .tempdir_in(near.unwrap_or(beside))?;
        let (new, old) = (staging.path().join("new"), staging.path().join("old"));
        let packed = staging.path().join("app.tar.gz");
        std::fs::write(&packed, archive)?;
        std::fs::create_dir(&new)?;
        let mut unpack = Command::new("/usr/bin/tar");
        unpack.args(["--strip-components", "1", "-xpzf"]);
        run(unpack.arg(&packed).arg("-C").arg(&new))?;
        if !new.join("Contents/MacOS").is_dir() {
            return Err(io::Error::other("The update holds no app."));
        }
        let denied = |e: &io::Error| e.kind() == io::ErrorKind::PermissionDenied;
        let moved = match swap(&new, app) {
            Err(e) if !denied(&e) => step_in(&new, app, &old),
            other => other,
        };
        let moved = match moved {
            Err(e) if denied(&e) => as_administrator(&new, app, &old),
            other => other,
        };
        if moved.is_err() && !app.exists() && old.exists() {
            // The only copy left must not go with the staging folder.
            let kept = staging.keep().join("old");
            let kept = kept.display();
            return Err(io::Error::other(format!(
                "The new version did not take its place. The old one is now at {kept}."
            )));
        }
        moved?;
        // Finder and the Dock read the app again.
        if let Ok(folder) = std::fs::File::open(app) {
            folder.set_modified(std::time::SystemTime::now()).ok();
        }
        Ok(())
    }

    fn run(command: &mut Command) -> io::Result<()> {
        let done = command.output()?;
        if done.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&done.stderr).trim().to_string();
        Err(io::Error::other(said))
    }

    /// Exchanges two folders in one step, which APFS can.
    fn swap(new: &Path, app: &Path) -> io::Result<()> {
        let [new, app] = [new, app].map(|path| CString::new(path.as_os_str().as_bytes()));
        let (new, app) = (new?, app?);
        // SAFETY: both strings end with a NUL and live until the call returns.
        match unsafe { libc::renamex_np(new.as_ptr(), app.as_ptr(), libc::RENAME_SWAP) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn step_in(new: &Path, app: &Path, old: &PathBuf) -> io::Result<()> {
        std::fs::rename(app, old)?;
        std::fs::rename(new, app).inspect_err(|_| {
            std::fs::rename(old, app).ok();
        })
    }

    /// The same two moves with an administrator's password, which macOS asks for.
    fn as_administrator(new: &Path, app: &Path, old: &Path) -> io::Result<()> {
        let [new, app, old] = [new, app, old]
            .map(|path| format!("'{}'", path.to_string_lossy().replace('\'', r"'\''")));
        let moves = format!(
            "mv -f {app} {old} && {{ mv -f {new} {app} || {{ mv -f {old} {app}; exit 1; }}; }} && rm -rf {old}"
        );
        let moves = moves.replace('\\', r"\\").replace('"', "\\\"");
        let script = format!("do shell script \"{moves}\" with administrator privileges");
        run(Command::new("/usr/bin/osascript").args(["-e", &script]))
    }

    #[cfg(test)]
    mod tests {
        use super::{replace, step_in};

        #[test]
        fn the_new_app_takes_the_place_of_the_old_one() {
            let folder = tempfile::tempdir().unwrap();
            let app = folder.path().join("It's ZParen.app");
            let program = app.join("Contents/MacOS/zparen");
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(&program, "old").unwrap();
            std::fs::write(app.join("Contents/gone"), "").unwrap();

            assert!(replace(&app, b"no archive").is_err());
            assert_eq!(std::fs::read_to_string(&program).unwrap(), "old");

            let archive = include_bytes!("../tests/update/ZParen.app.tar.gz");
            replace(&app, archive).unwrap();
            let new = std::process::Command::new(&program).output().unwrap();
            assert_eq!(new.stdout, b"ZParen 99\n");
            assert!(!app.join("Contents/gone").exists());
        }

        #[test]
        fn the_old_app_comes_back_when_the_new_one_cannot_move() {
            let folder = tempfile::tempdir().unwrap();
            let [new, app, old] = ["new", "app", "old"].map(|name| folder.path().join(name));
            std::fs::create_dir(&app).unwrap();
            assert!(step_in(&new, &app, &old).is_err());
            assert!(app.exists() && !old.exists());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Release, Source, bundle_of, newer, verify};
    use std::path::Path;

    const KEY: &str = include_str!("../tests/update/test.key.pub");
    const SIGNATURE: &str = include_str!("../tests/update/ZParen.app.tar.gz.sig");
    const ARCHIVE: &[u8] = include_bytes!("../tests/update/ZParen.app.tar.gz");

    fn release(version: &str) -> Release {
        Release {
            version: version.into(),
            notes: String::new(),
            url: "https://example.com/ZParen.app.tar.gz".parse().unwrap(),
            signature: SIGNATURE.into(),
        }
    }

    #[test]
    fn a_feed_announces_only_newer_releases() {
        let feed = r#"{"version": "0.2.0", "notes": "New.", "pub_date": "2026-01-01T00:00:00Z",
            "platforms": {"darwin-aarch64": {"signature": "s", "url": "https://example.com/a"}}}"#;
        let found = |running, platform| newer(feed, running, platform);
        let release = found("0.1.17", "darwin-aarch64").unwrap().unwrap();
        assert_eq!((&*release.version, &*release.notes), ("0.2.0", "New."));
        assert_eq!(found("0.2.0", "darwin-aarch64"), Ok(None));
        // Not in the order of the letters.
        assert_eq!(found("0.10.0", "darwin-aarch64"), Ok(None));
        assert!(found("0.1.17", "linux-x86_64-appimage").is_err());
        assert!(newer("<html>", "0.1.17", "darwin-aarch64").is_err());
    }

    #[test]
    fn only_the_signed_file_and_version_are_taken() {
        assert_eq!(verify(ARCHIVE, &release("99.0.0"), KEY), Ok(()));
        assert!(verify(&ARCHIVE[1..], &release("99.0.0"), KEY).is_err());
        assert!(verify(ARCHIVE, &release("100.0.0"), KEY).is_err());
        assert!(verify(ARCHIVE, &release("99.0.0"), "bm8ga2V5").is_err());
    }

    #[test]
    fn a_source_needs_a_key_and_names_its_page() {
        let feed = "https://example.com/o/r/releases/latest/download/latest.json";
        assert!(Source::new(feed, String::new()).is_none());
        let page = Source::new(feed, "key".into()).unwrap().page();
        assert_eq!(page, "https://example.com/o/r/releases/latest");
    }

    #[test]
    fn only_a_program_in_a_bundle_can_be_replaced() {
        let app = Path::new("/Applications/ZParen.app");
        assert_eq!(bundle_of(&app.join("Contents/MacOS/zparen")), Some(app));
        assert_eq!(bundle_of(Path::new("/src/target/debug/zparen-gpui")), None);
    }
}
