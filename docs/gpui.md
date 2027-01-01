# The native UI

`crates/zparen-gpui` is ZParen's UI on [GPUI Kit](https://github.com/longbridge/gpui-kit).
It runs `zparen-core` in the same process. The releases have this app. The earlier Tauri app does not use it.

    cargo run -p zparen-gpui -- path/to/project

`scripts/bundle-gpui.sh` builds the Mac app into `target/gpui/ZParen.app`, with an SBCL, the Community Spec and an ad hoc
signature. The version comes from `crates/zparen-gpui/Cargo.toml`. `scripts/sign.sh` signs the app for others.
`scripts/package-linux.sh` makes the Linux packages. See [Develop and release](development.md).

## Parts

- `core.rs` runs the Workbench on Tokio threads and returns its replies as GPUI tasks. It also finds what the app
  carries: beside an installed program, or else in the source folder.
- `lisp.rs` reads Common Lisp, Scheme and Racket text. Colors, the form at the cursor and the package all come from it.
- `tree.rs` parses the text into forms. `scope.rs` finds local names in it.
- `indent.rs` indents code. `indent-rules.json` has its rules. They match `src/editor/indent.ts`.
- `colors.rs` colors code. `themes/` has the light and the dark theme.
- `structural.rs` has the structural commands with their keys. `workspace/structure.rs` runs them.
- `vim/` is the Vim engine, without a window. `vim_keys.rs` connects it to an editor.
  `workspace/vim.rs` does that for the open files, and `repl.rs` for the REPL.
- `emacs.rs` follows Emacs key sequences. `workspace/emacs.rs` runs them, ahead of Vim.
- `rename.rs` works out what a rename changes. `workspace/rename.rs` has the box for the new name,
  asks Lisp, and writes the files of a rename across the project.
- `results.rs` keeps what Lisp answered about each form, and the steps of a macro expansion.
  `workspace/evaluate.rs` runs the code at the cursor and draws the blocks under it.
- `help.rs` has the documentation box and the argument list in the status bar.
- `semantic.rs` colors the heads of forms by what the running Lisp knows. Call its `code_changed` when code in Lisp changes.
- `guides.rs` draws the lines under open parens.
- `comment.rs` makes lines comments and back.
- `git.rs` compares a text with the last commit. `workspace/changes.rs` marks and shows what changed,
  and gives the file tree its git letters.
- `workspace/context_menu.rs` has the right-click menu of a file.
- `workspace/project.rs` opens, makes and closes projects. The core's status event says which project is open;
  `adopt_project` drops the state of the old one. New state of a project must be dropped there too.
- `workspace/files.rs` makes, renames and trashes files from the tree. `path_moved` carries over what is known of a
  file by its path. New state that is kept by path must move there too.
- `systems.rs` has the project's systems and its startup image: the list under the files, the button in the title bar and
  the rows in Settings. `tasks.rs` keeps what tasks print and draws the Output panel. `loaded.rs` remembers in
  `loaded.json` which systems to load again. `workspace/title_bar.rs` draws the title bar.
- `packages.rs` is the Packages panel of the sidebar, and `package_picker.rs` the box that finds a dependency to add.
  `systems.rs` keeps the dependencies and runs their tasks. `manifest.rs` changes the text of `.asd`, `info.rkt` and
  `Akku.manifest`, and `workspace/packages.rs` puts the change in the open tab and the file.
- `welcome.rs` shows with no project. `new_project.rs` is the dialog. `recent.rs` keeps the recent projects in
  `recent.json`. `window_state.rs` keeps the window's place in `window.json`, which the Tauri app reads too.
- `palette.rs` is the palette: commands, files or definitions. `shortcuts.rs` lists the keys, which it reads from
  the key bindings. A test fails if a bound command is not in the list. `workspace/palette.rs` opens both over the window.
- `panes.rs` has which files each pane shows. `workspace/split.rs` draws the tabs and moves them.
  A file in both panes has two `FileTab`s with one undo history. Use `tabs_of(path)` for a change to a file,
  and `position(editor)` for a change to one tab. Before a command edits the text, it asks `locked`.
- `preview.rs` shows a Markdown file rendered.
- `edits.rs` has undo, and `parinfer.rs` keeps parentheses balanced.
- `assist.rs` gives editors completions and documentation from the running Lisp.
- `repl.rs` is a REPL. `transcript.rs` knows what each part of its transcript is, and `values.rs` keeps the results in its input.
  `history.rs` has the earlier inputs of all REPLs and the box that searches them, and `repl_menu.rs` the menu.
  `workspace/repls.rs` opens more REPLs, and follows or changes the package. `Workspace::repl` is the main one,
  which gets all messages. Use `shown_repl` for a command that acts on what the user sees.
- `plugins.rs` keeps what the plugins in Lisp add, and has their settings page. `workspace/plugins.rs` runs their
  commands and save hooks. An answer from Lisp is a list of effects: `edited` makes the edits on a copy of the text.
