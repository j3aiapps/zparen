//! What Settings says of the Lisp programs: which ones ZParen starts, and how. The core keeps
//! these options, in a file of its own. They count from the next start of Lisp.

use crate::core;
use crate::lisp_profiles;
use crate::workspace::{MainWindow, RestartLisp};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::setting::{
    NumberFieldOptions, SettingField, SettingGroup, SettingItem, SettingPage,
};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::*;
use zparen_core::workbench::{CommonLisp, LispOptions, Request, Response};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Program {
    Sbcl,
    Ccl,
    Ecl,
    Chez,
    Racket,
}

const PROGRAMS: [Program; 5] = [
    Program::Sbcl,
    Program::Ccl,
    Program::Ecl,
    Program::Chez,
    Program::Racket,
];

/// The Lisps that a Common Lisp project can run on, by the name that the menu shows.
pub const COMMON_LISPS: [CommonLisp; 3] = [CommonLisp::Sbcl, CommonLisp::Ccl, CommonLisp::Ecl];

impl Program {
    fn title(self) -> &'static str {
        match self {
            Program::Sbcl => "SBCL",
            Program::Ccl => "Clozure CL",
            Program::Ecl => "ECL",
            Program::Chez => "Chez Scheme",
            Program::Racket => "Racket",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Program::Sbcl => "sbcl",
            Program::Ccl => "ccl",
            Program::Ecl => "ecl",
            Program::Chez => "chez",
            Program::Racket => "racket",
        }
    }

    fn package(self) -> &'static str {
        match self {
            Program::Sbcl => "sbcl",
            Program::Ccl => "clozure-cl",
            Program::Ecl => "ecl",
            Program::Chez => "chezscheme",
            Program::Racket => "minimal-racket",
        }
    }

    fn path(self, options: &mut LispOptions) -> &mut String {
        match self {
            Program::Sbcl => &mut options.sbcl,
            Program::Ccl => &mut options.ccl,
            Program::Ecl => &mut options.ecl,
            Program::Chez => &mut options.chez,
            Program::Racket => &mut options.racket,
        }
    }

    fn about(self, found: Option<&str>) -> String {
        match found {
            Some(path) => format!("Using {path}."),
            None => format!(
                "No {} found. Install it with brew install {}, or choose the program.",
                self.name(),
                self.package()
            ),
        }
    }
}

pub struct LispOptionsPage {
    /// None until the core answers.
    options: Option<LispOptions>,
    /// The programs that ZParen starts now, as in [`PROGRAMS`].
    found: [Option<String>; 5],
    /// Why the bundled SBCL runs in place of the installed one.
    sbcl_note: Option<String>,
    /// Paths as typed. Empty looks in the usual places.
    boxes: [Entity<InputState>; 5],
    error: Option<SharedString>,
    /// Options go to the core one after the other.
    saving: Option<Task<()>>,
    _events: [Subscription; 5],
}

