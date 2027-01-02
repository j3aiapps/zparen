//! The documentation panel: what Lisp says of a name, and the name's page in a manual.

use crate::core;
use crate::help::{self, described};
use crate::lisp::Dialect;
use crate::manual::{self, Page};
use crate::workspace::float_button;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{ActiveTheme, Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use std::sync::Arc;
use std::time::Duration;
use url::Url;
use zparen_core::manuals::ManualPage;
use zparen_core::ops::{Op, Reply, SymbolInfo};
use zparen_core::workbench::{Request, Response};

/// How long after the last letter in the search box the names are looked for.
const PAUSE: Duration = Duration::from_millis(220);
/// The most names that the search shows.
const NAMES: usize = 60;
/// The most topics that Back goes through.
const BACK: usize = 50;
/// The pages that are kept, so that Back shows one at once.
const PAGES: usize = 12;

const COALTON: &str = "https://coalton-lang.github.io/";

/// The parts of Coalton's manual that are about no one name.
const COALTON_PAGES: [(&str, &str); 10] = [
    ("Manual", "manual/"),
    ("Introduction", "manual/topics/introduction/"),
    ("Language Guide", "manual/topics/language-guide/"),
    ("Operators", "manual/operators/"),
    ("Library Reference", "reference/"),
    ("Lisp Interop", "manual/topics/lisp-interop/"),
    ("Macros", "manual/topics/macros/"),
    ("Debugging", "manual/topics/debugging/"),
    ("Configuring Coalton", "manual/topics/configuring-coalton/"),
    (
        "Parallel Programming",
        "manual/topics/parallel-programming/",
    ),
];

pub enum DocsEvent {
    Closed,
    /// A name of the search.
    Picked(String),
    /// Go to where this name, in this package, is defined.
    Definition(String, String),
}

impl EventEmitter<DocsEvent> for Docs {}

#[derive(Clone, Debug, PartialEq)]
struct Topic {
    name: String,
    package: String,
    dialect: Dialect,
}

/// The page of a manual about a name.
#[derive(Clone, Debug, PartialEq)]
struct Reference {
    /// What the tab that shows it says.
    manual: &'static str,
    url: Url,
    /// The modules that have the name, for Racket.
    from: String,
}

#[derive(Default)]
struct Found {
    arguments: Option<String>,
    text: Option<String>,
    references: Vec<Reference>,
    /// The name is in the standard, but there is no copy of the standard here.
    no_standard: bool,
    /// The site of the manuals does not answer.
    offline: bool,
    /// The page in Coalton's manual about the package that has the name.
    package: Option<(String, Url)>,
}

enum State {
    Loading,
    Failed,
    Shown(Arc<Page>),
}

/// The page that shows.
struct Sheet {
    url: Url,
    state: State,
    list: ListState,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Manual,
    Text,
}

#[derive(Clone, Copy, PartialEq)]
enum Install {
    No,
    Running,
    Failed,
}

pub struct Docs {
    dialect: Dialect,
    topic: Option<Topic>,
    back: Vec<Topic>,
    /// Shows the name at the editor's cursor.
    pub follow: bool,
    /// None while Lisp and the manuals are asked.
    found: Option<Found>,
    chosen: usize,
    tab: Tab,
    sheet: Option<Sheet>,
    /// The pages before this one, and the places in them, since the topic changed.
    trail: Vec<(Url, ListOffset)>,
    pages: Vec<(Url, Arc<Page>)>,
    /// A page of Coalton's manual that shows in place of the topic.
    reading: bool,
    coalton: bool,
    query: Entity<InputState>,
    names: Option<Vec<SymbolInfo>>,
    install: Install,
    text_scroll: ScrollHandle,
    looking: Option<Task<()>>,
    searching: Option<Task<()>>,
    loading: Option<Task<()>>,
    asking: Option<Task<()>>,
    _query: Subscription,
}

fn lisp_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The strings in what Lisp printed.
fn strings(printed: &str) -> Vec<&str> {
    printed.split('"').skip(1).step_by(2).collect()
}

/// The package and the name to search for in what was typed. Swank matches a name only.
fn split_query(query: &str, dialect: Dialect) -> (Option<String>, String) {
    if dialect == Dialect::CommonLisp
        && let Some((package, name)) = query.split_once(':')
        && !package.is_empty()
        && !package.contains(char::is_whitespace)
    {
        let name = name.strip_prefix(':').unwrap_or(name);
        return (Some(package.into()), name.into());
    }
    (None, query.into())
}

fn scheme_manual(url: &str) -> &'static str {
    if url.starts_with("https://docs.racket-lang.org/") {
        "Racket Docs"
    } else if url.starts_with("https://www.scheme.com/tspl4/") {
        "TSPL"
    } else {
        "Chez Manual"
    }
}