- `debugger.rs` is the debugger panel. `summary.rs` reads the error summary for it, as `src/ui/debuggerSummary.ts` does.
- `workspace/right.rs` is the column at the right. It shows one view at a time, with a tab for each one opened.
- `question.rs` draws the questions of `window.prompt` in the theme's colors, on Linux and with the `driver` feature.
  The Mac app uses the dialogs of macOS.
- `workspace/panel_window.rs` shows that column in a window of its own. `native_window.rs` moves that window with the
  main one, on macOS only. The panel's window passes commands on to the main window: those of the menus, of the list of
  shortcuts, and of the keys that work anywhere. A command that is in none of these does nothing there.
  - The panel's window must not read `Workspace` while it draws. GPUI runs `defer_in`, `observe_in` and `spawn_in` in the
    last window that drew with the entity, not in the window that they are given. It draws from `Sides`.
  - A text field works only in the window that it was made for. A view of the column with a field has a `settle`,
    which makes the field again and keeps its text.
- `takeover.rs` reads what the Tauri app kept in its web view, on the first start only: when the data folder has no
  `recent.json`. It writes nothing when the data cannot be read, so the next start tries again. It does nothing when
  `ZPAREN_DATA_DIR` is set.
- `updates.rs` finds a new release, checks its signature and puts it in the place of the app.
  `workspace/updates.rs` asks the user. A build has updates only with `ZPAREN_UPDATE_URL` and `ZPAREN_UPDATE_PUBKEY`.
  A driven window reads both when it starts, for the tests.
- `app_menu.rs` adds the items of each Mac app to the workspace's menus. Call its `show` when a menu changes. It also
  sends ⌘Q and ⌘, to the main window from a window without the workspace, such as Settings.
- `tour.rs` is the Getting Started list. The code that does a step calls `tour::mark`.
- `inspector.rs` is the inspector, in the column at the right.
- `course.rs` has the lessons and reads the progress from git. `course/files.rs` writes a lesson's files, and
  `course/report.rs` reads what Chez says of the tests. `learn.rs` is the panel: it only shows, and sends a `LearnEvent`
  for each thing the user asks. `workspace/learn.rs` takes the steps (`Steps`): it switches branches, loads, checks,
  commits and merges. A step ends with an error when the course's project closes.
- `chat.rs` is the assistant's panel, also there. `conversation.rs` turns the core's events, or a saved conversation,
  into what it shows. `providers.rs` has who answers: the panel and `assistant_page.rs`, the page in Settings, share
  it. `workspace/assistant.rs` has what the window asks the assistant, and what its answers put in the files. An answer
  must load nothing from the web: its pictures show as their descriptions.
- `docs.rs` is the documentation panel, also there. `manual.rs` reads a manual's HTML into blocks, and each
  block is a text view in a virtual list. The Community Spec is read from `src-tauri/clcs`, which
  `scripts/bundle-clcs.sh` makes.
- `settings.rs` keeps the settings on disk, `settings_window.rs` shows them, and `themes.rs` reads the themes.
- `lisp_options.rs` has the part of Settings on the Lisp programs. The core keeps those options in `lisp-options.json`.
- `lisp_profiles.rs` asks the core for the profiles and draws their menu in the title bar. `profiles_page.rs` is
  their page in Settings. The core keeps them in `profiles.json`. `profile.rs` is the profiler, which is not
  related.
- `lambda.rs` shows `lambda` as λ: it hides the text and paints the sign over it.
- `assets.rs` adds the icons that GPUI Kit does not have.
- `nav.rs` finds the place a definition or a search result points to.
- `testing.rs`, `traces.rs` and `profile.rs` each do one job in Lisp and show it in a panel. `tools.rs` has what
  they share, and `workspace/tools.rs` their commands and what they ask of the window.
- `problems.rs` keeps the compiler's notes at their code and lists them.
- `search.rs` is the search panel. It also lists references, and the plan of a rename.
- `workspace.rs` is the window: files, tabs, commands and the status bar.
  `workspace/navigate.rs` goes to places, and `workspace/reindent.rs` indents.
  `workspace/check.rs` checks and compiles, `workspace/inline.rs` shows values and problems at line ends,
  and `workspace/debug.rs` has breakpoints, stepping and the stopped line.

## Keys

