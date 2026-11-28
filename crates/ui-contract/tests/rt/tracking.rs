//! Count trials of automatic tracking (plan step 1): a write marks exactly the readers of what it wrote, a memo whose
//! value is unchanged marks nothing, memo evaluations follow the live memos that read the written cell, reads in paint
//! or access rerun only that phase, and readers come and go exactly. Each trial runs at N = 20 and 600 rows with a
//! band of 12 built; relations only, no times.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use craft_tracked::Tracked;
use craft_ui_platform_headless::HeadlessPlatform;
use craft_ui_rt::record::RecordingRenderer;
use craft_ui_rt::{AccessCx, BuildCx, Constraints, Element, FrameReport, LayoutCx, MemoCell, PaintCx, State, Vec2};
use craft_ui_test_kit::rt::Rig;

const BAND: u32 = 12;

/// The app: a selection, values read by some rows only, and the band's place.
struct Doc {
    n: u32,
    selection: Tracked<BTreeSet<u32>>,
    /// Read by the memos of rows 0, 1 and 2.
    marks: Tracked<u32>,
    /// Read by row 0 while it is not selected.
    flag: Tracked<u32>,
    /// Read by nothing.
    unread: Tracked<u32>,
    scroll: Tracked<u32>,
    hidden: Tracked<bool>,
}

impl Doc {
    fn new(n: u32) -> Doc {
        Doc {
            n,
            selection: Tracked::new(BTreeSet::from([0])),
            marks: Tracked::new(0),
            flag: Tracked::new(0),
            unread: Tracked::new(0),
            scroll: Tracked::new(0),
            hidden: Tracked::new(false),
        }
    }
}

/// A band row: an inline node keyed by its index, with its memos.
struct Row(u32);

#[derive(Default)]
struct RowLocal {
    selected: Option<MemoCell<bool>>,
    marked: Option<MemoCell<u32>>,
}

impl Element for Row {
    type Output = ();
    type Local = RowLocal;

    fn props_key(&self) -> u64 {
        u64::from(self.0)
    }

    fn init(&self, _: &mut BuildCx<'_>) -> RowLocal {
        RowLocal::default()
    }
}

/// The window root: the band of rows from `scroll`, each reading its memos; row 0 reads `flag` while not selected.
fn root(app: &mut Doc, cx: &mut BuildCx<'_>, runs: &Cell<u32>) {
    let tracking = cx.begin_tracking();
    let (scroll, hidden) = (*app.scroll, *app.hidden);
    cx.end_tracking(tracking);
    if hidden {
        return;
    }
    let app: &Doc = app;
    for i in scroll..(scroll + BAND).min(app.n) {
        cx.keyed(i, |cx| {
            cx.inline(Row(i), |local, state, cx| {
                if state.new {
                    local.selected = Some(cx.memo_cell(app, move |app: &Doc, _| app.selection.contains(&i)));
                    if i < 3 {
                        local.marked = Some(cx.memo_cell(app, move |app: &Doc, _| *app.marks));
                    }
                }
                if !(state.new || state.marked) {
                    cx.keep_children();
                    return;
                }
                cx.runs();
                runs.set(runs.get() + 1);
                let tracking = cx.begin_tracking();
                let selected = local.selected.is_some_and(|m| m.get(cx));
                if let Some(marked) = local.marked {
                    marked.get(cx);
                }
                if i == 0 && !selected {
                    let _flag: u32 = *app.flag;
                }
                cx.end_tracking(tracking);
            })
        });
    }
}

struct Band {
    rig: Rig<RecordingRenderer>,
    doc: Doc,
    runs: Rc<Cell<u32>>,
}

impl Band {
    fn new(n: u32) -> Band {
        let mut band = Band { rig: Rig::inline(Vec2::new(300.0, 400.0), 1.0, RecordingRenderer::default()), doc: Doc::new(n), runs: Rc::default() };
        band.step();
        band.step();
        band
    }

    /// One frame; the row runs it made and its report.
    fn step(&mut self) -> (u32, FrameReport) {
        let runs = Rc::clone(&self.runs);
        let before = runs.get();
        let report = self.rig.step_app(&mut self.doc, &mut |doc, _, cx| root(doc, cx, &runs));
        (self.runs.get() - before, report.frame)
    }

    /// Writes with `edit`, then one frame.
    fn after(&mut self, edit: impl FnOnce(&mut Doc)) -> (u32, FrameReport) {
        edit(&mut self.doc);
        self.step()
    }

    fn registrations(&self) -> usize {
        self.rig.driver.runtime.store().registrations()
    }
}

#[test]
fn a_write_nothing_read_marks_nothing() {
    for n in [20, 600] {
        let mut band = Band::new(n);
        let (runs, report) = band.after(|doc| *doc.unread += 1);
        assert_eq!((runs, report.built, report.memo_evals, report.rounds), (0, 0, 0, 0), "N={n}: {report:?}");
        let cell = band.rig.driver.runtime.store_mut().create(0u32);
        cell.set(band.rig.driver.runtime.store_mut(), 1);
        let (runs, report) = band.step();
        assert_eq!((runs, report.built, report.memo_evals, report.rounds), (0, 0, 0, 0), "N={n}, a cell: {report:?}");
    }
}

