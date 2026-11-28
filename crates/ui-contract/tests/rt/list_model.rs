//! Count trials of a collection on the model (api-redesign 2.4, 3.3): its keys, `selected` test and `row` closure
//! read the lent app; each band row is a view keyed by its key. A select restarts the two rows whose selected or lead
//! fact flipped and runs no list content; a key added above the rows builds that row alone; scrolling builds only the
//! rows that enter the band. Keys, toggle presses and releases resolve at event time and reach `on_event` with the
//! app: an arrow restarts the two rows that flip, a toggle press calls the handler once, a plain press on a selected
//! row narrows the selection on its release. A toggle write restarts only that row (the rows read their cells through
//! `ListModel::toggled`); a row's item output reaches `on_event` from the row alone (a disclosure click is one `Open`);
//! a press a row's part claims picks nothing, and only a plain press on a part that picks its item does. A focus move
//! reaches `on_event` as `Focus` from the list's instance, so the first press on an unfocused list runs no list content;
//! a press a part claims focuses the list. Enter in the rename editor ends the rename at event time: one `Rename`
//! commit, and the renamed row runs once. A list sized to its rows in a footer its container measures is measured with
//! its new order when the order changes. Each trial runs at N = 20 and 600 rows; relations only, no times.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use craft_behavior::{ColumnKey, ColumnWidth, EditEvent, ItemSource, PartKey, PressPhase, Selection, SelectionChange, SpanLayout};
use craft_theme::Stateful;
use craft_ui::contract::{
    Act, Bind, Collection, CollectionEvent, CollectionProps, CollectionResponse, ColumnKind, ColumnSpec, Common, Component, ContainerProps, Cx,
    EditResponse, ItemOutput, ListModel, NoValue, OpenChange, Outcome, PaintUi, PartsCx, Pointer as _, Reader, Response, Role, RowUi, SelectMode,
    Show, ShowCollection as _, Sizing, Styled as _, ToggleColumn, Tracked, Ui, View,
};
use craft_ui::primitives::{RectSide, RuleKind};
use craft_ui::style::{Flags, StyleCx};
use craft_ui::testing::Harness;
use craft_ui_platform_headless::Input;
use craft_ui_rt::{FrameReport, Key, Mods, Pos2, Rect, Sense, Vec2};
use craft_ui_test_kit::contract::PlainStyle;

use crate::skeleton::Footed;

const SIZES: [usize; 2] = [20, 600];
const ROW_H: f32 = 20.0;
const COL: f32 = 100.0;
const NAME: ColumnKey = ColumnKey::new("name");
const EYE: ColumnKey = ColumnKey::new("eye");
/// A row's parts, at its end edge: a disclosure, a badge with its own click, and a thumbnail that picks its row.
const DISCLOSE: PartKey = PartKey::new("disclose");
const BADGE: PartKey = PartKey::new("badge");
const THUMB: PartKey = PartKey::new("thumb");
const PART_W: f32 = 20.0;

/// What a row's parts report.
#[derive(Clone, Debug, PartialEq)]
enum RowEv {
    Badge,
    Thumb,
}

struct RowOut {
    response: Response,
    open: Option<OpenChange<()>>,
    event: Option<RowEv>,
}

impl Outcome for RowOut {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<RowEv> for RowOut {
    fn into_event(self) -> Option<RowEv> {
        self.event
    }

