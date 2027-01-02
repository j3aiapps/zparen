//! Plugins: Lisp code from ZParen's plugins folder, which `resources/lisp/plugins.lisp` loads.
//! The manifest says what they add. Commands and editor hooks answer with effects, which
//! `workspace/plugins.rs` carries out.

use crate::core;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::setting::{
    NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage,
};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;
use zparen_core::ops::{Op, Reply};

/// How long after the last letter typed in a setting Lisp gets it.
const PAUSE: Duration = Duration::from_millis(400);

#[derive(Deserialize)]
struct Manifest {
    directory: Option<String>,
    plugins: Vec<Plugin>,
    commands: Vec<Command>,
    settings: Vec<Setting>,
    /// The events that plugins have hooks for.
    hooks: Vec<String>,
}

#[derive(Deserialize)]
struct Plugin {
    name: String,
    error: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Command {
    pub id: String,
    pub title: String,
    /// The key in CodeMirror's notation, such as `Mod-Alt-j`.
    key: Option<String>,
    /// A sequence in Emacs's notation, such as `C-c t`.
    emacs: Option<String>,
    pub plugin: String,
}

impl Command {
    fn stroke(&self) -> Option<Keystroke> {
        stroke(self.key.as_ref()?, cfg!(target_os = "macos"))
    }

    /// The key as this system writes it.
    pub fn key(&self) -> Option<String> {
        self.stroke().map(|stroke| Kbd::format(&stroke))
    }

    pub fn emacs(&self) -> Option<String> {
        let keys = self.emacs.as_ref()?.split_whitespace();
        Some(keys.collect::<Vec<_>>().join(" ")).filter(|keys| !keys.is_empty())
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Boolean,
    String,
    Number,
    Choice,
}

#[derive(Clone, Deserialize)]
struct Setting {
    id: String,
    plugin: String,
    title: String,
    #[serde(rename = "type")]
    kind: Kind,
    value: Value,
    choices: Vec<String>,
    doc: Option<String>,
}

impl Setting {
    fn text(&self) -> SharedString {
        match &self.value {
            Value::String(text) => text.clone().into(),
            Value::Null => SharedString::default(),
            value => value.to_string().into(),
        }
    }
}

/// What a command or a hook asks of the editor. Lisp counts characters.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Effect {
    Replace {
        from: usize,
        to: usize,
        text: String,
    },
    Insert {
        text: String,
    },
    Open {
        path: String,
        line: Option<u64>,
    },
    Message {
        text: String,
    },
    Print {
        text: String,
    },
}

impl Effect {
    pub fn edits(&self) -> bool {
        matches!(self, Effect::Replace { .. } | Effect::Insert { .. })
    }
}

#[derive(Deserialize)]
pub struct Answer {
    pub effects: Vec<Effect>,
    pub errors: Vec<String>,
}

/// Makes the edits of `effects` in `text`, one after another, and moves the selection along.
pub fn edited(
    text: &str,
    mut selection: Range<usize>,
    effects: &[Effect],
) -> (String, Range<usize>) {
    let mut text = text.to_string();
    for effect in effects {
        let (range, new) = match effect {
            Effect::Replace {
                from,
                to,
                text: new,
            } => {
                let byte = |chars: usize| {
                    let found = text.char_indices().nth(chars);
                    found.map_or(text.len(), |(at, _)| at)
                };
                (byte(*from)..byte(*to.max(from)), new)
            }
            Effect::Insert { text: new } => (selection.clone(), new),
            _ => continue,
        };
        text.replace_range(range.clone(), new);
        let moved = |at: usize| {
            if at <= range.start {
                at
            } else if at >= range.end {
                at - range.len() + new.len()
            } else {
                // In the replaced text there is no place that is the same.
                range.start + new.len()
            }
        };
        selection = match effect {
            Effect::Insert { .. } => range.start + new.len()..range.start + new.len(),
            _ => moved(selection.start)..moved(selection.end),
        };
    }
    (text, selection)
}

/// Reads a key such as `Mod-Alt-j`, where Mod is Cmd on a Mac and Ctrl elsewhere.
fn stroke(key: &str, mac: bool) -> Option<Keystroke> {
    // "Ctrl--" has the minus key.
    let (mods, name) = match key.strip_suffix("--") {
        Some(mods) => (mods, "-"),
        None => key.rsplit_once('-').unwrap_or(("", key)),
    };
    let mut modifiers = Modifiers::default();
    for name in mods.split('-').filter(|name| !name.is_empty()) {
        match name.to_lowercase().as_str() {
            "cmd" | "meta" => modifiers.platform = true,
            "mod" if mac => modifiers.platform = true,
            "mod" | "ctrl" | "control" => modifiers.control = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            _ => return None,
        }
    }
    let key = match name.to_lowercase().as_str() {
        "" => return None,
        " " => "space".to_string(),
        name => name.strip_prefix("arrow").unwrap_or(name).to_string(),
    };
    Some(Keystroke {
        modifiers,
        key,
        key_char: None,
    })
}

pub enum PluginEvent {
    Failed(String),
}

#[derive(Default)]
pub struct Plugins {
    /// None while Lisp cannot run plugins.
    manifest: Option<Manifest>,
    keys: Vec<(KeybindingKeystroke, String)>,
    /// The load errors already told of.
    reported: HashSet<String>,
    asking: Option<Task<()>>,
    /// The settings that Lisp still has to get.
    sending: HashMap<String, Task<()>>,
}

impl EventEmitter<PluginEvent> for Plugins {}

struct Current(WeakEntity<Plugins>);

impl Global for Current {}

pub fn current(cx: &App) -> Option<Entity<Plugins>> {
    cx.try_global::<Current>()?.0.upgrade()
}

/// Lisp's answer, which is JSON.
fn ask<T: DeserializeOwned + Send + 'static>(op: Op, cx: &App) -> Task<Result<T, String>> {
    let reply = core::lisp(op, cx);
    cx.background_spawn(async move {
        match reply.await? {
            Reply::Text { text } => serde_json::from_str(&text).map_err(|e| e.to_string()),
            _ => Err("Lisp gave no answer".into()),
        }
    })
}

