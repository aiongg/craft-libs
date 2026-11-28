//! Count trials of legacy entry scopes (plan step 5): a body of today's form, `fn(&mut App, &mut Ui)`, restarts alone.
//! A click in one runs no body above it and reaches as many nodes with twelve panels open as with one; a view inside it
//! restarts alone; a write it did not read reruns it not; a write it made to a value it read earlier reruns it once.
//! Each trial runs at N = 20 and 600 rows in panel 0; relations only, no times.

use crate::skeleton::Chip;
use craft_behavior::Metrics;
use craft_ui_contract::contract::*;
use craft_ui_contract::style::{ComponentStyle, FocusLook, StyleCx};
use craft_ui_contract::testing::Harness;
use craft_ui_rt::{FrameReport, Sense, Vec2};
use std::cell::Cell;

const SIZES: [usize; 2] = [20, 600];

/// The app. Panel 0 shows `n` rows, the others 20; each row shows its cell, read by its panel's body.
struct App {
    cells: Vec<Vec<Tracked<u32>>>,
    /// Written by panel 0 when its button is clicked; read by panel 0's `OutView`.
    out: Tracked<u32>,
    /// Read by panel 0's `SoloView` alone.
    solo: Tracked<u32>,
    /// Read by panel 1's body.
    p1: Tracked<u32>,
    /// Read by nobody.
    nobody: Tracked<u32>,
    /// With `read_then_write`, panel 0 reads it before its button and writes it on a click.
    own: Tracked<u32>,
    read_then_write: bool,
    root_runs: u32,
    panel_runs: Vec<u32>,
    view_runs: Cell<u32>,
}

