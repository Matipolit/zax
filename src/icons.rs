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
            Mask::new(path).style(Fill::NonZero).transform(Some(Transform::scale(k, k))).size(px, px).render_into(&mut out, None);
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

#[cfg(test)]
mod tests {
    use super::Icon;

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
