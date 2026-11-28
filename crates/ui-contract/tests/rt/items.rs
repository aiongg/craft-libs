//! Count trials of a collection on craft-ui-rt (docs/contract-rt.md section 15.5): the item fn is
//! called for the band rows only, a hover over a row swaps that row's paint variant, a selection
//! runs the list and the rows whose facts moved, and a wheel step inside the band runs nothing.

use std::cell::Cell;

use craft_behavior::{DisplayOrder, ItemSource, Selection, SpanLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, HoverLead, ItemOutput, NoValue, Outcome,
    PaintUi, Response, Role, SelectMode, ShowCollection as _, Sizing, Ui,
};
use craft_ui::primitives::PaintShape;
use craft_ui::runtime::windows::{WindowEnv, window_root_with};
use craft_ui::style::{StyleCx, UiTokens};
use craft_ui_rt::record::RecordingRenderer;
use craft_ui_rt::{Pos2, Rect, StepReport, Vec2};
use craft_ui_test_kit::contract::PlainStyle;
use craft_ui_test_kit::rt::Rig;

const ROW_H: f32 = 20.0;
const VIEW: Vec2 = Vec2::new(300.0, 300.0);

/// `n` rows keyed by their position.
struct Count(usize);

impl DisplayOrder<usize> for Count {
    fn len(&self) -> usize {
        self.0
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0).then_some(*key)
    }
}

/// `n` rows whose source reports a version per row (`ItemSource::row_version`) and a revision: the rows' content and
/// order never change.
struct Versioned(usize);

impl DisplayOrder<usize> for Versioned {
    fn len(&self) -> usize {
        self.0
    }

    fn revision(&self) -> Option<u64> {
        Some(1)
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0).then_some(*key)
    }
}

impl ItemSource<usize> for Versioned {
    fn row_version(&self, _at: usize) -> Option<u64> {
        Some(1)
    }
}

impl ItemSource<usize> for Count {}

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

/// A row that fills its rect while hovered: a part of its paint shown in that state alone.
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

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.rect;
        ui.while_hovered(None, |ui| {
            let draw = ui.draw();
            draw.fill(&PaintShape::Rect(rect, UiTokens::corner(0.0)), draw.role(|colors| colors.text.faint));
        });
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone() }
    }
}

#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct List<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    selection: Option<Bind<'a, Selection<usize>>>,
}

