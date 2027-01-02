# Migration to GPUI Kit: what is left

The native UI is `crates/zparen-gpui`. An item is done when it works in the real window
and matches the current app. Differences are listed at the end.

## Done

- [x] Files, tabs, save, close and quit prompts
- [x] Colors for Common Lisp, Scheme and Racket; light and dark themes
- [x] Completions, documentation on hover
- [x] REPL, input requests, basic debugger
- [x] Compile and evaluate a form, compile a file, marks in the editor
- [x] Indentation, reindent form
- [x] Go to definition, references, back and forward
- [x] Search and replace in the project
- [x] Problems list, next problem

## 1. Settings and checking

- [x] Settings kept on disk, and a Settings window
- [x] Check as you type; compile changed forms on save; compile files changed outside
- [x] Fonts, font size, word wrap, themes (built in and `themes/*.json`)
- [x] Problems at line ends; box with Copy and suggested fixes (fixes not yet tried in the window: they need Coalton)
- [x] Question when a file with unsaved edits changes or goes on disk
- [x] The other settings, each with the part it is for
- [x] The Lisp programs, SBCL's heap, `~/.sbclrc` and debug code, with Restart Lisp
  - Not yet tried in the window: Choose…, which opens the system's file dialog, and the heap
- [x] Ask AI to Fix in the problem box

## 2. Debugger and inspector

- [x] Summary in plain words, restarts with values, frames, locals, source, eval in frame
- [x] Return from and restart a frame; keys 0-9, q; several threads
- [x] Breakpoints and stepping
- [x] Inspector: parts, actions, back, forward, refresh
- [x] Restart Lisp while the debugger is open
- [x] The Explain button
- [x] The lesson link in the debugger help

## 3. Editing

