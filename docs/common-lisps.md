# Clozure CL and ECL

Common Lisp projects run on SBCL. ZParen can also run them on Clozure CL or
ECL, for example to check that a library works there.

## Install

ZParen does not include these Lisps. Install the one you need:

| Lisp | macOS | Linux |
| --- | --- | --- |
| Clozure CL | `brew install clozure-cl` | The archive from [ccl.clozure.com](https://ccl.clozure.com) |
| ECL | `brew install ecl` | `sudo apt install ecl` |

Then open Settings ▸ Lisp, choose the Lisp in **Common Lisp**, and restart
Lisp. The choice is for all Common Lisp projects. To change the Lisp of one
project, use a [profile](projects.md#profiles). The status bar shows the Lisp
that runs and its version.

ZParen finds `ccl`, `ccl64` and `ecl` on the path and in the usual install
folders. To use another program, set its path in Settings ▸ Lisp ▸
**Clozure CL** or **ECL**.

The first start on a Lisp compiles Swank and ZParen's helpers for it. That
takes less than a minute. Later starts use the compiled files in
`~/Library/Caches/ZParen`. Delete All Startup Images in Settings also deletes
them.

## What works

| | SBCL | Clozure CL | ECL |
| --- | --- | --- | --- |
| REPL, completion, argument lists, documentation, inspector | Yes | Yes | Yes |
| Compile, with the notes on the code | Yes | Yes | Yes |
| Go to definition | Yes | Yes | Yes |
| Debugger with restarts, frames and values | Yes | Yes | Yes |
| Load, test and build a system | Yes | Yes | Yes |
| Find references from the running Lisp | Yes | Yes | No |
| Disassemble | Yes | Yes | No |
| Restart Frame and Return Value | Yes | No | No |
| Breakpoints and stepping | Yes | No | No |
| Trace and Profile panels | Yes | No | No |
| Startup images | Yes | No | No |

The window hides the commands that the running Lisp does not have.

These are different too:

- In place of Restart Frame, compile the fix and choose **Run the input
  again**.
- ECL shows a frame at the start of its function, not at the expression that
  failed.
- After you rename a local variable, ECL cannot check that the form means the
  same as before. The status bar says so.
- A generated Learn Lisp exercise has a time limit for an endless loop on SBCL
  only. On another Lisp, choose **Stop**.

ZParen's tests run the REPL, the debugger and a project with FiveAM tests on
both Lisps on a Mac, and on ECL on Ubuntu. Not tried: Clozure CL on Linux, and
Coalton, qlot, ocicl and plugins on either Lisp.
