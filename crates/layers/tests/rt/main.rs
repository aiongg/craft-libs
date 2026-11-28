//! Count trials of the Layers panel on craft-ui-rt, shown as an app shows it (the panel inside a memoized view over a
//! `Tracked` tree, as the experiment's glue and PhotoCraft's dock do): a hover repaints the rows it leaves and enters
//! and runs nothing, a select runs the same nodes at any list length and one row more when it moves the selection, a
//! footer click adds one layer and runs no row but the new one at any list length, a reorder drag runs nothing while
//! the drop result under the pointer holds, and an idle window runs no frame once the thumbnails have landed. A round
//! that marks only a node under the panel (a footer button's click, a pressed row) reaches it through the memoized view
//! and builds only the band rows on its path. Every count assertion is a relation between counts, never a time. A
//! row's eye flips its layer from a click and from an assistive technology's click on the toggle under the row's cell.
//! With the tree's layer revisions, a rename and a select build only the rows whose layer or list facts moved. An edit
//! visits each band row once. An add patches the places of the rows in view on their kept access nodes instead of
//! building them again. A footer click that edits nothing keeps the list by its key.

// The derives' output names the UI library as `craft_ui`.
extern crate craft_ui_panels as craft_ui;

use craft_behavior::{EditEvent, IconId, SelectionChange};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::{LayerColumn, LayersEvent, LayersPanel};
use craft_layers::ui::thumbs::LayerThumb;
use craft_layers::ui::tree::{LayerPart, LayerRowKey, LayerSelection};
use craft_ui_panels::contract::{MemoProps, MemoView, Tracked, Ui, take_collection_measures, take_row_builds, take_row_items, take_row_measures};
use craft_ui_panels::list::ThumbSize;
use craft_ui_panels::primitives::IconSpec;
use craft_ui_panels::primitives::textures::{Revision, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui_panels::sections::{FooterAction, FooterBar};
use craft_ui_panels::testing::{FRAME, Harness, Target};
use craft_ui_rt::{Key, Mods, Pos2, Rect, RgbaImage, SizeU, StepReport, Vec2};

/// The panel's size in the experiment (fixture::PANEL_WIDTH x PANEL_HEIGHT).
const PANEL: Vec2 = Vec2::new(280.0, 480.0);
const NEW_LAYER: usize = 1;

/// Every layer's picture: one grey square at the requested side, ready at once.
struct Grey;

impl ThumbSource<LayerThumb<u32>> for Grey {
    fn key_revision(&self, key: &LayerThumb<u32>) -> Revision {
        Revision::of(&key.layer)
    }

    fn render(&self, _key: &LayerThumb<u32>, request: &ThumbRequest) -> ThumbRender {
        let side = request.side.max(1);
        let mut image = RgbaImage::new(SizeU::new(side, side));
        image.pixels.chunks_exact_mut(4).for_each(|px| px.copy_from_slice(&[0x80, 0x80, 0x80, 0xff]));
        ThumbRender::Ready(image)
    }
}

struct App {
    tree: Tracked<FakeLayers>,
    settings: LayersSettings,
}

#[derive(MemoProps)]
struct Body<'a> {
    tree: &'a mut Tracked<FakeLayers>,
    #[memo_props(covered_by = "tree", reason = "the settings are fixed when the panel is made")]
    settings: &'a LayersSettings,
}

