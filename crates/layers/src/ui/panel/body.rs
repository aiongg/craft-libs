//! The rows: the display order over the tree, the `List` wiring, and the mapping of the list's
//! events to the panel's.

mod map;
mod rows;

pub(in crate::ui::panel) use map::{MapState, map_events, start_rename};
pub(in crate::ui::panel) use rows::{LazyRows, RevealPlan, RowsModel, ToggleSweeps, reveal_plan, row_text, thumb_click_replaces_select, toggled};

use craft_behavior::{ColumnWidth, CopyKeys, IconId};
use craft_keymap::Mods;
use craft_ui::contract::{ColumnSpec, DropAt, DropPlace, ListDrag, PendingDrop, Props as _, ReorderRule, RowUi, ToggleColumn};
use craft_ui::contract::{Memo, PaintFact, Reader, Ui};
use craft_ui::list::{List, ListRowUi as _, RowEvent, ThumbSize};
use craft_ui::runtime::env::Label;
use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

use super::context::{AppPictures, HostDrops, PanelContext, RowCx, RowFacts, ThumbHost, TrailingCell};
use super::drag::{LayersDrag, accepts_drop, accepts_part_drop, clip_cursor, clip_line, layer_drop};
use super::events::{LayerDrop, LayerMove};
use super::row::{EYE, LOCK, NAME, build_row};
use super::{LayerRowLook, LayersPanelWords};
use crate::ui::filter::LayerFilter;
use crate::ui::options::LayersOptions;
use crate::ui::thumbs::{LayerThumb, ThumbContents};
use crate::ui::tree::{LayerPart, LayerRowKey, LayerSelection, LayerTree, SubRowGroup};
use craft_ui::contract::MemoKey;
use craft_ui::primitives::textures::{ThumbSource, Thumbnails};

/// What the rows' pass returns; every list event reaches the panel through the list's `on_event`.
pub(super) struct BodyOutput<Id> {
    pub(super) response: craft_ui::contract::Response,
    pub(super) drop_preview: Option<LayerMove<Id>>,
}

/// The tree accessor a panel is made with: the app's tree, read through the app the host lends.
pub(super) type TreeOf<A, T> = Rc<dyn Fn(&A) -> &T>;
/// The app's thumbnail source.
pub(super) type SourceOf<A, Id> = Rc<dyn Fn(&A) -> &dyn ThumbSource<LayerThumb<Id>>>;

/// What the list's closures (`keys`, `selected`, `lead`, `row`, `on_event`) take from the panel: `'static` values,
/// replaced at each panel run.
pub(super) struct ModelParts<A, T: LayerTree + 'static> {
    pub(super) tree: TreeOf<A, T>,
    /// The panel's memo of the tree's selection.
    pub(super) selection: Memo<LayerSelection<T::Id>>,
    pub(super) source: Option<SourceOf<A, T::Id>>,
    pub(super) trailing: Option<Rc<dyn TrailingCell<T::Id>>>,
    pub(super) filter: LayerFilter,
    pub(super) opened: Vec<T::Id>,
    pub(super) row_input: LayersRowInput<T::Id>,
    /// The host's drops from outside the rows (`LayersPanel::takes_drop`).
    pub(super) drops: Option<Rc<dyn HostDrops<A, T>>>,
    pub(super) on_event: Box<dyn FnMut(&mut craft_ui::contract::Act<'_, A>, craft_ui::contract::CollectionEvent<LayerRowKey<T::Id>, RowEvent>)>,
}

/// What every band row shows besides the app's data: compared in each band row's props, so a change runs every band
/// row and an equal value none.
#[derive(Clone)]
pub(super) struct LayersRowInput<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) list: craft_ui::contract::Id,
    pub(super) document: Option<u64>,
    pub(super) options: LayersOptions,
    /// The env's words, compared by pointer first: the env hands out one value per word set.
    pub(super) words: Arc<LayersPanelWords>,
    pub(super) lock_column: bool,
    pub(super) look: LayerRowLook,
    pub(super) thumbs: Option<Thumbnails<LayerThumb<Id>>>,
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> PartialEq for LayersRowInput<Id> {
    fn eq(&self, other: &Self) -> bool {
        (self.list, self.document, &self.options, self.lock_column, self.look, &self.thumbs)
            == (other.list, other.document, &other.options, other.lock_column, other.look, &other.thumbs)
            && (Arc::ptr_eq(&self.words, &other.words) || MemoKey::of(&*self.words) == MemoKey::of(&*other.words))
    }
}

