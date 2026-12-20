//! The reactive core: signals, effects that rerun when a signal they read changes, timers, and
//! scopes that own all of these and dispose them together.
//!
//! Setting a signal only marks the effects that read it; `flush` reruns them, once each, in the
//! order they were made. The run loop flushes after handling an iteration's input and timers, so
//! several sets in one handler cost one rerun.
//!
//! Everything belongs to the scope that is current when it is made. An effect's rerun first
//! disposes what its previous run made; event handlers and timer callbacks run in their owner's
//! scope. Nothing outlives what owns it.
//!
//! The runtime is thread-local and never borrowed while user code runs, so effects may read and
//! set signals, make effects and dispose scopes freely.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How many effect runs one flush allows before it decides the effects feed each other forever.
const FLUSH_CAP: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Id {
    index: u32,
    generation: u32,
}

/// Slots with generations: an id outlives what it named without ever naming something else.
struct Arena<T> {
    slots: Vec<(u32, Option<T>)>,
    free: Vec<u32>,
}

impl<T> Arena<T> {
    const fn new() -> Arena<T> {
        Arena { slots: Vec::new(), free: Vec::new() }
    }

    fn insert(&mut self, value: T) -> Id {
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.0 += 1;
            slot.1 = Some(value);
            Id { index, generation: slot.0 }
        } else {
            self.slots.push((0, Some(value)));
            Id { index: self.slots.len() as u32 - 1, generation: 0 }
        }
    }

    fn get(&self, id: Id) -> Option<&T> {
        match self.slots.get(id.index as usize) {
            Some((g, Some(v))) if *g == id.generation => Some(v),
            _ => None,
        }
    }

    fn get_mut(&mut self, id: Id) -> Option<&mut T> {
        match self.slots.get_mut(id.index as usize) {
            Some((g, Some(v))) if *g == id.generation => Some(v),
            _ => None,
        }
    }

    fn remove(&mut self, id: Id) -> Option<T> {
        match self.slots.get_mut(id.index as usize) {
            Some((g, v @ Some(_))) if *g == id.generation => {
                self.free.push(id.index);
                v.take()
            }
            _ => None,
        }
    }

    fn len(&self) -> usize {
        self.slots.len() - self.free.len()
    }
}

type Callback = Rc<RefCell<dyn FnMut()>>;

struct SignalSlot {
    value: Rc<RefCell<dyn Any>>,
    /// The effects that read it, each with the run it read it in: an entry of an earlier run
    /// (or of an effect gone) is stale, skipped, and dropped once they are half of them.
    subscribers: Vec<(Id, u32)>,
    /// How many entries went stale since the list was last compacted.
    stale: u32,
}

impl SignalSlot {
    /// One more of its entries went stale: compacted once they are half, so that dropping a
    /// dependency costs O(1) however many effects read the signal (a theme, a text size).
    fn went_stale(&mut self, effects: &Arena<EffectSlot>) {
        self.stale += 1;
        if self.stale as usize * 2 > self.subscribers.len() {
            self.subscribers.retain(|&(e, run)| effects.get(e).is_some_and(|effect| effect.run == run));
            self.stale = 0;
        }
    }
}

struct EffectSlot {
    f: Callback,
    deps: Vec<Id>,
    /// What its runs make lives here; emptied before each rerun.
    inner: Id,
    order: u64,
    /// Counts its runs: a signal's entry for it is current only with the same count.
    run: u32,
}

struct TimerSlot {
    f: Callback,
    deadline: Instant,
    /// For an interval: its start and period; its deadlines are `start + k × period`.
    every: Option<(Instant, Duration)>,
    owner: Id,
}

type TaskFn = Rc<RefCell<dyn FnMut(Instant) -> bool>>;

struct TaskSlot {
    f: TaskFn,
    owner: Id,
}

#[derive(Default)]
struct ScopeSlot {
    parent: Option<Id>,
    children: Vec<Id>,
    /// Children disposed on their own since `children` was last compacted: they are dropped
    /// once half are gone, so that disposing N siblings one by one costs O(N), not O(N²).
    gone: u32,
    signals: Vec<Id>,
    effects: Vec<Id>,
    timers: Vec<Id>,
    tasks: Vec<Id>,
    cleanups: Vec<Box<dyn FnOnce()>>,
}

