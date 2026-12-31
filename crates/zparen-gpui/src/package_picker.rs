//! The box that finds a dependency to add: a system in Quicklisp or on this computer, a Racket
//! package, or an Akku package.

use crate::core;
use crate::manifest::List;
use crate::systems::{Edit, Pick};
use gpui_kit::component::button::Button;
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Selectable as _, Sizable as _, StyledExt as _, h_flex,
};
use gpui_kit::*;
use std::time::Duration;
use zparen_core::ops::{Op, Reply};
use zparen_core::workbench::{Request, Response};

/// Fewer letters match too much to look for.
const ENOUGH: usize = 2;

/// The user chose what to add.
pub struct Picked(pub Edit);

impl EventEmitter<Picked> for PackagePicker {}

#[derive(Clone)]
struct Hit {
    name: String,
    version: String,
    /// What shows beside the name.
    note: String,
}

enum Found {
    /// The query is too short.
    Nothing,
    Hits(Vec<Hit>),
    /// The catalog cannot be reached.
    Offline,
}

pub struct PackagePicker {
    pick: Pick,
    list: List,
    command: Entity<CommandState>,
    query: String,
    found: Found,
    /// The query that `found` answers.
    answered: String,
    search: Option<Task<()>>,
}

impl PackagePicker {
    pub fn new(pick: Pick, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            pick,
            list: List::Use,
            command: cx.new(|cx| CommandState::new(window, cx)),
            query: String::new(),
            found: Found::Nothing,
            answered: String::new(),
            search: None,
        }
    }

    fn look_for(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.trim().to_string();
        if self.query.chars().count() < ENOUGH {
            (self.search, self.found) = (None, Found::Nothing);
            return cx.notify();
        }
        let (query, pick) = (self.query.clone(), self.pick.clone());
        self.search = Some(cx.spawn(async move |this, cx| {
            let pause = Duration::from_millis(200);
            cx.background_executor().timer(pause).await;
            let ask = |_: &mut Self, cx: &mut Context<Self>| find(&pick, query.clone(), cx);
            let Ok(asked) = this.update(cx, ask) else {
                return;
            };
            let found = asked.await;
            this.update(cx, |this, cx| {
                (this.found, this.answered) = (found, query);
                cx.notify();
            })
            .ok();
        }));
    }

    /// What the rows offer. A system that nothing lists can be added too, as a vendored one is.
    fn hits(&self) -> Vec<Hit> {
        match (&self.found, &self.pick) {
            (Found::Hits(hits), Pick::System(_)) if hits.is_empty() => {
                let name = self.answered.to_lowercase();
                vec![Hit {
                    note: "No system matches. Add it as written".into(),
                    version: String::new(),
                    name,
                }]
            }
            (Found::Hits(hits), _) => hits.clone(),
            _ => Vec::new(),
        }
    }

    fn choose(&mut self, row: usize, cx: &mut Context<Self>) {
        // The rows of an earlier query still show, but Return is not for them.
        if self.answered != self.query {
            return;
        }
        let Some(hit) = self.hits().into_iter().nth(row) else {
            return;
        };
        cx.emit(Picked(match &self.pick {
            Pick::System(system) => Edit::Add {
                system: system.clone(),
                dep: hit.name,
            },
            Pick::Manifest(_) => Edit::AddPackage {
                name: hit.name,
                version: hit.version,
                list: self.list,
            },
        }));
    }

    /// What shows with no rows.
    fn message(&self) -> String {
        if self.search.is_some() && self.answered != self.query {
            return "Searching…".into();
        }
        match (&self.found, &self.pick) {
            (Found::Nothing, Pick::System(_)) => {
                "Type part of a system's name, such as alexandria or cl-ppcre.".into()
            }
            (Found::Nothing, Pick::Manifest(manifest)) => {
                let example = if manifest.racket { "json" } else { "srfi" };
                format!("Type part of a package's name or description, such as {example}.")
            }
            (Found::Offline, Pick::Manifest(manifest)) => {
                let catalog = match manifest.racket {
                    true => "Racket package catalog",
                    false => "Akku index",
                };
                let name = manifest.name();
                format!("The {catalog} cannot be reached. Edit {name} by hand.")
            }
            (Found::Offline, _) => "Lisp did not answer.".into(),
            (Found::Hits(_), _) => "No package matches.".into(),
        }
    }

    fn render_title(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let row = h_flex()
            .px_3()
            .pt_2()
            .gap_1()
            .text_sm()
            .font_semibold()
            .text_color(cx.theme().foreground);
        match &self.pick {
            Pick::System(system) => row.child(format!("Add a dependency to {}", system.name)),
            Pick::Manifest(manifest) => {
                let title = format!("Add a package to {}", manifest.name());
                row.child(div().flex_1().child(title))
                    .children(List::ALL.map(|list| {
                        let name = list.name(manifest.racket);
                        Button::new(name)
                            .xsmall()
                            .label(name)
                            .selected(self.list == list)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.list = list;
                                this.command
                                    .update(cx, |command, cx| command.focus(window, cx));
                                cx.notify();
                            }))
                    }))
            }
        }
    }
}