impl Plugins {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.set_global(Current(cx.weak_entity()));
        Self::default()
    }

    pub fn running(&self) -> bool {
        self.manifest.is_some()
    }

    pub fn commands(&self) -> &[Command] {
        self.manifest.as_ref().map_or(&[], |m| &m.commands)
    }

    /// The command that has this key.
    pub fn command_at(&self, stroke: &Keystroke) -> Option<String> {
        let mut keys = self.keys.iter();
        let found = keys.find(|(key, _)| stroke.should_match(key));
        found.map(|(_, id)| id.clone())
    }

    /// The Emacs sequences, each with its command.
    pub fn sequences(&self) -> Vec<(String, String)> {
        let commands = self.commands().iter();
        commands
            .filter_map(|c| Some((c.emacs()?, c.id.clone())))
            .collect()
    }

    pub fn has_hook(&self, event: &str) -> bool {
        let hooks = self.manifest.as_ref().map(|m| &m.hooks);
        hooks.is_some_and(|hooks| hooks.iter().any(|hook| hook == event))
    }

    /// Runs the hooks of something that happened in the editor.
    pub fn run_hook(
        &self,
        event: &str,
        args: Vec<String>,
        cx: &App,
    ) -> Task<Result<Answer, String>> {
        let event = event.to_string();
        ask(Op::RunPluginHook { event, args }, cx)
    }

    pub fn run(&self, op: Op, cx: &App) -> Task<Result<Answer, String>> {
        ask(op, cx)
    }

    /// Asks a Lisp that just started what its plugins add.
    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        self.ask_manifest(Op::PluginManifest, cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reported.clear();
        self.sending.clear();
        self.ask_manifest(Op::ReloadPlugins, cx);
    }

    fn ask_manifest(&mut self, op: Op, cx: &mut Context<Self>) {
        let manifest = ask::<Manifest>(op, cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let manifest = manifest.await;
            this.update(cx, |this, cx| match manifest {
                Ok(manifest) => this.take(manifest, cx),
                Err(message) => cx.emit(PluginEvent::Failed(message)),
            })
            .ok();
        }));
    }

    fn take(&mut self, manifest: Manifest, cx: &mut Context<Self>) {
        for plugin in &manifest.plugins {
            if let Some(error) = &plugin.error {
                let text = format!("Plugin {} did not load: {error}", plugin.name);
                if self.reported.insert(text.clone()) {
                    cx.emit(PluginEvent::Failed(text));
                }
            }
        }
        let keys = manifest.commands.iter();
        let keys = keys.filter_map(|c| {
            let stroke = KeybindingKeystroke::from_keystroke(c.stroke()?);
            Some((stroke, c.id.clone()))
        });
        self.keys = keys.collect();
        self.manifest = Some(manifest);
        cx.notify();
    }

    /// The Lisp that had the plugins ended.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        let reported = std::mem::take(&mut self.reported);
        *self = Self {
            reported,
            ..Self::default()
        };
        cx.notify();
    }

    fn setting(&self, ix: usize) -> Option<&Setting> {
        self.manifest.as_ref()?.settings.get(ix)
    }

    fn set(&mut self, ix: usize, value: Value, cx: &mut Context<Self>) {
        let settings = self.manifest.as_mut().map(|m| &mut m.settings);
        let Some(setting) = settings.and_then(|settings| settings.get_mut(ix)) else {
            return;
        };
        if setting.value == value {
            return;
        }
        setting.value = value.clone();
        let id = setting.id.clone();
        let typed = matches!(setting.kind, Kind::String | Kind::Number);
        let pause = if typed { PAUSE } else { Duration::ZERO };
        let op = Op::SetPluginSetting {
            id: id.clone(),
            value,
        };
        // A newer value takes the place of one that still waits.
        let send = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let sent = cx.update(|cx| ask::<Value>(op, cx));
            if let Err(message) = sent.await {
                this.update(cx, |_, cx| cx.emit(PluginEvent::Failed(message)))
                    .ok();
            }
        });
        self.sending.insert(id, send);
        cx.notify();
    }
}