struct Runtime {
    signals: Arena<SignalSlot>,
    effects: Arena<EffectSlot>,
    timers: Arena<TimerSlot>,
    tasks: Arena<TaskSlot>,
    /// Frame tasks that want the next frame.
    awake: Vec<Id>,
    scopes: Arena<ScopeSlot>,
    root: Id,
    scope: Id,
    effect: Option<Id>,
    tracking: bool,
    dirty: BTreeSet<(u64, Id)>,
    next_order: u64,
}

impl Runtime {
    fn new() -> Runtime {
        let mut scopes = Arena::new();
        let root = scopes.insert(ScopeSlot::default());
        Runtime {
            signals: Arena::new(),
            effects: Arena::new(),
            timers: Arena::new(),
            tasks: Arena::new(),
            awake: Vec::new(),
            scopes,
            root,
            scope: root,
            effect: None,
            tracking: true,
            dirty: BTreeSet::new(),
            next_order: 0,
        }
    }
}

thread_local! {
    static RT: RefCell<Runtime> = RefCell::new(Runtime::new());
    /// The time timers are being run for, while they run.
    static TIMER_NOW: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The time to step animations by: inside a timer callback or a frame task, the time they run
/// for (so every callback of a run agrees on it); elsewhere, the clock.
pub fn now() -> Instant {
    TIMER_NOW.with(|t| t.get()).unwrap_or_else(Instant::now)
}

fn rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RT.with(|rt| f(&mut rt.borrow_mut()))
}

// The generic functions below (`effect`, `signal`, `Scope::run`, ...) only erase their closure or
// value and call a non-generic body: an app calls them with hundreds of closures, and each would
// otherwise be compiled again for every one.

/// What `enter` replaced, for `leave` to put back.
type Saved = (Id, Option<Id>, bool);

/// Makes `scope` current, with `effect` (if `tracking`) recording what is read.
fn enter(scope: Id, effect: Option<Id>, tracking: bool) -> Saved {
    rt(|rt| {
        let saved = (rt.scope, rt.effect, rt.tracking);
        rt.scope = scope;
        rt.effect = effect;
        rt.tracking = tracking;
        saved
    })
}

fn leave(saved: Saved) {
    rt(|rt| (rt.scope, rt.effect, rt.tracking) = saved);
}

// Scopes.

/// An owner of signals, effects, timers, cleanups and child scopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Scope(Id);

impl Scope {
    /// The scope things are made in right now.
    pub fn current() -> Scope {
        rt(|rt| Scope(rt.scope))
    }

    /// A new scope under `self`.
    pub fn child(self) -> Scope {
        rt(|rt| {
            let id = rt.scopes.insert(ScopeSlot { parent: Some(self.0), ..ScopeSlot::default() });
            if let Some(parent) = rt.scopes.get_mut(self.0) {
                parent.children.push(id);
            }
            Scope(id)
        })
    }

    /// Runs `f` with this scope current and no effect tracking reads.
    pub fn run<R>(self, f: impl FnOnce() -> R) -> R {
        let saved = enter(self.0, None, false);
        let result = f();
        leave(saved);
        result
    }

    /// Disposes everything it owns, its child scopes included, then itself.
    pub fn dispose(self) {
        dispose_contents(self.0);
        rt(|rt| {
            if let Some(slot) = rt.scopes.remove(self.0)
                && let Some(parent) = slot.parent.and_then(|p| rt.scopes.get_mut(p))
            {
                parent.gone += 1;
                if parent.gone as usize * 2 > parent.children.len() {
                    let mut children = std::mem::take(&mut parent.children);
                    children.retain(|&c| rt.scopes.get(c).is_some());
                    let parent = rt.scopes.get_mut(slot.parent.unwrap()).unwrap();
                    parent.children = children;
                    parent.gone = 0;
                }
            }
        });
    }

    pub fn is_alive(self) -> bool {
        rt(|rt| rt.scopes.get(self.0).is_some())
    }
}

