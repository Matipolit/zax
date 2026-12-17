#!/bin/sh
# What the demo costs, and what its compositor pays for it, in a KWin with no monitor:
#
#   tools/measure.sh
#
# Three scenes (idle, the caret blinking, the spinner turning), each in three modes:
#   whole:      every frame drawn whole, no damage told (what a toolkit without damage does)
#   told:       every frame drawn whole, its damage told to the compositor
#   zax:        only the damage redrawn, and told
# MEASURE_SECONDS (default 10), MEASURE_SIZE (logical, default 1100x720, Kapelle's ledger
# window), MEASURE_SCALE (default 1.25, this laptop's panel), MEASURE_SCREEN (physical, default
# 2560x1600).
#
# The headless KWin composites on the CPU, so its numbers say little about a desktop KWin's
# GPU work, and nothing about the panel's partial refresh.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. "$root/tools/headless.sh"
cargo build -q --release --example demo
bin=$root/target/release/examples/demo
seconds=${MEASURE_SECONDS:-10}
size=${MEASURE_SIZE:-1100x720}
scale=${MEASURE_SCALE:-1.25}
demo=
trap '[ -z "$demo" ] || kill $demo 2>/dev/null; headless_stop' EXIT
headless_start "zax-measure-$$" "${MEASURE_SCREEN:-2560x1600}" "$scale"
tmp=$HEADLESS_DIR

run() { # scene mode, then the demo's arguments
    scene=$1 mode=$2; shift 2
    case $mode in
        whole) set -- env ZAX_REDRAW=full ZAX_NO_INCREMENTAL=1 "$bin" "$@" ;;
        told) set -- env ZAX_REDRAW=full "$bin" "$@" ;;
        zax) set -- "$bin" "$@" ;;
    esac
    WAYLAND_DISPLAY=$HEADLESS_SOCKET ZAX_STATS=1 "$@" --size "$size" 2> "$tmp/demo.log" &
    demo=$!
    sleep 3
    python3 -I "$root/tools/sample.py" "$seconds" "$demo" "$HEADLESS_KWIN" > "$tmp/sample"
    kill "$demo"; wait "$demo" 2>/dev/null || true
    demo=
    buffer=$(sed -n 's/.* \([0-9]*x[0-9]*\) at scale .*/\1/p' "$tmp/demo.log" | head -1)
    python3 -I - "$scene" "$mode" "$tmp/sample" <<'EOF'
import json, sys
scene, mode, path = sys.argv[1:]
d, k = [json.loads(l) for l in open(path)]
print(f"| {scene} | {mode} | {d['cpu_pct']:.2f} | {d['wakeups_s']:.1f} | {d['gpu_render_pct']:.3f} | {k['cpu_pct']:.2f} |")
EOF
}

echo "window $size logical at scale $scale, ${seconds} s per row"
echo
echo "| scene | mode | demo CPU % | demo wake-ups/s | demo GPU render % | KWin CPU % |"
echo "|---|---|---|---|---|---|"
for mode in whole told zax; do run idle $mode; done
for mode in whole told zax; do run caret $mode --focus; done
for mode in whole told zax; do run spinner $mode --spin; done
echo
echo "buffer: $(grep -o '[0-9]*x[0-9]* at scale [0-9.]*' "$tmp/demo.log" | tail -1)"