/// A plugin's setting. It goes by its place, because the kit's fields keep what they first got.
fn setting_item(plugins: &Entity<Plugins>, ix: usize, setting: &Setting) -> SettingItem {
    let (read, write) = (plugins.clone(), plugins.clone());
    let value = move |cx: &App| {
        let setting = read.read(cx).setting(ix);
        setting.map_or(Value::Null, |setting| setting.value.clone())
    };
    let read = plugins.clone();
    let text = move |cx: &App| {
        let setting = read.read(cx).setting(ix);
        setting.map(Setting::text).unwrap_or_default()
    };
    let set = move |value: Value, cx: &mut App| {
        write.update(cx, |plugins, cx| plugins.set(ix, value, cx));
    };
    let about = [Some(setting.plugin.clone()), setting.doc.clone()];
    let about: Vec<String> = about.into_iter().flatten().collect();
    let title = setting.title.clone();
    let item = match setting.kind {
        Kind::Boolean => SettingItem::new(
            title,
            SettingField::switch(
                move |cx| value(cx).as_bool().unwrap_or_default(),
                move |on, cx| set(on.into(), cx),
            ),
        ),
        Kind::Number => SettingItem::new(
            title,
            SettingField::number_input(
                NumberFieldOptions::default(),
                move |cx| value(cx).as_f64().unwrap_or_default(),
                move |number, cx| set(whole(number), cx),
            ),
        ),
        Kind::String => SettingItem::new(
            title,
            SettingField::render(move |_, window, cx| {
                text_field(ix, text(cx), set.clone(), window, cx)
            }),
        ),
        Kind::Choice => {
            let choices = setting.choices.iter();
            let choices = choices.map(|c| (c.clone().into(), c.clone().into()));
            SettingItem::new(
                title,
                SettingField::dropdown(choices.collect(), text, move |choice, cx| {
                    set(choice.as_ref().into(), cx)
                }),
            )
        }
    };
    item.description(about.join(" · "))
}

/// The field of a text setting. The kit's own one puts the old text back over what is typed.
fn text_field(
    ix: usize,
    text: SharedString,
    set: impl Fn(Value, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Input {
    let state = window.use_keyed_state(("plugin-setting", ix), cx, |window, cx| {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text.clone()));
        let typed = cx.subscribe(&input, move |_, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value();
                set(text.as_ref().into(), cx);
            }
        });
        (input, typed)
    });
    let input = state.read(cx).0.clone();
    // A reload can change the value.
    if input.read(cx).value() != text && !input.focus_handle(cx).is_focused(window) {
        input.update(cx, |input, cx| input.set_value(text, window, cx));
    }
    Input::new(&input).w_64()
}

/// Lisp reads `3` and `3.0` as numbers of two types.
fn whole(number: f64) -> Value {
    if number.fract() == 0. && number.abs() < 1e15 {
        (number as i64).into()
    } else {
        number.into()
    }
}

