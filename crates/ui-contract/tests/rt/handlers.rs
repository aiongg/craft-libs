//! Count trials of handlers (plan step 3): an input runs its handler with the app at event time, so a click whose
//! handler writes nothing read builds nothing, and a handler's write reruns exactly the readers of what it wrote. Each
//! trial runs with N = 20 and 600 components that read another value; relations only, no times.

use craft_behavior::Metrics;
use craft_keymap::{Binding, CommandDef, Keymap, Platform, Scope, Scopes};
use craft_ui_contract::contract::*;
use craft_ui_contract::runtime::commands::CommandBoard;
use craft_ui_contract::style::{ComponentStyle, FocusLook, StyleCx};
use craft_ui_contract::testing::Harness;
use craft_ui_rt::{Key, Mods, Sense, Vec2};

const SIZES: [usize; 2] = [20, 600];

/// The app: `a` is read by one component, `b` by `n`; `clicks` and `commands` are plain fields nothing reads.
struct App {
    a: Tracked<u32>,
    b: Tracked<u32>,
    n: usize,
    clicks: u32,
    commands: u32,
    /// The indexes a footer-like pick handler received.
    picks: Vec<usize>,
    /// The click handler writes `a`.
    writes_a: bool,
}

impl App {
    fn new(n: usize) -> App {
        App { a: Tracked::new(0), b: Tracked::new(0), n, clicks: 0, commands: 0, picks: Vec::new(), writes_a: false }
    }
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct PlainStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

/// A clickable square; with `instance`, a `ButtonInstance` resolves its activation at event time.
#[derive(Component)]
struct Square {
    #[common]
    common: Common,
    instance: bool,
}

/// A square that reads `value` in its run.
#[derive(Component)]
struct Reader<'a> {
    #[common]
    common: Common,
    #[key(skip)]
    value: &'a Tracked<u32>,
}

struct Shown {
    response: Response,
}

impl Outcome for Shown {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for Square {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Shown;

