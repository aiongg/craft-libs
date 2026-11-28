//! Count trials of a collection on the model (api-redesign 2.4, 3.3): its keys, `selected` test and `row` closure
//! read the lent app; each band row is a view keyed by its key. A select restarts the two rows whose selected or lead
//! fact flipped and runs no list content; a key added above the rows builds that row alone; scrolling builds only the
//! rows that enter the band. Each trial runs at N = 20 and 600 rows; relations only, no times.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use craft_behavior::{DisplayOrder, ItemSource, Selection, SelectionChange, SpanLayout};
use craft_ui::contract::{
    Act, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, ItemOutput, ListModel, NoValue,
    Outcome, Response, Role, RowUi, SelectMode, ShowCollection as _, Sizing, Tracked, Ui,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::Harness;
use craft_ui_platform_headless::Input;
use craft_ui_rt::{FrameReport, Pos2, Rect, Vec2};
use craft_ui_test_kit::contract::PlainStyle;

const SIZES: [usize; 2] = [20, 600];
const ROW_H: f32 = 20.0;

/// The keys in display order, compared by value: an equal order marks nothing.
#[derive(PartialEq)]
struct Keys(Vec<usize>);

impl DisplayOrder<usize> for Keys {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        self.0[at]
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        self.0.iter().position(|held| held == key)
    }
}

impl ItemSource<usize> for Keys {}

#[derive(Clone, Debug, PartialEq)]
enum Never {}

struct RowOut {
    response: Response,
}

impl Outcome for RowOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<Never> for RowOut {
    fn into_event(self) -> Option<Never> {
        None
    }
}

#[derive(craft_ui::contract::Component)]
struct Row {
    #[common]
    common: Common,
}

impl Component for Row {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: RowStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(10.0, ROW_H))
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone() }
    }
}

#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct ModelList {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    #[key(skip)]
    model: ListModel<usize>,
}

impl Component for ModelList {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Never>;

    fn style(_: &StyleCx<'_>, _: ModelListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for ModelList {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Never;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn model(&self) -> Option<&ListModel<usize>> {
        Some(&self.model)
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

/// The app: the key order and the selection the list reads, and what its rows did.
struct App {
    order: Tracked<Vec<usize>>,
    selected: Tracked<Vec<usize>>,
    /// The keys the `row` closure ran for, in order.
    built: RefCell<Vec<usize>>,
    rect: Cell<Rect>,
}

fn apply(selected: &mut Vec<usize>, change: SelectionChange<usize>) {
    match change {
        SelectionChange::Set(keys) => *selected = keys,
        SelectionChange::Toggle(key) => match selected.iter().position(|held| *held == key) {
            Some(at) => {
                selected.remove(at);
            }
            None => selected.push(key),
        },
        SelectionChange::Clear => selected.clear(),
        _ => unreachable!("a list of rows makes no cell change"),
    }
}

fn app_ui(ui: &mut Ui<'_, '_>, app: &mut App) {
    let app: &App = app;
    let mut list = ModelList {
        common: Common::new(),
        props: ContainerProps::new().sizing(Sizing::Fill),
        items: CollectionProps::new().select(SelectMode::Multi),
        model: ListModel::default(),
    };
    list.model.keys(|app: &App| Arc::new(Keys(app.order.to_vec())));
    list.model.selected(|app: &App, key: &usize| app.selected.contains(key));
    list.model.row(|app: &App, row: &mut RowUi<'_, '_, '_, usize>| {
        app.built.borrow_mut().push(*row.key());
        let _ = row.show(Row { common: Common::new() });
    });
    list.common.handlers().set(|act: &mut Act<'_, App>, event: CollectionEvent<usize, Never>| {
        if let CollectionEvent::Selection { change, .. } = event {
            apply(&mut act.app.selected, change);
        }
    });
    let out = list.show_model(ui, app);
    app.rect.set(out.response.rect);
}

fn harness(n: usize, view: Vec2) -> Harness<App> {
    let app = App {
        order: Tracked::new((0..n).collect()),
        selected: Tracked::new(Vec::new()),
        built: RefCell::new(Vec::new()),
        rect: Cell::new(Rect::NOTHING),
    };
    let mut h = Harness::builder().with_size(view).build_ui_state(app_ui, app);
    h.run();
    h
}