pub(super) fn selected_in<Id: PartialEq>(selection: &LayerSelection<Id>, key: &LayerRowKey<Id>) -> bool {
    match key {
        LayerRowKey::Layer(id) => selection.layers.contains(id),
        _ => selection.sub_row.as_ref() == Some(key),
    }
}

/// The list's lead: the sub-row selected on its own, else the active layer.
fn lead_in<Id: Clone>(selection: &LayerSelection<Id>) -> Option<LayerRowKey<Id>> {
    selection.sub_row.clone().or_else(|| selection.active.clone().map(LayerRowKey::Layer))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show_body<A: 'static, T: LayerTree + 'static>(
    ui: &mut Ui,
    app: &A,
    cx: &PanelContext<'_, T>,
    parts: ModelParts<A, T>,
    rows: &LazyRows<'_, T>,
    reveal: Option<LayerRowKey<T::Id>>,
) -> BodyOutput<T::Id> {
    let eye = cx.visibility_key.map_or(ToggleColumn::sweepable(), |key| ToggleColumn::sweepable().key(key));
    let mut columns = vec![ColumnSpec::toggle(EYE, Label::Empty, eye).icon(IconId::new("eye"))];
    if cx.lock_column {
        columns.push(ColumnSpec::toggle(LOCK, Label::Empty, ToggleColumn::sweepable()).icon(IconId::new("lock")));
    }
    columns.push(ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)));
    let parent_of = |id: &T::Id| cx.tree().parent(id);
    let ctx = ui.ctx().clone();
    let list_id = cx.list;

    let ModelParts { tree, selection, source, trailing, filter, opened, row_input, drops, mut on_event } = parts;
    let thumbs = rows.thumbs;
    let keys_tree = tree.clone();
    let toggled_tree = tree.clone();
    let edge_tree = tree.clone();
    let selected_tree = tree.clone();
    let text_tree = tree.clone();
    let lead_tree = tree.clone();
    let (rename_tree, accepts_tree, part_tree, drops_tree) = (tree.clone(), tree.clone(), tree.clone(), tree.clone());
    let mut list = List::new(cx.words.list.clone())
        .id(cx.list)
        .tree(true)
        .reorder(ReorderRule::new().into_groups().copy_with(CopyKeys::Alt))
        .allow_empty(true)
        .deletable(cx.deletable)
        .rename(true)
        .rename_column(NAME)
        .columns(columns)
        .keys((filter, opened, thumbs), move |app: &A, (filter, opened, thumbs): &(LayerFilter, Vec<T::Id>, ThumbSize)| {
            #[cfg(feature = "screen-testing")]
            super::note_walk();
            Arc::new(RowsModel::walk(keys_tree(app), filter, opened, *thumbs))
        })
        .selected(move |app: &A, key: &LayerRowKey<T::Id>, reader: &mut Reader<'_>| match key {
            LayerRowKey::Layer(id) if T::SELECTION_PER_LAYER => selected_tree(app).is_selected(id),
            _ => reader.with(selection, |selection| selected_in(selection, key)),
        })
        .lead(move |_: &A, reader: &mut Reader<'_>| reader.with(selection, lead_in))
        // A row's name is asked when the list needs it (type-ahead, a rename's draft): the walk reads no name.
        .text(move |app: &A, key: &LayerRowKey<T::Id>| row_text(text_tree(app), key))
        .toggled(move |app: &A, key: &LayerRowKey<T::Id>, column: &craft_behavior::ColumnKey| toggled(toggled_tree(app), key, column))
        .row_input(row_input)
        .row(move |app: &A, row: &mut RowUi<'_, '_, '_, LayerRowKey<T::Id>>| {
            show_row(app, row, (&tree, selection), source.as_ref(), trailing.as_deref());
        })
        .on_event(move |act, event| on_event(act, event))
        .app_can_rename(move |app: &A, key: &LayerRowKey<T::Id>| matches!(key, LayerRowKey::Layer(id) if rename_tree(app).info(id).renamable))
        // The held modifiers are read while a drag is judged, so a drop's copy or move follows them.
        .app_accepts(move |app: &A, order: &RowsModel<T::Id>, drag: &ListDrag<LayerRowKey<T::Id>>, _over, insert| {
            accepts_drop(accepts_tree(app), drag, order.keys(), insert, ctx.modifiers())
        })
        .drag_payload({
            let document = cx.document;
            move |drag: &ListDrag<LayerRowKey<T::Id>>| Some(LayersDrag::of_rows(drag, document))
        })
        .app_takes_drop(DropPlace::Onto, move |app: &A, _: &RowsModel<T::Id>, drag: &LayersDrag<T::Id>, at: &DropAt<LayerRowKey<T::Id>>| {
            accepts_part_drop(part_tree(app), list_id, drag, at)
        })
        // The line under a layer stacked on its next sibling clips it; the row below the line reads the clip cursor
        // from the upper layer's clip state, so a clip runs only the rows whose cursor changed.
        .edge_press(
            Mods::ALT,
            |rows: &RowsModel<T::Id>, above: usize| clip_line(rows, above),
            move |app: &A, upper: &LayerRowKey<T::Id>| clip_cursor(edge_tree(app), upper),
        );
    if T::SELECTION_PER_LAYER {
        // Each row asks its own layer whether it is active, so a select evaluates only the rows whose lead flips. The
        // active layer leads unless a sub-row is selected on its own (`lead_in`): only that layer's row reads the
        // panel's selection for it.
        list = list.row_lead(move |app: &A, key: &LayerRowKey<T::Id>, reader: &mut Reader<'_>| match key {
            LayerRowKey::Layer(id) => lead_tree(app).is_active(id) && reader.with(selection, |selection| selection.sub_row.is_none()),
            _ => reader.with(selection, |selection| selection.sub_row.as_ref() == Some(key)),
        });
    }
    if let Some(drops) = drops {
        list = drops.kinds(list, drops_tree);
    }
    if let Some(key) = reveal {
        list = list.reveal(key);
    }
    let out = list.show(app, ui);

    let drop_preview = match &out.pending_drop {
        Some(PendingDrop::Reorder(mv)) if cx.options.preview_on_canvas_when_reordering => {
            let model = rows.get();
            match layer_drop(mv, model.keys(), &parent_of, model.filtered) {
                Some(LayerDrop::Layers(layers)) => Some(layers),
                _ => None,
            }
        }
        _ => None,
    };
    BodyOutput { response: out.response, drop_preview }
}

