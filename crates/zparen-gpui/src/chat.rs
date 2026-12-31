//! The assistant's panel: the conversation, and the box that asks.

use crate::conversation::{Conversation, Item, Tool, ago, looks_like_lisp};
use crate::core;
use crate::course::Lesson;
use crate::lisp::Dialect;
use crate::preview::{self, Target};
use crate::providers::{self, Family, Method, Providers};
use crate::settings;
use crate::workspace::float_button;
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView,
    TextViewStyle, markdown_ast::Node,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use zparen_core::assistant::{
    AssistantEvent, AssistantStatus, EditorContext, Provider, SessionInfo,
};
use zparen_core::workbench::{Request, Response};

const EMPTY: &str = "Ask about your code. The assistant works in your live image: it can evaluate, \
                     compile, read files, run tests and drive the debugger.";

pub enum ChatEvent {
    Closed,
    Settings,
    /// Go back to the lesson that the assistant was asked about.
    BackToLesson,
    /// The user's question. With true, the file and the form at the cursor go with it.
    Ask(String, bool),
    /// Code of an answer, to put in the file or to run.
    Insert(String),
    Evaluate(String),
}

impl EventEmitter<ChatEvent> for Chat {}

/// Code that the next question is about.
struct About {
    context: EditorContext,
    label: String,
}

/// The list of saved conversations.
enum Earlier {
    Hidden,
    Loading,
    Shown(Vec<SessionInfo>),
}

pub struct Chat {
    talk: Conversation,
    /// Counts the conversations that showed, so that a new one takes no state of an old one.
    talks: usize,
    list: ListState,
    /// The tools and the thoughts that are unfolded, by their places.
    open: HashSet<usize>,
    earlier: Earlier,
    /// The project's last conversation was looked for.
    restored: bool,
    about: Option<About>,
    with_form: bool,
    pub project: Option<PathBuf>,
    pub dialect: Dialect,
    /// The lesson whose exercise the assistant was asked about.
    pub lesson: Option<&'static Lesson>,
    input: Entity<TextareaState>,
    key: Entity<InputState>,
    address: Entity<InputState>,
    providers: Entity<Providers>,
    _events: [Subscription; 4],
}

/// The text fields, and what follows them.
struct Fields {
    input: Entity<TextareaState>,
    key: Entity<InputState>,
    address: Entity<InputState>,
    events: [Subscription; 4],
}

impl Chat {
    fn fields(
        providers: &Entity<Providers>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Fields {
        let input = cx.new(|cx| TextareaState::new(window, cx).rows(3).submit_on_enter(true));
        let key = cx.new(|cx| InputState::new(window, cx).masked(true));
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("localhost:11434"));
        let events = [
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&key, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.save_key(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe(&address, |this, _, event, cx| match event {
                InputEvent::PressEnter { .. } => this.connect(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.observe_in(providers, window, |this, _, window, cx| {
                this.providers_changed(window, cx)
            }),
        ];
        Fields {
            input,
            key,
            address,
            events,
        }
    }

    /// Moves to `window`: fields work in the window that they are made for.
    pub fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new = Self::fields(&self.providers, window, cx);
        let (text, key) = (self.input.read(cx).value(), self.key.read(cx).value());
        let address = self.address.read(cx).value();
        let selected = self.input.read(cx).selected_range();
        new.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.set_selected_range(selected, cx);
        });
        new.key
            .update(cx, |input, cx| input.set_value(key, window, cx));
        new.address
            .update(cx, |input, cx| input.set_value(address, window, cx));
        self.input = new.input;
        self.key = new.key;
        self.address = new.address;
        self._events = new.events;
        self.providers_changed(window, cx);
        cx.notify();
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let providers = providers::current(cx);
        let Fields {
            input,
            key,
            address,
            events: _events,
        } = Self::fields(&providers, window, cx);
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            talk: Conversation::default(),
            talks: 0,
            list,
            open: HashSet::new(),
            earlier: Earlier::Hidden,
            restored: false,
            about: None,
            with_form: true,
            project: None,
            dialect: Dialect::CommonLisp,
            lesson: None,
            input,
            key,
            address,
            providers,
            _events,
        }
    }