    fn open_request(&self) -> Option<OpenChange<()>> {
        self.open.clone()
    }
}

#[derive(craft_ui::contract::Component)]
struct Row {
    #[common]
    common: Common,
    /// The row declares its parts.
    parts: bool,
    /// The row paints a mark across its middle while `STRIPED` and a rule under it unless `UNDIVIDED`.
    marks: bool,
}

impl Component for Row {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: RowStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(10.0, ROW_H))
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if !self.parts {
            return;
        }
        let at = |from_end: f32| Rect::from_min_size(Pos2::new(rect.max.x - PART_W * from_end, rect.min.y), Vec2::new(PART_W, rect.height()));
        cx.part(DISCLOSE, at(3.0)).sense(Sense::CLICK);
        cx.part(BADGE, at(2.0)).sense(Sense::CLICK);
        cx.part(THUMB, at(1.0)).sense(Sense::CLICK | Sense::PICKS_ITEM).claims(craft_behavior::ModClaims::NONE.with(Mods::ALT));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if !self.marks {
            return;
        }
        // The flags resolved as looks: a read of the state set would read the pointer too.
        let draw = ui.draw();
        if cx.resolve(&Stateful::new(0.0_f32).when(Flags::STRIPED, 1.0)) > 0.5 {
            draw.rule(RuleKind::Divider, cx.rect.left_center(), cx.rect.right_center());
        }
        if cx.resolve(&Stateful::new(1.0_f32).when(Flags::UNDIVIDED, 0.0)) > 0.5 {
            draw.edge_rule(RuleKind::Divider, cx.rect, RectSide::Bottom);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        let clicked = |part: PartKey| self.parts && matches!(cx.part(part).press.phase, PressPhase::Release { click: true, .. });
        let event = if clicked(BADGE) { Some(RowEv::Badge) } else { clicked(THUMB).then_some(RowEv::Thumb) };
        RowOut { response: cx.response.clone(), open: clicked(DISCLOSE).then(|| OpenChange::new((), true)), event }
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
    type Output = CollectionResponse<usize, RowEv>;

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
    type ItemEvent = RowEv;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn model(&self) -> Option<&ListModel<usize>> {
        Some(&self.model)
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }

    fn rename_editor(&mut self, ui: &mut Ui, draft: Bind<'_, String>, label: Rect, _: &str) -> Option<EditResponse<String>> {
        Some(Show::show_at(crate::text_field::TextField::new(draft).renames(), ui, label))
    }
}

/// The app: the key order and the selection the list reads, and what its rows did.
struct App {
    order: Tracked<Vec<usize>>,
    selected: Tracked<Vec<usize>>,
    /// The keys the `row` closure ran for, in order.
    built: RefCell<Vec<usize>>,
    /// How many times the `keys` closure ran.
    orders: Cell<u32>,
    rect: Cell<Rect>,
    props: CollectionProps,
    /// The events the `on_event` handler got, by kind.
    calls: RefCell<Vec<&'static str>>,
    /// Each row's eye cell (by key), which `toggled` reads and the handler writes.
    eyes: Tracked<Vec<bool>>,
    /// The rows declare their parts.
    parts: bool,
    /// The rows paint their stripe and divider marks.
    marks: bool,
    /// Each row's name (by key), which the row closure reads and a rename commit writes.
    names: Vec<Tracked<String>>,
    /// The keys whose rows read `RowUi::first`, as a group head under a rule does, and what they read.
    heads: Vec<usize>,
    firsts: RefCell<Vec<(usize, bool)>>,
}

fn kind(event: &CollectionEvent<usize, RowEv>) -> &'static str {
    match event {
        CollectionEvent::Selection { .. } => "selection",
        CollectionEvent::Picked { .. } => "picked",
        CollectionEvent::LeadMoved { .. } => "lead",
        CollectionEvent::Rested(_) => "rested",
        CollectionEvent::Toggle(_) => "toggle",
        CollectionEvent::Delete(_) => "delete",
        CollectionEvent::Activate(_) => "activate",
        CollectionEvent::Open(_) => "open",
        CollectionEvent::Item(..) => "item",
        CollectionEvent::Focus(true) => "focus",
        CollectionEvent::Focus(false) => "blur",
        CollectionEvent::Rename(EditEvent::Begin { .. }) => "rename-begin",
        CollectionEvent::Rename(EditEvent::Commit { .. }) => "rename-commit",
        CollectionEvent::Rename(EditEvent::Cancel { .. }) => "rename-cancel",
        _ => "other",
    }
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
    show_list(ui, app, Sizing::Fill);
}

/// Shows the list with `sizing` and keeps its rect.
fn show_list(ui: &mut Ui<'_, '_>, app: &App, sizing: Sizing) {
    let mut list =
        ModelList { common: Common::new(), props: ContainerProps::new().sizing(sizing), items: app.props.clone(), model: ListModel::default() };
    list.model.keys((), |app: &App, _: &()| {
        app.orders.set(app.orders.get() + 1);
        Arc::new(app.order.to_vec())
    });
    list.model.selected(|app: &App, key: &usize, _: &mut Reader<'_>| app.selected.contains(key));
    list.model.toggled(|app: &App, key: &usize, _: &ColumnKey| app.eyes[*key]);
    list.model.text(|app: &App, key: &usize| app.names.get(*key).map(|name| String::clone(&**name)));
    list.model.row(|app: &App, row: &mut RowUi<'_, '_, '_, usize>| {
        app.built.borrow_mut().push(*row.key());
        let _ = app.names.get(*row.key()).map(|name| name.len());
        if app.heads.contains(row.key()) {
            let first = row.first();
            app.firsts.borrow_mut().push((*row.key(), first));
        }
        let _ = row.show(Row { common: Common::new(), parts: app.parts, marks: app.marks });
    });
    list.common.handlers().set(|act: &mut Act<'_, App>, event: CollectionEvent<usize, RowEv>| {
        act.app.calls.borrow_mut().push(kind(&event));
        match event {
            CollectionEvent::Selection { change, .. } => apply(&mut act.app.selected, change),
            CollectionEvent::Toggle(EditEvent::Set { after, .. }) if act.app.parts => act.app.eyes[after.key] = after.on,
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => *act.app.names[after.key] = after.name,
            _ => {}
        }
    });
    let out = list.show_model(ui, app);
    app.rect.set(out.response.rect);
}

fn harness(n: usize, view: Vec2) -> Harness<App> {
    harness_with(n, view, CollectionProps::new().select(SelectMode::Multi))
}