impl LispOptionsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let boxes = PROGRAMS.map(|program| {
            let hint = format!("Find {} on PATH and in Homebrew", program.name());
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        });
        let mut ix = 0;
        let _events = boxes.each_ref().map(|input| {
            let program = PROGRAMS[ix];
            ix += 1;
            cx.subscribe(input, move |this: &mut Self, input, event, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let path = input.read(cx).value().trim().to_string();
                    this.change(|options| *program.path(options) = path, cx);
                }
            })
        });
        let asked = core::request(Request::LispOptions, cx);
        cx.spawn_in(window, async move |this, cx| {
            let reply = asked.await;
            this.update_in(cx, |this, window, cx| {
                this.read(reply, cx);
                let Some(mut options) = this.options.clone() else {
                    return;
                };
                for (program, input) in PROGRAMS.into_iter().zip(&this.boxes) {
                    let path = std::mem::take(program.path(&mut options));
                    input.update(cx, |input, cx| input.set_value(path, window, cx));
                }
            })
        })
        .detach_and_log_err(cx);
        Self {
            options: None,
            found: Default::default(),
            sbcl_note: None,
            boxes,
            error: None,
            saving: None,
            _events,
        }
    }

    fn read(&mut self, reply: Result<Response, String>, cx: &mut Context<Self>) {
        match reply {
            Ok(Response::LispOptions {
                options,
                sbcl,
                sbcl_note,
                ccl,
                ecl,
                chez,
                racket,
            }) => {
                self.options.get_or_insert(options);
                self.sbcl_note = sbcl_note;
                self.found = [sbcl, ccl, ecl, chez, racket];
            }
            Ok(_) => {}
            Err(message) => self.error = Some(message.into()),
        }
        cx.notify();
    }

    /// Changes the options, keeps them, and asks which programs they find.
    fn change(&mut self, change: impl FnOnce(&mut LispOptions), cx: &mut Context<Self>) {
        let Some(options) = &mut self.options else {
            return;
        };
        let old = options.clone();
        change(options);
        if *options == old {
            return;
        }
        let options = options.clone();
        let before = self.saving.take();
        self.error = None;
        self.saving = Some(cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let set = Request::SetLispOptions { options };
            let Ok(set) = this.update(cx, |_, cx| core::request(set, cx)) else {
                return;
            };
            let reply = match set.await {
                Ok(_) => {
                    let ask = |_: &mut Self, cx: &mut Context<Self>| {
                        core::request(Request::LispOptions, cx)
                    };
                    match this.update(cx, ask) {
                        Ok(asked) => asked.await,
                        Err(_) => return,
                    }
                }
                error => error,
            };
            this.update(cx, |this, cx| {
                this.read(reply, cx);
                // The running Lisp may now need a restart, or no longer need one.
                if let Some(profiles) = lisp_profiles::current(cx) {
                    profiles.update(cx, |profiles, cx| profiles.refresh(cx));
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn choose(&mut self, program: Program, window: &Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return Ok(());
            };
            let Some(path) = paths.first().map(|p| p.display().to_string()) else {
                return Ok(());
            };
            this.update_in(cx, |this, window, cx| {
                let input = this.boxes[program as usize].clone();
                input.update(cx, |input, cx| input.set_value(path.clone(), window, cx));
                this.change(|options| *program.path(options) = path, cx);
            })
        })
        .detach_and_log_err(cx);
    }
}

fn program_item(page: &Entity<LispOptionsPage>, program: Program, cx: &App) -> SettingItem {
    let found = page.read(cx).found[program as usize].as_deref();
    let about = match &page.read(cx).sbcl_note {
        Some(note) if program == Program::Sbcl => {
            format!("{note} To use the installed one, choose it here.")
        }
        _ => program.about(found),
    };
    let page = page.clone();
    let field: SettingField<SharedString> = SettingField::render(move |_, _, cx| {
        let input = &page.read(cx).boxes[program as usize];
        let choose = page.clone();
        let label = format!("Choose the {} program", program.name());
        h_flex()
            .gap_2()
            .child(
                Input::new(input)
                    .small()
                    .w_72()
                    .aria_label(format!("{} program", program.title())),
            )
            .child(
                Button::new(("choose", program as usize))
                    .label("Choose…")
                    .accessibility_label(label)
                    .small()
                    .on_click(move |_, window, cx| {
                        choose.update(cx, |page, cx| page.choose(program, window, cx));
                    }),
            )
    });
    SettingItem::new(program.title(), field).description(about)
}

fn switch(
    page: &Entity<LispOptionsPage>,
    title: &'static str,
    about: &'static str,
    field: fn(&mut LispOptions) -> &mut bool,
) -> SettingItem {
    let (shown, changed) = (page.clone(), page.clone());
    let get = move |cx: &App| {
        let mut options = shown.read(cx).options.clone().unwrap_or_default();
        *field(&mut options)
    };
    let set = move |on, cx: &mut App| {
        changed.update(cx, |page, cx| page.change(|o| *field(o) = on, cx));
    };
    let default = *field(&mut LispOptions::default());
    SettingItem::new(title, SettingField::switch(get, set).default_value(default))
        .description(about)
}

/// Chooses the Lisp that Common Lisp projects run on.
fn common_lisp_item(page: &Entity<LispOptionsPage>) -> SettingItem {
    let (shown, changed) = (page.clone(), page.clone());
    let names = COMMON_LISPS.map(|lisp| {
        let name = SharedString::from(lisp.runtime().name());
        (name.clone(), name)
    });
    let get = move |cx: &App| {
        let options = shown.read(cx).options.as_ref();
        options
            .map_or(CommonLisp::Sbcl, |o| o.common_lisp)
            .runtime()
            .name()
            .into()
    };
    let set = move |name: SharedString, cx: &mut App| {
        let mut lisps = COMMON_LISPS.into_iter();
        if let Some(lisp) = lisps.find(|l| name == l.runtime().name()) {
            changed.update(cx, |page, cx| page.change(|o| o.common_lisp = lisp, cx));
        }
    };
    let default = SharedString::from(CommonLisp::Sbcl.runtime().name());
    SettingItem::new(
        "Common Lisp",
        SettingField::dropdown(names.into(), get, set).default_value(default),
    )
    .description(
        "The Lisp that runs Common Lisp projects. Breakpoints, stepping, traces, profiles and \
         startup images need SBCL.",
    )
}

/// Restarts Lisp from the Settings window.
pub fn restart_button() -> Button {
    Button::new("restart-lisp")
        .label("Restart Lisp")
        .small()
        .on_click(|_, _, cx| {
            if let Some(MainWindow(main)) = cx.try_global() {
                let main = *main;
                main.update(cx, |_, window, cx| {
                    window.dispatch_action(RestartLisp.boxed_clone(), cx)
                })
                .ok();
            }
        })
}

fn restart_item(page: &Entity<LispOptionsPage>, cx: &App) -> SettingItem {
    let error = page.read(cx).error.clone();
    SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        let (about, color) = match &error {
            Some(error) => (error.clone(), theme.danger),
            None => (
                "Changes apply the next time Lisp starts.".into(),
                theme.muted_foreground,
            ),
        };
        h_flex()
            .gap_2()
            .child(div().flex_1().text_sm().text_color(color).child(about))
            .child(restart_button())
    })
}

