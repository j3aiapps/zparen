//! What a right-click in a file offers: for the selection, or for the form and the name at
//! the pointer. The items are the window's own commands, so the menu and the keys agree.

use super::*;
use gpui_kit::component::input::{Copy, Cut, Paste};
use gpui_kit::component::native_menu::NativeMenu;

/// An item, or None for a line between two groups.
type Item = Option<(&'static str, Box<dyn Action>)>;

/// What the menu is about.
struct About {
    /// None for a file that is not code.
    dialect: Option<Dialect>,
    selected: bool,
    name: bool,
    read_only: bool,
    /// Whether Lisp traces and profiles, and whether it shows machine code.
    sbcl: bool,
    disassembles: bool,
    /// Whether the name is of a traced function.
    traced: bool,
}

fn items(about: &About) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut add = |name: &'static str, action: Box<dyn Action>| items.push(Some((name, action)));
    let common_lisp = about.dialect == Some(Dialect::CommonLisp);
    if about.dialect.is_some() {
        let [explain, review] = match about.selected {
            true => ["Explain This Code", "Review and Fix This Code"],
            false => ["Explain This Form", "Review and Fix This Form"],
        };
        add(explain, Box::new(ExplainCode));
        if !about.read_only {
            add(review, Box::new(ReviewCode));
        }
        add("Ask Assistant About It…", Box::new(AskAboutCode));
        items.push(None);
        let mut add =
            |name: &'static str, action: Box<dyn Action>| items.push(Some((name, action)));
        if about.selected {
            add("Evaluate Selection", Box::new(EvaluateForm));
            add("Compile Selection", Box::new(CompileForm));
            if common_lisp {
                add("Inspect Value", Box::new(InspectSymbol));
            }
            if common_lisp && about.sbcl {
                add("Profile Selection", Box::new(ProfileForm));
            }
        } else {
            add("Evaluate Form", Box::new(EvaluateForm));
            add("Compile Form", Box::new(CompileForm));
            add("Expand Macro", Box::new(ExpandMacro));
            if common_lisp && about.name {
                add("Inspect", Box::new(InspectSymbol));
            }
            if common_lisp && about.sbcl {
                add("Profile Form", Box::new(ProfileForm));
            }
        }
        if about.name && !about.selected {
            items.push(None);
            let mut add =
                |name: &'static str, action: Box<dyn Action>| items.push(Some((name, action)));
            add("Go to Definition", Box::new(FindDefinition));
            add("Find References", Box::new(FindReferences));
            add("Describe Symbol", Box::new(Describe));
            add("Show Documentation", Box::new(ShowDocs));
            if common_lisp && !about.read_only {
                add("Rename Symbol…", Box::new(RenameSymbol));
            }
            if common_lisp && about.sbcl {
                let trace = if about.traced {
                    "Stop Tracing Function"
                } else {
                    "Trace Function"
                };
                add(trace, Box::new(ToggleTrace));
            }
            if common_lisp && about.disassembles {
                add("Disassemble Function", Box::new(Disassemble));
            }
        }
        items.push(None);
    }
    if about.selected {
        if !about.read_only {
            items.push(Some(("Cut", Box::new(Cut))));
        }
        items.push(Some(("Copy", Box::new(Copy))));
    }
    if !about.read_only {
        items.push(Some(("Paste", Box::new(Paste))));
    }
    // A file for reading only can leave a line with nothing after it.
    if items.last().is_some_and(Option::is_none) {
        items.pop();
    }
    items
}

impl Workspace {
    pub(super) fn context_menu(&self, cx: &App) -> NativeMenu {
        let menu = NativeMenu::new();
        let Some(tab) = self.tabs.get(self.active) else {
            return menu;
        };
        let state = tab.editor.read(cx);
        let name = self.name_at(state.cursor(), cx);
        let traces = self.traces.read(cx);
        let about = About {
            dialect: tab.dialect,
            selected: !state.selected_range().is_empty(),
            read_only: self.read_only(&tab.path),
            sbcl: self.on_sbcl(cx),
            disassembles: self.disassembles(cx),
            traced: name.as_ref().is_some_and(|(name, _)| traces.traces(name)),
            name: name.is_some(),
        };
        items(&about)
            .into_iter()
            .fold(menu, |menu, item| match item {
                Some((name, action)) => menu.menu(name, action),
                None => menu.separator(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{About, Dialect, items};

    fn names(dialect: Option<Dialect>, selected: bool, name: bool) -> String {
        let about = About {
            dialect,
            selected,
            name,
            read_only: false,
            sbcl: true,
            disassembles: true,
            traced: false,
        };
        let names = items(&about);
        let names = names.iter().map(|i| i.as_ref().map_or("-", |i| i.0));
        names.collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn items_are_for_what_was_clicked() {
        assert_eq!(
            names(Some(Dialect::CommonLisp), false, true),
            "Explain This Form, Review and Fix This Form, Ask Assistant About It…, -, \
             Evaluate Form, Compile Form, Expand Macro, Inspect, Profile Form, -, \
             Go to Definition, Find References, Describe Symbol, Show Documentation, Rename Symbol…, \
             Trace Function, Disassemble Function, -, Paste"
        );
        assert_eq!(
            names(Some(Dialect::CommonLisp), true, true),
            "Explain This Code, Review and Fix This Code, Ask Assistant About It…, -, \
             Evaluate Selection, Compile Selection, Inspect Value, Profile Selection, -, Cut, Copy, Paste"
        );
        assert_eq!(
            names(Some(Dialect::Racket), false, false),
            "Explain This Form, Review and Fix This Form, Ask Assistant About It…, -, \
             Evaluate Form, Compile Form, Expand Macro, -, Paste"
        );
        assert_eq!(names(None, true, false), "Cut, Copy, Paste");
    }

    #[test]
    fn a_file_for_reading_only_offers_no_edits() {
        let about = |dialect, selected| About {
            dialect,
            selected,
            name: true,
            sbcl: true,
            disassembles: true,
            read_only: true,
            traced: true,
        };
        let names = |about| {
            let items = items(&about).into_iter();
            items.map(|i| i.map_or("-", |i| i.0)).collect::<Vec<_>>()
        };
        let form = names(about(Some(Dialect::CommonLisp), false));
        assert!(!form.contains(&"Rename Symbol…"));
        assert_eq!(
            form[..3],
            ["Explain This Form", "Ask Assistant About It…", "-"]
        );
        assert_eq!(
            form[form.len() - 2..],
            ["Stop Tracing Function", "Disassemble Function"]
        );
        assert_eq!(names(about(None, true)), ["Copy"]);
        assert!(names(about(None, false)).is_empty());
    }

    #[test]
    fn a_lisp_without_the_tools_has_no_items_for_them() {
        let about = |sbcl, disassembles| About {
            dialect: Some(Dialect::CommonLisp),
            selected: false,
            name: true,
            sbcl,
            disassembles,
            read_only: false,
            traced: false,
        };
        let tools = |about: &About| {
            let items = items(about).into_iter().flatten().map(|item| item.0);
            let of = [
                "Profile Form",
                "Trace Function",
                "Disassemble Function",
                "Inspect",
            ];
            items.filter(|name| of.contains(name)).collect::<Vec<_>>()
        };
        let all = [
            "Inspect",
            "Profile Form",
            "Trace Function",
            "Disassemble Function",
        ];
        assert_eq!(tools(&about(true, true)), all);
        assert_eq!(
            tools(&about(false, true)),
            ["Inspect", "Disassemble Function"]
        );
        assert_eq!(tools(&about(false, false)), ["Inspect"]);
    }
}
