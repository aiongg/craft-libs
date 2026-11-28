//! Count trials of views in a measured region (a container's footer, which it measures in all its room before it lays
//! the footer out at its height): a kept view whose reads did not change answers the measure from its size cache, so
//! its owner's rerun does not run it; and a view measured before its node exists leaves no cell and no read on the
//! node that measured it, so a write it read restarts that view alone; and a container run whose footer's facts did
//! not change takes the footer's size from the region's cache, so it runs no footer hook. Each trial runs with 20 and
//! 600 row views in the container's body; relations only, no times.

use crate::skeleton::{Chip, Footed};
use craft_ui_contract::contract::{Reader, Tracked, Ui, View};
use craft_ui_contract::testing::Harness;
use craft_ui_rt::Vec2;
use std::cell::Cell;

struct App {
    /// Read by the panel's body, which gives it to the footed container as its stamp: a write runs the panel, and the
    /// container measures its footer again.
    stamp: Tracked<u64>,
    /// Read by the panel's body and nothing else: a write runs the panel, and the footed container runs with its own
    /// hooks kept.
    other: Tracked<u32>,
    /// One value per row view of the container's body.
    rows: Vec<Tracked<u32>>,
    /// Read by the footer view through its memo.
    facts: Tracked<u32>,
    /// Read by the footer view's body.
    shown: Tracked<u32>,
    panel_runs: Cell<u32>,
    row_runs: Cell<u32>,
    footer_runs: Cell<u32>,
    /// Runs of the container's footer hook, measuring runs included.
    hook_runs: Cell<u32>,
}

#[derive(PartialEq)]
struct PanelView;

impl View<App> for PanelView {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.panel_runs.set(app.panel_runs.get() + 1);
        let stamp = *app.stamp;
        let _ = *app.other;
        let footer = |ui: &mut Ui<'_, '_>| {
            app.hook_runs.set(app.hook_runs.get() + 1);
            ui.view(app, FooterView);
        };
        let _ = Footed::new(stamp, footer).show(ui, |ui| {
            for row in 0..app.rows.len() {
                ui.view(app, RowView { row });
            }
        });
    }
}

#[derive(PartialEq)]
struct RowView {
    row: usize,
}

impl View<App> for RowView {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.row_runs.set(app.row_runs.get() + 1);
        let _ = Chip::new(&format!("r{}", *app.rows[self.row] % 10)).show(ui);
    }
}

#[derive(PartialEq)]
struct FooterView;

impl View<App> for FooterView {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.footer_runs.set(app.footer_runs.get() + 1);
        let facts = ui.memo(app, (), |app: &App, _: &(), _: &mut Reader<'_>| *app.facts);
        let held = ui.state(|| 0_u32);
        let held = ui.get(held);
        let _ = Chip::new(&format!("f{}", (facts + held + *app.shown) % 10)).show(ui);
    }
}

/// What one frame after a write ran: views restarted, bodies run and the nodes the build reached.
#[derive(Debug, PartialEq)]
struct Ran {
    restarts: u32,
    panels: u32,
    rows: u32,
    footers: u32,
    hooks: u32,
    reached: u32,
}

struct Trial {
    h: Harness<App>,
}

impl Trial {
    fn new(n: usize) -> Trial {
        let app = App {
            stamp: Tracked::new(0),
            other: Tracked::new(0),
            rows: (0..n).map(|_| Tracked::new(0)).collect(),
            facts: Tracked::new(0),
            shown: Tracked::new(0),
            panel_runs: Cell::new(0),
            row_runs: Cell::new(0),
            footer_runs: Cell::new(0),
            hook_runs: Cell::new(0),
        };
        let h = Harness::builder().with_size(Vec2::new(300.0, 200.0)).build_ui_state(
            |ui: &mut Ui<'_, '_>, app: &mut App| {
                let app: &App = app;
                ui.view(app, PanelView);
            },
            app,
        );
        let mut trial = Trial { h };
        trial.h.run();
        trial
    }

    fn counts(&self) -> (u32, u32, u32, u32) {
        let app = self.h.state();
        (app.panel_runs.get(), app.row_runs.get(), app.footer_runs.get(), app.hook_runs.get())
    }

    /// Writes with `edit`, then one frame.
    fn after(&mut self, edit: impl FnOnce(&mut App)) -> Ran {
        let before = self.counts();
        edit(self.h.state_mut_quiet());
        let report = self.h.step_now().frame;
        let after = self.counts();
        Ran {
            restarts: report.restarts,
            panels: after.0 - before.0,
            rows: after.1 - before.1,
            footers: after.2 - before.2,
            hooks: after.3 - before.3,
            reached: report.reached,
        }
    }
}

#[test]
fn a_kept_view_in_a_measured_region_is_not_run_by_its_owners_rerun() {
    for n in [20, 600] {
        let mut t = Trial::new(n);
        // The first build measured the footer before its view's node existed; the view's run in that pass cached the
        // room it was measured in beside the room it was laid out in.
        for _ in 0..3 {
            let ran = t.after(|app| *app.stamp += 1);
            assert_eq!((ran.restarts, ran.panels, ran.rows, ran.footers), (1, 1, 0, 0), "N = {n}: {ran:?}");
        }
    }
}

#[test]
fn a_view_measured_before_its_node_exists_leaves_no_cell_and_no_read_on_its_owner() {
    let mut reached = Vec::new();
    for n in [20, 600] {
        // The first build measured the footer before its view's node existed.
        let mut t = Trial::new(n);
        let memo = t.after(|app| *app.facts += 1);
        assert_eq!((memo.restarts, memo.panels, memo.rows, memo.footers), (1, 0, 0, 1), "N = {n}: a write its memo read: {memo:?}");
        let read = t.after(|app| *app.shown += 1);
        assert_eq!((read.restarts, read.panels, read.rows, read.footers), (1, 0, 0, 1), "N = {n}: a write its body read: {read:?}");
        // Both restarts kept the footer's size, so the panel's layout and the size the container measured stand: its
        // next rerun measures the footer from the cache.
        let rerun = t.after(|app| *app.stamp += 1);
        assert_eq!((rerun.panels, rerun.rows, rerun.footers), (1, 0, 0), "N = {n}: a panel rerun after the restarts: {rerun:?}");
        reached.push((memo.reached, read.reached));
    }
    assert_eq!(reached[0], reached[1], "what a footer restart reaches does not grow with the rows");
}

#[test]
fn a_container_run_with_an_unchanged_footer_runs_no_footer_hook() {
    for n in [20, 600] {
        let mut t = Trial::new(n);
        // The first panel run lays the footer out and caches the size it measured; each later run takes it from there.
        for _ in 0..3 {
            let ran = t.after(|app| *app.other += 1);
            assert_eq!((ran.restarts, ran.panels, ran.rows, ran.footers, ran.hooks), (1, 1, 0, 0, 0), "N = {n}: {ran:?}");
        }
        // A new stamp runs the container's own hooks: the footer is measured and laid out again.
        let ran = t.after(|app| *app.stamp += 1);
        assert!(ran.hooks > 0, "N = {n}: a container whose own hooks run measures its footer: {ran:?}");
        let ran = t.after(|app| *app.other += 1);
        assert_eq!((ran.panels, ran.footers, ran.hooks), (1, 0, 0), "N = {n}: after the footer ran: {ran:?}");
    }
}
