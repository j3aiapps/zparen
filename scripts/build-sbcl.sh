#!/bin/bash
# Builds the SBCL that the macOS release bundles and tests with, from SBCL's own
# source, into PREFIX. Homebrew has only the newest SBCL, and a new one can break
# ZParen: single stepping loops forever in 2.7.0. An installed SBCL compiles it.
# Usage: scripts/build-sbcl.sh PREFIX
set -euo pipefail
prefix=${1:?usage: scripts/build-sbcl.sh PREFIX}

# To change the version, change both lines: the hash is the .tar's SHA-256 from
# the release's signed sbcl-<version>-crhodes.asc.
version=2.6.11
tar_sha256=b0a120d8ea0d8504acddfc8b4d3bc7a295d26a9639a2cac5fe44d437c4f91046

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/source.tar.bz2" "https://downloads.sourceforge.net/project/sbcl/sbcl/$version/sbcl-$version-source.tar.bz2"
bunzip2 "$work/source.tar.bz2"
if [ "$(shasum -a 256 "$work/source.tar" | cut -d' ' -f1)" != "$tar_sha256" ]; then
  echo "build-sbcl: the source does not match the SHA-256 that SBCL published" >&2
  exit 1
fi
tar xf "$work/source.tar" -C "$work"

zstd=$(brew --prefix zstd)
export CPATH="$zstd/include" LIBRARY_PATH="$zstd/lib"
# SBCL's install.sh refuses to run with another SBCL's home set.
unset SBCL_HOME
cd "$work/sbcl-$version"
# The features Homebrew's build has.
if ! sh make.sh --prefix="$prefix" --with-sb-core-compression --with-sb-ldb --with-sb-thread > "$work/log" 2>&1 \
  || ! sh install.sh >> "$work/log" 2>&1; then
  tail -40 "$work/log" >&2
  exit 1
fi
cp COPYING "$prefix/COPYING"
# The source, where go to definition looks for it, as Homebrew's SBCL has it.
# bundle-sbcl.sh leaves it and sbclrc out of the app.
mkdir -p "$prefix/share/sbcl"
cp -R src contrib "$prefix/share/sbcl/"
cat > "$prefix/lib/sbcl/sbclrc" <<EOF
(setf (logical-pathname-translations "SYS")
  '(("SYS:SRC;**;*.*.*" #p"$prefix/share/sbcl/src/**/*.*")
    ("SYS:CONTRIB;**;*.*.*" #p"$prefix/share/sbcl/contrib/**/*.*")))
EOF
"$prefix/bin/sbcl" --version
