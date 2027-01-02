use super::keys::{Key, read};
use super::{Effect, Shared, View, Vim};
use crate::indent::Specs;
use crate::lisp::Dialect;

/// An editor without a window. `|` is the cursor in the texts here, on the character after it.
struct Editor {
    text: Vec<char>,
    cursor: usize,
    vim: Vim,
    shared: Shared,
    undo: Vec<(Vec<char>, usize)>,
    redo: Vec<(Vec<char>, usize)>,
    prompt: Option<String>,
    messages: Vec<String>,
    dialect: Option<Dialect>,
}

impl Editor {
    fn new(shown: &str) -> Self {
        let at = shown.chars().position(|c| c == '|').unwrap();
        let mut text: Vec<char> = shown.chars().collect();
        text.remove(at);
        Self {
            text,
            cursor: at,
            vim: Vim::default(),
            shared: Shared::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            prompt: None,
            messages: Vec::new(),
            dialect: Some(Dialect::CommonLisp),
        }
    }

    /// Returns false when a command failed.
    fn step(&mut self, key: Key, played: bool) -> bool {
        let specs = Specs::default();
        let mut view = View {
            text: self.text.clone(),
            cursor: self.cursor,
            dialect: self.dialect,
            specs: &specs,
            visible: 0..20,
            clipboard: None,
        };
        let inserting = self.vim.mode.inserts();
        let reply = if played {
            self.vim.play_key(key, &mut view, &mut self.shared)
        } else if let Some(line) = &mut self.prompt {
            match key {
                Key::Enter => {
                    let line = self.prompt.take().unwrap();
                    self.vim.answer(&line, &mut view, &mut self.shared)
                }
                Key::Char(c) => {
                    line.push(c);
                    return true;
                }
                _ => return true,
            }
        } else if let Some(reply) = self.vim.key(key, &mut view, &mut self.shared) {
            reply
        } else {
            let new = match key {
                Key::Char(c) => c,
                Key::Enter => '\n',
                Key::Backspace if self.cursor > 0 => {
                    self.text.remove(self.cursor - 1);
                    self.cursor -= 1;
                    self.vim.follow(self.cursor, 1, &[], true);
                    return true;
                }
                _ => return true,
            };
            self.text.insert(self.cursor, new);
            self.vim.follow(self.cursor, 0, &[new], true);
            self.cursor += 1;
            return true;
        };
        if view.text != self.text && !inserting {
            self.undo.push((self.text.clone(), self.cursor));
            self.redo.clear();
        }
        (self.text, self.cursor) = (view.text, view.cursor);
        for effect in reply.effects {
            match effect {
                Effect::Prompt(_, start) => self.prompt = Some(start),
                Effect::Message(message) => self.messages.push(message),
                Effect::Undo => {
                    if let Some(old) = self.undo.pop() {
                        self.redo.push((self.text.clone(), self.cursor));
                        (self.text, self.cursor) = old;
                    }
                }
                Effect::Redo => {
                    if let Some(new) = self.redo.pop() {
                        self.undo.push((self.text.clone(), self.cursor));
                        (self.text, self.cursor) = new;
                    }
                }
                Effect::Play(groups) if !played => {
                    for group in groups {
                        let _ = group.into_iter().all(|key| self.step(key, true));
                    }
                }
                _ => {}
            }
        }
        !reply.failed
    }

    fn keys(&mut self, keys: &str) -> &mut Self {
        for key in read(keys) {
            self.step(key, false);
        }
        self
    }

    fn selections(&self) -> Vec<std::ops::Range<usize>> {
        let specs = Specs::default();
        let view = View {
            text: self.text.clone(),
            cursor: self.cursor,
            dialect: None,
            specs: &specs,
            visible: 0..20,
            clipboard: None,
        };
        let selected = self.vim.selections(&view);
        selected.into_iter().map(|(range, _)| range).collect()
    }

    fn shown(&self) -> String {
        let mut text = self.text.clone();
        text.insert(self.cursor.min(text.len()), '|');
        text.into_iter().collect()
    }
}