    pub fn busy(&self) -> bool {
        self.talk.busy
    }

    /// The panel shows. The first time, the project's last conversation goes on.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.providers
            .update(cx, |providers, cx| providers.refresh(cx));
        if std::mem::replace(&mut self.restored, true) || !self.talk.items.is_empty() {
            return;
        }
        let project = self.project.as_ref().map(|p| p.display().to_string());
        let sessions = core::request(Request::AssistantSessions, cx);
        cx.spawn(async move |this, cx| {
            let Ok(Response::AssistantSessions { sessions }) = sessions.await else {
                return;
            };
            let Some(last) = sessions.into_iter().find(|s| s.project == project) else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.talk.items.is_empty() && !this.talk.busy {
                    this.resume(last.id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks the assistant. The question shows at once.
    pub fn ask(&mut self, text: String, context: Option<EditorContext>, cx: &mut Context<Self>) {
        self.talk.items.push(Item::User(text.clone()));
        self.talk.busy = true;
        self.list
            .splice(self.list.item_count()..self.list.item_count(), 1);
        self.list.scroll_to_end();
        cx.notify();
        let sent = core::request(Request::AssistantSend { text, context }, cx);
        cx.spawn(async move |this, cx| {
            if let Err(message) = sent.await {
                this.update(cx, |this, cx| {
                    this.talk.busy = false;
                    this.take(AssistantEvent::Error { message }, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Keeps code for the next question.
    pub fn ask_about(&mut self, context: EditorContext, label: String, cx: &mut Context<Self>) {
        self.about = Some(About { context, label });
        cx.notify();
    }

    /// Goes to the box where the user asks.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn take(&mut self, event: AssistantEvent, cx: &mut Context<Self>) {
        let before = self.talk.items.len();
        let changed = self.talk.take(event);
        let more = self.talk.items.len() - before;
        if more > 0 {
            self.list.splice(before..before, more);
        }
        if changed.start < before {
            self.list
                .remeasure_items(changed.start..changed.end.min(before));
        }
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() || self.talk.busy || !self.ready(cx) {
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        match self.about.take() {
            Some(about) => self.ask(text, Some(about.context), cx),
            None => cx.emit(ChatEvent::Ask(text, self.with_form)),
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        core::request(Request::AssistantCancel, cx).detach();
    }

    fn start_again(&mut self, cx: &mut Context<Self>) {
        core::request(Request::AssistantReset, cx).detach();
        self.earlier = Earlier::Hidden;
        self.show(Conversation::default(), cx);
    }

    /// Goes on with a saved conversation. The next question adds to it.
    fn resume(&mut self, id: String, cx: &mut Context<Self>) {
        let session = core::request(Request::AssistantOpenSession { id }, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Response::AssistantSession { messages }) = session.await {
                this.update(cx, |this, cx| {
                    this.earlier = Earlier::Hidden;
                    this.show(Conversation::read(&messages), cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn show(&mut self, talk: Conversation, cx: &mut Context<Self>) {
        self.talks += 1;
        self.open.clear();
        self.list.reset(talk.items.len());
        self.list.scroll_to_end();
        self.talk = talk;
        cx.notify();
    }

    fn toggle_earlier(&mut self, cx: &mut Context<Self>) {
        if matches!(self.earlier, Earlier::Hidden) {
            self.earlier = Earlier::Loading;
            self.read_earlier(cx);
        } else {
            self.earlier = Earlier::Hidden;
        }
        cx.notify();
    }

    fn read_earlier(&mut self, cx: &mut Context<Self>) {
        let sessions = core::request(Request::AssistantSessions, cx);
        cx.spawn(async move |this, cx| {
            let sessions = match sessions.await {
                Ok(Response::AssistantSessions { sessions }) => sessions,
                _ => Vec::new(),
            };
            this.update(cx, |this, cx| {
                if !matches!(this.earlier, Earlier::Hidden) {
                    this.earlier = Earlier::Shown(sessions);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        let deleted = core::request(Request::AssistantDeleteSession { id }, cx);
        cx.spawn(async move |this, cx| {
            deleted.await.ok();
            this.update(cx, |this, cx| this.read_earlier(cx)).ok();
        })
        .detach();
    }

    fn status<'a>(&self, cx: &'a App) -> Option<&'a AssistantStatus> {
        self.providers.read(cx).status.as_ref()
    }

    fn ready(&self, cx: &App) -> bool {
        self.status(cx)
            .is_none_or(|all| providers::status(all, all.config.provider).configured)
    }

    /// What the box calls the one who answers.
    fn name(&self, cx: &App) -> String {
        let Some(all) = self.status(cx) else {
            return Family::Claude.name().into();
        };
        match providers::family(all.config.provider) {
            Family::Local if all.config.local_model.is_empty() => "the local model".into(),
            Family::Local => all.config.local_model.clone(),
            family => family.name().into(),
        }
    }

    fn providers_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name(cx);
        let asks = match self.ready(cx) {
            true => format!("Ask {name}…  ⏎ to send"),
            false => format!("Connect {name} above to start"),
        };
        self.input
            .update(cx, |input, cx| input.set_placeholder(asks, window, cx));
        let Some(all) = self.status(cx) else {
            return;
        };
        let (url, key) = (all.config.local_url.clone(), key_start(all.config.provider));
        self.key
            .update(cx, |input, cx| input.set_placeholder(key, window, cx));
        if !url.is_empty() && self.address.read(cx).value().is_empty() {
            self.address
                .update(cx, |input, cx| input.set_value(url, window, cx));
        }
        cx.notify();
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.read(cx).value().trim().to_string();
        let Some(provider) = self.status(cx).map(|all| all.config.provider) else {
            return;
        };
        if key.is_empty() {
            return;
        }
        self.key
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.providers
            .update(cx, |providers, cx| providers.set_key(provider, key, cx));
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let url = self.address.read(cx).value().to_string();
        self.providers
            .update(cx, |providers, cx| providers.connect(&url, cx).detach());
    }

    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, icon: Icon, tooltip: &'static str| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .accessibility_label(tooltip)
                .tooltip(tooltip)
        };
        h_flex()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(match self.lesson {
                None => Icon::new(Icons::Sparkles).small().into_any_element(),
                Some(_) => Button::new("back-to-lesson")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .label("Back to Lesson")
                    .tooltip("Back to the lesson you asked about")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ChatEvent::BackToLesson)))
                    .into_any_element(),
            })
            .child(
                div()
                    .flex_1()
                    .px_1()
                    .text_sm()
                    .truncate()
                    .child("Assistant"),
            )
            .child(
                button(
                    "earlier",
                    Icons::RotateCcwClock.into(),
                    "Earlier conversations",
                )
                .selected(!matches!(self.earlier, Earlier::Hidden))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_earlier(cx))),
            )
            .child(
                button("new-chat", IconName::Plus.into(), "New conversation")
                    .on_click(cx.listener(|this, _, _, cx| this.start_again(cx))),
            )
            .child(
                button(
                    "chat-settings",
                    IconName::Settings.into(),
                    "Assistant settings",
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ChatEvent::Settings))),
            )
            .children(float_button(cx))
            .child(
                button("close-chat", IconName::Close.into(), "Close the assistant")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ChatEvent::Closed))),
            )
    }

    fn render_earlier(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let note = |text: &'static str| {
            div()
                .flex_none()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .border_b_1()
                .border_color(theme.border)
                .child(text)
                .into_any_element()
        };
        let sessions = match &self.earlier {
            Earlier::Hidden => return None,
            Earlier::Loading => return Some(note("Loading…")),
            Earlier::Shown(sessions) if sessions.is_empty() => {
                return Some(note("No earlier conversations yet."));
            }
            Earlier::Shown(sessions) => sessions,
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_secs());
        let rows = sessions.iter().enumerate().map(|(ix, session)| {
            let other = session.project.as_ref().map(Path::new);
            let other = other.filter(|p| Some(*p) != self.project.as_deref());
            let other = other.and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
            let when = ago(session.updated, now);
            let when = other.map_or(when.clone(), |name| format!("{name} · {when}"));
            let (open, delete) = (session.id.clone(), session.id.clone());
            h_flex()
                .id(("session", ix))
                .role(Role::Button)
                .aria_label(session.title.clone())
                .px_2()
                .py_1()
                .gap_2()
                .rounded(theme.radius)
                .hover(|row| row.bg(theme.muted))
                .on_click(cx.listener(move |this, _, _, cx| this.resume(open.clone(), cx)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(session.title.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(when),
                        ),
                )
                .child(
                    Button::new(("delete-session", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label("Delete this conversation")
                        .tooltip("Delete this conversation")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.delete(delete.clone(), cx);
                        })),
                )
        });
        let list = v_flex()
            .id("sessions")
            .flex_none()
            .max_h(px(280.))
            .overflow_y_scroll()
            .p_1()
            .border_b_1()
            .border_color(theme.border)
            .children(rows);
        Some(list.into_any_element())
    }

    /// How to connect the chosen provider, while it cannot answer.
    fn render_setup(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let all = self.status(cx).filter(|_| !self.ready(cx))?;
        let provider = all.config.provider;
        let name = providers::family(provider).name();
        let note = providers::status(all, provider).note.clone();
        let note = note.unwrap_or_default();
        let (title, about, control) = if provider == Provider::Local {
            let empty = self.address.read(cx).value().trim().is_empty();
            let connect = Button::new("connect")
                .label("Connect")
                .small()
                .primary()
                .disabled(empty)
                .on_click(cx.listener(|this, _, _, cx| this.connect(cx)));
            (
                "Connect a local model".to_string(),
                format!(
                    "{note}\n\nZParen talks to the server through its OpenAI-compatible API, with the \
                     same tools in your Lisp as the other assistants. Ollama listens on \
                     `localhost:11434`, LM Studio on `localhost:1234`."
                ),
                h_flex()
                    .gap_2()
                    .child(Input::new(&self.address).small())
                    .child(connect),
            )
        } else if providers::method(provider) == Method::Login {
            let check = Button::new("check-login")
                .label("Check Again")
                .small()
                .primary()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.providers.update(cx, |all, cx| all.refresh(cx));
                }));
            (
                format!("Connect {name} with your login"),
                format!(
                    "{note}\n\n{} It gets the same tools in your Lisp as with an API key.",
                    providers::hint(provider)
                ),
                h_flex().child(check),
            )
        } else {
            let empty = self.key.read(cx).value().trim().is_empty();
            let save = Button::new("save-key")
                .label("Save key")
                .small()
                .primary()
                .disabled(empty)
                .on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx)));
            let about = match provider {
                Provider::Claude => {
                    "Paste an Anthropic API key. ZParen also uses `ANTHROPIC_API_KEY` or an \
                     `ant auth login` profile when present."
                }
                _ => {
                    "Codex with an API key calls the OpenAI API. Paste an OpenAI API key. ZParen also \
                     uses `OPENAI_API_KEY` when present."
                }
            };
            (
                format!("Connect {name} with an API key"),
                format!("{about} The key is stored only on this computer."),
                h_flex()
                    .gap_2()
                    .child(Input::new(&self.key).small())
                    .child(save),
            )
        };
        let theme = cx.theme();
        Some(
            v_flex()
                .flex_none()
                .m_3()
                .p_3()
                .gap_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(TextView::markdown("setup", about).selectable(true))
                .child(control),
        )
    }

