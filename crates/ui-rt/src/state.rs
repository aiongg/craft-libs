//! Cells with read tracking: the one tracking system of the runtime. A cell is a [`State`] (its value in the store), a
//! memo ([`MemoCell`], a value computed from other cells, stored in place) or an app model value (`craft_tracked::Tracked`,
//! its value in the app, known to the store by its source id). A read inside a node's phase or a memo's evaluation
//! records that reader on the cell; a write marks the cell's readers (nodes for their phase, memos to check at the next
//! settle). Readers are exact: when a reader runs again, the reads it made in earlier runs and did not make again are
//! dropped, and a node that leaves the tree drops all of its reads. Each reader keeps the list of cells it read, so
//! dropping costs its own reads, not a scan of each cell's readers.

use std::any::Any;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::BuildHasherDefault;
use std::marker::PhantomData;
use std::rc::Rc;

use smallvec::SmallVec;

use crate::id::{NodeId, StableHasher};
use crate::track::{self, Entry, Log};

type Map<K, V> = HashMap<K, V, BuildHasherDefault<StableHasher>>;

/// The phase a read happened in, which is the phase a write reruns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    Build,
    Layout,
    Paint,
    /// The node's access node: a write rebuilds only that.
    Access,
}

impl Phase {
    const ALL: [Phase; 4] = [Phase::Build, Phase::Layout, Phase::Paint, Phase::Access];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Reader {
    Node(NodeId, Phase),
    /// A memo by slot index and generation.
    Memo(u32, u32),
    /// The reader of a node's paint slot by key ([`crate::BuildCx::read_slot`]): a write runs that reader alone and
    /// fills the slot, so the node repaints and nothing builds.
    PaintSlot(NodeId, u64),
}

/// The readers of one cell, each once, with the store clock at its last read. A cell every node reads (the scale,
/// the tokens) has thousands, so past a few they move to a map.
#[derive(Default)]
struct Readers {
    small: SmallVec<[(Reader, u64); 4]>,
    large: Map<Reader, u64>,
}

impl Readers {
    const SCAN: usize = 8;

    /// Records a read at `stamp`; true when `reader` was not a reader yet.
    fn insert(&mut self, reader: Reader, stamp: u64) -> bool {
        if !self.large.is_empty() {
            return self.large.insert(reader, stamp).is_none();
        }
        if let Some(entry) = self.small.iter_mut().find(|(r, _)| *r == reader) {
            entry.1 = stamp;
            return false;
        }
        if self.small.len() < Self::SCAN {
            self.small.push((reader, stamp));
        } else {
            self.large.extend(self.small.drain(..));
            self.large.insert(reader, stamp);
        }
        true
    }

    /// The clock at `reader`'s last read.
    fn stamp(&self, reader: Reader) -> Option<u64> {
        if self.large.is_empty() { self.small.iter().find(|(r, _)| *r == reader).map(|(_, s)| *s) } else { self.large.get(&reader).copied() }
    }

    fn remove(&mut self, reader: Reader) {
        if self.large.is_empty() {
            if let Some(at) = self.small.iter().position(|(r, _)| *r == reader) {
                self.small.swap_remove(at);
            }
        } else {
            self.large.remove(&reader);
        }
    }

    fn is_empty(&self) -> bool {
        self.small.is_empty() && self.large.is_empty()
    }

    fn len(&self) -> usize {
        self.small.len() + self.large.len()
    }

    fn list(&self) -> SmallVec<[Reader; 8]> {
        if self.large.is_empty() { self.small.iter().map(|(r, _)| *r).collect() } else { self.large.keys().copied().collect() }
    }

