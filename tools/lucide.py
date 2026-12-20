#!/usr/bin/env python3
"""Writes src/icons_data.rs: the Lucide icons zax ships, as SVG path data.

    tools/lucide.py DOWNLOAD_DIR

Fetches each icon's SVG from lucide-static (pinned) into DOWNLOAD_DIR, turns its shapes (path,
circle, rect, line, polyline, polygon) into path strings, and writes the Rust table. Lucide is
ISC-licensed; its notice goes at the top of the file.
"""
import os
import re
import sys
import urllib.request
import xml.etree.ElementTree as ET

VERSION = "1.94.0"
BASE = f"https://unpkg.com/lucide-static@{VERSION}"

# Variant name, Lucide name, and the older names Lucide has used for it.
ICONS = [
    ("ChevronRight", "chevron-right", []),
    ("ChevronDown", "chevron-down", []),
    ("Check", "check", []),
    ("X", "x", []),
    ("Plus", "plus", []),
    ("Copy", "copy", []),
    ("ArrowUp", "arrow-up", []),
    ("Square", "square", []),
    ("Terminal", "terminal", []),
    ("File", "file", []),
    ("FilePen", "file-pen", ["file-edit"]),
    ("Search", "search", []),
    ("Globe", "globe", []),
    ("Users", "users", []),
    ("CircleHelp", "circle-question-mark", ["circle-help", "help-circle"]),
    ("CircleAlert", "circle-alert", ["alert-circle"]),
    ("CircleCheck", "circle-check", ["check-circle"]),
    ("CircleX", "circle-x", ["x-circle"]),
    ("Octagon", "octagon", []),
    ("Paperclip", "paperclip", []),
    ("Settings", "settings", []),
    ("PanelLeft", "panel-left", ["sidebar"]),
    ("Sparkles", "sparkles", []),
    ("Shield", "shield", []),
    ("Clock", "clock", []),
    ("Ellipsis", "ellipsis", ["more-horizontal"]),
    ("CornerDownLeft", "corner-down-left", []),
    ("ArrowLeft", "arrow-left", []),
    ("ArrowDown", "arrow-down", []),
    ("Pencil", "pencil", []),
    ("Trash", "trash-2", ["trash"]),
    ("Archive", "archive", []),
    ("ArchiveRestore", "archive-restore", []),
    ("Unplug", "unplug", []),
    ("Folder", "folder", []),
    ("FolderOpen", "folder-open", []),
    ("FolderInput", "folder-input", []),
    ("ShieldCheck", "shield-check", []),
    ("ShieldAlert", "shield-alert", []),
    ("TriangleAlert", "triangle-alert", ["alert-triangle"]),
    ("Info", "info", []),
    ("Image", "image", []),
    ("ZoomIn", "zoom-in", []),
    ("ZoomOut", "zoom-out", []),
    ("Maximize", "maximize", []),
    ("Minimize", "minimize", []),
    ("RefreshCw", "refresh-cw", []),
    ("ExternalLink", "external-link", []),
    ("Quote", "quote", []),
    ("Monitor", "monitor", []),
    ("Palette", "palette", []),
    ("Layers", "layers", []),
    ("LayoutGrid", "layout-grid", []),
    ("Wrench", "wrench", []),
    ("FileText", "file-text", []),
    ("Code", "code", []),
    ("Eye", "eye", []),
    ("EyeOff", "eye-off", []),
    ("Send", "send", []),
    ("Undo", "undo-2", ["undo"]),
    ("Scissors", "scissors", []),
    ("ClipboardPaste", "clipboard-paste", []),
    ("MessageSquare", "message-square", []),
    ("Bell", "bell", []),
    ("Download", "download", []),
    ("Upload", "upload", []),
    ("Inbox", "inbox", []),
    ("Pause", "pause", []),
    ("Play", "play", []),
    ("Hourglass", "hourglass", []),
]


def fetch(name, alts, into):
    for n in [name] + alts:
        path = os.path.join(into, n + ".svg")
        if not os.path.exists(path):
            try:
                with urllib.request.urlopen(f"{BASE}/icons/{n}.svg") as r:
                    data = r.read()
            except Exception:
                continue
            with open(path, "wb") as f:
                f.write(data)
        return path
    sys.exit(f"no icon {name} (or {alts}) in lucide-static {VERSION}")


def num(v):
    return float(v)


def fmt(v):
    s = f"{v:.3f}".rstrip("0").rstrip(".")
    return s if s != "-0" else "0"


ARGS = {"m": 2, "l": 2, "h": 1, "v": 1, "c": 6, "s": 4, "q": 4, "t": 2, "a": 7, "z": 0}


