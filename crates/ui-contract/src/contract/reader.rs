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

/// A bool a component's paint reads while ui-rt paints its node (contract-rt 8): a [`Memo`] of the view that shows
/// the component, or a cell of the framework, through a projection. The run records the node's state-keyed values
/// under both of its values; the node's paint reads it, so a write that flips it repaints the node and runs nothing
/// (Compose's draw-phase read). A selected row's fill, the mark on the active layer's row.
#[derive(Clone)]
pub struct PaintFact(std::rc::Rc<dyn FactCell>);

/// The cell a [`PaintFact`] reads and its projection, type-erased.
trait FactCell {
    fn read(&self, cx: &mut dyn Reads) -> bool;
    fn peek(&self, store: &Store) -> bool;
    /// The cell's identity and the projection's tag.
    fn key(&self) -> (u64, u8);
}

struct Projected<T> {
    state: State<T>,
    tag: u8,
    project: fn(&T) -> bool,
}

impl<T: 'static> FactCell for Projected<T> {
    fn read(&self, mut cx: &mut dyn Reads) -> bool {
        self.state.with(&mut cx, self.project)
    }

    fn peek(&self, store: &Store) -> bool {
        (self.project)(store.peek(self.state))
    }

    fn key(&self) -> (u64, u8) {
        (self.state.id(), self.tag)
    }
}

impl PaintFact {
    /// The fact a memo of the showing view holds ([`Ui::memo_cell`](super::Ui::memo_cell)).
    pub fn of(memo: Memo<bool>) -> Self {
        Self::project(memo.0.state(), 0, |on| *on)
    }

    /// The fact `project` takes from `state`; `tag` tells projections of one cell apart.
    pub(crate) fn project<T: 'static>(state: State<T>, tag: u8, project: fn(&T) -> bool) -> Self {
        PaintFact(std::rc::Rc::new(Projected { state, tag, project }))
    }

    /// The fact's value, read by `cx`'s reader: a paint read repaints the node when it flips, a build read runs it.
    pub(crate) fn read(&self, cx: &mut dyn Reads) -> bool {
        self.0.read(cx)
    }

    /// The fact's value, read by no one.
    pub(crate) fn peek(&self, store: &Store) -> bool {
        self.0.peek(store)
    }
}

impl PartialEq for PaintFact {
    fn eq(&self, other: &Self) -> bool {
        self.0.key() == other.0.key()
    }
}

/// A component that holds a fact is the same while it holds the same fact: the fact's value is its paint's to read.
impl super::MemoProps for PaintFact {
    fn key(&self, key: &mut super::MemoKey) {
        let (cell, tag) = self.0.key();
        cell.key(key);
        tag.key(key);
    }
}

impl std::fmt::Debug for PaintFact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (cell, tag) = self.0.key();
        write!(f, "PaintFact({cell}.{tag})")
    }
}

/// A part's cursor a component's node reads while ui-rt paints it (contract-rt 10): a cell of the framework through a
/// projection, `None` while the part takes no hits. The paint records the part's hit shape with the cursor it reads,
/// so a write that changes it repaints the node and runs nothing (Compose's draw-phase read). A band row's edge band
/// reads the cursor memo of the line at its top this way (`EdgeBand`).
#[derive(Clone)]
pub struct LiveCursor(std::rc::Rc<dyn CursorCell>);

/// The cell a [`LiveCursor`] reads and its projection, type-erased.
trait CursorCell {
    fn read(&self, cx: &mut dyn Reads) -> Option<craft_behavior::Cursor>;
    fn peek(&self, store: &Store) -> Option<craft_behavior::Cursor>;
    fn key(&self) -> u64;
}

struct ProjectedCursor<T> {
    state: State<T>,
    project: fn(&T) -> Option<craft_behavior::Cursor>,
}

impl<T: 'static> CursorCell for ProjectedCursor<T> {
    fn read(&self, mut cx: &mut dyn Reads) -> Option<craft_behavior::Cursor> {
        self.state.with(&mut cx, self.project)
    }

    fn peek(&self, store: &Store) -> Option<craft_behavior::Cursor> {
        (self.project)(store.peek(self.state))
    }

    fn key(&self) -> u64 {
        self.state.id()
    }
}

impl LiveCursor {
    /// The cursor `project` takes from `state`.
    pub(crate) fn project<T: 'static>(state: State<T>, project: fn(&T) -> Option<craft_behavior::Cursor>) -> Self {
        LiveCursor(std::rc::Rc::new(ProjectedCursor { state, project }))
    }

    /// The cursor now, read by `cx`'s reader: a paint read repaints the node when it changes.
    pub(crate) fn read(&self, cx: &mut dyn Reads) -> Option<craft_behavior::Cursor> {
        self.0.read(cx)
    }

    /// The cursor now, read by no one.
    pub(crate) fn peek(&self, store: &Store) -> Option<craft_behavior::Cursor> {
        self.0.peek(store)
    }
}

impl PartialEq for LiveCursor {
    fn eq(&self, other: &Self) -> bool {
        self.0.key() == other.0.key()
    }
}

impl std::fmt::Debug for LiveCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LiveCursor({})", self.0.key())
    }
}
