//! Drops: files, links or text dragged from another window (a file manager, a browser) onto a
//! view that takes them (`ViewExt::on_drop`). While a drag hovers the window, the innermost view
//! under it that takes drops is its target; the views around it that watch (`drop_hover`) are
//! told, for a "drop here" overlay. The run loop says what the drag holds, where it moves, and
//! what was dropped once read (`wayland.rs`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use super::{NodeId, Ui};
use crate::reactive::{Scope, Signal};

/// What a drag holds that views take: a list of files or links (`text/uri-list`), or text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropKind {
    Uris,
    Text,
}

/// What was dropped on a view (`ViewExt::on_drop`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    /// Local files and folders (`file://` links, decoded).
    pub paths: Vec<PathBuf>,
    /// Other links, as they came (`https://…`).
    pub urls: Vec<String>,
    /// Text, when the drag held text and no list of links.
    pub text: Option<String>,
}

impl Dropped {
    /// What a drop's bytes say, as `kind`.
    pub fn read(kind: DropKind, bytes: &[u8]) -> Dropped {
        let s = String::from_utf8_lossy(bytes);
        match kind {
            DropKind::Text => Dropped { text: Some(s.into_owned()), ..Dropped::default() },
            DropKind::Uris => {
                let mut d = Dropped::default();
                // RFC 2483: a link a line, lines starting with # are comments.
                for line in s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                    match file_path(line) {
                        Some(p) => d.paths.push(p),
                        None => d.urls.push(line.to_owned()),
                    }
                }
                d
            }
        }
    }
}

/// A `file://` link's path (its host, if any, left out), its %-escapes decoded.
fn file_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

pub(crate) type DropHandler = Rc<RefCell<dyn FnMut(Dropped)>>;

/// The views that take drops and watch for them, and the drag over the window.
#[derive(Default)]
pub(super) struct Drops {
    takers: Vec<(NodeId, DropHandler, Scope)>,
    watchers: Vec<(NodeId, Signal<bool>)>,
    /// What the drag over the window holds, while one does.
    kind: Option<DropKind>,
    /// Where the drag would go, and the watchers told it is over them.
    target: Option<NodeId>,
    lit: Vec<Signal<bool>>,
    /// Where the last drop went, until its data is read.
    dropped_on: Option<NodeId>,
}

impl Ui {
    /// Gives what is dropped on it to `handler`.
    pub(crate) fn set_on_drop(&mut self, id: NodeId, handler: DropHandler, scope: Scope) {
        let mut takers = std::mem::take(&mut self.drops.takers);
        takers.retain(|(n, ..)| self.is_alive(*n));
        takers.push((id, handler, scope));
        self.drops.takers = takers;
    }

    /// Tells `s` whether a drag that a view taking drops would take is over it (or a view inside
    /// it).
    pub(crate) fn set_drop_hover(&mut self, id: NodeId, s: Signal<bool>) {
        let mut watchers = std::mem::take(&mut self.drops.watchers);
        watchers.retain(|(n, _)| self.is_alive(*n));
        watchers.push((id, s));
        self.drops.watchers = watchers;
    }

    fn drop_handler(&self, id: NodeId) -> Option<(DropHandler, Scope)> {
        self.drops.takers.iter().find(|(n, _, s)| *n == id && s.is_alive()).map(|(_, h, s)| (h.clone(), *s))
    }

    /// A drag came over the window holding `kind` (`None`: nothing views take), at `x`, `y`.
    /// Returns whether a view there takes it.
    pub fn drag_enter(&mut self, x: f32, y: f32, kind: Option<DropKind>) -> bool {
        self.drops.kind = kind;
        self.drop_drag_move(x, y)
    }

    /// The drag moved: returns whether a view there takes it.
    pub fn drop_drag_move(&mut self, x: f32, y: f32) -> bool {
        let target = match self.drops.kind {
            Some(_) => {
                let hits = self.hits(x, y);
                hits.iter().map(|&(id, _)| id).find(|&id| self.drop_handler(id).is_some() && self.is_enabled(id))
            }
            None => None,
        };
        self.set_drop_target(target);
        target.is_some()
    }

    /// The drag left the window, or was let go.
    pub fn drag_leave(&mut self) {
        self.drops.kind = None;
        self.set_drop_target(None);
    }

    /// The drag was let go where it last was: whether a view takes it (what it holds, once read,
    /// goes to `dropped`).
    pub fn drag_drop(&mut self) -> bool {
        let target = self.drops.target;
        self.drops.dropped_on = target;
        self.drag_leave();
        target.is_some()
    }

    /// What the last drop held, read: to the view it was let go on, and its handler to run.
    pub(crate) fn take_drop_handler(&mut self) -> Option<(DropHandler, Scope)> {
        let id = self.drops.dropped_on.take().filter(|&id| self.is_alive(id))?;
        self.drop_handler(id)
    }

    /// The view the drag over the window would go to.
    pub fn drop_target(&self) -> Option<NodeId> {
        self.drops.target
    }

    fn set_drop_target(&mut self, target: Option<NodeId>) {
        if target == self.drops.target && (target.is_some() || self.drops.lit.is_empty()) {
            return;
        }
        self.drops.target = target;
        // The watchers on it and around it.
        let mut lit = Vec::new();
        let mut at = target;
        while let Some(id) = at.filter(|&id| self.is_alive(id)) {
            lit.extend(self.drops.watchers.iter().filter(|(n, s)| *n == id && s.is_alive()).map(|(_, s)| *s));
            at = self.node(id).parent;
        }
        for s in std::mem::take(&mut self.drops.lit) {
            if s.is_alive() && !lit.contains(&s) {
                s.set(false);
            }
        }
        for s in &lit {
            s.set(true);
        }
        self.drops.lit = lit;
    }
}