impl Component for List<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Never>;

    fn style(_: &StyleCx<'_>, _: ListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for List<'_> {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Never;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

struct App {
    rows: usize,
    selection: Selection<usize>,
    /// Item fn calls in the last step.
    calls: Cell<usize>,
    rect: Rect,
    /// The list takes its width from its widest row, with a rows stamp so its kept measure serves.
    content_width: bool,
    /// What the pointer moving over the rows changes.
    hover: HoverLead,
    /// Props a trial adds (reorder, middle-button auto-scroll).
    tune: fn(&mut CollectionProps),
    /// The last response's drop preview, visible rows and auto-scroll latch.
    pending: Option<craft_ui::contract::PendingDrop<usize>>,
    visible: std::ops::Range<usize>,
    auto_scrolling: bool,
    /// The source reports row versions.
    versioned: bool,
}

fn app_ui(ui: &mut Ui, app: &mut App) {
    app.calls.set(0);
    let calls = &app.calls;
    let mut items = if app.content_width {
        CollectionProps::new().select(SelectMode::Single).rows_stamp(1)
    } else {
        CollectionProps::new().select(SelectMode::Single).hover_lead(app.hover)
    };
    (app.tune)(&mut items);
    let list = List {
        common: Common::new(),
        props: ContainerProps::new().sizing(if app.content_width { Sizing::Content } else { Sizing::Fill }),
        items,
        selection: Some(Bind::bound(&mut app.selection)),
    };
    let (count, versioned) = (Count(app.rows), Versioned(app.rows));
    let source: &dyn ItemSource<usize> = if app.versioned { &versioned } else { &count };
    let out = list.show_items(ui, source, &mut |_, _| {
        calls.set(calls.get() + 1);
        Row { common: Common::new() }
    });
    app.rect = out.response.rect;
    app.pending = out.pending_drop;
    app.visible = out.visible;
    app.auto_scrolling = out.auto_scrolling;
}

fn step(rig: &mut Rig<RecordingRenderer>, app: &mut App) -> StepReport {
    rig.step_with(&mut |_, cx| window_root_with(cx, WindowEnv::default(), |ui| app_ui(ui, app)))
}

fn rig(app: &mut App) -> Rig<RecordingRenderer> {
    let mut rig = Rig::inline(VIEW, 1.0, RecordingRenderer::default());
    step(&mut rig, app);
    for _ in 0..4 {
        if !step(&mut rig, app).ran {
            return rig;
        }
    }
    panic!("the rig did not settle");
}

fn input(rig: &mut Rig<RecordingRenderer>, app: &mut App, input: craft_ui_platform_headless::Input) -> StepReport {
    let main = rig.main;
    rig.inject(main, input);
    step(rig, app)
}

/// The window position of row `at`'s centre while the list is scrolled to its top.
fn row_center(app: &App, at: usize) -> Pos2 {
    Pos2::new(app.rect.center().x, app.rect.min.y + ROW_H * (at as f32 + 0.5))
}

fn app(rows: usize) -> App {
    App {
        rows,
        selection: Selection::default(),
        calls: Cell::new(0),
        rect: Rect::NOTHING,
        content_width: false,
        hover: HoverLead::Off,
        tune: |_| {},
        pending: None,
        visible: 0..0,
        auto_scrolling: false,
        versioned: false,
    }
}

#[test]
fn six_hundred_rows_build_only_the_band() {
    let mut app = app(600);
    let mut rig = Rig::inline(VIEW, 1.0, RecordingRenderer::default());
    let first = step(&mut rig, &mut app);
    let in_view = (VIEW.y / ROW_H) as usize;
    assert!(app.calls.get() >= in_view, "every row in view is built: {}", app.calls.get());
    assert!(app.calls.get() <= 3 * in_view, "the item fn runs for the band only (the view and its overscan), not 600 rows: {}", app.calls.get());
    assert!(first.frame.runs as usize <= app.calls.get() + 2, "a run per band row, the list and the root: {first:?}");
}

#[test]
fn hover_over_a_row_paints_one_row_and_runs_nothing() {
    let mut app = app(600);
    let mut rig = rig(&mut app);
    // The pointer enters the list first: its overlay scroll bar shows while the list is hovered.
    let (into, at) = (row_center(&app, 2), row_center(&app, 3));
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(into));
    let entered = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    assert_eq!(entered.frame.painted, 2, "only the row the pointer left and the hovered row repaint: {entered:?}");
    assert_eq!((entered.frame.runs, entered.frame.scopes, entered.frame.built), (0, 0, 0), "a hover is a kept variant: {entered:?}");
}

#[test]
fn a_select_runs_the_rows_whose_facts_moved_and_delivers_to_the_list() {
    let mut app = app(600);
    let mut rig = rig(&mut app);
    let at = row_center(&app, 3);
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_down(at));
    let up = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_up(at));
    assert_eq!(app.selection.lead, Some(3), "the click selects row 3");
    assert_eq!(up.frame.runs, 1, "row 3 runs; the list takes the pick in a delivery and keeps the other band rows: {up:?}");
    let other = row_center(&app, 5);
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(other));
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_down(other));
    let moved = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_up(other));
    assert_eq!(app.selection.lead, Some(5));
    assert_eq!(moved.frame.runs, 2, "row 3 (deselected) and row 5 (selected) run, and not the list: {moved:?}");
}

/// The distinct rows the item fn built to show in a click on row `at` (press and release), and the list runs of the
/// release.
fn click_builds(rig: &mut Rig<RecordingRenderer>, app: &mut App, at: usize) -> (usize, u32) {
    let at = row_center(app, at);
    input(rig, app, craft_ui_platform_headless::Input::mouse_move(at));
    let _ = craft_ui::contract::take_row_items();
    input(rig, app, craft_ui_platform_headless::Input::mouse_down(at));
    let up = input(rig, app, craft_ui_platform_headless::Input::mouse_up(at));
    (craft_ui::contract::take_row_items().len(), up.frame.runs)
}

