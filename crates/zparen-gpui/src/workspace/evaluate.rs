//! Runs the code at the cursor, and shows what Lisp answers beside it.

use super::*;
use crate::results::{Expansion, Shown, Spot, Steps};
use gpui_kit::base::input::{Spacer, SpacerProvider};
use std::cell::RefCell;

/// How many lists around the cursor are tried for a macro form.
const TRIES: usize = 8;
/// Where the lines of a description break.
pub(super) const COLUMNS: usize = 100;

/// The empty rows of a file, as line and count.
#[derive(Default, PartialEq)]
struct Rows {
    /// Under the lines, for blocks.
    below: Vec<(usize, usize)>,
    /// Above the lines, for what the last commit has there.
    above: Vec<(usize, usize)>,
}

#[derive(Default)]
pub(super) struct Room(RefCell<Rows>);

impl SpacerProvider for Room {
    fn spacers(&self, lines: Range<usize>, _: &App) -> Vec<Spacer> {
        let rows = self.0.borrow();
        let below = rows.below.iter();
        let below = below.map(|(line, rows)| Spacer::below(*line, *rows));
        let above = rows.above.iter().map(|(line, rows)| {
            if *line == lines.end {
                return Spacer::below(line.saturating_sub(1), *rows);
            }
            Spacer::above(*line, *rows)
        });
        let within = |spacer: &Spacer| lines.contains(&spacer.line());
        below.chain(above).filter(within).collect()
    }
}

/// Code of a file to send to Lisp.
struct Form {
    editor: EntityId,
    path: PathBuf,
    range: Range<usize>,
    text: String,
    package: String,
    offset: i64,
}

/// How a compile went.
pub(super) struct Compiled {
    pub failed: bool,
    pub notes: usize,
}

/// One answer in one file.
#[derive(Clone)]
struct Answer {
    editor: EntityId,
    id: u64,
}

fn counted(notes: usize) -> String {
    format!("{notes} note{}", if notes == 1 { "" } else { "s" })
}

impl Workspace {
    fn form_in(&self, range: Range<usize>, cx: &App) -> Option<Form> {
        let tab = self.tabs.get(self.active)?;
        let text = tab.editor.read(cx).value().to_string();
        let reading = lisp::read(tab.dialect?, &text);
        Some(Form {
            editor: tab.editor.entity_id(),
            path: tab.path.clone(),
            package: lisp::package_at(&text, &reading, range.start),
            offset: lisp::char_offset(&text, range.start),
            text: text[range.clone()].to_string(),
            range,
        })
    }

    /// The selection, or the top-level form at the cursor.
    fn current_form(&self, cx: &App) -> Option<Form> {
        let tab = self.tabs.get(self.active)?;
        let editor = tab.editor.read(cx);
        let selected = editor.selected_range();
        if !selected.is_empty() {
            return self.form_in(selected, cx);
        }
        let reading = lisp::read(tab.dialect?, &editor.value());
        self.form_in(reading.form_at(editor.cursor())?, cx)
    }

    /// What a top-level form defines, by the name that Lisp prints.
    fn defined(&self, form: &Form, cx: &App) -> Option<String> {
        let tab = self.tabs.get(self.active)?;
        if !tab.editor.read(cx).selected_range().is_empty() {
            return None;
        }
        let dialect = tab.dialect?;
        let common_lisp = dialect == Dialect::CommonLisp;
        let text = Text::new(&form.text);
        let (name, at) = source_tree::definitions(dialect, &text)
            .into_iter()
            .next()
            .map(|d| (d.name, d.at))
            .or_else(|| {
                // It defines what it holds, and compiling reports its type errors.
                let head = form.text.strip_prefix('(')?.split_whitespace().next()?;
                let head = head.to_lowercase();
                let block = head.trim_start_matches("coalton:") == "coalton-toplevel";
                (common_lisp && block).then_some(("coalton-toplevel".into(), 0))
            })?;
        let name = if common_lisp {
            name.to_uppercase()
        } else {
            name
        };
        (at == 0).then_some(name)
    }

    /// Shows the form's value after it. A definition is compiled, so its warnings show in the file.
    pub(super) fn evaluate_form(
        &mut self,
        _: &EvaluateForm,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.current_form(cx) else {
            return;
        };
        match self.defined(&form, cx) {
            Some(name) => self.compile(form, Some(name), cx),
            None => self.evaluate(form, cx),
        }
    }