/// The Plugins page of Settings.
pub fn page(cx: &App) -> SettingPage {
    let page = SettingPage::new("Plugins").icon(IconName::Asterisk);
    let quiet = |text: &str, cx: &App| {
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(text.to_string())
    };
    let plugins = current(cx);
    let Some((plugins, manifest)) = plugins.as_ref().and_then(|entity| {
        let manifest = entity.read(cx).manifest.as_ref()?;
        Some((entity, manifest))
    }) else {
        return page.group(
            SettingGroup::new().item(SettingItem::render(move |_, _, cx| {
                quiet(
                    "Plugins run in Lisp. They show here once a project's Lisp is running.",
                    cx,
                )
            })),
        );
    };
    let (folder, reload) = (manifest.directory.clone(), plugins.downgrade());
    let folder = SettingItem::render(move |_, _, cx| {
        let (shown, reload) = (folder.clone(), reload.clone());
        v_flex()
            .gap_2()
            .child(quiet(
                "Each file.lisp in it, or folder with init.lisp or an ASDF system of its name, is a \
                 plugin. Every project's Lisp loads them. docs/plugins.md describes the API.",
                cx,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("open-plugins")
                            .label("Open Plugins Folder")
                            .small()
                            .disabled(shown.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(folder) = &shown {
                                    cx.reveal_path(folder.as_ref());
                                }
                            }),
                    )
                    .child(
                        Button::new("reload-plugins")
                            .label("Reload Plugins")
                            .small()
                            .on_click(move |_, _, cx| {
                                reload.update(cx, |plugins, cx| plugins.reload(cx)).ok();
                            }),
                    ),
            )
            .children(folder.as_ref().map(|folder| quiet(folder, cx)))
    });
    let loaded: Vec<(String, Option<String>)> = manifest
        .plugins
        .iter()
        .map(|plugin| (plugin.name.clone(), plugin.error.clone()))
        .collect();
    let loaded = SettingItem::render(move |_, _, cx| {
        let none = loaded.is_empty().then(|| quiet("No plugins yet.", cx));
        v_flex()
            .gap_1()
            .children(none)
            .children(loaded.iter().map(|(name, error)| {
                v_flex().child(name.clone()).children(
                    error
                        .clone()
                        .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
                )
            }))
    });
    let settings = manifest.settings.iter().enumerate();
    let settings: Vec<SettingItem> = settings
        .map(|(ix, setting)| setting_item(plugins, ix, setting))
        .collect();
    let page = page
        .group(SettingGroup::new().title("Plugins folder").item(folder))
        .group(SettingGroup::new().title("Loaded").item(loaded));
    if settings.is_empty() {
        page
    } else {
        page.group(SettingGroup::new().title("Settings").items(settings))
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, Effect, Manifest, edited, stroke, whole};
    use gpui_kit::OperatingSystem;

    fn effects(json: &str) -> Vec<Effect> {
        let json = format!("{{\"effects\": {json}, \"errors\": []}}");
        serde_json::from_str::<Answer>(&json).unwrap().effects
    }

    #[test]
    fn edits_count_characters_and_apply_in_order() {
        let all = effects(
            r#"[{"type": "replace", "from": 2, "to": 3, "text": "xyz"},
                {"type": "message", "text": "done"},
                {"type": "insert", "text": "é"},
                {"type": "replace", "from": 0, "to": 1, "text": ""}]"#,
        );
        // The selection is the "b" in "λ🙂ab".
        let (text, selection) = edited("λ🙂ab", 7..8, &all);
        assert_eq!(text, "🙂xyzé");
        assert_eq!(selection, 9..9);
    }

    #[test]
    fn edits_that_do_not_fit_the_text_do_no_harm() {
        let all = effects(
            r#"[{"type": "replace", "from": 9, "to": 2, "text": "!"},
                {"type": "replace", "from": 1, "to": 99, "text": ""}]"#,
        );
        assert_eq!(edited("λx", 3..3, &all), ("λ".to_string(), 2..2));
    }

    #[test]
    fn a_key_is_read_from_codemirror_notation() {
        let read = |key, mac| stroke(key, mac).map(|stroke| stroke.unparse(OperatingSystem::Mac));
        assert_eq!(read("Mod-Alt-j", true).unwrap(), "alt-cmd-j");
        assert_eq!(read("Mod-Alt-j", false).unwrap(), "ctrl-alt-j");
        assert_eq!(read("Shift-ArrowUp", true).unwrap(), "shift-up");
        assert_eq!(read("Ctrl--", true).unwrap(), "ctrl--");
        assert_eq!(read("F5", true).unwrap(), "f5");
        assert_eq!(read("Hyper-j", true), None);
        assert_eq!(read("", true), None);
    }

    #[test]
    fn the_manifest_is_as_lisp_writes_it() {
        let json = r#"{"directory": "/p/", "plugins": [{"name": "a", "path": "/p/a.lisp", "error": null}],
            "commands": [{"id": "a/b", "title": "B", "key": null, "emacs": " C-c  t", "plugin": "a"}],
            "settings": [{"id": "a:x", "plugin": "a", "title": "X", "type": "choice", "value": "p",
                          "choices": ["p", "q"], "doc": null}], "hooks": ["before-save"]}"#;
        let manifest: Manifest = serde_json::from_str(json).unwrap();
        assert_eq!(manifest.commands[0].emacs().unwrap(), "C-c t");
        assert_eq!(manifest.settings[0].text(), "p");
        assert_eq!(whole(3.).to_string(), "3");
        assert_eq!(whole(0.5).to_string(), "0.5");
    }
}