#[test]
fn a_pick_evaluates_the_band_s_memos_and_runs_only_the_rows_that_flipped() {
    for n in [20, 600] {
        let mut band = Band::new(n);
        let (runs, report) = band.after(|doc| *doc.selection = BTreeSet::from([4]));
        assert_eq!(report.memo_evals, BAND, "N={n}: every live memo that read the selection, no other: {report:?}");
        assert_eq!(runs, 2, "N={n}: rows 0 and 4 flipped: {report:?}");
        let (runs, report) = band.after(|doc| {
            doc.selection.insert(15);
        });
        assert_eq!((report.memo_evals, runs), (BAND, 0), "N={n}: a pick outside the band changes no memo's value: {report:?}");
    }
}

#[test]
fn memo_evaluations_follow_the_live_memos_that_read_the_written_cell() {
    for n in [20, 600] {
        let mut band = Band::new(n);
        let (runs, report) = band.after(|doc| *doc.marks += 1);
        assert_eq!((report.memo_evals, runs), (3, 3), "N={n}: the three memos that read it, and their rows: {report:?}");
        band.after(|doc| *doc.scroll = 5);
        let (runs, report) = band.after(|doc| *doc.marks += 1);
        assert_eq!((report.memo_evals, runs), (0, 0), "N={n}: the memos of rows scrolled out went with them: {report:?}");
    }
}

#[test]
fn a_row_that_no_longer_reads_a_value_is_not_rerun_by_its_write() {
    for n in [20, 600] {
        let mut band = Band::new(n);
        let (runs, _) = band.after(|doc| *doc.selection = BTreeSet::from([1]));
        assert_eq!(runs, 2, "N={n}: row 0 ran unselected and read the flag");
        let (runs, report) = band.after(|doc| *doc.flag += 1);
        assert_eq!(runs, 1, "N={n}: the flag reruns row 0: {report:?}");
        let (runs, _) = band.after(|doc| *doc.selection = BTreeSet::from([0]));
        assert_eq!(runs, 2, "N={n}: row 0 ran selected and did not read the flag");
        let (runs, report) = band.after(|doc| *doc.flag += 1);
        assert_eq!((runs, report.built, report.rounds), (0, 0, 0), "N={n}: its write reruns nothing: {report:?}");
    }
}

#[test]
fn readers_return_to_their_baseline_after_rows_scroll_out_or_go() {
    let mut baselines = Vec::new();
    for n in [20, 600] {
        let mut band = Band::new(n);
        let shown = band.registrations();
        band.after(|doc| *doc.scroll = 5);
        band.after(|doc| *doc.scroll = 0);
        assert_eq!(band.registrations(), shown, "N={n}: rows scrolled out and back read what they read before");
        band.after(|doc| *doc.hidden = true);
        let empty = band.registrations();
        assert!(empty < shown, "N={n}: the rows' reads went with them");
        band.after(|doc| *doc.hidden = false);
        band.after(|doc| *doc.hidden = true);
        assert_eq!(band.registrations(), empty, "N={n}: shown and removed again, no reader is left behind");
        baselines.push((shown, empty));
    }
    assert_eq!(baselines[0], baselines[1], "the readers do not grow with N");
}

/// Reads a `Tracked` in paint.
struct PaintReader(Rc<RefCell<Tracked<u32>>>);

impl Element for PaintReader {
    type Output = ();
    type Local = ();

    fn props_key(&self) -> u64 {
        1
    }

    fn init(&self, _: &mut BuildCx<'_>) {}

    fn layout(&self, _: &mut (), _: &mut LayoutCx<'_>, c: Constraints) -> Vec2 {
        c.constrain(Vec2::new(40.0, 20.0))
    }

    fn paint(&self, _: &(), _: &mut PaintCx<'_>) {
        let _value: u32 = **self.0.borrow();
    }
}

/// Reads a cell in access.
struct AccessReader(State<u32>);

impl Element for AccessReader {
    type Output = ();
    type Local = ();

    fn props_key(&self) -> u64 {
        2
    }

    fn init(&self, _: &mut BuildCx<'_>) {}

    fn layout(&self, _: &mut (), _: &mut LayoutCx<'_>, c: Constraints) -> Vec2 {
        c.constrain(Vec2::new(40.0, 20.0))
    }

    fn access(&self, _: &(), cx: &mut AccessCx<'_>) -> Option<accesskit::Node> {
        let value = self.0.get(cx);
        let mut node = accesskit::Node::new(accesskit::Role::Label);
        node.set_value(value.to_string());
        Some(node)
    }
}

#[test]
fn reads_in_paint_or_access_rerun_only_that_phase() {
    let mut rig = Rig::inline(Vec2::new(300.0, 200.0), 1.0, RecordingRenderer::default());
    rig.driver.runtime.set_access_enabled(HeadlessPlatform::MAIN, true);
    let painted = Rc::new(RefCell::new(Tracked::new(0u32)));
    let accessed = rig.driver.runtime.store_mut().create(0u32);
    let reader = Rc::clone(&painted);
    let mut step = |rig: &mut Rig<RecordingRenderer>| {
        rig.step_with(&mut |_, cx| {
            cx.child(PaintReader(Rc::clone(&reader)));
            cx.child(AccessReader(accessed));
        })
        .frame
    };
    step(&mut rig);
    step(&mut rig);
    painted.borrow_mut().edit(|v| *v += 1);
    let report = step(&mut rig);
    assert_eq!((report.built, report.laid_out, report.painted), (0, 0, 1), "a paint read repaints its node alone: {report:?}");
    accessed.set(rig.driver.runtime.store_mut(), 1);
    let report = step(&mut rig);
    assert_eq!((report.built, report.painted, report.access_rebuilds), (0, 0, 1), "an access read rebuilds its access node alone: {report:?}");
}
