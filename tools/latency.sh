#!/bin/sh
# How long typed keys take to reach the screen, on a KWin with no monitor: the gallery's field
# focused, `poke` typing into it through KWin's fake input, ZAX_STATS timing each key from its
# event to the presentation of the frame that shows it.
#
#   tools/latency.sh [poke arguments...]        (default: type a sentence, 30 ms apart)
#
# Prints the times, then their median and 90th percentile. ZAX_* settings in the environment
# reach the gallery (ZAX_PACED_INPUT=1 to compare with waiting for frame callbacks).
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. "$root/tools/headless.sh"
cargo build -q --release --example gallery --example poke
poke=$(realpath target/release/examples/poke)
log=$(mktemp)
gallery=
trap '[ -z "$gallery" ] || kill $gallery 2>/dev/null; headless_stop; rm -f "$log"' EXIT
headless_start "zax-latency-$$" 1600x1000 "${SHOT_SCALE:-1}"
# KWin lets a client use fake input if a desktop file names it.
mkdir -p "$HEADLESS_DIR/data/applications"
printf '[Desktop Entry]\nType=Application\nName=zax poke\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' "$poke" > "$HEADLESS_DIR/data/applications/zax-poke.desktop"
headless_env kbuildsycoca6 > /dev/null 2>&1 || true
headless_env env GALLERY_PART=3 GALLERY_FOCUS=1 ZAX_STATS=1 target/release/examples/gallery > "$log" 2>&1 &
gallery=$!
sleep 1.5
[ $# -gt 0 ] || set -- type "the quick brown fox jumps over the lazy dog"
headless_env "$poke" "$@"
sleep 0.5
grep "input to screen" "$log" | sed 's/^zax: //'
grep "input to screen" "$log" | awk '{ print $5 }' | sort -n | awk '{ v[NR] = $1 } END { if (NR) printf "%d inputs: median %.1f ms, p90 %.1f ms\n", NR, v[int((NR + 1) / 2)], v[int(NR * 0.9 + 0.5)] }'