def explicit(d):
    """The same path with a command letter before every segment: zeno reads a repeated segment
    only for some commands (not arcs). Arc flags may be written without separators."""
    out, i, cmd = [], 0, None

    def skip():
        nonlocal i
        while i < len(d) and d[i] in " ,\t\n":
            i += 1

    def number():
        nonlocal i
        skip()
        m = re.match(r"[-+]?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?", d[i:])
        if not m:
            sys.exit(f"bad path data at {d[i:]!r}")
        i += m.end()
        return m.group(0)

    def flag():
        nonlocal i
        skip()
        f = d[i]
        i += 1
        return f

    while True:
        skip()
        if i >= len(d):
            break
        if d[i].isalpha():
            cmd = d[i]
            i += 1
            if cmd in "zZ":
                out.append(cmd)
                continue
        elif cmd is None:
            sys.exit(f"path data starts with no command: {d!r}")
        n = ARGS[cmd.lower()]
        args = [number(), number(), number(), flag(), flag(), number(), number()] if cmd in "aA" else [number() for _ in range(n)]
        out.append(cmd + " ".join(args))
        # Coordinates after a move continue as lines.
        if cmd == "m":
            cmd = "l"
        elif cmd == "M":
            cmd = "L"
    return "".join(out)


def shape_to_path(el):
    tag = el.tag.split("}")[-1]
    a = el.attrib
    if tag == "path":
        return explicit(a["d"])
    if tag == "circle":
        cx, cy, r = num(a["cx"]), num(a["cy"]), num(a["r"])
        return f"M{fmt(cx - r)} {fmt(cy)}a{fmt(r)} {fmt(r)} 0 1 0 {fmt(2 * r)} 0a{fmt(r)} {fmt(r)} 0 1 0 {fmt(-2 * r)} 0z"
    if tag == "rect":
        x, y, w, h = num(a.get("x", 0)), num(a.get("y", 0)), num(a["width"]), num(a["height"])
        rx = num(a.get("rx", a.get("ry", 0)))
        ry = num(a.get("ry", rx))
        if rx == 0:
            return f"M{fmt(x)} {fmt(y)}h{fmt(w)}v{fmt(h)}h{fmt(-w)}z"
        return (
            f"M{fmt(x + rx)} {fmt(y)}h{fmt(w - 2 * rx)}a{fmt(rx)} {fmt(ry)} 0 0 1 {fmt(rx)} {fmt(ry)}"
            f"v{fmt(h - 2 * ry)}a{fmt(rx)} {fmt(ry)} 0 0 1 {fmt(-rx)} {fmt(ry)}"
            f"h{fmt(-(w - 2 * rx))}a{fmt(rx)} {fmt(ry)} 0 0 1 {fmt(-rx)} {fmt(-ry)}"
            f"v{fmt(-(h - 2 * ry))}a{fmt(rx)} {fmt(ry)} 0 0 1 {fmt(rx)} {fmt(-ry)}z"
        )
    if tag == "line":
        return f"M{a['x1']} {a['y1']}L{a['x2']} {a['y2']}"
    if tag in ("polyline", "polygon"):
        pts = re.findall(r"-?[\d.]+", a["points"])
        pairs = [f"{pts[i]} {pts[i + 1]}" for i in range(0, len(pts), 2)]
        return "M" + "L".join(pairs) + ("z" if tag == "polygon" else "")
    sys.exit(f"unhandled shape {tag}")


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    into = sys.argv[1]
    os.makedirs(into, exist_ok=True)
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    with urllib.request.urlopen(f"{BASE}/LICENSE") as r:
        licence = r.read().decode().split("\n---")[0].strip()
    out = [
        f"// Generated by tools/lucide.py from lucide-static {VERSION}; do not edit.",
        "//",
        "// The icons are Lucide's (https://lucide.dev):",
        "//",
    ]
    out += [("// " + l).rstrip() for l in licence.splitlines()]
    out += ["", "/// A line icon: Lucide's, drawn on a 24×24 grid with 2-unit strokes.", "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]", "pub enum Icon {"]
    out += [f"    {v}," for v, _, _ in ICONS]
    out += ["}", "", "impl Icon {", f"    pub const ALL: [Icon; {len(ICONS)}] = ["]
    out += [f"        Icon::{v}," for v, _, _ in ICONS]
    out += ["    ];", "", "    /// Its strokes, as SVG path data on the 24×24 grid.", "    pub fn paths(self) -> &'static [&'static str] {", "        match self {"]
    for v, name, alts in ICONS:
        svg = ET.parse(fetch(name, alts, into)).getroot()
        paths = [shape_to_path(el) for el in svg.iter() if el is not svg]
        body = ", ".join('"' + p + '"' for p in paths)
        out.append(f"            Icon::{v} => &[{body}],")
    out += ["        }", "    }", "}", ""]
    with open(os.path.join(root, "src", "icons_data.rs"), "w") as f:
        f.write("\n".join(out))


main()
