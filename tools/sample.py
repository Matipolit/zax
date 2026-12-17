#!/usr/bin/env python3
"""What processes cost over an interval, from /proc: CPU, wake-ups (context switches over all
their threads) and GPU render-engine time (DRM fdinfo). After Kapelle's tools/perf/sample.py.
Prints one JSON object per pid. Usage: sample.py <seconds> <pid>..."""
import glob, json, os, sys, time

seconds = float(sys.argv[1])
pids = [int(p) for p in sys.argv[2:]]
tick = os.sysconf("SC_CLK_TCK")


def cpu(pid):
    fields = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def switches(pid):
    n = 0
    for status in glob.glob(f"/proc/{pid}/task/*/status"):
        try:
            n += sum(int(l.split()[1]) for l in open(status).read().splitlines() if "ctxt_switches:" in l)
        except OSError:
            pass
    return n


def gpu_render_ns(pid):
    """The render engine's busy time of each DRM client the process holds, summed once per client."""
    clients = {}
    for fdinfo in glob.glob(f"/proc/{pid}/fdinfo/*"):
        try:
            text = open(fdinfo).read()
        except OSError:
            continue
        client = ns = None
        for line in text.splitlines():
            if line.startswith("drm-client-id:"):
                client = line.split()[1]
            elif line.startswith("drm-engine-render:"):
                ns = int(line.split()[1])
        if client is not None and ns is not None:
            clients[client] = ns
    return sum(clients.values())


def snap():
    return {p: (cpu(p), switches(p), gpu_render_ns(p)) for p in pids}


s0, t0 = snap(), time.monotonic()
time.sleep(seconds)
s1, t1 = snap(), time.monotonic()
dt = t1 - t0
for p in pids:
    (c0, w0, g0), (c1, w1, g1) = s0[p], s1[p]
    print(json.dumps({
        "pid": p,
        "cpu_pct": round((c1 - c0) / tick / dt * 100, 2),
        "wakeups_s": round((w1 - w0) / dt, 1),
        "gpu_render_pct": round((g1 - g0) / 1e9 / dt * 100, 3),
    }))