    fn clear(&mut self) {
        self.small.clear();
        self.large.clear();
    }
}

/// A memo's evaluation, typed: computes the value with the app it is lent and stores it in place when it differs.
trait Evaluate {
    /// True when the value changed.
    fn evaluate(&self, app: &dyn Any, cx: &mut MemoCx<'_>, value: &mut Option<Box<dyn Any>>) -> bool;
}

struct MemoFn<A, T, F> {
    f: F,
    _t: PhantomData<fn(&A) -> T>,
}

impl<A: 'static, T: PartialEq + 'static, F: Fn(&A, &mut MemoCx<'_>) -> T> Evaluate for MemoFn<A, T, F> {
    fn evaluate(&self, app: &dyn Any, cx: &mut MemoCx<'_>, value: &mut Option<Box<dyn Any>>) -> bool {
        let new = (self.f)(lent::<A>(app), cx);
        match value.as_deref_mut().and_then(|v| v.downcast_mut::<T>()) {
            Some(old) if *old == new => false,
            Some(old) => {
                *old = new;
                true
            }
            None => {
                *value = Some(Box::new(new));
                true
            }
        }
    }
}

/// The app a memo over `A` reads: the lent app, or `()` for a memo that reads no app.
fn lent<A: 'static>(app: &dyn Any) -> &A {
    if let Some(app) = app.downcast_ref::<A>() {
        return app;
    }
    match (&() as &dyn Any).downcast_ref::<A>() {
        Some(unit) => unit,
        None => panic!("a memo over {} evaluated with another app lent", std::any::type_name::<A>()),
    }
}

struct MemoInfo {
    evaluate: Rc<dyn Evaluate>,
    /// One above the highest level of the memos it read: a settle evaluates lower levels first.
    level: u32,
    /// In the settle queue.
    queued: bool,
}

struct Slot {
    generation: u32,
    version: u64,
    value: Option<Box<dyn Any>>,
    readers: Readers,
    memo: Option<MemoInfo>,
    /// The app model value this slot stands for (its `Tracked` source id); it holds no value.
    source: Option<u64>,
}

/// The arena every cell lives in. Writes queue node marks here; the runtime applies them to the tree before each pass.
pub struct Store {
    slots: Vec<Slot>,
    free: Vec<u32>,
    clock: u64,
    pub(crate) pending: Vec<(NodeId, Phase)>,
    /// The paint slot readers writes marked, to run before the next build round ([`Reader::PaintSlot`]).
    pub(crate) slot_reads: Vec<(NodeId, u64)>,
    /// The cells each reader read, each once.
    reads: Map<Reader, SmallVec<[(u32, u32); 8]>>,
    /// The slot of each app model value something reads.
    sources: Map<u64, (u32, u32)>,
    /// Memos to evaluate at the next settle, lowest level first.
    checks: BinaryHeap<(Reverse<u32>, u32, u32)>,
    /// Memo evaluations since the counter was last taken.
    pub(crate) memo_evals: u32,
    log: Rc<Log>,
    /// The buffer the log is drained through, swapped with the log's so neither allocates again once grown.
    drained: Vec<track::Entry>,
    /// Cells watched for their last reader leaving ([`Store::on_unread`]).
    unread: Vec<Unread>,
    /// A node left the tree since the watches were last checked.
    gone: bool,
    /// Cells of [`Store::pass_cell`] by key and memos of [`Store::pass_memo`], freed at the end of the build pass.
    pass: Vec<(u64, (u32, u32))>,
}

impl Default for Store {
    fn default() -> Store {
        Store {
            slots: Vec::new(),
            free: Vec::new(),
            clock: 0,
            pending: Vec::new(),
            slot_reads: Vec::new(),
            reads: Map::default(),
            sources: Map::default(),
            checks: BinaryHeap::new(),
            memo_evals: 0,
            log: track::new_log(),
            drained: Vec::new(),
            unread: Vec::new(),
            gone: false,
            pass: Vec::new(),
        }
    }
}

/// One watch of [`Store::on_unread`].
struct Unread {
    index: u32,
    generation: u32,
    run: Box<dyn FnOnce()>,
}

/// A handle to one cell. Copy; the value stays in the [`Store`].
pub struct State<T> {
    index: u32,
    generation: u32,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for State<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for State<T> {}

impl<T> PartialEq for State<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && self.generation == other.generation
    }
}

impl<T> std::fmt::Debug for State<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "State({}v{})", self.index, self.generation)
    }
}

/// A value computed from other cells and the lent app, with an equality cut-off. A write to a cell it read queues it;
/// the next settle (before each build round) evaluates it, and only a value that differs from the stored one marks its
/// readers. A read returns the value of the last settle.
pub struct MemoCell<T>(State<T>);

