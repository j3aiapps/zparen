//! Who answers in the assistant. The chat and the Settings window show and change one state.
//!
//! A choice is two things: the assistant, Claude or Codex, and how it signs in. An API key calls
//! the vendor's API, paid per token. A login runs the user's own `claude` or `codex` command, on
//! their plan. A local model is a server the user names, with no sign-in choice.

use crate::core;
use gpui_kit::*;
use zparen_core::assistant::{AssistantConfig, AssistantStatus, Provider, ProviderStatus};
use zparen_core::workbench::{Request, Response};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    Claude,
    Codex,
    Local,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Method {
    Key,
    Login,
}

pub const FAMILIES: [Family; 3] = [Family::Claude, Family::Codex, Family::Local];
pub const METHODS: [Method; 2] = [Method::Key, Method::Login];
/// In the order that the model menu shows them.
pub const PROVIDERS: [Provider; 5] = [
    Provider::Claude,
    Provider::ClaudeCode,
    Provider::OpenAI,
    Provider::Codex,
    Provider::Local,
];

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Family::Claude => "Claude",
            Family::Codex => "Codex",
            Family::Local => "Local model",
        }
    }

    pub fn with(self, method: Method) -> Provider {
        match (self, method) {
            (Family::Claude, Method::Key) => Provider::Claude,
            (Family::Claude, Method::Login) => Provider::ClaudeCode,
            (Family::Codex, Method::Key) => Provider::OpenAI,
            (Family::Codex, Method::Login) => Provider::Codex,
            (Family::Local, _) => Provider::Local,
        }
    }
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Key => "API key",
            Method::Login => "Login",
        }
    }
}

pub fn family(provider: Provider) -> Family {
    match provider {
        Provider::Claude | Provider::ClaudeCode => Family::Claude,
        Provider::OpenAI | Provider::Codex => Family::Codex,
        Provider::Local => Family::Local,
    }
}

pub fn method(provider: Provider) -> Method {
    match provider {
        Provider::ClaudeCode | Provider::Codex => Method::Login,
        _ => Method::Key,
    }
}

/// What the model menu calls a provider.
pub fn label(provider: Provider) -> String {
    match family(provider) {
        Family::Local => Family::Local.name().into(),
        family => format!("{} · {}", family.name(), method(provider).name()),
    }
}

/// What a choice uses, and who pays.
pub fn hint(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => {
            "Calls the Anthropic API with your key. Billed per token on your API account."
        }
        Provider::ClaudeCode => {
            "Runs your claude command (Claude Code) with its login. Uses your Claude plan."
        }
        Provider::OpenAI => {
            "Calls the OpenAI API with your key. Billed per token on your API account."
        }
        Provider::Codex => "Runs your codex command with its login. Uses your ChatGPT plan.",
        Provider::Local => {
            "Calls the server at the address you set, such as Ollama or LM Studio, through its \
             OpenAI-compatible API."
        }
    }
}

pub fn status(all: &AssistantStatus, provider: Provider) -> &ProviderStatus {
    match provider {
        Provider::Claude => &all.claude,
        Provider::OpenAI => &all.openai,
        Provider::ClaudeCode => &all.claude_code,
        Provider::Codex => &all.codex,
        Provider::Local => &all.local,
    }
}

/// The setting with a provider's model.
pub fn model(config: &mut AssistantConfig, provider: Provider) -> &mut String {
    match provider {
        Provider::Claude => &mut config.claude_model,
        Provider::OpenAI => &mut config.openai_model,
        Provider::ClaudeCode => &mut config.claude_code_model,
        Provider::Codex => &mut config.codex_model,
        Provider::Local => &mut config.local_model,
    }
}

/// The models to choose from. One that was typed in is first.
pub fn models(all: &AssistantStatus, provider: Provider) -> Vec<String> {
    let chosen = model(&mut all.config.clone(), provider).clone();
    let mut models = status(all, provider).models.clone();
    if !chosen.is_empty() && !models.contains(&chosen) {
        models.insert(0, chosen);
    }
    models
}

/// A model as people say it: `claude-opus-5-5` is Claude Opus 5.5.
pub fn model_name(id: &str) -> String {
    if id == "default" {
        return "Default model".into();
    }
    if let Some(version) = id.strip_prefix("gpt-") {
        return format!("GPT-{version}");
    }
    claude_name(id).unwrap_or_else(|| id.into())
}

