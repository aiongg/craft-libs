//! App-model reads and writes (`craft_tracked::Tracked`) for the store's tracking. The runtime sets the observer that
//! runs (a node's build, layout, paint or access, or a memo); a `Tracked` read through `Deref` while one runs goes to
//! that runtime's log, and a write goes to the log of every runtime on the thread, since each may have readers of it.
//! Reads and writes share one ordered log per runtime, so draining it in order marks exactly the readers that read a
//! value before it was written. The store drains its log at the end of each observer and before each settle.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::state::Reader;

pub(crate) enum Entry {
    Read(Reader, u64),
    Write(u64),
}

/// One runtime's ordered log of app-model reads and writes.
#[derive(Default)]
pub(crate) struct Log(RefCell<Vec<Entry>>);

impl Log {
    /// Swaps the log's entries with `buffer`'s (an empty buffer whose capacity the log keeps).
    pub(crate) fn swap(&self, buffer: &mut Vec<Entry>) {
        std::mem::swap(&mut *self.0.borrow_mut(), buffer);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    fn push(&self, entry: Entry) {
        let mut log = self.0.borrow_mut();
        let same = match (log.last(), &entry) {
            (Some(Entry::Read(r, s)), Entry::Read(reader, source)) => r == reader && s == source,
            (Some(Entry::Write(s)), Entry::Write(source)) => s == source,
            _ => false,
        };
        if !same {
            log.push(entry);
        }
    }
}

thread_local! {
    /// The observer running on this thread and the log of the runtime that runs it.
    static OBSERVER: RefCell<Option<(Reader, Rc<Log>)>> = const { RefCell::new(None) };
    /// The log of every runtime on this thread.
    static LOGS: RefCell<Vec<Weak<Log>>> = const { RefCell::new(Vec::new()) };
}

/// A new runtime's log, which every write on this thread reaches from now on.
pub(crate) fn new_log() -> Rc<Log> {
    craft_tracked::__watch(craft_tracked::Watch { read, wrote });
    let log = Rc::new(Log::default());
    LOGS.with(|logs| {
        let mut logs = logs.borrow_mut();
        logs.retain(|l| l.strong_count() > 0);
        logs.push(Rc::downgrade(&log));
    });
    log
}

/// The observer that ran before [`observe`], to give back to [`restore`].
pub(crate) struct Previous(Option<(Reader, Rc<Log>)>);

/// `reader` runs from now on, reading into `log`, until [`restore`].
pub(crate) fn observe(reader: Option<Reader>, log: &Rc<Log>) -> Previous {
    Previous(OBSERVER.with(|o| o.replace(reader.map(|r| (r, Rc::clone(log))))))
}

pub(crate) fn restore(previous: Previous) {
    OBSERVER.with(|o| *o.borrow_mut() = previous.0);
}

/// Runs `f` with no observer: what it reads of tracked values is no one's read. For a value a reader takes ahead of
/// the run that owns its read (a measuring run ahead of the node whose memo reads it).
pub fn untracked<R>(f: impl FnOnce() -> R) -> R {
    let previous = OBSERVER.with(|o| o.replace(None));
    let out = f();
    OBSERVER.with(|o| *o.borrow_mut() = previous);
    out
}

fn read(source: u64) {
    OBSERVER.with(|o| {
        if let Ok(o) = o.try_borrow()
            && let Some((reader, log)) = o.as_ref()
        {
            log.push(Entry::Read(*reader, source));
        }
    });
}

fn wrote(source: u64) {
    LOGS.with(|logs| {
        for log in logs.borrow().iter().filter_map(Weak::upgrade) {
            log.push(Entry::Write(source));
        }
    });
}