#[test]
fn a_select_builds_only_the_rows_whose_inputs_moved_when_the_source_reports_versions() {
    for rows in [20, 600] {
        let mut plain = app(rows);
        let mut plain_rig = rig(&mut plain);
        let (unversioned, _) = click_builds(&mut plain_rig, &mut plain, 5);
        let mut app = app(rows);
        app.versioned = true;
        let mut rig = rig(&mut app);
        let (first, runs) = click_builds(&mut rig, &mut app, 3);
        assert_eq!(app.selection.lead, Some(3));
        assert_eq!(runs, 1, "{rows} rows: row 3 runs, and not the list");
        assert_eq!(first, 1, "{rows} rows: the item fn builds row 3 alone, not the band");
        let (second, _) = click_builds(&mut rig, &mut app, 5);
        assert_eq!(app.selection.lead, Some(5));
        assert_eq!(second, 2, "{rows} rows: rows 3 and 5 are built, the other band rows are kept unbuilt");
        assert!(unversioned > 4 * second, "{rows} rows: without versions every band row is built ({unversioned}), with them {second}");
    }
}

#[test]
fn a_select_keeps_the_item_layout_while_the_source_revision_holds() {
    let mut builds = Vec::new();
    for rows in [20, 600] {
        let mut plain = app(rows);
        let mut plain_rig = rig(&mut plain);
        let _ = craft_ui::contract::take_layout_builds();
        click_builds(&mut plain_rig, &mut plain, 5);
        let unrevised = craft_ui::contract::take_layout_builds();
        assert!(!unrevised.is_empty(), "{rows} rows: a source without a revision builds the layout in every run");
        let mut app = app(rows);
        app.versioned = true;
        let mut rig = rig(&mut app);
        let _ = craft_ui::contract::take_layout_builds();
        click_builds(&mut rig, &mut app, 3);
        assert_eq!(app.selection.lead, Some(3));
        let built: u32 = craft_ui::contract::take_layout_builds().iter().map(|(_, times)| times).sum();
        builds.push(built);
    }
    assert_eq!(builds, [0, 0], "a select builds no layout at 20 or 600 rows: the last pass's layout and row sizes serve");
}

#[test]
fn a_wheel_step_inside_the_band_runs_nothing() {
    let mut app = app(600);
    let mut rig = rig(&mut app);
    let main = rig.main;
    let at = row_center(&app, 3);
    rig.driver.platform.wheel(main, at, Vec2::new(0.0, -ROW_H));
    app.calls.set(0);
    let report = step(&mut rig, &mut app);
    assert_eq!((report.frame.runs, report.frame.scopes, report.frame.built), (0, 0, 0), "the rows view moves its content in layout: {report:?}");
    assert_eq!(app.calls.get(), 0, "no item fn call: the scope did not build");
}

#[test]
fn a_select_keeps_the_largest_row_measure() {
    let mut app = App { content_width: true, ..app(40) };
    let mut rig = rig(&mut app);
    let built = craft_ui::contract::take_widest_runs();
    assert!(!built.is_empty(), "a content-sized list measures its largest row once: {built:?}");
    // Clear of the scroll bar, which covers most of the narrow list's width.
    let at = Pos2::new(app.rect.min.x + 1.0, row_center(&app, 3).y);
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_down(at));
    let _ = craft_ui::contract::take_row_builds();
    let up = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_up(at));
    assert_eq!(app.selection.lead, Some(3), "the click selects row 3");
    assert!(up.frame.runs >= 1, "the list runs on the select: {up:?}");
    assert!(craft_ui::contract::take_widest_runs().is_empty(), "the rows, room and stamp hold: the kept measure serves");
    assert!(craft_ui::contract::take_row_builds().is_empty(), "no row is built to be measured again");
}

