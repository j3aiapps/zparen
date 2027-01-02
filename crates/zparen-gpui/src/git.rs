//! What changed in a text since the last commit.

use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};
use std::collections::BTreeMap;
use std::ops::Range;
use std::time::{Duration, Instant};

/// How long to look for the shortest difference. After that a longer one does.
const PATIENCE: Duration = Duration::from_millis(80);
/// The most bytes of a change whose words are compared.
const MOST: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Added,
    Changed,
    /// Lines were deleted above this one.
    Deleted,
}

/// Lines that differ.
#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    /// The lines in the commit.
    pub old: Range<usize>,
    /// The lines now.
    pub new: Range<usize>,
    /// The bytes that differ in lines that were replaced, in each of the two texts.
    pub words: Vec<(Range<usize>, Range<usize>)>,
    /// Whether enough stayed the same for `words` to help a reader.
    pub alike: bool,
}

/// The bytes where each line starts, and one past the end.
fn starts(text: &str) -> Vec<usize> {
    let ends = text.split('\n').scan(0, |at, line| {
        *at += line.len() + 1;
        Some(*at)
    });
    std::iter::once(0).chain(ends).collect()
}

/// The names, and each other character, of a piece of text, with their bytes.
fn words(text: &str, from: usize) -> (Vec<&str>, Vec<usize>) {
    let in_word = |c: char| !c.is_whitespace() && !"()[]\"';`,".contains(c);
    let (mut parts, mut places) = (Vec::new(), Vec::new());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let len = match rest.find(|c| !in_word(c)) {
            Some(0) => first.len_utf8(),
            Some(end) => end,
            None => rest.len(),
        };
        places.push(from + text.len() - rest.len());
        let (part, more) = rest.split_at(len);
        parts.push(part);
        rest = more;
    }
    places.push(from + text.len());
    (parts, places)
}

pub fn compare(old: &str, new: &str) -> Vec<Chunk> {
    if old == new {
        return Vec::new();
    }
    let deadline = Some(Instant::now() + PATIENCE);
    let (old_starts, new_starts) = (starts(old), starts(new));
    let old_lines: Vec<&str> = old.split('\n').collect();
    let new_lines: Vec<&str> = new.split('\n').collect();
    let ops = capture_diff_slices_deadline(Algorithm::Myers, &old_lines, &new_lines, deadline);
    let changes = ops.iter().filter(|op| !matches!(op, DiffOp::Equal { .. }));
    changes
        .map(|op| {
            let mut chunk = Chunk {
                old: op.old_range(),
                new: op.new_range(),
                words: Vec::new(),
                alike: false,
            };
            if chunk.old.is_empty() || chunk.new.is_empty() {
                return chunk;
            }
            // Without the last line's newline.
            let a = old_starts[chunk.old.start]..old_starts[chunk.old.end] - 1;
            let b = new_starts[chunk.new.start]..new_starts[chunk.new.end] - 1;
            let most = a.len().max(b.len());
            if most > MOST {
                return chunk;
            }
            let (old_words, old_at) = words(&old[a.clone()], a.start);
            let (new_words, new_at) = words(&new[b.clone()], b.start);
            let ops =
                capture_diff_slices_deadline(Algorithm::Myers, &old_words, &new_words, deadline);
            let mut same = 0;
            for op in ops {
                let (x, y) = (op.old_range(), op.new_range());
                let (x, y) = (
                    old_at[x.start]..old_at[x.end],
                    new_at[y.start]..new_at[y.end],
                );
                if matches!(op, DiffOp::Equal { .. }) {
                    same += old[x].chars().filter(|c| c.is_alphanumeric()).count();
                } else {
                    chunk.words.push((x, y));
                }
            }
            let letters = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).count();
            chunk.alike = same * 2 >= letters(&old[a]).min(letters(&new[b])).max(1);
            chunk
        })
        .collect()
}

/// The parts of `range` to color as different: in each line, without the blanks at its ends.
pub fn visible(text: &str, range: &Range<usize>) -> Vec<Range<usize>> {
    let mut start = range.start;
    let mut parts = Vec::new();
    for line in text[range.clone()].split('\n') {
        let word = line.trim();
        if !word.is_empty() {
            let from = start + line.len() - line.trim_start().len();
            parts.push(from..from + word.len());
        }
        start += line.len() + 1;
    }
    parts
}

