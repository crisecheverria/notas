#!/usr/bin/env bash
# Builds Notas.app (release) and optionally packages or installs it.
#
#   scripts/bundle-macos.sh                      # build target/bundle/Notas.app
#   scripts/bundle-macos.sh --install            # ...and copy it to /Applications
#   scripts/bundle-macos.sh --install --dir ~/Applications
#   scripts/bundle-macos.sh --universal --dmg    # arm64 + x86_64, packaged as Notas.dmg
#   scripts/bundle-macos.sh --universal --dmg --notarize
#
# Environment:
#   SIGN_IDENTITY   codesigning identity, e.g. "Developer ID Application: Name (TEAMID)".
#                   Defaults to "-" (ad-hoc), which is enough for local use only:
#                   other Macs will show a Gatekeeper warning for downloaded copies.
#   NOTARY_PROFILE  notarytool keychain profile (see `xcrun notarytool store-credentials`),
#                   required by --notarize.
#
# The MCP server (notas-mcp) is placed inside the bundle next to the app
# binary, so the app's "MCP Server" panel shows a path that stays valid.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$PWD"
INSTALL=0
UNIVERSAL=0
DMG=0
NOTARIZE=0
DEST="/Applications"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --install) INSTALL=1 ;;
    --universal) UNIVERSAL=1 ;;
    --dmg) DMG=1 ;;
    --notarize) NOTARIZE=1 ;;
    --dir) DEST="$2"; shift ;;
    -h|--help) sed -n '2,19p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done

SIGN="${SIGN_IDENTITY:--}"
if [[ $NOTARIZE -eq 1 ]]; then
  [[ "$SIGN" != "-" ]] || { echo "--notarize needs SIGN_IDENTITY set to a Developer ID Application identity" >&2; exit 1; }
  [[ -n "${NOTARY_PROFILE:-}" ]] || { echo "--notarize needs NOTARY_PROFILE (xcrun notarytool store-credentials)" >&2; exit 1; }
  [[ $DMG -eq 1 ]] || { echo "--notarize requires --dmg" >&2; exit 1; }
fi

VERSION="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="notas"))')"

export MACOSX_DEPLOYMENT_TARGET=13.0

echo "==> Building release binaries"
if [[ $UNIVERSAL -eq 1 ]]; then
  for triple in aarch64-apple-darwin x86_64-apple-darwin; do
    echo "    -> $triple"
    cargo build --release -p notas -p notas-mcp --target "$triple"
  done
  BIN_DIR="$ROOT/target/universal/release"
  mkdir -p "$BIN_DIR"
  for bin in notas notas-mcp; do
    lipo -create -output "$BIN_DIR/$bin" \
      "target/aarch64-apple-darwin/release/$bin" \
      "target/x86_64-apple-darwin/release/$bin"
  done
else
  cargo build --release -p notas -p notas-mcp
  BIN_DIR="$ROOT/target/release"
fi

APP="$ROOT/target/bundle/Notas.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

echo "==> Assembling $APP"
cp "$BIN_DIR/notas" "$APP/Contents/MacOS/notas"
cp "$BIN_DIR/notas-mcp" "$APP/Contents/MacOS/notas-mcp"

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
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST

if [[ "$SIGN" == "-" ]]; then
  # Ad-hoc signature: enough for a locally built app to launch without warnings.
  codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || echo "warning: codesign failed; the app may show a Gatekeeper prompt"
else
  echo "==> Signing with: $SIGN"
  # Inside out: nested executables first, then the bundle, with the hardened
  # runtime and a secure timestamp as notarization requires.
  codesign --force --options runtime --timestamp --sign "$SIGN" "$APP/Contents/MacOS/notas-mcp"
  codesign --force --options runtime --timestamp --sign "$SIGN" "$APP/Contents/MacOS/notas"
  codesign --force --options runtime --timestamp --sign "$SIGN" "$APP"
  codesign --verify --deep --strict "$APP"
fi

echo "==> Built $APP ($(lipo -archs "$APP/Contents/MacOS/notas"))"

if [[ $DMG -eq 1 ]]; then
  DMG_PATH="$ROOT/target/bundle/Notas.dmg"
  STAGE="$(mktemp -d)"
  cp -R "$APP" "$STAGE/Notas.app"
  ln -s /Applications "$STAGE/Applications"
  rm -f "$DMG_PATH"
  hdiutil create -volname "Notas" -srcfolder "$STAGE" -ov -format UDZO -fs HFS+ "$DMG_PATH" >/dev/null
  rm -rf "$STAGE"
  if [[ "$SIGN" != "-" ]]; then
    codesign --force --timestamp --sign "$SIGN" "$DMG_PATH"
  fi
  if [[ $NOTARIZE -eq 1 ]]; then
    echo "==> Notarizing (this can take a few minutes)"
    xcrun notarytool submit "$DMG_PATH" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$DMG_PATH"
    spctl --assess --type open --context context:primary-signature -v "$DMG_PATH" || true
  fi
  echo "==> Packaged $DMG_PATH ($(du -h "$DMG_PATH" | cut -f1))"
  if [[ "$SIGN" == "-" ]]; then
    echo "    note: not signed with a Developer ID, so other Macs will show a Gatekeeper warning"
  fi
fi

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