#[test]
fn hover_lead_follows_the_pointer_with_one_list_run_per_move() {
    let mut app = App { hover: HoverLead::LeadAndSelection, ..app(600) };
    let mut rig = rig(&mut app);
    let at = row_center(&app, 3);
    let entered = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    assert_eq!(app.selection.lead, Some(3), "the lead and the pick follow the pointer onto row 3");
    assert_eq!(entered.frame.runs, 2, "the list runs once and row 3 takes its new facts: {entered:?}");
    let at = row_center(&app, 3) + Vec2::new(4.0, 2.0);
    let inside = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    assert_eq!(app.selection.lead, Some(3), "a move inside the lead row keeps the lead");
    assert_eq!(inside.frame.runs, 1, "the hover point moved: the list alone runs, no row: {inside:?}");
    let at = row_center(&app, 4);
    let next = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    assert_eq!(app.selection.lead, Some(4), "the lead follows onto row 4");
    assert_eq!(next.frame.runs, 3, "the list once, row 3 and row 4 whose facts moved: {next:?}");
}

#[test]
fn a_list_without_hover_lead_runs_nothing_on_a_move() {
    let mut app = app(600);
    let mut rig = rig(&mut app);
    let at = row_center(&app, 3);
    input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    let at = row_center(&app, 3) + Vec2::new(4.0, 2.0);
    let moved = input(&mut rig, &mut app, craft_ui_platform_headless::Input::mouse_move(at));
    assert_eq!(moved.frame.runs, 0, "only a list with hover lead reads the hover point: {moved:?}");
}

/// A drag's edge scroll and the middle-button auto-scroll glide the rows view (`rt::scroll::glide`): ui-rt pays the
/// glide out in layout. A row drag's moves run nothing while the drop result under the pointer holds (the collection's
/// drop zones answer them), and a glide frame runs nothing until the rows it moves change that result; with no drag, a
/// glide frame runs nothing.
mod glide {
    use super::*;
    use craft_ui::contract::{MiddleButton, PendingDrop, ReorderRule};
    use craft_ui_platform_headless::{Contact, Input};
    use craft_ui_rt::PointerPhase;

    const FRAME: f64 = 1.0 / 60.0;

    /// One frame later with no input.
    fn frame(rig: &mut Rig<RecordingRenderer>, app: &mut App) -> StepReport {
        rig.driver.platform.advance(FRAME);
        app.calls.set(0);
        step(rig, app)
    }

    /// A pointer move during the drag: whether the list ran (the app's item fn was called).
    fn moved(rig: &mut Rig<RecordingRenderer>, app: &mut App, to: Pos2) -> (StepReport, bool) {
        app.calls.set(0);
        let report = input(rig, app, Input::mouse_move(to));
        let ran = app.calls.get() > 0;
        (report, ran)
    }

    #[test]
    fn a_reorder_drag_runs_only_when_its_drop_result_changes_and_glides_at_the_edge_with_no_run_per_frame() {
        for rows in [20, 600] {
            let mut app = App { tune: |items| items.reorder = Some(ReorderRule::new()), ..app(rows) };
            let mut rig = rig(&mut app);
            let grab = row_center(&app, 2);
            input(&mut rig, &mut app, Input::mouse_move(grab));
            input(&mut rig, &mut app, Input::mouse_down(grab));
            input(&mut rig, &mut app, Input::mouse_move(grab + Vec2::new(0.0, 12.0)));
            // Into the top half of row 5: the drop lands before it.
            let top = row_center(&app, 5) - Vec2::new(0.0, ROW_H * 0.3);
            moved(&mut rig, &mut app, top);
            let before_five = app.pending.clone();
            assert!(matches!(before_five, Some(PendingDrop::Reorder(_))), "rows={rows}: the drag over the rows previews a reorder: {before_five:?}");
            // Moves that keep the drop result run nothing: inside the half, and across the gap from the bottom half of
            // row 4 (the same insert place, the same mark).
            for to in [top + Vec2::new(3.0, 1.0), top + Vec2::new(-2.0, 3.0), row_center(&app, 4) + Vec2::new(0.0, ROW_H * 0.3)] {
                let (report, ran) = moved(&mut rig, &mut app, to);
                assert!(!ran && report.frame.runs == 0, "rows={rows}: a move that keeps the drop result runs nothing: {report:?}");
            }
            assert_eq!(app.pending, before_five, "rows={rows}: the drop result held");
            // Into the bottom half of row 5: the result changes, the list runs once and the drop spot follows.
            let bottom = row_center(&app, 5) + Vec2::new(0.0, ROW_H * 0.3);
            let (report, ran) = moved(&mut rig, &mut app, bottom);
            assert!(ran, "rows={rows}: a move that changes the drop result runs the list: {report:?}");
            assert_ne!(app.pending, before_five, "rows={rows}: the drop spot follows the pointer");
            if rows < 600 {
                continue;
            }
            // Into the bottom edge band of the narrow list: the zones start the glide; the frames it moves the rows run
            // the list only when the rows under the still pointer change the drop result.
            let edge = Pos2::new(grab.x, app.rect.max.y - 2.0);
            moved(&mut rig, &mut app, edge);
            let first = app.pending.clone();
            let (mut runs, mut changes) = (0, 0);
            for _ in 0..20 {
                let last = app.pending.clone();
                frame(&mut rig, &mut app);
                runs += usize::from(app.calls.get() > 0);
                changes += usize::from(app.pending != last);
            }
            assert_ne!(app.pending, first, "the drop spot follows the rows the glide moved under the pointer");
            assert!(runs < 20, "no list run per glide frame: {runs} runs in 20 frames");
            assert!(runs <= changes + 1, "a glide frame runs the list only when the drop result changes: {runs} runs, {changes} changes");
            input(&mut rig, &mut app, Input::mouse_up(edge));
            frame(&mut rig, &mut app);
            let after = frame(&mut rig, &mut app);
            assert_eq!((after.frame.runs, app.calls.get()), (0, 0), "with no drag the glide is stopped and nothing runs: {after:?}");
        }
    }