/// How each changed line of the text now differs.
pub fn marks(chunks: &[Chunk], new: &str) -> BTreeMap<usize, Mark> {
    let starts = starts(new);
    let last = starts.len() - 2;
    let line_of = |at: usize| (starts.partition_point(|s| *s <= at) - 1).min(last);
    let mut marks = BTreeMap::new();
    for chunk in chunks {
        if chunk.new.is_empty() {
            marks.insert(chunk.new.start.min(last), Mark::Deleted);
            continue;
        }
        if chunk.words.is_empty() {
            let mark = if chunk.old.is_empty() {
                Mark::Added
            } else {
                Mark::Changed
            };
            marks.extend(chunk.new.clone().map(|line| (line, mark)));
            continue;
        }
        for (gone, put) in &chunk.words {
            let (mut from, mut to) = (put.start, put.end);
            if gone.is_empty() {
                // A line put in after another starts with the other's newline.
                if new[from..].starts_with('\n') {
                    from += 1;
                }
                if to > from && new[..to].ends_with('\n') {
                    to -= 1;
                }
            }
            if to < from {
                continue;
            }
            for line in line_of(from)..=line_of(to) {
                // Text put in a line that was there changes it. A line that is all new is added.
                let end = starts[line + 1] - 1;
                let whole = gone.is_empty() && from <= starts[line] && to >= end;
                let mark = marks.entry(line).or_insert(Mark::Added);
                if !whole {
                    *mark = Mark::Changed;
                }
            }
        }
    }
    marks
}

/// The text now with the lines of one chunk as they were in the commit.
pub fn revert(old: &str, new: &str, chunk: &Chunk) -> String {
    let old: Vec<&str> = old.split('\n').collect();
    let new: Vec<&str> = new.split('\n').collect();
    let back = old.get(chunk.old.clone()).unwrap_or_default();
    let before = new.get(..chunk.new.start).unwrap_or(&new);
    let after = new.get(chunk.new.end..).unwrap_or_default();
    [before, back, after].concat().join("\n")
}

#[cfg(test)]
mod tests {
    use super::Mark::{Added, Changed, Deleted};
    use super::{Mark, compare, marks, revert};

    /// The marks by line, from 1.
    fn at(old: &str, new: &str) -> Vec<(usize, Mark)> {
        let marks = marks(&compare(old, new), new);
        marks
            .into_iter()
            .map(|(line, mark)| (line + 1, mark))
            .collect()
    }

    #[test]
    fn marks_added_changed_and_deleted_lines() {
        let old = "(a)\n(b)\n(c)\n(d)\n";
        assert_eq!(at(old, "(a)\n(new)\n(b)\n(c)\n(d)\n"), [(2, Added)]);
        assert_eq!(at(old, "(a)\n(B)\n(c)\n(d)\n"), [(2, Changed)]);
        assert_eq!(at(old, "(a)\n(c)\n(d)\n"), [(2, Deleted)]);
        assert_eq!(at(old, old), []);
        assert_eq!(at(old, ""), [(1, Deleted)]);
        assert_eq!(at("(a)\n(b)", "(a)"), [(1, Deleted)]);
    }

    #[test]
    fn marks_only_the_new_line_after_the_last() {
        assert_eq!(at("(a)\n(b)\n", "(a)\n(b)\n\n(c)"), [(4, Added)]);
    }

    #[test]
    fn text_put_in_a_line_changes_it() {
        assert_eq!(at("(f x)\n", "(f x \"y\")\n"), [(1, Changed)]);
        assert_eq!(at("(é)\nz", "(é b)\nc\nz"), [(1, Changed), (2, Added)]);
    }

    #[test]
    fn words_say_what_differs_in_a_line() {
        let (old, new) = ("(let ((é 1)) é)", "(let ((é 22)) é)");
        let chunks = compare(old, new);
        let words: Vec<_> = chunks[0]
            .words
            .iter()
            .map(|(a, b)| (&old[a.clone()], &new[b.clone()]))
            .collect();
        assert_eq!(words, [("1", "22")]);
        assert!(chunks[0].alike);
        assert!(!compare("(defun f (x) x)", "(print 1 2)")[0].alike);
    }

    #[test]
    fn blanks_at_the_ends_of_lines_are_not_colored() {
        let text = "a  é\n\n  (b c) \nd";
        let parts = super::visible(text, &(1..text.len()));
        let parts: Vec<_> = parts.into_iter().map(|part| &text[part]).collect();
        assert_eq!(parts, ["é", "(b c)", "d"]);
        assert!(super::visible(" ", &(0..1)).is_empty());
    }

    #[test]
    fn reverting_every_chunk_gives_the_commit() {
        let texts = [
            "",
            "\n",
            "(a)",
            "(a)\n",
            "(a)\n(b)\n(c)",
            "(b)\n\n(c)\n",
            "é\r\n(a b)\n\n\n",
            "(c)\n(a)",
        ];
        for old in texts {
            for new in texts {
                let mut text = new.to_string();
                while let Some(chunk) = compare(old, &text).first() {
                    marks(std::slice::from_ref(chunk), &text);
                    text = revert(old, &text, chunk);
                }
                assert_eq!(text, old);
            }
        }
    }
}
