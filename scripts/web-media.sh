#!/usr/bin/env bash
# Turns screen recordings and screenshots into web-ready files for the
# landing page (cristianecheverria.com/notas).
#
#   scripts/web-media.sh video demo.mov  OUT_DIR   # demo.mp4 + demo-poster.webp
#   NAME=reader SPEED=1.5 CRF=28 scripts/web-media.sh video take.mov OUT_DIR
#                                                  # reader.mp4, 1.5x faster, smaller
#   scripts/web-media.sh gif   demo.mov  OUT_DIR   # demo.gif (larger; optional)
#   scripts/web-media.sh image shot.png  OUT_DIR/finder-notes.webp
#
# Record with Cmd+Shift+5 ("Record Selected Portion" around the Notas window).
# Videos are scaled to 1600px wide, have no audio, and start playing before
# they finish downloading. NAME sets the output name (default demo), and SPEED
# plays it faster, handy when the recording waits on Claude, and CRF trades
# quality for size (default 24; 28 suits busy recordings). Requires ffmpeg
# (brew install ffmpeg).
set -euo pipefail

usage() { sed -n '2,16p' "$0"; exit 1; }
[[ $# -eq 3 ]] || usage
kind="$1" input="$2" out="$3"
[[ -f "$input" ]] || { echo "no such file: $input" >&2; exit 1; }
command -v ffmpeg >/dev/null || { echo "ffmpeg is required: brew install ffmpeg" >&2; exit 1; }

WIDTH=1600
NAME="${NAME:-demo}"
SPEED="${SPEED:-1}"
CRF="${CRF:-24}"
q() { ffmpeg -hide_banner -loglevel error -y "$@"; }

case "$kind" in
  video)
    mkdir -p "$out"
    q -i "$input" -an -vf "setpts=PTS/${SPEED},scale=${WIDTH}:-2:flags=lanczos,fps=30" \
      -c:v libx264 -preset slow -crf "$CRF" -pix_fmt yuv420p -movflags +faststart \
      "$out/$NAME.mp4"
    q -i "$out/$NAME.mp4" -frames:v 1 -c:v libwebp -quality 85 "$out/$NAME-poster.webp"
    ls -lh "$out/$NAME.mp4" "$out/$NAME-poster.webp"
    ;;
  gif)
    mkdir -p "$out"
    palette="$(mktemp -t notas-palette).png"
    q -i "$input" -vf "fps=12,scale=960:-1:flags=lanczos,palettegen=stats_mode=diff" "$palette"
    q -i "$input" -i "$palette" \
      -lavfi "fps=12,scale=960:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=4" \
      "$out/$NAME.gif"
    rm -f "$palette"
    ls -lh "$out/$NAME.gif"
    ;;
  image)
    mkdir -p "$(dirname "$out")"
    q -i "$input" -vf "scale='min(${WIDTH}*1.25,iw)':-2:flags=lanczos" -c:v libwebp -quality 88 "$out"
    ls -lh "$out"
    ;;
  *) usage ;;
esac