/// Disposes what `scope` owns, keeping the scope. Cleanups run last, without the runtime
/// borrowed, children's before their parent's.
fn dispose_contents(scope: Id) {
    let (children, cleanups) = rt(|rt| {
        let Some(slot) = rt.scopes.get_mut(scope) else { return (Vec::new(), Vec::new()) };
        let children = std::mem::take(&mut slot.children);
        slot.gone = 0;
        let signals = std::mem::take(&mut slot.signals);
        let effects = std::mem::take(&mut slot.effects);
        let timers = std::mem::take(&mut slot.timers);
        let tasks = std::mem::take(&mut slot.tasks);
        let cleanups = std::mem::take(&mut slot.cleanups);
        for t in tasks {
            rt.tasks.remove(t);
            rt.awake.retain(|a| *a != t);
        }
        for s in signals {
            rt.signals.remove(s);
        }
        for t in timers {
            rt.timers.remove(t);
        }
        let mut inner = Vec::new();
        for e in effects {
            if let Some(effect) = rt.effects.remove(e) {
                rt.dirty.remove(&(effect.order, e));
                for d in effect.deps {
                    if let Some(s) = rt.signals.get_mut(d) {
                        s.went_stale(&rt.effects);
                    }
                }
                inner.push(effect.inner);
            }
        }
        let mut all = children;
        all.extend(inner);
        (all, cleanups)
    });
    for child in children {
        Scope(child).dispose();
    }
    for cleanup in cleanups.into_iter().rev() {
        cleanup();
    }
}

/// Runs `f` when the current scope is disposed (or, inside an effect, before its next run).
pub fn on_cleanup(f: impl FnOnce() + 'static) {
    add_cleanup(Box::new(f));
}

fn add_cleanup(f: Box<dyn FnOnce()>) {
    rt(|rt| {
        let scope = rt.scope;
        if let Some(slot) = rt.scopes.get_mut(scope) {
            slot.cleanups.push(f);
        }
    });
}

/// Runs `f` without its signal reads being tracked by the current effect.
pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    let tracking = set_tracking(false);
    let result = f();
    set_tracking(tracking);
    result
}

/// Sets whether the running effect records reads; returns what it was.
fn set_tracking(on: bool) -> bool {
    rt(|rt| std::mem::replace(&mut rt.tracking, on))
}

// Signals.

/// A value that effects can depend on. `Copy`: move it into as many closures as needed.
pub struct Signal<T> {
    id: Id,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Signal<T> {}

impl<T> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T> Eq for Signal<T> {}

impl<T> std::hash::Hash for Signal<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<T> std::fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Signal({}:{})", self.id.index, self.id.generation)
    }
}

/// A new signal, owned by the current scope.
pub fn signal<T: 'static>(value: T) -> Signal<T> {
    Signal { id: add_signal(Rc::new(RefCell::new(value))), _t: PhantomData }
}

fn add_signal(value: Rc<RefCell<dyn Any>>) -> Id {
    rt(|rt| {
        let id = rt.signals.insert(SignalSlot { value, subscribers: Vec::new(), stale: 0 });
        let scope = rt.scope;
        if let Some(slot) = rt.scopes.get_mut(scope) {
            slot.signals.push(id);
        }
        id
    })
}

/// A signal's value; with `track`, the running effect (if tracking) now depends on it.
fn signal_cell(id: Id, track: bool) -> Rc<RefCell<dyn Any>> {
    rt(|rt| {
        let effect = if track && rt.tracking { rt.effect } else { None };
        let Some(slot) = rt.signals.get_mut(id) else { panic!("Signal({}:{}) was used after its scope was disposed", id.index, id.generation) };
        let cell = slot.value.clone();
        // An effect's own list is short, a signal's may be long: whether it already reads the
        // signal is asked of the effect.
        if let Some(e) = effect
            && let Some(effect) = rt.effects.get_mut(e)
            && !effect.deps.contains(&id)
        {
            effect.deps.push(id);
            slot.subscribers.push((e, effect.run));
        }
        cell
    })
}

/// Marks dirty whatever read the signal.
fn notify_signal(id: Id) {
    rt(|rt| {
        let Runtime { signals, effects, dirty, .. } = rt;
        let Some(slot) = signals.get_mut(id) else { return };
        // The stale entries go on the way.
        slot.subscribers.retain(|&(e, run)| match effects.get(e) {
            Some(effect) if effect.run == run => {
                dirty.insert((effect.order, e));
                true
            }
            _ => false,
        });
        slot.stale = 0;
    });
}

