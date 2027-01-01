//! What a right-click in the REPL offers: for the selection, or for the earlier input, the result
//! or the input at the pointer.

use crate::lisp::{self, Dialect};
use crate::repl::ClearRepl;
use gpui_kit::component::input::{Copy, Cut, Paste};
use gpui_kit::*;
use std::ops::Range;

/// What an item does.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Evaluate(String),
    /// Puts an earlier input at the prompt.
    CopyDown(String),
    /// Puts a result in the input, or inspects it.
    Use(i64),
    InspectValue(i64),
    Inspect(String),
    Definition(String),
    References(String),
    Documentation(String),
    Trace(String),
    /// Asks the assistant about text: at once, or with the user's own question.
    Explain(What, String),
    Ask(What, String),
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = repl, no_json)]
pub struct ReplDo(pub Do);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Selection,
    /// An input that ran.
    Input,
    /// A result, with Lisp's number for it when it has one.
    Result(Option<i64>),
    /// The input that is being typed.
    Prompt,
}

/// What was clicked: a part of `text`, and the cursor in it.
pub struct Target<'a> {
    pub what: What,
    pub text: &'a str,
    pub range: Range<usize>,
    pub cursor: usize,
}

/// An item, or None for a line between two groups.
pub type Item = Option<(&'static str, Box<dyn Action>)>;

/// The items for `target`. Only SBCL traces functions. `editable` is for the input, and `traces`
/// tells of a traced function.
pub fn items(
    target: Option<Target>,
    dialect: Dialect,
    sbcl: bool,
    editable: bool,
    traces: impl Fn(&str) -> bool,
) -> Vec<Item> {
    let common_lisp = dialect == Dialect::CommonLisp;
    let mut items: Vec<Item> = Vec::new();
    let mut selected = false;
    if let Some(Target {
        what,
        text,
        range,
        cursor,
    }) = target
    {
        let part = text[range.clone()].to_string();
        selected = what == What::Selection;
        let mut add = |name, what| {
            let action: Box<dyn Action> = Box::new(ReplDo(what));
            items.push(Some((name, action)));
        };
        let explain = match what {
            What::Selection => "Explain Selection",
            What::Result(_) => "Explain This Result",
            What::Input | What::Prompt => "Explain This Input",
        };
        add(explain, Do::Explain(what, part.clone()));
        add("Ask Assistant About It…", Do::Ask(what, part.clone()));
        items.push(None);
        let mut add = |name, what| {
            let action: Box<dyn Action> = Box::new(ReplDo(what));
            items.push(Some((name, action)));
        };
        match what {
            What::Selection => {
                add("Evaluate Selection", Do::Evaluate(part.clone()));
                if common_lisp {
                    add("Inspect Value", Do::Inspect(part.clone()));
                }
            }
            What::Input => add("Copy to Input", Do::CopyDown(part.clone())),
            What::Result(Some(id)) => {
                add("Use in Input", Do::Use(id));
                add("Inspect Result", Do::InspectValue(id));
            }
            What::Result(None) | What::Prompt => {}
        }
        let name = (!selected)
            .then(|| lisp::read(dialect, &part).name_at(cursor.saturating_sub(range.start)))
            .flatten();
        if let Some(name) = name.map(|name| part[name].to_string()) {
            if items.last().is_some_and(Option::is_some) {
                items.push(None);
            }
            let mut add = |label, what| {
                let action: Box<dyn Action> = Box::new(ReplDo(what));
                items.push(Some((label, action)));
            };
            add("Go to Definition", Do::Definition(name.clone()));
            add("Find References", Do::References(name.clone()));
            add("Show Documentation", Do::Documentation(name.clone()));
            if common_lisp {
                if !matches!(what, What::Result(Some(_))) {
                    add("Inspect", Do::Inspect(name.clone()));
                }
                let trace = match traces(&name) {
                    true => "Stop Tracing Function",
                    false => "Trace Function",
                };
                if sbcl {
                    add(trace, Do::Trace(name));
                }
            }
        }
    }
    if items.last().is_some_and(Option::is_some) {
        items.push(None);
    }
    let before = items.len();
    if selected && editable {
        items.push(Some(("Cut", Box::new(Cut))));
    }
    if selected {
        items.push(Some(("Copy", Box::new(Copy))));
    }
    if editable {
        items.push(Some(("Paste", Box::new(Paste))));
    }
    if items.len() > before {
        items.push(None);
    }
    items.push(Some(("Clear REPL", Box::new(ClearRepl))));
    items
}

#[cfg(test)]
mod tests {
    use super::{Dialect, Target, What, items};

    fn names(what: What, text: &str, cursor: usize, dialect: Dialect) -> String {
        let target = Target {
            what,
            text,
            range: 2..text.len(),
            cursor,
        };
        let editable = what == What::Prompt;
        let items = items(Some(target), dialect, true, editable, |name| {
            name == "traced"
        });
        let names = items.iter().map(|i| i.as_ref().map_or("-", |i| i.0));
        names.collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn items_are_for_what_was_clicked() {
        use Dialect::{CommonLisp, Racket};
        assert_eq!(
            names(What::Input, "> (traced 1)", 4, CommonLisp),
            "Explain This Input, Ask Assistant About It…, -, \
             Copy to Input, -, Go to Definition, Find References, \
             Show Documentation, Inspect, Stop Tracing Function, -, Clear REPL"
        );
        assert_eq!(
            names(What::Result(Some(3)), "é5", 2, CommonLisp),
            "Explain This Result, Ask Assistant About It…, -, \
             Use in Input, Inspect Result, -, Clear REPL"
        );
        assert_eq!(
            names(What::Selection, "> (f 1)", 4, CommonLisp),
            "Explain Selection, Ask Assistant About It…, -, \
             Evaluate Selection, Inspect Value, -, Copy, -, Clear REPL"
        );
        assert_eq!(
            names(What::Prompt, "> (f 1)", 3, Racket),
            "Explain This Input, Ask Assistant About It…, -, \
             Go to Definition, Find References, Show Documentation, -, Paste, -, Clear REPL"
        );
    }

    #[test]
    fn elsewhere_it_only_clears() {
        let items = items(None, Dialect::Scheme, true, false, |_| false);
        assert_eq!(items.len(), 1);
    }
}
