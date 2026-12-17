#!/bin/sh
# Builds Keely, installs it for this user and opens it.
#   macOS: ~/Applications/Keely.app (a signed bundle, which notifications need)
#   Linux: ~/.local/share/keely, a `keely` command in ~/.local/bin and a menu entry
# Session and chats live in the app data folder, so reinstalling keeps you logged in.
set -eu
cd "$(dirname "$0")"

for tool in cargo go; do
	command -v "$tool" >/dev/null || { echo "$tool is required. Install Rust from https://rustup.rs and Go from https://go.dev/dl" >&2; exit 1; }
done

echo "Building the release (the first build can take 10–15 minutes)…"
cargo build --release
bin=target/release/keely
bridge=$(ls -t target/release/build/keely-*/out/keely-bridge | head -1)

case "$(uname -s)" in
Darwin)
	app="$HOME/Applications/Keely.app"
	osascript -e 'quit app "Keely"' >/dev/null 2>&1 || true
	rm -rf "$app"
	mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
	helpers=$(dirname "$bridge")
	cp "$bin" "$bridge" "$helpers/keely-call" "$helpers/keely-preview" "$app/Contents/MacOS/"
	cp assets/icon.icns "$app/Contents/Resources/icon.icns"
	cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>app.keely</string>
  <key>CFBundleName</key><string>Keely</string>
  <key>CFBundleExecutable</key><string>keely</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.2.0</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
	codesign --force --deep -s - "$app"
	touch "$app" # Finder and the Dock pick up the new icon
	open "$app"
	echo "Installed in $app"
	;;
Linux)
	dir="$HOME/.local/share/keely"
	icons="$HOME/.local/share/icons/hicolor/512x512/apps"
	mkdir -p "$dir" "$HOME/.local/bin" "$HOME/.local/share/applications" "$icons"
	cp assets/icon.png "$icons/app.keely.png"
	cp "$bin" "$bridge" "$dir/"
	ln -sf "$dir/keely" "$HOME/.local/bin/keely"
	cat >"$HOME/.local/share/applications/app.keely.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Keely
Exec=$dir/keely
Icon=app.keely
Categories=Network;Chat;
DESKTOP
	nohup "$dir/keely" >/dev/null 2>&1 &
	echo "Installed in $dir (command: keely)"
	;;
*)
	echo "install.sh does not support this system yet. Run $bin directly." >&2
	exit 1
	;;
esac
