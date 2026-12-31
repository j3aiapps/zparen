//! The questions about a new release, and the restart into it.

use super::{CheckForUpdates, Workspace};
use crate::repl::EntryKind;
use crate::updates::{self, News, Release, VERSION};
use gpui_kit::*;
use std::time::Duration;

impl Workspace {
    /// Looks for a release soon after the start, and speaks only when there is one.
    pub(super) fn check_at_start(window: &Window, cx: &mut Context<Self>) {
        if !updates::enabled() {
            return;
        }
        cx.spawn_in(window, async |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(10))
                .await;
            this.update_in(cx, |this, window, cx| {
                this.look_for_update(false, window, cx)
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn check_for_updates(
        &mut self,
        _: &CheckForUpdates,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.look_for_update(true, window, cx);
    }

    fn look_for_update(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.updating {
            return;
        }
        self.updating = true;
        let news = updates::check(cx);
        cx.spawn_in(window, async move |this, cx| {
            let news = news.await;
            this.update_in(cx, |this, window, cx| {
                this.updating = false;
                match news {
                    News::Found(release) => this.offer_update(release, window, cx),
                    news if asked => tell(news, window, cx),
                    _ => {}
                }
            })
        })
        .detach_and_log_err(cx);
    }

    fn offer_update(&mut self, release: Release, window: &mut Window, cx: &mut Context<Self>) {
        self.updating = true;
        let title = format!("ZParen {} is available", release.version);
        let detail = match release.notes.as_str() {
            "" => "Install it now? ZParen restarts into the new version.",
            notes => notes,
        };
        let buttons = &["Install and Restart", "Later"];
        let answer = window.prompt(PromptLevel::Info, &title, Some(detail), buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            let install = answer.await == Ok(0);
            this.update_in(cx, |this, window, cx| match install {
                true => this.download_update(release, window, cx),
                false => this.updating = false,
            })
        })
        .detach_and_log_err(cx);
    }

    fn download_update(&mut self, release: Release, window: &mut Window, cx: &mut Context<Self>) {
        self.repl.update(cx, |repl, cx| {
            let doing = format!("Downloading ZParen {}…", release.version);
            repl.say(EntryKind::Notice, doing, cx)
        });
        let data = updates::download(release, cx);
        cx.spawn_in(window, async move |this, cx| {
            let data = data.await;
            this.update_in(cx, |this, window, cx| {
                this.updating = false;
                match data {
                    Ok(data) => this.install_update(data, window, cx),
                    Err(e) => not_installed(&e, window, cx),
                }
            })
        })
        .detach_and_log_err(cx);
    }

    /// Nothing changes until the files are saved or given up.
    fn install_update(&mut self, data: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_edits(
            "Save changes before restarting?",
            window,
            cx,
            move |_, window, cx| {
                let placed = updates::install(data, cx);
                cx.spawn_in(window, async move |_, cx| {
                    let placed = placed.await;
                    cx.update(|window, cx| match placed {
                        // The driver cannot follow the app into a new process.
                        Ok(_) if cfg!(feature = "driver") => cx.quit(),
                        Ok(app) => {
                            cx.set_restart_path(app);
                            cx.restart();
                        }
                        Err(e) => not_installed(&e, window, cx),
                    })
                })
                .detach_and_log_err(cx);
            },
        );
    }
}

fn show(level: PromptLevel, title: &str, detail: &str, window: &mut Window, cx: &mut App) {
    drop(window.prompt(level, title, Some(detail), &["OK"], cx));
}

fn not_installed(why: &str, window: &mut Window, cx: &mut App) {
    let title = "The update did not install";
    show(PromptLevel::Warning, title, why, window, cx);
}

fn tell(news: News, window: &mut Window, cx: &mut App) {
    let (title, detail) = match news {
        News::Found(_) => return,
        News::Current => (
            "ZParen is up to date",
            format!("{VERSION} is the latest release."),
        ),
        News::Package(page) => (
            "Update with a new package",
            format!(
                "This copy of ZParen {VERSION} was installed from a .deb or .rpm, which does not \
                 update itself. Install the latest package from {page}."
            ),
        ),
        News::Off => (
            "Updates are off in this build",
            "It was built without an update source, so it cannot look for new releases.".into(),
        ),
        News::Failed(why) => ("Could not check for updates", why),
    };
    show(PromptLevel::Info, title, &detail, window, cx);
}