fn harness_with(n: usize, view: Vec2, props: CollectionProps) -> Harness<App> {
    harness_of(n, view, props, false)
}

/// A list whose rows declare their parts and whose toggle handler writes the eye cells.
fn harness_of(n: usize, view: Vec2, props: CollectionProps, parts: bool) -> Harness<App> {
    let mut h = Harness::builder().with_size(view).build_ui_state(app_ui, app_of(n, props, parts));
    h.run();
    h
}

/// The app of a list of `n` rows.
fn app_of(n: usize, props: CollectionProps, parts: bool) -> App {
    App {
        order: Tracked::new((0..n).collect()),
        selected: Tracked::new(Vec::new()),
        built: RefCell::new(Vec::new()),
        orders: Cell::new(0),
        rect: Cell::new(Rect::NOTHING),
        props,
        calls: RefCell::new(Vec::new()),
        eyes: Tracked::new(vec![false; n]),
        parts,
        marks: false,
        names: (0..n).map(|_| Tracked::new(String::new())).collect(),
        heads: Vec::new(),
        firsts: RefCell::new(Vec::new()),
    }
}

/// The window position of the row at `at`'s centre while the list is scrolled to its top.
fn row_center(h: &Harness<App>, at: usize) -> Pos2 {
    let rect = h.state().rect.get();
    Pos2::new(rect.center().x, rect.min.y + ROW_H * (at as f32 + 0.5))
}

/// The report of the press on row `at` and the keys the rows built in it; the release follows.
fn press(h: &mut Harness<App>, at: usize) -> (FrameReport, Vec<usize>) {
    press_at(h, row_center(h, at))
}

/// [`press`] at the window position `pos`.
fn press_at(h: &mut Harness<App>, pos: Pos2) -> (FrameReport, Vec<usize>) {
    h.send(Input::mouse_move(pos));
    h.state().built.borrow_mut().clear();
    h.send(Input::mouse_down(pos));
    let report = h.last_report().frame;
    let built = std::mem::take(&mut *h.state().built.borrow_mut());
    h.send(Input::mouse_up(pos));
    (report, built)
}

/// The report of the press of `key` (it resolves at the press) and the keys the rows built in it; the release follows.
fn key(h: &mut Harness<App>, key: Key) -> (FrameReport, Vec<usize>) {
    let [down, up] = Input::key_press(key, Mods::NONE);
    h.state().built.borrow_mut().clear();
    h.state().calls.borrow_mut().clear();
    h.send(down);
    let report = h.last_report().frame;
    let built = std::mem::take(&mut *h.state().built.borrow_mut());
    h.send(up);
    (report, built)
}

#[test]
fn a_select_runs_no_row_and_updates_the_access_of_the_two_rows_that_flip() {
    let mut memos = Vec::new();
    for n in SIZES {
        // A view of 8 rows: the band holds fewer than 20 rows, so it is the same at both sizes.
        let mut h = harness(n, Vec2::new(300.0, 160.0));
        press(&mut h, 3);
        assert_eq!(*h.state().selected, vec![3], "the press selects row 3 (n = {n})");
        let (moved, built) = press(&mut h, 5);
        assert_eq!(*h.state().selected, vec![5], "the click on row 5 narrows the selection to it (n = {n})");
        // The rows' selected and lead facts are paint facts: the press moves the lead from row 3 to row 5, which runs
        // no row and builds those two rows' access nodes again from what is kept.
        assert!(built.is_empty(), "the press runs no row closure (n = {n}): {built:?} {moved:?}");
        assert_eq!((moved.restarts, moved.runs), (0, 0), "no row view restarts (n = {n}): {moved:?}");
        assert_eq!(moved.access_rebuilds, 2, "the access of rows 3 and 5 follows their lead (n = {n}): {moved:?}");
        assert_eq!(moved.band_rows, 0, "the list's content does not run (n = {n}): {moved:?}");
        assert!(moved.memo_evals > 0 && moved.memo_evals <= 20, "the press evaluates the band's row memos, no more (n = {n}): {moved:?}");
        memos.push(moved.memo_evals);
    }
    assert_eq!(memos[0], memos[1], "the memos a select evaluates do not grow with the rows");
}

#[test]
fn a_key_added_above_the_rows_builds_that_row_alone() {
    for n in SIZES {
        let mut h = harness(n, Vec2::new(300.0, 300.0));
        h.state().built.borrow_mut().clear();
        h.state().orders.set(0);
        h.state_mut_quiet().order.insert(0, 10_000);
        let report = h.step_now().frame;
        let built = std::mem::take(&mut *h.state().built.borrow_mut());
        assert_eq!(built, vec![10_000], "only the new row is built; the rows below it move (n = {n}): {report:?}");
        // The write evaluates the order memo at the settle; the list's run it marks takes that order, with equal deps.
        assert_eq!(h.state().orders.get(), 1, "the insertion takes the keys once (n = {n})");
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
        // The list on the model is a restart root: a wheel step that moves its band restarts the list alone, and its
        // kept rows move without a run (`built` above).
        assert!(restarts <= steps as u32, "only the list restarts, at most once per wheel step (n = {n}): {restarts}");
        per_size.push(built);
    }
    assert_eq!(per_size[0], per_size[1], "the same rows enter the band at 20 and 600 rows");
}