/// The row the list reveals for the reveal plan's target in the display order `rows`: the reveal moves the lead, so a
/// layer revealed with a sub-row of its own selected reveals that row. `None` without a target or when its row is not
/// in the order.
pub(super) fn reveal_key<T: LayerTree>(cx: &PanelContext<'_, T>, rows: &LazyRows<'_, T>, reveal: &RevealPlan<T::Id>) -> Option<LayerRowKey<T::Id>> {
    let id = reveal.target.clone()?;
    let order = rows.get().keys();
    if !order.iter().any(|key| matches!(key, LayerRowKey::Layer(k) if *k == id)) {
        return None;
    }
    Some(match cx.selection().sub_row {
        Some(row) if *row.layer() == id && order.contains(&row) => row,
        _ => LayerRowKey::Layer(id),
    })
}

/// A band row: whether its layer is active in one memo, its tree facts in another, which reads the panel's selection
/// memo for the target part only while the layer is active, so the row runs again only when they move (or its selected
/// or lead fact flips, or the row input changes); then the row the panel builds from them.
fn show_row<A: 'static, T: LayerTree + 'static>(
    app: &A,
    row: &mut RowUi<'_, '_, '_, LayerRowKey<T::Id>>,
    (tree, selection): (&TreeOf<A, T>, Memo<LayerSelection<T::Id>>),
    source: Option<&SourceOf<A, T::Id>>,
    trailing: Option<&dyn TrailingCell<T::Id>>,
) {
    let Some(input) = row.row_input::<LayersRowInput<T::Id>>().cloned() else { return };
    let key = row.key().clone();
    // Whether the row's layer is the active one, which the row's paint reads (its thumbnail target, its corner mark):
    // its own layer's fact for a tree that keeps one per layer, else a test of the panel's selection memo.
    let active = {
        let deps = (key.clone(), selection);
        let tree = tree.clone();
        row.ui().memo_cell(
            app,
            deps,
            move |app: &A, (key, selection): &(LayerRowKey<T::Id>, Memo<LayerSelection<T::Id>>), reader: &mut Reader<'_>| {
                if T::SELECTION_PER_LAYER { tree(app).is_active(key.layer()) } else { reader.with(*selection, |selection| is_active(selection, key)) }
            },
        )
    };
    let facts = {
        let (tree, source) = (tree.clone(), source.cloned());
        let deps = (key.clone(), input.options.thumbnail_contents, selection, active);
        row.ui().memo(app, deps, move |app: &A, (key, contents, selection, active): &FactDeps<T::Id>, reader: &mut Reader<'_>| {
            let target = if reader.get(*active) { reader.with(*selection, |selection| selection.target) } else { LayerPart::Pixels };
            row_facts(tree(app), source.as_ref().map(|source| source(app)), *contents, key, target)
        })
    };
    #[cfg(feature = "screen-testing")]
    super::note_row_run(&key);
    // The facts memo reads every picture's revision, so a picture change runs the row; the source itself is taken with
    // no read, or every document write would run every band row. Each picture is a paint slot of the row whose reader
    // reads its texture with the lent app: a picture that lands fills that slot alone and runs no node.
    let pictures =
        input.thumbs.as_ref().zip(source).map(|(thumbnails, source)| AppPictures { thumbnails: thumbnails.clone(), source: Rc::clone(source) });
    let thumbs = pictures.as_ref().map(|pictures| ThumbHost { source: craft_ui_rt::untracked(|| (pictures.source)(app)), pictures });
    let app_any: &dyn Any = app;
    let cx = RowCx {
        list: input.list,
        document: input.document,
        options: &input.options,
        thumbs,
        words: &input.words,
        lock_column: input.lock_column,
        trailing: trailing.map(|cell| (app_any, cell)),
        look: input.look,
        facts: &facts,
        active: PaintFact::of(active),
    };
    let built = build_row(&cx, &key).cells(row.cells()).state(row.state().clone()).depth(row.depth());
    let built = if row.has_children() { built.group(row.state().open) } else { built };
    let _ = row.show_list_row(built);
}