#[track_caller]
fn check(cases: &[(&str, &str, &str)]) {
    for (from, keys, to) in cases {
        let shown = Editor::new(from).keys(keys).shown();
        assert_eq!(shown, *to, "{keys} on {from:?}");
    }
}

#[test]
fn a_symbol_is_one_word() {
    check(&[
        ("(list |rect-shape x)", "dw", "(list |x)"),
        ("(list |rect-shape x)", "cwy<Esc>", "(list |y x)"),
        ("|(list rect-shape)", "wwe", "(list rect-shap|e)"),
        ("(skip-|down x)", "ciego<Esc>", "(g|o x)"),
        ("(skip-|down x)", "ciwup<Esc>", "(skip-u|p x)"),
        ("(a (b |c) d)", "daf", "(a | d)"),
        ("(a (b |c) d)", "vafafd", "|"),
        ("(a |b c)", "dae", "(a |c)"),
        ("(a |b c)", "d)", "(a |)"),
        ("(f \"a |b\")", "di\"", "(f \"|\")"),
    ]);
}

#[test]
fn moves_parens() {
    check(&[
        ("|(a b) c", ">)", "|(a b c)"),
        ("(|a b) c", ">)", "(|a b c)"),
        ("(|a b c)", "<)", "(|a b) c"),
        ("a (|b)", "<(", "(a |b)"),
        ("(x (|a b))", "dsf", "(x |a b)"),
        ("(|a b)", ">Ic<Esc>", "(a b|c)"),
        ("(|a b)", "<Ic<Esc>", "(|ca b)"),
        ("(|a b) c d", ">).", "(|a b c d)"),
    ]);
}

#[test]
fn repeats_and_records() {
    check(&[
        ("|a b c d", "dw.", "|c d"),
        ("|one two", "cwx<Esc>w.", "x |x"),
        ("|a\nb\nc", "A;<Esc>j.j.", "a;\nb;\nc|;"),
        ("|ab", "3ix<Esc>", "xx|xab"),
        ("|abcdef", "vld.", "|ef"),
        ("|a\nb\nc\nd", "qqA!<Esc>jq@q@@", "a!\nb!\nc!\n|d"),
        ("|a\nb\nc\nd", "qqA!<Esc>jq9@q", "a!\nb!\nc!\nd|!"),
        ("|a b", "R12<Esc>", "1|2b"),
        ("|a a a a", "/a<CR>xn.", "a  | a"),
    ]);
}

#[test]
fn runs_ex_commands() {
    check(&[
        ("|a a\na a", ":s/a/b/<CR>", "|b a\na a"),
        ("|a a\na a", ":%s/a/b/g<CR>", "b b\n|b b"),
        (
            "|(foo bar)",
            ":s/\\(foo\\) \\(bar\\)/\\2 \\1/<CR>",
            "|(bar foo)",
        ),
        ("|foo", ":s/foo/\\u&-\\U&/<CR>", "|Foo-FOO"),
        ("|a\nb\nc\nd", ":2,3d<CR>", "a\n|d"),
        ("|a\nb\nc", ":3<CR>", "a\nb\n|c"),
        ("|a1\nb\na2\nc", ":g/a/d<CR>", "b\n|c"),
        ("|a1\nb\na2\nc", ":v/a/d<CR>", "a1\n|a2"),
        ("|c\na\nb", ":sort<CR>", "|a\nb\nc"),
        ("|a\nb", ":%norm A;<CR>", "a|;\nb;"),
        ("|a\nb\nc", "Vj:s/$/;/<CR>", "a;\n|b;\nc"),
    ]);
    let mut editor = Editor::new("|a");
    editor.keys(":nope<CR>/zz<CR>");
    assert_eq!(
        editor.messages,
        ["Not an editor command: nope", "Pattern not found: zz"]
    );
}