impl Body<'_> {
    fn show(&mut self, ui: &mut Ui) {
        let thumbs = Thumbnails::<LayerThumb<u32>>::in_context(ui.ctx(), "rt-layer-thumbs", ThumbnailOptions::new());
        let mut picked = None;
        let out = LayersPanel::new(&*self.tree)
            .settings(self.settings)
            .thumbnails(&thumbs, &Grey)
            .lock_column(true)
            .blend_rows(false)
            .filter_bar(false)
            .deletable(true)
            .footer(|ui| {
                let actions = [
                    FooterAction::new(IconSpec::svg(IconId::new("trash")), "Delete Layer"),
                    FooterAction::new(IconSpec::svg(IconId::new("square_plus")), "New Layer"),
                ];
                picked = FooterBar::actions(actions).show_footer(ui).picked;
            })
            .document(0u64)
            .show(ui);
        let mut selection = None;
        let mut shown = Vec::new();
        let mut renamed = None;
        for event in out.events {
            match event {
                LayersEvent::Select(select) => {
                    if let SelectionChange::Set(ids) = select.change {
                        let active = ids.last().copied();
                        selection = Some(LayerSelection::new(ids, active, LayerPart::Pixels));
                    }
                }
                // As the experiment's glue applies them: a plain press is a `Set`, a sweep ends with a `Commit`.
                LayersEvent::Toggle(toggle) if toggle.column == LayerColumn::Visibility => {
                    if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = toggle.edit {
                        shown.extend(toggle.rows.iter().filter_map(|row| match row {
                            LayerRowKey::Layer(id) => Some((*id, after)),
                            _ => None,
                        }));
                    }
                }
                LayersEvent::Rename { layer, text, .. } => renamed = Some((layer, text)),
                _ => {}
            }
        }
        if selection.is_some() || picked == Some(NEW_LAYER) || !shown.is_empty() || renamed.is_some() {
            self.tree.edit(|tree| {
                if let Some((id, name)) = renamed {
                    tree.layer_mut(id).info.name = name;
                }
                for (id, on) in shown {
                    tree.layer_mut(id).info.visible = on;
                }
                if let Some(selection) = selection {
                    tree.selection = selection;
                }
                // Where the app puts it: above the active layer, or at the top, and selected.
                if picked == Some(NEW_LAYER) {
                    let id = tree.layers.len() + 1;
                    let info = craft_layers::ui::tree::LayerInfo::new(format!("Layer {id}"), craft_layers::ui::tree::LayerKind::Pixel);
                    tree.add_above_active(info);
                }
            });
        }
    }
}

fn view(ui: &mut Ui, app: &mut App) {
    let body = Body { tree: &mut app.tree, settings: &app.settings };
    let _ = MemoView::new("rt.layers", body, |body: &mut Body<'_>, ui: &mut Ui| body.show(ui)).show(ui);
}

/// The panel over `n` flat layers, settled: the band built and every visible thumbnail landed.
fn panel(n: usize) -> Harness<App> {
    let mut settings = LayersSettings::default();
    settings.options.thumbnail_size = ThumbSize::Medium;
    let app = App { tree: Tracked::new(FakeLayers::flat(n)), settings };
    let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, app);
    h.settle();
    h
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
fn a_select_runs_the_same_nodes_at_any_length_and_one_row_more_when_it_moves() {
    let mut first = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 3");
        let selects = click(&mut h, target);
        assert_eq!(h.state().tree.selection.active, Some(3), "N={n}: the click selects Layer 3");
        let target = row(&h, "Layer 5");
        let moves = click(&mut h, target);
        assert_eq!(h.state().tree.selection.active, Some(5), "N={n}: the click moves the selection to Layer 5");
        assert_eq!(
            moves.frame.runs,
            selects.frame.runs + 1,
            "N={n}: moving the selection also runs the row it leaves, and no other row: {selects:?} then {moves:?}"
        );
        // One paint per run: a row records its look once, with its hover and press values as state-keyed values, so
        // the children its paint shows (its RowThumb) show once.
        assert_eq!(moves.frame.paints, moves.frame.runs, "N={n}: each run paints once: {moves:?}");
        first.push(selects.frame.runs);
    }
    assert_eq!(first[0], first[1], "a select runs the same nodes at 20 and 600 layers (the band, not the list, is built)");
}

/// The distinct rows the list's item fn built in a click on the row `label` (press and release), after the pointer
/// came to rest over it.
fn click_builds(h: &mut Harness<App>, label: &str) -> usize {
    let target = row(h, label);
    h.hover(&target);
    let _ = take_row_items();
    h.click(&target);
    take_row_items().len()
}