/// Adds the options to the Lisp page.
pub fn groups(page: &Entity<LispOptionsPage>, pages: SettingPage, cx: &App) -> SettingPage {
    if page.read(cx).options.is_none() && page.read(cx).error.is_none() {
        return pages.group(SettingGroup::new().item(SettingItem::render(|_, _, _| "Loading…")));
    }
    let (shown, changed) = (page.clone(), page.clone());
    let heap = SettingField::number_input(
        NumberFieldOptions {
            min: 0.,
            max: 1_048_576.,
            step: 512.,
        },
        move |cx| {
            let options = shown.read(cx).options.as_ref();
            options.map_or(0, |o| o.heap_mb) as f64
        },
        move |megabytes, cx| {
            changed.update(cx, |page, cx| {
                page.change(|o| o.heap_mb = megabytes as u32, cx)
            });
        },
    )
    .default_value(0.);
    pages
        .group(
            SettingGroup::new()
                .title("Programs")
                .item(common_lisp_item(page))
                .items(PROGRAMS.map(|program| program_item(page, program, cx))),
        )
        .group(SettingGroup::new().title("Starting SBCL").items([
            SettingItem::new("Heap in MB", heap)
                .description("SBCL's dynamic space. Leave it at 0 for SBCL's default."),
            switch(
                page,
                "Load ~/.sbclrc",
                "An init file can break the connection ZParen needs, so it is off by default.",
                |o| &mut o.load_userinit,
            ),
            switch(
                page,
                "Compile for debugging",
                "Keeps locals and stepping for code you compile, at some cost in speed. Builds are \
                 not affected.",
                |o| &mut o.debug_code,
            ),
            restart_item(page, cx),
        ]))
}

#[cfg(test)]
mod tests {
    use super::{PROGRAMS, Program};
    use zparen_core::workbench::LispOptions;

    #[test]
    fn each_program_has_its_own_path_and_place() {
        let mut options = LispOptions::default();
        for (ix, program) in PROGRAMS.into_iter().enumerate() {
            assert_eq!(program as usize, ix);
            *program.path(&mut options) = program.name().into();
        }
        assert_eq!(
            [options.sbcl, options.chez, options.racket],
            ["sbcl", "chez", "racket"]
        );
    }

    #[test]
    fn a_missing_program_says_how_to_get_it() {
        assert_eq!(Program::Sbcl.about(Some("/bin/sbcl")), "Using /bin/sbcl.");
        assert_eq!(
            Program::Chez.about(None),
            "No chez found. Install it with brew install chezscheme, or choose the program."
        );
    }
}
