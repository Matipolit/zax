#!/bin/sh
# What a sliding drawer costs as a layer (the compositor moves it) and drawn in the window, in a
# KWin with no monitor: `examples/layers --cycle` opens and closes it every second.
#
#   tools/measure-layers.sh            MEASURE_SECONDS (default 10), MEASURE_SCALE (default 1.25)
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. "$root/tools/headless.sh"
cargo build -q --release --example layers
seconds=${MEASURE_SECONDS:-10}
demo=
trap '[ -z "$demo" ] || kill $demo 2>/dev/null; headless_stop' EXIT
headless_start "zax-layers-$$" 1600x1000 "${MEASURE_SCALE:-1.25}"
echo "| drawer | demo CPU % | demo wake-ups/s | demo GPU render % | KWin CPU % | window frames drawn | layer frames drawn | frames with only layers moving |"
echo "|---|---|---|---|---|---|---|---|"
for mode in layer window; do
    flag=; [ $mode = window ] && flag=--no-layer
    WAYLAND_DISPLAY=$HEADLESS_SOCKET ZAX_STATS=1 target/release/examples/layers --cycle $flag 2> "$HEADLESS_DIR/log" &
    demo=$!
    sleep 2
    python3 -I tools/sample.py "$seconds" "$demo" "$HEADLESS_KWIN" > "$HEADLESS_DIR/sample"
    kill "$demo"; wait "$demo" 2>/dev/null || true
    demo=
    frames=$(grep -c '^zax: frame' "$HEADLESS_DIR/log" || true)
    layer_frames=$(grep -c '^zax: layer' "$HEADLESS_DIR/log" || true)
    moves=$(grep -c 'only layers changed' "$HEADLESS_DIR/log" || true)
    python3 -I - "$mode" "$HEADLESS_DIR/sample" "$frames" "$layer_frames" "$moves" <<'PY'
import json, sys
mode, path, frames, layer_frames, moves = sys.argv[1:]
d, k = [json.loads(l) for l in open(path)]
print(f"| {mode} | {d['cpu_pct']:.2f} | {d['wakeups_s']:.1f} | {d['gpu_render_pct']:.3f} | {k['cpu_pct']:.2f} | {frames} | {layer_frames} | {moves} |")
PY
done
echo
echo "(frame counts are for the whole run, $seconds s after 2 s)"
