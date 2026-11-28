//! Count trials of the Layers panel on craft-ui-rt, shown as an app shows it: the panel in a view over the app, whose
//! `doc` is a `Tracked` tree the panel reads through its accessor, with its `on_event` handler applying what it reports.
//! Each band row is a view keyed by its row key that reads its tree facts through a memo, and whose selected, lead and
//! active facts its row's paint reads, so a select repaints the rows whose facts flipped and runs none, an add builds
//! the new row alone, a rename runs the renamed row alone, and a scroll builds only the rows it brings into the band;
//! a hover repaints the rows it leaves and enters and runs nothing, a reorder drag runs nothing while the drop result under the pointer holds, and an idle window runs no frame
//! once the thumbnails have landed. Every count assertion is a relation between counts, never a time.

// The derives' output names the UI library as `craft_ui`.
extern crate craft_ui_panels as craft_ui;

use craft_behavior::IconId;
use craft_behavior::{EditEvent, SelectionChange};
use craft_layers::ui::mock::{FakeLayers, take_selection_builds};
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::{
    LayerColumn, LayerDrop, LayersEvent, LayersFooterAction, LayersPanel, take_footer_runs, take_row_runs, take_rows_view_runs, take_walks,
};
use craft_layers::ui::thumbs::LayerThumb;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerProperties, LayerRowKey, LayerSelection, LayerTree, SubRowGroup, SubRows};
use craft_ui::contract::PlainData;
use craft_ui_panels::contract::{
    Act, Entry, Tracked, Ui, View, take_collection_measures, take_edge_cursors, take_place_patches, take_row_builds, take_row_items,
    take_row_measures, take_row_selections, take_rows_named, take_toggle_rows_built,
};
use craft_ui_panels::list::ThumbSize;
use craft_ui_panels::primitives::IconSpec;
use craft_ui_panels::primitives::textures::{ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui_panels::sections::{FooterAction, FooterBar, Pick};
use craft_ui_panels::testing::{FRAME, Harness, Target};
use craft_ui_platform_headless::{Contact, Input};
use craft_ui_rt::{Key, Mods, PointerButton, PointerPhase, Pos2, Rect, StepReport, Vec2};
use std::collections::HashMap;

/// Counts allocations, so a trial can count those of its own frames (`alloc::thread_allocations`).
#[global_allocator]
static ALLOC: craft_ui_test_kit::rt::alloc::CountingAlloc = craft_ui_test_kit::rt::alloc::CountingAlloc;

/// The panel's size in the experiment (fixture::PANEL_WIDTH x PANEL_HEIGHT).
const PANEL: Vec2 = Vec2::new(280.0, 480.0);
/// The default footer's New Layer button.
const NEW_LAYER: &str = "Create a new layer";
/// The one row of the host's row menu.
const ROW_MENU_ITEM: &str = "Rename Layer…";

struct App {
    doc: Tracked<FakeLayers>,
    settings: LayersSettings,
}

/// The app's Layers panel.
#[derive(PartialEq)]
struct Layers;

thread_local! {
    static PANEL_RUNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The runs of the panel's view since the last call.
fn take_panel_runs() -> u32 {
    PANEL_RUNS.with(|runs| runs.replace(0))
}

thread_local! {
    static PREVIEWS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The drop previews the panel sent since the last call.
fn take_previews() -> u32 {
    PREVIEWS.with(|previews| previews.replace(0))
}

impl View<App> for Layers {
    fn body(&self, app: &App, ui: &mut Ui<'_, '_>) {
        PANEL_RUNS.with(|runs| runs.set(runs.get() + 1));
        let _ = configured(ui).show(app, ui);
    }
}

/// The panel as both trial views configure it.
fn configured<'a>(ui: &mut Ui) -> LayersPanel<'a, App, FakeLayers> {
    let thumbs = Thumbnails::<LayerThumb<u32>>::in_context(ui.ctx(), "rt-layer-thumbs", ThumbnailOptions::new());
    LayersPanel::new(|app: &App| &*app.doc)
        .settings(|app: &App| &app.settings)
        // The document is the thumbnail source, as an app's is: a row that read it in its body would run at every
        // document write.
        .thumbnails(thumbs, |app: &App| -> &dyn ThumbSource<LayerThumb<u32>> { &*app.doc })
        .lock_column(true)
        .blend_rows(false)
        .filter_bar(false)
        .deletable(true)
        .document(0u64)
        .row_menu(|_| vec![Entry::new(String::from("rename"), ROW_MENU_ITEM).into()])
        .on_event(apply)
}

/// The host's own New Layer button, in the footer `HostFooterLayers` gives the panel.
const HOST_NEW_LAYER: &str = "Host New Layer";

/// The app's Layers panel with the host's footer in place of the panel's buttons, as an app with its own footer shows
/// it: the footer's button takes its click through `FooterBar::on_pick`, at the event.
#[derive(PartialEq)]
struct HostFooterLayers;

impl View<App> for HostFooterLayers {
    fn body(&self, app: &App, ui: &mut Ui<'_, '_>) {
        let _ = configured(ui)
            .footer(|ui| {
                let actions = [FooterAction::new(IconSpec::svg(IconId::new("new_layer")), HOST_NEW_LAYER)];
                let _ = FooterBar::actions(actions).on_pick(|act: &mut Act<'_, App>, _: Pick| add_layer(&mut act.app.doc)).show_footer(ui);
            })
            .show(app, ui);
    }
}

/// New Layer, as the experiment's glue applies it: above the active layer, or at the top, and selected.
fn add_layer(doc: &mut Tracked<FakeLayers>) {
    doc.edit(|tree| {
        let id = tree.layers.len() + 1;
        let info = craft_layers::ui::tree::LayerInfo::new(format!("Layer {id}"), craft_layers::ui::tree::LayerKind::Pixel);
        tree.add_above_active(info);
    });
}

/// As the experiment's glue applies them: a plain press is a `Set`, a sweep ends with a `Commit`; New Layer goes in
/// above the active layer, or at the top, and is selected.
fn apply(act: &mut Act<'_, App>, event: LayersEvent<u32>) {
    let doc = &mut act.app.doc;
    match event {
        LayersEvent::Select(select) if matches!(select.change, SelectionChange::Toggle(_)) => {
            if let SelectionChange::Toggle(id) = select.change {
                doc.edit(|tree| {
                    if let Some(at) = tree.selection.layers.iter().position(|held| *held == id) {
                        tree.selection.layers.remove(at);
                    } else {
                        tree.selection.layers.push(id);
                    }
                });
            }
        }
        LayersEvent::Select(select) => match select.change {
            SelectionChange::Set(ids) => {
                let active = ids.last().copied();
                doc.edit(|tree| tree.selection = LayerSelection::new(ids, active, LayerPart::Pixels));
            }
            SelectionChange::Clear => doc.edit(|tree| tree.selection = LayerSelection::new(Vec::new(), None, LayerPart::Pixels)),
            _ => {}
        },
        // An Alt drop duplicates the layers, and the copies become the selection and the active layer.
        LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Layers(mv), .. }) if mv.copy => doc.edit(|tree| {
            for id in mv.layers {
                let mut info = tree.layer_mut(id).info.clone();
                info.name = format!("{} copy", info.name);
                tree.add_above_active(info);
            }
        }),
        LayersEvent::Toggle(toggle) if toggle.column == LayerColumn::Visibility => {
            if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = toggle.edit {
                doc.edit(|tree| {
                    for row in &toggle.rows {
                        if let LayerRowKey::Layer(id) = row {
                            tree.layer_mut(*id).info.visible = after;
                        }
                    }
                });
            }
        }
        LayersEvent::Rename { layer, text, .. } => doc.edit(|tree| tree.layer_mut(layer).info.name = text),
        LayersEvent::ClipLine { upper, release, .. } => doc.edit(|tree| tree.layer_mut(upper).info.clipped = !release),
        LayersEvent::Footer(LayersFooterAction::NewLayer { .. }) => add_layer(doc),
        LayersEvent::DropPreview(_) => PREVIEWS.with(|previews| previews.set(previews.get() + 1)),
        _ => {}
    }
}

fn view(ui: &mut Ui, app: &mut App) {
    ui.view(&*app, Layers);
}

fn host_footer_view(ui: &mut Ui, app: &mut App) {
    ui.view(&*app, HostFooterLayers);
}

fn app(n: usize) -> App {
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Medium;
    App { doc: Tracked::new(FakeLayers::flat(n)), settings }
}

/// The panel over `n` flat layers, settled: the band built and every visible thumbnail landed.
fn panel(n: usize) -> Harness<App> {
    let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, app(n));
    h.settle();
    h
}

/// The row key's hash, as `take_row_runs` reports it.
fn layer(id: u32) -> u64 {
    craft_ui_rt::hash_key(&LayerRowKey::Layer(id))
}

/// The row named `label`: its cells carry the row's name too, as a grid's cells do.
fn row(h: &Harness<App>, label: &str) -> Target {
    h.get_by_role_and_label(accesskit::Role::TreeItem, label)
}

fn hover(h: &mut Harness<App>, label: &str) -> StepReport {
    let row = row(h, label);
    h.hover(&row);
    h.last_report()
}

fn click(h: &mut Harness<App>, target: Target) -> StepReport {
    h.click(&target);
    h.last_report()
}

#[test]
fn a_hover_repaints_the_rows_it_leaves_and_enters_and_runs_nothing() {
    for n in [20, 600] {
        let mut h = panel(n);
        hover(&mut h, "Layer 2");
        let moved = hover(&mut h, "Layer 3");
        assert_eq!(moved.frame.painted, 2, "N={n}: only the row the pointer left and the hovered row repaint: {moved:?}");
        assert_eq!(
            (moved.frame.runs, moved.frame.scopes, moved.frame.built, moved.frame.paints),
            (0, 0, 0, 0),
            "N={n}: a hover resolves the rows' state-keyed values in ui-rt's paint phase: {moved:?}"
        );
    }
}

#[test]
fn hovering_a_rows_eye_repaints_the_row_and_runs_nothing() {
    for n in [20, 600] {
        let mut h = panel(n);
        hover(&mut h, "Layer 3");
        let eye = h.get_by_label("Visibility Layer 3");
        h.hover(&eye);
        let onto = h.last_report();
        // The eye's ink is kept per look of its part: the row's paint resolves it from the row's hovered part.
        assert_eq!(onto.frame.painted, 1, "N={n}: only the row under the pointer repaints: {onto:?}");
        assert_eq!(
            (onto.frame.runs, onto.frame.scopes, onto.frame.built, onto.frame.paints),
            (0, 0, 0, 0),
            "N={n}: a part hover resolves the row's part-keyed values in ui-rt's paint phase: {onto:?}"
        );
    }
}

#[test]
fn a_select_runs_the_same_nodes_at_any_length_and_no_row() {
    let mut first = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let _ = take_row_runs();
        let (selects, selects_up) = press_report(&mut h, "Layer 3");
        let selected = take_row_runs();
        assert_eq!(h.state().doc.selection.active, Some(3), "N={n}: the click selects Layer 3");
        let (moves, moves_up) = press_report(&mut h, "Layer 5");
        let moved = take_row_runs();
        assert_eq!(h.state().doc.selection.active, Some(5), "N={n}: the click moves the selection to Layer 5");
        // A press on a row outside the selection moves the lead and its release picks the row: the rows read their
        // selected, lead and active facts in paint, so neither runs a row.
        no_row_runs(n, "the select", &selected, &[selects, selects_up]);
        no_row_runs(n, "the move", &moved, &[moves, moves_up]);
        // The first select also moves the footer's facts (Delete and the mask button enable); a move keeps them, so its
        // press runs nothing and repaints the two rows the lead leaves and takes.
        assert_eq!((moves.frame.runs, moves.frame.painted), (0, 2), "N={n}: a move's press repaints its two rows alone: {moves:?}");
        first.push(selects.frame.runs);
    }
    assert_eq!(first[0], first[1], "a select runs the same nodes at 20 and 600 layers (the band, not the list, is built)");
}

/// The press and the release of a click on the row `label`, after the pointer came to rest over it: the press picks
/// the row.
fn press_report(h: &mut Harness<App>, label: &str) -> (StepReport, StepReport) {
    let target = row(h, label);
    h.hover(&target);
    h.press(&target);
    let pressed = h.last_report();
    h.release(&target);
    (pressed, h.last_report())
}

/// The rows that ran in a click on the row `label` (press and release), after the pointer came to rest over it, and
/// the press's and the release's reports.
fn click_runs(h: &mut Harness<App>, label: &str) -> (Vec<u64>, [StepReport; 2]) {
    let target = row(h, label);
    h.hover(&target);
    let _ = take_row_runs();
    h.press(&target);
    let pressed = h.last_report();
    h.release(&target);
    (take_row_runs(), [pressed, h.last_report()])
}

/// A select runs no row (contract-rt 8): the rows' values are keyed by their selected, lead and active facts, so a
/// flip repaints them.
fn no_row_runs(n: impl std::fmt::Display, what: &str, runs: &[u64], reports: &[StepReport]) {
    assert!(runs.is_empty(), "N={n}: {what} runs no row: {runs:?}, {reports:?}");
}