#[test]
fn a_rename_and_a_select_build_only_the_rows_whose_layer_or_facts_moved() {
    for n in [20, 600] {
        let mut h = panel(n);
        // First, while no edit the panel made is still to reach its rows (a select's write to the tree reaches the
        // rows at the list's next run).
        let _ = take_row_items();
        h.state_mut().tree.edit(|tree| tree.layer_mut(7).info.name = String::from("Renamed"));
        h.step();
        let renamed = take_row_items();
        let _ = row(&h, "Renamed");
        assert_eq!(renamed.len(), 1, "N={n}: a rename builds the renamed layer's row alone: {renamed:?}");
        let first = click_builds(&mut h, "Layer 3");
        assert_eq!(h.state().tree.selection.active, Some(3), "N={n}: the click selects Layer 3");
        assert_eq!(first, 1, "N={n}: the select builds Layer 3's row alone; the other band rows are kept unbuilt");
        let second = click_builds(&mut h, "Layer 5");
        assert_eq!(h.state().tree.selection.active, Some(5), "N={n}: the click moves the selection to Layer 5");
        assert_eq!(second, 2, "N={n}: the rows of Layers 3 and 5 are built, and no other");
    }
}

/// Empties every count log of the collection's rows.
fn take_row_counts() {
    let _ = (take_row_items(), take_row_builds(), take_row_measures(), take_collection_measures());
}

#[test]
fn an_edit_visits_each_band_row_once_and_calls_the_item_fn_only_for_the_row_whose_version_moved() {
    // 20 layers fit in the band; 100 and 600 fill it.
    let mut visited = Vec::new();
    for n in [20, 100, 600] {
        let mut h = panel(n);
        take_row_counts();
        h.state_mut().tree.edit(|tree| tree.layer_mut(7).info.name = String::from("Renamed"));
        // A content step walks its whole band at each visit, so visits equal to the band's rows are one visit each.
        let visits = h.step().last_report().frame.band_rows;
        let built = take_row_items();
        let measured = take_row_builds();
        let _ = row(&h, "Renamed");
        assert_eq!(built.len(), 1, "N={n}: the item fn builds the renamed row alone: {built:?}");
        assert!(measured.is_empty(), "N={n}: no row is built only to be measured (rows take their kind's extent): {measured:?}");
        visited.push(visits);
    }
    assert_eq!(visited[0], 20, "an edit visits each of 20 layers' rows: {visited:?}");
    assert_eq!(visited[1], visited[2], "an edit visits the band, not the list, at 100 and 600 layers: {visited:?}");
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
    // rects; their places in the set move on their kept access nodes, patched in place. So the click runs the new
    // row and no other, and builds no access node of a row but the new one's.
    let mut runs = Vec::new();
    let mut access = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let place = |h: &Harness<App>, label: &str| h.tree().data_of(row(h, label).id).and_then(|node| node.position_in_set());
        let top = "Layer 1";
        assert_eq!(place(&h, top), Some(0), "N={n}: {top} is the first row");
        let rows = h.query_all_by_role(accesskit::Role::TreeItem).len() as u32;
        let target = h.get_by_label("New Layer");
        let _ = take_row_items();
        let added = click(&mut h, target);
        let built = take_row_items();
        assert_eq!(h.state().tree.layers.len(), n + 1, "N={n}: New Layer adds one layer");
        // The button's round reaches it through the panel's view and keeps every row off its path; in the edit's round
        // the rows that stay keep their layer revisions and facts, so they are kept before their item fn runs.
        assert_eq!(built.len(), 1, "N={n}: the click builds the new layer's row and no other: {built:?}");
        assert!(built.iter().all(|(_, times)| *times == 1), "N={n}: the new row is built once in the click: {built:?}");
        assert_eq!(place(&h, top), Some(1), "N={n}: {top} moves one place down the set");
        assert!(added.frame.rounds <= 2, "N={n}: the click and the panel's edit, no round for the moved rows: {added:?}");
        assert!(added.frame.runs < rows / 2, "N={n}: no row of the {rows} in the band runs but the new one: {added:?}");
        assert!(added.frame.access_patches + 1 >= rows, "N={n}: the places of the {rows} rows in view are patched: {added:?}");
        assert!(added.frame.access_rebuilds < rows / 2, "N={n}: no access node of a row that stays is built: {added:?}");
        runs.push(added.frame.runs);
        access.push((added.frame.access_rebuilds, added.frame.access_patches));
    }
    assert_eq!(runs[0], runs[1], "a footer click runs the same nodes at 20 and 600 layers");
    assert_eq!(access[0], access[1], "a footer click builds and patches the same access nodes at 20 and 600 layers");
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
        assert_eq!(h.state().tree.selection.active, Some(5), "N={n}: the clicks select Layer 5");
        assert_eq!(selects, [0, 0], "N={n}: selecting Layer 3, then Layer 5, shapes no text");
    }
}

