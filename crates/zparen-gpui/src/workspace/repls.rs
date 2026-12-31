//! The REPLs: the main one, and others that each run in a thread of their own. Also the package
//! that the main one is in.

use super::*;
use crate::palette::{Choice, Item, Mode};
use crate::repl::{ReplEvent, Runs};

/// A REPL besides the main one.
struct OwnRepl {
    /// The number that Lisp puts on what it sends to this REPL.
    id: i64,
    name: SharedString,
    repl: Entity<Repl>,
    _events: [Subscription; 2],
}

/// The REPLs besides the main one.
#[derive(Default)]
pub(super) struct Repls {
    own: Vec<OwnRepl>,
    /// The one that shows. None for the main one.
    shown: Option<i64>,
    made: i64,
}

/// Lets the main REPL follow the package of the file that the user edits.
#[derive(Default)]
pub(super) struct Following {
    file: Option<PathBuf>,
    /// The file's package, once the REPL went to it. The REPL can then go to another.
    package: Option<String>,
    going: Option<Task<()>>,
}

impl Workspace {
    /// The REPL that shows.
    pub(super) fn shown_repl(&self) -> &Entity<Repl> {
        let shown = |own: &&OwnRepl| Some(own.id) == self.repls.shown;
        let own = self.repls.own.iter().find(shown);
        own.map_or(&self.repl, |own| &own.repl)
    }

    pub(super) fn all_repls(&self) -> Vec<Entity<Repl>> {
        let own = self.repls.own.iter().map(|own| own.repl.clone());
        std::iter::once(self.repl.clone()).chain(own).collect()
    }

    pub(super) fn show_repl(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        self.repls.shown = id;
        self.show_panel(Panel::Repl, cx);
    }