    fn style(cx: &StyleCx<'_>, _: SquareStyleKey) -> PlainStyle {
        PlainStyle { metrics: Metrics::new(), focus: cx.focus_look() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(24.0)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER | Sense::CLICK
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.instance {
            cx.button_instance();
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Shown {
        Shown { response: cx.response.clone() }
    }
}

impl Component for Reader<'_> {
    const ROLE: Role = Role::LABEL;
    type Style = PlainStyle;
    type Output = Shown;

    fn style(cx: &StyleCx<'_>, _: ReaderStyleKey) -> PlainStyle {
        PlainStyle { metrics: Metrics::new(), focus: cx.focus_look() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(24.0, 2.0)
    }

    fn update(&mut self, _: &mut Cx<'_, Self>) {
        let _ = **self.value;
    }

    fn finish(self, cx: Cx<'_, Self>) -> Shown {
        Shown { response: cx.response.clone() }
    }
}

fn click(act: &mut Act<'_, App>) {
    act.app.clicks += 1;
    if act.app.writes_a {
        *act.app.a += 1;
    }
}

/// The reader of `a`, as a view: a write of `a` restarts it alone.
#[derive(PartialEq)]
struct ReadsA;

impl View<App> for ReadsA {
    fn body(&self, app: &App, ui: &mut Ui) {
        Show::show(Reader { common: Common::new(), value: &app.a }.label("A".to_owned()), ui);
    }
}

/// One reader of `b`, as a view.
#[derive(PartialEq)]
struct ReadsB(usize);

impl View<App> for ReadsB {
    fn body(&self, app: &App, ui: &mut Ui) {
        Show::show(Reader { common: Common::new(), value: &app.b }.id_salt(self.0), ui);
    }
}

/// The event a footer-like container reports for the member that was clicked.
struct Pick(usize);

fn view(ui: &mut Ui<'_, '_>, app: &mut App) {
    let app: &App = app;
    Show::show(Square { common: Common::new(), instance: true }.label("Push".to_owned()).on_click(click), ui);
    Show::show(Square { common: Common::new(), instance: false }.label("Plain".to_owned()).on_click(click), ui);
    let mut owner = Common::new();
    owner.handlers().set(|act: &mut Act<'_, App>, pick: Pick| act.app.picks.push(pick.0));
    let owner = owner.handlers().clone();
    Show::show(Square { common: Common::new(), instance: true }.label("Member0".to_owned()).forward_click(&owner, |_| Pick(0)), ui);
    Show::show(Square { common: Common::new(), instance: true }.label("Member1".to_owned()).forward_click(&owner, |_| Pick(1)), ui);
    ui.view(app, ReadsA);
    for i in 0..app.n {
        ui.view(app, ReadsB(i));
    }
}

fn harness(n: usize, writes_a: bool) -> Harness<App> {
    let mut app = App::new(n);
    app.writes_a = writes_a;
    let mut h = Harness::new_ui_state(view, app);
    h.settle();
    h
}

#[test]
fn a_click_whose_handler_writes_nothing_read_builds_nothing() {
    for n in SIZES {
        let mut h = harness(n, false);
        let push = h.get_by_label("Push");
        h.press(&push);
        let pressed = h.last_report();
        h.release(&push);
        let released = h.last_report();
        assert_eq!(h.state().clicks, 1, "the handler ran once (n = {n})");
        for (what, r) in [("press", &pressed), ("click", &released)] {
            assert_eq!(
                (r.frame.restarts, r.frame.rounds, r.frame.runs),
                (0, 0, 0),
                "the {what} restarts no view and builds nothing (n = {n}): {r:?}"
            );
        }
    }
}

#[test]
fn a_release_that_is_no_click_builds_nothing_and_calls_no_handler() {
    for n in SIZES {
        let mut h = harness(n, true);
        let push = h.get_by_label("Push");
        // A press dragged off the button and released there.
        h.drag(&push, Vec2::new(200.0, 200.0));
        let released = h.last_report();
        assert_eq!(h.state().clicks, 0, "no click, no handler (n = {n})");
        let r = &released.frame;
        assert_eq!((r.restarts, r.rounds, r.runs), (0, 0, 0), "the release restarts no view and builds nothing (n = {n}): {released:?}");
    }
}

#[test]
fn a_handler_write_reruns_only_the_readers_of_what_it_wrote() {
    let mut runs = Vec::new();
    for n in SIZES {
        let mut h = harness(n, true);
        let push = h.get_by_label("Push");
        h.press(&push);
        h.release(&push);
        let released = h.last_report();
        assert_eq!((h.state().clicks, *h.state().a), (1, 1), "the handler ran and wrote `a` (n = {n})");
        assert_eq!(released.frame.rounds, 1, "the write takes one round (n = {n}): {released:?}");
        assert_eq!(released.frame.restarts, 1, "only the view that read `a` restarts (n = {n}): {released:?}");
        assert_eq!(released.frame.runs, 1, "only the reader of `a` runs (n = {n}): {released:?}");
        runs.push(released.frame.runs);
    }
    assert_eq!(runs[0], runs[1], "the readers of `b` do not change what a write of `a` runs");
}

#[test]
fn a_component_without_an_instance_calls_its_handler_after_its_run() {
    for n in SIZES {
        let mut h = harness(n, true);
        let plain = h.get_by_label("Plain");
        h.press(&plain);
        h.release(&plain);
        let released = h.last_report();
        assert_eq!((h.state().clicks, *h.state().a), (1, 1), "the handler ran after the run that resolved the click (n = {n})");
        // Round 1 runs the square (its queued release), round 2 the reader of what its handler wrote.
        assert_eq!(released.frame.rounds, 2, "the click and the handler's write take a round each (n = {n}): {released:?}");
        assert_eq!(released.frame.runs, 2, "the square and the reader of `a` run (n = {n}): {released:?}");
        assert_eq!(released.frame.restarts, 1, "the view that read `a` restarts alone (n = {n}): {released:?}");
    }
}

#[test]
fn a_key_command_reaches_the_app_scope_with_the_app_at_event_time() {
    for n in SIZES {
        let def = CommandDef::new("app.count", "Count", Scope::app()).with_default(Binding::parse("Ctrl+G").expect("a valid binding"));
        let board = CommandBoard::new(Keymap::new(vec![def], Scopes::new(), Platform::Linux));
        board.on_app(|_, act: &mut Act<'_, App>| act.app.commands += 1);
        let mut h = Harness::builder().with_commands(board).build_ui_state(view, App::new(n));
        h.settle();
        h.key(Key::G, Mods::CTRL);
        assert_eq!(h.state().commands, 1, "the app scope's handler ran with the app (n = {n})");
        let report = h.last_report();
        let r = &report.frame;
        assert_eq!((r.restarts, r.rounds, r.runs), (0, 0, 0), "a command that writes nothing read builds nothing (n = {n}): {report:?}");
    }
}

#[test]
fn a_click_on_a_member_runs_the_containers_pick_handler_at_event_time() {
    for n in SIZES {
        let mut h = harness(n, false);
        let member = h.get_by_label("Member1");
        h.press(&member);
        h.release(&member);
        let released = h.last_report();
        assert_eq!(h.state().picks, vec![1], "the handler ran once with the member's index (n = {n})");
        let r = &released.frame;
        assert_eq!((r.restarts, r.rounds, r.runs), (0, 0, 0), "the pick restarts no view and builds nothing (n = {n}): {released:?}");
    }
}