impl<T: 'static> Signal<T> {
    fn cell(&self, track: bool) -> Rc<RefCell<dyn Any>> {
        signal_cell(self.id, track)
    }

    /// Reads by reference; the running effect now depends on it.
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let cell = self.cell(true);
        let value = cell.borrow();
        f(value.downcast_ref::<T>().expect("a signal's type"))
    }

    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let cell = self.cell(false);
        let value = cell.borrow();
        f(value.downcast_ref::<T>().expect("a signal's type"))
    }

    /// Changes it in place and notifies whatever read it, even if nothing changed.
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        let cell = self.cell(false);
        f(cell.borrow_mut().downcast_mut::<T>().expect("a signal's type"));
        self.notify();
    }

    fn notify(&self) {
        notify_signal(self.id);
    }

    pub fn is_alive(&self) -> bool {
        rt(|rt| rt.signals.get(self.id).is_some())
    }
}

impl<T: Clone + 'static> Signal<T> {
    /// Its value; the running effect now depends on it.
    pub fn get(&self) -> T {
        self.with(T::clone)
    }

    pub fn get_untracked(&self) -> T {
        self.with_untracked(T::clone)
    }
}

impl<T: PartialEq + 'static> Signal<T> {
    /// Sets it, notifying whatever read it, unless the value is the same.
    pub fn set(&self, value: T) {
        let cell = self.cell(false);
        {
            let mut current = cell.borrow_mut();
            let current = current.downcast_mut::<T>().expect("a signal's type");
            if *current == value {
                return;
            }
            *current = value;
        }
        self.notify();
    }
}

// Effects.

/// Runs `f` now and again whenever a signal it read changes (after the next `flush`). Owned by
/// the current scope.
pub fn effect(f: impl FnMut() + 'static) {
    add_effect(Rc::new(RefCell::new(f)));
}

fn add_effect(f: Callback) {
    let id = rt(|rt| {
        let owner = rt.scope;
        let inner = rt.scopes.insert(ScopeSlot { parent: Some(owner), ..ScopeSlot::default() });
        let order = rt.next_order;
        rt.next_order += 1;
        let id = rt.effects.insert(EffectSlot { f, deps: Vec::new(), inner, order, run: 0 });
        if let Some(slot) = rt.scopes.get_mut(owner) {
            slot.effects.push(id);
        }
        id
    });
    run_effect(id);
}

fn run_effect(id: Id) {
    let Some((f, inner)) = rt(|rt| {
        let effect = rt.effects.get_mut(id)?;
        let deps = std::mem::take(&mut effect.deps);
        // The entries of the run before go stale; this run subscribes anew.
        effect.run = effect.run.wrapping_add(1);
        let (f, inner) = (effect.f.clone(), effect.inner);
        for d in deps {
            if let Some(s) = rt.signals.get_mut(d) {
                s.went_stale(&rt.effects);
            }
        }
        Some((f, inner))
    }) else {
        return;
    };
    // What the previous run made goes before this one makes anew.
    dispose_contents(inner);
    let saved = enter(inner, Some(id), true);
    (f.borrow_mut())();
    leave(saved);
}

/// Reruns every effect a signal change marked, once each, in the order they were made, until
/// none is left. Returns how many ran.
pub fn flush() -> usize {
    let mut runs = 0;
    loop {
        let Some((_, id)) = rt(|rt| rt.dirty.pop_first()) else { return runs };
        run_effect(id);
        runs += 1;
        if runs >= FLUSH_CAP {
            rt(|rt| rt.dirty.clear());
            if cfg!(debug_assertions) {
                panic!("zax: effects kept marking each other dirty: {FLUSH_CAP} runs in one flush");
            }
            eprintln!("zax: effects kept marking each other dirty: stopped after {FLUSH_CAP} runs");
            return runs;
        }
    }
}

/// Whether any effect waits for a flush.
pub fn pending() -> bool {
    rt(|rt| !rt.dirty.is_empty())
}

// Timers.

/// A running timer; stopping it is optional, its scope stops it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer(Id);