fn find(pick: &Pick, query: String, cx: &App) -> Task<Found> {
    let Pick::System(system) = pick else {
        let reply = core::request(Request::FindPackages { query }, cx);
        return cx.background_spawn(async move {
            let Ok(Response::CatalogPackages { items: Some(items) }) = reply.await else {
                return Found::Offline;
            };
            let hits = items.into_iter().map(|package| Hit {
                note: match package.version.as_str() {
                    "" => package.description,
                    version => format!("{version} · {}", package.description),
                },
                name: package.name,
                version: package.version,
            });
            Found::Hits(hits.collect())
        });
    };
    let own = system.name.clone();
    let reply = core::lisp(Op::FindSystems { query }, cx);
    cx.background_spawn(async move {
        let Ok(Reply::Systems { items }) = reply.await else {
            return Found::Offline;
        };
        let others = items.into_iter().filter(|s| s.name != own);
        let hits = others.map(|system| Hit {
            note: match (system.source.as_str(), system.installed) {
                ("local", _) => "on this computer",
                (_, true) => "Quicklisp, installed",
                (_, false) => "Quicklisp",
            }
            .into(),
            name: system.name,
            version: String::new(),
        });
        Found::Hits(hits.collect())
    })
}

impl Focusable for PackagePicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.command.focus_handle(cx)
    }
}

impl Render for PackagePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.hits().into_iter().map(|hit| {
            CommandItem::new()
                .label(hit.name.clone())
                .child(move |_, cx| {
                    let muted = cx.theme().muted_foreground;
                    h_flex()
                        .w_full()
                        .gap_3()
                        .child(
                            div()
                                .flex_none()
                                .max_w(relative(0.6))
                                .truncate()
                                .child(hit.name.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_right()
                                .text_xs()
                                .text_color(muted)
                                .child(hit.note.clone()),
                        )
                })
        });
        let placeholder = match &self.pick {
            Pick::System(_) => "Search Quicklisp and this computer…",
            Pick::Manifest(manifest) if manifest.racket => "Search the Racket package catalog…",
            Pick::Manifest(_) => "Search the Akku index…",
        };
        let message = self.message();
        let (query, confirm) = (cx.weak_entity(), cx.weak_entity());
        let theme = cx.theme();
        let (background, border, radius) = (theme.popover, theme.border, theme.radius_lg);
        div()
            .w(px(620.))
            .max_w(relative(0.9))
            .bg(background)
            .border_1()
            .border_color(border)
            .rounded(radius)
            .shadow_lg()
            .child(self.render_title(cx))
            .child(
                Command::new(&self.command)
                    .bordered(false)
                    .items(rows)
                    .filterable(false)
                    .placeholder(placeholder)
                    .max_h(window.viewport_size().height * 0.5)
                    .empty(move |_, _, _| div().p_3().text_sm().child(message.clone()))
                    .on_query(move |text, _, cx| {
                        query.update(cx, |this, cx| this.look_for(text, cx)).ok();
                    })
                    .on_confirm(move |at: IndexPath, _, cx| {
                        confirm.update(cx, |this, cx| this.choose(at.row, cx)).ok();
                    }),
            )
    }
}
