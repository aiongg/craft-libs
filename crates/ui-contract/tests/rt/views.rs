//! Count trials of views (plan step 2): a view restarted by a write runs alone (no body above it, no node outside it),
//! what a restart reaches does not grow with the panels open beside it, a restart that keeps its size restarts no
//! parent, equal props skip a body, and a view out of its scroll body's view is not restarted. Each trial runs at
//! N = 20 and 600 rows; relations only, no times.

use crate::skeleton::{Chip, ScrollArea};
use craft_ui_contract::contract::{Tracked, Ui, View};
use craft_ui_contract::testing::Harness;
use craft_ui_rt::{FrameReport, Pos2, Vec2};
use std::cell::Cell;

/// The app: one value per row of each panel, the tags panel 0 hands its rows, and run counters the bodies bump.
struct App {
    /// `cells[panel][row]`: the row shows it; from 100 on it shows a second chip and grows.
    cells: Vec<Vec<Tracked<u32>>>,
    /// Read by panel 0's body, which hands `tags[row]` to each row as a prop.
    tags: Tracked<Vec<u32>>,
    scrolled: bool,
    root_runs: Cell<u32>,
    panel_runs: Cell<u32>,
    row_runs: Cell<u32>,
}

impl App {
    /// Panel 0 with `n` rows, and `panels - 1` more panels of 20 rows.
    fn new(n: usize, panels: usize, scrolled: bool) -> App {
        let rows = |count: usize| (0..count).map(|_| Tracked::new(0)).collect();
        let cells = (0..panels).map(|p| rows(if p == 0 { n } else { 20 })).collect();
        App { cells, tags: Tracked::new(vec![0; n]), scrolled, root_runs: Cell::new(0), panel_runs: Cell::new(0), row_runs: Cell::new(0) }
    }
}

#[derive(PartialEq)]
struct PanelView {
    panel: usize,
}

impl PanelView {
    fn rows(&self, app: &App, ui: &mut Ui) {
        let tags = (self.panel == 0).then(|| &*app.tags);
        for row in 0..app.cells[self.panel].len() {
            let tag = tags.as_ref().map_or(0, |tags| tags[row]);
            ui.view(app, RowView { panel: self.panel, row, tag });
        }
    }
}

impl View<App> for PanelView {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.panel_runs.set(app.panel_runs.get() + 1);
        if app.scrolled {
            ScrollArea::new().show(ui, |ui| self.rows(app, ui));
        } else {
            self.rows(app, ui);
        }
    }
}

#[derive(PartialEq)]
struct RowView {
    panel: usize,
    row: usize,
    tag: u32,
}

impl View<App> for RowView {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.row_runs.set(app.row_runs.get() + 1);
        let value = *app.cells[self.panel][self.row];
        let _ = Chip::new(&format!("r{}", value % 10)).show(ui);
        if value >= 100 {
            let _ = Chip::new("more").show(ui);
        }
    }
}

struct Trial {
    h: Harness<App>,
}

/// What one frame after a write ran: views restarted, root, panel and row bodies run, and the frame's report.
#[derive(Debug, PartialEq)]
struct Ran {
    restarts: u32,
    roots: u32,
    panels: u32,
    rows: u32,
    reached: u32,
}

impl Trial {
    fn new(app: App) -> Trial {
        let h = Harness::builder().with_size(Vec2::new(300.0, 200.0)).build_ui_state(
            |ui: &mut Ui<'_, '_>, app: &mut App| {
                app.root_runs.set(app.root_runs.get() + 1);
                let app: &App = app;
                for panel in 0..app.cells.len() {
                    ui.view(app, PanelView { panel });
                }
            },
            app,
        );
        let mut trial = Trial { h };
        trial.h.run();
        trial
    }

    fn counts(&self) -> (u32, u32, u32) {
        let app = self.h.state();
        (app.root_runs.get(), app.panel_runs.get(), app.row_runs.get())
    }