impl Timer {
    pub fn stop(self) {
        rt(|rt| {
            if let Some(t) = rt.timers.remove(self.0)
                && let Some(scope) = rt.scopes.get_mut(t.owner)
            {
                scope.timers.retain(|x| *x != self.0);
            }
        });
    }
}

fn add_timer(f: Callback, deadline: Instant, every: Option<(Instant, Duration)>) -> Timer {
    rt(|rt| {
        let owner = rt.scope;
        let id = rt.timers.insert(TimerSlot { f, deadline, every, owner });
        if let Some(slot) = rt.scopes.get_mut(owner) {
            slot.timers.push(id);
        }
        Timer(id)
    })
}

/// Calls `f` every `period` from now, on the clock: steps that were missed (a hidden window
/// runs no timers) are skipped, not caught up.
pub fn interval(period: Duration, f: impl FnMut() + 'static) -> Timer {
    let start = Instant::now();
    add_timer(Rc::new(RefCell::new(f)), start + period, Some((start, period)))
}

/// Calls `f` every `period` on the shared clock (see `clock_epoch`): every timer made this way
/// with the same period is due at the same instants, so several of them (spinners) wake the loop
/// once together, not each on its own. The first call is at the clock's next step.
pub fn interval_aligned(period: Duration, f: impl FnMut() + 'static) -> Timer {
    let start = clock_epoch();
    let now = Instant::now();
    let steps = (now.saturating_duration_since(start).as_nanos() / period.as_nanos().max(1)) as u32 + 1;
    add_timer(Rc::new(RefCell::new(f)), start + period * steps, Some((start, period)))
}

/// The shared clock's start: an instant on a whole second of wall time, so steps of a second's
/// fractions fall on the same instants in every timer, and in every window (each process works
/// it out from the wall clock).
pub fn clock_epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(|| {
        let now = Instant::now();
        let into_second = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(Duration::ZERO, |d| Duration::from_nanos(d.subsec_nanos() as u64));
        // A second back, so that it is never after an instant taken before it was asked.
        now.checked_sub(into_second + Duration::from_secs(1)).unwrap_or(now)
    })
}

/// Calls `f` once, `delay` from now.
pub fn timeout(delay: Duration, f: impl FnMut() + 'static) -> Timer {
    add_timer(Rc::new(RefCell::new(f)), Instant::now() + delay, None)
}

/// Calls `f` once, at `deadline`: for a time worked out from the clock a timer ran at (see
/// `now`), which `timeout`'s "from now" would drift from.
pub fn timeout_at(deadline: Instant, f: impl FnMut() + 'static) -> Timer {
    add_timer(Rc::new(RefCell::new(f)), deadline, None)
}

/// The soonest deadline of any timer.
pub fn next_deadline() -> Option<Instant> {
    rt(|rt| rt.timers.slots.iter().filter_map(|(_, t)| t.as_ref().map(|t| t.deadline)).min())
}

/// Runs every timer due at `now`, each in its owner's scope. Returns how many ran.
pub fn run_timers(now: Instant) -> usize {
    let due: Vec<(Id, Callback, Id)> = rt(|rt| {
        let mut due = Vec::new();
        let ids: Vec<Id> = rt
            .timers
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, (g, t))| t.as_ref().filter(|t| t.deadline <= now).map(|_| Id { index: i as u32, generation: *g }))
            .collect();
        for id in ids {
            let t = rt.timers.get_mut(id).unwrap();
            due.push((id, t.f.clone(), t.owner));
            match t.every {
                Some((start, period)) => {
                    let steps = ((now - start).as_nanos() / period.as_nanos()) as u32 + 1;
                    t.deadline = start + period * steps;
                }
                None => {
                    let owner = t.owner;
                    rt.timers.remove(id);
                    if let Some(scope) = rt.scopes.get_mut(owner) {
                        scope.timers.retain(|x| *x != id);
                    }
                }
            }
        }
        due
    });
    let n = due.len();
    TIMER_NOW.with(|t| t.set(Some(now)));
    for (_, f, owner) in due {
        if rt(|rt| rt.scopes.get(owner).is_some()) {
            Scope(owner).run(|| (f.borrow_mut())());
        }
    }
    TIMER_NOW.with(|t| t.set(None));
    n
}