impl<T> Clone for MemoCell<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for MemoCell<T> {}

impl<T> std::fmt::Debug for MemoCell<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MemoCell({}v{})", self.0.index, self.0.generation)
    }
}

/// Store access for a read, with the reader to record, if any.
pub struct Access<'a> {
    pub(crate) store: &'a mut Store,
    pub(crate) reader: Option<Reader>,
}

/// A context that can read cells. Build, layout, paint and access contexts record their node and phase.
pub trait Reads {
    fn access(&mut self) -> Access<'_>;
}

/// A context that can write cells. Paint cannot: a paint pass never changes state.
pub trait Writes {
    fn store_mut(&mut self) -> &mut Store;
}

/// A borrowed reader reads as the reader it borrows: code that holds a context as `&mut dyn Reads` reads cells through it.
impl<R: Reads + ?Sized> Reads for &mut R {
    fn access(&mut self) -> Access<'_> {
        (**self).access()
    }
}

/// Reads through the store directly record nothing: the app between frames, event handlers that only look.
impl Reads for Store {
    fn access(&mut self) -> Access<'_> {
        Access { store: self, reader: None }
    }
}

impl Writes for Store {
    fn store_mut(&mut self) -> &mut Store {
        self
    }
}

/// The context a memo evaluates in: its cell reads (and its `Tracked` reads) become its inputs.
pub struct MemoCx<'a> {
    store: &'a mut Store,
    me: Reader,
}

impl Reads for MemoCx<'_> {
    fn access(&mut self) -> Access<'_> {
        Access { store: self.store, reader: Some(self.me) }
    }
}