    #[test]
    fn the_middle_button_latch_scrolls_with_no_run_per_frame_and_escape_ends_it() {
        let mut app = App { tune: |items| items.middle_button = MiddleButton::AutoScroll, ..app(600) };
        let mut rig = rig(&mut app);
        let main = rig.main;
        let anchor = row_center(&app, 3);
        let middle = Contact { button: craft_behavior::PointerButton::Middle, ..Contact::MOUSE };
        input(&mut rig, &mut app, Input::mouse_move(anchor));
        input(&mut rig, &mut app, Input::pointer(middle, PointerPhase::Down, anchor));
        input(&mut rig, &mut app, Input::pointer(middle, PointerPhase::Up, anchor));
        assert!(app.auto_scrolling, "a middle click on the rows latches the auto-scroll");
        // Below the anchor past the dead zone: the rows view glides toward the end.
        input(&mut rig, &mut app, Input::mouse_move(anchor + Vec2::new(0.0, 80.0)));
        let quiet: Vec<(u32, bool)> = (0..6)
            .map(|_| {
                let report = frame(&mut rig, &mut app);
                (report.frame.runs, app.calls.get() > 0)
            })
            .collect();
        // Only a glide that leaves the band the last build covered builds the list (new rows come into the band).
        assert!(quiet.iter().filter(|&&(_, list_ran)| list_ran).count() <= 1, "a glide frame runs no list: {quiet:?}");
        // The list builds again once the glide carries the view out of the band it built: the rows it shows move on.
        for _ in 0..30 {
            if app.visible.start > 0 {
                break;
            }
            frame(&mut rig, &mut app);
        }
        input(&mut rig, &mut app, Input::mouse_move(anchor + Vec2::new(1.0, 80.0)));
        assert!(app.visible.start > 0, "the latch scrolled the rows: {:?}", app.visible);
        rig.driver.platform.key_press(main, craft_ui_rt::Key::Escape, craft_ui_rt::Mods::NONE);
        step(&mut rig, &mut app);
        assert!(!app.auto_scrolling, "Escape ends the latch though the list has no key focus");
        let at = app.visible.clone();
        for _ in 0..6 {
            frame(&mut rig, &mut app);
        }
        input(&mut rig, &mut app, Input::mouse_move(anchor + Vec2::new(2.0, 80.0)));
        assert_eq!(app.visible, at, "after Escape the rows stay where the latch left them");
    }
}