#[test]
fn a_rename_runs_the_renamed_row_alone_and_a_select_runs_no_row() {
    for n in [20, 600] {
        let mut h = panel(n);
        let _ = take_row_runs();
        h.state_mut().doc.edit(|tree| tree.layer_mut(7).info.name = String::from("Renamed"));
        h.step();
        let renamed = take_row_runs();
        let _ = row(&h, "Renamed");
        assert_eq!(renamed, vec![layer(7)], "N={n}: a rename runs the renamed layer's row alone");
        // A press on a row outside the selection moves the lead and picks the row at the release: the rows' paint
        // reads both, so no row runs.
        let (first, reports) = click_runs(&mut h, "Layer 3");
        assert_eq!(h.state().doc.selection.active, Some(3), "N={n}: the click selects Layer 3");
        no_row_runs(n, "the select", &first, &reports);
        let (second, reports) = click_runs(&mut h, "Layer 5");
        assert_eq!(h.state().doc.selection.active, Some(5), "N={n}: the click moves the selection to Layer 5");
        no_row_runs(n, "the move", &second, &reports);
    }
}

#[test]
fn a_select_repaints_the_two_rows_that_flip_and_runs_no_list_content() {
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 3");
        h.click(&target);
        let target = row(&h, "Layer 5");
        h.hover(&target);
        let _ = take_row_runs();
        h.press(&target);
        let pressed = h.last_report();
        let runs = take_row_runs();
        h.release(&target);
        assert_eq!(h.state().doc.selection.active, Some(5), "N={n}: the press selects Layer 5");
        // Nothing restarts: the rows' values are keyed by their lead facts.
        assert_eq!((pressed.frame.restarts, pressed.frame.painted), (0, 2), "N={n}: the rows of Layers 3 and 5 repaint alone: {pressed:?}");
        no_row_runs(n, "the press", &runs, &[pressed]);
        assert_eq!(pressed.frame.band_rows, 0, "N={n}: the list's content does not run: {pressed:?}");
        assert_eq!(pressed.frame.paints, 0, "N={n}: the press records no paint: {pressed:?}");
    }
}

/// Empties every count log of the collection's rows.
fn take_row_counts() {
    let _ = (take_row_items(), take_row_runs(), take_row_builds(), take_row_measures(), take_collection_measures());
}

#[test]
fn an_edit_visits_no_band_row_and_runs_only_the_row_whose_facts_moved() {
    // A rename leaves the order as it was (the walk reads no name), so the list's content does not run and visits no
    // band row; the renamed row's facts memo reruns that row alone. 20 layers fit in the band; 100 and 600 fill it.
    let mut visited = Vec::new();
    for n in [20, 100, 600] {
        let mut h = panel(n);
        take_row_counts();
        h.state_mut().doc.edit(|tree| tree.layer_mut(7).info.name = String::from("Renamed"));
        let visits = h.step().last_report().frame.band_rows;
        let built = take_row_runs();
        let measured = take_row_builds();
        let _ = row(&h, "Renamed");
        assert_eq!(built, vec![layer(7)], "N={n}: the renamed row runs alone");
        assert!(measured.is_empty(), "N={n}: no row is built only to be measured (rows take their kind's extent): {measured:?}");
        visited.push(visits);
    }
    assert_eq!(visited, vec![0, 0, 0], "a rename visits no band row at 20, 100 and 600 layers");
}

#[test]
fn a_rename_committed_by_enter_leaves_no_editor_behind() {
    // Enter commits in a round that reaches the list through the panel's view; the round after it ends the rename.
    // The row whose rename ended is built again, and its editor goes with the rename.
    let mut h = panel(20);
    let target = row(&h, "Layer 4");
    h.click(&target);
    h.key_press(Key::F2);
    h.settle();
    assert_eq!(h.query_all_by_role(accesskit::Role::TextInput).len(), 1, "F2 opens the rename field");
    h.type_text("Sky");
    h.key_press(Key::Enter);
    h.settle();
    assert_eq!(h.query_all_by_role(accesskit::Role::TextInput).len(), 0, "the rename field goes when Enter commits");
    let _ = row(&h, "Sky");
}

#[test]
fn a_character_typed_in_the_rename_field_runs_nothing_and_enter_takes_at_most_two_rounds() {
    // The editor's instance takes a typed character as it arrives and repaints its text node alone. Enter delivers the
    // commit to the field's `show()` in the list's run; the panel's rename of the layer is the second round.
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 4");
        h.click(&target);
        h.key_press(Key::F2);
        h.settle();
        h.type_text("S");
        let typed = h.last_report();
        assert_eq!(typed.frame.rounds, 0, "N={n}: a typed character runs no round: {typed:?}");
        assert_eq!(typed.frame.runs, 0, "N={n}: a typed character runs no node: {typed:?}");
        assert_eq!(typed.frame.painted, 1, "N={n}: a typed character repaints the editor's text node alone: {typed:?}");
        h.key_press(Key::Enter);
        let entered = h.last_report();
        assert!(entered.frame.rounds <= 2, "N={n}: Enter takes the delivery and the panel's edit: {entered:?}");
        h.settle();
        let _ = row(&h, "S");
    }
}

#[test]
fn a_footer_click_adds_one_layer_and_runs_only_the_new_row_at_any_length() {
    // The new layer goes in at the top. The first row in view keeps its place, so the rows that stay keep their
    // rects; their places in the set move on their kept access nodes, patched in place. The row under the new one
    // gains its first edge line, whose band its paint reads from its cursor memo. So the click runs the new row alone
    // and builds no access node of another.
    let mut runs = Vec::new();
    let mut access = Vec::new();
    let mut visits = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let place = |h: &Harness<App>, label: &str| h.tree().data_of(row(h, label).id).and_then(|node| node.position_in_set());
        let top = "Layer 1";
        assert_eq!(place(&h, top), Some(0), "N={n}: {top} is the first row");
        let rows = h.query_all_by_role(accesskit::Role::TreeItem).len() as u32;
        let target = h.get_by_label(NEW_LAYER);
        let _ = (take_row_runs(), take_rows_view_runs());
        let added = click(&mut h, target);
        let mut built = take_row_runs();
        assert_eq!(h.state().doc.layers.len(), n + 1, "N={n}: New Layer adds one layer");
        // The list on the model restarts alone on its new order: the view that shows it does not run.
        assert_eq!(take_rows_view_runs(), 0, "N={n}: the add runs the list, not the body of the view that shows it");
        // The rows that stay keep their facts and selection; the old top row's new edge line is a repaint.
        let new = layer(u32::try_from(n + 1).expect("few layers"));
        built.sort_unstable();
        assert_eq!(built, vec![new], "N={n}: the click runs the new layer's row once, and no other");
        // The band: the rows in view, the overscan beyond them (half as many) and the row the new one pushes out.
        assert!(added.frame.band_rows <= rows + rows / 2 + 1, "N={n}: the reconcile visits at most the band: {added:?}");
        assert_eq!(place(&h, top), Some(1), "N={n}: {top} moves one place down the set");
        assert!(added.frame.rounds <= 2, "N={n}: the click and the panel's edit, no round for the moved rows: {added:?}");
        assert!(added.frame.runs < rows / 2, "N={n}: no row of the {rows} in the band runs but the new one: {added:?}");
        assert!(added.frame.access_patches + 1 >= rows, "N={n}: the places of the {rows} rows in view are patched: {added:?}");
        assert!(added.frame.access_rebuilds < rows / 2 + 2, "N={n}: no access node of a row that stays is built: {added:?}");
        // The update visits the path to the rows and each moved band row's node (the view is the row's node; the
        // thumbnail is a paint slot of the row) while the row is in view; a band row out of view is left out.
        assert!(added.frame.access_visits <= 2 * rows + 16, "N={n}: the add visits the access nodes of the rows in view: {added:?}");
        // The new band row is one node: its view is the node of the row it shows.
        assert_eq!(added.frame.created, 1, "N={n}: the add creates the new row's node alone: {added:?}");
        runs.push(added.frame.runs);
        access.push((added.frame.access_rebuilds, added.frame.access_patches));
        visits.push(added.frame.access_visits);
    }
    assert_eq!(runs[0], runs[1], "a footer click runs the same nodes at 20 and 600 layers");
    assert_eq!(access[0], access[1], "a footer click builds and patches the same access nodes at 20 and 600 layers");
    // The band is one row longer at 600 layers than the 21 rows there are at 20.
    assert!(visits[0].abs_diff(visits[1]) <= 1, "a footer click visits the same access nodes at 20 and 600 layers: {visits:?}");
}

/// The bench's add: New Layer clicked again and again. Each new layer goes in above the active one (the last new
/// layer, at the top) and is selected, so each click runs the new row alone: the row under it gains its first edge
/// line, which its paint reads from its cursor memo, and its deselect repaints. The new thumbnail's slot reader runs
/// in the click's frame and its picture, ready at once, shows there: the next frame runs nothing. The same nodes at 20
/// and 600 layers.
#[test]
fn repeated_footer_clicks_run_the_new_row_alone_at_any_length() {
    use craft_ui_test_kit::rt::alloc::{installed, thread_allocations};
    let mut counts = Vec::new();
    let mut allocated = Vec::new();
    for n in [20u32, 600] {
        let mut h = panel(n as usize);
        let target = h.get_by_label(NEW_LAYER);
        let mut clicks = Vec::new();
        for k in 0..3 {
            let _ = take_row_runs();
            h.press(&target);
            let pressed = h.last_report();
            let before = thread_allocations();
            h.release(&target);
            let allocations = thread_allocations() - before;
            let added = h.last_report();
            let mut built = take_row_runs();
            let next = h.step_dt(FRAME);
            // The press changes nothing an access node shows; neither does the thumbnail that lands next, in a row above
            // the view.
            assert_eq!(pressed.frame.access_visits, 0, "N={n}: the press of click {k} visits no access node: {pressed:?}");
            assert_eq!(next.frame.access_visits, 0, "N={n}: the frame after click {k} visits no access node: {next:?}");
            assert_eq!(h.state().doc.layers.len() as u32, n + 1 + k, "N={n}: click {k} adds one layer");
            // The row under the new one (the old top row, then the last new layer) was the top row, with no edge line
            // above it: the line that now lies under the new layer and its deselect are repaints.
            assert_eq!(built, vec![layer(n + 1 + k)], "N={n}: click {k} runs the new row alone: {added:?}");
            // Each node that runs records its paint once: the new row, selected, keeps no second look with its facts off.
            assert_eq!(added.frame.paints, added.frame.runs, "N={n}: click {k} records each paint once: {added:?}");
            // The new row reserves its thumbnail's slot, whose reader runs once in the click's frame and fills it with
            // the picture, which the frame uploads.
            assert_eq!(added.frame.slot_reads, 1, "N={n}: click {k} reads the new thumbnail's slot once: {added:?}");
            assert_eq!(added.render.images_uploaded, 1, "N={n}: click {k} shows the new picture in its frame: {added:?}");
            let after = (next.ran, next.frame.restarts, next.frame.runs, next.frame.slot_reads);
            assert_eq!(after, (false, 0, 0, 0), "N={n}: the frame after click {k} runs nothing: {next:?}");
            let reached = take_row_runs();
            assert!(reached.is_empty(), "N={n}: the frame after click {k} runs no row's view: {reached:?}");
            // The rows the new one pushes down send their own moved nodes alone, not their sub-nodes: what the update
            // holds besides those is the same at any length.
            let sent = added.frame.access_nodes - added.frame.access_patches;
            clicks.push((added.frame.runs, added.frame.restarts, added.frame.rounds, added.frame.access_rebuilds, sent));
            allocated.push(allocations);
        }
        counts.push(clicks);
    }
    assert_eq!(counts[0], counts[1], "repeated footer clicks run the same nodes at 20 and 600 layers");
    // What an add allocates is the new row's and the edit's, nothing per layer: the display order the edit walks again
    // fills vectors that grow a few more times at 600 layers.
    assert!(installed(), "the rt binary installs the counting allocator");
    let more_layers = 600 - 20;
    for k in 0..3 {
        let more = allocated[3 + k].saturating_sub(allocated[k]);
        assert!(more * 16 < more_layers, "click {k} allocates nothing per layer: {allocated:?}");
    }
}

#[test]
fn a_top_add_gives_the_row_under_its_line_band_without_running_it() {
    // Layer 1 is the top row, with no edge line above it. New Layer puts a layer above it: the line between them is
    // new, and Layer 1's paint reads its band from its cursor memo. So the add runs the new row alone, and the line then
    // shows the clip cursor under Alt and takes an Alt click, which clips the new layer, with no run of Layer 1's row.
    for n in [20u32, 600] {
        let mut h = panel(n as usize);
        let target = h.get_by_label(NEW_LAYER);
        let _ = take_row_runs();
        let _ = click(&mut h, target);
        let new = n + 1;
        assert_eq!(take_row_runs(), vec![layer(new)], "N={n}: the add runs the new row alone");
        // The first row in view keeps its place, so the new row lies above the view, in the band: scroll it in.
        let first = row(&h, "Layer 1").rect();
        h.wheel_at(first.center(), Vec2::new(0.0, first.height() * 4.0));
        h.settle();
        assert!(!take_row_runs().contains(&layer(1)), "N={n}: scrolling the new row in does not run Layer 1's row");
        let (upper, lower, point) = line(&h, &format!("Layer {new}"), "Layer 1");
        assert_eq!((upper, lower), (new, 1), "N={n}: the new layer lies above Layer 1");
        let at = Target::area(Rect::from_center_size(point, Vec2::splat(1.0)));
        h.hold(Mods::ALT);
        h.hover(&at);
        h.settle();
        assert_eq!(h.cursor_icon(), craft_ui_rt::Cursor::Hidden, "N={n}: under Alt the new line hides the platform cursor");
        assert!(h.painted_pointer().is_some(), "N={n}: under Alt the new line shows the painted clip cursor");
        assert_eq!(take_row_runs(), Vec::<u64>::new(), "N={n}: hovering the new line runs no row");
        let before = selected(&h);
        h.click_at(point);
        h.hold(Mods::NONE);
        h.settle();
        assert!(clipped(&h, new), "N={n}: an Alt click on the new line clips the new layer");
        assert_eq!(selected(&h), before, "N={n}: the Alt click picks no row");
        assert!(!take_row_runs().contains(&layer(1)), "N={n}: Layer 1's row does not run for the line or its clip");
    }
}

