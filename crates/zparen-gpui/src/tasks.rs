//! The programs and loads that run by name, such as `build my-app`, and the Output panel,
//! which shows what the last one printed.

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use zparen_core::workbench::AppEvent;

/// The oldest output of a task goes when there is more than this, and this much stays.
const LIMIT: usize = 4_000_000;
const KEEP: usize = 2_000_000;

struct Job {
    name: String,
    output: String,
    /// None while it runs, and then whether it worked.
    ended: Option<bool>,
}

pub struct Tasks {
    jobs: Vec<Job>,
    /// The name of the job that the panel shows.
    shown: Option<String>,
    log: Entity<EditorState>,
    /// The job that the log has, and how much of its output.
    drawn: (Option<String>, usize),
    drawing: bool,
    window: AnyWindowHandle,
}

impl Tasks {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let log = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .indent_guides(false)
                .soft_wrap(true)
                .scroll_beyond_last_line(Some(0))
        });
        log.update(cx, |log, cx| log.set_readonly(true, cx));
        Self {
            jobs: Vec::new(),
            shown: None,
            log,
            drawn: (None, 0),
            drawing: false,
            window: window.window_handle(),
        }
    }

    fn job(&mut self, name: &str) -> &mut Job {
        let ix = self.jobs.iter().position(|job| job.name == name);
        let ix = ix.unwrap_or_else(|| {
            self.jobs.push(Job {
                name: name.into(),
                output: String::new(),
                ended: None,
            });
            self.jobs.len() - 1
        });
        &mut self.jobs[ix]
    }

    /// Starts the output of `name` afresh, and shows it.
    pub fn start(&mut self, name: &str, cx: &mut Context<Self>) {
        self.jobs.retain(|job| job.name != name);
        self.job(name);
        self.shown = Some(name.into());
        self.drawn = (None, 0);
        self.draw_soon(cx);
    }

    pub fn finish(&mut self, name: &str, ok: bool, cx: &mut Context<Self>) {
        self.job(name).ended = Some(ok);
        cx.notify();
    }

    pub fn print(&mut self, name: &str, text: &str, cx: &mut Context<Self>) {
        let output = &mut self.job(name).output;
        output.push_str(text);
        if output.len() > LIMIT {
            *output = newest(output, KEEP).into();
            self.drawn = (None, 0);
        }
        self.draw_soon(cx);
    }

    pub fn app_event(&mut self, event: &AppEvent, cx: &mut Context<Self>) {
        match event {
            AppEvent::TaskOutput { task, text } => self.print(task, text, cx),
            AppEvent::TaskFinished { task, ok, .. } => self.finish(task, *ok, cx),
            _ => {}
        }
    }

    pub fn running(&self, name: &str) -> bool {
        let mut running = self.jobs.iter().filter(|job| job.ended.is_none());
        running.any(|job| job.name == name)
    }

    pub fn any_running(&self) -> bool {
        self.jobs.iter().any(|job| job.ended.is_none())
    }

    fn shown_job(&self) -> Option<&Job> {
        let shown = self.shown.as_ref()?;
        self.jobs.iter().find(|job| job.name == *shown)
    }

    /// Whether Clear has something to do. A task that runs keeps its output.
    pub fn can_clear(&self) -> bool {
        self.shown_job().is_some_and(|job| job.ended.is_some())
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.jobs.retain(|job| job.ended.is_none());
        if self.shown_job().is_none() {
            self.shown = None;
        }
        self.draw_soon(cx);
    }

    /// All output that comes in now is one edit of the log, and an edit needs the window.
    fn draw_soon(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if std::mem::replace(&mut self.drawing, true) {
            return;
        }
        let (this, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let draw = |_, window: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.draw(window, cx)).ok()
            };
            window.update(cx, draw).ok();
        });
    }

    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drawing = false;
        let job = self.shown_job();
        let (name, output) = match job {
            Some(job) => (Some(job.name.clone()), job.output.as_str()),
            None => (None, ""),
        };
        let from = if self.drawn.0 == name {
            self.drawn.1
        } else {
            0
        };
        let (more, end) = (output[from..].to_string(), output.len());
        self.log.update(cx, |log, cx| {
            if from == 0 {
                log.set_value(more, window, cx);
            } else if !more.is_empty() {
                let selections = log.selections();
                log.set_selected_range(from..from, cx);
                log.insert(more, window, cx);
                log.set_selections(selections, cx);
            }
            log.set_scroll_y_f64(f64::from(f32::MIN), cx);
        });
        self.drawn = (name, end);
    }
}

/// The end of `text`, from the start of a line, with at most `size` bytes.
fn newest(text: &str, size: usize) -> &str {
    let mut from = text.len().saturating_sub(size);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    match text[from..].find('\n') {
        Some(line) if from > 0 => &text[from + line + 1..],
        _ => &text[from..],
    }
}

impl Render for Tasks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel = v_flex().size_full().bg(theme.background).text_sm();
        let Some(job) = self.shown_job() else {
            return panel
                .p_3()
                .text_color(theme.muted_foreground)
                .child("Builds and dependency installs show here.");
        };
        let (color, state) = match job.ended {
            None => (theme.warning, "running…"),
            Some(true) => (theme.success, "finished"),
            Some(false) => (theme.danger, "failed"),
        };
        let panel = panel.child(
            div()
                .flex_none()
                .px_3()
                .py_1p5()
                .text_color(color)
                .child(format!("{} · {state}", job.name)),
        );
        // The running Lisp does this, and its output belongs to the REPL.
        if job.output.is_empty() && job.name.starts_with("load ") {
            return panel.child(
                div()
                    .px_3()
                    .text_color(theme.muted_foreground)
                    .child("Its output is in the REPL."),
            );
        }
        panel.child(
            div()
                .flex_1()
                .min_h_0()
                .font_family(theme.mono_font_family.clone())
                .text_size(theme.mono_font_size)
                .child(
                    Editor::new(&self.log)
                        .h_full()
                        .appearance(false)
                        .aria_label("Output"),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::newest;

    #[test]
    fn long_output_keeps_its_last_lines() {
        assert_eq!(newest("one\ntwo\nthree\n", 8), "three\n");
        assert_eq!(newest("one\ntwo\n", 100), "one\ntwo\n");
        assert_eq!(newest("λλλλ", 3), "λ");
        assert_eq!(newest("", 3), "");
    }
}
