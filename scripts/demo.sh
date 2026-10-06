#!/usr/bin/env bash
# Opens Notas on a throwaway demo vault in dark mode, for screenshots.
# Your real notes are not touched.
#
#   scripts/demo.sh
#
# Then capture the window: Cmd+Shift+5 (or Cmd+Shift+4, then Space, then click
# the Notas window; hold Option while clicking to leave out the shadow).
set -euo pipefail

cd "$(dirname "$0")/.."
DEMO_DIR="${DEMO_DIR:-/Users/Shared/Notas-demo}"
BIN="${NOTAS_BIN:-/Applications/Notas.app/Contents/MacOS/notas}"

python3 scripts/demo-vault.py "$DEMO_DIR"

if pgrep -x notas >/dev/null; then
  echo "Quitting the running Notas first"
  pkill -x notas || true
  sleep 1
fi

NOTAS_DIR="$DEMO_DIR" NOTAS_THEME=dark exec "$BIN"