#[test]
fn a_rename_keystroke_lays_out_one_text() {
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 4");
        h.click(&target);
        h.key_press(Key::F2);
        h.settle();
        h.type_text("S");
        let mut laid = h.type_text("k").last_report().frame.text_layouts;
        laid += h.step_dt(FRAME).frame.text_layouts;
        assert_eq!(laid, 1, "N={n}: a typed character shapes the field's new text and nothing else");
    }
}

/// A row run shapes each text it paints once, not once per measure and per paint look: the renamed row paints its new
/// label.
#[test]
fn a_row_run_shapes_each_painted_text_once() {
    for n in [20, 600] {
        let mut h = panel(n);
        h.state_mut().tree.edit(|tree| tree.layer_mut(7).info.name = String::from("Renamed"));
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
        assert_eq!(h.state().tree.layers.len(), n, "N={n}: the app ignores Delete Layer");
        assert_eq!(visits, 0, "N={n}: the list visits no band row");
        assert_eq!(measures, Vec::new(), "N={n}: the list runs no step 5");
    }
}

#[test]
fn a_row_press_builds_each_band_row_once_and_only_the_pressed_row_again() {
    // The list's instance takes the press and delivers it, so the list does not run and the band is not built again;
    // the rounds after the delivery mark only the rows whose facts moved, which the panel's view reaches alone.
    let mut costs = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 3");
        h.hover(&target);
        let _ = take_row_items();
        h.press(&target);
        let pressed = h.last_report();
        let placed = take_row_items();
        let again: Vec<_> = placed.iter().filter(|(_, times)| *times > 1).collect();
        assert!(pressed.frame.rounds <= 2, "N={n}: a row press is the delivery and at most the edit's round: {pressed:?}");
        assert!(again.len() <= 1, "N={n}: only the pressed row is built in the later rounds: {again:?} of {placed:?}");
        costs.push((pressed.frame.rounds, again.len()));
    }
    assert_eq!(costs[0], costs[1], "a row press takes the same rounds and builds the same rows again at 20 and 600 layers");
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
fn a_landing_thumbnail_runs_only_its_own_node() {
    // Few enough layers that every row shows, so the access tree lists every row the band built.
    for n in [5, 10] {
        let mut settings = LayersSettings::default();
        settings.options.thumbnail_size = ThumbSize::Medium;
        let app = App { tree: Tracked::new(FakeLayers::flat(n)), settings };
        let mut h = Harness::builder().with_size(PANEL).build_ui_state(view, app);
        let mut runs = Vec::new();
        for _ in 0..30 {
            let report = h.step_dt(FRAME);
            if !report.ran {
                break;
            }
            runs.push(report.frame.runs);
        }
        let rows = h.query_all_by_role(accesskit::Role::TreeItem).len() as u32;
        // The first frame builds the panel; each later one runs only the thumbnails whose pictures landed, one run each.
        let landed: u32 = runs.iter().skip(1).sum();
        assert_eq!(landed, rows, "N={n}: every row's thumbnail lands with one run of its own node and no row runs: {runs:?}");
    }
}