impl Store {
    /// A new cell with no owner; it lives until [`Store::remove`].
    pub fn create<T: 'static>(&mut self, value: T) -> State<T> {
        let (index, generation) = self.alloc(Some(Box::new(value)), None, None);
        State { index, generation, _t: PhantomData }
    }

    /// A memo, evaluated now with `app`. `f` reads cells through the context it is given and the app it is lent; a
    /// settle lends it the frame's app (any app, for a memo over `()`).
    pub fn memo<A: 'static, T: PartialEq + 'static>(&mut self, app: &A, f: impl Fn(&A, &mut MemoCx<'_>) -> T + 'static) -> MemoCell<T> {
        let evaluate: Rc<dyn Evaluate> = Rc::new(MemoFn { f, _t: PhantomData });
        let info = MemoInfo { evaluate, level: 0, queued: false };
        let (index, generation) = self.alloc(None, Some(info), None);
        self.evaluate(index, generation, app);
        MemoCell(State { index, generation, _t: PhantomData })
    }

    pub fn remove<T>(&mut self, state: State<T>) {
        self.free_slot(state.index, state.generation);
    }

    /// The cell `key` names until the end of the build pass: made with `init` on first use, the same cell for the same
    /// key until the pass ends, then freed. What a measuring run holds ahead of the node that will own it, and what it
    /// hands that node's run in the same pass. Nothing may keep it past the pass.
    pub fn pass_cell<T: 'static>(&mut self, key: impl std::hash::Hash, init: impl FnOnce() -> T) -> State<T> {
        let key = crate::id::hash_key(&(std::any::TypeId::of::<T>(), key));
        if let Some(state) = self.find_pass(key) {
            return state;
        }
        let state = self.create(init());
        self.pass.push((key, state.slot_ref()));
        state
    }

    /// The cell [`Store::pass_cell`] made for `key` in this build pass, if it did; never makes one.
    pub fn find_pass_cell<T: 'static>(&self, key: impl std::hash::Hash) -> Option<State<T>> {
        self.find_pass(crate::id::hash_key(&(std::any::TypeId::of::<T>(), key)))
    }

    fn find_pass<T: 'static>(&self, key: u64) -> Option<State<T>> {
        self.pass.iter().find(|(held, _)| *held == key).map(|(_, at)| State::from_slot(*at))
    }

    /// Frees the cells [`Store::pass_cell`] and the memos [`Store::pass_memo`] made: the build pass ended.
    pub(crate) fn end_pass(&mut self) {
        for (_, (index, generation)) in std::mem::take(&mut self.pass) {
            self.free_slot(index, generation);
        }
    }

    /// A memo with no owner, evaluated now with `app` and freed at the end of the build pass, its reads with it: what a
    /// measuring run reads ahead of the node that will own the memo. Nothing may keep it past the pass.
    pub fn pass_memo<A: 'static, T: PartialEq + 'static>(&mut self, app: &A, f: impl Fn(&A, &mut MemoCx<'_>) -> T + 'static) -> MemoCell<T> {
        let memo = self.memo(app, f);
        let at = memo.0.slot_ref();
        self.pass.push((crate::id::hash_key(&("craft-pass-memo", at)), at));
        memo
    }

    /// Gives the memo `cell` the closure `f` and evaluates it now with `app`; true when the value changed. It marks no
    /// reader: the caller is the memo's one reader and reads it now (a view's `Ui::memo`, whose closure captures the
    /// view's props; a list's order, whose closure it takes at each of its runs). Later writes the new closure reads
    /// reach it through settles as before.
    pub fn rememo<A: 'static, T: PartialEq + 'static>(&mut self, cell: MemoCell<T>, app: &A, f: impl Fn(&A, &mut MemoCx<'_>) -> T + 'static) -> bool {
        let State { index, generation, .. } = cell.0;
        let Some(info) = self.slot_mut_opt(index, generation).and_then(|s| s.memo.as_mut()) else { return false };
        info.evaluate = Rc::new(MemoFn { f, _t: PhantomData });
        self.evaluate(index, generation, app)
    }

    /// [`Store::rememo`] for a memo that other nodes read: when the new closure's value differs, its readers are marked
    /// as a settle marks them (a collection's memo of a band row's fact, which the row reads). True when it changed.
    pub(crate) fn rememo_marking<A: 'static, T: PartialEq + 'static>(
        &mut self,
        cell: MemoCell<T>,
        app: &A,
        f: impl Fn(&A, &mut MemoCx<'_>) -> T + 'static,
    ) -> bool {
        let State { index, generation, .. } = cell.0;
        let changed = self.rememo(cell, app, f);
        if changed {
            self.touch(index, generation);
        }
        changed
    }

    /// Frees the cell at `at` at the end of the build pass, as [`Store::pass_cell`]'s cells are.
    pub(crate) fn free_at_pass_end(&mut self, at: (u32, u32)) {
        self.pass.push((crate::id::hash_key(&("craft-pass-keyed", at)), at));
    }

    /// The cell's value without recording a read.
    pub fn peek<T: 'static>(&self, state: State<T>) -> &T {
        self.value(state.index, state.generation)
    }

    /// Whether the cell is still there: its owner has not freed it. Code that keeps handles to cells another owner frees
    /// (a collection's map of its band rows' keyed cells) writes only the ones that are.
    pub fn holds<T>(&self, state: State<T>) -> bool {
        self.slot(state.index, state.generation).is_some()
    }

    /// Whether anything reads the cell now. The run loop uses it for the frame clock: only frames that something
    /// animates from need a time.
    pub fn has_readers<T>(&self, state: State<T>) -> bool {
        self.slot(state.index, state.generation).is_some_and(|s| !s.readers.is_empty())
    }

    /// How many (reader, cell) registrations the store holds: what trials compare to see that readers come and go
    /// exactly.
    pub fn registrations(&self) -> usize {
        self.slots.iter().map(|s| s.readers.len()).sum()
    }

    /// Runs `run` once, in the frame after the last node that read `state` has left the tree. The watch ends with the
    /// cell (freed or written: a write marks its readers, which read again), and a second watch of a cell replaces the
    /// first. Call it after the reading node read the cell: a cell nothing reads fires at the next node removal.
    pub fn on_unread<T>(&mut self, state: State<T>, run: impl FnOnce() + 'static) {
        self.forget_unread(state);
        self.unread.push(Unread { index: state.index, generation: state.generation, run: Box::new(run) });
    }

    /// Ends the watch of `state` without running it.
    pub fn forget_unread<T>(&mut self, state: State<T>) {
        self.unread.retain(|w| !(w.index == state.index && w.generation == state.generation));
    }

    /// Notes that a node left the tree, so the next [`Store::take_unread`] checks the watches.
    pub(crate) fn note_gone(&mut self) {
        self.gone |= !self.unread.is_empty();
    }

    /// The watches whose cell has no reader in the tree (`live`) now, removed from the store. Empty unless a node
    /// left since the last call.
    pub(crate) fn take_unread(&mut self, live: impl Fn(NodeId) -> bool) -> Vec<Box<dyn FnOnce()>> {
        if !std::mem::take(&mut self.gone) {
            return Vec::new();
        }
        let mut ready = Vec::new();
        let mut kept = Vec::new();
        for watch in std::mem::take(&mut self.unread) {
            let Some(slot) = self.slots.get(watch.index as usize).filter(|s| s.generation == watch.generation) else {
                continue;
            };
            let read = slot.readers.list().iter().any(|r| match r {
                Reader::Node(node, _) | Reader::PaintSlot(node, _) => live(*node),
                Reader::Memo(..) => true,
            });
            if read {
                kept.push(watch);
            } else {
                ready.push(watch.run);
            }
        }
        self.unread = kept;
        ready
    }

    /// Node marks, memos to settle or app model writes wait.
    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty() || !self.slot_reads.is_empty() || !self.checks.is_empty() || !self.log.is_empty()
    }

    /// A reader starts a run: the clock its reads of this run are stamped at or after, for [`Store::end_run`].
    pub(crate) fn begin_run(&mut self) -> u64 {
        self.tick()
    }

    /// `reader` ran from `since` ([`Store::begin_run`]): each cell it read before and not in this run drops it.
    pub(crate) fn end_run(&mut self, reader: Reader, since: u64) {
        self.drain();
        let Some(mut cells) = self.reads.remove(&reader) else { return };
        let mut unread = SmallVec::<[(u32, u32); 4]>::new();
        cells.retain(|&mut (index, generation)| {
            let Some(slot) = self.slots.get_mut(index as usize).filter(|s| s.generation == generation) else { return false };
            if slot.readers.stamp(reader).is_some_and(|at| at >= since) {
                return true;
            }
            slot.readers.remove(reader);
            if slot.source.is_some() && slot.readers.is_empty() {
                unread.push((index, generation));
            }
            false
        });
        if !cells.is_empty() {
            self.reads.insert(reader, cells);
        }
        for (index, generation) in unread {
            self.free_slot(index, generation);
        }
    }

    /// `reader` is gone: every cell it read drops it.
    fn forget_reader(&mut self, reader: Reader) {
        let Some(cells) = self.reads.remove(&reader) else { return };
        for (index, generation) in cells {
            let Some(slot) = self.slot_mut_opt(index, generation) else { continue };
            slot.readers.remove(reader);
            if slot.source.is_some() && slot.readers.is_empty() {
                self.free_slot(index, generation);
            }
        }
    }

    /// `node` left the tree: its reads in every phase and those of its paint slot readers (`slots`, by key) go.
    pub(crate) fn forget_node(&mut self, node: NodeId, slots: impl IntoIterator<Item = u64>) {
        for phase in Phase::ALL {
            self.forget_reader(Reader::Node(node, phase));
        }
        for key in slots {
            self.forget_reader(Reader::PaintSlot(node, key));
        }
    }

    /// The reader of `node`'s paint slot `key` is gone: the cells it read drop it.
    pub(crate) fn forget_slot(&mut self, node: NodeId, key: u64) {
        self.forget_reader(Reader::PaintSlot(node, key));
    }

    /// The log this store's app model reads go to, for the observer the runtime sets.
    pub(crate) fn log(&self) -> &Rc<Log> {
        &self.log
    }

    /// Applies the app model reads and writes logged since the last drain, in their order: a read registers its reader,
    /// a write marks the value's readers as a cell write does.
    pub(crate) fn drain(&mut self) {
        if self.log.is_empty() {
            return;
        }
        let mut entries = std::mem::take(&mut self.drained);
        self.log.swap(&mut entries);
        for entry in entries.drain(..) {
            match entry {
                Entry::Read(reader, source) => {
                    let (index, generation) = match self.sources.get(&source) {
                        Some(&at) => at,
                        None => {
                            let at = self.alloc(None, None, Some(source));
                            self.sources.insert(source, at);
                            at
                        }
                    };
                    self.read(index, generation, Some(reader));
                }
                Entry::Write(source) => {
                    if let Some(&(index, generation)) = self.sources.get(&source) {
                        self.touch(index, generation);
                    }
                }
            }
        }
        self.drained = entries;
    }

    /// Evaluates the queued memos with `app`, lower levels first. A memo whose value is unchanged marks nothing; one
    /// that changed marks its readers.
    pub(crate) fn settle(&mut self, app: &dyn Any) {
        self.drain();
        while let Some((_, index, generation)) = self.checks.pop() {
            let Some(info) = self.slot_mut_opt(index, generation).and_then(|s| s.memo.as_mut()) else { continue };
            info.queued = false;
            if self.evaluate(index, generation, app) {
                self.touch(index, generation);
            }
        }
    }

    /// Evaluates the memo in slot `index`: its reads of this evaluation replace its earlier ones. True when its value
    /// changed.
    fn evaluate(&mut self, index: u32, generation: u32, app: &dyn Any) -> bool {
        let me = Reader::Memo(index, generation);
        let Some(slot) = self.slot_mut_opt(index, generation) else { return false };
        let Some(evaluate) = slot.memo.as_ref().map(|m| Rc::clone(&m.evaluate)) else { return false };
        let mut value = slot.value.take();
        let since = self.begin_run();
        let previous = track::observe(Some(me), &Rc::clone(&self.log));
        let changed = evaluate.evaluate(app, &mut MemoCx { store: self, me }, &mut value);
        track::restore(previous);
        self.memo_evals += 1;
        self.end_run(me, since);
        let level = self
            .reads
            .get(&me)
            .map_or(0, |cells| cells.iter().filter_map(|&(i, g)| self.slot(i, g)?.memo.as_ref().map(|m| m.level + 1)).max().unwrap_or(0));
        if let Some(slot) = self.slot_mut_opt(index, generation) {
            slot.value = value;
            if let Some(info) = slot.memo.as_mut() {
                info.level = level;
            }
        }
        changed
    }

    fn alloc(&mut self, value: Option<Box<dyn Any>>, memo: Option<MemoInfo>, source: Option<u64>) -> (u32, u32) {
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.value = value;
            slot.memo = memo;
            slot.source = source;
            slot.version = 0;
            (index, slot.generation)
        } else {
            let index = u32::try_from(self.slots.len()).unwrap_or(u32::MAX);
            self.slots.push(Slot { generation: 0, version: 0, value, readers: Readers::default(), memo, source });
            (index, 0)
        }
    }

    pub(crate) fn free_slot(&mut self, index: u32, generation: u32) {
        let Some(slot) = self.slots.get_mut(index as usize).filter(|s| s.generation == generation) else {
            return;
        };
        slot.generation = slot.generation.wrapping_add(1);
        slot.value = None;
        let memo = slot.memo.take().is_some();
        if let Some(source) = slot.source.take() {
            self.sources.remove(&source);
        }
        // The readers' own lists drop this cell when they run again or go: its generation no longer matches.
        slot.readers.clear();
        self.free.push(index);
        if memo {
            self.forget_reader(Reader::Memo(index, generation));
        }
    }

    fn slot(&self, index: u32, generation: u32) -> Option<&Slot> {
        self.slots.get(index as usize).filter(|s| s.generation == generation)
    }

    fn slot_mut_opt(&mut self, index: u32, generation: u32) -> Option<&mut Slot> {
        self.slots.get_mut(index as usize).filter(|s| s.generation == generation)
    }

    fn slot_mut(&mut self, index: u32, generation: u32) -> &mut Slot {
        match self.slot_mut_opt(index, generation) {
            Some(s) => s,
            None => panic!("state cell {index} used after its owner dropped it"),
        }
    }

    fn value<T: 'static>(&self, index: u32, generation: u32) -> &T {
        match self.slot(index, generation).and_then(|s| s.value.as_deref()).and_then(|v| v.downcast_ref::<T>()) {
            Some(v) => v,
            None => panic!("state cell {index} read after its owner dropped it"),
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Records `reader` on the cell, stamped with the clock now.
    fn read(&mut self, index: u32, generation: u32, reader: Option<Reader>) {
        let Some(reader) = reader else { return };
        let stamp = self.clock;
        if self.slot_mut(index, generation).readers.insert(reader, stamp) {
            self.reads.entry(reader).or_default().push((index, generation));
        }
    }

    /// Moves the version and marks every reader: nodes for their phase, memos for the next settle. The readers stay
    /// readers until they run again.
    fn touch(&mut self, index: u32, generation: u32) {
        let version = self.tick();
        let slot = self.slot_mut(index, generation);
        slot.version = version;
        let readers = slot.readers.list();
        for reader in readers {
            match reader {
                Reader::Node(node, phase) => self.pending.push((node, phase)),
                Reader::PaintSlot(node, key) => {
                    if !self.slot_reads.contains(&(node, key)) {
                        self.slot_reads.push((node, key));
                    }
                }
                Reader::Memo(i, g) => {
                    if let Some(info) = self.slot_mut_opt(i, g).and_then(|s| s.memo.as_mut())
                        && !info.queued
                    {
                        info.queued = true;
                        let level = info.level;
                        self.checks.push((Reverse(level), i, g));
                    }
                }
            }
        }
    }
}

