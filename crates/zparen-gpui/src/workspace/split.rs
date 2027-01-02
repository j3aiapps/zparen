//! The open files in one pane or in two side by side, and the Markdown preview over an editor.
//!
//! A file in both panes has two tabs, each with its own editor. They share the text and its undo.

use super::*;
use crate::preview::{self, Target};

/// A tab on its way to another place.
struct DraggedTab {
    editor: EntityId,
    name: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .text_sm()
            .child(self.name.clone())
    }
}

impl Workspace {
    /// The tabs that show the file at `path`: none, one, or one in each pane.
    pub(super) fn tabs_of(&self, path: &Path) -> Vec<usize> {
        let tabs = self.tabs.iter().enumerate();
        tabs.filter(|(_, tab)| tab.path == path)
            .map(|(ix, _)| ix)
            .collect()
    }

    /// The other pane's tab for the same file.
    pub(super) fn twin(&self, ix: usize) -> Option<usize> {
        let tabs = self.tabs_of(&self.tabs[ix].path);
        tabs.into_iter().find(|other| *other != ix)
    }

    pub(super) fn position(&self, editor: EntityId) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.editor.entity_id() == editor)
    }

    /// The names of the files with unsaved edits that `which` accepts, each once.
    pub(super) fn unsaved(&self, which: impl Fn(&FileTab) -> bool) -> Vec<String> {
        let tabs = self.tabs.iter().filter(|t| t.changed && which(t));
        let names: BTreeMap<_, _> = tabs.map(|t| (&t.path, t.name().to_string())).collect();
        names.into_values().collect()
    }

    /// Whether the file is for reading only: SBCL's own sources, for example, which every
    /// project uses.
    pub(super) fn read_only(&self, path: &Path) -> bool {
        self.project.is_some() && !self.in_project(path)
    }

    /// Whether the active file is for reading only. The status bar then says so.
    pub(super) fn locked(&mut self, cx: &mut Context<Self>) -> bool {
        let tab = self.tabs.get(self.active);
        let Some(tab) = tab.filter(|t| self.read_only(&t.path)) else {
            return false;
        };
        self.message = format!("{} is outside the project, so it is read-only", tab.name()).into();
        cx.notify();
        true
    }

    /// Follows the panes after what they show changed.
    pub(super) fn panes_changed(&mut self, cx: &mut Context<Self>) {
        let active = self.panes.active().and_then(|key| self.position(key));
        self.active = active.unwrap_or(self.tabs.len());
        self.problem_box = None;
        self.rename_box = None;
        self.doc_tip = None;
        self.mark_active_file(cx);
        self.follow_package(cx);
        if let Some(ix) = active {
            self.mark_matches(ix, cx);
        }
        cx.notify();
    }

    /// Commands act on the editor that has the focus.
    pub(super) fn editor_focused(&mut self, editor: EntityId, cx: &mut Context<Self>) {
        if self.panes.active() != Some(editor) {
            self.panes.show(editor);
            self.panes_changed(cx);
        }
    }

    fn previewed(&self, tab: &FileTab) -> bool {
        self.previews.contains(&tab.path)
    }

    /// What has the focus while the active file has it: its editor, or its preview.
    pub(super) fn active_focus(&self, cx: &App) -> Option<FocusHandle> {
        let tab = self.tabs.get(self.active)?;
        Some(if self.previewed(tab) {
            self.preview_focus.clone()
        } else {
            tab.editor.focus_handle(cx)
        })
    }

    pub(super) fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_focus(cx) {
            Some(focus) => focus.focus(window, cx),
            None if self.project.is_none() => self.home.focus(window, cx),
            None if self.panel != Panel::Repl => self.home.focus(window, cx),
            None => self
                .shown_repl()
                .update(cx, |repl, cx| repl.focus(window, cx)),
        }
    }

    fn focus_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.panes.focus(pane);
        self.panes_changed(cx);
        self.focus_active(window, cx);
    }

    pub(super) fn first_pane(&mut self, _: &FirstPane, w: &mut Window, cx: &mut Context<Self>) {
        self.focus_pane(0, w, cx);
    }

    pub(super) fn second_pane(&mut self, _: &SecondPane, w: &mut Window, cx: &mut Context<Self>) {
        self.focus_pane(1, w, cx);
    }

    /// Shows the active file in a second pane too, or goes to the other pane.
    pub(super) fn split(&mut self, _: &SplitEditor, window: &mut Window, cx: &mut Context<Self>) {
        if self.panes.all().len() > 1 {
            return self.focus_pane(1 - self.panes.focused(), window, cx);
        }
        if let Some(tab) = self.tabs.get(self.active) {
            let (path, saved) = (tab.path.clone(), tab.saved.clone());
            self.add_tab_in(1, path, saved, window, cx);
        }
    }

    /// Puts all tabs in one pane.
    pub(super) fn join_panes(&mut self, _: &JoinPanes, w: &mut Window, cx: &mut Context<Self>) {
        let Some(second) = self.panes.all().get(1).cloned() else {
            return;
        };
        let shown = self.tabs.get(self.active).map(|t| t.path.clone());
        for key in second.files {
            self.move_tab(key, 0, None, cx);
        }
        let shown = shown.and_then(|path| self.tabs_of(&path).first().copied());
        if let Some(ix) = shown {
            self.show_tab(ix, w, cx);
        }
    }

    /// Moves a tab to a pane, before the tab at `at` or last. A file has one tab in a pane.
    fn move_tab(&mut self, key: EntityId, pane: usize, at: Option<usize>, cx: &mut Context<Self>) {
        let Some(ix) = self.position(key) else {
            return;
        };
        let twin = self.twin(ix).map(|ix| self.tabs[ix].editor.entity_id());
        match twin.filter(|_| self.panes.of(key) != Some(pane)) {
            Some(twin) => {
                self.panes.put(twin, pane, at);
                self.drop_tab(key, cx);
            }
            None => self.panes.put(key, pane, at),
        }
        self.panes_changed(cx);
    }

    pub(super) fn move_to_other_pane(
        &mut self,
        _: &MoveToOtherPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.panes.active().filter(|_| self.panes.all().len() > 1) {
            self.move_tab(key, 1 - self.panes.focused(), None, cx);
            self.focus_active(window, cx);
        }
    }

    fn drop_on_editor(
        &mut self,
        key: EntityId,
        pane: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.panes.of(key);
        if from == Some(pane) {
            return;
        }
        // The only file shows in both panes, so that the first is not empty.
        if from.is_some_and(|from| self.panes.all()[from].files.len() == 1)
            && self.panes.all().len() == 1
        {
            return self.split(&SplitEditor, window, cx);
        }
        self.move_tab(key, pane, None, cx);
        self.focus_active(window, cx);
    }

    /// Where a tab can be dropped on an editor: on its other half, or on the other pane.
    fn render_drop_zones(&self, pane: usize, cx: &mut Context<Self>) -> Vec<Div> {
        let zone = |to: usize, cx: &mut Context<Self>| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .drag_over::<DraggedTab>(|style, _, _, cx| {
                    style.bg(cx.theme().primary.opacity(0.12))
                })
                .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
                    this.drop_on_editor(tab.editor, to, window, cx)
                }))
        };
        if self.panes.all().len() > 1 {
            vec![zone(pane, cx).left_0()]
        } else {
            vec![zone(1, cx).left(relative(0.5))]
        }
    }

    pub(super) fn render_tabs(&self, pane: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = &self.panes.all()[pane];
        let focused = self.panes.focused() == pane;
        let keys = shown.files.clone();
        let tabs = keys.iter().enumerate().filter_map(|(at, key)| {
            let ix = self.position(*key)?;
            let tab = &self.tabs[ix];
            // A dot marks unsaved changes.
            let label = if tab.changed {
                format!("{} •", tab.name())
            } else {
                tab.name().to_string()
            };
            let key = *key;
            let close = Button::new(("close", at))
                .ghost()
                .xsmall()
                .icon(IconName::Close)
                .tooltip(format!("Close {}", tab.name()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_file(key, window, cx);
                }));
            let locked = self.read_only(&tab.path);
            let mut about = tab.path.display().to_string();
            if locked {
                about.push_str("\nRead-only: outside the project");
            }
            let dragged = DraggedTab {
                editor: key,
                name: tab.name(),
            };
            let lock = Icon::new(gpui_kit::assets::IconName::Lock)
                .xsmall()
                .text_color(cx.theme().muted_foreground);
            Some(
                Tab::new()
                    .label(label)
                    .when(locked, |tab| tab.prefix(div().pl_2().child(lock)))
                    .suffix(close)
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(about.clone()).build(window, cx)
                    })
                    .on_drag(dragged, |tab, _, _, cx| {
                        cx.new(|_| DraggedTab {
                            editor: tab.editor,
                            name: tab.name.clone(),
                        })
                    })
                    .drag_over::<DraggedTab>(|style, _, _, cx| {
                        style.border_l_2().border_color(cx.theme().primary)
                    })
                    .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
                        this.move_tab(tab.editor, pane, Some(at), cx);
                        this.focus_active(window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| this.close_file(key, window, cx)),
                    ),
            )
        });
        let tabs: Vec<_> = tabs.collect();
        let selected = shown
            .shown
            .and_then(|key| keys.iter().position(|k| *k == key));
        let end = div()
            .id("after-tabs")
            .h_full()
            .flex_1()
            .min_w(px(24.))
            .drag_over::<DraggedTab>(|style, _, _, cx| {
                style.border_l_2().border_color(cx.theme().primary)
            })
            .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
                this.move_tab(tab.editor, pane, None, cx);
                this.focus_active(window, cx);
            }));
        let bar = TabBar::new("files-open")
            .children(tabs)
            .last_empty_space(end)
            .on_click(cx.listener(move |this, at: &usize, window, cx| {
                if let Some(ix) = keys.get(*at).and_then(|key| this.position(*key)) {
                    this.show_tab(ix, window, cx);
                }
            }));
        let bar = match selected {
            Some(at) => bar.selected_index(at),
            None => bar,
        };
        div().when(!focused, |bar| bar.opacity(0.6)).child(bar)
    }

    pub(super) fn render_editor(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.panes.all().len() == 1 {
            return self.render_pane(0, window, cx).into_any_element();
        }
        let panes = (0..2).map(|pane| resizable_panel().child(self.render_pane(pane, window, cx)));
        h_resizable("panes")
            .children(panes.collect::<Vec<_>>())
            .into_any_element()
    }

    /// The parts that go over an editor, or its preview, in every pane.
    pub(super) fn render_over_editor(
        &self,
        pane: usize,
        tab: &FileTab,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        if preview::is_markdown(&tab.path) {
            let shown = self.previewed(tab);
            if shown {
                parts.push(self.render_preview(pane, tab, cx).into_any_element());
            }
            let key = tab.editor.entity_id();
            let toggle = Button::new("preview")
                .small()
                .outline()
                .label(if shown { "Edit" } else { "Preview" })
                .tooltip("Show it rendered, or as text")
                .on_click(
                    cx.listener(move |this, _, window, cx| this.toggle_preview_of(key, window, cx)),
                );
            let place = div().absolute().top_2().right_4().occlude();
            parts.push(place.child(toggle).into_any_element());
        }
        let zones = self.render_drop_zones(pane, cx).into_iter();
        parts.extend(zones.map(IntoElement::into_any_element));
        parts
    }

    fn render_preview(
        &self,
        pane: usize,
        tab: &FileTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (workspace, path) = (cx.weak_entity(), tab.path.clone());
        let follow =
            move |link: &SharedString, window: &mut Window, cx: &mut App| match preview::target(
                &path, link,
            ) {
                Target::Web => cx.open_url(link),
                Target::File(path) => {
                    let open = |this: &mut Self, cx: &mut Context<Self>| {
                        this.remember_place(cx);
                        this.open_file(path, window, cx);
                    };
                    workspace.update(cx, open).ok();
                }
                Target::Nowhere => {}
            };
        let text = tab.edits.text().to_string();
        let key = tab.editor.entity_id();
        let theme = cx.theme();
        div()
            .id("markdown-preview")
            .when(self.panes.focused() == pane, |view| {
                view.track_focus(&self.preview_focus)
            })
            .occlude()
            // The pane under the preview does not get the click.
            .on_any_mouse_down(cx.listener(move |this, _, window, cx| {
                if this.panes.active() != Some(key) {
                    this.editor_focused(key, cx);
                    this.focus_active(window, cx);
                }
            }))
            .absolute()
            .inset_0()
            .overflow_y_scroll()
            .bg(theme.background)
            .px_8()
            .pt_6()
            .pb_12()
            .child(div().max_w(px(760.)).child(preview::render(
                ("preview", tab.editor.entity_id()),
                text,
                follow,
            )))
    }

    pub(super) fn toggle_preview(
        &mut self,
        _: &TogglePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.tabs.get(self.active);
        match tab.filter(|tab| preview::is_markdown(&tab.path)) {
            Some(tab) => self.toggle_preview_of(tab.editor.entity_id(), window, cx),
            None => cx.propagate(),
        }
    }

    fn toggle_preview_of(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.position(key) else { return };
        let path = self.tabs[ix].path.clone();
        if !self.previews.remove(&path) {
            self.previews.insert(path);
        }
        self.show_tab(ix, window, cx);
    }
}
