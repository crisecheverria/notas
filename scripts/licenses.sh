#!/usr/bin/env bash
# Writes THIRD_PARTY_LICENSES.txt, which bundle-macos.sh puts inside Notas.app.
# Run it after adding or updating a dependency.
#
#   cargo install cargo-about --locked --features cli   # once
#   scripts/licenses.sh
set -euo pipefail

cd "$(dirname "$0")/.."
command -v cargo-about >/dev/null || {
  echo "cargo-about is required: cargo install cargo-about --locked --features cli" >&2
  exit 1
}

OUT="THIRD_PARTY_LICENSES.txt"
TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT

cargo about generate --workspace --locked --fail about.hbs > "$TMP"

# Pele is vendored JavaScript, so cargo-about does not know about it.
{
  printf '%s\n%s\n\n' "================================================================================" \
    "Pele (https://github.com/obsidianmd/pele)"
  cat crates/notas-app/vendor/pele/LICENSE
} >> "$TMP"

cp "$TMP" "$OUT"
echo "==> Wrote $OUT"
