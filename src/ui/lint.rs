//! The design system's rules, checked on a built tree: what a person sees as "slightly off".
//! A box inside a rounded box, its corner within the outer curve, has the radius that keeps the
//! two curves concentric (outer radius less the inset); padding, gaps and sizes sit on the 4 px
//! grid; borders are hairlines (1 px); text takes the type scale's sizes and line heights.
//! `ZAX_LINT=1` prints what a window breaks; tests hold components to it.

use super::{Kind, NodeId, Placed, Ui};
use crate::geom::LRect;

/// The type scale's (size, line height) pairs a text may take.
pub type TypeSizes<'a> = &'a [(f32, f32)];

impl Ui {
    /// What breaks the design's rules, one line each, in the window and its popups.
    pub fn design_lint(&self, sizes: TypeSizes) -> Vec<String> {
        let mut out = Vec::new();
        for root in self.root.into_iter().chain(self.popup_ids.iter().copied()) {
            if let Some(p) = self.placed_of(root) {
                self.lint_walk(root, &p, None, sizes, &mut out);
            }
        }
        out
    }

    fn lint_walk(&self, id: NodeId, p: &Placed, outer: Option<(LRect, f32)>, sizes: TypeSizes, out: &mut Vec<String>) {
        let n = self.node(id);
        if !n.visible || (n.wrapper.is_some() && !n.row_laid) {
            return;
        }
        let name = || self.lint_name(id);
        let b = p.bounds;
        let d = &n.decor;
        let decorated = d.background.is_some() || d.border > 0.0;
        // Concentric corners: a scale mid-animation draws both smaller, so only unscaled ones.
        if decorated
            && p.zoom == 1.0
            && let Some((a, ra)) = outer
        {
            let ra = ra.min(a.w / 2.0).min(a.h / 2.0);
            let own = d.corners.map_or(d.radius, |c| c.into_iter().fold(0.0, f32::max)).min(b.w / 2.0).min(b.h / 2.0);
            let (l, t, r, btm) = (b.x - a.x, b.y - a.y, a.x + a.w - b.x - b.w, a.y + a.h - b.y - b.h);
            for (i, j) in [(l, t), (r, t), (l, btm), (r, btm)] {
                if i < ra && j < ra && i >= 0.0 && j >= 0.0 {
                    let (lo, hi) = ((ra - i.max(j)).max(0.0), (ra - i.min(j)).max(0.0));
                    if own < lo - 0.5 || own > hi + 0.5 {
                        out.push(format!("{}: radius {own} inside a radius {ra} inset by {i}, {j}: wants {}", name(), if lo == hi { format!("{lo}") } else { format!("{lo} to {hi}") }));
                        break;
                    }
                }
            }
        }
        if d.border > 0.0 && d.border != 1.0 {
            out.push(format!("{}: border {} isn't a hairline (1)", name(), d.border));
        }
        // The 4 px grid.
        let style = self.taffy.style(n.taffy).unwrap();
        let lp = |v: taffy::LengthPercentage| (v.into_raw().tag() == taffy::CompactLength::LENGTH_TAG).then(|| v.into_raw().value());
        let lpa = |v: taffy::LengthPercentageAuto| (v.into_raw().tag() == taffy::CompactLength::LENGTH_TAG).then(|| v.into_raw().value());
        let dim = |v: taffy::Dimension| (v.into_raw().tag() == taffy::CompactLength::LENGTH_TAG).then(|| v.into_raw().value());
        let pad = style.padding;
        let mut lengths: Vec<(&str, Option<f32>)> = vec![("padding left", lp(pad.left)), ("padding right", lp(pad.right)), ("padding top", lp(pad.top)), ("padding bottom", lp(pad.bottom))];
        if !n.children.is_empty() {
            lengths.extend([("gap", lp(style.gap.height)), ("column gap", lp(style.gap.width))]);
        }
        // An animated size (a disclosure's height) passes through every value: only the others.
        if n.measure.is_none() && !n.clips {
            lengths.extend([("width", dim(style.size.width)), ("height", dim(style.size.height))]);
        }
        lengths.extend([("min width", lpa(style.min_size.width)), ("min height", lpa(style.min_size.height)), ("max width", lpa(style.max_size.width))]);
        for (what, v) in lengths {
            // A 1 px width or height is a hairline (a separator), as a border is.
            let hairline = v == Some(1.0) && (what == "width" || what == "height");
            if let Some(v) = v
                && v % 4.0 != 0.0
                && !hairline
            {
                out.push(format!("{}: {what} {v} is off the 4 px grid", name()));
            }
        }
        if let Kind::Text(t) = &n.kind {
            let on_scale = |size: f32, line: Option<f32>| sizes.iter().any(|&(s, l)| s == size && line == Some(l));
            if !on_scale(t.style.size, t.style.line) {
                out.push(format!("{}: text {} on {:?} isn't on the type scale", name(), t.style.size, t.style.line));
            }
            for (_, s) in &t.spans {
                if let Some(size) = s.size
                    && !s.hidden
                    && !on_scale(size, s.line)
                {
                    out.push(format!("{}: a span at {size} on {:?} isn't on the type scale", name(), s.line));
                }
            }
        }
        let largest = d.corners.map_or(d.radius, |c| c.into_iter().fold(0.0, f32::max));
        let shape = if decorated && largest > 0.0 { Some((b, largest)) } else { outer };
        let ctx = self.child_ctx(id, p);
        for &c in &n.children {
            let cn = self.node(c);
            if cn.placed && cn.layer.is_none() {
                let cp = self.placed(c, &ctx);
                self.lint_walk(c, &cp, shape, sizes, out);
            }
        }
    }

    /// How a lint line names a node: the first text in it.
    fn lint_name(&self, id: NodeId) -> String {
        fn first(ui: &Ui, id: NodeId) -> Option<String> {
            let n = ui.node(id);
            if let Kind::Text(t) = &n.kind {
                return Some(t.text.chars().take(24).collect());
            }
            n.children.iter().find_map(|&c| first(ui, c))
        }
        match first(self, id) {
            Some(t) => format!("{:?} ({id:?})", t),
            None => format!("a box ({id:?})"),
        }
    }
}
