#!/bin/bash
# Builds the native app's Linux packages into target/gpui/linux: a .deb, an .rpm and an
# AppImage. Each has the program, the Lisp and Scheme that it runs, the Community Spec, and
# on x86-64 an SBCL. Run it on the oldest system that the packages are for, as they need a
# glibc at least as new as the one here.
# Needs: rpmbuild (rpm), mksquashfs (squashfs-tools), patchelf and dpkg-shlibdeps (dpkg-dev).
# Usage: scripts/package-linux.sh
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD

scripts/bundle-sbcl.sh
scripts/bundle-clcs.sh
cargo build --release --locked -p zparen-gpui
program=${CARGO_TARGET_DIR:-target}/release/zparen-gpui

version=$(awk -F'"' '/^version = / {print $2; exit}' crates/zparen-gpui/Cargo.toml)
case $(uname -m) in
  x86_64)
    arch=amd64
    runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64)
    arch=arm64
    runtime_sha256=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  *) echo "package-linux: no packages for $(uname -m)" >&2; exit 1 ;;
esac
# The program that starts an AppImage. To change the release, change its name here and
# both hashes above: GitHub shows them beside the files.
runtime_release=20251108

out=$root/target/gpui/linux
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -rf "$out"
mkdir -p "$out"

# The files of an installed ZParen. Their names, and the package name z-paren below, are
# those of the packages before the native app, so a new package replaces an old one.
tree=$work/tree
lib=$tree/usr/lib/ZParen
mkdir -p "$lib/resources" "$tree/usr/share/applications"
install -Dm755 "$program" "$tree/usr/bin/zparen"
cp -R resources/swank resources/lisp resources/scheme "$lib/resources/"
cp -R src-tauri/clcs "$lib/"
if [ -x src-tauri/sbcl/bin/sbcl ]; then cp -R src-tauri/sbcl "$lib/"; fi
while read -r size icon; do
  install -Dm644 "src-tauri/icons/$icon" "$tree/usr/share/icons/hicolor/$size/apps/zparen.png"
done <<'ICONS'
32x32 32x32.png
128x128 128x128.png
256x256 128x128@2x.png
512x512 icon.png
ICONS
cat > "$tree/usr/share/applications/ZParen.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=ZParen
Comment=A Lisp IDE
Exec=zparen
Icon=zparen
StartupWMClass=zparen
Categories=Development;IDE;
Terminal=false
DESKTOP
chmod -R u+w,go-w,a+rX "$tree"

summary="A Lisp IDE"
about="ZParen is a live Lisp workbench with a REPL, a debugger, an inspector and an assistant."
# Loaded when the window opens, so no tool sees that the program needs it.
drawing=libvulkan1

echo "== .deb"
deb=$work/deb
cp -a "$tree" "$deb"
install -Dm644 LICENSE "$deb/usr/share/doc/z-paren/copyright"
mkdir -p "$work/shlibs/debian" "$deb/DEBIAN"
printf 'Source: z-paren\n\nPackage: z-paren\nArchitecture: any\n' > "$work/shlibs/debian/control"
needs=$(cd "$work/shlibs" && dpkg-shlibdeps -O "$deb/usr/bin/zparen" | sed -n 's/^shlibs:Depends=//p')
[ -n "$needs" ] || { echo "package-linux: dpkg-shlibdeps found no libraries" >&2; exit 1; }
cat > "$deb/DEBIAN/control" <<CONTROL
Package: z-paren
Version: $version
Architecture: $arch
Maintainer: ZParen <https://github.com/j3aiapps/zparen>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: $needs, $drawing
Recommends: mesa-vulkan-drivers
Section: devel
Priority: optional
Description: $summary
 $about
CONTROL
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/ZParen_${version}_$arch.deb" > /dev/null

echo "== .rpm"
# The files go in as they are: rpmbuild's own steps would strip SBCL and compress the manuals.
cat > "$work/zparen.spec" <<SPEC
%global __os_install_post %{nil}
%global debug_package %{nil}
%global _build_id_links none
Name: z-paren
Version: $version
Release: 1
Summary: $summary
License: MIT
URL: https://github.com/j3aiapps/zparen
Requires: vulkan-loader
Recommends: mesa-vulkan-drivers
%description
$about
%install
cp -a $tree/usr %{buildroot}/
%files
%defattr(-,root,root,-)
/usr/bin/zparen
/usr/lib/ZParen
/usr/share/applications/ZParen.desktop
/usr/share/icons/hicolor/*/apps/zparen.png
SPEC
rpmbuild -bb --quiet --define "_topdir $work/rpm" "$work/zparen.spec"
cp "$work"/rpm/RPMS/*/*.rpm "$out/ZParen-$version-1.$(uname -m).rpm"

echo "== AppImage"
image=$work/image
cp -a "$tree" "$image"
# The libraries that a desktop may not have. Those for the screen, fonts and graphics must be
# the system's own.
carried=$image/usr/lib/ZParen/lib
mkdir -p "$carried"
ldd "$image/usr/bin/zparen" | awk '/libxkbcommon|libxcb-xkb/ {print $3}' | while read -r file; do
  cp -L "$file" "$carried/"
done
# An RPATH, as LD_LIBRARY_PATH would also reach the Lisps that ZParen starts.
patchelf --force-rpath --set-rpath '$ORIGIN/../lib/ZParen/lib' "$image/usr/bin/zparen"
ln -s usr/bin/zparen "$image/AppRun"
ln -s usr/share/applications/ZParen.desktop "$image/ZParen.desktop"
cp src-tauri/icons/128x128@2x.png "$image/zparen.png"
ln -s zparen.png "$image/.DirIcon"

cache=${XDG_CACHE_HOME:-$HOME/.cache}/zparen-build
runtime=$cache/appimage-runtime-$runtime_release-$(uname -m)
sum() { sha256sum "$1" | cut -d' ' -f1; }
mkdir -p "$cache"
if [ ! -f "$runtime" ] || [ "$(sum "$runtime")" != "$runtime_sha256" ]; then
  curl -fsSL -o "$runtime.part" \
    "https://github.com/AppImage/type2-runtime/releases/download/$runtime_release/runtime-$(uname -m)"
  mv "$runtime.part" "$runtime"
fi
if [ "$(sum "$runtime")" != "$runtime_sha256" ]; then
  echo "package-linux: $runtime does not match the expected SHA-256" >&2
  exit 1
fi
mksquashfs "$image" "$work/image.squashfs" -root-owned -noappend -comp zstd -quiet -no-progress
appimage="$out/ZParen_${version}_$arch.AppImage"
cat "$runtime" "$work/image.squashfs" > "$appimage"
chmod 755 "$appimage"

ls -l "$out"