/// Runs a form of ZParen's. In a package that uses Coalton it would run as Coalton.
fn evaluate(form: String, cx: &App) -> Task<Option<String>> {
    let package = crate::lisp::USER_PACKAGE.to_string();
    let reply = core::lisp(Op::Eval { form, package }, cx);
    cx.background_spawn(async move {
        match reply.await {
            Ok(Reply::Evaluated { value, .. }) => Some(value),
            _ => None,
        }
    })
}

fn spec_name(name: Option<String>) -> &'static str {
    match name.as_deref() {
        Some("Nova Spec") => "Nova Spec",
        Some("Community Spec") => "Community Spec",
        _ => "HyperSpec",
    }
}

/// Asks Lisp and the manuals about a name.
fn look_up(topic: &Topic, cx: &App) -> Task<Found> {
    let (name, package) = (topic.name.clone(), topic.package.clone());
    let text = core::lisp(
        Op::Describe {
            symbol: name.clone(),
            package: package.clone(),
        },
        cx,
    );
    let arguments = help::arguments(name.clone(), package.clone(), cx);
    if topic.dialect != Dialect::CommonLisp {
        let symbol = name;
        let pages = core::request(Request::ManualPages { symbol, package }, cx);
        return cx.background_spawn(async move {
            let pages = match pages.await {
                Ok(Response::ManualPages { pages }) => pages,
                _ => None,
            };
            Found {
                arguments: arguments.await,
                text: described(text.await),
                offline: pages.is_none(),
                references: pages
                    .unwrap_or_default()
                    .iter()
                    .filter_map(scheme)
                    .collect(),
                ..Found::default()
            }
        });
    }
    let (symbol, inside) = (lisp_string(&name), lisp_string(&package));
    let standard = evaluate(
        format!(
            "(let ((s (ignore-errors (let ((*read-eval* nil) \
               (*package* (or (find-package {inside}) *package*))) (read-from-string {symbol}))))) \
             (and s (symbolp s) (eq (symbol-package s) (find-package \"COMMON-LISP\"))))"
        ),
        cx,
    );
    let coalton = format!("(zparen::coalton-manual-page-named {symbol} {inside})");
    let coalton = evaluate(coalton, cx);
    let page = core::request(Request::Hyperspec { symbol: name }, cx);
    cx.background_spawn(async move {
        let mut found = Found {
            arguments: arguments.await,
            text: described(text.await),
            ..Found::default()
        };
        if let Ok(Response::Hyperspec {
            installed,
            page,
            name,
        }) = page.await
        {
            let url = page.and_then(|page| Url::parse(manual::SPEC).ok()?.join(&page).ok());
            found.references.extend(url.map(|url| Reference {
                manual: spec_name(name),
                url,
                from: String::new(),
            }));
            found.no_standard = !installed && standard.await.as_deref() == Some("T");
        }
        if let Some(printed) = coalton.await.filter(|_| found.references.is_empty()) {
            let site = |url: &&&str| url.starts_with(COALTON);
            let parts = strings(&printed);
            let url = |ix| Url::parse(parts.get(ix).filter(site)?).ok();
            found.references.extend(url(0).map(|url| Reference {
                manual: "Coalton Manual",
                url,
                from: String::new(),
            }));
            found.package = parts.get(1).map(|p| p.to_string()).zip(url(2));
        }
        found
    })
}

fn scheme(page: &ManualPage) -> Option<Reference> {
    Some(Reference {
        manual: scheme_manual(&page.url),
        url: Url::parse(&page.url).ok()?,
        from: page.from.first().cloned().unwrap_or_default(),
    })
}