/// Whether the row `key`'s layer is the active layer of `selection`.
fn is_active<Id: PartialEq>(selection: &LayerSelection<Id>, key: &LayerRowKey<Id>) -> bool {
    selection.active.as_ref() == Some(key.layer())
}

/// What a band row's facts memo depends on besides the app: its key, the thumbnails' contents, the panel's selection
/// memo and the row's active memo.
type FactDeps<Id> = (LayerRowKey<Id>, ThumbContents, Memo<LayerSelection<Id>>, Memo<bool>);

/// The facts of the row `key` in `tree` with the selection's `target` part (`Pixels` when the layer is not active):
/// what [`build_row`] reads of the tree, with the revisions of its pictures.
fn row_facts<T: LayerTree>(
    tree: &T,
    source: Option<&dyn ThumbSource<LayerThumb<T::Id>>>,
    contents: ThumbContents,
    key: &LayerRowKey<T::Id>,
    target: LayerPart,
) -> RowFacts {
    let id = key.layer();
    let sub = match key {
        LayerRowKey::Effects(_, index) | LayerRowKey::Filters(_, index) => {
            let group = if matches!(key, LayerRowKey::Effects(..)) { SubRowGroup::Effects } else { SubRowGroup::SmartFilters };
            tree.sub_rows(id, group).and_then(|rows| match index {
                None => Some(rows.header),
                Some(at) => rows.items.into_iter().nth(*at),
            })
        }
        _ => None,
    };
    let revision = |thumb: LayerThumb<T::Id>| source.map(|source| source.key_revision(&thumb));
    let pictures = match key {
        LayerRowKey::Layer(id) => [
            revision(LayerThumb::pixels(id.clone(), contents)),
            revision(LayerThumb::frame_content(id.clone(), contents)),
            revision(LayerThumb::mask(id.clone())),
            revision(LayerThumb::vector_mask(id.clone())),
        ],
        LayerRowKey::Filters(id, None) => [revision(LayerThumb::filter_mask(id.clone())), None, None, None],
        LayerRowKey::Filters(..) | LayerRowKey::Effects(..) | LayerRowKey::Mask(..) => [None; 4],
    };
    RowFacts { info: tree.info(id), sub, target, hovered: tree.hovered().as_ref() == Some(id), effects_open: tree.effects_open(id), pictures }
}