- [x] Parinfer, with parinfer-rust from `crates/parinfer-wasm`; dimmed closing parens
- [x] Structural editing: the 16 commands, their keys, and Edit ▸ Structure (Vim's `af`, `ie`, `>)` and so on are in `vim/`)
- [x] Vim keys in the editor, with their setting. `,h` comes with its command
- [x] Vim keys in the REPL, and its transcript as text that the cursor can go through
- [x] Emacs key sequences, with their setting. `C-c C-d h` comes with the documentation panel: give it its action in `emacs.rs`
- [ ] Vim: not yet tried in the window with a composed character (IME) or on Linux
- [x] A long file: with Vim and Parinfer a key takes 22 ms in 10,000 lines and 5 ms in 20 lines (optimized build, two
  draws of the window for each key). Half of an edit is Parinfer, which reads the whole file, as in the current app
- [x] Rename, local and global
- [x] Inline results, eval last form, load file, macro expansion in place
- [x] Expansion in a Scheme or Racket file
- [x] Describe, documentation with Vim's `K`, argument list hints, keyword arguments, colors from the running Lisp, indent guides
- [x] `lambda` as λ, on by default, as now. The owner decided this
- [x] Comment lines; git marks beside lines and in the file tree; changes since the last commit, with Revert
- [x] Context menu in files. It has the assistant's and the documentation's items
- [x] Context menu, tried by hand on a Mac
- [x] Split editor: one file in two panes with one undo, tabs dragged between panes, Join Editor Panes
- [x] Markdown preview, with Lisp colors in code and links to files of the project
- [x] Read-only files outside the project

## 4. Project

- [x] Command palette, Go to File, Go to Definition in File, keyboard shortcuts, hide the sidebar.
  A new command goes in `commands` in `workspace/palette.rs` and in `all` in `shortcuts.rs`
- [x] New project, close project, recent projects, Welcome screen, window state. Quit offers Save All, as now
- [x] The Course template in New Project, and the course on the Welcome screen with its setting
- [x] Tried by hand on a Mac, because the driver cannot use native menus and dialogs: each menu of the menu bar, Open
  Recent, About, the folder choosers, Reveal in Finder, the questions about unsaved edits, Zoom and full screen
- [ ] Not yet tried: the file chooser for Lisp in Settings, Hide, Minimize, and Install with Homebrew
- [x] The first start takes over what the Tauri app keeps in its web view: the settings, the recent projects, the REPL
  history, the loaded systems, the tour, and the lesson shown last. Tried with a copy of real data on a Mac
- [x] The same on Linux, tried with made-up data
- [x] The app reads the file itself, with the SQLite in `rusqlite`, so a Linux system needs no `sqlite3` program.
  When the file cannot be read, the next start tries again
- [x] Title bar: the status button that restarts Lisp, the startup image, and buttons for the sidebar, the palette and the inspector
- [x] Title bar: the package chooser, and the setting that makes the REPL follow the file's package
- [x] Create, rename and trash files, Reveal in Finder, Copy Path, Refresh
- [x] Systems: load, run, build, startup images, tasks and Output. The systems loaded last time load again
- [x] The Test button of a system and `Test System` in the palette
- [x] Dependencies: install, update, versions, catalogs
- [ ] Not yet tried: a real install, update or pin with ocicl, qlot, raco and Akku (tried with a stand-in for ocicl
  only), and Add for Akku (its index did not answer)
- [x] Tests, Trace, Profile and Disassemble. Tried with FiveAM and RackUnit
- [x] Tests with Parachute and Rove
- [x] More REPLs, history search (also for Ctrl-R in Vim's Normal mode), results as values
- [x] REPL menu. It has the assistant's and the documentation's items
- [x] The REPL menu, and the history search closes when it loses the focus: tried by hand on a Mac
- [x] Plugins: commands, keys, Emacs sequences, settings, save and REPL hooks, reload
- [x] Open Plugins Folder and Open Themes Folder show the folder in Finder, as now. Tried by hand on a Mac

## 5. Assistant, documentation, Learn

- [x] Assistant: chat, providers, keys, sessions, tools, its page in Settings, and what the editor, the REPL, the
  debugger and the problems ask it. Tried with stand-ins for the servers and the `claude` command
- [ ] Assistant, not yet tried: a real provider, the items of the two context menus in the
  window, saving a key, and Copy
- [x] Documentation panel: describe, the specs, manuals of Coalton, Racket and Chez
  - Not tried: Install the HyperSpec, Coalton's page for a name (Coalton is not installed here), links to other sites
- [x] Learn: lessons, checks, course projects, both courses. Tried: lesson 1 of each course from start to finish, a
  course project, a merge conflict, a definition that only the REPL has, a hint, history, Continue
- [ ] Learn, not yet tried: a Lisp course made in the dialog, which installs FiveAM with ocicl (tried with a course
  that uses FiveAM from Quicklisp), the later lessons in the window, a folder without git, the question before a
  switch from a branch of the user, and a very long lesson with VoiceOver
- [x] Tour: Getting Started, in the Help menu and the command palette
  - Not yet tried in the window: its steps for a restart, the documentation and the tests
- [x] MCP server. It has no state of the editor, as in the current app
- [x] Right panel in its own window: it sticks to the main window, moves and resizes with it, can be dragged away and
  sticks again, and shows in the main window while that is zoomed. Typed text and the conversation move with it
  - Not yet tried: a drag with the real mouse (a test moved the windows), full screen, and two screens

## 6. Shipping

- [x] Linux: the File and Help menus of the current app, in the title bar. `ZPAREN_MENU_BAR=1` shows them on a Mac in a
  build with `driver`
- [x] Linux: the app builds, runs and passes its unit and window tests on Ubuntu 26.04 for ARM and x86-64, with X11 in a virtual
  display and a software renderer. 49 window tests run there; the update and theme tests are only for a Mac
- [ ] Linux, not yet tried: Wayland, a real screen and graphics card, input methods, Ubuntu 24.04, which the releases build
  on, and the packages (.deb, .rpm, AppImage)
- [x] `linux.yml` and `release.yml` use Rust 1.100.1, as GPUI does not build with 1.96.1
- [x] `release.yml` builds and checks the native app, and `scripts/package-linux.sh` makes its .deb, .rpm and AppImage
  - Not yet tried: the workflows on GitHub. Its Mac may have no graphics card for the window tests
- [x] App bundle with SBCL, the Community Spec, the icon and the menus: `scripts/bundle-gpui.sh`. The current app has no
  file associations, so neither has this one
  - Not yet tried: About, Hide, Minimize, Zoom, Full Screen and the Edit menu (the driver cannot use the menu bar), ⌘W in
    Settings, and the text that Copy Diagnostics puts on the clipboard
- [x] Updates: Check for Updates…, and a check soon after the start. It reads the same `latest.json` and archive as
  the Tauri app. `ZPAREN_UPDATE_URL` and `ZPAREN_UPDATE_PUBKEY`
  give a build its source, as in `release.yml`. Tried with a copy of the app and a local server
- [ ] Updates, not yet tried: the restart into the new version, a Tauri app that updates to the native one, an app that only an administrator can change, the AppImage
  on Linux, and a real release
- [ ] Signing and notarization
- [x] End-to-end tests of the native window: `crates/zparen-gpui/tests/window`, 52 tests, 45 seconds
- [ ] End-to-end tests, not yet ported from `e2e/ide.spec.ts`: Coalton (not installed)
- [x] The tests that run every lesson's solutions, for SBCL and for Chez: `cargo test -p zparen-gpui solutions -- --ignored`
- [ ] At cutover: move the lessons (`src/learn/*/*.md`), and run the lesson tests and the window tests in `scripts/verify.sh`
- [ ] At cutover: the version of `crates/zparen-gpui/Cargo.toml` is the app's. Until then it must follow
  `src-tauri/tauri.conf.json`
- [ ] Cutover: needs the owner's decision
- [ ] Last, after all of the above: clean the old build caches (the owner asked for this)

## Differences from the current app

- The widths of the sidebar and the right panel, and the place of the panel's own window, are not taken over.
- Updates: files with unsaved edits are offered for saving before the restart. The REPL says when the download starts.
  An update must be signed for the version that it announces. Check for Updates… is in the command palette too.
- Enter between `(` and `)` adds one line. The current app splits the pair over two.
- The documentation panel draws the manuals' pages itself, not in a web view. The layout differs, images are links,
  and code in boxes has no links.
- Back in the documentation panel goes through the pages that links opened, then through the names.
- Enter in the documentation panel's search shows the first name.
- An assistant's answer keeps a line break inside a paragraph as a space. The current app breaks the line.
- Insert and Eval on an answer's code need code in the project's language, or with no language named. The current app
  has them on Common Lisp only, in every project.
- Code of an answer cannot be selected with the mouse. Copy takes all of it. A file that is read-only takes no Insert.
- The age of an older conversation is in days, not a date.
- Settings has a row for a model name that is not in the list, in place of "Other…". It says that the command for Claude
  Code has the server's token in it.
- Explain Code, Review and Fix Code, and Ask Assistant About Code are also in the Lisp menu and the command palette.
- Coalton's menu has the Language Guide. The Whirlwind Tour that the current app links to is gone from the site.
- Links in a manual to other sites open in the browser.
- The editor cannot draw text narrower than it is, so the text after a λ stays in its column and a gap of five
  characters shows. In the current app it moves left. A theme's own color for macros does not reach the λ.
- Copy Diagnostics has ZParen's version too.
- The Zoom and Full Screen commands are for the window in front, also Settings.
- The right panel's own window opens 360 wide, not as wide as the column was. On Linux it opens beside the main window
  and then does not follow it, because GPUI cannot move a window there.
- The Problems list has files in alphabetical order.
- F8 shows the note in the status bar.
- Problems do not open in a box when the cursor reaches them. With line-end messages off, hover shows them.
- Theme files: colors are hex, rgb(), hsl(), black, white or transparent. `shadow` is read but not used.
- Settings are in `settings.json` in the data folder. The first start takes them over from the current app.
- The font lists have every installed family, so a name cannot be typed in.
- A breakpoint dot has no tooltip. The status bar tells what a hollow dot means.
- A click anywhere in the gutter sets or removes a breakpoint.
- Close Debugger is a text button. The text in the debugger cannot be selected.
- SBCL's warnings from setting a breakpoint do not show in the REPL.
- Undo is ZParen's own, in `edits.rs`, so that an edit and Parinfer's correction are one step.
  Undo can also take back a reload from disk. The current app leaves a reload out of undo.
- Parinfer waits until a composed character is done.
- The structural commands are also in the menu bar, in Edit ▸ Structure.

- Rename: the status bar says why a symbol cannot be renamed. The plan takes the place of the search
  results, and a new search removes it. The result is also in the REPL.
- Rename refuses a `&key` name in every lambda list. The current app renames it in FLET, LABELS and
  DESTRUCTURING-BIND, which changes the keyword too.
- A definition compiled from the editor counts as one in its file, so Rename finds it.
- Emacs sequences read the letter of the keyboard layout. The current app reads the place of the key.
- A sequence that waits for its command says so in the status bar.
- The value of a form shows at the end of the form's last line, also when more code follows the form there.
- An expansion shows at most 20 lines and scrolls. Long lines do not wrap.
- When a form changes while Lisp evaluates it, the value goes to the status bar.
- An expansion that arrives after an edit does not show.
- The Lisp menu has the evaluate, load, expand and describe commands.
- The context menu is the system's own. It also has Paste.
- Cmd-/ works in Lisp files only.
- The change marks beside lines have no tooltip. A deleted place has a short bar, not a triangle.
- Text that changed inside a line is marked by whole names. When little stayed the same, only the lines are marked.
- "Not in a git commit yet" shows in the status bar, not in the REPL.
- A renamed file keeps its breakpoints, problems and places in Go Back. Now it loses them. The breakpoints
  show hollow until the file is compiled from its new place.
- A file whose new name makes it another language opens again, so its undo history starts over and its cursor
  goes to the start. Its unsaved edits stay.
- A rename to the same name does nothing. Now it says that the file exists.
- Shared with the Tauri app: Lisp no longer opens the debugger for the breakpoints of a file that is gone
  (`resources/lisp/breakpoints.lisp`).
- New Project needs a full path for the location. Now any text is accepted, also a relative path.
- The New Project dialog says why a project could not be made. The REPL does not say it too.
- The Systems section always takes 40% of the sidebar. Now it takes up to 45%, as its list needs.
- A task whose request fails shows as failed. Now it shows as running for ever.
- The Output panel says that the output of a load is in the REPL. Now it is empty.
- Only systems that the project still has load again. The list is in `loaded.json`, not in the web view.
- With the focus in the REPL, keys still work after another panel hides it.
- A removed dependency leaves a comment beside it in the file. Now the comment goes too.
- The box that adds a dependency says "Searching…" while it searches.
- In Vim's Insert mode, `u` takes back a dependency that was added or removed together with the insert.
- The settings for loaded systems and startup images are on the Lisp page.
- Shared with the Tauri app (`resources/lisp/zparen.lisp`): two requests for the systems at the same time wait for each
  other, because ASDF could fail to read an .asd file. A system shows as loaded after a load that read a changed .asd file.
- With no project, only the Welcome screen shows, and Lisp does not run, as now.
- Escape closes the palette at once, also with text in it, as now. Tab stays in the palette or the list of keys.
- The palette also has Keyboard Shortcuts. The list of keys also has Next Problem, Show the Problems, Restart Lisp and Quit.
- With two panes, the first one closes too when its last file closes.
- The width of the panes can change. The tabs of the pane without the focus are dim.
- Undo is the same in both panes of a file.
- While a Markdown file shows rendered, it has the focus, so keys do not edit the hidden text.
- Web images in the preview are not tried yet. A local image shows its description.
- After the last file closes, the REPL has the focus.
- Heads of forms get their colors for the whole file at once, not only for the lines that show.
- Documentation is asked for each time, and not kept.
- After a test run, the systems, the breakpoints and the problems of the open files are checked again. Now only
  the names in the code are.
- When nothing defines a test that the user goes to, the status bar says so. Now it is in the REPL.
- With Failures only on and no failure, the Tests panel says "No test failed." Now it is empty.
- The Tests panel names the key that runs the tests when there is no run.
- Go to source in a profile also searches the project's text when Lisp does not know the place.
- The package chooser is a list with a search field. The current app has a plain menu.
- When Lisp asks the main REPL for a line or a yes or no, or a system runs, the main REPL shows.
- The earlier inputs are in `history.json` in the data folder. The first start takes them over.
- New REPL and Search REPL History are also in the palette and in the Lisp menu.
- A result that is used right after a name is read apart from it, as it looks: `f(1 2)`.
- Undo does nothing in the transcript.
- The REPL menu is the system's own. It also has Paste.
- All edits of a plugin's command are one undo step.
- When the text changes while a plugin's command runs, its edits are not made. The status bar says so.
- A text or number setting of a plugin goes to Lisp 0.4 seconds after the last key, not on Enter.
- When the text changes while a before-save hook runs, the hook's text is written and the editor keeps what was typed.
- The shortcuts screen lists Reload Plugins.
- The status bar shows a message on one line and cuts a long one. The REPL has the errors in full.
- Run Tests is in the palette, and Tests, Trace and Profile are in the View menu. The Lisp menu has their commands.
- A description shows at most 20 lines and scrolls.
- Learn Lisp works with no project open. It opens the course of the recent projects, or New Project on Course.
- Learn knows the progress before its panel opens.
- The Welcome button says which course it continues, Lisp or Scheme.
- Learn shows when a course project opens, also from Open Recent and Open Project. Now only Continue and a new course
  show it. In a Scheme project, the menu, the palette and the panel say Learn Scheme.
- In the comments of a lesson's file, names such as `*facts*` keep their asterisks, and code keeps its lines.
- The README of a new Lisp course links to `j3aiapps/zparen`.
- Back to Lesson returns to the exercise that the question was about.
- The setting for the course on the Welcome screen is on the Lisp page.

### Vim

The current app uses codemirror-vim. Here the engine is ZParen's own, in `vim/`. Where the two
differ, it does what Vim does:

- `u` takes back an insert with the command that started it. So it does with a macro and `:g`.
  Cmd-Z takes them back step by step.
- `j` and `k` stay on the last and the first line. `50%` goes to a line.
- Backspace in Replace mode brings the old text back. `gi` with no insert before it does nothing.
- `Vc` keeps the next line apart, `VJ` joins the next line, and `vI` and `vA` insert at the ends of the selection.
- `J` adds no space before `)` or after an empty line. `o` then Escape leaves no blanks.
- `gcc` keeps the cursor on its line, and `gc` ends Visual mode.
- `:s` puts the cursor at the start of the line, and `&` works in its replacement. `:2,4j` uses its range.
- Deleting the last lines leaves no empty line. `df(`, `d%` and `9rx` do nothing when they cannot do all.
- `>` skips empty lines. On a block, `<` and `>` shift at the block.
- A sentence ends only at `.`, `!` or `?` before a blank. The `^` mark, `gv` after an edit, and counts on `i(` work.
- `:q`, `:wq` and `:q!` close the file. The status bar shows the keys of a command that is not complete.

These are as in the current app, not as in Vim: `yiw` leaves the cursor, `P` leaves it after the
text, `v$` does not take the end of the line, and `di(` goes to the next bracket. On macOS,
Ctrl-O is Go Back in every mode.

In the REPL:

- The input is apart from the transcript. `k` on its first line goes to the transcript, and `j` on
  the last line comes back. `/`, `?`, `n`, `N`, Ctrl-U, Ctrl-B, Ctrl-Y and Page Up go to the transcript too.
- Enter copies an earlier input down from its prompt also, not only from its text.
- Commands for a file, such as `gd` and `:w`, do nothing there. The status bar says so.
- `K` shows documentation in the transcript also.

These do not work: `:map`, `:s///c`, `gq`, `it`, `at`, and offsets after a search. `gj` and `gk`
move as `j` and `k` do. `:g` cannot run `:g` or `:normal`.

## Found in the shared core, not changed

These are in `zparen-core` or `resources/lisp`, which both apps use.

- A form for a frame is read in the REPL's package, not the frame's. In CL-USER, `n` fails and `dbg::n` works.
- Step Into, when the code it enters stops with an error, goes on to step through the debugger's own code. Continue leaves it.
- After an edit above a function, its frame shows the wrong line until the function is compiled again.
- Trace on a macro, such as the `defun` of a definition, opens the debugger: "DEFUN can not be encapsulated".
- Inspect Symbol evaluates the symbol, so on a name without a value it opens the debugger.
- Once in about ten starts, the debugger opened when a project with a Quicklisp dependency opened: "The slot
  QL-DIST:METADATA-NAME is unbound". Quicklisp's check for an installed release failed. The cause is not known;
  two threads that use Quicklisp at the same time is a guess.
