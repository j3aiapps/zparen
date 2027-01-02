//! Emacs key sequences, such as `C-c C-k`, followed one key at a time.

use crate::repl::Interrupt;
use crate::workspace::{
    CompileFile, CompileForm, Describe, Disassemble, EvaluateForm, EvaluateLastForm,
    ExpandAllMacros, ExpandMacro, FindDefinition, FindReferences, GoBack, InspectSymbol, LoadFile,
    RunPlugin, ShowDocs, ToggleTrace,
};
use gpui_kit::{Action, Keystroke};

type MakeAction = fn() -> Box<dyn Action>;

/// The sequences, written as Emacs writes them. One without an action waits for its command.
const SEQUENCES: &[(&str, Option<MakeAction>)] = &[
    ("C-M-x", Some(|| Box::new(EvaluateForm))),
    ("C-x C-e", Some(|| Box::new(EvaluateLastForm))),
    ("C-c C-c", Some(|| Box::new(CompileForm))),
    ("C-c C-k", Some(|| Box::new(CompileFile))),
    ("C-c C-l", Some(|| Box::new(LoadFile))),
    ("C-c RET", Some(|| Box::new(ExpandMacro))),
    ("C-c M-m", Some(|| Box::new(ExpandAllMacros))),
    ("C-c C-d d", Some(|| Box::new(Describe))),
    ("C-c C-d h", Some(|| Box::new(ShowDocs))),
    ("C-c I", Some(|| Box::new(InspectSymbol))),
    ("C-c C-b", Some(|| Box::new(Interrupt))),
    ("M-.", Some(|| Box::new(FindDefinition))),
    ("C-c C-w c", Some(|| Box::new(FindReferences))),
    ("M-,", Some(|| Box::new(GoBack))),
    ("C-c C-z", Some(|| Box::new(crate::workspace::FocusRepl))),
    ("C-c M-t", Some(|| Box::new(ToggleTrace))),
    ("C-c M-d", Some(|| Box::new(Disassemble))),
];

const NAMED: [(&str, &str); 5] = [
    ("RET", "enter"),
    ("TAB", "tab"),
    ("SPC", "space"),
    ("ESC", "escape"),
    ("DEL", "backspace"),
];

/// The key as Emacs writes it, or None for one that Emacs cannot name.
pub fn name(stroke: &Keystroke) -> Option<String> {
    let mods = stroke.modifiers;
    if mods.platform {
        return None;
    }
    let mut name = String::new();
    if mods.control {
        name.push_str("C-");
    }
    if mods.alt {
        name.push_str("M-");
    }
    let named = NAMED.iter().find(|(_, key)| *key == stroke.key);
    let one = stroke.key.chars().count() == 1;
    match named {
        Some((emacs, _)) => {
            if mods.shift {
                name.push_str("S-");
            }
            name.push_str(emacs);
        }
        None if one && mods.shift => {
            // Option types another character, such as Ò for `L`.
            let typed = stroke.key_char.as_ref().filter(|_| !mods.alt);
            name.push_str(typed.unwrap_or(&stroke.key.to_uppercase()));
        }
        None if one => name.push_str(&stroke.key),
        None => name.push_str(&format!("<{}>", stroke.key)),
    }
    Some(name)
}

/// The sequence that runs an action.
pub fn sequence_of(action: &dyn Action) -> Option<&'static str> {
    let runs = |make: &Option<MakeAction>| make.is_some_and(|make| make().partial_eq(action));
    let found = SEQUENCES.iter().find(|(_, make)| runs(make));
    found.map(|(keys, _)| *keys)
}

pub enum Step {
    /// The key is not of a sequence.
    Pass,
    /// More keys must follow. The status bar shows what came so far.
    Pending(String),
    Run(Box<dyn Action>),
    /// The sequence does nothing, for this reason.
    Fails(String),
    Cancel,
}

#[derive(Default)]
pub struct Sequence {
    typed: Vec<String>,
}

impl Sequence {
    pub fn is_empty(&self) -> bool {
        self.typed.is_empty()
    }

    pub fn clear(&mut self) {
        self.typed.clear();
    }