impl App {
    fn new(n: usize, panels: usize) -> App {
        let rows = |count: usize| (0..count).map(|_| Tracked::new(0)).collect();
        App {
            cells: (0..panels).map(|p| rows(if p == 0 { n } else { 20 })).collect(),
            out: Tracked::new(0),
            solo: Tracked::new(0),
            p1: Tracked::new(0),
            nobody: Tracked::new(0),
            own: Tracked::new(0),
            read_then_write: false,
            root_runs: 0,
            panel_runs: vec![0; panels],
            view_runs: Cell::new(0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct PushStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// A button whose `ButtonInstance` resolves its click at event time; with no handler it delivers the click to the
/// body that shows it.
#[derive(Component)]
struct Push {
    #[common]
    common: Common,
}

impl Component for Push {
    const ROLE: Role = Role::BUTTON;
    type Style = PushStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: PushStyleKey) -> PushStyle {
        PushStyle { metrics: Metrics::new(), focus: cx.focus_look() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(24.0)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER | Sense::CLICK
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.button_instance();
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A view in panel 0 that reads `out`.
#[derive(PartialEq)]
struct OutView;

impl View<App> for OutView {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.view_runs.set(app.view_runs.get() + 1);
        let _ = Chip::new(&format!("out {}", *app.out % 10)).show(ui);
    }
}

/// A view in panel 0 that reads `solo`.
#[derive(PartialEq)]
struct SoloView;

impl View<App> for SoloView {
    fn body(&self, app: &App, ui: &mut Ui) {
        app.view_runs.set(app.view_runs.get() + 1);
        let _ = Chip::new(&format!("solo {}", *app.solo % 10)).show(ui);
    }
}

/// Panel `P`'s body, in today's form: it holds the app mutably and writes it on a click its button delivers.
fn panel<const P: usize>(app: &mut App, ui: &mut Ui) {
    app.panel_runs[P] += 1;
    if P == 0 {
        let own = if app.read_then_write { *app.own } else { 0 };
        if Show::show(Push { common: Common::new() }.label("Push".to_owned()), ui).clicked() {
            *app.out += 1;
            if app.read_then_write {
                *app.own = own + 1;
            }
        }
        ui.view(&*app, OutView);
        ui.view(&*app, SoloView);
    }
    if P == 1 {
        let _ = Chip::new(&format!("p1 {}", *app.p1 % 10)).show(ui);
    }
    for row in 0..app.cells[P].len() {
        let _ = Chip::new(&format!("r{}", *app.cells[P][row] % 10)).show(ui);
    }
}

const PANELS: [fn(&mut App, &mut Ui); 12] = [
    panel::<0>,
    panel::<1>,
    panel::<2>,
    panel::<3>,
    panel::<4>,
    panel::<5>,
    panel::<6>,
    panel::<7>,
    panel::<8>,
    panel::<9>,
    panel::<10>,
    panel::<11>,
];

fn root(ui: &mut Ui<'_, '_>, app: &mut App) {
    app.root_runs += 1;
    for body in PANELS.iter().take(app.panel_runs.len()) {
        ui.legacy(app, *body);
    }
}

/// What a step or a click ran: scopes restarted, root, panel and view bodies run, nodes reached, build rounds.
#[derive(Debug, PartialEq)]
struct Ran {
    restarts: u32,
    roots: u32,
    panels: Vec<u32>,
    views: u32,
    reached: u32,
    rounds: u32,
}

struct Trial {
    h: Harness<App>,
}

impl Trial {
    fn new(app: App) -> Trial {
        let mut h = Harness::builder().with_size(Vec2::new(300.0, 400.0)).build_ui_state(root, app);
        h.run();
        Trial { h }
    }

    fn counts(&self) -> (u32, Vec<u32>, u32) {
        let app = self.h.state();
        (app.root_runs, app.panel_runs.clone(), app.view_runs.get())
    }

    /// Runs `steps`, adding up the reports of the frames each step returns.
    fn ran(&mut self, steps: impl FnOnce(&mut Harness<App>) -> Vec<FrameReport>) -> Ran {
        let before = self.counts();
        let frames = steps(&mut self.h);
        let after = self.counts();
        let sum = |f: fn(&FrameReport) -> u32| frames.iter().map(f).sum();
        Ran {
            restarts: sum(|r| r.restarts),
            roots: after.0 - before.0,
            panels: after.1.iter().zip(&before.1).map(|(a, b)| a - b).collect(),
            views: after.2 - before.2,
            reached: sum(|r| r.reached),
            rounds: sum(|r| r.rounds),
        }
    }

    /// Writes with `edit`, then one frame.
    fn after(&mut self, edit: impl FnOnce(&mut App)) -> Ran {
        self.ran(|h| {
            edit(h.state_mut_quiet());
            vec![h.step_now().frame]
        })
    }

    /// A press and a release on panel 0's button.
    fn click(&mut self) -> Ran {
        self.ran(|h| {
            let push = h.get_by_label("Push");
            h.press(&push);
            let pressed = h.last_report().frame;
            h.release(&push);
            vec![pressed, h.last_report().frame]
        })
    }
}

fn panels(first: u32, open: usize) -> Vec<u32> {
    let mut runs = vec![0; open];
    runs[0] = first;
    runs
}

#[test]
fn a_click_in_a_legacy_panel_runs_no_body_above_it_and_reaches_as_much_with_twelve_panels_open_as_with_one() {
    for n in SIZES {
        let mut ran = Vec::new();
        for open in [1, 12] {
            let mut t = Trial::new(App::new(n, open));
            let click = t.click();
            assert_eq!(click.roots, 0, "N = {n}, {open} panels: the root body does not run: {click:?}");
            assert_eq!(click.panels, panels(1, open), "N = {n}, {open} panels: panel 0 runs once for the delivery: {click:?}");
            assert_eq!(*t.h.state().out, 1, "the click reached the body that showed the button");
            assert_eq!((click.restarts, click.views), (2, 1), "N = {n}, {open} panels: panel 0 and the view reading `out`: {click:?}");
            ran.push(Ran { panels: Vec::new(), ..click });
        }
        assert_eq!(ran[0], ran[1], "N = {n}: what a click runs and reaches does not grow with the panels open");
    }
}

#[test]
fn a_view_inside_a_legacy_body_restarts_alone() {
    for n in SIZES {
        let mut t = Trial::new(App::new(n, 12));
        let ran = t.after(|app| *app.solo += 1);
        assert_eq!((ran.restarts, ran.roots, ran.views), (1, 0, 1), "N = {n}: {ran:?}");
        assert_eq!(ran.panels, panels(0, 12), "N = {n}: no legacy body runs: {ran:?}");
    }
}

#[test]
fn a_write_nobody_in_a_legacy_scope_read_reruns_no_legacy_scope() {
    for n in SIZES {
        let mut t = Trial::new(App::new(n, 12));
        let ran = t.after(|app| *app.nobody += 1);
        assert_eq!((ran.restarts, ran.roots, ran.views, ran.rounds), (0, 0, 0, 0), "N = {n}: a write nobody read builds nothing: {ran:?}");
        assert_eq!(ran.panels, panels(0, 12), "N = {n}: {ran:?}");
        // Panel 1 alone read `p1`.
        let ran = t.after(|app| *app.p1 += 1);
        assert_eq!((ran.restarts, ran.roots, ran.views), (1, 0, 0), "N = {n}: {ran:?}");
        let mut expected = panels(0, 12);
        expected[1] = 1;
        assert_eq!(ran.panels, expected, "N = {n}: only the reader of `p1` runs: {ran:?}");
    }
}

#[test]
fn a_legacy_body_that_writes_a_value_it_read_runs_once_more_and_settles() {
    for n in SIZES {
        let mut app = App::new(n, 2);
        app.read_then_write = true;
        let mut t = Trial::new(app);
        let click = t.click();
        assert_eq!(click.roots, 0, "N = {n}: {click:?}");
        assert_eq!(click.panels, vec![2, 0], "N = {n}: the delivery run, then one run that reads the new value: {click:?}");
        assert_eq!(*t.h.state().own, 1, "N = {n}: written once");
        let next = t.ran(|h| vec![h.step_now().frame]);
        assert_eq!((next.rounds, next.panels.clone()), (0, vec![0, 0]), "N = {n}: nothing is left to run: {next:?}");
    }
}
