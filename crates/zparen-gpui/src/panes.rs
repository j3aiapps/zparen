//! Which files the window shows: in one pane, or in two side by side.

/// The files of one side, in the order of their tabs.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane<K> {
    pub files: Vec<K>,
    pub shown: Option<K>,
}

/// One or two panes. A second pane has at least one file. A file has one key in each pane.
#[derive(Debug, PartialEq)]
pub struct Panes<K> {
    panes: Vec<Pane<K>>,
    focused: usize,
}

impl<K: Copy + PartialEq> Pane<K> {
    fn empty() -> Self {
        Self {
            files: Vec::new(),
            shown: None,
        }
    }

    fn take(&mut self, key: K) {
        let Some(at) = self.files.iter().position(|k| *k == key) else {
            return;
        };
        self.files.remove(at);
        if self.shown == Some(key) {
            // The next tab, or the last one.
            self.shown = self.files.get(at).or(self.files.last()).copied();
        }
    }
}

impl<K: Copy + PartialEq> Panes<K> {
    pub fn new() -> Self {
        Self {
            panes: vec![Pane::empty()],
            focused: 0,
        }
    }

    pub fn all(&self) -> &[Pane<K>] {
        &self.panes
    }

    pub fn focused(&self) -> usize {
        self.focused
    }

    /// The file that commands act on.
    pub fn active(&self) -> Option<K> {
        self.panes[self.focused].shown
    }

    /// The pane that has the file.
    pub fn of(&self, key: K) -> Option<usize> {
        self.panes.iter().position(|p| p.files.contains(&key))
    }

    pub fn focus(&mut self, pane: usize) {
        if pane < self.panes.len() {
            self.focused = pane;
        }
    }

    /// Shows a file in the pane that has it, and focuses the pane.
    pub fn show(&mut self, key: K) {
        if let Some(pane) = self.of(key) {
            self.panes[pane].shown = Some(key);
            self.focused = pane;
        }
    }

    /// Puts a file, new or from another place, in a pane before the tab at `at`, or last. It
    /// shows there. The pane after the last one opens.
    pub fn put(&mut self, key: K, pane: usize, at: Option<usize>) {
        let pane = pane.min(self.panes.len());
        if pane == self.panes.len() {
            self.panes.push(Pane::empty());
        }
        let old = self.panes[pane].files.iter().position(|k| *k == key);
        // The tab's own place closes, which moves the ones after it.
        let at = at.map(|at| at - usize::from(old.is_some_and(|old| old < at)));
        for pane in &mut self.panes {
            pane.take(key);
        }
        let files = &mut self.panes[pane].files;
        files.insert(at.unwrap_or(files.len()).min(files.len()), key);
        self.panes[pane].shown = Some(key);
        self.settle(pane);
    }

    pub fn close(&mut self, key: K) {
        if let Some(pane) = self.of(key) {
            self.panes[pane].take(key);
            self.settle(self.focused);
        }
    }

    /// Closes a second pane that is empty, and an empty first one beside it.
    fn settle(&mut self, focused: usize) {
        self.focused = focused;
        if self.panes.len() > 1
            && let Some(empty) = self.panes.iter().position(|p| p.files.is_empty())
        {
            self.panes.remove(empty);
            self.focused = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Panes;

    /// The files of each pane, with a `*` after the one that shows, and `>` before the focused pane.
    fn drawn(panes: &Panes<char>) -> String {
        let draw = |(ix, pane): (usize, &super::Pane<char>)| {
            let mut text = String::from(if ix == panes.focused() { ">" } else { "" });
            for file in &pane.files {
                text.push(*file);
                if pane.shown == Some(*file) {
                    text.push('*');
                }
            }
            text
        };
        let all: Vec<_> = panes.all().iter().enumerate().map(draw).collect();
        all.join(" | ")
    }

    fn panes(left: &str, right: &str) -> Panes<char> {
        let mut panes = Panes::new();
        for key in left.chars() {
            panes.put(key, 0, None);
        }
        for key in right.chars() {
            panes.put(key, 1, None);
        }
        panes
    }

    #[test]
    fn the_next_tab_shows_when_one_closes() {
        let mut panes = panes("abc", "");
        panes.show('b');
        panes.close('b');
        assert_eq!(drawn(&panes), ">ac*");
        panes.close('c');
        assert_eq!(drawn(&panes), ">a*");
        panes.close('a');
        assert_eq!((drawn(&panes).as_str(), panes.active()), (">", None));
    }

    #[test]
    fn an_empty_pane_closes() {
        let mut both = panes("ab", "c");
        assert_eq!(drawn(&both), "ab* | >c*");
        both.close('c');
        assert_eq!(drawn(&both), ">ab*");
        let mut both = panes("a", "cd");
        both.close('a');
        assert_eq!(drawn(&both), ">cd*");
        // A file that closes in the other pane leaves the focus.
        let mut both = panes("ab", "c");
        both.close('a');
        assert_eq!(drawn(&both), "b* | >c*");
    }

    #[test]
    fn a_tab_goes_where_it_is_dropped() {
        let mut one = panes("abc", "");
        one.put('c', 0, Some(0));
        assert_eq!(drawn(&one), ">c*ab");
        one.put('c', 0, Some(2));
        assert_eq!(drawn(&one), ">ac*b");
        one.put('a', 1, None);
        assert_eq!(drawn(&one), "c*b | >a*");
        one.put('a', 0, Some(1));
        assert_eq!(drawn(&one), ">ca*b");
        // The only file cannot leave an empty pane behind.
        let mut one = panes("a", "");
        one.put('a', 1, None);
        assert_eq!(drawn(&one), ">a*");
    }

    #[test]
    fn focus_stays_on_a_pane_that_exists() {
        let mut both = panes("ab", "c");
        both.focus(0);
        both.focus(5);
        assert_eq!(both.active(), Some('b'));
        both.show('c');
        assert_eq!(both.focused(), 1);
    }
}
