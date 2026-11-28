//! `Memo` and `Reader`: a memo of a view's node as a handle, and what reads it (api-redesign 3.2: memos read memos).

use craft_ui_rt::{MemoCell, Reads, State, Store};

/// A memo of the node that made it ([`Ui::memo_cell`](super::Ui::memo_cell)), as a handle: Copy, compared by identity,
/// freed with the node. Another memo, a collection's `selected` and `lead` closures and an event-time pick read it
/// through a [`Reader`]; a run reads it with [`Ui::read`](super::Ui::read). A memo that reads it runs again when its
/// value changes, and only then: the standard two levels are one memo of a set the app builds (a selection) and per
/// row memos that read it, so a write builds the set once and a write that leaves it equal evaluates no row memo.
pub struct Memo<T>(pub(crate) MemoCell<T>);

impl<T> Clone for Memo<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Memo<T> {}

impl<T: 'static> PartialEq for Memo<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.state() == other.0.state()
    }
}

impl<T> std::fmt::Debug for Memo<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Memo({:?})", self.0)
    }
}

/// Reads [`Memo`]s. Inside a memo it records the read, so a change of what it read evaluates that memo again; at event
/// time it peeks the value the last settle left (the runtime settles the memos after each event's calls).
pub struct Reader<'r>(Read<'r>);

enum Read<'r> {
    Track(&'r mut dyn Reads),
    Peek(&'r Store),
}

impl<'r> Reader<'r> {
    /// A reader for a memo's evaluation: its reads become the memo's inputs.
    pub(crate) fn tracking(cx: &'r mut dyn Reads) -> Self {
        Reader(Read::Track(cx))
    }

    /// A reader at event time: it records nothing.
    pub(crate) fn peeking(store: &'r Store) -> Self {
        Reader(Read::Peek(store))
    }

    /// The memo's value.
    pub fn get<T: Clone + 'static>(&mut self, memo: Memo<T>) -> T {
        self.with(memo, T::clone)
    }

    /// `f` of the memo's value, without a clone.
    pub fn with<T: 'static, R>(&mut self, memo: Memo<T>, f: impl FnOnce(&T) -> R) -> R {
        self.with_state(memo.0.state(), f)
    }

    /// `f` of a runtime cell's value, read as a memo is: a collection's band row reads its collection's lead and focus
    /// cells beside its selection.
    pub(crate) fn with_state<T: 'static, R>(&mut self, state: State<T>, f: impl FnOnce(&T) -> R) -> R {
        match &mut self.0 {
            Read::Track(cx) => state.with(cx, f),
            Read::Peek(store) => f(store.peek(state)),
        }
    }
}