// Frame tasks.

/// Work done once per frame while it lasts: animations. Owned by the current scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTask(Id);

/// A frame task, asleep: `f` runs once per frame (with the time the frame will be shown) after
/// a `wake`, until it returns false.
pub fn frame_task(f: impl FnMut(Instant) -> bool + 'static) -> FrameTask {
    add_frame_task(Rc::new(RefCell::new(f)))
}

fn add_frame_task(f: TaskFn) -> FrameTask {
    rt(|rt| {
        let owner = rt.scope;
        let id = rt.tasks.insert(TaskSlot { f, owner });
        if let Some(slot) = rt.scopes.get_mut(owner) {
            slot.tasks.push(id);
        }
        FrameTask(id)
    })
}

impl FrameTask {
    /// It wants frames again.
    pub fn wake(self) {
        rt(|rt| {
            if rt.tasks.get(self.0).is_some() && !rt.awake.contains(&self.0) {
                rt.awake.push(self.0);
            }
        });
    }
}

/// Whether any frame task wants a frame.
pub fn frames_wanted() -> bool {
    rt(|rt| !rt.awake.is_empty())
}

/// Runs the awake frame tasks for a frame shown at `at`, each in its owner's scope; those that
/// are done go to sleep. Returns how many ran.
pub fn run_frame_tasks(at: Instant) -> usize {
    let awake: Vec<(Id, TaskFn, Id)> =
        rt(|rt| rt.awake.iter().filter_map(|&id| rt.tasks.get(id).map(|t| (id, t.f.clone(), t.owner))).collect());
    TIMER_NOW.with(|t| t.set(Some(at)));
    for (id, f, owner) in &awake {
        let more = Scope(*owner).run(|| (f.borrow_mut())(at));
        if !more {
            rt(|rt| rt.awake.retain(|a| a != id));
        }
    }
    TIMER_NOW.with(|t| t.set(None));
    awake.len()
}

/// How many signals, effects and timers are alive: for tests and leak checks.
pub fn counts() -> (usize, usize, usize) {
    rt(|rt| (rt.signals.len(), rt.effects.len(), rt.timers.len()))
}