#[test]
fn a_second_add_keeps_the_row_under_whose_line_it_moves_and_records_no_look() {
    // With Layer 3 selected, each New Layer goes in above the active layer, under Layer 2, and is selected. The second
    // add moves the line above the first new layer, whose cursor holds, and deselects that layer: its row keeps its node
    // and shows the unselected look its run recorded beside the selected one. So the add runs the new row alone,
    // records no look, reaches no other row's view and evaluates at most the two cursors of the lines it moves.
    let mut counts = Vec::new();
    for n in [20u32, 600] {
        let mut h = panel(n as usize);
        let third = row(&h, "Layer 3");
        h.click(&third);
        let target = h.get_by_label(NEW_LAYER);
        let _ = click(&mut h, target.clone());
        let _ = h.step_dt(FRAME);
        let _ = (take_row_runs(), take_edge_cursors());
        h.hover(&target);
        h.press(&target);
        let pressed = h.last_report();
        h.release(&target);
        let released = h.last_report();
        let next = h.step_dt(FRAME);
        assert_eq!(h.state().doc.layers.len() as u32, n + 2, "N={n}: two adds");
        assert_eq!(take_row_runs(), vec![layer(n + 2)], "N={n}: the second add runs the new row alone: {released:?}");
        // Every cursor memo reads the one document value, so the add evaluates the band's; none changes value.
        let cursors = take_edge_cursors();
        let rows = h.query_all_by_role(accesskit::Role::TreeItem).len() as u32;
        assert!(cursors <= rows + rows / 2 + 1, "N={n}: the add evaluates at most the band's cursors: {cursors} {released:?}");
        assert_eq!(released.frame.band_rows, 1, "N={n}: the add visits the new row alone: {released:?}");
        counts.push((released.frame.runs, released.frame.restarts, released.frame.rounds, released.frame.memo_evals, cursors));
    }
    assert_eq!(counts[0], counts[1], "a second add runs and evaluates the same at 20 and 600 layers");
    println!("runs, restarts, rounds, memo evaluations and cursors of the second add's release: {:?}", counts[0]);
}

#[test]
fn rows_scrolled_out_and_back_leave_the_reads_they_had() {
    // Each band row's lead cell and edge cursor memo live as long as its row: scrolled out, they go with it, and
    // scrolled back, the rows read what they read before.
    let mut counts = Vec::new();
    for n in [100, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 2").rect();
        let shown = h.driver.runtime.store().registrations();
        h.wheel_at(first.center(), Vec2::new(0.0, -first.height() * 40.0));
        h.settle();
        assert!(h.query_by_role_and_label(accesskit::Role::TreeItem, "Layer 2").is_none(), "N={n}: Layer 2 scrolled out");
        h.wheel_at(first.center(), Vec2::new(0.0, first.height() * 40.0));
        h.settle();
        let back = h.driver.runtime.store().registrations();
        assert_eq!(back, shown, "N={n}: the rows scrolled out and back read what they read before");
        counts.push(shown);
    }
    assert_eq!(counts[0], counts[1], "the reads do not grow with the number of layers");
}

/// The texts the text engine shaped in a click on `target` (hover, press and release, one step each) and the two
/// steps after it.
fn click_layouts(h: &mut Harness<App>, target: &Target) -> u32 {
    let mut laid = h.hover(target).last_report().frame.text_layouts;
    laid += h.press(target).last_report().frame.text_layouts;
    laid += h.release(target).last_report().frame.text_layouts;
    for _ in 0..2 {
        laid += h.step_dt(FRAME).frame.text_layouts;
    }
    laid
}

/// A select shapes no text: the selected row's label is the kept layout, drawn in the selection's ink, and the rows
/// it runs take their rects from the list, so no measure lays a label out.
#[test]
fn a_select_shapes_no_text() {
    for n in [20, 600] {
        let mut h = panel(n);
        let selects: Vec<u32> = ["Layer 3", "Layer 5"]
            .iter()
            .map(|label| {
                let target = row(&h, label);
                click_layouts(&mut h, &target)
            })
            .collect();
        assert_eq!(h.state().doc.selection.active, Some(5), "N={n}: the clicks select Layer 5");
        assert_eq!(selects, [0, 0], "N={n}: selecting Layer 3, then Layer 5, shapes no text");
    }
}

#[test]
fn a_row_run_shapes_each_painted_text_once() {
    for n in [20, 600] {
        let mut h = panel(n);
        h.state_mut().doc.edit(|tree| tree.layer_mut(7).info.name = String::from("Renamed"));
        let mut renamed = h.step_dt(FRAME).frame.text_layouts;
        renamed += h.step_dt(FRAME).frame.text_layouts;
        let _ = row(&h, "Renamed");
        assert_eq!(renamed, 1, "N={n}: the renamed row shapes its new label once");
    }
}

#[test]
fn a_footer_click_that_edits_nothing_keeps_the_list_by_its_key() {
    // Delete Layer, which this app ignores. The click's rounds reach the button through the panel's view and find the
    // list's key unchanged (its selection is keyed by value), so the list keeps its content: it visits no band row and
    // runs no step 5.
    for n in [20, 600] {
        let mut h = panel(n);
        let target = h.get_by_label("Delete Layer");
        take_row_counts();
        let mut visits = h.hover(&target).last_report().frame.band_rows;
        visits += h.press(&target).last_report().frame.band_rows;
        visits += h.release(&target).last_report().frame.band_rows;
        let measures = take_collection_measures();
        assert_eq!(h.state().doc.layers.len(), n, "N={n}: the app ignores Delete Layer");
        assert_eq!(visits, 0, "N={n}: the list visits no band row");
        assert_eq!(measures, Vec::new(), "N={n}: the list runs no step 5");
    }
}

#[test]
fn a_row_press_runs_each_band_row_at_most_once_and_runs_no_list_content() {
    // The list's instance takes the press and calls the panel's handler at event time: the build pass that follows
    // restarts only the rows whose facts or selection moved.
    let mut costs = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 3");
        h.hover(&target);
        let _ = (take_row_runs(), take_panel_runs(), take_footer_runs());
        h.press(&target);
        let pressed = h.last_report();
        let mut placed = take_row_runs();
        let all = placed.len();
        placed.dedup();
        assert_eq!(placed.len(), all, "N={n}: no row runs twice in the press: {placed:?}");
        assert_eq!(pressed.frame.band_rows, 0, "N={n}: the list's content does not run: {pressed:?}");
        // The press moves the lead; the release picks the row.
        assert_eq!(take_footer_runs(), 0, "N={n}: the press moves no footer fact, so the footer does not run: {pressed:?}");
        assert_eq!(take_panel_runs(), 0, "N={n}: the panel's view does not run at the press: {pressed:?}");
        h.release(&target);
        let released = h.last_report();
        // The first selection enables Delete and the mask button: the footer's view runs alone, not the panel's.
        assert_eq!(take_footer_runs(), 1, "N={n}: the footer, whose facts moved, runs once at the release: {released:?}");
        assert_eq!(take_panel_runs(), 0, "N={n}: the panel's view does not run at the release: {released:?}");
        costs.push((pressed.frame.rounds, all));
    }
    assert_eq!(costs[0], costs[1], "a row press takes the same rounds and runs the same rows at 20 and 600 layers");
}

#[test]
fn an_idle_window_runs_no_frame_once_the_thumbnails_have_landed() {
    for n in [20, 600] {
        let mut h = panel(n);
        for step in 0..5 {
            let report = h.step_dt(FRAME);
            assert!(!report.ran && report.frame.runs == 0, "N={n}, idle step {step}: nothing runs: {report:?}");
        }
    }
}

#[test]
fn a_landing_thumbnail_fills_its_slot_and_runs_no_node() {
    // Few enough layers that every row shows, so the access tree lists every row the band built.
    for n in [5, 10] {
        let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, app(n));
        // One picture a frame: the first frame shows one, and every other waits for upload room and lands later.
        h.driver.runtime.store_and_images_mut().1.set_upload_budget(1);
        let (mut runs, mut restarts, mut fills, mut uploads) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for step in 0..30 {
            let report = h.step_dt(FRAME);
            if !report.ran {
                break;
            }
            if step == 0 {
                let _ = take_row_runs();
            }
            runs.push(report.frame.runs);
            restarts.push(report.frame.restarts);
            fills.push(report.frame.slot_reads);
            uploads.push(report.render.images_uploaded);
        }
        let rows = h.query_all_by_role(accesskit::Role::TreeItem).len() as u32;
        // The first frame builds the panel and reads each row's thumbnail slot once; each later one runs the readers of
        // the pictures still waiting, which fill their slots, and runs no node.
        assert_eq!(fills.first().copied(), Some(rows), "N={n}: the first frame reads every row's thumbnail slot once: {fills:?}");
        assert!(runs.len() < 30, "N={n}: the frames end once every picture has landed: {fills:?}");
        assert_eq!(h.driver.runtime.store_and_images_mut().1.waiting(), 0, "N={n}: no picture waits for the image store");
        assert!(uploads.iter().all(|&u| u <= 1), "N={n}: a frame uploads one image at most: {uploads:?}");
        let landed: u32 = fills.iter().skip(1).sum();
        assert!(landed >= rows - 1, "N={n}: every picture the first frame had no room for lands with a fill of its slot: {fills:?}");
        let ran: u32 = runs.iter().skip(1).sum::<u32>() + restarts.iter().skip(1).sum::<u32>();
        assert_eq!(ran, 0, "N={n}: no landing runs or restarts a node: {runs:?} {restarts:?}");
        assert_eq!(take_row_runs(), Vec::<u64>::new(), "N={n}: no landing runs a row's view");
    }
}

#[test]
fn a_rows_eye_flips_its_layer_from_a_click_and_from_its_toggle_node() {
    let mut h = panel(20);
    let visible = |h: &Harness<App>| h.state().doc.layers.iter().find(|layer| layer.id == 3).map(|layer| layer.info.visible);
    assert_eq!(visible(&h), Some(true), "Layer 3 starts visible");
    let eye = h.get_by_label("Visibility Layer 3");
    click(&mut h, eye);
    assert_eq!(visible(&h), Some(false), "a click on the eye hides Layer 3");
    let eye = h.get_by_label("Visibility Layer 3");
    h.access(accesskit::Action::Click, &eye);
    h.step();
    assert_eq!(visible(&h), Some(true), "an assistive technology's click on the eye's node shows Layer 3 again");
}

#[test]
fn a_reorder_drag_runs_nothing_while_its_drop_result_holds_and_the_same_nodes_at_any_length_when_it_changes() {
    let mut changed = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let from = row(&h, "Layer 3").rect();
        let over = row(&h, "Layer 6").rect();
        let at = |share: f32| Target::area(Rect::from_center_size(Pos2::new(over.center().x, over.min.y + over.height() * share), Vec2::splat(1.0)));
        h.drag_hold_at(from.center(), Vec2::new(0.0, 12.0));
        // Into the top half of the row: the drop lands before it. Moves that stay in that half keep the result.
        h.hover(&at(0.2));
        let _ = (take_previews(), take_rows_view_runs());
        let mut held = Vec::new();
        for share in [0.25, 0.3, 0.35, 0.4] {
            h.hover(&at(share));
            held.push(h.last_report().frame.runs);
        }
        assert!(held.iter().all(|&runs| runs == 0), "N={n}: a drag move that keeps the drop result runs nothing: {held:?}");
        assert_eq!((take_previews(), take_rows_view_runs()), (0, 0), "N={n}: a drop result that holds sends no preview");
        // Into the bottom half: the drop lands after the row, and the list runs. Its pending drop changed, so the view
        // that shows it runs in the same frame and sends the panel's drop preview.
        h.hover(&at(0.8));
        let moved = h.last_report();
        assert!(moved.frame.runs > 0, "N={n}: a move that changes the drop result runs the list: {moved:?}");
        assert_eq!(take_previews(), 1, "N={n}: the changed drop result reaches the panel as a preview in its frame");
        assert_eq!(take_rows_view_runs(), 1, "N={n}: the changed drop result runs the view that shows the list once");
        changed.push(moved.frame.runs);
        h.release_at(at(0.8).center());
    }
    assert_eq!(changed[0], changed[1], "a drop result change runs the same nodes at 20 and 600 layers: {changed:?}");
}

