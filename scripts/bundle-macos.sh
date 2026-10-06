#!/usr/bin/env bash
# Builds Notas.app (release) and optionally installs it so Spotlight and
# Raycast can find it.
#
#   scripts/bundle-macos.sh              # build target/bundle/Notas.app
#   scripts/bundle-macos.sh --install    # ...and copy it to /Applications
#   scripts/bundle-macos.sh --install --dir ~/Applications
#
# The MCP server (notas-mcp) is placed inside the bundle next to the app
# binary, so the app's "MCP Server" panel shows a path that stays valid.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$PWD"
INSTALL=0
DEST="/Applications"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --install) INSTALL=1 ;;
    --dir) DEST="$2"; shift ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done

VERSION="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="notas"))')"

echo "==> Building release binaries"
cargo build --release -p notas -p notas-mcp

APP="$ROOT/target/bundle/Notas.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

echo "==> Assembling $APP"
cp target/release/notas "$APP/Contents/MacOS/notas"
cp target/release/notas-mcp "$APP/Contents/MacOS/notas-mcp"

ICONSET="$(mktemp -d)/Notas.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  rsvg-convert -w "$size" -h "$size" assets/icon.svg -o "$ICONSET/icon_${size}x${size}.png"
  rsvg-convert -w "$((size * 2))" -h "$((size * 2))" assets/icon.svg -o "$ICONSET/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Notas.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Notas</string>
  <key>CFBundleDisplayName</key><string>Notas</string>
  <key>CFBundleIdentifier</key><string>com.criech.notas</string>
  <key>CFBundleExecutable</key><string>notas</string>
  <key>CFBundleIconFile</key><string>Notas</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc signature: enough for a locally built app to launch without warnings.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || echo "warning: codesign failed; the app may show a Gatekeeper prompt"

echo "==> Built $APP"

if [[ $INSTALL -eq 1 ]]; then
  mkdir -p "$DEST"
  TARGET="$DEST/Notas.app"
  if pgrep -x notas >/dev/null; then
    echo "==> Quitting the running Notas"
    pkill -x notas || true
    sleep 1
  fi
  rm -rf "$TARGET"
  cp -R "$APP" "$TARGET"
  # Make sure Spotlight picks it up right away.
  mdimport "$TARGET" 2>/dev/null || true
  echo "==> Installed to $TARGET"
  echo "    MCP server: $TARGET/Contents/MacOS/notas-mcp"
fi
