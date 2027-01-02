//! A Markdown file as it reads.

use crate::colors;
use crate::lisp::{self, Dialect};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::text::{MarkdownExtensions, MarkdownNode, TextView, markdown_ast::Node};
use gpui_kit::*;
use std::path::{Component, Path, PathBuf};

pub fn is_markdown(path: &Path) -> bool {
    let kind = path.extension().and_then(|x| x.to_str());
    kind.is_some_and(|x| ["md", "markdown"].iter().any(|m| x.eq_ignore_ascii_case(m)))
}

/// The language that a code fence names.
pub fn fenced(name: &str) -> Option<Dialect> {
    Some(match name.to_lowercase().as_str() {
        "lisp" | "common-lisp" | "commonlisp" | "cl" | "coalton" => Dialect::CommonLisp,
        "scheme" | "chez" => Dialect::Scheme,
        "racket" => Dialect::Racket,
        _ => return None,
    })
}

/// Where a link in a file leads.
#[derive(Debug, PartialEq)]
pub enum Target {
    Web,
    File(PathBuf),
    Nowhere,
}

pub fn target(from: &Path, link: &str) -> Target {
    let scheme = link.split_once(':').map(|(scheme, _)| scheme);
    let scheme = scheme.filter(|s| {
        let rest = |c: char| c.is_ascii_alphanumeric() || "+.-".contains(c);
        s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(rest)
    });
    if let Some(scheme) = scheme {
        let web = ["http", "https", "mailto"];
        let web = web.iter().any(|w| scheme.eq_ignore_ascii_case(w));
        return if web { Target::Web } else { Target::Nowhere };
    }
    let file = link.split('#').next().unwrap_or_default();
    if file.is_empty() {
        return Target::Nowhere;
    }
    let mut path = from.parent().unwrap_or(from).to_path_buf();
    for part in Path::new(&decoded(file)).components() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            Component::Normal(name) => path.push(name),
            _ => {}
        }
    }
    Target::File(path)
}

/// Text with its `%20` and the like as characters.
fn decoded(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((first, more)) = rest.split_first() {
        let code = more.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|c| std::str::from_utf8(c).ok());
        match code.and_then(|c| u8::from_str_radix(c, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &more[2..];
            }
            None => {
                bytes.push(*first);
                rest = more;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.into())
}

/// The text of a Markdown file, rendered. HTML in it shows as it is written.
pub fn render(
    id: impl Into<ElementId>,
    text: String,
    follow: impl Fn(&SharedString, &mut Window, &mut App) + Send + Sync + 'static,
) -> TextView {
    let extensions = MarkdownExtensions::default()
        .raw_html(false)
        .block_parser(|node, _| {
            let Node::Code(code) = node else { return None };
            let dialect = fenced(code.lang.as_deref()?)?;
            let text = SharedString::from(code.value.clone());
            Some(MarkdownNode::new("lisp", dialect).text(text))
        })
        .block_renderer("lisp", |node, _, cx| {
            let dialect = node.data::<Dialect>().copied();
            code(node.as_text(), dialect, cx)
        });
    TextView::markdown(id, text)
        .markdown_extensions(extensions)
        .selectable(true)
        .on_link_click(move |link, _, window, cx| follow(link, window, cx))
}

/// A block of code. Lisp has its colors.
pub fn code(text: &str, dialect: Option<Dialect>, cx: &App) -> impl IntoElement + use<> {
    let syntax = colors::syntax(cx);
    let theme = cx.theme();
    let reading = dialect.map(|dialect| lisp::read(dialect, text));
    let tokens = reading.iter().flat_map(|reading| &reading.tokens);
    let tokens = tokens.map(|t| (t.range.clone(), syntax.color(t.kind)));
    let runs = colors::covering(&(0..text.len()), tokens);
    div()
        .id("code")
        .my_2()
        .px_3()
        .py_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.4))
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size)
        .overflow_x_scroll()
        .child(StyledText::new(text.to_string()).with_highlights(runs))
}

#[cfg(test)]
mod tests {
    use super::{Target, is_markdown, target};
    use std::path::Path;

    #[test]
    fn links_go_to_the_web_or_to_files_beside() {
        let to = |link: &str| target(Path::new("/p/docs/a.md"), link);
        let file = |path: &str| Target::File(path.into());
        assert_eq!(to("https://a.b/c"), Target::Web);
        assert_eq!(to("mailto:a@b"), Target::Web);
        assert_eq!(to("javascript:x"), Target::Nowhere);
        assert_eq!(to("file:///etc"), Target::Nowhere);
        assert_eq!(to("#part"), Target::Nowhere);
        assert_eq!(to("../src/x.lisp#L2"), file("/p/src/x.lisp"));
        assert_eq!(to("./b%20c.md"), file("/p/docs/b c.md"));
        assert_eq!(to("50%.md"), file("/p/docs/50%.md"));
        assert_eq!(to("%é"), file("/p/docs/%é"));
    }

    #[test]
    fn markdown_files_have_its_extensions() {
        assert!(is_markdown(Path::new("/a/README.MD")));
        assert!(is_markdown(Path::new("b.markdown")));
        assert!(!is_markdown(Path::new("md")));
    }
}