#[test]
fn a_selecting_press_builds_only_to_record_a_look_and_repaints_the_row_it_selects() {
    // Nothing is selected yet: the press moves the lead to Layer 3 at event time, which the row's paint reads: the
    // frame repaints that row and builds only to record its lead look; the release picks it.
    let mut rounds = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 3");
        h.hover(&target);
        let _ = take_row_runs();
        h.press(&target);
        let pressed = h.last_report();
        let built = take_row_runs();
        // It builds nothing: the row's values are keyed by its lead fact.
        assert_eq!((pressed.frame.rounds, pressed.frame.painted), (0, 1), "N={n}: a selecting press repaints its row alone: {pressed:?}");
        no_row_runs(n, "the press", &built, &[pressed]);
        rounds.push(pressed.frame.rounds);
        h.release(&target);
        assert_eq!(h.state().doc.selection.active, Some(3), "N={n}: the click selects Layer 3");
    }
    assert_eq!(rounds[0], rounds[1], "a selecting press takes as many rounds at 20 as at 600 layers");
}

#[test]
fn a_selecting_press_builds_nothing_and_repaints_the_rows_whose_lead_flipped() {
    // The list's instance moves the lead at event time from the selected row to the pressed one, which the two rows'
    // paint reads: the frame repaints them and builds nothing. The release picks the pressed row.
    let mut rounds = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 2");
        h.click(&first);
        let target = row(&h, "Layer 3");
        h.hover(&target);
        let _ = take_row_runs();
        h.press(&target);
        let pressed = h.last_report();
        let built = take_row_runs();
        assert_eq!(
            (pressed.frame.rounds, pressed.frame.painted),
            (0, 2),
            "N={n}: a selecting press repaints the rows the lead leaves and takes: {pressed:?}"
        );
        rounds.push(pressed.frame.rounds);
        no_row_runs(n, "the press", &built, &[pressed]);
        h.release(&target);
        assert_eq!(h.state().doc.selection.active, Some(3), "N={n}: the click selects Layer 3");
    }
    assert_eq!(rounds[0], rounds[1], "a selecting press takes as many passes at 20 as at 600 layers");
}

#[test]
fn a_release_that_resolves_nothing_runs_nothing() {
    // A Shift press extends the selection on the press itself; its release leaves nothing to resolve.
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 3");
        h.click(&first);
        let target = row(&h, "Layer 5");
        h.hover(&target);
        h.hold(Mods::SHIFT);
        h.press(&target);
        h.release(&target);
        let released = h.last_report();
        h.hold(Mods::NONE);
        assert_eq!((released.frame.rounds, released.frame.runs), (0, 0), "N={n}: the release builds nothing: {released:?}");
    }
}

#[test]
fn a_footer_press_runs_nothing_and_its_release_adds_the_layer_in_one_round() {
    for n in [20, 600] {
        let mut h = panel(n);
        let target = h.get_by_label(NEW_LAYER);
        h.hover(&target);
        h.press(&target);
        let pressed = h.last_report();
        assert_eq!(pressed.frame.rounds, 0, "N={n}: the button's instance takes the press: {pressed:?}");
        assert_eq!(pressed.frame.runs, 0, "N={n}: a press on New Layer runs no node: {pressed:?}");
        let _ = take_row_runs();
        h.release(&target);
        let released = h.last_report();
        let mut built = take_row_runs();
        assert_eq!(h.state().doc.layers.len(), n + 1, "N={n}: New Layer adds one layer");
        assert_eq!(released.frame.rounds, 1, "N={n}: the handler runs at the click, so the edit's round is the only one: {released:?}");
        // The old top row's edge line, which now lies under the new layer, is a repaint.
        assert_eq!(built, vec![layer(u32::try_from(n + 1).expect("few layers"))], "N={n}: the release runs the new layer's row alone: {built:?}");
    }
}

#[test]
fn an_add_pick_reruns_no_view_but_what_its_edit_reads_demand() {
    // With Layer 2 selected, New Layer's click reaches the panel's handler at event time, and its edit adds a selected
    // layer above Layer 2. That moves the list's order, the two rows' selection and Layer 2's edge line, not the
    // footer's facts: the round runs the new row alone (Layer 2's line keeps its cursor, and its deselect is a
    // repaint), restarts the list's own view, and leaves the panel's and the footer's views kept.
    let mut costs = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 2");
        h.click(&first);
        let target = h.get_by_label(NEW_LAYER);
        h.hover(&target);
        h.press(&target);
        let _ = (take_row_runs(), take_panel_runs(), take_footer_runs());
        h.release(&target);
        let released = h.last_report();
        let mut built = take_row_runs();
        let (panel, footer) = (take_panel_runs(), take_footer_runs());
        assert_eq!(h.state().doc.layers.len(), n + 1, "N={n}: New Layer adds one layer");
        built.sort_unstable();
        let expect = vec![layer(u32::try_from(n + 1).expect("few layers"))];
        assert_eq!(built, expect, "N={n}: the new row runs once, and Layer 2's, whose edge line it moves, not at all: {released:?}");
        assert_eq!(footer, 0, "N={n}: the footer's facts hold, so its view does not run: {released:?}");
        assert_eq!(panel, 0, "N={n}: the list's own view restarts for its new order; the panel's view does not run: {released:?}");
        assert_eq!(released.frame.rounds, 1, "N={n}: the edit's round alone: {released:?}");
        costs.push((panel, released.frame.restarts, released.frame.scopes, released.frame.runs));
    }
    assert_eq!(costs[0], costs[1], "an add pick runs the same views and nodes at 20 and 600 layers");
}

#[test]
fn scrolling_builds_at_most_one_row_per_row_scrolled_and_runs_no_kept_row() {
    let mut per_size = Vec::new();
    for n in [100, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 2").rect();
        let step = first.height();
        let _ = take_row_runs();
        let steps = 6;
        let mut restarts = 0;
        for _ in 0..steps {
            h.wheel_at(first.center(), Vec2::new(0.0, -step));
            restarts += h.last_report().frame.restarts;
            h.step();
        }
        let built = take_row_runs();
        let mut distinct = built.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), built.len(), "N={n}: no row is built twice: {built:?}");
        assert!(built.len() <= steps, "N={n}: a row scrolled brings at most one new row into the band: {built:?}");
        assert!(restarts as usize <= built.len(), "N={n}: no kept row restarts: {restarts} restarts for {built:?}");
        per_size.push(built);
    }
    assert_eq!(per_size[0], per_size[1], "the same rows enter the band at 100 and 600 layers");
}

#[test]
fn a_rename_keystroke_restarts_nothing_and_repaints_and_shapes_one_text() {
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 4");
        h.click(&target);
        h.key_press(Key::F2);
        h.settle();
        h.type_text("S");
        let typed = h.type_text("k").last_report();
        assert_eq!((typed.frame.restarts, typed.frame.runs), (0, 0), "N={n}: a keystroke runs no view and no node: {typed:?}");
        assert_eq!(typed.frame.painted, 1, "N={n}: a keystroke repaints the field's text node alone: {typed:?}");
        assert_eq!(typed.frame.text_layouts, 1, "N={n}: a keystroke shapes the field's new text alone: {typed:?}");
    }
}

#[test]
fn a_rename_commit_runs_the_renamed_row_alone() {
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 4");
        h.click(&target);
        h.key_press(Key::F2);
        h.settle();
        h.type_text("Sky");
        let _ = take_row_runs();
        h.key_press(Key::Enter);
        h.settle();
        let built = take_row_runs();
        assert_eq!(h.state().doc.layers.iter().find(|layer| layer.id == 4).map(|layer| layer.info.name.as_str()), Some("Sky"));
        assert_eq!(built, vec![layer(4)], "N={n}: the commit runs the renamed row once and no other");
    }
}

#[test]
fn a_reorder_drop_runs_no_row() {
    for n in [20, 600] {
        let mut h = panel(n);
        let from = row(&h, "Layer 3").rect();
        let over = row(&h, "Layer 6").rect();
        h.drag_hold_at(from.center(), Vec2::new(0.0, 12.0));
        let at = Pos2::new(over.center().x, over.min.y + over.height() * 0.8);
        h.hover(&Target::area(Rect::from_center_size(at, Vec2::splat(1.0))));
        let _ = take_row_runs();
        h.release_at(at);
        let released = h.last_report();
        assert_eq!(take_row_runs(), Vec::<u64>::new(), "N={n}: the drop runs no row; the moved rows keep their nodes: {released:?}");
    }
}

#[test]
fn a_toggle_press_calls_the_handler_once_and_runs_only_the_toggled_row() {
    for n in [20, 600] {
        let mut h = panel(n);
        let eye = h.get_by_label("Visibility Layer 3");
        let _ = take_row_runs();
        h.click(&eye);
        let toggled = h.last_report();
        let visible = h.state().doc.layers.iter().find(|layer| layer.id == 3).map(|layer| layer.info.visible);
        assert_eq!(visible, Some(false), "N={n}: the press hides Layer 3");
        assert_eq!(take_row_runs(), vec![layer(3)], "N={n}: only the toggled row runs: {toggled:?}");
        assert_eq!(toggled.frame.band_rows, 0, "N={n}: the list's content does not run: {toggled:?}");
    }
}

#[test]
fn an_add_builds_no_rows_toggle_cells_and_a_toggle_press_builds_its_rows_alone() {
    // The list's instance keeps which toggle columns are open in each band row, and a press builds the cells of the row
    // it lands on. So an add builds no row's toggle cells, and a press on an eye builds one row's, at any length.
    for n in [20, 600] {
        let mut h = panel(n);
        let _ = take_toggle_rows_built();
        let target = h.get_by_label(NEW_LAYER);
        click(&mut h, target);
        assert_eq!(h.state().doc.layers.len(), n + 1, "N={n}: New Layer adds one layer");
        assert_eq!(take_toggle_rows_built(), 0, "N={n}: the add builds no row's toggle cells");
        let eye = h.get_by_label("Visibility Layer 3");
        h.click(&eye);
        let visible = h.state().doc.layers.iter().find(|layer| layer.id == 3).map(|layer| layer.info.visible);
        assert_eq!(visible, Some(false), "N={n}: the press hides Layer 3");
        assert_eq!(take_toggle_rows_built(), 1, "N={n}: the press builds the toggle cells of its row alone");
    }
}

#[test]
fn a_modified_thumbnail_click_loads_instead_of_selecting() {
    let mut h = panel(20);
    let first = row(&h, "Layer 2");
    h.click(&first);
    let at = thumbnail(&h, "Layer 3");
    h.hold(Mods::ALT);
    h.click(&at);
    h.hold(Mods::NONE);
    assert_eq!(h.state().doc.selection.active, Some(2), "an Alt click on a pixel thumbnail acts on its own and selects nothing");
}

/// The pixel thumbnail of the row `label`: right of the eye and lock columns.
fn thumbnail(h: &Harness<App>, label: &str) -> Target {
    let row = row(h, label).rect();
    Target::area(Rect::from_center_size(Pos2::new(row.min.x + 72.0, row.center().y), Vec2::splat(1.0)))
}

#[test]
fn a_cmd_click_on_a_thumbnail_that_loads_nothing_toggles_the_row() {
    for n in [20, 600] {
        let mut state = app(n);
        state.doc.edit(|tree| tree.layer_mut(3).info.thumb_loads_selection = false);
        let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, state);
        h.settle();
        let first = row(&h, "Layer 2");
        h.click(&first);
        let at = thumbnail(&h, "Layer 3");
        h.hold(Mods::CMD);
        h.click(&at);
        h.hold(Mods::NONE);
        assert_eq!(
            h.state().doc.selection.layers,
            vec![2, 3],
            "N={n}: Cmd on a thumbnail that loads nothing is not claimed: the row toggles into the selection"
        );
    }
}

fn right_click(h: &mut Harness<App>, target: &Target) {
    let at = target.center();
    h.send(Input::mouse_move(at)).run();
    for phase in [PointerPhase::Down, PointerPhase::Up] {
        h.send(Input::pointer(Contact { button: PointerButton::Secondary, ..Contact::MOUSE }, phase, at)).run();
    }
}

#[test]
fn a_right_click_on_an_unselected_row_selects_it_and_opens_the_row_menu_until_escape() {
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 2");
        h.click(&first);
        assert!(h.query_by_label(ROW_MENU_ITEM).is_none(), "n={n}: no menu before the right-click");
        let target = row(&h, "Layer 4");
        right_click(&mut h, &target);
        h.run_to_rest();
        assert_eq!(h.state().doc.selection.active, Some(4), "n={n}: the right-click selects the row it lands on");
        let item = h.query_by_label(ROW_MENU_ITEM).unwrap_or_else(|| panic!("n={n}: the row menu opens"));
        assert!(
            item.rect().min.y < target.rect().max.y,
            "n={n}: the menu opens at the pointer, above the row's bottom edge: {:?} under {:?}",
            item.rect(),
            target.rect()
        );
        h.key_press(Key::Escape);
        h.run_to_rest();
        assert!(h.query_by_label(ROW_MENU_ITEM).is_none(), "n={n}: Escape closes the menu");
        assert_eq!(h.state().doc.selection.active, Some(4), "n={n}: closing the menu keeps the selection");
    }
}

#[test]
fn a_thumbnail_load_setting_edit_runs_its_row_alone_and_moves_the_claim() {
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 2");
        h.click(&first);
        h.settle();
        let _ = take_row_runs();
        h.state_mut_quiet().doc.edit(|tree| tree.layer_mut(3).info.thumb_loads_selection = false);
        h.settle();
        assert_eq!(take_row_runs(), vec![layer(3)], "N={n}: the edit runs Layer 3's row once and no other");
        let at = thumbnail(&h, "Layer 3");
        h.hold(Mods::CMD);
        h.click(&at);
        h.hold(Mods::NONE);
        assert_eq!(h.state().doc.selection.layers, vec![2, 3], "N={n}: the row's claim follows the edit: the Cmd click toggles the row");
    }
}

