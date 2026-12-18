//! Messages from other threads: a worker (a network client, a D-Bus listener) holds a `Sender`
//! and sends values; the UI thread's handler gets them, in order, at the loop's next update, in
//! the scope that made the channel. Sending wakes the loop through an eventfd it polls with the
//! Wayland connection, once per batch: nothing polls on a timer, and a quiet channel costs
//! nothing. A channel whose scope is gone refuses what is sent.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::reactive::{self, Scope};

/// What wakes the loop: an eventfd, written once until the loop has looked.
struct Wake {
    fd: OwnedFd,
    pending: AtomicBool,
}

impl Wake {
    fn new() -> Wake {
        let fd = rustix::event::eventfd(0, rustix::event::EventfdFlags::NONBLOCK | rustix::event::EventfdFlags::CLOEXEC).expect("an eventfd");
        Wake { fd, pending: AtomicBool::new(false) }
    }

    fn wake(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = rustix::io::write(&self.fd, &1u64.to_ne_bytes());
        }
    }

    /// The loop is looking: later sends wake it again.
    fn reset(&self) {
        self.pending.store(false, Ordering::Release);
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buf);
    }
}

struct Inner<T> {
    queue: Mutex<VecDeque<T>>,
    closed: AtomicBool,
    wake: Arc<Wake>,
}

/// Sends values to a UI thread's handler, from any thread (see `Cx::channel`).
pub struct Sender<T> {
    inner: Arc<Inner<T>>,
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Sender { inner: self.inner.clone() }
    }
}

impl<T: Send> Sender<T> {
    /// Queues `value` for the handler and wakes the loop; false if the channel's scope is gone
    /// (the value is dropped).
    pub fn send(&self, value: T) -> bool {
        if self.inner.closed.load(Ordering::Acquire) {
            return false;
        }
        self.inner.queue.lock().unwrap().push_back(value);
        self.inner.wake.wake();
        true
    }
}

/// A channel's receiving end, on the UI thread.
trait Mailbox {
    /// Runs the handler for what has arrived; false once its scope is gone.
    fn deliver(&mut self) -> bool;
    fn id(&self) -> u64;
}

struct Receiver<T> {
    id: u64,
    inner: Arc<Inner<T>>,
    handler: Box<dyn FnMut(T)>,
    scope: Scope,
}

impl<T> Mailbox for Receiver<T> {
    fn deliver(&mut self) -> bool {
        if !self.scope.is_alive() {
            self.inner.closed.store(true, Ordering::Release);
            return false;
        }
        let arrived = std::mem::take(&mut *self.inner.queue.lock().unwrap());
        for value in arrived {
            if !self.scope.is_alive() {
                break;
            }
            let handler = &mut self.handler;
            self.scope.run(|| handler(value));
        }
        true
    }

    fn id(&self) -> u64 {
        self.id
    }
}

thread_local! {
    static NEXT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static WAKE: Arc<Wake> = Arc::new(Wake::new());
    static MAILBOXES: RefCell<Vec<Box<dyn Mailbox>>> = const { RefCell::new(Vec::new()) };
}

/// A channel to `handler`, owned by the current scope.
pub(crate) fn channel<T: Send + 'static>(handler: impl FnMut(T) + 'static) -> Sender<T> {
    let inner = Arc::new(Inner { queue: Mutex::new(VecDeque::new()), closed: AtomicBool::new(false), wake: WAKE.with(Arc::clone) });
    let scope = Scope::current();
    let id = NEXT_ID.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let closing = inner.clone();
    // Its scope gone, its handler goes at once, and what it holds with it (while handlers run,
    // the delivery drops it instead).
    reactive::on_cleanup(move || {
        closing.closed.store(true, Ordering::Release);
        MAILBOXES.with(|m| {
            if let Ok(mut m) = m.try_borrow_mut() {
                m.retain(|b| b.id() != id);
            }
        });
    });
    MAILBOXES.with(|m| m.borrow_mut().push(Box::new(Receiver { id, inner: inner.clone(), handler: Box::new(handler), scope })));
    Sender { inner }
}

/// Runs the handlers of what has arrived on this thread's channels; returns whether anything
/// was there to look at.
pub(crate) fn deliver() -> bool {
    let woken = WAKE.with(|w| w.pending.load(Ordering::Acquire));
    if !woken {
        return false;
    }
    WAKE.with(|w| w.reset());
    // Taken out while handlers run: one may make a channel.
    let mut boxes = MAILBOXES.with(|m| std::mem::take(&mut *m.borrow_mut()));
    boxes.retain_mut(|b| b.deliver());
    MAILBOXES.with(|m| {
        let mut m = m.borrow_mut();
        boxes.append(&mut m);
        *m = boxes;
    });
    true
}

/// The loop's poll found the eventfd readable: it is read, so that a write that came after the
/// loop last looked (its flag already cleared) doesn't keep the poll waking.
pub(crate) fn clear_wake() {
    WAKE.with(|w| {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&w.fd, &mut buf);
    });
}

/// Whether something was sent since the loop last looked.
pub(crate) fn woken() -> bool {
    WAKE.with(|w| w.pending.load(Ordering::Acquire))
}

/// The fd the loop polls to be woken.
pub(crate) fn with_wake_fd<R>(f: impl FnOnce(BorrowedFd<'_>) -> R) -> R {
    WAKE.with(|w| f(w.fd.as_fd()))
}
