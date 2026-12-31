//! What was said to the assistant and what it did: the events of a turn as they come, and a
//! saved conversation read back into the same items.

use serde_json::Value;
use std::ops::Range;
use zparen_core::assistant::AssistantEvent;

/// What a tool shows that ran when the turn was stopped.
const STOPPED: &str = "Stopped by the user before it finished.";

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    User(String),
    Answer { text: String, thinking: String },
    Tool(Tool),
    Error(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    id: String,
    pub name: String,
    /// The arguments, as JSON.
    pub input: String,
    /// None while it runs, then whether it worked, and what it gave.
    pub result: Option<(bool, String)>,
}

#[derive(Default)]
pub struct Conversation {
    pub items: Vec<Item>,
    pub busy: bool,
}

impl Conversation {
    /// Takes an event of the turn, and returns the items that changed or are new.
    pub fn take(&mut self, event: AssistantEvent) -> Range<usize> {
        let count = self.items.len();
        match event {
            AssistantEvent::TurnStarted => {
                self.busy = true;
                return 0..0;
            }
            AssistantEvent::Text { text: more } => self.answer().0.push_str(&more),
            AssistantEvent::Thinking { text: more } => self.answer().1.push_str(&more),
            AssistantEvent::ToolStarted { id, name, input } => {
                let result = None;
                self.items.push(Item::Tool(Tool {
                    id,
                    name,
                    input,
                    result,
                }));
            }
            AssistantEvent::ToolFinished { id, ok, output } => {
                let Some(ix) = self.finish(&id, ok, output) else {
                    return 0..0;
                };
                return ix..ix + 1;
            }
            AssistantEvent::Error { message } => self.items.push(Item::Error(message)),
            AssistantEvent::TurnFinished { .. } => {
                self.busy = false;
                for item in &mut self.items {
                    if let Item::Tool(tool) = item {
                        tool.result.get_or_insert((false, STOPPED.into()));
                    }
                }
                return 0..count;
            }
        }
        count.min(self.items.len() - 1)..self.items.len()
    }

    /// The text and the thinking of the answer that is being written.
    fn answer(&mut self) -> (&mut String, &mut String) {
        if !matches!(self.items.last(), Some(Item::Answer { .. })) {
            self.items.push(Item::Answer {
                text: String::new(),
                thinking: String::new(),
            });
        }
        match self.items.last_mut() {
            Some(Item::Answer { text, thinking }) => (text, thinking),
            _ => unreachable!("the last item is an answer"),
        }
    }

    /// Keeps what a tool gave. An id can come again in a later turn, so the last one counts.
    fn finish(&mut self, id: &str, ok: bool, output: String) -> Option<usize> {
        let mut items = self.items.iter_mut().enumerate().rev();
        items.find_map(|(ix, item)| match item {
            Item::Tool(tool) if tool.id == id => {
                tool.result = Some((ok, output.clone()));
                Some(ix)
            }
            _ => None,
        })
    }

    /// Reads the messages of a saved conversation, which are the Anthropic API's.
    pub fn read(messages: &[Value]) -> Self {
        let mut conversation = Self::default();
        for message in messages {
            let blocks = match &message["content"] {
                Value::Array(blocks) => blocks.clone(),
                Value::String(text) => vec![serde_json::json!({ "type": "text", "text": text })],
                _ => Vec::new(),
            };
            match message["role"].as_str() {
                Some("user") => conversation.read_user(&blocks),
                Some("assistant") => conversation.read_answer(&blocks),
                _ => {}
            }
        }
        conversation
    }

    fn read_user(&mut self, blocks: &[Value]) {
        let mut results = false;
        for block in blocks.iter().filter(|b| b["type"] == "tool_result") {
            results = true;
            let id = block["tool_use_id"].as_str().unwrap_or_default();
            let ok = !block["is_error"].as_bool().unwrap_or(false);
            self.finish(id, ok, result_text(&block["content"]));
        }
        // What the user typed is last. The editor's context before it does not show.
        let texts = blocks.iter().rev().filter(|b| b["type"] == "text");
        let typed = texts.filter_map(|b| b["text"].as_str()).next();
        if let Some(text) = typed.filter(|text| !results && !text.is_empty()) {
            self.items.push(Item::User(text.into()));
        }
    }