/// The panel over `n` flat layers with Layer 1 selected and active, as the experiment's document starts.
fn panel_first_selected(n: usize) -> Harness<App> {
    let mut state = app(n);
    state.doc.edit(|tree| tree.selection = LayerSelection::new(vec![1], Some(1), LayerPart::Pixels));
    let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, state);
    h.settle();
    h
}

/// The name of the node assistive technologies see as focused.
fn access_focus(h: &Harness<App>) -> Option<String> {
    h.focused().map(|node| node.label)
}

#[test]
fn tab_into_the_list_and_an_eye_click_put_the_access_focus_on_the_lead_row() {
    for n in [20, 600] {
        let mut h = panel_first_selected(n);
        h.key_press(Key::Tab);
        h.settle();
        assert_eq!(access_focus(&h).as_deref(), Some("Layer 1"), "N={n}: Tab into the list focuses its lead row, the active layer");
        let mut h = panel_first_selected(n);
        let eye = h.get_by_label("Visibility Layer 3");
        h.click(&eye);
        h.settle();
        assert_eq!(access_focus(&h).as_deref(), Some("Layer 1"), "N={n}: an eye click focuses the list at its lead row");
    }
}

#[test]
fn a_cmd_click_moves_the_lead_to_the_clicked_row() {
    for n in [20, 600] {
        let mut h = panel_first_selected(n);
        let second = row(&h, "Layer 2");
        h.click(&second);
        let fifth = row(&h, "Layer 5");
        h.hold(Mods::SHIFT);
        h.click(&fifth);
        let third = row(&h, "Layer 3");
        h.hold(Mods::CMD);
        h.click(&third);
        h.hold(Mods::NONE);
        h.settle();
        assert_eq!(h.state().doc.selection.layers, vec![2, 4, 5], "N={n}: the Cmd click takes Layer 3 out of the selection");
        assert_eq!(access_focus(&h).as_deref(), Some("Layer 3"), "N={n}: the Cmd click moves the lead to Layer 3, the active layer stays");
    }
}

#[test]
fn a_double_click_on_a_name_opens_its_rename_with_the_focus_in_the_field() {
    for n in [20, 600] {
        let mut h = panel_first_selected(n);
        let target = row(&h, "Layer 4");
        h.click(&target);
        h.click(&target);
        h.settle();
        let focused = h.focused();
        assert_eq!(
            focused.as_ref().map(|node| node.role),
            Some(accesskit::Role::TextInput),
            "N={n}: the rename field has the focus, not the row: {focused:?}"
        );
        h.type_text("Sky");
        h.key_press(Key::Enter);
        h.settle();
        assert_eq!(h.state().doc.layers.iter().find(|layer| layer.id == 4).map(|layer| layer.info.name.as_str()), Some("Sky"));
    }
}

#[test]
fn a_drag_of_an_unselected_row_keeps_the_selection() {
    for n in [20, 600] {
        let mut h = panel_first_selected(n);
        let from = row(&h, "Layer 2").rect();
        let over = row(&h, "Layer 6").rect();
        h.drag_hold_at(from.center(), Vec2::new(0.0, 12.0));
        let at = Pos2::new(over.center().x, over.min.y + over.height() * 0.8);
        h.hover(&Target::area(Rect::from_center_size(at, Vec2::splat(1.0))));
        h.release_at(at);
        h.settle();
        let selection = &h.state().doc.selection;
        assert_eq!((selection.layers.clone(), selection.active), (vec![1], Some(1)), "N={n}: the drag picks nothing");
    }
}

#[test]
fn new_layer_from_the_footer_scrolls_nothing_when_the_rows_fit() {
    let mut h = panel_first_selected(12);
    let first = row(&h, "Layer 2").rect();
    for dy in [-120.0, -120.0, 60.0] {
        h.wheel_at(first.center(), Vec2::new(0.0, dy));
        h.settle();
    }
    let list = h.get_by_role(accesskit::Role::List).rect();
    assert_eq!(row(&h, "Layer 1").rect().min.y, list.min.y, "twelve rows fit: the wheel scrolls nothing");
    let target = h.get_by_label(NEW_LAYER);
    h.click(&target);
    h.settle();
    let list = h.get_by_role(accesskit::Role::List).rect();
    assert_eq!(row(&h, "Layer 13").rect().min.y, list.min.y, "the new layer is the first row, at the list's top");
    assert_eq!(row(&h, "Layer 1").rect().min.y, list.min.y + first.height(), "Layer 1 follows it");
}

#[test]
fn a_click_on_the_empty_space_under_the_rows_clears_the_selection() {
    // The empty space shows only while the rows fit: twelve layers.
    let mut h = panel_first_selected(12);
    let second = row(&h, "Layer 2");
    h.click(&second);
    let fifth = row(&h, "Layer 5");
    h.hold(Mods::SHIFT);
    h.click(&fifth);
    h.hold(Mods::NONE);
    assert_eq!(h.state().doc.selection.layers.len(), 4, "Shift extends the selection to Layers 2 to 5");
    let list = h.get_by_role(accesskit::Role::List).rect();
    let last = h.query_all_by_role(accesskit::Role::TreeItem).iter().map(|item| item.rect().max.y).fold(f32::MIN, f32::max);
    assert!(last > list.min.y && list.max.y - last > 8.0, "the rows leave empty space under them: {last} in {list:?}");
    let empty = Rect::from_center_size(Pos2::new(list.center().x, (last + list.max.y) * 0.5), Vec2::splat(1.0));
    h.click(&Target::area(empty));
    h.settle();
    let selection = &h.state().doc.selection;
    assert_eq!((selection.layers.clone(), selection.active), (Vec::new(), None), "a click on the empty space clears the selection");
}

#[test]
fn an_alt_drag_that_duplicates_a_row_keeps_the_lead_on_the_dragged_row() {
    for n in [20, 600] {
        let mut h = panel_first_selected(n);
        let from = row(&h, "Layer 4").rect();
        let over = row(&h, "Layer 9").rect();
        h.hold(Mods::ALT);
        h.drag_hold_at(from.center(), Vec2::new(0.0, 12.0));
        let at = Pos2::new(over.center().x, over.min.y + over.height() * 0.75);
        h.hover(&Target::area(Rect::from_center_size(at, Vec2::splat(1.0))));
        h.release_at(at);
        h.hold(Mods::NONE);
        h.settle();
        assert!(h.state().doc.layers.iter().any(|layer| layer.info.name == "Layer 4 copy"), "N={n}: the Alt drop duplicates Layer 4");
        assert_eq!(access_focus(&h).as_deref(), Some("Layer 4"), "N={n}: the lead stays on the row the drag pressed");
    }
}

#[test]
fn f2_after_a_committed_rename_opens_a_field_that_takes_typing() {
    for n in [20, 600] {
        let mut h = panel_first_selected(n);
        let fourth = row(&h, "Layer 4");
        h.click(&fourth);
        h.click(&fourth);
        h.settle();
        h.type_text("Sky");
        h.key_press(Key::Enter);
        h.settle();
        let sixth = row(&h, "Layer 6");
        h.click(&sixth);
        h.key_press(Key::F2);
        h.settle();
        for (typed, shown) in [("z", "z"), ("y", "zy")] {
            h.type_text(typed);
            h.settle();
            let field = h.query_all_by_role(accesskit::Role::TextInput).into_iter().next();
            assert_eq!(
                field.as_ref().and_then(|field| field.value.clone()).as_deref(),
                Some(shown),
                "N={n}: the typing replaces the selected name: {field:?}"
            );
        }
        h.key_press(Key::Escape);
        h.settle();
        assert!(h.query_all_by_role(accesskit::Role::TextInput).is_empty(), "N={n}: Escape closes the field");
        assert!(h.state().doc.layers.iter().any(|layer| layer.info.name == "Layer 6"), "N={n}: Escape keeps the name");
        assert_eq!(access_focus(&h).as_deref(), Some("Layer 6"), "N={n}: the focus goes back to the renamed row");
    }
}

/// The rows that ran in a click on the row `label` with `mods` held, the pointer's move onto it included: the move is
/// the step that brings the modifier change.
fn modified_click_runs(h: &mut Harness<App>, label: &str, mods: Mods) -> (Vec<u64>, [StepReport; 2]) {
    let target = row(h, label);
    let _ = take_row_runs();
    h.hold(mods);
    h.press(&target);
    let pressed = h.last_report();
    h.release(&target);
    let released = h.last_report();
    h.hold(Mods::NONE);
    let mut runs = take_row_runs();
    runs.sort_unstable();
    (runs, [pressed, released])
}

fn selected(h: &Harness<App>) -> Vec<u32> {
    let mut ids = h.state().doc.selection.layers.clone();
    ids.sort_unstable();
    ids
}

#[test]
fn a_modifier_change_over_the_list_runs_no_row_and_moves_the_thumbnails_cursor() {
    // The thumbnail's load cursors are declared for their modifiers, and ui-rt picks the cursor again when the
    // modifiers change: no band row reads the modifiers.
    for n in [20, 600] {
        let mut h = panel(n);
        let at = thumbnail(&h, "Layer 3");
        h.hover(&at);
        h.settle();
        let plain = h.cursor_icon();
        let _ = take_row_runs();
        for mods in [Mods::CMD, Mods::NONE, Mods::ALT, Mods::SHIFT, Mods::NONE] {
            h.send(Input::Modifiers(mods));
            let changed = h.last_report();
            assert_eq!(take_row_runs(), Vec::<u64>::new(), "N={n}: a change to {mods:?} runs no row: {changed:?}");
            let hand = craft_ui_rt::Cursor::Icon(craft_behavior::CursorIcon::PointingHand);
            let expected = if mods == Mods::CMD { hand } else { plain };
            assert_eq!(h.cursor_icon(), expected, "N={n}: with {mods:?} the thumbnail shows its load cursor only under Cmd");
        }
    }
}

#[test]
fn a_shift_click_a_cmd_click_and_a_plain_click_run_no_row() {
    let mut counts = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 3");
        h.click(&first);
        let (shift, reports) = modified_click_runs(&mut h, "Layer 6", Mods::SHIFT);
        assert_eq!(selected(&h), vec![3, 4, 5, 6], "N={n}: Shift extends the selection from Layer 3 to Layer 6");
        no_row_runs(n, "the Shift click", &shift, &reports);
        let (cmd, reports) = modified_click_runs(&mut h, "Layer 8", Mods::CMD);
        assert_eq!(selected(&h), vec![3, 4, 5, 6, 8], "N={n}: Cmd adds Layer 8");
        no_row_runs(n, "the Cmd click", &cmd, &reports);
        let (plain, reports) = modified_click_runs(&mut h, "Layer 10", Mods::NONE);
        assert_eq!(selected(&h), vec![10], "N={n}: a plain click selects Layer 10 alone");
        no_row_runs(n, "the plain click", &plain, &reports);
        counts.push((shift, cmd, plain));
    }
    assert_eq!(counts[0], counts[1], "the clicks run the same rows the same number of times at 20 and 600 layers");
}

#[test]
fn a_select_builds_the_apps_selection_once_per_write_at_any_length() {
    // Every band row's selection and facts memos, the list's lead and the press's pick read the panel's one selection
    // memo, so each click's one write builds the app's selection once, however long the list.
    for n in [20, 600] {
        let mut h = panel(n);
        let _ = take_selection_builds();
        let third = row(&h, "Layer 3");
        h.click(&third);
        let plain = take_selection_builds();
        let eighth = row(&h, "Layer 8");
        h.hold(Mods::SHIFT);
        h.click(&eighth);
        let extended = take_selection_builds();
        let fifth = row(&h, "Layer 5");
        h.hold(Mods::CMD);
        h.click(&fifth);
        h.hold(Mods::NONE);
        let toggled = take_selection_builds();
        let selection = &h.state().doc.selection.layers;
        assert!(
            selection.contains(&8) && !selection.contains(&5),
            "N={n}: the clicks extend the selection to Layer 8 and take Layer 5 out: {selection:?}"
        );
        assert_eq!((plain, extended, toggled), (1, 1, 1), "N={n}: a click, a Shift click and a Cmd click each build the selection once");
    }
}

#[test]
fn a_rename_builds_the_selection_once_and_evaluates_no_rows_selection() {
    for n in [20, 600] {
        let mut h = panel(n);
        let (_, _) = (take_selection_builds(), take_row_selections());
        h.state_mut().doc.edit(|tree| tree.layer_mut(7).info.name = String::from("Renamed"));
        h.step();
        let _ = row(&h, "Renamed");
        assert_eq!(take_selection_builds(), 1, "N={n}: the document write builds the selection once");
        assert_eq!(take_row_selections(), Vec::new(), "N={n}: the selection holds, so no band row's selection memo evaluates");
    }
}

#[test]
fn a_shift_cmd_range_click_builds_the_selection_once() {
    // Shift+Cmd adds the rows from the anchor to the clicked row: the pick tests every row of the order against the
    // selection memo at the event, and only the write that follows builds the app's selection.
    for n in [20, 600] {
        let mut h = panel(n);
        let third = row(&h, "Layer 3");
        h.click(&third);
        let _ = take_selection_builds();
        let seventh = row(&h, "Layer 7");
        h.hold(Mods { shift: true, ..Mods::CMD });
        h.click(&seventh);
        h.hold(Mods::NONE);
        let selection = &h.state().doc.selection.layers;
        assert!(selection.contains(&3) && selection.contains(&7) && selection.len() == 5, "N={n}: Layers 3 to 7 are selected: {selection:?}");
        assert_eq!(take_selection_builds(), 1, "N={n}: the range click builds the selection once, for its write");
    }
}