#[test]
fn an_arrow_key_runs_no_row_and_updates_the_access_of_the_two_rows_that_flip() {
    for n in SIZES {
        let mut h = harness(n, Vec2::new(300.0, 160.0));
        press(&mut h, 3);
        assert_eq!(*h.state().selected, vec![3], "the press selects row 3 and focuses the list (n = {n})");
        let (moved, built) = key(&mut h, Key::Down);
        assert_eq!(*h.state().selected, vec![4], "the arrow moves the lead and the selection to row 4 (n = {n})");
        assert!(built.is_empty(), "the arrow runs no row closure (n = {n}): {built:?} {moved:?}");
        assert_eq!((moved.restarts, moved.runs), (0, 0), "no row view restarts (n = {n}): {moved:?}");
        assert_eq!(moved.access_rebuilds, 2, "the access of rows 3 and 4 follows their selection and lead (n = {n}): {moved:?}");
        assert_eq!(moved.band_rows, 0, "the list's content does not run (n = {n}): {moved:?}");
    }
}

#[test]
fn delete_reaches_on_event_once() {
    for n in SIZES {
        let mut h = harness_with(n, Vec2::new(300.0, 160.0), CollectionProps::new().select(SelectMode::Multi).deletable(true));
        press(&mut h, 2);
        let (report, _) = key(&mut h, Key::Delete);
        let calls = h.state().calls.borrow().clone();
        assert_eq!(calls, vec!["delete"], "Delete calls the handler once (n = {n})");
        assert_eq!(report.band_rows, 0, "the list's content does not run (n = {n}): {report:?}");
    }
}

#[test]
fn a_toggle_press_calls_the_handler_once_and_runs_no_list_content() {
    let columns = vec![
        ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
        ColumnSpec::new(EYE, "Eye", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(ToggleColumn::default())),
    ];
    for n in SIZES {
        let props = CollectionProps::new().select(SelectMode::Multi).columns(columns.clone());
        let mut h = harness_with(n, Vec2::new(300.0, 160.0), props);
        let rect = h.state().rect.get();
        let cell = Pos2::new(rect.min.x + COL * 1.5, row_center(&h, 2).y);
        // A press on the list first: it focuses the list, which runs it once (its focus look).
        let name = Pos2::new(rect.min.x + COL * 0.5, row_center(&h, 0).y);
        press_at(&mut h, name);
        let before = h.state().selected.to_vec();
        h.state().calls.borrow_mut().clear();
        let (report, built) = press_at(&mut h, cell);
        let calls = h.state().calls.borrow().clone();
        assert_eq!(calls, vec!["toggle"], "the press on the eye calls the handler once, with the toggle (n = {n})");
        assert!(built.is_empty(), "no row runs: the handler wrote nothing (n = {n}): {report:?}");
        assert_eq!(report.band_rows, 0, "the list's content does not run (n = {n}): {report:?}");
        assert_eq!(*h.state().selected, before, "a toggle press picks nothing (n = {n})");
    }
}

#[test]
fn a_plain_press_on_a_selected_row_narrows_the_selection_on_release() {
    for n in SIZES {
        let mut h = harness(n, Vec2::new(300.0, 160.0));
        press(&mut h, 3);
        let five = row_center(&h, 5);
        h.send(Input::mouse_move(five));
        let cmd = craft_ui_platform_headless::Contact::MOUSE.with_mods(Mods::CMD);
        h.send(Input::pointer(cmd, craft_ui_rt::PointerPhase::Down, five));
        h.send(Input::pointer(cmd, craft_ui_rt::PointerPhase::Up, five));
        assert_eq!(*h.state().selected, vec![3, 5], "Cmd+click adds row 5 (n = {n})");
        // Row 3, not row 5 again: a second press on row 5 would be a double click.
        let three = row_center(&h, 3);
        h.send(Input::mouse_move(three));
        h.send(Input::mouse_down(three));
        assert_eq!(*h.state().selected, vec![3, 5], "the press on a selected row leaves the selection whole (n = {n})");
        h.send(Input::mouse_up(three));
        assert_eq!(*h.state().selected, vec![3], "its release as a click narrows the selection to the row (n = {n})");
    }
}

