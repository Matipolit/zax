//! What something is doing: a state mark (running, needs you, done, failed, stopped), and how
//! long ago or for how long, as Kapelle says it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use taffy::{AlignItems, Dimension, JustifyContent, Style};

use super::chips::appear;
use crate::icons::Icon;
use crate::reactive::{self, Signal};
use crate::text::span;
use crate::theme::TypeSize;
use crate::ui::{BoxStyle, NodeId};
use crate::view::{Cx, IntoProp, Prop, View, ViewExt};
use crate::widgets::{icon, rich, spinner};

// State marks.

/// How something the agent runs is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Running,
    /// Waiting for the user: a question, an approval.
    NeedsYou,
    Done,
    Failed,
    Stopped,
}

impl IntoProp<Status> for Status {
    fn into_prop(self) -> Prop<Status> {
        Prop::Const(self)
    }
}

impl IntoProp<SystemTime> for SystemTime {
    fn into_prop(self) -> Prop<SystemTime> {
        Prop::Const(self)
    }
}

pub struct StateMark {
    status: Prop<Status>,
}

/// A 16 px mark for `status`: a spinner while running, a question mark in the accent while it
/// needs you, then a check, a cross or a stop sign in the status colours. A new status's mark
/// grows in from 0.6 and fades in (`gentle`), once.
pub fn state_mark(status: impl IntoProp<Status>) -> StateMark {
    StateMark { status: status.into_prop() }
}

const MARK: f32 = 16.0;

impl View for StateMark {
    fn build(self, cx: &mut Cx) -> NodeId {
        let side = Dimension::length(MARK);
        let id = cx.ui.borrow_mut().new_box(
            BoxStyle::default(),
            Style { size: taffy::Size { width: side, height: side }, flex_shrink: 0.0, align_items: AlignItems::CENTER, justify_content: JustifyContent::CENTER, ..Style::default() },
        );
        // The status, set only when it changes: the mark is built again only then.
        let current = reactive::signal(self.status.get_untracked());
        self.status.bind(move |s| current.set(s));
        let mut cx = cx.fork();
        let mut first = true;
        reactive::effect(move || {
            let status = current.get();
            let theme = cx.theme.clone();
            let mark = match status {
                Status::Running => spinner().size(MARK, MARK).build(&mut cx),
                Status::NeedsYou => icon(Icon::CircleHelp).size(MARK).color(theme.accent).build(&mut cx),
                Status::Done => icon(Icon::Check).size(MARK).color(theme.positive).build(&mut cx),
                Status::Failed => icon(Icon::CircleX).size(MARK).color(theme.negative).build(&mut cx),
                Status::Stopped => icon(Icon::Octagon).size(MARK).color(theme.warning).build(&mut cx),
            };
            cx.ui.borrow_mut().set_children(id, &[mark]);
            // Owned by this run: the next status takes this mark away.
            let ui = cx.ui.clone();
            reactive::on_cleanup(move || ui.borrow_mut().remove(mark));
            if !std::mem::take(&mut first) {
                appear(&cx, mark, theme.motion.gentle, 0.6);
            }
        });
        id
    }
}

// Elapsed times.

/// How long `d` is, as Kapelle says it: `42 s`, `14 min`, `3 h 12 min`; and as how long ago:
/// `just now` for the first minute, then `14 min ago`.
pub fn describe(d: Duration) -> (String, String) {
    let seconds = d.as_secs();
    let minutes = seconds / 60;
    let duration = if seconds < 60 {
        format!("{seconds} s")
    } else if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {} min", minutes / 60, minutes % 60)
    };
    let ago = if seconds < 60 { "just now".to_owned() } else { format!("{duration} ago") };
    (duration, ago)
}

/// How long from `d` until the text shown (`ago` or not) says something else (Kapelle's
/// `Elapsed.qml`, `nextChange`).
pub fn next_change(d: Duration, ago: bool) -> Duration {
    let first = Duration::from_secs(if ago { 60 } else { 1 });
    if d < first {
        return first - d;
    }
    let step = if d < Duration::from_secs(60) { 1_000_000_000u128 } else { 60_000_000_000 };
    Duration::from_nanos((step - d.as_nanos() % step) as u64)
}

pub struct Elapsed {
    since: Prop<SystemTime>,
    active: Prop<bool>,
    ago: bool,
    size: Option<TypeSize>,
}

/// How long since `since`, in `text_dim` with figures of one width: `42 s`, `14 min`,
/// `3 h 12 min`. While `active` and shown, it wakes once at each instant its text changes and
/// never in between; otherwise never.
pub fn elapsed(since: impl IntoProp<SystemTime>, active: impl IntoProp<bool>) -> Elapsed {
    Elapsed { since: since.into_prop(), active: active.into_prop(), ago: false, size: None }
}

impl Elapsed {
    /// As how long ago: `just now`, `14 min ago`.
    pub fn ago(mut self) -> Elapsed {
        self.ago = true;
        self
    }

    pub fn size(mut self, size: TypeSize) -> Elapsed {
        self.size = Some(size);
        self
    }
}

impl View for Elapsed {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let ago = self.ago;
        let words: Signal<String> = reactive::signal(String::new());
        let id = rich(move || vec![span(words.get()).tabular()]).size(self.size.unwrap_or(theme.type_scale.small)).color(theme.text_dim).build(cx);
        let shown = cx.ui.borrow_mut().shown_signal(id);
        // `since` on the reactive clock, worked out again when it changes: the clock is what
        // timers run on (and what tests set).
        let base = reactive::signal(reactive::now());
        self.since.bind(move |since| {
            let before = SystemTime::now().duration_since(since).unwrap_or_default();
            let now = reactive::now();
            base.set(now.checked_sub(before).unwrap_or(now));
        });
        let active = Rc::new(self.active);
        let (tick, fired): (Signal<u32>, Rc<Cell<Option<Instant>>>) = (reactive::signal(0), Rc::default());
        reactive::effect(move || {
            tick.get();
            // The time it was woken for, if a timer woke it; else the clock.
            let now = fired.take().unwrap_or_else(reactive::now);
            let d = now.saturating_duration_since(base.get());
            let (duration, as_ago) = describe(d);
            words.set(if ago { as_ago } else { duration });
            let on = match &*active {
                Prop::Const(v) => *v,
                Prop::Dyn(f) => f(),
            };
            if on && shown.get() {
                // Owned by this run: a change of what it reads stops it.
                let fired = fired.clone();
                let at = now + next_change(d, ago);
                reactive::timeout_at(at, move || {
                    fired.set(Some(at));
                    tick.update(|t| *t = t.wrapping_add(1));
                });
            }
        });
        id
    }
}
