#!/bin/sh
# A picture of the demo's window, in a KWin with no monitor:
#
#   tools/shot.sh OUT.png [demo arguments...]
#
# SHOT_SCALE (default 1.25), SHOT_DELAY seconds before the picture (default 1.5). With
# ZAX_DEBUG_DAMAGE=1 in the environment, what the last frames redrew is tinted. The picture is of
# the window alone, which leaves its popups out: SHOT_CAPTURE=-f takes the whole screen.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
out=$(realpath -m "$1")
[ -n "$1" ] || { echo "usage: tools/shot.sh OUT.png [demo arguments...]" >&2; exit 2; }
shift
cd "$root"
. "$root/tools/headless.sh"
cargo build -q --release --example demo --example list --example gallery --example "${SHOT_EXAMPLE:-demo}"
demo=
trap '[ -z "$demo" ] || kill $demo 2>/dev/null; headless_stop' EXIT
headless_start "zax-shot-$$" 1600x1000 "${SHOT_SCALE:-1.25}"
WAYLAND_DISPLAY=$HEADLESS_SOCKET target/release/examples/${SHOT_EXAMPLE:-demo} "$@" &
demo=$!
sleep "${SHOT_DELAY:-1.5}"
headless_env timeout 20 spectacle -b -n "${SHOT_CAPTURE:--a}" -o "$out" 2> /dev/null
echo "$out"