    fn read_answer(&mut self, blocks: &[Value]) {
        // An answer after another one is its own item.
        let mut answer = (String::new(), String::new());
        for block in blocks {
            let field = |name: &str| block[name].as_str().unwrap_or_default();
            match field("type") {
                "text" => answer.0.push_str(field("text")),
                "thinking" => answer.1.push_str(field("thinking")),
                "tool_use" => {
                    self.push_answer(std::mem::take(&mut answer));
                    let input = match &block["input"] {
                        Value::Null => "{}".into(),
                        input => input.to_string(),
                    };
                    self.items.push(Item::Tool(Tool {
                        id: field("id").into(),
                        name: field("name").into(),
                        input,
                        result: None,
                    }));
                }
                _ => {}
            }
        }
        self.push_answer(answer);
    }

    fn push_answer(&mut self, (text, thinking): (String, String)) {
        if !text.is_empty() || !thinking.is_empty() {
            self.items.push(Item::Answer { text, thinking });
        }
    }
}

/// The text of a tool's result: a string, or blocks of text.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect(),
        _ => String::new(),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}

impl Tool {
    /// The arguments on one line, cut short.
    pub fn summary(&self) -> String {
        let text = match serde_json::from_str(&self.input) {
            Ok(Value::Object(args)) => args.values().map(shown).collect::<Vec<_>>().join(" "),
            _ => self.input.clone(),
        };
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        line.chars().take(90).collect()
    }

    /// The arguments as people read them: one as itself, several on a line each with their names.
    pub fn arguments(&self) -> String {
        match serde_json::from_str(&self.input) {
            Ok(Value::Object(args)) if args.len() == 1 => args.values().map(shown).collect(),
            Ok(Value::Object(args)) => {
                let lines = args.iter().map(|(k, v)| format!("{k}: {}", shown(v)));
                lines.collect::<Vec<_>>().join("\n")
            }
            _ => self.input.clone(),
        }
    }
}

/// Whether a code block that names no language reads as Lisp: it starts with a form, a comment
/// or a prompt.
pub fn looks_like_lisp(code: &str) -> bool {
    let code = code.trim_start();
    let prompt = || {
        let line = code.lines().next()?;
        let name = line.split_once("> ")?.0;
        let part = |c: char| c.is_ascii_alphanumeric() || "_.+*/!%&$:-".contains(c);
        (name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(part))
            .then_some(())
    };
    let reader = code.strip_prefix('#');
    code.starts_with(['(', ';', '\'', '`'])
        || reader.is_some_and(|rest| rest.starts_with(['|', '\'', '(', '\\', ':', '+', '-']))
        || prompt().is_some()
}

/// How long ago a time was. Both are in seconds.
pub fn ago(then: u64, now: u64) -> String {
    let seconds = now.saturating_sub(then);
    let (count, unit) = match seconds {
        0..90 => return "just now".into(),
        90..3_600 => ((seconds + 30) / 60, "min"),
        3_600..86_400 => ((seconds + 1_800) / 3_600, "h"),
        86_400..172_800 => return "yesterday".into(),
        _ => (seconds / 86_400, "days"),
    };
    format!("{count} {unit} ago")
}

#[cfg(test)]
mod tests {
    use super::{AssistantEvent, Conversation, Item, STOPPED, Tool, ago, looks_like_lisp};
    use serde_json::json;

    fn text(text: &str) -> AssistantEvent {
        AssistantEvent::Text { text: text.into() }
    }

    fn started(id: &str) -> AssistantEvent {
        AssistantEvent::ToolStarted {
            id: id.into(),
            name: "eval".into(),
            input: r#"{"form":"(* 6 7)"}"#.into(),
        }
    }

    fn finished(id: &str, output: &str) -> AssistantEvent {
        AssistantEvent::ToolFinished {
            id: id.into(),
            ok: true,
            output: output.into(),
        }
    }

    fn result(item: &Item) -> Option<&str> {
        match item {
            Item::Tool(tool) => tool.result.as_ref().map(|r| r.1.as_str()),
            _ => None,
        }
    }