#[test]
fn a_press_on_an_unselected_row_picks_it_at_the_release_and_a_drag_from_it_picks_nothing() {
    for n in SIZES {
        let mut h = harness(n, Vec2::new(300.0, 160.0));
        press(&mut h, 3);
        let five = row_center(&h, 5);
        h.send(Input::mouse_move(five));
        h.send(Input::mouse_down(five));
        assert_eq!(*h.state().selected, vec![3], "the press on row 5 leaves the selection as it was (n = {n})");
        h.send(Input::mouse_up(five));
        assert_eq!(*h.state().selected, vec![5], "its release as a click picks row 5 (n = {n})");
        let two = row_center(&h, 2);
        h.drag_at(two, Vec2::new(0.0, 40.0));
        assert_eq!(*h.state().selected, vec![5], "a drag from row 2 picks nothing (n = {n})");
    }
}

/// The window position of the centre of `part` (the `from_end`th part from the row's end) in row `at`.
fn part_center(h: &Harness<App>, at: usize, from_end: f32) -> Pos2 {
    let rect = h.state().rect.get();
    Pos2::new(rect.max.x - PART_W * (from_end - 0.5), row_center(h, at).y)
}

/// A click at `pos` with `mods` held: the reports of its press and its release, and the keys the rows built in both.
fn click(h: &mut Harness<App>, pos: Pos2, mods: Mods) -> ([FrameReport; 2], Vec<usize>) {
    h.send(Input::mouse_move(pos));
    h.state().built.borrow_mut().clear();
    h.state().calls.borrow_mut().clear();
    let contact = craft_ui_platform_headless::Contact::MOUSE.with_mods(mods);
    h.send(Input::pointer(contact, craft_ui_rt::PointerPhase::Down, pos));
    let down = h.last_report().frame;
    h.send(Input::pointer(contact, craft_ui_rt::PointerPhase::Up, pos));
    let up = h.last_report().frame;
    ([down, up], std::mem::take(&mut *h.state().built.borrow_mut()))
}

fn count(h: &Harness<App>, kind: &str) -> usize {
    h.state().calls.borrow().iter().filter(|held| **held == kind).count()
}

#[test]
fn a_toggle_write_restarts_only_that_row_and_runs_no_list_content() {
    let columns = vec![
        ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
        ColumnSpec::new(EYE, "Eye", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(ToggleColumn::default())),
    ];
    for n in SIZES {
        let props = CollectionProps::new().select(SelectMode::Multi).columns(columns.clone());
        let mut h = harness_of(n, Vec2::new(300.0, 160.0), props, true);
        let rect = h.state().rect.get();
        // The column header takes the first row's place: row `at` lies at `row_center(at + 1)`.
        let name = Pos2::new(rect.min.x + COL * 0.5, row_center(&h, 1).y);
        click(&mut h, name, Mods::NONE);
        let cell = Pos2::new(rect.min.x + COL * 1.5, row_center(&h, 3).y);
        let (reports, built) = click(&mut h, cell, Mods::NONE);
        assert!(h.state().eyes[2], "the press turns row 2's eye on (n = {n})");
        assert_eq!(count(&h, "toggle"), 1, "the handler gets the toggle once (n = {n})");
        assert_eq!(built, vec![2], "only the toggled row runs (n = {n}): {reports:?}");
        assert!(reports.iter().all(|report| report.band_rows == 0), "the list's content does not run (n = {n}): {reports:?}");
    }
}

#[test]
fn a_disclosure_click_reaches_on_event_open_once_and_runs_no_list_content() {
    for n in SIZES {
        let mut h = harness_of(n, Vec2::new(300.0, 160.0), CollectionProps::new().select(SelectMode::Multi), true);
        let (reports, _) = {
            let at = part_center(&h, 2, 3.0);
            click(&mut h, at, Mods::NONE)
        };
        assert_eq!(count(&h, "open"), 1, "the disclosure click reaches on_event as one Open (n = {n}): {:?}", h.state().calls);
        assert!(h.state().selected.is_empty(), "the disclosure's press picks nothing (n = {n})");
        assert!(reports.iter().all(|report| report.band_rows == 0), "the list's content does not run (n = {n}): {reports:?}");
    }
}

#[test]
fn a_press_a_part_claims_picks_nothing_and_runs_its_handler_once() {
    for n in SIZES {
        let mut h = harness_of(n, Vec2::new(300.0, 160.0), CollectionProps::new().select(SelectMode::Multi), true);
        {
            let at = row_center(&h, 1);
            click(&mut h, at, Mods::NONE)
        };
        assert_eq!(*h.state().selected, vec![1], "a press on row 1's own area picks it (n = {n})");
        let (reports, _) = {
            let at = part_center(&h, 3, 2.0);
            click(&mut h, at, Mods::NONE)
        };
        assert_eq!(*h.state().selected, vec![1], "the badge claims its press: no pick (n = {n})");
        assert_eq!(count(&h, "item"), 1, "the badge's click reaches on_event once (n = {n}): {:?}", h.state().calls);
        assert!(reports.iter().all(|report| report.band_rows == 0), "the list's content does not run (n = {n}): {reports:?}");
        {
            let at = part_center(&h, 4, 1.0);
            click(&mut h, at, Mods::NONE)
        };
        assert_eq!(*h.state().selected, vec![4], "a plain press on a thumbnail is a press on its row (n = {n})");
        assert_eq!(count(&h, "item"), 1, "and the thumbnail reports its click once (n = {n}): {:?}", h.state().calls);
        {
            let at = part_center(&h, 6, 1.0);
            click(&mut h, at, Mods::ALT)
        };
        assert_eq!(*h.state().selected, vec![4], "the thumbnail claims a modified press: no pick (n = {n})");
        assert_eq!(count(&h, "item"), 1, "and reports its click once (n = {n}): {:?}", h.state().calls);
    }
}