/// The address of the whole page.
fn whole(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

impl Docs {
    fn field(window: &mut Window, cx: &mut Context<Self>) -> (Entity<InputState>, Subscription) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search names"));
        let events = cx.subscribe_in(&query, window, |this, _, event, window, cx| match event {
            InputEvent::Change => this.search(cx),
            InputEvent::PressEnter { .. } => {
                let first = this.names.as_ref().and_then(|names| names.first());
                if let Some(name) = first.map(|first| first.name.clone()) {
                    this.pick(name, window, cx);
                }
            }
            _ => {}
        });
        (query, events)
    }

    /// Moves to `window`: a field works in the window that it is made for.
    pub fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.query.read(cx);
        let (text, selected) = (old.value(), old.selected_range());
        (self.query, self._query) = Self::field(window, cx);
        self.query.update(cx, |query, cx| {
            query.set_value(text, window, cx);
            query.set_selected_range(selected, cx);
        });
        cx.notify();
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (query, _query) = Self::field(window, cx);
        Self {
            dialect: Dialect::CommonLisp,
            topic: None,
            back: Vec::new(),
            follow: true,
            found: None,
            chosen: 0,
            tab: Tab::Manual,
            sheet: None,
            trail: Vec::new(),
            pages: Vec::new(),
            reading: false,
            coalton: false,
            query,
            names: None,
            install: Install::No,
            text_scroll: ScrollHandle::new(),
            looking: None,
            searching: None,
            loading: None,
            asking: None,
            _query,
        }
    }

    /// A project opened, or its Lisp started.
    pub fn set_dialect(&mut self, dialect: Dialect, cx: &mut Context<Self>) {
        self.dialect = dialect;
        self.ask_coalton(cx);
    }

    /// Forgets the topics of a project that closed.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.topic = None;
        self.back.clear();
        self.found = None;
        self.sheet = None;
        self.trail.clear();
        self.reading = false;
        self.coalton = false;
        self.names = None;
        self.looking = None;
        cx.notify();
    }

    pub fn show(&mut self, name: String, package: String, cx: &mut Context<Self>) {
        let topic = Topic {
            name,
            package,
            dialect: self.dialect,
        };
        let same = |was: &Topic| {
            was.name.eq_ignore_ascii_case(&topic.name) && was.package == topic.package
        };
        if self.topic.as_ref().is_some_and(same) {
            return;
        }
        if let Some(was) = self.topic.take() {
            self.back.push(was);
            if self.back.len() > BACK {
                self.back.remove(0);
            }
        }
        self.open_topic(topic, cx);
    }

    fn open_topic(&mut self, topic: Topic, cx: &mut Context<Self>) {
        let found = look_up(&topic, cx);
        self.topic = Some(topic);
        self.found = None;
        self.chosen = 0;
        self.reading = false;
        self.sheet = None;
        self.trail.clear();
        self.install = Install::No;
        self.text_scroll.set_offset(Point::default());
        self.looking = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                this.found = Some(found);
                this.choose(0, cx);
            })
            .ok();
        }));
        self.ask_coalton(cx);
        cx.notify();
    }

    /// The manual is offered when Coalton is loaded.
    fn ask_coalton(&mut self, cx: &mut Context<Self>) {
        if self.dialect != Dialect::CommonLisp {
            self.coalton = false;
            return;
        }
        let loaded = evaluate("(and (find-package \"COALTON\") t)".into(), cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let loaded = loaded.await.as_deref() == Some("T");
            this.update(cx, |this, cx| {
                this.coalton = loaded;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Shows one of the pages about the name.
    fn choose(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.chosen = ix;
        self.trail.clear();
        let found = self.found.as_ref();
        let reference = found.and_then(|found| found.references.get(ix));
        match reference.map(|reference| reference.url.clone()) {
            Some(url) => self.load(url, None, cx),
            None => self.sheet = None,
        }
        cx.notify();
    }

    /// Shows a page of a manual, at the place its address names or at `at`.
    fn load(&mut self, url: Url, at: Option<ListOffset>, cx: &mut Context<Self>) {
        let address = whole(&url);
        let kept = self.pages.iter().find(|(kept, _)| *kept == address);
        if let Some((_, page)) = kept {
            let page = page.clone();
            return self.show_page(url, page, at, cx);
        }
        self.sheet = Some(Sheet {
            url: url.clone(),
            state: State::Loading,
            list: ListState::new(0, ListAlignment::Top, px(0.)),
        });
        let html = core::manual_page(&address, cx);
        self.loading = Some(cx.spawn(async move |this, cx| {
            let read = cx.background_spawn(async move {
                let html = html.await?;
                Some((Page::read(&html, &address), address))
            });
            let page = read.await.filter(|(page, _)| !page.blocks.is_empty());
            this.update(cx, |this, cx| match page {
                Some((page, address)) => {
                    let page = Arc::new(page);
                    if this.pages.len() >= PAGES {
                        this.pages.remove(0);
                    }
                    this.pages.push((address, page.clone()));
                    this.show_page(url, page, at, cx);
                }
                None => {
                    if let Some(sheet) = &mut this.sheet {
                        sheet.state = State::Failed;
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn show_page(
        &mut self,
        url: Url,
        page: Arc<Page>,
        at: Option<ListOffset>,
        cx: &mut Context<Self>,
    ) {
        self.loading = None;
        let list = ListState::new(page.blocks.len(), ListAlignment::Top, px(400.));
        let block = url.fragment().and_then(|fragment| page.anchor(fragment));
        list.scroll_to(at.unwrap_or(ListOffset {
            item_ix: block.unwrap_or_default(),
            offset_in_item: px(0.),
        }));
        self.sheet = Some(Sheet {
            url,
            state: State::Shown(page),
            list,
        });
        cx.notify();
    }

    fn follow_link(&mut self, link: &str, cx: &mut Context<Self>) {
        let Ok(url) = Url::parse(link) else { return };
        if !manual::is_manual(&url) {
            return cx.open_url(link);
        }
        self.leave_page();
        self.load(url, None, cx);
    }

    /// Lets Back return to the page that shows.
    fn leave_page(&mut self) {
        if let Some(sheet) = &self.sheet
            && matches!(sheet.state, State::Shown(_))
        {
            let place = sheet.list.logical_scroll_top();
            self.trail.push((sheet.url.clone(), place));
        }
    }

    fn read_coalton(&mut self, url: Url, cx: &mut Context<Self>) {
        self.leave_page();
        self.reading = true;
        self.load(url, None, cx);
    }

    fn can_go_back(&self) -> bool {
        !self.trail.is_empty() || !self.back.is_empty() || (self.reading && self.topic.is_some())
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some((url, place)) = self.trail.pop() {
            // The page about the topic is the first one.
            self.reading &= !self.trail.is_empty() || self.topic.is_none();
            self.load(url, Some(place), cx);
        } else if self.reading {
            self.reading = false;
            self.choose(self.chosen, cx);
        } else if let Some(topic) = self.back.pop() {
            self.open_topic(topic, cx);
        }
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().trim().to_string();
        if query.chars().count() < 2 {
            self.searching = None;
            self.names = None;
            return cx.notify();
        }
        let (package, query) = split_query(&query, self.dialect);
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let reply = cx.update(|cx| core::lisp(Op::Apropos { query, package }, cx));
            let mut names = match reply.await {
                Ok(Reply::Symbols { items }) => items,
                _ => Vec::new(),
            };
            names.truncate(NAMES);
            this.update(cx, |this, cx| {
                this.names = Some(names);
                cx.notify();
            })
            .ok();
        }));
    }

    fn pick(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.query
            .update(cx, |query, cx| query.set_value("", window, cx));
        self.names = None;
        self.searching = None;
        cx.emit(DocsEvent::Picked(name));
        cx.notify();
    }

    /// Installs the HyperSpec with Quicklisp's "clhs" release.
    fn install_hyperspec(&mut self, cx: &mut Context<Self>) {
        self.install = Install::Running;
        let form = "(if (find-package \"QL\") (progn (funcall (intern \"QUICKLOAD\" \"QL\") \
                    \"clhs\" :silent t) \"installed\") \"no-quicklisp\")";
        let done = evaluate(form.into(), cx);
        self.looking = Some(cx.spawn(async move |this, cx| {
            let installed = done.await.is_some_and(|value| value.contains("installed"));
            this.update(cx, |this, cx| {
                this.install = Install::Failed;
                if let Some(topic) = this.topic.clone().filter(|_| installed) {
                    this.open_topic(topic, cx);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn shown_name(&self, name: &str) -> String {
        match self.dialect {
            Dialect::CommonLisp => name.to_lowercase(),
            _ => name.into(),
        }
    }

    fn render_names(&self, names: &[SymbolInfo], cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let rows = names.iter().enumerate().map(|(ix, info)| {
            let name = info.name.clone();
            h_flex()
                .id(ix)
                .role(Role::Button)
                .aria_label(self.shown_name(&info.name))
                .test_support()
                .px_3()
                .py_1()
                .gap_2()
                .cursor_pointer()
                .hover(|row| row.bg(theme.list_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick(name.clone(), window, cx);
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.mono_font_family.clone())
                        .child(self.shown_name(&info.name)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(info.kinds.join(", ").replace('-', " ")),
                )
        });
        let none = names.is_empty().then(|| {
            div()
                .px_3()
                .py_1()
                .text_color(theme.muted_foreground)
                .child("No name matches.")
        });
        div()
            .id("names")
            .flex_none()
            .max_h(px(260.))
            .overflow_y_scroll()
            .text_sm()
            .border_b_1()
            .border_color(theme.border)
            .children(none)
            .children(rows)
    }

    fn render_sheet(&self, sheet: &Sheet, cx: &Context<Self>) -> AnyElement {
        let quiet = |text: &'static str| {
            let color = cx.theme().muted_foreground;
            div().p_3().text_sm().text_color(color).child(text)
        };
        let page = match &sheet.state {
            State::Loading => return quiet("Loading the page…").into_any_element(),
            State::Failed => return quiet("This page cannot be reached.").into_any_element(),
            State::Shown(page) => page.clone(),
        };
        let panel = cx.weak_entity();
        let address: SharedString = whole(&sheet.url).to_string().into();
        let blocks = list(sheet.list.clone(), move |ix, _, cx| {
            let panel = panel.clone();
            let Some(block) = page.blocks.get(ix) else {
                return Empty.into_any_element();
            };
            let indent = px(12.) * (block.indent.min(3) as f32 + 1.);
            let html = block.html.clone();
            let block = TextView::html((address.clone(), ix), html)
                .selectable(true)
                .style(style(cx))
                .on_link_click(move |link, _, _, cx| {
                    panel.update(cx, |this, cx| this.follow_link(link, cx)).ok();
                });
            div()
                .pl(indent)
                .pr_3()
                .pb_2()
                .child(block)
                .into_any_element()
        });
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .text_sm()
            .child(blocks.size_full().pt_1())
            .vertical_scrollbar(&sheet.list)
            .into_any_element()
    }

    fn render_text(&self, text: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        div()
            .id("text")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.text_scroll)
            .p_3()
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size)
            .child(text.to_string())
    }

    /// The button for a page that is on the web.
    fn render_open(&self, cx: &Context<Self>) -> Option<Button> {
        let url = self.sheet.as_ref()?.url.clone();
        url.scheme().starts_with("http").then(|| {
            Button::new("browser")
                .label("Open in the Browser")
                .xsmall()
                .outline()
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url.as_str())))
        })
    }

    fn render_install(&self, name: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let running = self.install == Install::Running;
        let label = if running {
            "Installing…"
        } else {
            "Install the HyperSpec"
        };
        v_flex()
            .p_3()
            .gap_2()
            .text_sm()
            .child(format!(
                "{} is part of Common Lisp. Its page can show here once the HyperSpec is installed. \
                 Quicklisp installs a complete copy, about 18 MB.",
                name.to_uppercase()
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("install")
                            .label(label)
                            .small()
                            .primary()
                            .disabled(running)
                            .on_click(cx.listener(|this, _, _, cx| this.install_hyperspec(cx))),
                    )
                    .child(
                        Button::new("online")
                            .label("Open It Online")
                            .small()
                            .on_click(|_, _, cx| {
                                cx.open_url("https://www.lispworks.com/documentation/HyperSpec/Front/X_Symbol.htm")
                            }),
                    ),
            )
            .children((self.install == Install::Failed).then(|| {
                div().text_color(cx.theme().danger).child(
                    "Installing needs Quicklisp. Install Quicklisp, or open the HyperSpec online.",
                )
            }))
    }

    /// What was found about the name: its arguments, the tabs, and the page or the text.
    fn render_found(&self, name: &str, found: &Found, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let reference = found.references.get(self.chosen);
        let tab = match (reference, &found.text) {
            (Some(_), None) => Tab::Manual,
            (None, _) => Tab::Text,
            _ => self.tab,
        };
        let both = reference.filter(|_| found.text.is_some());
        let about = match self.dialect {
            Dialect::CommonLisp => "Docstring",
            _ => "Description",
        };
        let tabs = both.map(|reference| {
            let button = |id, label, which: Tab| {
                let button = Button::new(id).label(label).xsmall();
                let button = if tab == which {
                    button.outline()
                } else {
                    button.ghost()
                };
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = which;
                    cx.notify();
                }))
            };
            h_flex()
                .gap_1()
                .child(button("manual", reference.manual, Tab::Manual))
                .child(button("docstring", about, Tab::Text))
        });
        let several = (found.references.len() > 1 && tab == Tab::Manual).then(|| {
            let label = |r: &Reference| match r.from.is_empty() {
                true => r.manual.to_string(),
                false => r.from.clone(),
            };
            let labels: Vec<String> = found.references.iter().map(label).collect();
            let (panel, chosen) = (cx.weak_entity(), self.chosen);
            Button::new("documented-in")
                .label(labels[chosen].clone())
                .dropdown_caret(true)
                .xsmall()
                .outline()
                .tooltip("The modules that have this name")
                .dropdown_menu(move |menu, _, _| {
                    labels.iter().enumerate().fold(menu, |menu, (ix, label)| {
                        let panel = panel.clone();
                        let item = PopupMenuItem::new(label.clone()).checked(ix == chosen);
                        menu.item(item.on_click(move |_, _, cx| {
                            panel.update(cx, |this, cx| this.choose(ix, cx)).ok();
                        }))
                    })
                })
        });
        let package = found.package.clone().filter(|_| tab == Tab::Manual);
        let package = package.map(|(name, url)| {
            Button::new("package")
                .label(format!("Package {name}"))
                .xsmall()
                .outline()
                .on_click(cx.listener(move |this, _, _, cx| this.read_coalton(url.clone(), cx)))
        });
        let open = (tab == Tab::Manual).then(|| self.render_open(cx)).flatten();
        let some = tabs.is_some() || several.is_some() || package.is_some() || open.is_some();
        let bar = some.then(|| {
            h_flex()
                .flex_none()
                .flex_wrap()
                .px_3()
                .pb_2()
                .gap_2()
                .children(tabs)
                .children(several)
                .children(package)
                .children(open)
        });
        let quiet = |text: &str| {
            let color = theme.muted_foreground;
            div()
                .px_3()
                .py_1()
                .text_sm()
                .text_color(color)
                .child(text.to_string())
        };
        let offline = found.offline.then(|| {
            quiet(match self.dialect {
                Dialect::Racket => {
                    "The Racket docs cannot be reached, so only the description shows."
                }
                _ => "The Chez Scheme manual cannot be reached, so only the description shows.",
            })
        });
        let body = match (tab, &self.sheet, &found.text) {
            (Tab::Manual, Some(sheet), _) => Some(self.render_sheet(sheet, cx)),
            (_, _, Some(text)) => Some(self.render_text(text, cx).into_any_element()),
            _ => None,
        };
        let install =
            (found.no_standard && reference.is_none()).then(|| self.render_install(name, cx));
        let nothing = body.is_none() && install.is_none() && !found.offline;
        v_flex()
            .flex_1()
            .min_h_0()
            .children(found.arguments.clone().map(|arguments| {
                div()
                    .flex_none()
                    .px_3()
                    .pb_2()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(theme.mono_font_size)
                    .text_color(theme.muted_foreground)
                    .child(arguments)
            }))
            .children(bar)
            .children(offline)
            .children(install)
            .children(body)
            .children(nothing.then(|| quiet("No documentation.")))
    }

    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, icon, tooltip: &'static str| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .accessibility_label(tooltip)
                .tooltip(tooltip)
        };
        h_flex()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                button("back", IconName::ArrowLeft, "Back")
                    .disabled(!self.can_go_back())
                    .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .px_1()
                    .text_sm()
                    .truncate()
                    .child("Documentation"),
            )
            .child(
                Checkbox::new("follow")
                    .label("Follow cursor")
                    .xsmall()
                    .checked(self.follow)
                    .tooltip("Show the name at the editor's cursor")
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.follow = *on;
                        cx.notify();
                    })),
            )
            .children(float_button(cx))
            .child(
                button("close", IconName::Close, "Close the documentation")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DocsEvent::Closed))),
            )
    }

    fn render_coalton(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let panel = cx.weak_entity();
        Button::new("coalton")
            .label("Coalton Manual")
            .dropdown_caret(true)
            .xsmall()
            .outline()
            .dropdown_menu(move |menu, _, _| {
                COALTON_PAGES.iter().fold(menu, |menu, (label, path)| {
                    let panel = panel.clone();
                    menu.item(PopupMenuItem::new(*label).on_click(move |_, _, cx| {
                        let Ok(url) = Url::parse(&format!("{COALTON}{path}")) else {
                            return;
                        };
                        panel.update(cx, |this, cx| this.read_coalton(url, cx)).ok();
                    }))
                })
            })
    }
}