#[test]
fn a_host_footer_pick_adds_the_layer_in_one_round_at_any_length() {
    let mut costs = Vec::new();
    for n in [20, 600] {
        let mut h = Harness::builder().with_size(PANEL).build_ui_state(host_footer_view, app(n));
        h.settle();
        let target = h.get_by_label(HOST_NEW_LAYER);
        h.hover(&target);
        h.press(&target);
        let _ = take_row_runs();
        h.release(&target);
        let released = h.last_report();
        let built = take_row_runs();
        assert_eq!(h.state().doc.layers.len(), n + 1, "N={n}: the host's New Layer adds one layer");
        assert_eq!(released.frame.rounds, 1, "N={n}: the pick runs at the click, so the edit's round is the only one: {released:?}");
        costs.push((released.frame.rounds, released.frame.restarts, released.frame.runs, built.len()));
    }
    assert_eq!(costs[0], costs[1], "a host footer pick runs the same nodes at 20 and 600 layers");
}

/// The line between the rows `a` and `b`, which lie next to each other: the layer of the row above it, the layer of
/// the row below it, and a point on the line's band (just inside the lower row, in the rows' name area).
fn line(h: &Harness<App>, a: &str, b: &str) -> (u32, u32, Pos2) {
    let id = |label: &str| label.trim_start_matches("Layer ").parse::<u32>().expect("a layer row's label");
    let (ra, rb) = (row(h, a).rect(), row(h, b).rect());
    let ((upper, upper_id), (lower, lower_id)) = if ra.top() < rb.top() { ((ra, id(a)), (rb, id(b))) } else { ((rb, id(b)), (ra, id(a))) };
    assert!((upper.bottom() - lower.top()).abs() < 0.5, "the rows lie next to each other: {upper:?} {lower:?}");
    (upper_id, lower_id, Pos2::new(upper.center().x, lower.top() + 1.0))
}

fn clipped(h: &Harness<App>, id: u32) -> bool {
    h.state().doc.layers.iter().find(|layer| layer.id == id).is_some_and(|layer| layer.info.clipped)
}

#[test]
fn an_alt_click_on_the_line_between_two_layers_clips_the_upper_and_a_plain_click_selects_the_row() {
    // The line's band is a part of the row below it, over the row's children, and takes hits only while Alt is held.
    for n in [20, 600] {
        let mut h = panel(n);
        let (upper, lower, point) = line(&h, "Layer 3", "Layer 4");
        let before = selected(&h);
        h.hold(Mods::ALT);
        h.click_at(point);
        h.hold(Mods::NONE);
        h.settle();
        assert!(clipped(&h, upper), "N={n}: the Alt click on the line clips the upper layer");
        assert_eq!(selected(&h), before, "N={n}: the Alt click picks no row");
        h.click_at(point);
        h.settle();
        assert!(clipped(&h, upper), "N={n}: a plain click on the line clips nothing");
        assert_eq!(selected(&h), vec![lower], "N={n}: a plain click on the line selects the row under the pointer");
        h.hold(Mods::ALT);
        h.click_at(point);
        h.hold(Mods::NONE);
        h.settle();
        assert!(!clipped(&h, upper), "N={n}: a second Alt click on the line releases the upper layer");
    }
}

#[test]
fn the_line_band_takes_an_alt_press_on_either_side_of_the_line_and_over_the_rows_parts() {
    // The band's half above the line lies over the upper row, shown before the lower one; the half below lies over the
    // lower row's own parts, the pixel thumbnail (which takes Alt clicks of its own) among them. An Alt press anywhere
    // on the band clips or releases the upper layer and picks no row; the press runs only the clipped row.
    for n in [20, 600] {
        let mut h = panel(n);
        let (upper, _, point) = line(&h, "Layer 3", "Layer 4");
        let expect = vec![layer(upper)];
        let line_y = point.y - 1.0;
        let thumb_x = row(&h, "Layer 4").rect().min.x + 72.0;
        let before = selected(&h);
        let mut clip = false;
        for (x, dy) in [(point.x, -1.0), (point.x, 1.0), (thumb_x, -1.0), (thumb_x, 1.0)] {
            let at = Target::area(Rect::from_center_size(Pos2::new(x, line_y + dy), Vec2::splat(1.0)));
            h.hold(Mods::ALT);
            h.hover(&at);
            h.settle();
            let _ = take_row_runs();
            h.press(&at);
            let mut pressed = take_row_runs();
            h.release(&at);
            let released = take_row_runs();
            h.hold(Mods::NONE);
            h.settle();
            clip = !clip;
            assert_eq!(clipped(&h, upper), clip, "N={n}: an Alt click at ({x}, line {dy:+}) clips or releases Layer {upper}");
            assert_eq!(selected(&h), before, "N={n}: an Alt click at ({x}, line {dy:+}) picks no row");
            // The edge press is reported at the press: its clip runs the clipped row, and the press itself runs no row
            // of its own (the lower row's cursor is a repaint). The band's phases are the collection's
            // (`Sense::HANDED_ON`), so the release runs no row.
            pressed.sort_unstable();
            assert_eq!(pressed, expect, "N={n}: an Alt press at ({x}, line {dy:+}) runs the clipped row once");
            assert_eq!(released, Vec::<u64>::new(), "N={n}: the release at ({x}, line {dy:+}) runs no row");
        }
    }
}

#[test]
fn a_modifier_change_over_the_line_runs_no_node_and_shows_the_clip_cursor_only_under_alt() {
    for n in [20, 600] {
        let mut h = panel(n);
        let (_, _, point) = line(&h, "Layer 3", "Layer 4");
        h.hover(&Target::area(Rect::from_center_size(point, Vec2::splat(1.0))));
        h.settle();
        let plain = h.cursor_icon();
        assert_ne!(plain, craft_ui_rt::Cursor::Hidden, "N={n}: with no modifier the row's cursor shows");
        let _ = take_row_runs();
        for mods in [Mods::ALT, Mods::NONE, Mods::ALT, Mods::SHIFT, Mods::NONE] {
            h.send(Input::Modifiers(mods));
            let changed = h.last_report();
            assert_eq!((changed.frame.runs, changed.frame.scopes), (0, 0), "N={n}: a change to {mods:?} runs no node: {changed:?}");
            assert_eq!(take_row_runs(), Vec::<u64>::new(), "N={n}: a change to {mods:?} runs no row");
            // The clip cursor is painted at the pointer: the platform's cursor under it is hidden.
            let expected = if mods == Mods::ALT { craft_ui_rt::Cursor::Hidden } else { plain };
            assert_eq!(h.cursor_icon(), expected, "N={n}: with {mods:?} the line shows the clip cursor only under Alt");
        }
    }
}

#[test]
fn a_clip_runs_only_the_clipped_row() {
    // The clipped layer's row shows its clip and runs; the row under the line reads the line's cursor from the clipped
    // layer in its paint, so its new cursor repaints it and runs nothing.
    let mut counts = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let (upper, lower, point) = line(&h, "Layer 6", "Layer 7");
        let probe = Target::area(Rect::from_center_size(point, Vec2::splat(1.0)));
        h.hold(Mods::ALT);
        h.hover(&probe);
        h.settle();
        let before = h.painted_pointer();
        let _ = take_row_runs();
        h.hold(Mods::ALT);
        h.click_at(point);
        h.hold(Mods::NONE);
        h.settle();
        assert!(clipped(&h, upper), "N={n}: the Alt click clips Layer {upper}");
        let ran = take_row_runs();
        assert_eq!(ran, vec![layer(upper)], "N={n}: the clip runs the clipped layer's row once, and Layer {lower}'s not at all");
        h.hold(Mods::ALT);
        h.hover(&probe);
        h.settle();
        let after = h.painted_pointer();
        assert!(before.is_some() && after.is_some(), "N={n}: the line shows a painted clip cursor under Alt before and after");
        assert_ne!(before, after, "N={n}: after the clip the line shows the release cursor, drawn without a run");
        h.hold(Mods::NONE);
        h.settle();
        counts.push(ran.len());
    }
    assert_eq!(counts[0], counts[1], "a clip runs the same rows at 20 and 600 layers");
}

/// The selected states the access tree reports for Layers 1 to 10, as `(id, selected)`.
fn reported_selection(h: &Harness<App>) -> Vec<(u32, Option<bool>)> {
    (1..=10).map(|id| (id, row(h, &format!("Layer {id}")).selected)).collect()
}

/// `(id, Some(selected))` for Layers 1 to 10 under the document's selection.
fn document_selection(h: &Harness<App>) -> Vec<(u32, Option<bool>)> {
    (1..=10).map(|id| (id, Some(h.state().doc.selection.layers.contains(&id)))).collect()
}

#[test]
fn a_select_runs_no_row_and_repaints_only_the_rows_it_flips() {
    // Selection, the lead and the active layer are facts the rows' paint and access read, and the rows' values are
    // keyed by them: a plain click, a Shift click and a Cmd click run no row and restart none; the rows whose facts
    // flipped repaint, and the access tree reports the new selection from the kept nodes.
    let mut painted = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 3");
        h.click(&first);
        let mut counts = Vec::new();
        for pass in 0..3 {
            for (label, mods) in [("Layer 5", Mods::NONE), ("Layer 7", Mods::SHIFT), ("Layer 2", Mods::CMD)] {
                let target = row(&h, label);
                h.hover(&target);
                let _ = take_row_runs();
                h.hold(mods);
                h.press(&target);
                let pressed = h.last_report();
                h.release(&target);
                let released = h.last_report();
                h.hold(Mods::NONE);
                let runs = take_row_runs();
                for report in [&pressed, &released] {
                    assert_eq!(report.frame.band_rows, 0, "N={n}: {label} with {mods:?} runs no list content: {report:?}");
                }
                assert_eq!(reported_selection(&h), document_selection(&h), "N={n}: the access tree follows {label} with {mods:?}");
                if pass == 2 {
                    assert!(runs.is_empty(), "N={n}: {label} with {mods:?} runs no row: {runs:?}");
                    counts.push((pressed.frame.painted, released.frame.painted, pressed.frame.runs, released.frame.runs));
                }
            }
        }
        let mut chosen = h.state().doc.selection.layers.clone();
        chosen.sort_unstable();
        assert_eq!(chosen, vec![2, 5, 6, 7], "N={n}: the clicks select Layer 5, extend to Layer 7, then add Layer 2");
        painted.push(counts);
    }
    assert_eq!(painted[0], painted[1], "a select repaints and runs the same nodes at 20 and 600 layers");
    println!("painted and runs per select (press, release): {:?}", painted[0]);
}

/// A tree that keeps each layer's facts in tracked values of their own, as an app on the tracked model keeps them (the
/// experiment's v6 glue): the order, each layer's row facts, its selected and active facts, and the selection as one
/// value for the panel's whole-selection reads.
#[derive(PlainData)]
struct CellLayers {
    order: Tracked<Vec<u32>>,
    cells: HashMap<u32, LayerCell>,
    selection: Tracked<LayerSelection<u32>>,
}

#[derive(PlainData)]
struct LayerCell {
    info: Tracked<LayerInfo>,
    selected: Tracked<bool>,
    active: Tracked<bool>,
}

impl CellLayers {
    /// `n` layers, "Layer 1" at the top, selected and active.
    fn flat(n: u32) -> Self {
        let cell = |id: u32| LayerCell {
            info: Tracked::new(LayerInfo::new(format!("Layer {id}"), LayerKind::Pixel)),
            selected: Tracked::new(id == 1),
            active: Tracked::new(id == 1),
        };
        CellLayers {
            order: Tracked::new((1..=n).collect()),
            cells: (1..=n).map(|id| (id, cell(id))).collect(),
            selection: Tracked::new(LayerSelection::new(vec![1], Some(1), LayerPart::Pixels)),
        }
    }

    /// Selects `id` alone: writes the facts of the layers that flip and the selection.
    fn select(&mut self, id: u32) {
        self.set(vec![id], Some(id));
    }

    /// Selects `ids` with `active` the active layer: writes the facts of the layers that flip and the selection.
    fn set(&mut self, ids: Vec<u32>, active: Option<u32>) {
        let before = craft_ui_rt::untracked(|| (*self.selection).clone());
        for old in before.layers.iter().filter(|old| !ids.contains(old)) {
            self.cells.get_mut(old).expect("a selected layer").selected.edit(|on| *on = false);
        }
        if let Some(old) = before.active.filter(|old| Some(*old) != active) {
            self.cells.get_mut(&old).expect("the active layer").active.edit(|on| *on = false);
        }
        for id in ids.iter().filter(|id| !before.layers.contains(id)) {
            self.cells.get_mut(id).expect("a layer").selected.edit(|on| *on = true);
        }
        if let Some(id) = active.filter(|id| before.active != Some(*id)) {
            self.cells.get_mut(&id).expect("a layer").active.edit(|on| *on = true);
        }
        self.selection.edit(|selection| *selection = LayerSelection::new(ids, active, LayerPart::Pixels));
    }

    /// Adds `id` to the selection or takes it out; the active layer stays.
    fn toggle(&mut self, id: u32) {
        let (mut ids, active) = craft_ui_rt::untracked(|| (self.selection.layers.clone(), self.selection.active));
        match ids.iter().position(|held| *held == id) {
            Some(at) => {
                ids.remove(at);
            }
            None => ids.push(id),
        }
        self.set(ids, active);
    }

