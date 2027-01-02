//! What the running Lisp tells an editor: completions, and documentation on hover.

use crate::core;
use crate::help;
use crate::lisp::{self, Dialect};
use crate::scope;
use crate::tree::{self, Text};
use gpui_kit::component::input::language_config::LanguageConfig;
use gpui_kit::component::input::{
    AutoClosingPair, CompletionProvider, DefinitionProvider, HoverProvider, Rope, RopeExt,
    SyntaxContext, set_language_config,
};
use gpui_kit::{App, AppContext as _, Result, SharedString, Task, Window};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    CompletionTriggerKind, Hover, HoverContents, LocationLink, MarkedString, TextEdit,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use zparen_core::ops::{Completion, Op, Reply};

/// The code the compiler left notes at, and the notes. Pointing there shows them, not documentation.
pub type NotedRanges = Rc<RefCell<Vec<(Range<usize>, SharedString)>>>;

/// `package` answers for text no `in-package` form governs, such as REPL input.
pub struct Assist {
    pub dialect: Dialect,
    pub package: Option<Rc<RefCell<String>>>,
    pub noted: NotedRanges,
}

impl Assist {
    /// The name that touches `offset`, where it is, and the package it is read in.
    pub fn name(&self, text: &str, offset: usize) -> Option<(Range<usize>, String)> {
        let reading = lisp::read(self.dialect, text);
        if reading.in_text(offset) {
            return None;
        }
        let range = reading.name_at(offset)?;
        let package = match &self.package {
            Some(p) => p.borrow().clone(),
            None => lisp::package_at(text, &reading, offset),
        };
        Some((range, package))
    }
}

/// Swank's flags for a symbol, such as "-f---m--", as an icon.
fn icon(flags: &str) -> CompletionItemKind {
    match flags {
        "" => CompletionItemKind::PROPERTY,
        f if f.contains('m') || f.contains('s') => CompletionItemKind::KEYWORD,
        f if f.contains('f') || f.contains('g') => CompletionItemKind::FUNCTION,
        f if f.contains('c') || f.contains('t') => CompletionItemKind::CLASS,
        _ => CompletionItemKind::VARIABLE,
    }
}

fn item(choice: Choice, range: lsp_types::Range) -> CompletionItem {
    let known = choice.item;
    CompletionItem {
        kind: Some(icon(known.as_ref().map_or("", |c| &c.flags))),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
            range,
            new_text: choice.label.clone(),
        })),
        label: choice.label,
        detail: known.as_ref().and_then(|c| c.arglist.clone()),
        documentation: known
            .and_then(|c| c.doc)
            .map(lsp_types::Documentation::String),
        ..Default::default()
    }
}

/// A name to offer, and what Lisp says about it. Lisp says nothing about a name only the text has.
struct Choice {
    label: String,
    item: Option<Completion>,
}

/// Lisp's completions of `prefix` with the names the text has, best first: the call's
/// keyword arguments, then names that start with the prefix, then other matches. In each,
/// local names come first, then the file's and its package's, then others, then SBCL's own.
fn order(
    items: Vec<Completion>,
    prefix: &str,
    locals: &[String],
    defined: &[String],
) -> Vec<Choice> {
    let prefix = prefix.to_lowercase();
    let listed: Vec<String> = items.iter().map(|i| i.label.to_lowercase()).collect();
    let mut choices: Vec<Choice> = items
        .into_iter()
        .map(|item| Choice {
            label: item.label.clone(),
            item: Some(item),
        })
        .collect();
    for name in locals.iter().chain(defined) {
        let new = !listed.contains(name) && !choices.iter().any(|c| c.label == *name);
        if new && name.starts_with(&prefix) && *name != prefix {
            choices.push(Choice {
                label: name.clone(),
                item: None,
            });
        }
    }
    choices.sort_by_key(|c| {
        let name = c.label.to_lowercase();
        let rank = c.item.as_ref().map(|i| i.rank);
        let group = if locals.contains(&name) {
            0
        } else if defined.contains(&name) || rank == Some(1) {
            1
        } else if rank == Some(3) {
            3
        } else {
            2
        };
        (rank != Some(0), !name.starts_with(&prefix), group)
    });
    choices
}

