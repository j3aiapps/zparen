//! The Assistant page of Settings: who answers, how it signs in, and its model.

use crate::chat::key_start;
use crate::core;
use crate::providers::{self, FAMILIES, METHODS, Method, Providers};
use gpui_kit::assets::IconName as Icons;
use gpui_kit::component::button::Button;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use zparen_core::assistant::{AssistantStatus, CredentialSource, Provider};
use zparen_core::workbench::{Request, Response};

/// What the page holds while it shows: the text typed in its boxes.
pub struct AssistantPage {
    providers: Entity<Providers>,
    key: Entity<InputState>,
    address: Entity<InputState>,
    model: Entity<InputState>,
    /// The provider that the boxes are about.
    about: Option<Provider>,
    connecting: Option<Task<()>>,
    /// The command that adds ZParen to Claude Code, once the server runs.
    command: Option<String>,
    _events: [Subscription; 4],
}

impl AssistantPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let providers = providers::current(cx);
        providers.update(cx, |all, cx| all.refresh(cx));
        let key = cx.new(|cx| InputState::new(window, cx).masked(true));
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("localhost:11434"));
        let model = cx.new(|cx| InputState::new(window, cx).placeholder("Model name"));
        let _events = [
            cx.observe_in(&providers, window, |this, _, window, cx| {
                this.providers_changed(window, cx)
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
            cx.subscribe_in(&model, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.use_model(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        let info = core::request(Request::McpInfo, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Response::Mcp { info: Some(info) }) = info.await {
                this.update(cx, |this, cx| {
                    this.command = Some(info.claude_command);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        let mut page = Self {
            providers,
            key,
            address,
            model,
            about: None,
            connecting: None,
            command: None,
            _events,
        };
        page.providers_changed(window, cx);
        page
    }

    fn providers_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(all) = &self.providers.read(cx).status else {
            return;
        };
        let (provider, url) = (all.config.provider, all.config.local_url.clone());
        let saved = providers::status(all, provider);
        let hint = match saved.configured && saved.source.is_some() {
            true => "•••••••• saved",
            false if provider == Provider::Local => "None",
            false => key_start(provider),
        };
        // A key typed for one provider is not another's.
        let other = self.about.replace(provider) != Some(provider);
        self.key.update(cx, |input, cx| {
            input.set_placeholder(hint, window, cx);
            if other {
                input.set_value("", window, cx);
            }
        });
        if other {
            self.model
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.address
                .update(cx, |input, cx| input.set_value(url, window, cx));
        }
        cx.notify();
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.read(cx).value().trim().to_string();
        let Some(provider) = self
            .about
            .filter(|p| !key.is_empty() || self.removes(*p, cx))
        else {
            return;
        };
        self.key
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.providers
            .update(cx, |all, cx| all.set_key(provider, key, cx));
    }

    /// Whether saving no key takes away the one that a local server has.
    fn removes(&self, provider: Provider, cx: &App) -> bool {
        let all = self.providers.read(cx).status.as_ref();
        provider == Provider::Local && all.is_some_and(|all| all.local.source.is_some())
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let url = self.address.read(cx).value().to_string();
        let connected = self.providers.update(cx, |all, cx| all.connect(&url, cx));
        self.connecting = Some(cx.spawn(async move |this, cx| {
            connected.await;
            this.update(cx, |this, cx| {
                this.connecting = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn use_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.model.read(cx).value().trim().to_string();
        let Some(provider) = self.about.filter(|_| !name.is_empty()) else {
            return;
        };
        self.model
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.providers
            .update(cx, |all, cx| all.choose(provider, name, cx));
    }
}

/// A box with a button after it.
fn field(
    input: fn(&AssistantPage) -> &Entity<InputState>,
    label: SharedString,
    can: bool,
    run: fn(&mut AssistantPage, &mut Window, &mut Context<AssistantPage>),
    page: &Entity<AssistantPage>,
) -> SettingField<SharedString> {
    let page = page.clone();
    SettingField::render(move |_, _, cx| {
        let run_page = page.clone();
        h_flex()
            .gap_2()
            .child(Input::new(input(page.read(cx))).small().w_64())
            .child(
                Button::new(label.clone())
                    .label(label.clone())
                    .small()
                    .disabled(!can)
                    .on_click(move |_, window, cx| {
                        run_page.update(cx, |page, cx| run(page, window, cx));
                    }),
            )
    })
}

fn key_item(all: &AssistantStatus, page: &Entity<AssistantPage>, cx: &App) -> SettingItem {
    let provider = all.config.provider;
    let status = providers::status(all, provider);
    let typed = !page.read(cx).key.read(cx).value().trim().is_empty();
    let (vendor, variable) = match provider {
        Provider::Claude => ("Anthropic ", "ANTHROPIC_API_KEY"),
        Provider::OpenAI => ("OpenAI ", "OPENAI_API_KEY"),
        _ => ("", ""),
    };
    let about = match (provider, status.source) {
        (Provider::Local, Some(_)) => {
            "Saved in ZParen's data folder. Save an empty key to remove it.".into()
        }
        (Provider::Local, None) => "Optional. Only for a server that asks for a key, such as vLLM \
                                    started with --api-key."
            .into(),
        (_, Some(CredentialSource::Environment)) => {
            format!("Set by {variable} in the environment.")
        }
        (_, Some(CredentialSource::Ant)) => {
            "Taken from the ant command line tool's login.".to_string()
        }
        _ if status.configured => "Saved in ZParen's data folder.".into(),
        _ => format!("Paste a key from your {vendor}account."),
    };
    let removes = page.read(cx).removes(provider, cx);
    let label = match removes && !typed {
        true => "Remove",
        false => "Save",
    };
    let field = field(
        |page| &page.key,
        label.into(),
        typed || removes,
        AssistantPage::save_key,
        page,
    );
    SettingItem::new(format!("{vendor}API key"), field).description(about)
}

fn sign_in_item(all: &AssistantStatus, page: &Entity<AssistantPage>, cx: &App) -> SettingItem {
    let provider = all.config.provider;
    let family = providers::family(provider);
    if provider == Provider::Local {
        let state = page.read(cx);
        let count = all.local.models.len();
        let about = if state.connecting.is_some() {
            "Connecting…".into()
        } else if let Some(note) = &all.local.note {
            note.clone()
        } else {
            let s = if count == 1 { "" } else { "s" };
            let hint = providers::hint(provider);
            format!("Connected. The server lists {count} model{s}. {hint}")
        };
        let typed = state.address.read(cx).value();
        let same = !typed.trim().is_empty() && typed.trim() == all.config.local_url;
        let field = field(
            |page| &page.address,
            if same { "Check Again" } else { "Connect" }.into(),
            state.connecting.is_none(),
            |page, _, cx| page.connect(cx),
            page,
        );
        return SettingItem::new("Server", field).description(about);
    }
    let state = page.read(cx).providers.clone();
    let chosen = providers::method(provider).name();
    let field = SettingField::dropdown(
        METHODS.map(|m| (m.name().into(), m.name().into())).into(),
        move |_| chosen.into(),
        move |name: SharedString, cx| {
            let method = METHODS.into_iter().find(|m| name == m.name());
            state.update(cx, |all, cx| {
                let provider = family.with(method.unwrap_or(Method::Key));
                all.configure(|config| config.provider = provider, cx)
                    .detach();
            });
        },
    );
    SettingItem::new("Sign in with", field).description(providers::hint(provider))
}

pub fn page(page: &Entity<AssistantPage>, cx: &App) -> SettingPage {
    let pages = SettingPage::new("Assistant").icon(Icon::new(Icons::Sparkles));
    let state = page.read(cx).providers.clone();
    let Some(all) = &state.read(cx).status else {
        return pages.group(SettingGroup::new().item(SettingItem::render(|_, _, _| "Loading…")));
    };
    let provider = all.config.provider;
    let family = providers::family(provider);
    let families = state.clone();
    let assistant = SettingField::dropdown(
        FAMILIES.map(|f| (f.name().into(), f.name().into())).into(),
        move |_| family.name().into(),
        move |name: SharedString, cx| {
            let chosen = FAMILIES.into_iter().find(|f| name == f.name());
            let provider = chosen.unwrap_or(family).with(providers::method(provider));
            families.update(cx, |all, cx| {
                all.configure(|config| config.provider = provider, cx)
                    .detach();
            });
        },
    );
    let names = providers::models(all, provider);
    let names = names
        .iter()
        .map(|m| (m.clone().into(), providers::model_name(m).into()));
    let chosen = SharedString::from(providers::model(&mut all.config.clone(), provider).clone());
    let models = state.clone();
    let model = SettingField::scrollable_dropdown(
        names.collect(),
        move |_| chosen.clone(),
        move |name: SharedString, cx| {
            models.update(cx, |all, cx| all.choose(provider, name.to_string(), cx));
        },
    );
    let typed = !page.read(cx).model.read(cx).value().trim().is_empty();
    let other = field(
        |page| &page.model,
        "Use".into(),
        typed,
        AssistantPage::use_model,
        page,
    );
    let login = providers::method(provider) == Method::Login;
    let access = if login {
        let command = match provider {
            Provider::Codex => "codex",
            _ => "claude",
        };
        let ready = format!("Ready. Uses the login of the {command} command on this computer.");
        let note = providers::status(all, provider).note.clone();
        let state = state.clone();
        let check = SettingField::render(move |_, _, _| {
            let state = state.clone();
            Button::new("check-login")
                .label("Check Again")
                .small()
                .on_click(move |_, _, cx| state.update(cx, |all, cx| all.refresh(cx)))
        });
        SettingItem::new("Login", check as SettingField<SharedString>)
            .description(note.unwrap_or(ready))
    } else {
        key_item(all, page, cx)
    };
    let command = page.read(cx).command.clone();
    let terminal = SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        let about = match &command {
            Some(_) => {
                "Run this once in a terminal. Claude Code can then evaluate, compile and debug in this \
                 Lisp. The command has the server's token in it, so keep it to yourself."
            }
            None => "The MCP server is not running.",
        };
        let quiet = theme.muted_foreground;
        v_flex()
            .gap_2()
            .child(div().text_sm().text_color(quiet).child(about))
            .children(command.clone().map(|command| {
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p_2()
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .truncate()
                            .child(command.clone()),
                    )
                    .child(
                        Clipboard::new("copy-command")
                            .label("Copy Command")
                            .value(command),
                    )
            }))
    });
    let mut items = vec![
        SettingItem::new("Assistant", assistant).description("The chat's model menu switches too."),
        sign_in_item(all, page, cx),
    ];
    // A local server that does not answer lists no models.
    if !providers::models(all, provider).is_empty() {
        items.push(SettingItem::new("Model", model));
    }
    items.push(
        SettingItem::new("Another model", other)
            .description("The name of a model that the list does not have."),
    );
    items.push(access);
    pages
        .group(SettingGroup::new().title("Assistant").items(items))
        .group(
            SettingGroup::new()
                .title("Claude Code in a terminal")
                .item(terminal),
        )
}