    #[test]
    fn a_turn_becomes_items_and_tells_which_changed() {
        let mut talk = Conversation::default();
        assert_eq!(talk.take(AssistantEvent::TurnStarted), 0..0);
        assert!(talk.busy);
        assert_eq!(talk.take(text("Six ")), 0..1);
        assert_eq!(talk.take(text("times")), 0..1);
        assert_eq!(talk.take(started("a")), 1..2);
        assert_eq!(talk.take(started("b")), 2..3);
        assert_eq!(talk.take(finished("a", "42")), 1..2);
        assert_eq!(talk.take(finished("none", "")), 0..0);
        assert_eq!(talk.take(text("Done")), 3..4);
        let stop_reason = "cancelled".into();
        assert_eq!(
            talk.take(AssistantEvent::TurnFinished { stop_reason }),
            0..4
        );
        assert!(!talk.busy);
        assert_eq!(result(&talk.items[1]), Some("42"));
        assert_eq!(result(&talk.items[2]), Some(STOPPED));
        let thinking = String::new();
        let answer = "Six times".into();
        assert_eq!(
            talk.items[0],
            Item::Answer {
                text: answer,
                thinking
            }
        );
    }

    #[test]
    fn an_id_that_comes_again_is_the_last_tools() {
        let mut talk = Conversation::default();
        for event in [
            started("a"),
            finished("a", "1"),
            started("a"),
            finished("a", "2"),
        ] {
            talk.take(event);
        }
        let results: Vec<_> = talk.items.iter().filter_map(result).collect();
        assert_eq!(results, ["1", "2"]);
    }

    #[test]
    fn a_saved_conversation_reads_as_it_was() {
        let messages = [
            json!({"role": "user", "content": [
                {"type": "text", "text": "<context>"}, {"type": "text", "text": "Six times seven?"}]}),
            json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "Easy."},
                {"type": "tool_use", "id": "a", "name": "eval", "input": {"form": "(* 6 7)"}}]}),
            json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "a", "content": [{"type": "text", "text": "42"}]}]}),
            json!({"role": "assistant", "content": "It is 42."}),
            json!({"role": "user", "content": 3}),
        ];
        let items = Conversation::read(&messages).items;
        assert_eq!(items.len(), 4);
        assert_eq!(items[0], Item::User("Six times seven?".into()));
        assert_eq!(result(&items[2]), Some("42"));
        assert!(matches!(&items[1], Item::Answer { thinking, .. } if thinking == "Easy."));
        assert!(matches!(&items[3], Item::Answer { text, .. } if text == "It is 42."));
    }

    #[test]
    fn arguments_read_as_people_write_them() {
        let tool = |input: &str| Tool {
            id: String::new(),
            name: String::new(),
            input: input.into(),
            result: None,
        };
        assert_eq!(tool(r#"{"form":"(f\n 1)"}"#).arguments(), "(f\n 1)");
        assert_eq!(tool(r#"{"form":"(f\n 1)"}"#).summary(), "(f 1)");
        assert_eq!(
            tool(r#"{"line":3,"path":"a"}"#).arguments(),
            "line: 3\npath: a"
        );
        assert_eq!(tool("not json").arguments(), "not json");
        assert_eq!(tool("{}").summary(), "");
    }

    #[test]
    fn code_without_a_language_is_lisp_when_it_starts_as_lisp() {
        for lisp in ["(car x)", "; note", "#'car", "CL-USER> (f)", "\n  'a"] {
            assert!(looks_like_lisp(lisp), "{lisp}");
        }
        for other in ["ls -l", "$ make", "#!/bin/sh", "a b> c", ""] {
            assert!(!looks_like_lisp(other), "{other}");
        }
    }

    #[test]
    fn times_are_in_words() {
        let now = 1_000_000;
        let shown = [0, 100, 7_200, 90_000, 400_000].map(|s| ago(now - s, now));
        assert_eq!(
            shown,
            [
                "just now",
                "2 min ago",
                "2 h ago",
                "yesterday",
                "4 days ago"
            ]
        );
        assert_eq!(ago(now + 5, now), "just now");
    }
}