/// The root scope: what is made outside any other.
pub fn root() -> Scope {
    rt(|rt| Scope(rt.root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Each test in its own scope, disposed at the end, so the thread's runtime stays clean.
    fn scoped(f: impl FnOnce()) {
        let s = root().child();
        s.run(f);
        s.dispose();
        flush();
    }

    #[test]
    fn an_effect_runs_once_when_made() {
        scoped(|| {
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            effect(move || r.set(r.get() + 1));
            assert_eq!(runs.get(), 1);
        });
    }

    #[test]
    fn an_effect_reruns_after_a_signal_it_read_changes() {
        scoped(|| {
            let count = signal(0);
            let seen = Rc::new(Cell::new(-1));
            let s = seen.clone();
            effect(move || s.set(count.get()));
            count.set(5);
            assert_eq!(seen.get(), 0, "not before the flush");
            flush();
            assert_eq!(seen.get(), 5);
        });
    }

    #[test]
    fn setting_an_equal_value_reruns_nothing() {
        scoped(|| {
            let count = signal(3);
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            effect(move || {
                count.get();
                r.set(r.get() + 1);
            });
            count.set(3);
            assert_eq!(flush(), 0);
            assert_eq!(runs.get(), 1);
        });
    }

    #[test]
    fn two_sets_in_one_batch_cause_one_rerun() {
        scoped(|| {
            let a = signal(0);
            let b = signal(0);
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            effect(move || {
                a.get();
                b.get();
                r.set(r.get() + 1);
            });
            a.set(1);
            b.set(1);
            a.set(2);
            assert_eq!(flush(), 1);
            assert_eq!(runs.get(), 2);
        });
    }

    #[test]
    fn an_unrelated_signal_reruns_nothing() {
        scoped(|| {
            let read = signal(0);
            let other = signal(0);
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            effect(move || {
                read.get();
                r.set(r.get() + 1);
            });
            other.set(9);
            assert_eq!(flush(), 0);
            assert_eq!(runs.get(), 1);
        });
    }

    #[test]
    fn dependencies_are_tracked_anew_on_every_run() {
        scoped(|| {
            let use_a = signal(true);
            let a = signal(0);
            let b = signal(0);
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            effect(move || {
                r.set(r.get() + 1);
                if use_a.get() { a.get() } else { b.get() };
            });
            use_a.set(false);
            flush();
            // It reads b now, and no longer a.
            a.set(1);
            assert_eq!(flush(), 0);
            b.set(1);
            assert_eq!(flush(), 1);
            assert_eq!(runs.get(), 3);
        });
    }

    #[test]
    fn dependencies_dropped_over_many_runs_stay_dropped_and_their_lists_stay_short() {
        scoped(|| {
            let use_a = signal(true);
            let a = signal(0);
            let b = signal(0);
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            effect(move || {
                r.set(r.get() + 1);
                if use_a.get() { a.get() } else { b.get() };
            });
            // Many effects read `a`, and go: a theme's signal, read by every row of a list.
            let rows = Scope::current().child();
            rows.run(|| {
                for _ in 0..100 {
                    effect(move || {
                        a.get();
                    });
                }
            });
            for _ in 0..1000 {
                use_a.update(|on| *on = !*on);
                flush();
            }
            rows.dispose();
            // It read `a` last (an even number of flips), and still does; `b` no longer.
            let before = runs.get();
            b.set(1);
            assert_eq!(flush(), 0);
            a.set(1);
            assert_eq!(flush(), 1);
            assert_eq!(runs.get(), before + 1);
            let lengths = rt(|rt| (rt.signals.get(a.id).unwrap().subscribers.len(), rt.signals.get(b.id).unwrap().subscribers.len()));
            assert!(lengths.0 <= 2 && lengths.1 <= 2, "stale entries are dropped: {lengths:?}");
        });
    }

    #[test]
    fn disposing_many_siblings_one_by_one_leaves_their_parent_s_list_short() {
        scoped(|| {
            let parent = Scope::current().child();
            let children: Vec<Scope> = (0..1000).map(|_| parent.run(|| Scope::current().child())).collect();
            let kept = children[500];
            for (i, child) in children.into_iter().enumerate() {
                if i != 500 {
                    child.dispose();
                }
            }
            let left = rt(|rt| rt.scopes.get(parent.0).unwrap().children.len());
            assert!(left <= 2, "the gone children are dropped: {left}");
            assert!(kept.is_alive());
            parent.dispose();
            assert!(!kept.is_alive(), "the one left goes with its parent");
        });
    }

    #[test]
    fn untracked_reads_make_no_dependency() {
        scoped(|| {
            let a = signal(0);
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            effect(move || {
                a.get_untracked();
                untrack(|| a.get());
                r.set(r.get() + 1);
            });
            a.set(1);
            assert_eq!(flush(), 0);
        });
    }

    #[test]
    fn effects_rerun_in_the_order_they_were_made() {
        scoped(|| {
            let a = signal(0);
            let log = Rc::new(RefCell::new(Vec::new()));
            for name in ["first", "second", "third"] {
                let l = log.clone();
                effect(move || {
                    a.get();
                    l.borrow_mut().push(name);
                });
            }
            log.borrow_mut().clear();
            a.set(1);
            flush();
            assert_eq!(*log.borrow(), ["first", "second", "third"]);
        });
    }

    #[test]
    fn an_effect_that_sets_a_signal_reruns_its_readers_in_the_same_flush() {
        scoped(|| {
            let a = signal(1);
            let doubled = signal(0);
            effect(move || doubled.set(a.get() * 2));
            let seen = Rc::new(Cell::new(0));
            let s = seen.clone();
            effect(move || s.set(doubled.get()));
            a.set(5);
            flush();
            assert_eq!(seen.get(), 10);
        });
    }

    #[test]
    fn disposing_a_scope_stops_its_effects_and_frees_its_signals() {
        scoped(|| {
            let outer = signal(0);
            let runs = Rc::new(Cell::new(0));
            let before = counts();
            let s = Scope::current().child();
            let inner = s.run(|| {
                let inner = signal(0);
                let r = runs.clone();
                effect(move || {
                    outer.get();
                    r.set(r.get() + 1);
                });
                inner
            });
            s.dispose();
            outer.set(1);
            assert_eq!(flush(), 0);
            assert_eq!(runs.get(), 1);
            assert!(!inner.is_alive());
            assert_eq!(counts(), before);
        });
    }

    #[test]
    fn cleanups_run_when_their_scope_goes() {
        scoped(|| {
            let cleaned = Rc::new(Cell::new(false));
            let s = Scope::current().child();
            let c = cleaned.clone();
            s.run(|| on_cleanup(move || c.set(true)));
            assert!(!cleaned.get());
            s.dispose();
            assert!(cleaned.get());
        });
    }

    #[test]
    fn what_an_effect_made_goes_before_it_reruns() {
        scoped(|| {
            let trigger = signal(0);
            let before = counts();
            effect(move || {
                trigger.get();
                // A signal and a timer made in every run: neither may pile up.
                let _ = signal(trigger.get_untracked());
                interval(Duration::from_secs(1), || {});
            });
            let after_first = counts();
            for i in 1..10 {
                trigger.set(i);
                flush();
            }
            assert_eq!(counts(), after_first);
            assert_eq!(after_first.0, before.0 + 1);
        });
    }

    #[test]
    #[should_panic(expected = "kept marking each other dirty")]
    fn effects_that_feed_each_other_forever_are_stopped() {
        let s = root().child();
        s.run(|| {
            let a = signal(0);
            effect(move || {
                let v = a.get();
                a.set(v + 1);
            });
        });
        flush();
    }

    #[test]
    fn the_next_deadline_is_the_soonest_timer() {
        scoped(|| {
            let far = timeout(Duration::from_secs(60), || {});
            let near = Instant::now() + Duration::from_millis(100);
            timeout(Duration::from_millis(100), || {});
            let next = next_deadline().unwrap();
            assert!(next <= near + Duration::from_millis(5) && next + Duration::from_secs(30) < Instant::now() + Duration::from_secs(60));
            far.stop();
        });
    }

    #[test]
    fn a_timeout_runs_once() {
        scoped(|| {
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            timeout(Duration::from_millis(10), move || r.set(r.get() + 1));
            let later = Instant::now() + Duration::from_secs(1);
            assert_eq!(run_timers(later), 1);
            assert_eq!(run_timers(later), 0);
            assert_eq!(runs.get(), 1);
        });
    }

    #[test]
    fn an_interval_skips_the_steps_it_missed() {
        scoped(|| {
            let runs = Rc::new(Cell::new(0));
            let r = runs.clone();
            let period = Duration::from_millis(100);
            let start = Instant::now();
            interval(period, move || r.set(r.get() + 1));
            // Ten periods late: one run, and the next deadline is the next step on the clock.
            let late = start + period * 10 + Duration::from_millis(30);
            assert_eq!(run_timers(late), 1);
            assert_eq!(runs.get(), 1);
            let next = next_deadline().unwrap();
            assert!(next > late && next <= late + period);
        });
    }

    #[test]
    fn callbacks_see_the_time_their_run_is_for() {
        scoped(|| {
            let seen = Rc::new(Cell::new(None));
            let s = seen.clone();
            timeout(Duration::ZERO, move || s.set(Some(now())));
            let later = Instant::now() + Duration::from_secs(3600);
            run_timers(later);
            assert_eq!(seen.get(), Some(later));
            assert!(now() < later, "outside a run, the clock");
        });
    }

    #[test]
    fn a_timer_goes_with_its_scope() {
        scoped(|| {
            let s = Scope::current().child();
            s.run(|| interval(Duration::from_millis(10), || {}));
            assert!(next_deadline().is_some());
            s.dispose();
            assert!(next_deadline().is_none());
        });
    }

    #[test]
    fn a_timer_callback_runs_in_its_owners_scope() {
        scoped(|| {
            let s = Scope::current().child();
            let made: Rc<Cell<Option<Signal<i32>>>> = Rc::new(Cell::new(None));
            let m = made.clone();
            s.run(|| timeout(Duration::ZERO, move || m.set(Some(signal(1)))));
            run_timers(Instant::now() + Duration::from_millis(1));
            let sig = made.get().unwrap();
            assert!(sig.is_alive());
            s.dispose();
            assert!(!sig.is_alive());
        });
    }
}