#[test]
fn a_rows_eye_flips_its_layer_from_a_click_and_from_its_toggle_node() {
    let mut h = panel(20);
    let visible = |h: &Harness<App>| h.state().tree.layers.iter().find(|layer| layer.id == 3).map(|layer| layer.info.visible);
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
        let mut held = Vec::new();
        for share in [0.25, 0.3, 0.35, 0.4] {
            h.hover(&at(share));
            held.push(h.last_report().frame.runs);
        }
        assert!(held.iter().all(|&runs| runs == 0), "N={n}: a drag move that keeps the drop result runs nothing: {held:?}");
        // Into the bottom half: the drop lands after the row, and the list runs.
        h.hover(&at(0.8));
        let moved = h.last_report();
        assert!(moved.frame.runs > 0, "N={n}: a move that changes the drop result runs the list: {moved:?}");
        changed.push(moved.frame.runs);
        h.release_at(at(0.8).center());
    }
    assert_eq!(changed[0], changed[1], "a drop result change runs the same nodes at 20 and 600 layers: {changed:?}");
}

#[test]
fn a_selecting_press_takes_two_rounds_and_builds_only_the_rows_whose_facts_moved() {
    // The list's instance takes the press and delivers it: the delivery moves the lead (round 1), and the panel's
    // edit of the active layer reaches the rows whose facts moved (round 2). The list itself does not run. A pick that
    // waits for the release delivers on the press and edits nothing yet: the press takes one round then.
    let mut rounds = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 3");
        h.hover(&target);
        let _ = take_row_items();
        h.press(&target);
        let pressed = h.last_report();
        let built = take_row_items();
        assert!(pressed.frame.rounds <= 2, "N={n}: a selecting press is the delivery and the edit's round: {pressed:?}");
        rounds.push(pressed.frame.rounds);
        assert!(built.len() <= 2, "N={n}: only the rows the lead left and reached are built: {built:?}");
        assert!(built.iter().all(|(_, times)| *times == 1), "N={n}: each moved row is built once: {built:?}");
        h.release(&target);
        assert_eq!(h.state().tree.selection.active, Some(3), "N={n}: the click selects Layer 3");
    }
    assert_eq!(rounds[0], rounds[1], "a selecting press takes as many rounds at 20 as at 600 layers");
}

#[test]
#[ignore = "needs views and the list on handlers (plan step 4: band rows as keyed views, `ItemsInstance` calling `on_event`)"]
fn a_selecting_press_takes_one_build_pass_and_runs_only_the_rows_whose_selection_flipped() {
    // The list's instance resolves the pick at event time and calls the panel's handler, which selects the layer; the
    // one build pass that follows runs the rows whose `selected` flipped (the old and the new active row), nothing else.
    let mut rounds = Vec::new();
    for n in [20, 600] {
        let mut h = panel(n);
        let target = row(&h, "Layer 3");
        h.hover(&target);
        let _ = take_row_items();
        h.press(&target);
        let pressed = h.last_report();
        let built = take_row_items();
        assert_eq!(pressed.frame.rounds, 1, "N={n}: a selecting press is one build pass: {pressed:?}");
        rounds.push(pressed.frame.rounds);
        assert_eq!(built.len(), 2, "N={n}: the rows whose selection flipped run: {built:?}");
        assert!(built.iter().all(|(_, times)| *times == 1), "N={n}: each flipped row runs once: {built:?}");
        h.release(&target);
        assert_eq!(h.state().tree.selection.active, Some(3), "N={n}: the click selects Layer 3");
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
fn a_footer_press_runs_nothing_and_its_release_adds_the_layer_in_two_rounds() {
    for n in [20, 600] {
        let mut h = panel(n);
        let target = h.get_by_label("New Layer");
        h.hover(&target);
        h.press(&target);
        let pressed = h.last_report();
        assert_eq!(pressed.frame.rounds, 0, "N={n}: the button's instance takes the press: {pressed:?}");
        assert_eq!(pressed.frame.runs, 0, "N={n}: a press on New Layer runs no node: {pressed:?}");
        let _ = take_row_items();
        h.release(&target);
        let released = h.last_report();
        let built = take_row_items();
        assert_eq!(h.state().tree.layers.len(), n + 1, "N={n}: New Layer adds one layer");
        assert_eq!(released.frame.rounds, 2, "N={n}: the click's delivery and the panel's edit: {released:?}");
        assert_eq!(built.len(), 1, "N={n}: the release builds the new layer's row alone: {built:?}");
    }
}