    fn id(&self, what: &str, ix: usize) -> ElementId {
        SharedString::from(format!("{what}-{}-{ix}", self.talks)).into()
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !self.open.remove(&ix) {
            self.open.insert(ix);
        }
        self.list.remeasure_items(ix..ix + 1);
        cx.notify();
    }

    fn render_item(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let row = div().w_full().pl_3().pr_4().py_1p5();
        let Some(item) = self.talk.items.get(ix) else {
            return row.into_any_element();
        };
        match item {
            Item::User(text) => row.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .child(plain(self.id("user", ix), text)),
            ),
            Item::Answer { text, thinking } => row.child(
                v_flex()
                    .gap_1()
                    .when(!thinking.is_empty(), |answer| {
                        answer.child(self.render_thinking(ix, thinking, cx))
                    })
                    .when(!text.is_empty(), |answer| {
                        answer.child(self.render_answer(ix, text, cx))
                    }),
            ),
            Item::Tool(tool) => row.child(self.render_tool(ix, tool, cx)),
            Item::Error(message) => row.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.danger)
                    .text_color(theme.danger)
                    .child(plain(self.id("error", ix), message)),
            ),
        }
        .into_any_element()
    }

    /// An answer. It shows no picture and none of its HTML runs, so it loads nothing from the web.
    fn render_answer(&self, ix: usize, text: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (chat, dialect) = (cx.weak_entity(), self.dialect);
        let extensions = MarkdownExtensions::default()
            .raw_html(false)
            .block_parser(|node, _| {
                let Node::Code(code) = node else { return None };
                let lang = code.lang.clone().unwrap_or_default();
                let text = SharedString::from(code.value.clone());
                Some(MarkdownNode::new("code", lang).text(text))
            })
            .block_renderer("code", move |node, _, cx| {
                render_code(node, dialect, chat.clone(), cx)
            })
            .plugin(PictureName);
        TextView::markdown(self.id("answer", ix), text.to_string())
            .markdown_extensions(extensions)
            .image_source(|_| Arc::new(Image::empty()).into())
            .selectable(true)
            .on_link_click(|link, _, _, cx| {
                if preview::target(Path::new("/"), link) == Target::Web {
                    cx.open_url(link);
                }
            })
    }

    fn render_fold(
        &self,
        ix: usize,
        name: SharedString,
        head: AnyElement,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let chevron = match self.open.contains(&ix) {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        h_flex()
            .id(("fold", ix))
            .role(Role::Button)
            .aria_label(name)
            .w_full()
            .min_w_0()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .hover(|head| head.bg(theme.muted))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx)))
            .child(div().flex_1().min_w_0().child(head))
            .child(Icon::new(chevron).xsmall())
    }

    fn render_thinking(
        &self,
        ix: usize,
        thinking: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let quiet = cx.theme().muted_foreground;
        let open = self.open.contains(&ix);
        v_flex()
            .w_full()
            .text_color(quiet)
            .child(self.render_fold(
                ix,
                "Thought process".into(),
                "Thought process".into_any_element(),
                cx,
            ))
            .when(open, |fold| {
                let text = plain(self.id("thinking", ix), thinking);
                fold.child(div().px_2().py_1().child(text))
            })
    }

    fn render_tool(&self, ix: usize, tool: &Tool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let color = match &tool.result {
            None => theme.warning,
            Some((true, _)) => theme.success,
            Some((false, _)) => theme.danger,
        };
        let name = tool.name.replace('_', " ");
        let head = h_flex()
            .gap_2()
            .min_w_0()
            .child(div().flex_none().size_1p5().rounded_full().bg(color))
            .child(div().flex_none().child(name.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(tool.summary()),
            );
        let label = |text: &'static str| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        v_flex()
            .w_full()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(self.render_fold(ix, name.into(), head.into_any_element(), cx))
            .when(self.open.contains(&ix), |fold| {
                let result = tool.result.as_ref();
                let result = result.map(|(_, output)| verbatim(self.id("output", ix), output));
                let shown = result.is_some();
                fold.child(
                    v_flex()
                        .px_2()
                        .pb_2()
                        .gap_1()
                        .child(label("Input"))
                        .child(verbatim(self.id("input", ix), &tool.arguments()))
                        .when(shown, |body| body.child(label("Result")))
                        .children(result),
                )
            })
    }

    fn render_models(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let all = self.status(cx)?.clone();
        let chosen = all.config.provider;
        let model = providers::model(&mut all.config.clone(), chosen).clone();
        let shown = match model.is_empty() {
            true => providers::label(chosen),
            false => providers::model_name(&model),
        };
        let providers = self.providers.downgrade();
        Some(
            Button::new("model")
                .label(shown)
                .xsmall()
                .ghost()
                .dropdown_caret(true)
                .tooltip(providers::label(chosen))
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = menu.scrollable(true).min_w(px(200.)).max_h(px(420.));
                    for provider in providers::PROVIDERS {
                        let models = providers::models(&all, provider);
                        // A local model shows once a server is set.
                        if models.is_empty() {
                            continue;
                        }
                        menu = menu.label(providers::label(provider));
                        for name in models {
                            let checked = provider == chosen && name == model;
                            let providers = providers.clone();
                            let item = PopupMenuItem::new(providers::model_name(&name));
                            let choose = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                providers
                                    .update(cx, |all, cx| all.choose(provider, name.clone(), cx))
                                    .ok();
                            };
                            menu = menu.item(item.checked(checked).on_click(choose));
                        }
                    }
                    menu
                }),
        )
    }

    fn render_box(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let ready = self.ready(cx);
        let empty = self.input.read(cx).value().trim().is_empty();
        let about = self.about.as_ref().map(|about| {
            h_flex()
                .gap_2()
                .px_2()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("About {}", about.label)),
                )
                .child(
                    Button::new("no-about")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label("Ask without this code")
                        .tooltip("Ask without this code")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.about = None;
                            cx.notify();
                        })),
                )
        });
        let go = if self.talk.busy {
            Button::new("stop")
                .label("Stop")
                .danger()
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
        } else {
            Button::new("send")
                .label("Send")
                .primary()
                .disabled(empty || !ready)
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };
        v_flex()
            .flex_none()
            .p_2()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .children(about)
            .child(
                Textarea::new(&self.input)
                    .disabled(!ready)
                    .aria_label("Question for the assistant"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Checkbox::new("with-form")
                            .label("Include form")
                            .xsmall()
                            .checked(self.with_form)
                            .tooltip("Send the current file and the form at the cursor")
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                this.with_form = *on;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .children(self.render_models(cx))
                    .child(go.xsmall()),
            )
    }
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let quiet = theme.muted_foreground;
        let setup = self.render_setup(cx);
        let empty = self.talk.items.is_empty();
        let greets = empty && setup.is_none();
        let items = list(
            self.list.clone(),
            cx.processor(|this, ix, _, cx| this.render_item(ix, cx)),
        );
        v_flex()
            .size_full()
            .min_w_0()
            .bg(theme.background)
            .child(self.render_header(cx))
            .children(self.render_earlier(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .text_size(px(settings::get(cx).panel_font_size))
                    .children(setup)
                    .when(greets, |talk| {
                        talk.child(div().p_3().text_color(quiet).child(EMPTY))
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(items.size_full())
                            .vertical_scrollbar(&self.list),
                    )
                    .when(self.talk.busy, |talk| {
                        talk.child(
                            div()
                                .flex_none()
                                .px_3()
                                .py_1()
                                .text_color(quiet)
                                .child("Working…"),
                        )
                    }),
            )
            .child(self.render_box(cx))
    }
}