/// The manuals' headings are for a whole window. Here they are a little larger than the text.
fn style(cx: &App) -> TextViewStyle {
    let inline = HighlightStyle {
        background_color: Some(cx.theme().muted),
        ..HighlightStyle::default()
    };
    // The lines of an example stay whole.
    let mut code = StyleRefinement::default()
        .whitespace_nowrap()
        .text_xs()
        .p_2();
    code.overflow.x = Some(Overflow::Scroll);
    TextViewStyle::default()
        .code_block(code)
        .inline_code(inline)
        .heading_font_size(|level, base| match level {
            1 => base * 1.3,
            2 => base * 1.2,
            3 => base * 1.1,
            _ => base,
        })
}

impl Render for Docs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel = v_flex()
            .size_full()
            .min_w_0()
            .bg(theme.background)
            .child(self.render_header(cx))
            .child(
                v_flex()
                    .flex_none()
                    .p_2()
                    .gap_2()
                    .child(
                        Input::new(&self.query)
                            .small()
                            .prefix(IconName::Search)
                            .aria_label("Search documentation"),
                    )
                    .children(self.coalton.then(|| self.render_coalton(cx))),
            )
            .children(
                self.names
                    .as_ref()
                    .map(|names| self.render_names(names, cx)),
            );
        if let Some(sheet) = self.sheet.as_ref().filter(|_| self.reading) {
            let open = self.render_open(cx);
            return panel
                .child(h_flex().flex_none().px_3().pb_2().children(open))
                .child(self.render_sheet(sheet, cx));
        }
        let quiet = |text: &'static str| {
            div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let Some(topic) = &self.topic else {
            return panel.child(quiet(match self.dialect {
                Dialect::CommonLisp => {
                    "Put the cursor on a symbol, or search above. Lisp's own documentation for it shows \
                     here, with its page in the standard for Common Lisp symbols and Coalton's manual \
                     for Coalton's operators and library."
                }
                Dialect::Racket => {
                    "Put the cursor on a name, or search above. What Racket knows of it shows here, with \
                     its page in the Racket docs."
                }
                _ => {
                    "Put the cursor on a name, or search above. What Chez Scheme knows of it shows here, \
                     with its page in the Chez Scheme User's Guide or The Scheme Programming Language."
                }
            }));
        };
        let (name, package) = (topic.name.clone(), topic.package.clone());
        let head = h_flex()
            .flex_none()
            .px_3()
            .pb_2()
            .gap_2()
            .child(
                div()
                    .id("symbol")
                    .role(Role::Heading)
                    .aria_label(self.shown_name(&topic.name))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.shown_name(&topic.name)),
            )
            .child(
                Button::new("source")
                    .label("Go to Source")
                    .xsmall()
                    .outline()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(DocsEvent::Definition(name.clone(), package.clone()));
                    })),
            );
        panel.child(head).child(match &self.found {
            Some(found) => self.render_found(&topic.name, found, cx),
            None => quiet("Looking it up…"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Dialect, lisp_string, split_query, strings, whole};
    use url::Url;

    #[test]
    fn a_package_before_the_name_is_the_one_to_search() {
        let split = |query| {
            let (package, name) = split_query(query, Dialect::CommonLisp);
            format!("{} {name}", package.unwrap_or("-".into()))
        };
        assert_eq!(split("mapcar"), "- mapcar");
        assert_eq!(split("coalton:bool"), "coalton bool");
        assert_eq!(split("a::b"), "a b");
        assert_eq!(split(":key"), "- :key");
        let scheme = split_query("a:b", Dialect::Racket);
        assert_eq!(scheme, (None, "a:b".to_string()));
    }

    #[test]
    fn lisp_strings_go_there_and_back() {
        assert_eq!(lisp_string(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(strings(r#"("x" "y")"#), ["x", "y"]);
        assert!(strings("NIL").is_empty());
    }

    #[test]
    fn a_place_in_a_page_is_the_same_page() {
        let url = Url::parse("https://a.b/c.html#d").unwrap();
        assert_eq!(whole(&url).as_str(), "https://a.b/c.html");
    }
}