#[test]
fn a_symbol_search_finds_whole_symbols() {
    let mut editor = Editor::new("(|rect rect-shape my-rect rect)");
    editor.keys("*");
    assert_eq!(editor.shown(), "(rect rect-shape my-rect |rect)");
    assert_eq!(editor.shared.matches(&editor.text, 100).len(), 2);
    editor.keys(":noh<CR>");
    assert!(editor.shared.matches(&editor.text, 100).is_empty());
}

/// `cases.json` has what codemirror-vim, which the current app has, does with its Lisp words and
/// structural keys. Cases where it is not as Vim are not in there. `docs/gpui-migration.md` lists
/// the ones that people can notice.
#[test]
fn does_as_the_current_app() {
    #[derive(serde::Deserialize)]
    struct Recorded {
        texts: Vec<String>,
        cases: Vec<(usize, String, String, Place, Change)>,
    }
    type Change = Option<(usize, usize, String)>;
    #[derive(Debug, PartialEq, serde::Deserialize)]
    #[serde(untagged)]
    enum Place {
        Cursor(usize),
        Selected(Vec<(usize, usize)>),
    }
    let recorded: Recorded = serde_json::from_str(include_str!("cases.json")).unwrap();
    for (from, keys, mode, place, change) in recorded.cases {
        let from = &recorded.texts[from];
        let mut editor = Editor::new(from);
        let mut text = editor.text.clone();
        if let Some((start, end, new)) = change {
            text.splice(start..end, new.chars());
        }
        editor.keys(&keys);
        let name = editor.vim.mode.name();
        let shown = if name.starts_with("visual") {
            let selected = editor.selections();
            let mut selected: Vec<_> = selected.iter().map(|r| (r.start, r.end)).collect();
            selected.sort_unstable();
            Place::Selected(selected)
        } else {
            Place::Cursor(editor.cursor)
        };
        assert_eq!(editor.text, text, "{keys} on {from:?}");
        assert_eq!(shown, place, "{keys} on {from:?}");
        assert!(name.starts_with(&mode), "{keys} on {from:?}: {name}");
    }
}

/// A release build ends when Rust code panics.
#[test]
fn takes_any_keys() {
    let pieces = [
        "d",
        "c",
        "y",
        "w",
        "b",
        "e",
        "$",
        "0",
        "j",
        "k",
        "G",
        "gg",
        "v",
        "V",
        "<C-v>",
        "x",
        "p",
        "P",
        "u",
        ".",
        "i",
        "a",
        "o",
        "O",
        "A",
        "I",
        "<Esc>",
        "<CR>",
        "J",
        "~",
        ">",
        "<",
        "=",
        "f",
        "(",
        ")",
        "ie",
        "af",
        "iF",
        "ap",
        "is",
        "r",
        "%",
        "*",
        "n",
        "N",
        "gn",
        "gc",
        "gv",
        "/a<CR>",
        ":2,3d<CR>",
        ":%s/a/bb/g<CR>",
        ":%norm x<CR>",
        "q",
        "@",
        "3",
        "9",
        "\"",
        "R",
        "<BS>",
        "<C-a>",
        "<C-w>",
        "<C-r>",
        "<C-t>",
        "<C-o>",
        "<C-d>",
        "z",
        "t",
        "`",
        "'",
        "m",
        "a",
        "{",
        "}",
        "dsf",
        "I",
        "[(",
        "])",
        "]p",
        ":g/b/j<CR>",
        ":sort<CR>",
        ":pu<CR>",
        "S",
        "é",
    ];
    let mut seed = 7u32;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % n
    };
    for round in 0..3000 {
        let mut editor = Editor::new("(a (bb|\n  λé \"x) y\" 12) ; e\n\n) [c");
        if round % 5 == 0 {
            editor.dialect = None;
        }
        let mut keys = String::new();
        for _ in 0..25 {
            let piece = pieces[next(pieces.len())];
            keys.push_str(piece);
            editor.keys(piece);
            assert!(editor.cursor <= editor.text.len(), "{keys}");
            if editor.text.len() > 5000 {
                break;
            }
        }
        for range in editor.selections() {
            let inside = range.start <= range.end && range.end <= editor.text.len();
            assert!(inside, "{keys}");
        }
    }
}