/// How a key of this provider starts.
pub fn key_start(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "sk-ant-…",
        _ => "sk-…",
    }
}

/// A picture in an answer is its description. To load one would tell a site what was asked.
struct PictureName;

impl MarkdownPlugin for PictureName {
    fn name(&self) -> &str {
        "picture"
    }

    fn parse(&self, node: &Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let name = match node {
            Node::Image(image) if image.alt.is_empty() => &image.url,
            Node::Image(image) => &image.alt,
            Node::ImageReference(image) => &image.alt,
            _ => return None,
        };
        Some(MarkdownNode::new("picture", ()).text(name.clone()))
    }
}

/// Whether code marked `lang` can go into the project's files and its Lisp.
fn runs(lang: &str, dialect: Dialect) -> bool {
    let names: &[&str] = match dialect {
        Dialect::Racket => &["racket"],
        Dialect::Scheme => &["scheme", "chez"],
        _ => &["lisp", "common-lisp", "commonlisp", "cl"],
    };
    lang.is_empty() || names.iter().any(|name| lang.eq_ignore_ascii_case(name))
}

/// A block of code, with what can be done with it.
fn render_code(
    node: &MarkdownNode,
    dialect: Dialect,
    chat: WeakEntity<Chat>,
    cx: &App,
) -> impl IntoElement + use<> {
    let code = node.as_text().to_string();
    let lang = node.data::<String>().cloned().unwrap_or_default();
    let shown = match lang.is_empty() {
        true => looks_like_lisp(&code).then_some(dialect),
        false => preview::fenced(&lang),
    };
    let at = node.source_range().map_or(0, |range| range.start);
    let act = |id: &'static str, label: &'static str, event: fn(String) -> ChatEvent| {
        let (chat, code) = (chat.clone(), code.clone());
        Button::new((id, at))
            .label(label)
            .ghost()
            .xsmall()
            .on_click(move |_, _, cx| {
                chat.update(cx, |_, cx| cx.emit(event(code.clone()))).ok();
            })
    };
    let can_run = runs(&lang, dialect);
    let name = if lang.is_empty() { "code".into() } else { lang };
    v_flex()
        .w_full()
        .child(
            h_flex()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    Clipboard::new(("copy-code", at))
                        .value(code.clone())
                        .tooltip("Copy"),
                )
                .when(can_run, |bar| {
                    bar.child(act("insert-code", "Insert", ChatEvent::Insert))
                        .child(act("eval-code", "Eval", ChatEvent::Evaluate))
                }),
        )
        .child(preview::code(&code, shown, cx))
}