fn claude_name(id: &str) -> Option<String> {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut parts: Vec<&str> = id.strip_prefix("claude-")?.split('-').collect();
    if parts.len() > 2
        && parts
            .last()
            .is_some_and(|date| date.len() == 8 && number(date))
    {
        parts.pop();
    }
    let (line, version) = parts.split_first()?;
    let known = match version {
        [major] => number(major),
        [major, minor] => number(major) && number(minor) && minor.len() == 1,
        _ => false,
    };
    let named = !line.is_empty() && line.bytes().all(|b| b.is_ascii_lowercase());
    if !known || !named {
        return None;
    }
    let (first, rest) = line.split_at(1);
    let first = first.to_uppercase();
    Some(format!("Claude {first}{rest} {}", version.join(".")))
}

/// The state of every provider, as the core last told it.
pub struct Providers {
    pub status: Option<AssistantStatus>,
    /// Counts the requests. An older answer that comes late would undo a newer choice.
    asked: usize,
}

struct Current(Entity<Providers>);

impl Global for Current {}

pub fn init(cx: &mut App) {
    let status = None;
    let providers = cx.new(|_| Providers { status, asked: 0 });
    cx.set_global(Current(providers));
}

pub fn current(cx: &App) -> Entity<Providers> {
    cx.global::<Current>().0.clone()
}

impl Providers {
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.ask(Request::AssistantStatus, cx).detach();
    }

    /// Changes the settings. The change shows at once, so that the next one builds on it.
    pub fn configure(
        &mut self,
        change: impl FnOnce(&mut AssistantConfig),
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let Some(status) = &mut self.status else {
            return Task::ready(());
        };
        change(&mut status.config);
        let config = status.config.clone();
        cx.notify();
        self.ask(Request::AssistantConfigure { config }, cx)
    }

    pub fn choose(&mut self, provider: Provider, name: String, cx: &mut Context<Self>) {
        let change = |config: &mut AssistantConfig| {
            config.provider = provider;
            *model(config, provider) = name;
        };
        self.configure(change, cx).detach();
    }

    pub fn set_key(&mut self, provider: Provider, key: String, cx: &mut Context<Self>) {
        let request = Request::AssistantSetKey { provider, key };
        self.ask(request, cx).detach();
    }

    /// Uses the local server at `url`, with its first model when none is chosen.
    pub fn connect(&mut self, url: &str, cx: &mut Context<Self>) -> Task<()> {
        let url = url.trim().to_string();
        let connected = self.configure(|config| config.local_url = url, cx);
        cx.spawn(async move |this, cx| {
            connected.await;
            let choose = |this: &mut Self, cx: &mut Context<Self>| {
                let status = this.status.as_ref()?;
                let first = status.local.models.first()?.clone();
                let none = status.config.local_model.is_empty();
                none.then(|| this.configure(|config| config.local_model = first, cx))
            };
            if let Ok(Some(chosen)) = this.update(cx, choose) {
                chosen.await;
            }
        })
    }

    fn ask(&mut self, request: Request, cx: &mut Context<Self>) -> Task<()> {
        self.asked += 1;
        let asked = self.asked;
        let reply = core::request(request, cx);
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                if let Ok(Response::Assistant(status)) = reply
                    && this.asked == asked
                {
                    this.status = Some(status);
                    cx.notify();
                }
            })
            .ok();
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{FAMILIES, METHODS, PROVIDERS, Provider, family, label, method, model_name};

    #[test]
    fn a_choice_and_its_provider_are_the_same_thing() {
        for provider in PROVIDERS {
            assert_eq!(family(provider).with(method(provider)), provider);
        }
        let all: Vec<_> = FAMILIES
            .iter()
            .flat_map(|f| METHODS.map(|m| f.with(m)))
            .collect();
        assert!(PROVIDERS.iter().all(|p| all.contains(p)));
        assert_eq!(label(Provider::ClaudeCode), "Claude · Login");
        assert_eq!(label(Provider::Local), "Local model");
    }

    #[test]
    fn models_have_the_names_people_use() {
        let names = [
            ("claude-opus-5-5", "Claude Opus 5.5"),
            ("claude-haiku-4-5-20251001", "Claude Haiku 4.5"),
            ("claude-sonnet-5", "Claude Sonnet 5"),
            ("claude-", "claude-"),
            ("claude-opus-latest", "claude-opus-latest"),
            ("gpt-5.1", "GPT-5.1"),
            ("default", "Default model"),
            ("qwen3:8b", "qwen3:8b"),
        ];
        for (id, name) in names {
            assert_eq!(model_name(id), name);
        }
    }
}