impl CompletionProvider for Assist {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        context: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let source = text.to_string();
        let none = || Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        let Some((range, package)) = self.name(&source, offset) else {
            return none();
        };
        let prefix = source[range.start..offset].to_string();
        let asked = context.trigger_kind == CompletionTriggerKind::INVOKED;
        // One letter matches too much to help, and Enter would take the first of it. A colon
        // alone lists the call's keywords.
        if prefix.is_empty() || (prefix.chars().count() < 2 && prefix != ":" && !asked) {
            return none();
        }
        let source = Text::new(&source);
        let at = source.position_of(offset);
        // Lisp completes a keyword from the arguments of the call around it.
        let keyword = prefix.starts_with(':');
        let form = keyword
            .then(|| help::call_around(self.dialect, &source, at))
            .flatten();
        let (locals, defined) = if keyword {
            (Vec::new(), Vec::new())
        } else {
            let defined = tree::definitions(self.dialect, &source)
                .into_iter()
                .map(|d| d.name.to_lowercase())
                .filter(|name| !name.starts_with(['#', ':', '"', '|']));
            (
                scope::locals_at(self.dialect, &source, at),
                defined.collect(),
            )
        };
        let place = lsp_types::Range::new(
            text.offset_to_position(range.start),
            text.offset_to_position(offset),
        );
        let reply = core::lisp(
            Op::Complete {
                prefix: prefix.clone(),
                package,
                form,
            },
            cx,
        );
        cx.background_spawn(async move {
            // Lisp is not running, or is busy in the debugger: no completions, not an error.
            let items = match reply.await {
                Ok(Reply::Completions { items }) => items,
                _ => Vec::new(),
            };
            Ok(CompletionResponse::Array(
                order(items, &prefix, &locals, &defined)
                    .into_iter()
                    .map(|c| item(c, place))
                    .collect(),
            ))
        })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text.chars().next_back().is_some_and(in_name)
    }
}

impl HoverProvider for Assist {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        if self.noted.borrow().iter().any(|(r, _)| r.contains(&offset)) {
            return Task::ready(Ok(None));
        }
        let source = text.to_string();
        let Some((range, package)) = self.name(&source, offset) else {
            return Task::ready(Ok(None));
        };
        let place = lsp_types::Range::new(
            text.offset_to_position(range.start),
            text.offset_to_position(range.end),
        );
        let symbol = &source[range];
        if symbol.starts_with(':') || symbol.starts_with(|c: char| c.is_ascii_digit()) {
            return Task::ready(Ok(None));
        }
        let documentation = help::documentation(symbol.to_string(), package, cx);
        cx.background_spawn(async move {
            let Some(text) = documentation.await else {
                return Ok(None);
            };
            let contents = HoverContents::Scalar(MarkedString::String(format!("```\n{text}\n```")));
            Ok(Some(Hover {
                contents,
                range: Some(place),
            }))
        })
    }
}

/// Marks a name as one to go to. Where it goes is looked up only when it is
/// followed, by the editor's `show_document` hook, since the search can take a while.
impl DefinitionProvider for Assist {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        _: &mut App,
    ) -> Task<Result<Vec<LocationLink>>> {
        let source = text.to_string();
        let link = self
            .name(&source, offset)
            .filter(|(range, _)| !source[range.clone()].starts_with(':'))
            .and_then(|(range, _)| {
                let range = lsp_types::Range::new(
                    text.offset_to_position(range.start),
                    text.offset_to_position(range.end),
                );
                Some(LocationLink {
                    origin_selection_range: Some(range),
                    target_uri: "zparen:definition".parse().ok()?,
                    target_range: range,
                    target_selection_range: range,
                })
            });
        Task::ready(Ok(link.into_iter().collect()))
    }
}

/// Whether typing `c` can ask for completions.
fn in_name(c: char) -> bool {
    c.is_alphanumeric() || "-*+:/<>=!?%&_".contains(c)
}

/// Whether `text` ends in enough of a name to complete it.
pub fn ends_in_name(text: &str) -> bool {
    text.chars().rev().take(2).filter(|c| in_name(*c)).count() == 2
}

/// Lets the editor close brackets and strings, but not `'`: Lisp quotes with one of them.
pub fn set_closing_pairs(cx: &mut App) {
    let pairs = [("(", ")"), ("[", "]"), ("{", "}"), ("\"", "\"")].map(|(open, close)| {
        AutoClosingPair::new(open, close).not_in([SyntaxContext::String, SyntaxContext::Comment])
    });
    for dialect in [Dialect::CommonLisp, Dialect::Scheme, Dialect::Racket] {
        let config = LanguageConfig::default().auto_closing_pairs(pairs.clone());
        set_language_config(dialect.id(), config, cx);
    }
}

/// An editor's name for a language, or plain text.
pub fn language_id(dialect: Option<Dialect>) -> SharedString {
    dialect.map_or("text", Dialect::id).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_names_come_first_and_sbcls_own_last() {
        let known = |label: &str, rank| Completion {
            label: label.into(),
            flags: String::new(),
            rank,
            arglist: None,
            doc: None,
        };
        let items = vec![
            known("rotate-byte", 3),
            known("report", 1),
            known("read", 2),
            known("circle-radius", 1),
        ];
        let own = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let choices = order(
            items,
            "r",
            &own(&["r", "radius"]),
            &own(&["round-up", "area"]),
        );
        let labels: Vec<_> = choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "radius",
                "report",
                "round-up",
                "read",
                "rotate-byte",
                "circle-radius"
            ]
        );
    }
}