/// A focused list takes its own moves, as its key role says (a collection's `KeyUse` lists none): Down moves the lead
/// and the pick, Shift+Down extends it and End goes to the last row.
#[test]
fn a_focused_list_takes_its_arrow_page_and_end_keys() {
    use craft_ui_rt::{Key, Mods};
    let mut app = app(40);
    app.tune = |items| items.select = SelectMode::Multi;
    let mut rig = rig(&mut app);
    let main = rig.main;
    let mut press = |rig: &mut Rig<RecordingRenderer>, app: &mut App, key: Key, mods: Mods| {
        rig.driver.platform.key_press(main, key, mods);
        step(rig, app);
        step(rig, app);
    };
    press(&mut rig, &mut app, Key::Tab, Mods::NONE);
    let first = app.selection.lead;
    press(&mut rig, &mut app, Key::Down, Mods::NONE);
    let next = first.map_or(0, |at| at + 1);
    assert_eq!((app.selection.lead, app.selection.items.clone()), (Some(next), vec![next]), "Down moves the lead and the pick");
    press(&mut rig, &mut app, Key::Down, Mods { shift: true, ..Mods::NONE });
    assert_eq!(app.selection.items.len(), 2, "Shift+Down extends the pick: {:?}", app.selection.items);
    press(&mut rig, &mut app, Key::End, Mods::NONE);
    assert_eq!(app.selection.lead, Some(39), "End moves the lead to the last row");
}

/// A field that drives the list hands it Up and Down as its moves while typed text stays with the field; with text in
/// the field, End is the caret's and a flat list takes no Left or Right.
#[test]
fn a_field_drives_the_list_s_lead_and_keeps_its_text() {
    use craft_ui::contract::{Bind, Props as _};
    use craft_ui::primitives::Id;
    use craft_ui_rt::{Key, Mods};
    use std::cell::RefCell;

    let list_id = Id::new("driven list");
    let text = RefCell::new(String::new());
    let mut app = app(40);
    let mut view = |rig: &mut Rig<RecordingRenderer>, app: &mut App| {
        rig.step_with(&mut |_, cx| {
            window_root_with(cx, WindowEnv::default(), |ui| {
                let mut value = text.borrow().clone();
                crate::text_field::TextField::new(Bind::bound(&mut value)).drives(list_id).show(ui);
                *text.borrow_mut() = value;
                let list = List {
                    common: Common::new(),
                    props: ContainerProps::new().sizing(Sizing::Fill),
                    items: CollectionProps::new().select(SelectMode::Single),
                    selection: Some(Bind::bound(&mut app.selection)),
                }
                .id(list_id);
                list.show_items(ui, &Count(app.rows), &mut |_, _| Row { common: Common::new() });
            })
        })
    };
    let mut rig = Rig::inline(VIEW, 1.0, RecordingRenderer::default());
    for _ in 0..4 {
        view(&mut rig, &mut app);
    }
    let main = rig.main;
    let mut press = |rig: &mut Rig<RecordingRenderer>, app: &mut App, key: Option<Key>| {
        match key {
            Some(key) => rig.driver.platform.key_press(main, key, Mods::NONE),
            None => rig.driver.platform.text(main, "a"),
        }
        view(rig, app);
        view(rig, app);
    };
    press(&mut rig, &mut app, Some(Key::Tab));
    press(&mut rig, &mut app, Some(Key::Down));
    assert_eq!(app.selection.lead, Some(0), "Down in the field moves the list's lead onto its first row");
    press(&mut rig, &mut app, Some(Key::Down));
    assert_eq!(app.selection.lead, Some(1), "a second Down moves it on");
    press(&mut rig, &mut app, None);
    assert_eq!(*text.borrow(), "a", "typed text stays with the field, which kept key focus");
    press(&mut rig, &mut app, Some(Key::End));
    press(&mut rig, &mut app, Some(Key::Right));
    assert_eq!(app.selection.lead, Some(1), "with text in the field, End is the caret's; a flat list takes no Right");
    press(&mut rig, &mut app, Some(Key::Up));
    assert_eq!(app.selection.lead, Some(0), "Up moves the lead back");
}

/// The props of a view that shows a row above a versioned list of `rows` rows.
#[derive(craft_ui::contract::MemoProps)]
struct Beside {
    rows: usize,
}