    /// Renames `id`: writes its own facts alone.
    fn rename(&mut self, id: u32, name: impl Into<String>) {
        let name = name.into();
        self.cells.get_mut(&id).expect("a layer").info.edit(|info| info.name = name);
    }

    /// New Layer: above the active layer, selected.
    fn add(&mut self) {
        let id = u32::try_from(self.cells.len()).expect("few layers") + 1;
        let at = craft_ui_rt::untracked(|| self.selection.active.and_then(|active| self.order.iter().position(|held| *held == active)));
        let info = Tracked::new(LayerInfo::new(format!("Layer {id}"), LayerKind::Pixel));
        self.cells.insert(id, LayerCell { info, selected: Tracked::new(false), active: Tracked::new(false) });
        self.order.edit(|order| order.insert(at.unwrap_or(0), id));
        self.select(id);
    }
}

impl LayerTree for CellLayers {
    type Id = u32;

    const SELECTION_PER_LAYER: bool = true;

    fn children(&self, parent: Option<&u32>) -> Vec<u32> {
        parent.map_or_else(|| (*self.order).clone(), |_| Vec::new())
    }

    fn parent(&self, _: &u32) -> Option<u32> {
        None
    }

    fn is_open(&self, _: &u32) -> bool {
        false
    }

    fn effects_open(&self, _: &u32) -> bool {
        false
    }

    fn info(&self, id: &u32) -> LayerInfo {
        (*self.cells[id].info).clone()
    }

    fn name(&self, id: &u32) -> String {
        self.cells[id].info.name.clone()
    }

    fn shows_thumbnail(&self, _: &u32) -> bool {
        true
    }

    fn clipped(&self, id: &u32) -> bool {
        self.cells[id].info.clipped
    }

    fn is_selected(&self, id: &u32) -> bool {
        *self.cells[id].selected
    }

    fn is_active(&self, id: &u32) -> bool {
        *self.cells[id].active
    }

    fn selection(&self) -> LayerSelection<u32> {
        (*self.selection).clone()
    }

    fn sub_rows(&self, _: &u32, _: SubRowGroup) -> Option<SubRows> {
        None
    }

    fn properties(&self) -> Option<LayerProperties> {
        None
    }

    fn blend_modes(&self, _: bool, _: &str) -> Vec<Entry<String>> {
        Vec::new()
    }
}

struct CellApp {
    tree: CellLayers,
    settings: LayersSettings,
}

/// The panel over a [`CellLayers`] tree, configured as `configured` configures it but for the thumbnails.
#[derive(PartialEq)]
struct CellPanel;

impl View<CellApp> for CellPanel {
    fn body(&self, app: &CellApp, ui: &mut Ui<'_, '_>) {
        let _ = LayersPanel::new(|app: &CellApp| &app.tree)
            .settings(|app: &CellApp| &app.settings)
            .lock_column(true)
            .blend_rows(false)
            .filter_bar(false)
            .document(0u64)
            .on_event(cell_apply)
            .show(app, ui);
    }
}

/// The selection events, as the experiment's v6 glue applies them to its per-layer facts: a `Set` makes its last layer
/// the active one.
fn cell_apply(act: &mut Act<'_, CellApp>, event: LayersEvent<u32>) {
    let tree = &mut act.app.tree;
    match event {
        LayersEvent::Select(select) => match select.change {
            SelectionChange::Set(ids) => {
                let active = ids.last().copied();
                tree.set(ids, active);
            }
            SelectionChange::Toggle(id) => tree.toggle(id),
            SelectionChange::Clear => tree.set(Vec::new(), None),
            _ => {}
        },
        LayersEvent::Rename { layer, text, .. } => tree.rename(layer, text),
        _ => {}
    }
}

fn cell_row(h: &Harness<CellApp>, label: &str) -> Target {
    h.get_by_role_and_label(accesskit::Role::TreeItem, label)
}

fn cell_panel(n: u32) -> Harness<CellApp> {
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Medium;
    let view = |ui: &mut Ui, app: &mut CellApp| ui.view(&*app, CellPanel);
    let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, CellApp { tree: CellLayers::flat(n), settings });
    h.settle();
    h
}

#[test]
fn with_facts_per_layer_an_add_evaluates_the_same_memos_at_any_length() {
    // The walk reads the order and the names; each band row's memos read their own layer's facts. So an add evaluates
    // the walk and the memos of the new row and of the rows whose facts or line it changed, not one per band row.
    let mut counts = Vec::new();
    for n in [20, 600] {
        let mut h = cell_panel(n);
        let _ = (take_row_runs(), take_edge_cursors());
        h.state_mut().tree.add();
        let added = h.step().last_report();
        let mut built = take_row_runs();
        // The cursor memos read their own layers' facts: the add evaluates the one of the line it puts under the new
        // layer, and at most one more.
        let cursors = take_edge_cursors();
        assert!(cursors <= 2, "N={n}: the add evaluates at most two cursor memos: {cursors}");
        assert_eq!(built, vec![layer(n + 1)], "N={n}: the add runs the new row alone: {added:?}");
        let rows = h.query_all_by_role(accesskit::Role::TreeItem).len() as u32;
        assert!(added.frame.memo_evals < rows, "N={n}: fewer memos evaluate than rows are in view: {added:?}");
        assert_eq!(added.frame.band_rows, 1, "N={n}: the add visits the new row alone: {added:?}");
        counts.push((added.frame.memo_evals, added.frame.runs, added.frame.restarts));
    }
    assert_eq!(counts[0], counts[1], "an add evaluates the same memos and runs the same nodes at 20 and 600 layers");
}

#[test]
fn with_facts_per_layer_a_select_evaluates_the_same_memos_at_any_length() {
    // A select writes the selected and active facts of the layers that flip and the selection: only those rows' memos
    // and the panel's whole-selection memos evaluate, and no node runs.
    let mut counts = Vec::new();
    for n in [20, 600] {
        let mut h = cell_panel(n);
        h.state_mut().tree.select(5);
        let selected = h.step().last_report();
        assert_eq!(selected.frame.runs, 0, "N={n}: a select runs no node: {selected:?}");
        counts.push(selected.frame.memo_evals);
    }
    assert_eq!(counts[0], counts[1], "a select evaluates the same memos at 20 and 600 layers");
}

#[test]
fn a_fact_flip_repaints_the_row_and_runs_nothing() {
    // A row's values are keyed by its paint facts in its one recording: the first select of Layer 5 flips its lead at
    // the press and its selection at the release, and Layer 3's lead and selection; each flip repaints the row and
    // runs no node, the first time as every later time.
    let mut recorded = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let first = row(&h, "Layer 3");
        h.click(&first);
        let target = row(&h, "Layer 5");
        h.hover(&target);
        let _ = take_row_runs();
        h.press(&target);
        let pressed = h.last_report();
        h.release(&target);
        let released = h.last_report();
        assert_eq!(take_row_runs(), Vec::<u64>::new(), "N={n}: the first select reaches no row view");
        for report in [&pressed, &released] {
            assert_eq!((report.frame.runs, report.frame.band_rows), (0, 0), "N={n}: the first select runs no node and no list content: {report:?}");
        }
        assert_eq!(reported_selection(&h), document_selection(&h), "N={n}: the access tree follows the select");
        for pass in 0..2 {
            for label in ["Layer 3", "Layer 5"] {
                let (runs, [pressed, released]) = click_runs(&mut h, label);
                assert_eq!(reported_selection(&h), document_selection(&h), "N={n}: the access tree follows {label}");
                if pass == 1 {
                    assert!(runs.is_empty(), "N={n}: selecting {label} again runs no row: {runs:?}");
                }
            }
        }
        recorded.push((pressed.frame.painted, pressed.frame.runs, pressed.frame.restarts));
    }
    assert_eq!(recorded[0], recorded[1], "the first select records the same at 20 and 600 layers");
    println!("painted, runs and restarts of the first select's press: {:?}", recorded[0]);
}

#[test]
fn with_facts_per_layer_a_press_evaluates_the_selection_memos_of_the_rows_it_flips_alone() {
    // The list's own lead is one cell per band row and the app's lead is each layer's active fact, which each row asks
    // of its own layer: a press evaluates the selection memos of the rows whose selected or lead fact flips, and no
    // other, at any length. The first press flips the app's lead row (Layer 1, which stops following it) and the
    // pressed row alone.
    let mut counts = Vec::new();
    for n in [20u32, 600] {
        let mut h = cell_panel(n);
        let mut per = Vec::new();
        for (label, mods, flipped) in [("Layer 5", Mods::NONE, 2), ("Layer 7", Mods::SHIFT, 3), ("Layer 2", Mods::CMD, 2)] {
            let target = cell_row(&h, label);
            h.hover(&target);
            let _ = take_row_selections();
            h.hold(mods);
            h.press(&target);
            h.release(&target);
            h.hold(Mods::NONE);
            let evaluated = take_row_selections();
            assert_eq!(evaluated.len(), flipped, "N={n}: {label} with {mods:?} evaluates the memos of the {flipped} rows it flips: {evaluated:?}");
            per.push((evaluated.len(), evaluated.iter().map(|(_, count)| count).sum::<u32>()));
        }
        let mut chosen = craft_ui_rt::untracked(|| h.state().tree.selection.layers.clone());
        chosen.sort_unstable();
        assert_eq!(chosen, vec![2, 5, 6, 7], "N={n}: the presses select Layer 5, extend to Layer 7, then add Layer 2");
        counts.push(per);
    }
    assert_eq!(counts[0], counts[1], "a press evaluates the same memos at 20 and 600 layers");
}

#[test]
fn with_facts_per_layer_a_rename_walks_nothing() {
    // The walk reads the order and the rows' tree facts, never a name (the list asks a row's name when it needs it: a
    // rename's draft, a drag's badge): a rename evaluates no order.
    for n in [20u32, 600] {
        let mut h = cell_panel(n);
        let _ = take_walks();
        h.state_mut().tree.rename(9, "Zeta");
        let renamed = h.step().last_report();
        assert_eq!(take_walks(), 0, "N={n}: the rename walks nothing: {renamed:?}");
        let _ = cell_row(&h, "Zeta");
    }
}

/// The colour of the fill under the row `label` in the latest frame: the last flat fill painted inside the row that
/// spans most of its width (its selection or hover fill), `None` where the row paints none.
fn row_fill<S: 'static>(h: &Harness<S>, label: &str) -> Option<craft_ui_rt::Rgba> {
    let rect = h.get_by_role_and_label(accesskit::Role::TreeItem, label).rect();
    h.painted()
        .iter()
        .filter_map(|painted| match &painted.item {
            craft_ui_rt::Item::Rect { fill, .. } if fill.a() > 0 => painted.bounds().map(|bounds| (bounds, *fill)),
            _ => None,
        })
        .filter(|(bounds, _)| bounds.width() >= rect.width() * 0.8 && (rect.min.y..rect.max.y).contains(&bounds.center().y))
        .last()
        .map(|(_, fill)| fill)
}

/// Takes the pointer off the rows (onto the footer's New Layer button), so no row shows its hover fill.
fn pointer_off_rows<S: 'static>(h: &mut Harness<S>) {
    let away = h.get_by_label(NEW_LAYER);
    h.hover(&away);
    h.settle();
}

/// The rows among `labels` whose fill is `fill`.
fn rows_filled<S: 'static>(h: &Harness<S>, labels: &[&str], fill: Option<craft_ui_rt::Rgba>) -> Vec<String> {
    labels.iter().filter(|label| row_fill(h, label) == fill).map(|label| label.to_string()).collect()
}

/// Selected rows paint the selection fill the row selected at creation paints, and no other row paints it: at
/// creation, after a click and a Shift-click, while a selected row is renamed and after the selection moves. A row
/// records the look of its selection facts at its first run and records the others when they first show, so each of
/// these is a different path to the look a row paints.
fn selected_rows_paint_the_selection_fill<S: 'static>(h: &mut Harness<S>, tree: &str) {
    let labels: Vec<String> = (1..=8).map(|id| format!("Layer {id}")).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    pointer_off_rows(h);
    let selected = row_fill(h, "Layer 1");
    assert!(selected.is_some(), "{tree}: the row selected at creation paints a fill");
    assert_eq!(rows_filled(h, &labels, selected), vec!["Layer 1"], "{tree}: at creation only Layer 1 paints the selection fill");
    let second = h.get_by_role_and_label(accesskit::Role::TreeItem, "Layer 2");
    h.click(&second);
    let fourth = h.get_by_role_and_label(accesskit::Role::TreeItem, "Layer 4");
    h.hold(Mods::SHIFT);
    h.click(&fourth);
    h.hold(Mods::NONE);
    pointer_off_rows(h);
    assert_eq!(rows_filled(h, &labels, selected), vec!["Layer 2", "Layer 3", "Layer 4"], "{tree}: a click and a Shift-click fill Layers 2 to 4");
    let third = h.get_by_role_and_label(accesskit::Role::TreeItem, "Layer 3");
    h.click(&third);
    h.key_press(Key::F2);
    h.settle();
    assert_eq!(h.query_all_by_role(accesskit::Role::TextInput).len(), 1, "{tree}: F2 opens the rename field");
    pointer_off_rows(h);
    assert_eq!(rows_filled(h, &labels, selected), vec!["Layer 3"], "{tree}: the row being renamed paints the selection fill");
    h.key_press(Key::Escape);
    h.settle();
    let sixth = h.get_by_role_and_label(accesskit::Role::TreeItem, "Layer 6");
    h.click(&sixth);
    pointer_off_rows(h);
    assert_eq!(rows_filled(h, &labels, selected), vec!["Layer 6"], "{tree}: the selection fill moves with the selection");
}