    /// Writes with `edit`, then one frame.
    fn after(&mut self, edit: impl FnOnce(&mut App)) -> Ran {
        let before = self.counts();
        edit(self.h.state_mut_quiet());
        let report: FrameReport = self.h.step_now().frame;
        let after = self.counts();
        Ran { restarts: report.restarts, roots: after.0 - before.0, panels: after.1 - before.1, rows: after.2 - before.2, reached: report.reached }
    }
}

#[test]
fn a_write_read_by_one_row_view_restarts_that_view_alone() {
    let mut reached = Vec::new();
    for n in [20, 600] {
        let mut t = Trial::new(App::new(n, 1, false));
        let ran = t.after(|app| *app.cells[0][3] += 1);
        assert_eq!((ran.restarts, ran.roots, ran.panels, ran.rows), (1, 0, 0, 1), "N = {n}: {ran:?}");
        assert!(ran.reached > 0, "N = {n}: {ran:?}");
        reached.push(ran.reached);
    }
    assert_eq!(reached[0], reached[1], "nodes a row restart reaches do not grow with the rows");
}

#[test]
fn a_restart_reaches_as_many_nodes_with_twelve_panels_open_as_with_one() {
    for n in [20, 600] {
        let mut one = Trial::new(App::new(n, 1, false));
        let mut twelve = Trial::new(App::new(n, 12, false));
        let (a, b) = (one.after(|app| *app.cells[0][5] += 1), twelve.after(|app| *app.cells[0][5] += 1));
        assert_eq!(a, b, "N = {n}");
        assert_eq!((b.restarts, b.roots, b.panels), (1, 0, 0), "N = {n}: {b:?}");
    }
}

#[test]
fn a_restart_that_keeps_its_size_restarts_no_parent() {
    for n in [20, 600] {
        // The rows scroll inside the panel, so the panel keeps its size when a row grows.
        let mut t = Trial::new(App::new(n, 1, true));
        // The first build measured the rows in the scroll body's measuring run, which read their values for the
        // container: the first write runs the panel once, and the container's real run drops those reads.
        let _ = t.after(|app| *app.cells[0][2] = 1);
        let kept = t.after(|app| *app.cells[0][2] = 7);
        assert_eq!((kept.restarts, kept.panels, kept.rows), (1, 0, 1), "N = {n}: {kept:?}");
        // A second chip makes the row taller: the panel, whose scroll body placed it, runs once; the root does not.
        let grown = t.after(|app| *app.cells[0][2] = 100);
        assert_eq!((grown.restarts, grown.roots, grown.panels), (2, 0, 1), "N = {n}: {grown:?}");
        let ran = t.after(|_| {});
        assert_eq!(ran.restarts, 0, "N = {n}: the frame after settles: {ran:?}");
    }
}

#[test]
fn equal_props_skip_the_body() {
    for n in [20, 600] {
        let mut t = Trial::new(App::new(n, 1, false));
        let same = t.after(|app| {
            let tags = (*app.tags).clone();
            *app.tags = tags;
        });
        assert_eq!((same.restarts, same.panels, same.rows), (1, 1, 0), "N = {n}: {same:?}");
        let one = t.after(|app| app.tags[4] = 1);
        assert_eq!((one.restarts, one.panels, one.rows), (1, 1, 1), "N = {n}: {one:?}");
    }
}

#[test]
fn a_view_scrolled_out_of_view_is_not_restarted() {
    // Six hundred rows: scrolled to the end, row 0 is far outside the band the scroll body builds.
    let mut t = Trial::new(App::new(600, 1, true));
    let shown = t.after(|app| *app.cells[0][0] += 1);
    assert_eq!((shown.restarts, shown.rows), (1, 1), "row 0 is in view: {shown:?}");
    t.h.wheel_at(Pos2::new(150.0, 100.0), Vec2::new(0.0, -100_000.0));
    t.h.run();
    let hidden = t.after(|app| *app.cells[0][0] += 1);
    assert_eq!((hidden.restarts, hidden.panels, hidden.rows), (0, 0, 0), "{hidden:?}");
}
