#!/usr/bin/env bash
# Builds a universal Notas.dmg and publishes it as a GitHub release on the
# public releases repo, so the landing page can link to
#   https://github.com/<repo>/releases/latest/download/Notas.dmg
#
#   scripts/release.sh                 # release the version in Cargo.toml
#   scripts/release.sh --allow-unsigned
#   scripts/release.sh --notes "What changed"
#
# Environment:
#   RELEASES_REPO   default: crisecheverria/notas-releases
#   SIGN_IDENTITY   "Developer ID Application: Name (TEAMID)" for a signed build
#   NOTARY_PROFILE  notarytool keychain profile; notarizes when set
#
# Without a Developer ID identity the DMG is unsigned and macOS shows a
# warning on first launch, so the script refuses unless --allow-unsigned.
set -euo pipefail

cd "$(dirname "$0")/.."
REPO="${RELEASES_REPO:-crisecheverria/notas-releases}"
ALLOW_UNSIGNED=0
NOTES=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --allow-unsigned) ALLOW_UNSIGNED=1 ;;
    --notes) NOTES="$2"; shift ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done

command -v gh >/dev/null || { echo "gh (GitHub CLI) is required" >&2; exit 1; }
gh auth status >/dev/null 2>&1 || { echo "run 'gh auth login' first" >&2; exit 1; }

if [[ -n "$(git status --porcelain)" ]]; then
  echo "working tree has uncommitted changes; commit them so the release matches the source" >&2
  exit 1
fi

VERSION="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="notas"))')"
TAG="v$VERSION"

if gh release view "$TAG" --repo "$REPO" >/dev/null 2>&1; then
  echo "release $TAG already exists in $REPO; bump the version in Cargo.toml first" >&2
  exit 1
fi

SIGNED=1
if [[ -z "${SIGN_IDENTITY:-}" ]]; then
  SIGNED=0
  if [[ $ALLOW_UNSIGNED -ne 1 ]]; then
    echo "SIGN_IDENTITY is not set, so the DMG would be unsigned and macOS would warn users." >&2
    echo "Set SIGN_IDENTITY (and NOTARY_PROFILE), or pass --allow-unsigned." >&2
    exit 1
  fi
fi

ARGS=(--universal --dmg)
[[ -n "${NOTARY_PROFILE:-}" && $SIGNED -eq 1 ]] && ARGS+=(--notarize)
./scripts/bundle-macos.sh "${ARGS[@]}"

DMG="target/bundle/Notas.dmg"
SHA="$(shasum -a 256 "$DMG" | cut -d' ' -f1)"

NOTES_FILE="$(mktemp)"
{
  echo "Notas $VERSION for macOS (Apple Silicon and Intel, macOS 13 or later)."
  echo
  [[ -n "$NOTES" ]] && { echo "$NOTES"; echo; }
  echo "**Install:** open \`Notas.dmg\` and drag Notas to Applications."
  if [[ $SIGNED -eq 1 && -n "${NOTARY_PROFILE:-}" ]]; then
    echo
    echo "Signed with a Developer ID and notarized by Apple, so it opens normally on first launch."
  fi
  if [[ $SIGNED -eq 0 ]]; then
    echo
    echo "This build is not notarized yet. On first launch, right-click the app and choose **Open**,"
    echo "or run \`xattr -dr com.apple.quarantine /Applications/Notas.app\`."
  fi
  echo
  echo "SHA-256: \`$SHA\`"
} > "$NOTES_FILE"

gh release create "$TAG" "$DMG" \
  --repo "$REPO" \
  --title "Notas $VERSION" \
  --notes-file "$NOTES_FILE"
rm -f "$NOTES_FILE"

echo "==> Released $TAG"
echo "    https://github.com/$REPO/releases/tag/$TAG"
echo "    https://github.com/$REPO/releases/latest/download/Notas.dmg"
