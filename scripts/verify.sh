#!/bin/bash
# Runs every ZParen check and exits non-zero on the first failure. Each
# SBCL-backed test binary gets a hard time limit, because a Swank request that
# never returns hangs forever otherwise.
# Usage: scripts/verify.sh [--native] [--network]
#   --native    leaves out the web UI, which the releases do not have
#   --network   adds tests that need ghcr.io
set -euo pipefail
cd "$(dirname "$0")/.."
limit() { perl -e 'alarm shift; exec @ARGV' "$@"; }
extra=() web=1 crates=(--workspace)
for option in "$@"; do
  case $option in
    --native) web= crates=(-p zparen-core -p zparen-gpui) ;;
    --network) extra=(--include-ignored) ;;
    *) echo "verify: no option $option" >&2; exit 2 ;;
  esac
done
# The tests' Lisps use none of the user's folders: no plugins, settings or
# saved conversations of theirs are read, changed or moved.
export ZPAREN_CONFIG_DIR=$(mktemp -d) ZPAREN_DATA_DIR=$(mktemp -d)
# The app build lists the bundled SBCL and spec folders, which a fresh checkout lacks.
mkdir -p src-tauri/sbcl src-tauri/clcs

echo "== rust"
bins=$(cargo test "${crates[@]}" --no-run --message-format=json 2>/dev/null \
  | python3 -c 'import sys,json
for l in sys.stdin:
    m=json.loads(l)
    if m.get("reason")=="compiler-artifact" and m.get("profile",{}).get("test") and m.get("executable"):
        print(m["executable"])')
for b in $bins; do
  printf '%s: ' "$(basename "$b")"
  more=(${extra[@]+"${extra[@]}"})
  # What the native app's tests leave out is no network test. The lessons have a step below.
  case $b in */zparen_gpui-*) more=() ;; esac
  # One test at a time: Lisps that compile the same file into the shared fasl
  # cache at once can delete each other's fasl, since ASDF deletes the old fasl
  # before it renames the new one. With an empty cache, as in CI, that stops a
  # Lisp in the debugger and the test hangs.
  if ! out=$(limit 300 "$b" -q --test-threads=1 ${more[@]+"${more[@]}"} 2>&1); then
    echo "FAILED"
    echo "$out" | tail -30
    exit 1
  fi
  echo "$out" | grep "test result"
done

# Each test starts an app with folders of its own.
echo "== native window"
env -u ZPAREN_CONFIG_DIR -u ZPAREN_DATA_DIR perl -e 'alarm shift; exec @ARGV' 1500 \
  cargo test -q -p zparen-gpui --features driver --test window -- --test-threads=2

echo "== lessons"
if command -v ocicl >/dev/null && command -v chez >/dev/null; then
  limit 900 cargo test -q -p zparen-gpui solutions -- --ignored --test-threads=1
else
  echo "left out: they need ocicl and Chez Scheme"
fi

if [ -z "$web" ]; then
  echo "== all native checks passed"
  exit 0
fi

git checkout -q -- src/protocol 2>/dev/null || true
cargo test -q -p zparen-core export_bindings >/dev/null

echo "== parinfer wasm"
(cd crates/parinfer-wasm && cargo test -q)

echo "== typescript"
npx tsc --noEmit -p .
npx vitest run

echo "== end to end"
npx playwright test --reporter=line
echo "== all checks passed"