#[test]
fn the_first_press_on_an_unfocused_list_reports_focus_once_and_runs_no_list_content() {
    for n in SIZES {
        let mut h = harness(n, Vec2::new(300.0, 160.0));
        let (reports, built) = {
            let at = row_center(&h, 3);
            click(&mut h, at, Mods::NONE)
        };
        assert_eq!(*h.state().selected, vec![3], "the press picks row 3 (n = {n})");
        assert_eq!(count(&h, "focus"), 1, "the list reports its focus once (n = {n}): {:?}", h.state().calls);
        assert!(reports.iter().all(|report| report.band_rows == 0), "the list's content does not run (n = {n}): {reports:?}");
        assert!(built.iter().all(|key| *key == 3), "only the picked row runs (n = {n}): {built:?}");
    }
}

#[test]
fn a_press_a_part_claims_focuses_the_list() {
    for n in SIZES {
        let mut h = harness_of(n, Vec2::new(300.0, 160.0), CollectionProps::new().select(SelectMode::Multi), true);
        let (reports, _) = {
            let at = part_center(&h, 3, 2.0);
            click(&mut h, at, Mods::NONE)
        };
        assert!(h.state().selected.is_empty(), "the badge claims its press: no pick (n = {n})");
        assert_eq!(count(&h, "item"), 1, "the badge's click reaches on_event once (n = {n}): {:?}", h.state().calls);
        assert_eq!(count(&h, "focus"), 1, "the claimed press focuses the list (n = {n}): {:?}", h.state().calls);
        assert!(reports.iter().all(|report| report.band_rows == 0), "the list's content does not run (n = {n}): {reports:?}");
    }
}

#[test]
fn a_rename_commit_reaches_on_event_once_and_runs_the_renamed_row_once() {
    for n in SIZES {
        let props = CollectionProps::new().select(SelectMode::Multi).rename(true);
        let mut h = harness_with(n, Vec2::new(300.0, 160.0), props);
        press(&mut h, 2);
        for input in Input::key_press(Key::F2, Mods::NONE) {
            h.send(input);
        }
        h.run();
        assert_eq!(count(&h, "rename-begin"), 1, "F2 opens the rename of the lead (n = {n}): {:?}", h.state().calls);
        h.send(Input::Text("x".to_owned()));
        h.state().built.borrow_mut().clear();
        h.state().calls.borrow_mut().clear();
        let [down, up] = Input::key_press(Key::Enter, Mods::NONE);
        h.send(down);
        let report = h.last_report().frame;
        h.send(up);
        let built = std::mem::take(&mut *h.state().built.borrow_mut());
        assert_eq!(count(&h, "rename-commit"), 1, "Enter commits the rename once (n = {n}): {:?}", h.state().calls);
        assert_eq!(*h.state().names[2], "x", "the handler applies the typed name (n = {n})");
        assert_eq!(built, vec![2], "the renamed row runs once (n = {n}): {report:?}");
    }
}

/// The list sized to its rows in the footer of a container, in a view: the container measures the footer, so the
/// footer is as tall as the list measured.
#[derive(PartialEq)]
struct FootedList;

impl View<App> for FootedList {
    fn body(&self, app: &App, ui: &mut Ui) {
        let _ = Footed::new(0, |ui| show_list(ui, app, Sizing::FillWidth)).show(ui, |_| {});
    }
}

#[test]
fn a_content_sized_list_whose_order_changes_is_measured_with_the_new_order() {
    for n in SIZES {
        // The first build measured the list before its node existed; the window holds the list with a row added.
        let view = Vec2::new(300.0, ROW_H * (n as f32 + 1.0) + 200.0);
        let app = app_of(n, CollectionProps::new().select(SelectMode::Multi), false);
        let mut h = Harness::builder().with_size(view).build_ui_state(
            |ui: &mut Ui<'_, '_>, app: &mut App| {
                let app: &App = app;
                ui.view(app, FootedList);
            },
            app,
        );
        h.run();
        let before = h.state().rect.get();
        h.state_mut_quiet().order.push(n);
        h.run();
        let after = h.state().rect.get();
        assert_eq!(after.height(), before.height() + ROW_H, "n = {n}: the list shows the added row: {before:?} -> {after:?}");
        assert_eq!(after.max.y, before.max.y, "n = {n}: the footer stays at the container's bottom: {before:?} -> {after:?}");
        assert_eq!(after.min.y, before.min.y - ROW_H, "n = {n}: the footer measured with the new order is a row taller: {before:?} -> {after:?}");
    }
}