    /// Evaluates the form just before the cursor.
    pub(super) fn evaluate_last_form(
        &mut self,
        _: &EvaluateLastForm,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(dialect) = tab.dialect else { return };
        let editor = tab.editor.read(cx);
        let text = Text::new(&editor.value());
        let mut at = text.position_of(editor.cursor());
        // Vim's block cursor covers a character, and Emacs means the place after it.
        if self.vim.block_cursor(&tab.vim) {
            at = (at + 1).min(text.chars.len());
        }
        let Some((from, to)) = source_tree::form_before(dialect, &text, at) else {
            return;
        };
        if let Some(form) = self.form_in(text.byte_of(from)..text.byte_of(to), cx) {
            self.evaluate(form, cx);
        }
    }

    fn evaluate(&mut self, form: Form, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Eval, cx);
        let Some(answer) =
            self.show_result(form.editor, form.range, Shown::Pending("evaluating"), cx)
        else {
            return;
        };
        let op = Op::Eval {
            form: form.text,
            package: form.package,
        };
        self.request_or(Request::Lisp { op }, cx, move |this, response, cx| {
            let shown = match response {
                Ok(Response::Lisp {
                    reply: Reply::Evaluated { output, value },
                }) => {
                    if !output.is_empty() {
                        this.repl
                            .update(cx, |repl, cx| repl.say(EntryKind::Output, output, cx));
                    }
                    Shown::Value(value)
                }
                Ok(_) => return,
                Err(message) => Shown::Error(message),
            };
            semantic::code_changed(cx);
            this.answer(&answer, shown, cx);
        });
    }

    /// The selection, or the top-level form at the cursor, and its package.
    pub(super) fn current_code(&self, cx: &App) -> Option<(String, String)> {
        let form = self.current_form(cx)?;
        Some((form.text, form.package))
    }

    /// Asks something about the name at the cursor, given with its package, and shows the
    /// answer beside it.
    pub(super) fn answer_about_name(
        &mut self,
        cx: &mut Context<Self>,
        ask: impl FnOnce(String, String, &mut App) -> Task<Result<Shown, String>>,
    ) {
        let Some((assist, tab)) = self.assist() else {
            return;
        };
        let state = tab.editor.read(cx);
        let (source, sent) = (state.value().to_string(), state.text().clone());
        let Some((range, package)) = assist.name(&source, state.cursor()) else {
            return;
        };
        let editor = tab.editor.entity_id();
        let answer = ask(source[range.clone()].to_string(), package, cx);
        cx.spawn(async move |this, cx| {
            let shown = answer.await.unwrap_or_else(Shown::Error);
            this.update(cx, |this, cx| {
                this.show_if_same(editor, &sent, range, shown, cx)
            })
        })
        .detach_and_log_err(cx);
    }

    /// Shows the documentation of the name at the cursor in a box.
    pub(super) fn show_documentation(&mut self, cx: &mut Context<Self>) {
        let Some((assist, tab)) = self.assist() else {
            return;
        };
        let Some(tip) = DocTip::ask(&tab.editor, &assist, cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let tip = tip.await;
            this.update(cx, |this, cx| {
                this.doc_tip = tip;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn assist(&self) -> Option<(Assist, &FileTab)> {
        let tab = self.tabs.get(self.active)?;
        let assist = Assist {
            dialect: tab.dialect?,
            package: None,
            noted: NotedRanges::default(),
        };
        Some((assist, tab))
    }

    /// Asks for what goes with the text and the cursor, after either changed.
    pub(super) fn follow_help(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) {
        self.color_heads(ix, cx);
        if self.doc_tip.take_if(|tip| !tip.holds(cx)).is_some() {
            cx.notify();
        }
        let tab = &self.tabs[ix];
        if !tab.editor.focus_handle(cx).is_focused(window) {
            return;
        }
        let (editor, dialect) = (tab.editor.clone(), tab.dialect);
        self.follow_docs(cx);
        self.call_hint.update(cx, |hint, cx| match dialect {
            Some(dialect) => hint.follow(&editor, dialect, None, cx),
            None => hint.clear(cx),
        });
    }

    pub(super) fn color_heads(&mut self, ix: usize, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        if let Some(dialect) = tab.dialect {
            let package = lisp::USER_PACKAGE.to_string();
            tab.heads.follow(&tab.editor, dialect, package, cx);
            tab.lambdas.follow(&tab.editor, dialect, cx);
        }
    }

    pub(super) fn read_guides(&mut self, ix: usize) {
        let tab = &mut self.tabs[ix];
        if let Some(dialect) = tab.dialect {
            tab.guides = Rc::new(Guides::read(dialect, tab.edits.text()));
        }
    }

    pub(super) fn compile_form(&mut self, _: &CompileForm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.current_form(cx) {
            self.compile(form, None, cx);
        }
    }

    /// Compiles a form. `name` is what it defines, to show when it is evaluated.
    fn compile(&mut self, form: Form, name: Option<String>, cx: &mut Context<Self>) {
        tour::mark(tour::Step::Eval, cx);
        let path = form.path.display().to_string();
        let answer = self.show_result(form.editor, form.range, Shown::Pending("compiling"), cx);
        let range = form.offset..=form.offset + form.text.chars().count() as i64;
        let op = Op::CompileForm {
            form: form.text,
            package: form.package,
            buffer: path.clone(),
            file: Some(path),
            offset: form.offset,
        };
        self.run_compiler(form.path, Some(range), op, cx, move |this, done, cx| {
            let Some(answer) = answer else { return };
            let shown = match (done, name) {
                (Err(message), _) => Shown::Error(message),
                (Ok(done), _) if done.failed => Shown::Error("compile failed".into()),
                (Ok(Compiled { notes: 0, .. }), name) => {
                    Shown::Value(name.unwrap_or_else(|| "compiled".into()))
                }
                (Ok(done), Some(name)) => Shown::Value(format!("{name} ({})", counted(done.notes))),
                (Ok(done), None) => Shown::Error(format!("compiled with {}", counted(done.notes))),
            };
            this.answer(&answer, shown, cx);
        });
    }

    /// Loads the file's source, without a compiled file.
    pub(super) fn load_file(&mut self, _: &LoadFile, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(dialect) = tab.dialect else { return };
        let (path, name) = (tab.path.clone(), tab.name());
        self.save_tab(path.clone(), cx, move |this, cx| {
            let saved = this.tabs.iter().find(|t| t.path == path);
            let Some(text) = saved.map(|t| t.saved.clone()) else {
                return;
            };
            let op = Op::LoadFile {
                path: path.display().to_string(),
            };
            this.message = format!("Loading {name}…").into();
            cx.notify();
            this.request(Request::Lisp { op }, cx, move |this, _, cx| {
                this.message = format!("Loaded {name}").into();
                this.checks.compiled_all(path.clone(), dialect, &text);
                this.track_loaded_files(cx);
                this.code_compiled(&path, cx);
                cx.notify();
            });
        });
    }

    /// Expands the innermost macro form around the cursor one step, under the form.
    pub(super) fn expand_macro(&mut self, _: &ExpandMacro, _: &mut Window, cx: &mut Context<Self>) {
        let forms = self.forms_around(cx);
        let Some(first) = forms.first() else { return };
        let (editor, first) = (first.editor, first.range.clone());
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(dialect) = tab.dialect else { return };
        let sent = tab.editor.read(cx).text().clone();
        cx.spawn(async move |this, cx| {
            let mut why = "Not inside a macro form".to_string();
            let mut found = None;
            for form in forms {
                let Ok(reply) = this.update(cx, |_, cx| expand(&form.text, &form.package, cx))
                else {
                    return;
                };
                match reply.await {
                    Ok(expansion) => {
                        let steps = Steps::new(dialect, form.package, expansion);
                        found = Some((form.range, Shown::Steps(steps)));
                        break;
                    }
                    Err(message) if !message.starts_with("Not a macro") => why = message,
                    Err(_) => {}
                }
            }
            let (range, shown) = found.unwrap_or((first, Shown::Error(why)));
            this.update(cx, |this, cx| {
                this.show_if_same(editor, &sent, range, shown, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Expands every macro in the innermost list around the cursor.
    pub(super) fn expand_all_macros(
        &mut self,
        _: &ExpandAllMacros,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.forms_around(cx).into_iter().next() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let sent = tab.editor.read(cx).text().clone();
        let op = Op::Macroexpand {
            form: form.text,
            package: form.package,
            all: true,
        };
        self.request_or(Request::Lisp { op }, cx, move |this, response, cx| {
            let shown = match response {
                Ok(Response::Lisp {
                    reply: Reply::Text { text },
                }) => Shown::Block(text.trim_end().into()),
                Ok(_) => return,
                Err(message) => Shown::Error(message),
            };
            this.show_if_same(form.editor, &sent, form.range, shown, cx);
        });
    }

    /// The lists around the cursor, innermost first.
    fn forms_around(&self, cx: &App) -> Vec<Form> {
        let Some(tab) = self.tabs.get(self.active) else {
            return Vec::new();
        };
        let Some(dialect) = tab.dialect else {
            return Vec::new();
        };
        let editor = tab.editor.read(cx);
        let text = Text::new(&editor.value());
        let at = text.position_of(editor.cursor());
        source_tree::lists_around(dialect, &text, at)
            .into_iter()
            .take(TRIES)
            .filter_map(|(from, to)| self.form_in(text.byte_of(from)..text.byte_of(to), cx))
            .collect()
    }

    /// Expands one macro of an expansion in place.
    fn step_into_macro(&mut self, answer: &Answer, start: usize, cx: &mut Context<Self>) {
        let Some(steps) = self.steps(answer) else {
            return;
        };
        let asked = steps.shown.clone();
        let Some(form) = asked.form(steps.dialect, start) else {
            return;
        };
        let reply = expand(&form, &steps.package, cx);
        let answer = answer.clone();
        cx.spawn(async move |this, cx| {
            let reply = reply.await;
            this.update(cx, |this, cx| {
                if let Some(steps) = this.steps(&answer) {
                    steps.answer(&asked, start, reply);
                    this.results_changed(answer.editor, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn step_back(&mut self, answer: &Answer, cx: &mut Context<Self>) {
        if let Some(steps) = self.steps(answer) {
            steps.back();
            self.results_changed(answer.editor, cx);
        }
    }

    fn steps(&mut self, answer: &Answer) -> Option<&mut Steps> {
        let ix = self.position(answer.editor)?;
        match self.tabs[ix].results.get_mut(answer.id)? {
            Shown::Steps(steps) => Some(steps),
            _ => None,
        }
    }

    fn show_result(
        &mut self,
        editor: EntityId,
        range: Range<usize>,
        shown: Shown,
        cx: &mut Context<Self>,
    ) -> Option<Answer> {
        let ix = self.position(editor)?;
        let id = self.tabs[ix].results.put(range, shown);
        self.results_changed(editor, cx);
        Some(Answer { editor, id })
    }

    /// Shows an answer about `sent`, unless the user has edited that text since.
    fn show_if_same(
        &mut self,
        editor: EntityId,
        sent: &Rope,
        range: Range<usize>,
        shown: Shown,
        cx: &mut Context<Self>,
    ) {
        let tab = self.position(editor).map(|ix| &self.tabs[ix]);
        if tab.is_some_and(|t| t.editor.read(cx).text() == sent) {
            self.show_result(editor, range, shown, cx);
        }
    }

    /// Puts what Lisp answered in place of "evaluating". When the form changed since, the
    /// answer goes to the status bar.
    fn answer(&mut self, answer: &Answer, shown: Shown, cx: &mut Context<Self>) {
        let ix = self.position(answer.editor);
        match ix.and_then(|ix| self.tabs[ix].results.get_mut(answer.id)) {
            Some(waiting) => {
                *waiting = shown;
                self.results_changed(answer.editor, cx);
            }
            None => {
                self.message = shown.on_line().unwrap_or_default().into();
                cx.notify();
            }
        }
    }

    pub(super) fn clear_results(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.tabs[ix].results.clear() {
            self.make_room(ix, cx);
            cx.notify();
        }
    }

    fn results_changed(&mut self, editor: EntityId, cx: &mut Context<Self>) {
        if let Some(ix) = self.position(editor) {
            self.make_room(ix, cx);
        }
        cx.notify();
    }

    /// Opens as many empty rows under each line as its blocks take.
    pub(super) fn make_room(&mut self, ix: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let mut rows: BTreeMap<usize, usize> = BTreeMap::new();
        let text = tab.editor.read(cx).text();
        for item in tab.results.items() {
            let count = item.shown.rows();
            if count > 0 {
                *rows
                    .entry(text.offset_to_point(item.range.end).row)
                    .or_default() += count;
            }
        }
        let rows = Rows {
            below: rows.into_iter().collect(),
            above: tab.git.rows(),
        };
        if *tab.room.0.borrow() != rows {
            tab.room.0.replace(rows);
            tab.editor
                .update(cx, |editor, cx| editor.refresh_spacers(cx));
        }
    }

    /// The blocks, to draw over the empty rows of the editor. It must come before this in the
    /// same parent.
    pub(super) fn render_blocks(
        &self,
        tab: &FileTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let editor = tab.editor.clone();
        let text = editor.read(cx).text().clone();
        let mut above: BTreeMap<usize, usize> = BTreeMap::new();
        let mut blocks = Vec::new();
        for item in tab.results.items() {
            let rows = item.shown.rows();
            if rows == 0 {
                continue;
            }
            let line = text.offset_to_point(item.range.end).row;
            let over = above.entry(line).or_default();
            let answer = Answer {
                editor: tab.editor.entity_id(),
                id: item.id,
            };
            blocks.push((
                line,
                *over,
                rows,
                self.render_block(answer, &item.shown, cx),
            ));
            *over += rows;
        }
        let prepaint = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let state = editor.read(cx);
            let (Some(high), Some(area)) = (state.line_height(), state.text_bounds()) else {
                return Vec::new();
            };
            let left = area.origin.x + state.line_number_width() + high;
            let width = (bounds.right() - left - high).max(px(0.));
            let place = |(line, above, rows, block): (usize, usize, usize, AnyElement)| {
                let row = state.row_bounds(line)?;
                let top = row.bottom() + high * (above as f32 + 0.25);
                let tall = high * (rows as f32 - 0.5);
                Some((point(left, top), size(width, tall), block))
            };
            let mut placed: Vec<_> = blocks.into_iter().filter_map(place).collect();
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (at, size, block) in &mut placed {
                    block.prepaint_as_root(*at, (*size).into(), window, cx);
                }
            });
            placed
        };
        canvas(prepaint, |bounds, blocks, window, cx| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (_, _, mut block) in blocks {
                    block.paint(window, cx);
                }
            });
        })
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn render_block(&self, answer: Answer, shown: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (accent, muted, danger) = (theme.primary, theme.muted_foreground, theme.danger);
        let panel = v_flex()
            .id(("block", answer.id))
            .size_full()
            .pl_3()
            .border_l_2()
            .border_color(accent)
            .rounded_r_md()
            .bg(theme.tab_bar)
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size * 0.92)
            .block_mouse_except_scroll();
        let body = |name: String, text: AnyElement| {
            div()
                .id("text")
                .role(Role::Label)
                .aria_label(name)
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .child(div().whitespace_nowrap().child(text))
        };
        let steps = match shown {
            Shown::Steps(steps) => steps,
            Shown::Block(text) => {
                return panel
                    .child(body(
                        text.to_string(),
                        StyledText::new(text.clone()).into_any_element(),
                    ))
                    .into_any_element();
            }
            _ => return Empty.into_any_element(),
        };
        let marked = HighlightStyle {
            color: Some(accent),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(accent.opacity(0.6)),
                wavy: false,
            }),
            ..Default::default()
        };
        let operators = steps.shown.operators();
        let ranges: Vec<_> = operators.iter().map(|(range, _)| range.clone()).collect();
        let spots: Vec<Spot> = operators
            .into_iter()
            .map(|(_, spot)| spot.clone())
            .collect();
        let text = StyledText::new(steps.shown.text.clone())
            .with_highlights(ranges.iter().map(|range| (range.clone(), marked)));
        let named: Vec<_> = ranges.iter().cloned().zip(spots.clone()).collect();
        let (this, into) = (cx.weak_entity(), answer.clone());
        let text = InteractiveText::new("macros", text)
            .on_click(ranges, move |ix, _, cx| {
                this.update(cx, |this, cx| {
                    this.step_into_macro(&into, spots[ix].start, cx)
                })
                .ok();
            })
            .tooltip(move |at, window, cx| {
                let (_, spot) = named.iter().find(|(range, _)| range.contains(&at))?;
                let name = format!("Expand {}", spot.name);
                Some(gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx))
            });
        let hint = div()
            .text_xs()
            .font_family(theme.font_family.clone())
            .text_color(if steps.problem.is_some() {
                danger
            } else {
                muted
            })
            .child(steps.hint().to_string());
        let back = Button::new("step-back")
            .xsmall()
            .ghost()
            .label("Step back")
            .disabled(!steps.can_go_back())
            .on_click(cx.listener(move |this, _, _, cx| this.step_back(&answer, cx)));
        panel
            .child(
                h_flex()
                    .flex_none()
                    .justify_between()
                    .pr_2()
                    .child(hint)
                    .child(back),
            )
            .child(body(steps.shown.text.to_string(), text.into_any_element()))
            .into_any_element()
    }
}

/// Asks Lisp to expand a form one step. The error is also why it is no macro form.
fn expand(
    form: &str,
    package: &str,
    cx: &App,
) -> impl Future<Output = Result<Expansion, String>> + use<> {
    let op = Op::Macrostep {
        form: form.into(),
        package: package.into(),
    };
    let reply = core::lisp(op, cx);
    async move {
        match reply.await? {
            Reply::Expansion { text, macros } => Ok(Expansion {
                text,
                macros: macros
                    .into_iter()
                    .map(|m| Spot {
                        name: m.name,
                        start: m.start,
                    })
                    .collect(),
            }),
            Reply::Text { text } => Err(text),
            _ => Err("No expansion".into()),
        }
    }
}