| Command | macOS | Linux |
| --- | --- | --- |
| New Project | Cmd-Shift-N | Ctrl-Shift-N |
| Command Palette | Cmd-Shift-P | Ctrl-Shift-P |
| Keyboard Shortcuts | Cmd-Shift-/ | Ctrl-Shift-/ |
| Go to File | Cmd-P | Ctrl-P |
| Go to Definition in File | Cmd-Shift-O | Ctrl-Shift-O |
| Show or Hide Sidebar | Ctrl-Cmd-S | Ctrl-Shift-E |
| Compile File | Cmd-B | Ctrl-Shift-B |
| Go to Definition | F12, Cmd-click | F12, Ctrl-click |
| Find References | Shift-F12 | Shift-F12 |
| Next Problem | F8 | F8 |
| Back, Forward | Ctrl-O, Ctrl-Shift-O | Alt-Left, Alt-Right |
| Search in Project | Cmd-Shift-F | Ctrl-Shift-F |
| Reindent Form | Cmd-Alt-L | Ctrl-Shift-I |
| Rename Symbol | F2 | F2 |
| Evaluate Form | Cmd-Enter | Ctrl-Enter |
| Evaluate Form Before Cursor | Ctrl-X Ctrl-E with Emacs keys | the same |
| Load File Without Compiling | Ctrl-C Ctrl-L with Emacs keys | the same |
| Expand Macro | Cmd-Shift-M | Ctrl-Shift-M |
| Expand All Macros | Cmd-Alt-M | Ctrl-Alt-M |
| Describe Symbol | Cmd-D | Ctrl-D |
| Comment Lines | Cmd-/ | Ctrl-/ |
| Changes Since Last Commit | `,g` with Vim keys, or click a change mark | the same |
| Split Editor, or Go to the Other Pane | Cmd-\ | Ctrl-\ |
| Go to the left or the right pane | Cmd-1, Cmd-2 | Ctrl-1, Ctrl-2 |
| Markdown Preview | Cmd-Shift-V | Ctrl-Shift-V |
| Structural commands | see `COMMANDS` in `structural.rs` | the same, but Expand and Shrink Selection are Alt-Shift-Right and Left |
| Inspect Symbol | Cmd-I | Ctrl-I |
| Show or Hide Inspector | Cmd-Alt-I | Ctrl-Alt-I |
| Set or Remove Breakpoint | Cmd-F8 | Ctrl-F8 |
| Step Into, Over, Out | F7, F8, Shift-F8 | F7, F8, Shift-F8 |
| Continue | F9 | F9 |
| Search REPL History | Ctrl-R in the REPL | the same |
| Settings | Cmd-, | Ctrl-, |

F8 steps while the stepper is stopped. At other times it goes to the next problem.
In the debugger, 0 to 9 choose a restart and q aborts.

## Answers beside the code

A value shows at the end of its form's line, and an expansion under it. The editor keeps empty
rows for a block, and `render_blocks` draws over them. An answer moves with its form. An edit
in the form removes it, and Escape removes all of them.

## Parinfer

`parinfer.rs` calls parinfer-rust in `crates/parinfer-wasm`. The crate also builds as a Rust
library, so there is no WebAssembly here. `edits.rs` follows each editor: it corrects what the
user types and keeps the undo steps. Code that edits the text of an editor must call
`follow_editor` with `By::Command` after the edit. If it does not, Parinfer corrects the edit as
if the user typed it.

A release build ends when Rust code panics, so a test types random text into Parinfer.

## Vim

`vim/mod.rs` takes a key, the text and the cursor. It changes the text and the cursor, and
returns effects such as `Undo` or `Prompt` for the window to do. It counts characters, while
the editor counts bytes.

`vim_keys.rs` sees each key before the key bindings do. A key with Cmd, and a Ctrl key that
is bound for the whole window, stays the app's. Vim's edits go through `edits.rs`, so Parinfer
corrects them, except for `=`, `gc` and the structural commands. A view with such editors
implements `VimHost`. The registers and the searches are the same in all of them.

`vim/cases.json` has 3,533 recorded cases from codemirror-vim, which the current app uses. A test
compares them. `docs/gpui-migration.md` lists where the engine follows Vim instead.

## Drive the window

The tests in `crates/zparen-gpui/tests/window` run the app with folders of its own and use its window through the driver.
They need SBCL. Those for Clozure CL, ECL, Chez, Racket and the course are left out when the program is not installed, and those for the
assistant use the stand-ins in `e2e/`, which need Node. A test that fails leaves a picture in `target/tmp/window`:

    cargo test -p zparen-gpui --features driver --test window -- --test-threads=4

On Linux, use one thread. There a window that opens takes the focus from the others, and their name boxes close.

A test finds an element by its role and its name. An element of our own needs `.role(…)`, `.aria_label(…)` and
`.test_support()` for that; the first two also name it for VoiceOver. A test presses keys one at a time, because the driver
sends the keys of one command in one update of the window, and the editor's changes arrive only after it.

The `driver` feature lets a script use the real window, and draws the app's questions in it. It works in debug builds only,
and it does not take the pointer or the keyboard.

    GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=1200x800 \
      cargo run -p zparen-gpui --features driver -- path/to/project < script.txt

A script has one command on each line:

    wait 7000
    type (+ 1 2)
    key enter
    wait 1000
    appearance dark
    screenshot /tmp/repl.png
    quit

`type` puts its whole text in at once, so Vim does not see it. Use `key` for each key of a Vim command.

The script cannot do a Cmd-click. A window in the background reads the real keyboard for that.
A background window does not draw the selection, so test a selection by typing over it.

## Dependencies

The project does not take releases younger than two weeks. Set
`CARGO_REGISTRY_GLOBAL_MIN_PUBLISH_AGE="14 days"` when you change the lockfile.