#[test]
fn an_unclaimed_modified_press_on_a_claiming_part_is_a_row_press() {
    for n in SIZES {
        let mut h = harness_of(n, Vec2::new(300.0, 160.0), CollectionProps::new().select(SelectMode::Multi), true);
        let at = row_center(&h, 1);
        click(&mut h, at, Mods::NONE);
        assert_eq!(*h.state().selected, vec![1], "a press on row 1 picks it (n = {n})");
        let at = part_center(&h, 4, 1.0);
        click(&mut h, at, Mods::SHIFT);
        let mut picked = h.state().selected.to_vec();
        picked.sort_unstable();
        assert_eq!(picked, vec![1, 2, 3, 4], "Shift is not claimed: the thumbnail's press extends the range (n = {n})");
        let at = part_center(&h, 6, 1.0);
        click(&mut h, at, Mods::ALT);
        let mut picked = h.state().selected.to_vec();
        picked.sort_unstable();
        assert_eq!(picked, vec![1, 2, 3, 4], "Alt is claimed: the thumbnail's press picks nothing (n = {n})");
    }
}

#[test]
fn a_run_that_keeps_every_band_row_allocates_the_same_at_any_band_length() {
    // Two keys swapped below the band run the list, which walks every band row and visits none: a kept row's props
    // hold, its cells are written only where they differ and the content node lays it out by its index, so the walk
    // allocates nothing per row. The two lists' bands (35 and 60 rows) fill per-run vectors of the same capacity, so a
    // difference is per-row allocation.
    use craft_ui_test_kit::rt::alloc::{installed, thread_allocations};
    let mut counts = Vec::new();
    for height in [460.0, 800.0] {
        let mut h = harness(600, Vec2::new(300.0, height));
        // A first run makes what any first run makes (lazily built state); the second is the one counted.
        h.state_mut_quiet().order.swap(500, 501);
        let _ = h.step_now();
        h.state().built.borrow_mut().clear();
        h.state_mut_quiet().order.swap(500, 501);
        let before = thread_allocations();
        let report = h.step_now().frame;
        let allocations = thread_allocations() - before;
        assert!(h.state().built.borrow().is_empty(), "no row is built (height {height}): {report:?}");
        assert_eq!(report.band_rows, 0, "no row is visited (height {height}): {report:?}");
        counts.push(allocations);
    }
    assert!(installed(), "the rt binary installs the counting allocator");
    let (more_rows, more_allocations) = (60 - 35, counts[1].saturating_sub(counts[0]));
    assert!(more_allocations * 8 < more_rows as u64, "the {more_rows} more band rows allocate nothing; vectors may grow once: {counts:?}");
}

#[test]
fn a_rename_takes_no_keys_and_type_ahead_finds_the_new_name() {
    // The order holds keys alone and the list asks a row's text when it needs it (`ListModel::text`): a rename runs no
    // `keys`, and a letter typed afterwards finds the row by its new name.
    for n in SIZES {
        let mut h = harness_with(n, Vec2::new(300.0, 300.0), CollectionProps::new().select(SelectMode::Multi).type_ahead(true));
        let _ = press(&mut h, 3);
        h.state().orders.set(0);
        *h.state_mut().names[7] = String::from("Zeta");
        let renamed = h.step_now().frame;
        assert_eq!(h.state().orders.get(), 0, "the rename takes no keys (n = {n}): {renamed:?}");
        h.type_key(Key::Z, "z");
        assert_eq!(*h.state().selected, vec![7], "typing z picks the row renamed Zeta (n = {n})");
    }
}

/// The marks the row at display position `at` paints in the latest frame while the list is scrolled to its top: a mark
/// across its middle (`STRIPED`) and a rule along its bottom (not `UNDIVIDED`). A painted rule's ink reaches past its
/// width on each side.
fn marks(h: &Harness<App>, at: usize) -> (bool, bool) {
    let list = h.state().rect.get();
    let row = Rect::from_min_size(Pos2::new(list.min.x, list.min.y + ROW_H * at as f32), Vec2::new(list.width(), ROW_H));
    let rules: Vec<Rect> = h
        .painted()
        .iter()
        .filter_map(|painted| painted.bounds())
        .filter(|bounds| bounds.height() <= 5.0 && bounds.width() >= row.width() * 0.8)
        .collect();
    let striped = rules.iter().any(|bounds| (bounds.center().y - row.center().y).abs() <= 1.0);
    let divided = rules.iter().any(|bounds| bounds.center().y < row.max.y && row.max.y - bounds.center().y <= 1.5);
    (striped, divided)
}

