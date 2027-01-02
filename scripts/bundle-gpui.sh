#!/bin/bash
# Builds the native app into target/gpui/ZParen.app: the program, the Lisp and Scheme that it
# runs, the Community Spec, and an SBCL. The signature is ad hoc, so the app runs on this Mac.
# scripts/sign.sh signs it for others and makes the disk image.
# Usage: scripts/bundle-gpui.sh
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=13.0
scripts/bundle-sbcl.sh
scripts/bundle-clcs.sh
cargo build --release --locked -p zparen-gpui

crate=crates/zparen-gpui/Cargo.toml
version=$(awk -F'"' '/^version = / {print $2; exit}' "$crate")
app=target/gpui/ZParen.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/resources"
cp target/release/zparen-gpui "$app/Contents/MacOS/zparen"
cp src-tauri/icons/icon.icns "$app/Contents/Resources/"
for part in swank lisp scheme; do
  ditto "resources/$part" "$app/Contents/Resources/resources/$part"
done
for part in sbcl clcs; do
  ditto "src-tauri/$part" "$app/Contents/Resources/$part"
done
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key><string>en</string>
	<key>CFBundleDisplayName</key><string>ZParen</string>
	<key>CFBundleExecutable</key><string>zparen</string>
	<key>CFBundleIconFile</key><string>icon.icns</string>
	<key>CFBundleIdentifier</key><string>dev.zparen.ide</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleName</key><string>ZParen</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>$version</string>
	<key>CFBundleVersion</key><string>$version</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
	<key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
	<key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint -s "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "== built $app $version"
