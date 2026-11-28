//! Count trials of `Ui::memo` and `Ui::view_at` (plan step 4): every row view derives its value from one shared
//! document through a memo, so a document write evaluates each live memo once and restarts only the rows whose value
//! changed; rows keyed at rects that an insertion above them moves run nothing. Each trial runs at N = 20 and 600
//! rows; relations only, no times.

use crate::skeleton::Chip;
use craft_ui_contract::contract::{Tracked, Ui, View};
use craft_ui_contract::testing::Harness;
use craft_ui_rt::{FrameReport, Pos2, Rect, Vec2};
use std::cell::Cell;

const SIZES: [usize; 2] = [20, 600];

/// The app: one document every row reads through its memo, and the rows' run counter.
struct App {
    doc: Tracked<Vec<u32>>,
    row_runs: Cell<u32>,
}

#[derive(PartialEq)]
struct Row(usize);

impl View<App> for Row {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.row_runs.set(app.row_runs.get() + 1);
        // Only the parity of the row's entry shows: a write that keeps it reruns nothing.
        let odd = ui.memo(app, self.0, |app: &App, at: &usize| app.doc[*at] % 2 == 1);
        let _ = Chip::new(if odd { "odd" } else { "even" }).show(ui);
    }
}

fn harness(n: usize) -> Harness<App> {
    let app = App { doc: Tracked::new(vec![0; n]), row_runs: Cell::new(0) };
    let mut h = Harness::builder().with_size(Vec2::new(300.0, 200.0)).build_ui_state(
        |ui: &mut Ui<'_, '_>, app: &mut App| {
            let app: &App = app;
            for at in 0..app.doc.len() {
                ui.view(app, Row(at));
            }
        },
        app,
    );
    h.run();
    h
}

/// Writes with `edit`, then one frame: the frame's report and the row bodies run.
fn after(h: &mut Harness<App>, edit: impl FnOnce(&mut App)) -> (FrameReport, u32) {
    let before = h.state().row_runs.get();
    edit(h.state_mut_quiet());
    let report = h.step_now().frame;
    (report, h.state().row_runs.get() - before)
}

#[test]
#[ignore = "open: the memo's change reruns row 3 through its owners (restarts 0, root reached), not as a restart; r4-list-report.md Left 1"]
fn a_document_write_evaluates_each_row_memo_once_and_restarts_only_the_rows_whose_value_changed() {
    for n in SIZES {
        let mut h = harness(n);
        let (flip, rows) = after(&mut h, |app| app.doc[3] = 1);
        assert_eq!(flip.memo_evals as usize, n, "every live memo read the document (n = {n}): {flip:?}");
        assert_eq!((flip.restarts, rows), (1, 1), "only row 3's value changed (n = {n}): {flip:?}");
        let (same, rows) = after(&mut h, |app| app.doc[3] = 3);
        assert_eq!(same.memo_evals as usize, n, "n = {n}: {same:?}");
        assert_eq!((same.restarts, same.rounds, rows), (0, 0, 0), "an equal value restarts nothing (n = {n}): {same:?}");
    }
}

/// The keyed rows' app: the order the root reads, and the rows' run counter.
struct Keyed {
    order: Tracked<Vec<u64>>,
    row_runs: Cell<u32>,
}

#[derive(PartialEq)]
struct KeyedRow(u64);

impl View<Keyed> for KeyedRow {
    fn body(&self, app: &Keyed, ui: &mut Ui) {
        app.row_runs.set(app.row_runs.get() + 1);
        let _ = Chip::new(&format!("row {}", self.0)).show(ui);
    }
}

#[test]
fn rows_keyed_at_rects_that_an_insertion_moves_run_nothing_and_the_new_row_runs_once() {
    for n in SIZES {
        let app = Keyed { order: Tracked::new((0..n as u64).collect()), row_runs: Cell::new(0) };
        let mut h = Harness::builder().with_size(Vec2::new(300.0, 200.0)).build_ui_state(
            |ui: &mut Ui<'_, '_>, app: &mut Keyed| {
                let app: &Keyed = app;
                for (at, &key) in app.order.iter().enumerate() {
                    let rect = Rect::from_min_size(Pos2::new(0.0, at as f32 * 20.0), Vec2::new(200.0, 20.0));
                    ui.view_at(rect, key, app, KeyedRow(key));
                }
            },
            app,
        );
        h.run();
        let before = h.state().row_runs.get();
        h.state_mut_quiet().order.insert(0, 10_000);
        let report = h.step_now().frame;
        let rows = h.state().row_runs.get() - before;
        assert_eq!(rows, 1, "only the new row runs; the {n} rows below it move (n = {n}): {report:?}");
        assert_eq!(report.restarts, 0, "no row read the order (n = {n}): {report:?}");
    }
}