#[test]
fn stripes_and_dividers_follow_inserts_and_deletes_by_repaint_and_run_no_kept_row() {
    // The stripe of a striped list's row and the divider under every row but the last are paint flags the collection
    // writes to the row's cell: an insertion flips the stripe of every kept row below it, and a cut that makes a row the
    // last takes its divider, both by repaint. Only an entering row runs.
    let mut counts = Vec::new();
    for n in SIZES {
        let mut app = app_of(n, CollectionProps::new().select(SelectMode::Multi).striped(true), false);
        app.marks = true;
        // A view of 8 rows: the band holds fewer than 20 rows, so it is the same at both sizes.
        let mut h = Harness::builder().with_size(Vec2::new(300.0, 160.0)).build_ui_state(app_ui, app);
        h.run();
        let pattern = |h: &Harness<App>| (0..6).map(|at| marks(h, at)).collect::<Vec<_>>();
        let before = pattern(&h);
        assert!(before.windows(2).all(|pair| pair[0].0 != pair[1].0), "every second row is striped (n = {n}): {before:?}");
        assert!(before.iter().all(|&(_, divided)| divided), "every row in view has a divider under it (n = {n}): {before:?}");
        // The first insertion flips each kept row under it to a stripe it has not shown: a row that turns striped
        // records that look (its build reaches it to record it), and one that turns plain shows the plain look its run
        // kept. The second insertion flips them back, to looks they keep: no row that was there before both runs.
        let mut inserted = Vec::new();
        for (round, key) in [10_000, 10_001].into_iter().enumerate() {
            h.state().built.borrow_mut().clear();
            h.state_mut_quiet().order.insert(2, key);
            let report = h.step_now().frame;
            h.run();
            let built = std::mem::take(&mut *h.state().built.borrow_mut());
            assert!(built.contains(&key), "insertion {round} runs the new row (n = {n}): {built:?}");
            assert!(built.len() as u32 <= report.looks + 1, "insertion {round} runs kept rows only to record looks (n = {n}): {built:?} {report:?}");
            // The first new row moves down a place too, to a stripe it has not shown.
            if round == 1 {
                assert!(built.iter().all(|&run| run == key || run == 10_000), "insertion {round} runs no row it keeps (n = {n}): {built:?}");
            }
            // The rows stripe by their place: each kept row under the new one moved one place down and flipped.
            assert_eq!(pattern(&h), before, "the stripes follow the rows' new places after insertion {round} (n = {n})");
            inserted.push((report.runs, report.looks));
        }
        h.state_mut_quiet().order.truncate(5);
        let cut = h.step_now().frame;
        h.run();
        let built = std::mem::take(&mut *h.state().built.borrow_mut());
        assert!(built.len() as u32 <= cut.looks, "the cut runs rows only to record looks (n = {n}): {built:?} {cut:?}");
        let after = pattern(&h);
        assert!(after[..4].iter().all(|&(_, divided)| divided), "the rows above the last keep their dividers (n = {n}): {after:?}");
        assert_eq!(after[4].1, false, "the row the cut leaves last has no divider (n = {n}): {after:?}");
        counts.push((inserted, cut.runs, cut.looks));
    }
    assert_eq!(counts[0], counts[1], "an insertion and a cut run and record the same at 20 and 600 rows");
}

#[test]
fn whether_a_row_is_first_runs_only_the_rows_that_read_it() {
    // Rows 0 and 3 read `RowUi::first` (as a group head under a rule does); no other row reads it. A key inserted above
    // row 0 makes it no longer first: it runs and reads false, and no other kept row runs. Removing that key makes row
    // 0 first again by the same run.
    let mut counts = Vec::new();
    for n in SIZES {
        let mut app = app_of(n, CollectionProps::new().select(SelectMode::Multi), false);
        app.heads = vec![0, 3];
        let mut h = Harness::builder().with_size(Vec2::new(300.0, 160.0)).build_ui_state(app_ui, app);
        h.run();
        let mut firsts = std::mem::take(&mut *h.state().firsts.borrow_mut());
        firsts.sort_unstable();
        firsts.dedup();
        assert_eq!(firsts, vec![(0, true), (3, false)], "row 0 is first and row 3 is not (n = {n})");
        let mut steps = Vec::new();
        for (round, first) in [(0, false), (1, true)] {
            h.state().built.borrow_mut().clear();
            if round == 0 {
                h.state_mut_quiet().order.insert(0, 10_000);
            } else {
                h.state_mut_quiet().order.remove(0);
            }
            let report = h.step_now().frame;
            h.run();
            let built = std::mem::take(&mut *h.state().built.borrow_mut());
            let firsts = std::mem::take(&mut *h.state().firsts.borrow_mut());
            let kept: Vec<usize> = built.iter().copied().filter(|&key| key != 10_000).collect();
            assert_eq!(kept, vec![0], "round {round} runs no kept row but row 0 (n = {n}): {built:?}");
            assert_eq!(firsts, vec![(0, first)], "round {round}: row 0 reads first = {first} (n = {n})");
            steps.push((built.len(), report.runs));
        }
        counts.push(steps);
    }
    assert_eq!(counts[0], counts[1], "a change of the first row runs the same at 20 and 600 rows");
}