/// A row, then the list under it: the row's rect.
fn beside(props: &mut Beside, ui: &mut Ui) -> Rect {
    use craft_ui::contract::Show as _;
    let rect = Row { common: Common::new() }.show(ui).response.rect;
    let list = List {
        common: Common::new(),
        props: ContainerProps::new().sizing(Sizing::Fill),
        items: CollectionProps::new().select(SelectMode::Single),
        selection: None,
    };
    let _ = list.show_items(ui, &Versioned(props.rows), &mut |_, _| Row { common: Common::new() });
    rect
}

/// One pass of the view `beside` over `rows` rows, which writes the row's rect into `row`.
fn beside_step(rig: &mut Rig<RecordingRenderer>, rows: usize, row: &mut Rect) -> StepReport {
    rig.step_with(&mut |_, cx| {
        window_root_with(cx, WindowEnv::default(), |ui| {
            if let Some(shown) = craft_ui::contract::MemoView::new("beside", Beside { rows }, beside).show(ui) {
                *row = shown.value;
            }
        })
    })
}

/// The view `beside` over `rows` rows, settled, with the pointer resting on the row: the rig and the row's rect.
fn beside_settled(rows: usize) -> (Rig<RecordingRenderer>, Rect) {
    let mut rig = Rig::inline(VIEW, 1.0, RecordingRenderer::default());
    let mut row = Rect::NOTHING;
    for _ in 0..5 {
        let _ = beside_step(&mut rig, rows, &mut row);
    }
    let main = rig.main;
    rig.inject(main, craft_ui_platform_headless::Input::mouse_move(row.center()));
    let _ = beside_step(&mut rig, rows, &mut row);
    (rig, row)
}

/// A click on the row above the list: the press's pass and the release's.
fn click_beside(rig: &mut Rig<RecordingRenderer>, rows: usize, row: &mut Rect) -> (StepReport, StepReport) {
    let (main, at) = (rig.main, row.center());
    rig.inject(main, craft_ui_platform_headless::Input::mouse_down(at));
    let down = beside_step(rig, rows, row);
    rig.inject(main, craft_ui_platform_headless::Input::mouse_up(at));
    let up = beside_step(rig, rows, row);
    (down, up)
}

#[test]
fn a_round_that_reaches_a_kept_list_for_a_node_beside_it_visits_no_band_row_and_measures_nothing() {
    use craft_ui::contract::{take_collection_measures, take_row_builds, take_row_items, take_row_measures};
    for rows in [20, 600] {
        let (mut rig, mut row) = beside_settled(rows);
        let _ = (take_collection_measures(), take_row_measures(), take_row_items(), take_row_builds());
        let (down, up) = click_beside(&mut rig, rows, &mut row);
        assert!(down.frame.scopes + up.frame.scopes > 0, "{rows} rows: the click reaches the row through the view: {down:?} {up:?}");
        assert_eq!(down.frame.band_rows + up.frame.band_rows, 0, "{rows} rows: the kept list visits no band row");
        assert_eq!(take_collection_measures(), Vec::new(), "{rows} rows: the kept list runs no step 5");
        assert_eq!((take_row_measures(), take_row_items(), take_row_builds()), (Vec::new(), Vec::new(), Vec::new()), "{rows} rows: no row is built");
    }
}

#[test]
fn a_round_that_reaches_a_kept_list_allocates_the_same_at_any_length() {
    use craft_ui_test_kit::rt::alloc::{installed, thread_allocations};
    let mut allocations = Vec::new();
    for rows in [20, 600] {
        let (mut rig, mut row) = beside_settled(rows);
        // A first click makes what any first click makes (lazily built state); the second is the one counted.
        let _ = click_beside(&mut rig, rows, &mut row);
        let before = thread_allocations();
        let _ = click_beside(&mut rig, rows, &mut row);
        allocations.push(thread_allocations() - before);
    }
    assert!(installed(), "the rt binary installs the counting allocator");
    assert!(allocations[0] > 0, "the click's passes allocate something to count: {allocations:?}");
    assert_eq!(allocations[0], allocations[1], "a click beside a kept list allocates the same at 20 and 600 rows: {allocations:?}");
}