impl<T: 'static> State<T> {
    /// The value, recording the read for the context's node and phase.
    pub fn get(self, cx: &mut impl Reads) -> T
    where
        T: Clone,
    {
        self.with(cx, T::clone)
    }

    pub fn with<R>(self, cx: &mut impl Reads, f: impl FnOnce(&T) -> R) -> R {
        let Access { store, reader } = cx.access();
        store.read(self.index, self.generation, reader);
        f(store.value(self.index, self.generation))
    }

    pub fn set(self, cx: &mut impl Writes, value: T) {
        self.update(cx, |v| *v = value);
    }

    /// Writes only when the value differs, so readers of an unchanged cell stay clean.
    pub fn set_if_changed(self, cx: &mut impl Writes, value: T)
    where
        T: PartialEq,
    {
        let store = cx.store_mut();
        if *store.value::<T>(self.index, self.generation) != value {
            self.set(store, value);
        }
    }

    pub fn update(self, cx: &mut impl Writes, f: impl FnOnce(&mut T)) {
        let store = cx.store_mut();
        let slot = store.slot_mut(self.index, self.generation);
        match slot.value.as_deref_mut().and_then(|v| v.downcast_mut::<T>()) {
            Some(v) => f(v),
            None => panic!("state cell {} written after its owner dropped it", self.index),
        }
        store.touch(self.index, self.generation);
    }

    /// The version, which moves on every write.
    pub fn version(self, store: &Store) -> u64 {
        store.slot(self.index, self.generation).map_or(0, |s| s.version)
    }

    /// The cell's identity, unique among the store's live cells: code that holds cells of several types type-erased
    /// compares them by it.
    pub fn id(self) -> u64 {
        u64::from(self.generation) << 32 | u64::from(self.index)
    }

    pub(crate) fn slot_ref(self) -> (u32, u32) {
        (self.index, self.generation)
    }

    pub(crate) fn from_slot((index, generation): (u32, u32)) -> State<T> {
        State { index, generation, _t: PhantomData }
    }
}

