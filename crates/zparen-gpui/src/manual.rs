//! A page of a manual, read from its HTML into blocks that the kit's text view can show:
//! the Common Lisp specs, and the manuals of Coalton, Racket and Chez Scheme.
//!
//! The kit lays out a whole HTML text at once and does not tell where an anchor is, so each
//! block here is a text of its own, and `anchors` says which block each anchor is in.

use html5ever::tendril::TendrilSink as _;
use html5ever::{Attribute, ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::cell::RefCell;
use std::collections::HashMap;
use url::Url;

/// The host of the specs' pages, which the core reads: `clhs://spec/pages/mapc.html`.
pub const SPEC: &str = "clhs://spec/";

/// The manuals that show in the panel. Other links open in the browser.
const MANUALS: [&str; 5] = [
    SPEC,
    "https://coalton-lang.github.io/",
    "https://docs.racket-lang.org/",
    "https://www.scheme.com/tspl4/",
    "https://cisco.github.io/ChezScheme/",
];

/// Deeper parts of a page are left out. The thread that reads it can have a small stack.
const DEEPEST: usize = 200;

pub fn is_manual(url: &Url) -> bool {
    MANUALS.iter().any(|start| url.as_str().starts_with(start))
}

pub struct Block {
    pub html: String,
    /// How many definitions it is in.
    pub indent: usize,
}

#[derive(Default)]
pub struct Page {
    pub blocks: Vec<Block>,
    anchors: HashMap<String, usize>,
}

impl Page {
    /// Reads a page. `url` is its address, for its links.
    pub fn read(html: &str, url: &Url) -> Self {
        let dom = parse_document(RcDom::default(), ParseOpts::default()).one(html);
        let mut reader = Reader {
            base: url.clone(),
            page: Page::default(),
            blocks: Vec::new(),
            text: String::new(),
            visible: false,
            indent: 0,
            quoted: false,
            in_code: false,
            in_cell: 0,
            depth: 0,
        };
        let main = |tag: &str, classes: &str| tag == "main" || has(classes, "maincolumn");
        let root = find(&dom.document, 0, &main).unwrap_or(dom.document.clone());
        reader.children(&root);
        reader.flush("p");
        reader.page.blocks = std::mem::take(&mut reader.blocks);
        reader.page
    }

    /// The block that a link to `fragment` goes to.
    pub fn anchor(&self, fragment: &str) -> Option<usize> {
        let plain = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
        let found = self.anchors.get(plain.as_ref());
        let block = *found.or_else(|| self.anchors.get(fragment))?;
        Some(block.min(self.blocks.len().checked_sub(1)?))
    }
}

struct Reader {
    base: Url,
    page: Page,
    blocks: Vec<Block>,
    /// The text of the block that is being read.
    text: String,
    /// Whether it has more than spaces.
    visible: bool,
    indent: usize,
    quoted: bool,
    in_code: bool,
    /// How many list items or table cells this is in. Their blocks are not blocks of the page.
    in_cell: usize,
    depth: usize,
}

impl Reader {
    fn children(&mut self, node: &Handle) {
        if self.depth >= DEEPEST {
            return;
        }
        self.depth += 1;
        for child in node.children.borrow().iter() {
            self.node(child);
        }
        self.depth -= 1;
    }

    /// Reads what is in `node` as a block with this tag.
    fn block(&mut self, node: &Handle, tag: &str) {
        self.flush("p");
        self.children(node);
        self.flush(tag);
    }

    fn push(&mut self, text: &str) {
        self.visible |= text.chars().any(|c| !c.is_whitespace());
        escape(text, &mut self.text);
    }

    /// Ends the block that is being read.
    fn flush(&mut self, tag: &str) {
        let text = std::mem::take(&mut self.text);
        if !std::mem::take(&mut self.visible) {
            return;
        }
        let text = text.trim();
        // The Scheme books write their examples as lines of inline code.
        let html = match code_lines(text).filter(|_| self.in_cell == 0) {
            Some(code) => format!("<pre>{code}</pre>"),
            None => format!("<{tag}>{text}</{tag}>"),
        };
        self.add(html);
    }

    fn add(&mut self, html: String) {
        // Two pieces of code side by side are one.
        let html = html.replace("</code><code>", "");
        // Inside a cell, the quote is around the blocks already.
        let html = if self.quoted && self.in_cell == 0 {
            format!("<blockquote>{html}</blockquote>")
        } else {
            html
        };
        let indent = self.indent;
        self.blocks.push(Block { html, indent });
    }

    /// Reads what is in `node` as inline text with `open` and `close` around it.
    fn inline(&mut self, node: &Handle, open: &str, close: &str) {
        self.text.push_str(open);
        self.children(node);
        // The kit drops a space at the end of a mark.
        let space = self.text.ends_with(' ') && self.text.pop().is_some();
        self.text.push_str(close);
        self.text.push_str(if space { " " } else { "" });
    }

    fn code(&mut self, node: &Handle, italic: bool) {
        let outer = std::mem::replace(&mut self.in_code, true);
        let (open, close) = match (outer, italic) {
            (false, false) => ("<code>", "</code>"),
            (false, true) => ("<code><i>", "</i></code>"),
            (true, false) => ("", ""),
            (true, true) => ("<i>", "</i>"),
        };
        self.inline(node, open, close);
        self.in_code = outer;
    }

    /// The blocks in a list item or a table cell.
    fn cell(&mut self, node: &Handle) -> Vec<String> {
        let blocks = std::mem::take(&mut self.blocks);
        let text = std::mem::take(&mut self.text);
        let visible = std::mem::take(&mut self.visible);
        // Its anchors go to the block of the page that it will be in.
        let anchors = std::mem::take(&mut self.page.anchors);
        self.in_cell += 1;
        self.children(node);
        self.flush("p");
        self.in_cell -= 1;
        let found = std::mem::replace(&mut self.page.anchors, anchors);
        for anchor in found.into_keys() {
            self.page.anchors.entry(anchor).or_insert(blocks.len());
        }
        self.text = text;
        self.visible = visible;
        let read = std::mem::replace(&mut self.blocks, blocks);
        read.into_iter().map(|block| block.html).collect()
    }

    fn node(&mut self, node: &Handle) {
        let (name, attrs) = match &node.data {
            NodeData::Text { contents } => return self.push(&contents.borrow()),
            NodeData::Element { name, attrs, .. } => (name.local.to_string(), attrs),
            _ => return self.children(node),
        };
        let classes = attribute(attrs, "class").unwrap_or_default();
        let is = |class: &str| has(&classes, class);
        if is("heading-anchor") || is("heading-source") || is("navsettop") || is("navsetbottom") {
            return;
        }
        let anchor = attribute(attrs, "id");
        let named = (name == "a").then(|| attribute(attrs, "name")).flatten();
        for anchor in [anchor, named].into_iter().flatten() {
            let block = self.blocks.len();
            self.page.anchors.entry(anchor).or_insert(block);
        }
        match name.as_str() {
            "head" | "script" | "style" | "noscript" | "svg" | "nav" | "header" | "footer"
            | "form" | "input" | "button" | "aside" | "hr" => {}
            "div" if is("nav") => self.neighbors(node),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.block(node, &name),
            "dt" => {
                self.flush("p");
                self.inline(node, "<b>", "</b>");
                self.flush("p");
            }
            "dd" | "blockquote" => {
                // Racket puts its examples and its boxes in block quotes.
                let quote = name == "blockquote" && classes.is_empty();
                let indent = usize::from(!quote && !is("SubFlow"));
                self.flush("p");
                let outer = std::mem::replace(&mut self.quoted, quote);
                self.indent += indent;
                self.children(node);
                self.flush("p");
                self.indent -= indent;
                self.quoted = outer;
            }
            "pre" => self.example(&text_of(node)),
            "ul" | "ol" => self.list(node, &name),
            "table" => self.table(node, &classes),
            "br" => self.text.push_str("<br>"),
            "img" => self.image(attrs),
            "a" => self.link(node, attribute(attrs, "href")),
            "code" | "tt" | "kbd" | "samp" => self.code(node, false),
            "b" | "strong" => self.inline(node, "<b>", "</b>"),
            "i" | "em" | "var" | "cite" | "dfn" => self.inline(node, "<i>", "</i>"),
            "sup" | "sub" | "u" => {
                self.inline(node, &format!("<{name}>"), &format!("</{name}>"));
            }
            "span" if is("RktVar") => self.code(node, true),
            "span" if is("cmtt") || is("stt") || is("hspace") => self.code(node, false),
            "span" if classes.split_whitespace().any(|c| c.starts_with("Rkt")) => {
                self.code(node, false)
            }
            "span" if is("cmssi") => self.inline(node, "<i>", "</i>"),
            "span" | "font" | "small" | "big" | "label" | "wbr" | "q" | "abbr" | "graphic" => {
                self.children(node)
            }
            _ => self.block(node, "p"),
        }
    }

    /// The Community Spec's links to the entry before, the chapter, and the entry after.
    fn neighbors(&mut self, node: &Handle) {
        self.flush("p");
        for child in node.children.borrow().iter() {
            let NodeData::Element { attrs, .. } = &child.data else {
                continue;
            };
            let classes = attribute(attrs, "class").unwrap_or_default();
            if has(&classes, "disabled") {
                continue;
            }
            let label = words(&text_of(child));
            let (before, after) = match () {
                _ if has(&classes, "nav__prev") => ("← ", ""),
                _ if has(&classes, "nav__next") => ("", " →"),
                _ => ("↑ ", ""),
            };
            if let Some(url) = attribute(attrs, "href").and_then(|href| self.base.join(&href).ok())
            {
                if self.visible {
                    self.text.push_str("&nbsp; · &nbsp;");
                }
                self.open_link(&url);
                self.push(&format!("{before}{label}{after}"));
                self.text.push_str("</a>");
            }
        }
        self.flush("p");
    }

    fn open_link(&mut self, url: &Url) {
        self.text.push_str("<a href=\"");
        escape(url.as_str(), &mut self.text);
        self.text.push_str("\">");
    }

    fn link(&mut self, node: &Handle, href: Option<String>) {
        match href.and_then(|href| self.base.join(&href).ok()) {
            Some(url) => {
                self.open_link(&url);
                self.children(node);
                self.text.push_str("</a>");
            }
            None => self.children(node),
        }
    }

    fn image(&mut self, attrs: &RefCell<Vec<Attribute>>) {
        let source = attribute(attrs, "src").unwrap_or_default();
        let alt = attribute(attrs, "alt").unwrap_or_default();
        if source.ends_with("/0.gif") {
            // The Scheme books have this image for "evaluates to".
            self.push("⇒");
        } else if source.contains("ghost") {
            // Empty space in them.
        } else if !alt.is_empty() && !alt.starts_with('<') {
            self.push(&alt);
        } else if let Ok(url) = self.base.join(&source) {
            self.open_link(&url);
            self.push("[image]");
            self.text.push_str("</a>");
        }
    }

    fn example(&mut self, text: &str) {
        self.flush("p");
        let text = text.replace('\u{a0}', " ");
        let text = text.trim_matches('\n').trim_end();
        if !text.is_empty() {
            let mut html = String::new();
            escape(text, &mut html);
            self.add(format!("<pre>{html}</pre>"));
        }
    }

    fn list(&mut self, node: &Handle, tag: &str) {
        self.flush("p");
        let mut items = String::new();
        for child in node.children.borrow().iter() {
            let NodeData::Element { attrs, .. } = &child.data else {
                continue;
            };
            if let Some(id) = attribute(attrs, "id") {
                let block = self.blocks.len();
                self.page.anchors.entry(id).or_insert(block);
            }
            let item = self.cell(child);
            if !item.is_empty() {
                items.push_str(&format!("<li>{}</li>", item.concat()));
            }
        }
        if !items.is_empty() {
            self.add(format!("<{tag}>{items}</{tag}>"));
        }
    }

    fn table(&mut self, node: &Handle, classes: &str) {
        if has(classes, "RktBlk") {
            return self.example(&code_of(node));
        }
        let rows = rows(node);
        if has(classes, "specgrammar") {
            return self.example(&columns(&rows));
        }
        self.flush("p");
        let one_column = rows.iter().all(|cells| cells.len() < 2);
        let heading = |tag: &str, _: &str| tag.len() == 2 && tag.starts_with('h');
        let titled = find(node, 0, &|tag, c| tag != "hr" && heading(tag, c)).is_some();
        // A table that is there for the layout: a box of Racket's, or the title of an entry.
        if one_column || titled || self.in_cell > 0 || has(classes, "boxed") {
            for cells in rows {
                for cell in cells {
                    self.children(&cell);
                    self.push(" ");
                }
                self.flush("p");
            }
            return;
        }
        let mut html = String::new();
        for cells in rows {
            html.push_str("<tr>");
            for cell in cells {
                let blocks = self.cell(&cell);
                let blocks: Vec<&str> = blocks.iter().map(|b| inside(b)).collect();
                html.push_str(&format!("<td>{}</td>", blocks.join("<br>")));
            }
            html.push_str("</tr>");
        }
        if !html.is_empty() {
            self.add(format!("<table>{html}</table>"));
        }
    }
}

/// The code in a paragraph that is nothing but lines of it, without its marks.
fn code_lines(html: &str) -> Option<String> {
    let code = html.strip_prefix("<code>")?.strip_suffix("</code>")?;
    if code.contains("</code>") || !code.contains("<br>") {
        return None;
    }
    // A line of the page's source is not a line of the example.
    let lines = code.split("<br>").map(|line| {
        let mut text = String::new();
        let mut rest = line.trim_start_matches('\n');
        while let Some((before, tag)) = rest.split_once('<') {
            text.push_str(before);
            rest = tag.split_once('>').map_or("", |(_, after)| after);
        }
        text.push_str(rest);
        text.replace('\n', " ").replace("&nbsp;", " ")
    });
    let lines: Vec<String> = lines.collect();
    Some(lines.join("\n").trim_end().to_string())
}

/// The rows of a table as lines of text, with the cells of a column under each other.
fn columns(rows: &[Vec<Handle>]) -> String {
    let cell = |cell: &Handle| text_of(cell).replace(['\n', '\u{a0}'], " ");
    let rows = rows.iter().map(|row| row.iter().map(cell).collect());
    let rows: Vec<Vec<String>> = rows.collect();
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |ix| {
        let cells = rows.iter().filter_map(|row| row.get(ix));
        cells
            .map(|cell: &String| cell.chars().count())
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..count).map(width).collect();
    let line = |row: &Vec<String>| {
        let cells = row.iter().zip(&widths);
        let line: String = cells
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        line.trim_end().to_string()
    };
    rows.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// What is in a paragraph. A cell of the kit's tables has no blocks.
fn inside(block: &str) -> &str {
    let inner = block
        .strip_prefix("<p>")
        .and_then(|b| b.strip_suffix("</p>"));
    inner.unwrap_or(block)
}

fn has(classes: &str, class: &str) -> bool {
    classes.split_whitespace().any(|c| c == class)
}

fn attribute(attrs: &RefCell<Vec<Attribute>>, name: &str) -> Option<String> {
    let attrs = attrs.borrow();
    let found = attrs.iter().find(|a| &*a.name.local == name)?;
    Some(found.value.to_string()).filter(|value| !value.is_empty())
}

/// The first element, from the top, whose tag and classes `is` takes.
fn find(node: &Handle, depth: usize, is: &dyn Fn(&str, &str) -> bool) -> Option<Handle> {
    if let NodeData::Element { name, attrs, .. } = &node.data
        && is(&name.local, &attribute(attrs, "class").unwrap_or_default())
    {
        return Some(node.clone());
    }
    if depth >= DEEPEST {
        return None;
    }
    let children = node.children.borrow();
    children.iter().find_map(|child| find(child, depth + 1, is))
}

fn tag_of(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

/// The cells of a table's own rows.
fn rows(table: &Handle) -> Vec<Vec<Handle>> {
    let mut rows = Vec::new();
    for part in table.children.borrow().iter() {
        let children = part.children.borrow();
        let found = match tag_of(part) {
            "tr" => vec![part.clone()],
            "tbody" | "thead" | "tfoot" => children.iter().cloned().collect(),
            _ => continue,
        };
        for row in found.iter().filter(|row| tag_of(row) == "tr") {
            let cells = row.children.borrow();
            let cells = cells.iter().filter(|c| matches!(tag_of(c), "td" | "th"));
            rows.push(cells.cloned().collect());
        }
    }
    rows
}

fn text_of(node: &Handle) -> String {
    let mut text = String::new();
    read_text(node, 0, false, &mut text);
    text
}

/// The text of code that is a table with a row for each line.
fn code_of(node: &Handle) -> String {
    let mut text = String::new();
    read_text(node, 0, true, &mut text);
    text
}

fn read_text(node: &Handle, depth: usize, lines: bool, text: &mut String) {
    if let NodeData::Text { contents } = &node.data {
        text.push_str(&contents.borrow());
    }
    if tag_of(node) == "br" {
        text.push('\n');
    }
    if depth < DEEPEST {
        let table = lines && matches!(tag_of(node), "table" | "tbody" | "tr");
        for child in node.children.borrow().iter() {
            // Between the cells of a table there is only the page's own layout.
            if !(table && matches!(child.data, NodeData::Text { .. })) {
                read_text(child, depth + 1, lines, text);
            }
        }
    }
    if lines && matches!(tag_of(node), "tr" | "p") && !text.ends_with('\n') {
        text.push('\n');
    }
}

/// The text on one line.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn escape(text: &str, html: &mut String) {
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\u{a0}' => html.push_str("&nbsp;"),
            c => html.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, SPEC, is_manual};
    use url::Url;

    fn read(html: &str) -> Page {
        Page::read(
            html,
            &Url::parse(SPEC).unwrap().join("pages/mapc.html").unwrap(),
        )
    }

    /// The blocks, with two spaces before each for an indent.
    fn shown(page: &Page) -> Vec<String> {
        let blocks = page.blocks.iter();
        let shown = blocks.map(|b| format!("{}{}", "  ".repeat(b.indent), b.html));
        shown.collect()
    }

    fn blocks(html: &str) -> String {
        shown(&read(html)).join("\n")
    }

    #[test]
    fn text_becomes_blocks_and_links_get_their_address() {
        let html = r#"<head><title>mapc
            (CLCS)</title></head><body><script>x</script><div><b>One </b>two<p>Three
            <a href="Glossary.html#list">list</a> &lt;4</div><hr><h4>Five</h4>"#;
        let blocks = shown(&read(html));
        assert_eq!(blocks[0], "<p><b>One</b> two</p>");
        assert!(
            blocks[1]
                .contains(r#"<a href="clhs://spec/pages/Glossary.html#list">list</a> &lt;4</p>"#)
        );
        assert_eq!(blocks[2], "<h4>Five</h4>");
    }

    #[test]
    fn an_anchor_goes_to_its_block() {
        let html = r#"<p>a</p><dl><dt id="one">One</dt><dd>first <p>more</dd>
            <dt id="a b">Two</dt><dd>x<ul><li>y<li id="in">z</ul></dd></dl><a name="end"></a>"#;
        let page = read(html);
        let blocks = shown(&page);
        assert_eq!(blocks[1], "<p><b>One</b></p>");
        assert_eq!(blocks[3], "  <p>more</p>");
        assert_eq!(page.anchor("one"), Some(1));
        assert_eq!(page.anchor("a%20b"), Some(4));
        assert_eq!(blocks[6], "  <ul><li><p>y</p></li><li><p>z</p></li></ul>");
        assert_eq!(page.anchor("in"), Some(6));
        // It is after the last block.
        assert_eq!(page.anchor("end"), Some(6));
        assert_eq!(page.anchor("none"), None);
        assert_eq!(read("").anchor("none"), None);
    }

    #[test]
    fn tables_of_code_and_of_layout_are_not_tables() {
        let code = r#"<table class="RktBlk"><tr><td>(f&nbsp;<a href="x">x</a></td></tr>
            <tr><td>&nbsp;y)</td></tr></table>"#;
        assert_eq!(blocks(code), "<pre>(f x\n y)</pre>");
        assert_eq!(
            blocks("<table><tr><td>a<tr><td>b</table>"),
            "<p>a</p>\n<p>b</p>"
        );
        assert_eq!(
            blocks("<table><tr><td><h1>mapc</h1><td><i>Function</i></table>"),
            "<h1>mapc</h1>\n<p><i>Function</i></p>"
        );
        assert_eq!(
            blocks("<table><tr><td>a<td><p>b<p>c</table>"),
            "<table><tr><td>a</td><td>b<br>c</td></tr></table>"
        );
    }

    #[test]
    fn code_is_marked_once() {
        let html = r#"<span class="RktPn">(</span><tt>a <code>b</code></tt>
            <pre>
 (car  x)
 </pre>"#;
        assert_eq!(
            blocks(html),
            "<p><code>(a b</code></p>\n<pre> (car  x)</pre>"
        );
    }

    #[test]
    fn lines_of_inline_code_are_an_example() {
        let html = "<p><tt>(f <i>x</i>)<br>\n&nbsp;&nbsp;&lt;y</tt><p><tt>a</tt> b<br><tt>c</tt>";
        assert_eq!(
            blocks(html),
            "<pre>(f x)\n  &lt;y</pre>\n<p><code>a</code> b<br><code>c</code></p>"
        );
    }

    #[test]
    fn a_grammar_keeps_its_columns() {
        let html = r#"<table class="specgrammar"><tr><td>head</td><td>&nbsp;=&nbsp;</td><td>id</td></tr>
            <tr><td></td><td>&nbsp;|&nbsp;</td><td>(head args)</td></tr></table>"#;
        assert_eq!(blocks(html), "<pre>head = id\n     | (head args)</pre>");
    }

    #[test]
    fn only_manuals_show_in_the_panel() {
        let is = |url| is_manual(&Url::parse(url).unwrap());
        assert!(is("https://docs.racket-lang.org/reference/pairs.html#x"));
        assert!(is("clhs://spec/nova/f_mapc"));
        assert!(!is("https://docs.racket-lang.org.example.com/"));
        assert!(!is("https://github.com/"));
    }

    #[test]
    fn a_deep_page_does_no_harm() {
        let page = read(&format!("<p>a</p>{}deep", "<div><b>".repeat(1_000)));
        assert_eq!(shown(&page)[0], "<p>a</p>");
    }

    /// Prints a page as blocks: `PAGE=file.html URL=https://… cargo test prints_a_page -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn prints_a_page() {
        let html = std::fs::read(std::env::var("PAGE").unwrap()).unwrap();
        let url = Url::parse(&std::env::var("URL").unwrap()).unwrap();
        let start = std::time::Instant::now();
        let page = Page::read(&String::from_utf8_lossy(&html), &url);
        println!("{} blocks in {:?}", page.blocks.len(), start.elapsed());
        for block in shown(&page) {
            println!("{block}");
        }
    }
}