#[test]
fn selected_rows_paint_the_selection_look_at_creation_after_a_select_while_renaming_and_after_the_selection_moves() {
    selected_rows_paint_the_selection_fill(&mut panel_first_selected(20), "one selection value");
    selected_rows_paint_the_selection_fill(&mut cell_panel(20), "facts per layer");
}

/// Whether the row `label` paints a divider under it in the latest frame: a horizontal rule along its bottom edge
/// across most of its width (a rule's ink reaches past its width on each side).
fn divider_under(h: &Harness<App>, label: &str) -> bool {
    let rect = row(h, label).rect();
    h.painted()
        .iter()
        .filter_map(|painted| painted.bounds())
        .any(|bounds| bounds.height() <= 5.0 && bounds.width() >= rect.width() * 0.8 && (rect.max.y - bounds.center().y).abs() <= 1.5)
}

#[test]
fn a_delete_and_an_add_at_the_bottom_move_the_divider_and_the_add_runs_the_new_row_alone() {
    // Dividers fall between rows, so the last row has none: the row's `UNDIVIDED` flag is a paint fact, which the
    // collection writes to the row's cell. Deleting the bottom layer of rows scrolled to their end makes the row above
    // it the last and moves the rows down by one row, and adding one under it gives it its divider back, which the
    // row's look kept: the add runs the new row alone.
    let mut counts = Vec::new();
    for n in [20u32, 600] {
        let mut h = panel(n as usize);
        let first = row(&h, "Layer 2").rect();
        let (last, above) = (format!("Layer {n}"), format!("Layer {}", n - 1));
        // The bottom rows in view: scrolled to the end, 20 rows a notch.
        while h.query_by_role_and_label(accesskit::Role::TreeItem, &last).is_none() {
            h.wheel_at(first.center(), Vec2::new(0.0, -first.height() * 20.0));
            h.settle();
        }
        h.wheel_at(first.center(), Vec2::new(0.0, -first.height() * 20.0));
        h.settle();
        assert!(divider_under(&h, &above) && !divider_under(&h, &last), "N={n}: the last row alone has no divider");
        let bottom = row(&h, &last).rect().max.y;
        h.state_mut().doc.edit(|tree| tree.layers.retain(|layer| layer.id != n));
        h.settle();
        let _ = take_row_runs();
        let moved = row(&h, &above).rect().max.y;
        assert!((moved - bottom).abs() < 0.5, "N={n}: the rows move down by one row, {above} ends where {last} did: {moved} != {bottom}");
        assert!(!divider_under(&h, &above), "N={n}: {above}, now the last row, paints no divider");
        h.state_mut().doc.edit(|tree| {
            let _ = tree.add(None, LayerInfo::new(format!("Layer {n}"), LayerKind::Pixel), false);
        });
        let added = h.step().last_report();
        h.settle();
        assert_eq!(take_row_runs(), vec![layer(n)], "N={n}: the add at the bottom runs the new row alone: {added:?}");
        assert!(divider_under(&h, &above), "N={n}: {above} has its divider back");
        // The new row lies under the view, which stays where it was: scrolled to it, it shows no divider.
        h.wheel_at(first.center(), Vec2::new(0.0, -first.height() * 20.0));
        h.settle();
        assert!(!divider_under(&h, &last), "N={n}: the new last row has no divider");
        counts.push(added.frame.runs);
    }
    assert_eq!(counts[0], counts[1], "an add at the bottom runs the same nodes at 20 and 600 layers");
}

#[test]
fn an_insert_a_delete_and_a_move_visit_no_kept_row_and_every_row_keeps_its_place_and_rect() {
    // On the model the rows' content node keeps the rows its build does not reach and lays each out from its index in
    // the order. An insert visits the row that enters alone, a delete or a move only the row the band gains at its end;
    // the rows that stay move to their new rects and places in the set with no visit. A scroll keeps them too. The
    // placement patches the access node of each row whose place in the set changed, and of no other.
    let mut visits = Vec::new();
    let mut patched = Vec::new();
    for n in [20u32, 600] {
        let mut h = panel(n as usize);
        let rows_ok = |h: &Harness<App>, what: &str| {
            // The rows in the tree lie in set order, one row height apart, with consecutive places.
            let mut rows: Vec<(usize, f32, f32)> = h
                .query_all_by_role(accesskit::Role::TreeItem)
                .iter()
                .map(|r| {
                    let at = h.tree().data_of(r.id).and_then(|node| node.position_in_set()).expect("a row has its place in the set");
                    (at, r.rect().min.y, r.rect().height())
                })
                .collect();
            rows.sort_by_key(|row| row.0);
            for pair in rows.windows(2) {
                let ((a, ya, height), (b, yb, _)) = (pair[0], pair[1]);
                assert_eq!(b, a + 1, "N={n}: {what}: the rows in view have consecutive places: {rows:?}");
                assert!((yb - ya - height).abs() < 0.5, "N={n}: {what}: the row at {b} lies one row under the one at {a}: {rows:?}");
            }
        };
        let place = |h: &Harness<App>, label: &str| h.tree().data_of(row(h, label).id).and_then(|node| node.position_in_set());
        let patches = || take_place_patches().len();
        let mut step = |h: &mut Harness<App>, edit: &dyn Fn(&mut App)| {
            let _ = (patches(), take_rows_view_runs());
            edit(h.state_mut());
            let report = h.step().last_report();
            h.settle();
            // The list on the model restarts alone on its new order: the view that shows it does not run.
            assert_eq!(take_rows_view_runs(), 0, "N={n}: an insert, a delete or a move runs the list, not the view that shows it");
            report.frame.band_rows
        };
        let top = |name: &'static str| {
            move |app: &mut App| {
                app.doc.edit(|tree| {
                    let _ = tree.add(None, LayerInfo::new(name, LayerKind::Pixel), false);
                    let held = tree.layers.pop().expect("the layer was added");
                    tree.layers.insert(0, held);
                });
            }
        };
        // The first row in view keeps its place: the new top row lies above the view.
        let inserted = step(&mut h, &top("Sky"));
        assert_eq!((place(&h, "Layer 1"), place(&h, "Layer 2")), (Some(1), Some(2)), "N={n}: the insert moves the rows down the set");
        rows_ok(&h, "after an insert");
        let removed = step(&mut h, &|app: &mut App| app.doc.edit(|tree| tree.layers.retain(|layer| layer.id != n + 1)));
        assert_eq!((place(&h, "Layer 1"), place(&h, "Layer 2")), (Some(0), Some(1)), "N={n}: the delete moves the rows up the set");
        rows_ok(&h, "after a delete");
        let moved = step(&mut h, &|app: &mut App| {
            app.doc.edit(|tree| {
                let at = tree.layers.iter().position(|layer| layer.id == 3).expect("Layer 3 is in the tree");
                let held = tree.layers.remove(at);
                tree.layers.insert(0, held);
            })
        });
        // Layer 1, the first row in view, keeps its place: Layer 3 goes above the view.
        assert_eq!(
            (place(&h, "Layer 1"), place(&h, "Layer 2"), place(&h, "Layer 4")),
            (Some(1), Some(2), Some(3)),
            "N={n}: the move takes Layer 3 to the top"
        );
        rows_ok(&h, "after a move");
        // Only Layer 3, Layer 1 and Layer 2 changed places; the set keeps its size.
        let move_patches = patches();
        assert!((2..=3).contains(&move_patches), "N={n}: the move patches the rows whose place changed alone: {move_patches}");
        let first = row(&h, "Layer 2").rect();
        h.wheel_at(first.center(), Vec2::new(0.0, -first.height() * 3.0));
        h.settle();
        rows_ok(&h, "after a scroll down");
        assert_eq!(patches(), 0, "N={n}: a scroll changes no row's place in the set");
        h.wheel_at(first.center(), Vec2::new(0.0, first.height() * 6.0));
        h.settle();
        assert_eq!(place(&h, "Layer 3"), Some(0), "N={n}: scrolled to the top, Layer 3 is the first row");
        rows_ok(&h, "after a scroll back");
        assert_eq!(inserted, 1, "N={n}: the insert visits the new row alone");
        assert!(removed <= 1, "N={n}: the delete visits at most the row the band gains: {removed}");
        // At 20 layers the band holds every row; at 600 the row a delete or a move takes out of it lets the next one in.
        assert!(moved <= 1, "N={n}: the move visits at most the row the band gains: {moved}");
        visits.push(inserted);
        patched.push(move_patches);
    }
    assert_eq!(visits[0], visits[1], "an insert visits the same rows at 20 and 600 layers");
    assert_eq!(patched[0], patched[1], "a move patches the same rows at 20 and 600 layers");
}

/// The panel over `n` flat layers under a group at the top that holds the first two, open.
fn grouped_panel(n: u32) -> Harness<App> {
    let mut state = app(n as usize);
    state.doc.edit(|tree| {
        let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
        let held = tree.layers.pop().expect("the group was added");
        tree.layers.insert(0, held);
        for id in [1, 2] {
            tree.layer_mut(id).parent = Some(group);
        }
    });
    let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, state);
    h.settle();
    h
}

/// Where the text of the row `label` starts in the latest frame: its label, past the toggle cells and the indent.
fn text_start(h: &Harness<App>, label: &str) -> f32 {
    let rect = row(h, label).rect();
    h.painted()
        .iter()
        .filter(|painted| matches!(painted.item, craft_ui_rt::Item::Text { .. }))
        .filter_map(|painted| painted.bounds())
        .filter(|bounds| (rect.min.y..rect.max.y).contains(&bounds.center().y))
        .map(|bounds| bounds.min.x)
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn order_facts_reach_the_rows_they_change_through_their_cells() {
    // A row's facts of the order (open, depth and the others) are a cell the collection writes only where they
    // changed, and the row's run reads them: closing a group runs the group's row alone, which shows it closed, and
    // moving a layer into the group runs that layer's row alone, which shows the new indent.
    let mut counts = Vec::new();
    for n in [20u32, 600] {
        let mut h = grouped_panel(n);
        let group = n + 1;
        let expanded = |h: &Harness<App>| h.tree().data_of(row(h, "Group").id).and_then(|node| node.is_expanded());
        assert_eq!(expanded(&h), Some(true), "N={n}: the group shows open");
        // The rows in view that stay: at 600 layers the rows the close pulls up into the band are built besides.
        let kept: Vec<u64> = (3..12).map(layer).collect();
        let _ = take_row_runs();
        h.state_mut().doc.edit(|tree| tree.layer_mut(group).open = false);
        let closed = h.step().last_report();
        h.settle();
        let ran = take_row_runs();
        assert!(ran.contains(&layer(group)), "N={n}: closing the group runs its row: {closed:?}");
        assert!(ran.iter().all(|run| !kept.contains(run)), "N={n}: closing the group runs no row that stays: {ran:?}");
        assert_eq!(expanded(&h), Some(false), "N={n}: the group's row shows it closed");
        h.state_mut().doc.edit(|tree| tree.layer_mut(group).open = true);
        h.settle();
        let before = text_start(&h, "Layer 3");
        let _ = take_row_runs();
        h.state_mut().doc.edit(|tree| tree.layer_mut(3).parent = Some(group));
        let moved = h.step().last_report();
        h.settle();
        assert_eq!(take_row_runs(), vec![layer(3)], "N={n}: the move into the group runs the moved row alone: {moved:?}");
        assert!(text_start(&h, "Layer 3") > before, "N={n}: Layer 3's row shows one more step of indent");
        counts.push(moved.frame.runs);
    }
    assert_eq!(counts[0], counts[1], "a move into the group runs the same nodes at 20 and 600 layers");
}

#[test]
fn an_add_names_no_kept_row_and_a_rename_names_the_renamed_row_alone() {
    // What a run knows changes a kept row's props: the facts every band row shares (one value per run) and the
    // gestures' keys. An add changes neither, so it names no row; a rename names the renamed row when it opens and
    // when Enter ends it.
    let mut counts = Vec::new();
    for n in [20u32, 600] {
        let mut h = panel(n as usize);
        let named = |h: &mut Harness<App>| {
            h.settle();
            let mut named: Vec<_> = take_rows_named().into_iter().map(|(id, _)| id).collect();
            named.dedup();
            named.len()
        };
        let _ = named(&mut h);
        let target = h.get_by_label(NEW_LAYER);
        h.click(&target);
        assert_eq!(named(&mut h), 0, "N={n}: an add names no row");
        let fourth = row(&h, "Layer 4");
        h.click(&fourth);
        let _ = named(&mut h);
        h.key_press(Key::F2);
        let opened = named(&mut h);
        assert_eq!(opened, 1, "N={n}: F2 names the renamed row alone");
        h.type_text("Sky");
        h.key_press(Key::Enter);
        let ended = named(&mut h);
        assert_eq!(h.query_all_by_role(accesskit::Role::TextInput).len(), 0, "N={n}: Enter ends the rename");
        assert_eq!(ended, 1, "N={n}: the rename's end names the renamed row alone");
        counts.push((opened, ended));
    }
    assert_eq!(counts[0], counts[1], "the rows named do not grow with the number of layers");
}