/// Text as it is, that can be selected.
pub fn plain(id: ElementId, text: &str) -> TextView {
    TextView::html(id, as_html(text)).selectable(true)
}

fn as_html(text: &str) -> String {
    let mut html = String::with_capacity(text.len());
    // Spaces at the start of a line and next to another one would be lost.
    let mut spaces = true;
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '\n' => html.push_str("<br>"),
            ' ' if spaces => html.push_str("&nbsp;"),
            c => html.push(c),
        }
        spaces = matches!(c, ' ' | '\n');
    }
    html
}

/// Text of a tool in the code font, which scrolls when it is long.
fn verbatim(id: ElementId, text: &str) -> TextView {
    let mut code = StyleRefinement::default().max_h(px(240.)).p_2();
    code.overflow.y = Some(Overflow::Scroll);
    TextView::markdown(id, fence(text))
        .selectable(true)
        .style(TextViewStyle::default().code_block(code))
}

/// The text as a block of code in Markdown, whatever it has in it.
fn fence(text: &str) -> String {
    let runs = text.split(|c| c != '`').map(str::len);
    let marks = "`".repeat(runs.max().unwrap_or(0).max(2) + 1);
    format!("{marks}\n{text}\n{marks}")
}

#[cfg(test)]
mod tests {
    use super::{Dialect, as_html, fence, runs};

    #[test]
    fn text_shows_as_it_was_typed() {
        let html = as_html("a <b>\n  (f  &x)\n");
        assert_eq!(html, "a &lt;b&gt;<br>&nbsp;&nbsp;(f &nbsp;&amp;x)<br>");
    }

    #[test]
    fn a_fence_is_longer_than_any_in_the_text() {
        assert_eq!(fence("a"), "```\na\n```");
        assert_eq!(fence("```\nx\n````"), "`````\n```\nx\n````\n`````");
    }

    #[test]
    fn code_in_the_projects_language_can_run() {
        assert!(runs("", Dialect::Racket));
        assert!(runs("Lisp", Dialect::CommonLisp));
        assert!(runs("racket", Dialect::Racket));
        assert!(!runs("racket", Dialect::CommonLisp));
        assert!(!runs("sh", Dialect::CommonLisp));
    }
}
