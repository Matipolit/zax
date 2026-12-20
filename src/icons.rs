//! Line icons: Lucide's paths (`icons_data.rs`), stroked with zeno into the coverage atlas at the
//! size they are shown at, once per size, and tinted like glyphs.

use swash::zeno::{Cap, Fill, Join, Mask, Stroke, Transform};

pub use crate::icons_data::Icon;

/// What an icon view draws: one of the line icons, or a filled shape (a logo).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Line(Icon),
    /// An SVG path's data on a 24-unit grid, filled (non-zero), tinted like a line icon.
    Filled(&'static str),
}

impl From<Icon> for Glyph {
    fn from(icon: Icon) -> Glyph {
        Glyph::Line(icon)
    }
}

/// A filled shape for `icon(…)`: an SVG path's data on a 24-unit grid (a 24×24 viewBox), such
/// as a brand's logo. It is drawn in one colour, the icon's.
pub fn filled(path: &'static str) -> Glyph {
    Glyph::Filled(path)
}

/// Its image, `px`×`px` coverage bytes: a line icon's paths stroked 2 units wide (of the 24-unit
/// grid) with round caps and joins, a filled shape filled; scaled to `px`.
pub(crate) fn rasterize(glyph: Glyph, px: u32) -> Vec<u8> {
    let k = px as f32 / 24.0;
    let icon = match glyph {
        Glyph::Line(icon) => icon,
        Glyph::Filled(path) => {
            let mut out = vec![0u8; (px * px) as usize];
            let path = explicit(path);
            Mask::new(path.as_str()).style(Fill::NonZero).transform(Some(Transform::scale(k, k))).size(px, px).render_into(&mut out, None);
            return out;
        }
    };
    let mut out = vec![0u8; (px * px) as usize];
    let mut stroke = Stroke::new(2.0);
    stroke.cap(Cap::Round).join(Join::Round);
    // Each path on its own: a path may start with a relative move, which joined to the one
    // before would start where that one ended.
    for path in icon.paths() {
        let mut part = vec![0u8; out.len()];
        Mask::new(*path).style(stroke).transform(Some(Transform::scale(k, k))).size(px, px).render_into(&mut part, None);
        for (o, p) in out.iter_mut().zip(part) {
            *o = (*o).max(p);
        }
    }
    out
}

/// `path` with every segment naming its command, and its numbers apart: zeno drops a segment
/// that repeats the command before it for some commands (an arc after an arc), and SVG files
/// written by tools leave them out (`a1 1 0 0 0 1 1 2 2 0 0 0 1 1`, `.5.5`, flags run together).
fn explicit(path: &str) -> String {
    let arity = |c: char| match c.to_ascii_lowercase() {
        'm' | 'l' | 't' => 2,
        'h' | 'v' => 1,
        'c' => 6,
        's' | 'q' => 4,
        'a' => 7,
        _ => 0,
    };
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len() + path.len() / 4);
    let mut at = 0;
    let mut command: Option<char> = None;
    let mut args: Vec<&str> = Vec::new();
    let flush = |out: &mut String, command: &mut Option<char>, args: &mut Vec<&str>| {
        let Some(c) = *command else { return };
        let n = arity(c);
        if n == 0 {
            out.push(c);
            args.clear();
            return;
        }
        for (i, group) in args.chunks(n).enumerate() {
            if group.len() < n {
                break;
            }
            // A move's later pairs are lines.
            let c = match c {
                'm' if i > 0 => 'l',
                'M' if i > 0 => 'L',
                c => c,
            };
            out.push(c);
            out.push_str(&group.join(" "));
        }
        args.clear();
    };
    while at < bytes.len() {
        let b = bytes[at];
        if b.is_ascii_alphabetic() {
            flush(&mut out, &mut command, &mut args);
            command = Some(b as char);
            at += 1;
            continue;
        }
        if b == b' ' || b == b',' || b == b'\n' || b == b'\t' || b == b'\r' {
            at += 1;
            continue;
        }
        // An arc's flags are one digit each, written without a separator or not.
        let flag = command.is_some_and(|c| c.eq_ignore_ascii_case(&'a')) && matches!(args.len() % 7, 3 | 4);
        let start = at;
        if flag {
            at += 1;
        } else {
            if b == b'-' || b == b'+' {
                at += 1;
            }
            let mut dot = false;
            while at < bytes.len() {
                let c = bytes[at];
                if c.is_ascii_digit() {
                    at += 1;
                } else if c == b'.' && !dot {
                    dot = true;
                    at += 1;
                } else if (c == b'e' || c == b'E') && at + 1 < bytes.len() && (bytes[at + 1].is_ascii_digit() || bytes[at + 1] == b'-' || bytes[at + 1] == b'+') {
                    at += 2;
                } else {
                    break;
                }
            }
            if at == start {
                // Not a number: skip it.
                at += 1;
                continue;
            }
        }
        args.push(&path[start..at]);
    }
    flush(&mut out, &mut command, &mut args);
    out
}

#[cfg(test)]
mod tests {
    use super::Icon;

    #[test]
    fn a_path_spells_out_every_segment() {
        assert_eq!(super::explicit("M1 2 3 4a1 1 0 0 0-.5-.5 2 2 0 01.5.5Z"), "M1 2L3 4a1 1 0 0 0 -.5 -.5a2 2 0 0 1 .5 .5Z");
        assert_eq!(super::explicit("m0 0h1v1c1 2 3 4 5 6 7 8 9 10 11 12z"), "m0 0h1v1c1 2 3 4 5 6c7 8 9 10 11 12z");
    }

    #[test]
    fn a_shape_with_arcs_left_implicit_is_drawn_whole() {
        // Two half discs drawn as arcs, the second's command left out.
        let implicit = super::rasterize(super::Glyph::Filled("M4 12a8 8 0 0 1 16 0 8 8 0 0 1-16 0Z"), 24);
        let ink = |px: &[u8], y: usize| px[y * 24 + 12];
        assert_eq!(ink(&implicit, 6), 255, "the upper half");
        assert_eq!(ink(&implicit, 18), 255, "and the lower");
    }

    /// zeno reads a segment that repeats the command before it only for some commands (a second
    /// arc after one `a` was dropped, losing half of the globe and most of the gear): every
    /// segment of the generated data names its command, with all its numbers.
    #[test]
    fn every_path_segment_names_its_command() {
        for icon in Icon::ALL {
            for path in icon.paths() {
                let mut segments = Vec::new();
                for c in path.chars() {
                    if c.is_ascii_alphabetic() && c != 'e' {
                        segments.push((c, String::new()));
                    } else if let Some(last) = segments.last_mut() {
                        last.1.push(c);
                    }
                }
                for (cmd, args) in segments {
                    let n = match cmd.to_ascii_lowercase() {
                        'm' | 'l' | 't' => 2,
                        'h' | 'v' => 1,
                        'c' => 6,
                        's' | 'q' => 4,
                        'a' => 7,
                        'z' => 0,
                        _ => panic!("{icon:?}: unknown command {cmd}"),
                    };
                    let count = args.split([' ', ',']).filter(|a| !a.is_empty()).count();
                    assert_eq!(count, n, "{icon:?}: {cmd}{args} in {path}");
                }
            }
        }
    }
}