    /// Takes the next key. `plugins` has the sequences of plugins, with the commands they run.
    pub fn feed(&mut self, stroke: &Keystroke, plugins: &[(String, String)]) -> Step {
        let Some(key) = name(stroke) else {
            // A key with Cmd is the window's, and it ends the sequence.
            self.clear();
            return Step::Pass;
        };
        let first = self.typed.is_empty();
        if !first && matches!(key.as_str(), "C-g" | "ESC") {
            self.clear();
            return Step::Cancel;
        }
        self.typed.push(key);
        let now = self.typed.join(" ");
        let known = SEQUENCES.iter().find(|(keys, _)| *keys == now);
        if let Some((_, action)) = known {
            self.clear();
            return match action {
                Some(action) => Step::Run(action()),
                None => Step::Fails(format!("{now} is not in this version yet")),
            };
        }
        if let Some((_, id)) = plugins.iter().find(|(keys, _)| *keys == now) {
            self.clear();
            return Step::Run(Box::new(RunPlugin(id.clone())));
        }
        let prefix = format!("{now} ");
        let mut all = SEQUENCES.iter().map(|(keys, _)| *keys);
        let mut plugins = plugins.iter().map(|(keys, _)| keys.as_str());
        if all.any(|keys| keys.starts_with(&prefix)) || plugins.any(|k| k.starts_with(&prefix)) {
            return Step::Pending(format!("{now}-"));
        }
        self.clear();
        if first {
            Step::Pass
        } else {
            Step::Fails(format!("{now} is undefined"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SEQUENCES, Sequence, Step, name};
    use gpui_kit::Keystroke;

    fn key(source: &'static str, typed: Option<&str>) -> Keystroke {
        let mut stroke = Keystroke::parse(source).unwrap();
        stroke.key_char = typed.map(Into::into);
        stroke
    }

    /// What the keys do, the last one after the others.
    fn typed(keys: &'static str) -> String {
        let mut sequence = Sequence::default();
        let mut last = String::new();
        for source in keys.split(' ') {
            let plugins = [("C-c t", "a"), ("C-t x", "b"), ("C-c C-k", "c")];
            let plugins = plugins.map(|(keys, id)| (keys.to_string(), id.to_string()));
            last = match sequence.feed(&key(source, None), &plugins) {
                Step::Pass => "pass".into(),
                Step::Pending(keys) => keys,
                Step::Run(action) => action.name().rsplit("::").next().unwrap().into(),
                Step::Fails(reason) => reason,
                Step::Cancel => "cancel".into(),
            };
        }
        last
    }

    #[test]
    fn keys_have_the_names_that_emacs_gives_them() {
        let named = |source, typed| name(&key(source, typed));
        assert_eq!(named("alt-.", Some("≥")).unwrap(), "M-.");
        assert_eq!(named("ctrl-alt-x", None).unwrap(), "C-M-x");
        assert_eq!(named("shift-i", Some("I")).unwrap(), "I");
        assert_eq!(named("shift-9", Some("(")).unwrap(), "(");
        assert_eq!(named("enter", None).unwrap(), "RET");
        assert_eq!(named("ctrl-left", None).unwrap(), "C-<left>");
        assert_eq!(named("cmd-x", None), None);
    }

    #[test]
    fn a_sequence_runs_waits_ends_or_passes() {
        assert_eq!(typed("ctrl-alt-x"), "EvaluateForm");
        assert_eq!(typed("alt-."), "FindDefinition");
        assert_eq!(typed("ctrl-c"), "C-c-");
        assert_eq!(typed("ctrl-c ctrl-w"), "C-c C-w-");
        assert_eq!(typed("ctrl-c ctrl-w c"), "FindReferences");
        assert_eq!(typed("ctrl-c shift-i"), "InspectSymbol");
        assert_eq!(typed("ctrl-c t"), "RunPlugin");
        assert_eq!(typed("ctrl-t"), "C-t-");
        assert_eq!(typed("ctrl-t x"), "RunPlugin");
        // The app's own sequence comes first.
        assert_eq!(typed("ctrl-c ctrl-k"), "CompileFile");
        assert_eq!(typed("ctrl-c i"), "C-c i is undefined");
        assert_eq!(typed("ctrl-c i i"), "pass");
        assert_eq!(typed("ctrl-c ctrl-g"), "cancel");
        assert_eq!(typed("ctrl-c escape"), "cancel");
        assert_eq!(typed("escape"), "pass");
        assert_eq!(typed("ctrl-g"), "pass");
        assert_eq!(typed("ctrl-c cmd-s"), "pass");
        assert_eq!(typed("ctrl-c cmd-s ctrl-k"), "pass");
        // The structural commands have these in the editor's own keys.
        assert_eq!(typed("ctrl-alt-f"), "pass");
    }

    #[test]
    fn no_sequence_is_the_start_of_another() {
        for (keys, _) in SEQUENCES {
            let same = SEQUENCES.iter().filter(|(other, _)| other == keys);
            assert_eq!(same.count(), 1, "{keys}");
            let prefix = format!("{keys} ");
            assert!(!SEQUENCES.iter().any(|(k, _)| k.starts_with(&prefix)));
        }
    }
}