impl<T: 'static> MemoCell<T> {
    pub(crate) fn from_slot(at: (u32, u32)) -> MemoCell<T> {
        MemoCell(State::from_slot(at))
    }

    /// The memo as a [`State`] handle to read through: a code path that takes cells of both kinds reads a memo like any
    /// other. Writing it is a mistake: the next evaluation replaces the value.
    pub fn state(self) -> State<T> {
        self.0
    }

    pub fn get(self, cx: &mut impl Reads) -> T
    where
        T: Clone,
    {
        self.0.get(cx)
    }

    pub fn with<R>(self, cx: &mut impl Reads, f: impl FnOnce(&T) -> R) -> R {
        self.0.with(cx, f)
    }

    pub fn remove(self, store: &mut Store) {
        store.remove(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_app() -> &'static dyn Any {
        &()
    }

    #[test]
    fn readers_hold_each_reader_once_and_drop_exactly() {
        let mut readers = Readers::default();
        let reader = |i: u64| Reader::Node(NodeId(i), Phase::Paint);
        for round in 0..3 {
            for i in 0..100 {
                readers.insert(reader(i), round);
            }
            assert_eq!(readers.len(), 100, "round {round}");
        }
        assert_eq!(readers.stamp(reader(7)), Some(2));
        readers.remove(reader(7));
        assert_eq!(readers.len(), 99);
        assert_eq!(readers.stamp(reader(7)), None);
    }

    #[test]
    fn a_watch_fires_once_when_the_last_reading_node_is_gone() {
        use std::cell::Cell;
        use std::rc::Rc;
        let mut store = Store::default();
        let cell = store.create(0u32);
        for n in [1, 2] {
            store.read(cell.index, cell.generation, Some(Reader::Node(NodeId(n), Phase::Build)));
        }
        let fired = Rc::new(Cell::new(0));
        let count = fired.clone();
        store.on_unread(cell, move || count.set(count.get() + 1));
        store.note_gone();
        assert!(store.take_unread(|n| n == NodeId(2)).is_empty(), "one reader is still in the tree");
        store.note_gone();
        for run in store.take_unread(|_| false) {
            run();
        }
        assert_eq!(fired.get(), 1);
        store.note_gone();
        assert!(store.take_unread(|_| false).is_empty(), "a watch runs once");
    }

    #[test]
    fn a_write_queues_the_paint_slot_reader_that_read_it_and_marks_no_node() {
        let mut store = Store::default();
        let picture = store.create(0u32);
        let slot = Reader::PaintSlot(NodeId(7), 3);
        store.read(picture.index, picture.generation, Some(slot));
        picture.set(&mut store, 1);
        picture.set(&mut store, 2);
        assert_eq!(store.slot_reads, [(NodeId(7), 3)], "the reader is queued once");
        assert!(store.pending.is_empty(), "no node is marked");
        store.slot_reads.clear();
        store.forget_node(NodeId(7), [3]);
        picture.set(&mut store, 3);
        assert!(store.slot_reads.is_empty(), "a gone node's slot readers read nothing");
    }

    #[test]
    fn a_memo_evaluates_on_a_write_and_marks_its_readers_only_when_its_value_changes() {
        let mut store = Store::default();
        let input = store.create(3u32);
        let parity = store.memo(&(), move |_: &(), cx| input.get(cx) % 2);
        let node = Reader::Node(NodeId(9), Phase::Build);
        store.read(parity.0.index, parity.0.generation, Some(node));
        store.memo_evals = 0;
        input.set(&mut store, 5);
        store.settle(no_app());
        assert_eq!((store.memo_evals, store.pending.len()), (1, 0), "an equal value marks no reader");
        input.set(&mut store, 6);
        store.settle(no_app());
        assert_eq!((store.memo_evals, store.pending.as_slice()), (2, [(NodeId(9), Phase::Build)].as_slice()));
    }

    #[test]
    fn a_reader_that_runs_again_drops_the_reads_it_did_not_make_again() {
        let mut store = Store::default();
        let (a, b) = (store.create(1u32), store.create(2u32));
        let node = Reader::Node(NodeId(4), Phase::Paint);
        let since = store.begin_run();
        store.read(a.index, a.generation, Some(node));
        store.read(b.index, b.generation, Some(node));
        store.end_run(node, since);
        assert_eq!(store.registrations(), 2);
        let since = store.begin_run();
        store.read(a.index, a.generation, Some(node));
        store.end_run(node, since);
        assert!(!store.has_readers(b), "b was not read again");
        b.set(&mut store, 3);
        assert!(store.pending.is_empty(), "its write marks nothing");
        store.forget_node(NodeId(4), []);
        assert_eq!(store.registrations(), 0);
    }
}