/// The window position of the row at `at`'s centre while the list is scrolled to its top.
fn row_center(h: &Harness<App>, at: usize) -> Pos2 {
    let rect = h.state().rect.get();
    Pos2::new(rect.center().x, rect.min.y + ROW_H * (at as f32 + 0.5))
}

/// The report of the press on row `at` (the pick resolves at the press) and the keys the rows built in it; the release
/// follows.
fn press(h: &mut Harness<App>, at: usize) -> (FrameReport, Vec<usize>) {
    let pos = row_center(h, at);
    h.send(Input::mouse_move(pos));
    h.state().built.borrow_mut().clear();
    h.send(Input::mouse_down(pos));
    let report = h.last_report().frame;
    let built = std::mem::take(&mut *h.state().built.borrow_mut());
    h.send(Input::mouse_up(pos));
    (report, built)
}

#[test]
fn a_select_restarts_the_two_rows_that_flip_and_runs_no_list_content() {
    for n in SIZES {
        let mut h = harness(n, Vec2::new(300.0, 300.0));
        press(&mut h, 3);
        assert_eq!(*h.state().selected, vec![3], "the press selects row 3 (n = {n})");
        let (moved, mut built) = press(&mut h, 5);
        assert_eq!(*h.state().selected, vec![5], "the press on row 5 narrows the selection to it (n = {n})");
        built.sort_unstable();
        assert_eq!(built, vec![3, 5], "the row closure runs for row 3 (deselected, lead gone) and row 5 alone (n = {n}): {moved:?}");
        assert_eq!(moved.restarts, 2, "the two row views restart alone (n = {n}): {moved:?}");
        assert_eq!(moved.band_rows, 0, "the list's content does not run (n = {n}): {moved:?}");
        assert!(moved.memo_evals <= 30, "at most the band's row memos are evaluated, whatever n is (n = {n}): {moved:?}");
    }
}

#[test]
fn a_key_added_above_the_rows_builds_that_row_alone() {
    for n in SIZES {
        let mut h = harness(n, Vec2::new(300.0, 300.0));
        h.state().built.borrow_mut().clear();
        h.state_mut_quiet().order.insert(0, 10_000);
        let report = h.step_now().frame;
        let built = std::mem::take(&mut *h.state().built.borrow_mut());
        assert_eq!(built, vec![10_000], "only the new row is built; the rows below it move (n = {n}): {report:?}");
        assert!(report.band_rows <= 30, "the reconcile visits at most the band (n = {n}): {report:?}");
    }
}

#[test]
fn scrolling_builds_one_row_per_row_scrolled_and_runs_no_kept_row() {
    let mut per_size = Vec::new();
    for n in SIZES {
        // A short view, so the band at the top holds fewer than 20 rows.
        let mut h = harness(n, Vec2::new(300.0, 100.0));
        let first: Vec<usize> = (0..n).collect();
        let at = row_center(&h, 1);
        h.state().built.borrow_mut().clear();
        let steps = 6;
        let mut restarts = 0;
        for _ in 0..steps {
            h.send(Input::Wheel { pos: at, delta: Vec2::new(0.0, -ROW_H), mods: craft_ui_rt::Mods::NONE });
            restarts += h.last_report().frame.restarts;
            h.run();
        }
        let built = std::mem::take(&mut *h.state().built.borrow_mut());
        let mut distinct = built.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), built.len(), "no row is built twice (n = {n}): {built:?}");
        assert!(!built.is_empty() && built.len() <= steps, "a row scrolled brings at most one new row into the band (n = {n}): {built:?}");
        assert!(built.iter().all(|key| first.contains(key) && *key > 3), "only rows below the first band are built (n = {n}): {built:?}");
        assert_eq!(restarts, 0, "the kept rows move without a run (n = {n})");
        per_size.push(built);
    }
    assert_eq!(per_size[0], per_size[1], "the same rows enter the band at 20 and 600 rows");
}
