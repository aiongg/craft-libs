//! Trials for the cells and memos a node keeps by key ([`BuildCx::keyed_state`], [`BuildCx::keyed_memo`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_ui_rt::record::RecordingRenderer;
use craft_ui_rt::{BuildCx, Driver, Element, MemoCell, Runtime, Show, State, Vec2};

use super::common::{MAIN, TestPlatform, tokens};

type Held = Rc<RefCell<Vec<(u32, State<u32>, MemoCell<u32>)>>>;

/// Keeps a cell and a memo per key while `keep` is off, and shows a child per key that reads its memo in its build.
struct Owner {
    keys: State<Vec<u32>>,
    keep: State<bool>,
    dep: State<u32>,
    held: Held,
    reads: Rc<Cell<u32>>,
}

impl Element for Owner {
    type Output = ();
    type Local = ();

    fn props_key(&self) -> u64 {
        0
    }

    fn init(&self, _: &mut BuildCx<'_>) {}

    fn build(&self, _: &mut (), cx: &mut BuildCx<'_>) {
        if self.keep.get(cx) {
            cx.keep_children();
            return;
        }
        let dep = self.dep.get(cx);
        let mut held = self.held.borrow_mut();
        held.clear();
        for key in self.keys.get(cx) {
            let cell = cx.keyed_state(("cell", key), || key);
            let memo = cx.keyed_memo(("memo", key), &(), dep, |dep: &u32| {
                let half = *dep / 2;
                move |_: &(), _: &mut craft_ui_rt::MemoCx<'_>| half
            });
            held.push((key, cell, memo));
            cx.keyed(key, |cx| MemoReader { key, memo, reads: Rc::clone(&self.reads) }.show(cx));
        }
    }
}

struct MemoReader {
    key: u32,
    memo: MemoCell<u32>,
    reads: Rc<Cell<u32>>,
}

impl Element for MemoReader {
    type Output = ();
    type Local = ();

    fn props_key(&self) -> u64 {
        u64::from(self.key)
    }

    fn init(&self, _: &mut BuildCx<'_>) {}

    fn build(&self, _: &mut (), cx: &mut BuildCx<'_>) {
        self.reads.set(self.reads.get() + 1);
        let _ = self.memo.get(cx);
    }
}

struct Keyed {
    driver: Driver<TestPlatform, RecordingRenderer>,
    keys: State<Vec<u32>>,
    keep: State<bool>,
    dep: State<u32>,
    held: Held,
    reads: Rc<Cell<u32>>,
}

fn keyed() -> Keyed {
    let mut rt = Runtime::new(tokens());
    let keys = rt.store_mut().create(vec![1, 2, 3]);
    let keep = rt.store_mut().create(false);
    let dep = rt.store_mut().create(2);
    let (held, reads): (Held, _) = (Rc::default(), Rc::new(Cell::new(0)));
    rt.set_root(MAIN, Owner { keys, keep, dep, held: Rc::clone(&held), reads: Rc::clone(&reads) });
    let mut driver = Driver::new(rt, TestPlatform::new(Vec2::new(200.0, 200.0), 1.0), RecordingRenderer::default());
    driver.step(0.0);
    Keyed { driver, keys, keep, dep, held, reads }
}

impl Keyed {
    fn of(&self, key: u32) -> (State<u32>, MemoCell<u32>) {
        self.held.borrow().iter().find(|(held, ..)| *held == key).map(|&(_, cell, memo)| (cell, memo)).expect("the key was asked for")
    }

    fn holds(&self, (cell, memo): (State<u32>, MemoCell<u32>)) -> (bool, bool) {
        let store = self.driver.runtime.store();
        (store.holds(cell), store.holds(memo.state()))
    }
}

#[test]
fn a_keyed_memo_marks_its_readers_only_when_its_value_changes_and_they_run_in_the_same_build() {
    let mut k = keyed();
    assert_eq!(k.reads.get(), 3, "each key's reader ran once");
    k.reads.set(0);
    k.dep.set(&mut k.driver.runtime, 3);
    let equal = k.driver.step(1.0);
    assert_eq!(k.reads.get(), 0, "new deps with an equal value mark no reader: {equal:?}");
    k.dep.set(&mut k.driver.runtime, 4);
    let changed = k.driver.step(2.0);
    assert_eq!(k.reads.get(), 3, "a new value runs each reader once: {changed:?}");
    assert_eq!(changed.frame.built, 4, "the owner and its readers build once each: the readers run in the owner's build: {changed:?}");
    k.reads.set(0);
    k.keys.set(&mut k.driver.runtime, vec![1, 2, 3]);
    let same = k.driver.step(3.0);
    assert_eq!((k.reads.get(), same.frame.memo_evals), (0, 0), "an ask with equal deps evaluates nothing: {same:?}");
}

#[test]
fn a_build_that_does_not_ask_frees_the_keyed_cells_and_one_that_keeps_its_children_keeps_them() {
    let mut k = keyed();
    let (one, two) = (k.of(1), k.of(2));
    k.keys.set(&mut k.driver.runtime, vec![1, 3]);
    k.driver.step(1.0);
    assert_eq!(k.holds(two), (false, false), "key 2 was not asked for: its cell and memo are freed");
    assert_eq!(k.holds(one), (true, true), "key 1 was asked for: its cell and memo stay");
    let again = k.of(1);
    assert!(again.0 == one.0 && again.1.state() == one.1.state(), "an ask returns the cell and memo made at the first");
    let three = k.of(3);
    k.keep.set(&mut k.driver.runtime, true);
    k.driver.step(2.0);
    assert_eq!((k.holds(one), k.holds(three)), ((true, true), (true, true)), "a build that keeps its children keeps every keyed cell");
}