    pub(super) fn repl_event(
        &mut self,
        event: &ReplEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ReplEvent::Say(message) => {
                self.message = message.clone();
                cx.notify();
            }
            ReplEvent::Definition(name, package) => {
                self.seek(name.clone(), package.clone(), None, window, cx)
            }
            ReplEvent::Documentation(name, package) => {
                self.show_docs(name.clone(), package.clone(), cx)
            }
            ReplEvent::References(name, package) => {
                self.references_to(name.clone(), package.clone(), window, cx)
            }
            ReplEvent::Inspect(op) => self.inspect(op.clone(), cx),
            ReplEvent::Ask {
                what,
                text,
                package,
                now,
            } => self.ask_about_repl(*what, text, package.clone(), *now, window, cx),
        }
    }

    /// Opens a REPL that can run while another one is busy.
    pub(super) fn new_repl(&mut self, _: &NewRepl, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() || !self.ready() || !self.debugs(cx) {
            return;
        }
        self.repls.made += 1;
        let id = self.repls.made;
        let (hint, traces) = (self.call_hint.clone(), self.traces.clone());
        let repl = cx.new(|cx| Repl::new(Runs::Own(None), hint, traces, window, cx));
        let _events = [
            cx.subscribe_in(&repl, window, |this, _, event, window, cx| {
                this.repl_event(event, window, cx)
            }),
            cx.observe(&repl, |_, _, cx| cx.notify()),
        ];
        self.repls.own.push(OwnRepl {
            id,
            name: format!("REPL {}", id + 1).into(),
            repl: repl.clone(),
            _events,
        });
        self.show_repl(Some(id), cx);
        repl.update(cx, |repl, cx| repl.focus(window, cx));
        let started = core::lisp(Op::CreateRepl { remote: id }, cx);
        cx.spawn(async move |this, cx| {
            let started = started.await;
            this.update(cx, |this, cx| {
                match started {
                    Ok(Reply::Repl {
                        channel,
                        thread,
                        package,
                    }) => {
                        if this.repls.own.iter().any(|own| own.id == id) {
                            repl.update(cx, |repl, cx| repl.listens(channel, thread, package, cx));
                        } else {
                            // The user closed it before it started.
                            this.end_thread(thread, cx);
                        }
                    }
                    Ok(_) => this.close_repl(id, cx),
                    Err(message) => {
                        this.close_repl(id, cx);
                        this.fail(message, cx);
                    }
                };
            })
        })
        .detach_and_log_err(cx);
    }

    fn end_thread(&self, thread: i64, cx: &mut Context<Self>) {
        // A thread that ended already is no failure.
        core::lisp(Op::EndThread { thread }, cx).detach();
    }

    fn close_repl(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(ix) = self.repls.own.iter().position(|own| own.id == id) else {
            return;
        };
        let closed = self.repls.own.remove(ix);
        if self.repls.shown == Some(id) {
            self.repls.shown = None;
        }
        if let Some(thread) = closed.repl.read(cx).thread() {
            self.end_thread(thread, cx);
        }
        cx.notify();
    }

    /// The threads of the REPLs ended with their Lisp.
    pub(super) fn forget_repls(&mut self) {
        self.repls.own.clear();
        self.repls.shown = None;
        self.following = Following::default();
    }

    /// Gives a message to the REPL it is for.
    pub(super) fn channel_message(
        &mut self,
        channel: i64,
        message: ChannelMessage,
        cx: &mut Context<Self>,
    ) {
        let shown = self.panel == Panel::Repl && self.repls.shown == Some(channel);
        if let Some(own) = self.repls.own.iter().find(|own| own.id == channel) {
            own.repl
                .update(cx, |repl, cx| repl.channel_message(message, shown, cx));
        }
    }

    /// The shown REPL, under the names of all when there are more.
    pub(super) fn render_repls(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let tab = |id: Option<i64>, name: SharedString, repl: &Entity<Repl>| {
            let (busy, focus) = (repl.read(cx).busy(), repl.clone());
            let key = id.unwrap_or(0) as u64;
            h_flex()
                .child(
                    Button::new(("repl", key))
                        .xsmall()
                        .map(|tab| {
                            if self.repls.shown == id {
                                tab.outline()
                            } else {
                                tab.ghost()
                            }
                        })
                        .label(name.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_repl(id, cx);
                            focus.update(cx, |repl, cx| repl.focus(window, cx));
                        })),
                )
                .children(busy.then(|| div().ml_1().size_1p5().rounded_full().bg(theme.warning)))
                .children(id.map(|id| {
                    Button::new(("close-repl", key))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::Close).size_2p5())
                        .tooltip(format!("Close {name} and end its thread"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_repl(id, cx);
                            let shown = this.shown_repl().clone();
                            shown.update(cx, |repl, cx| repl.focus(window, cx));
                        }))
                }))
        };
        let own = &self.repls.own;
        let tabs = (!own.is_empty()).then(|| {
            h_flex()
                .flex_none()
                .gap_1()
                .px_2()
                .py_0p5()
                .border_b_1()
                .border_color(theme.border)
                .child(tab(None, "Main".into(), &self.repl))
                .children(
                    own.iter()
                        .map(|own| tab(Some(own.id), own.name.clone(), &own.repl)),
                )
        });
        v_flex()
            .size_full()
            .children(tabs)
            .child(div().flex_1().min_h_0().child(self.shown_repl().clone()))
    }

    pub(super) fn search_history(
        &mut self,
        search: &SearchHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_some() {
            self.show_panel(Panel::Repl, cx);
            self.shown_repl()
                .clone()
                .update(cx, |repl, cx| repl.search_history(search, window, cx));
        }
    }

    /// Offers Lisp's packages for the main REPL.
    pub(super) fn choose_package(
        &mut self,
        _: &ChoosePackage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_none() || !self.ready() || !self.debugs(cx) {
            return;
        }
        let palette = self.open_palette(Mode::Packages, Vec::new(), window, cx);
        let palette = palette.downgrade();
        let (now, packages) = (
            self.repl.read(cx).package(),
            core::lisp(Op::ListPackages, cx),
        );
        cx.spawn(async move |this, cx| {
            let items = match packages.await {
                Ok(Reply::Names { items }) => items,
                Ok(_) => return Ok(()),
                Err(message) => return this.update(cx, |this, cx| this.fail(message, cx)),
            };
            let item = |name: String| Item {
                label: name.clone().into(),
                hint: if name == now { "now" } else { "" }.into(),
                choice: Choice::Package(name),
            };
            let items = items.into_iter().map(item).collect();
            palette.update(cx, |palette, cx| palette.set_items(items, cx))
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn set_package(&mut self, name: String, cx: &mut Context<Self>) {
        let done = self.enter_package(name, cx);
        cx.spawn(async move |this, cx| {
            if let Err(message) = done.await {
                this.update(cx, |this, cx| this.fail(message, cx)).ok();
            }
        })
        .detach();
    }

    /// Puts the main REPL in a package. False when Lisp does not have it.
    pub(super) fn enter_package(
        &self,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<bool, String>> {
        if self.repl.read(cx).package().eq_ignore_ascii_case(&name) {
            return Task::ready(Ok(true));
        }
        // Swank stops in the debugger on a package that Lisp does not have.
        let packages = core::lisp(Op::ListPackages, cx);
        let repl = self.repl.downgrade();
        cx.spawn(async move |_, cx| {
            let Reply::Names { items } = packages.await? else {
                return Ok(false);
            };
            if !items.contains(&name) {
                return Ok(false);
            }
            let set = Op::SetPackage { name: name.clone() };
            cx.update(|cx| core::lisp(set, cx)).await?;
            repl.update(cx, |repl, cx| repl.set_package(name, cx)).ok();
            Ok(true)
        })
    }

    /// Puts the main REPL in the package of the active file, once for each time the user goes to
    /// the file. A package that Lisp gets later counts too.
    pub(super) fn follow_package(&mut self, cx: &mut Context<Self>) {
        let on = settings::get(cx).repl_follows_file && self.ready() && self.debugs(cx);
        let tab = self.tabs.get(self.active);
        let file = tab.filter(|_| on).map(|tab| tab.path.clone());
        if file != self.following.file {
            self.following = Following {
                file,
                ..Following::default()
            };
        }
        let Some(tab) = tab.filter(|tab| on && tab.dialect == Some(Dialect::CommonLisp)) else {
            return;
        };
        let text = tab.edits.text();
        let reading = lisp::read(Dialect::CommonLisp, text);
        let Some(name) = lisp::named_package(text, &reading, text.len()) else {
            return;
        };
        if self.following.package.as_ref() == Some(&name) {
            return;
        }
        let entered = self.enter_package(name.clone(), cx);
        self.following.going = Some(cx.spawn(async move |this, cx| {
            if let Ok(true) = entered.await {
                this.update(cx, |this, _| this.following.package = Some(name))
                    .ok();
            }
        }));
    }
}
