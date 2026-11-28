//! The rows: the display order over the tree, the `List` wiring, and the mapping of the list's
//! events to the panel's.

mod map;
mod rows;

pub(in crate::ui::panel) use map::{MapState, map_events, start_rename};
pub(in crate::ui::panel) use rows::{LazyRows, RevealPlan, RowsModel, ToggleSweeps, reveal_plan, thumb_click_replaces_select};

use craft_behavior::{ColumnWidth, CopyKeys, IconId};
use craft_keymap::Mods;
use craft_ui::contract::Ui;
use craft_ui::contract::{ColumnSpec, DropAt, DropKind, DropPlace, ListDrag, PendingDrop, Props as _, ReorderRule, RowUi, ToggleColumn};
use craft_ui::list::{List, ListRowUi as _, RowEvent};
use craft_ui::runtime::env::Label;
use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

use super::context::{PanelContext, RowCx, RowFacts, ThumbHost, TrailingCell};
use super::drag::{LayersDrag, accepts_drop, accepts_part_drop, clip_cursor, host_drop_place, layer_drop};
use super::events::{LayerDrop, LayerMove, LayersEvent};
use super::row::{EYE, LOCK, NAME, build_row};
use super::{LayerRowLook, LayersPanelWords};
use crate::ui::filter::LayerFilter;
use crate::ui::options::LayersOptions;
use crate::ui::thumbs::{LayerThumb, ThumbContents};
use crate::ui::tree::{LayerRowKey, LayerSelection, LayerTree, SubRowGroup};
use craft_ui::contract::MemoKey;
use craft_ui::primitives::textures::{ThumbSource, Thumbnails};

/// What the rows' pass returns.
pub(super) struct BodyOutput<Id> {
    /// The panel events the list's run made (its `on_event` takes the picks at event time).
    pub(super) events: Vec<LayersEvent<Id>>,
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
    pub(super) source: Option<SourceOf<A, T::Id>>,
    pub(super) trailing: Option<Rc<dyn TrailingCell<T::Id>>>,
    pub(super) filter: LayerFilter,
    pub(super) opened: Vec<T::Id>,
    pub(super) row_input: LayersRowInput<T::Id>,
    pub(super) on_event: Box<dyn FnMut(&mut craft_ui::contract::Act<'_, A>, craft_ui::contract::CollectionEvent<LayerRowKey<T::Id>, RowEvent>)>,
}

/// What every band row shows besides the app's data: compared in each band row's props, so a change runs every band
/// row and an equal value none.
#[derive(Clone)]
pub(super) struct LayersRowInput<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) list: craft_ui::contract::Id,
    pub(super) document: Option<u64>,
    pub(super) options: LayersOptions,
    pub(super) words: LayersPanelWords,
    pub(super) lock_column: bool,
    pub(super) look: LayerRowLook,
    pub(super) thumbs: Option<Thumbnails<LayerThumb<Id>>>,
    /// The filter lists closed groups' contents: a group row shows a disclosure only when its contents are listed.
    pub(super) open_all: bool,
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> PartialEq for LayersRowInput<Id> {
    fn eq(&self, other: &Self) -> bool {
        (self.list, self.document, &self.options, self.lock_column, self.look, &self.thumbs, self.open_all)
            == (other.list, other.document, &other.options, other.lock_column, other.look, &other.thumbs, other.open_all)
            && MemoKey::of(&self.words) == MemoKey::of(&other.words)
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
    reveal: &RevealPlan<T::Id>,
    lock_name: &Label,
    state: MapState<'_, T::Id>,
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
    let host_place = |at: &DropAt<LayerRowKey<T::Id>>| host_drop_place(rows.get().keys(), &parent_of, at);

    let ModelParts { tree, source, trailing, filter, opened, row_input, mut on_event } = parts;
    let thumbs = rows.thumbs;
    let keys_tree = tree.clone();
    let selected_tree = tree.clone();
    let lead_tree = tree.clone();
    let mut list = List::new(cx.words.list.clone())
        .id(cx.list)
        .tree(true)
        .reorder(ReorderRule::new().into_groups().copy_with(CopyKeys::Alt))
        .allow_empty(true)
        .deletable(cx.deletable)
        .rename(true)
        .rename_column(NAME)
        .columns(columns)
        .keys(move |app: &A| Arc::new(RowsModel::walk(keys_tree(app), &filter, &opened, thumbs)))
        .selected(move |app: &A, key: &LayerRowKey<T::Id>| selected_in(&selected_tree(app).selection(), key))
        .lead(move |app: &A| lead_in(&lead_tree(app).selection()))
        .row_input(row_input)
        .row(move |app: &A, row: &mut RowUi<'_, '_, '_, LayerRowKey<T::Id>>| show_row(app, row, &tree, source.as_ref(), trailing.as_deref()))
        .on_event(move |act, event| on_event(act, event))
        .can_rename(|key| matches!(key, LayerRowKey::Layer(id) if cx.tree().info(id).renamable))
        // The held modifiers are read while a drag is judged, so a drop's copy or move follows them.
        .accepts(|drag: &ListDrag<LayerRowKey<T::Id>>, _over, insert| accepts_drop(cx.tree(), drag, rows.get().keys(), insert, ctx.modifiers()))
        .drag_payload({
            let document = cx.document;
            move |drag: &ListDrag<LayerRowKey<T::Id>>| Some(LayersDrag::of_rows(drag, document))
        })
        .takes_drop(DropKind::new(DropPlace::Onto, move |drag: &LayersDrag<T::Id>, at: &DropAt<LayerRowKey<T::Id>>| {
            accepts_part_drop(cx.tree(), list_id, drag, at)
        }))
        .edge_press(Mods::ALT, |above: &LayerRowKey<T::Id>, below: &LayerRowKey<T::Id>| clip_cursor(cx.tree(), above, below));
    if let Some(drops) = cx.drops {
        list = drops.kinds(list, &host_place);
    }
    // The reveal moves the lead, so a layer revealed with a sub-row of its own selected reveals that row.
    if let Some(id) = reveal.target.clone() {
        let order = rows.get().keys();
        if order.iter().any(|key| matches!(key, LayerRowKey::Layer(k) if *k == id)) {
            let key = match cx.selection().sub_row {
                Some(row) if *row.layer() == id && order.contains(&row) => row,
                _ => LayerRowKey::Layer(id),
            };
            list = list.reveal(key);
        }
    }
    let out = list.show(app, ui);

    let mut events: Vec<LayersEvent<T::Id>> = reveal.opens.iter().cloned().map(LayersEvent::Open).collect();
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
    map_events(cx, rows, lock_name, state, out.events, &mut events);
    BodyOutput { events, response: out.response, drop_preview }
}

/// A band row: its tree facts in one memo, so the row runs again only when they move (or its selected or lead fact
/// flips, or the row input changes); then the row the panel builds from them.
fn show_row<A: 'static, T: LayerTree + 'static>(
    app: &A,
    row: &mut RowUi<'_, '_, '_, LayerRowKey<T::Id>>,
    tree: &TreeOf<A, T>,
    source: Option<&SourceOf<A, T::Id>>,
    trailing: Option<&dyn TrailingCell<T::Id>>,
) {
    let Some(input) = row.row_input::<LayersRowInput<T::Id>>().cloned() else { return };
    let key = row.key().clone();
    let facts = {
        let (tree, source) = (tree.clone(), source.cloned());
        row.ui().memo(app, (key.clone(), input.options.thumbnail_contents), move |app: &A, (key, contents): &(LayerRowKey<T::Id>, ThumbContents)| {
            row_facts(tree(app), source.as_ref().map(|source| source(app)), *contents, key)
        })
    };
    #[cfg(feature = "screen-testing")]
    super::note_row_run(&key);
    let held = row.ui().ctx().modifiers();
    let thumbs = match (&input.thumbs, source) {
        (Some(thumbnails), Some(source)) => Some(ThumbHost { thumbnails, source: source(app) }),
        _ => None,
    };
    let app_any: &dyn Any = app;
    let cx = RowCx {
        list: input.list,
        document: input.document,
        options: &input.options,
        thumbs,
        words: &input.words,
        lock_column: input.lock_column,
        trailing: trailing.map(|cell| (app_any, cell)),
        held,
        look: input.look,
        facts: &facts,
    };
    let has_children = if input.open_all { row.state().open } else { facts.children };
    let built = build_row(&cx, &key).cells(row.cells()).state(row.state().clone()).depth(facts.paint_depth);
    let built = if has_children { built.group(row.state().open) } else { built };
    let _ = row.show_list_row(built);
}

/// The facts of the row `key` in `tree`: what [`build_row`] reads of the tree, with the revisions of its pictures.
fn row_facts<T: LayerTree>(
    tree: &T,
    source: Option<&dyn ThumbSource<LayerThumb<T::Id>>>,
    contents: ThumbContents,
    key: &LayerRowKey<T::Id>,
) -> RowFacts {
    let id = key.layer();
    let selection = tree.selection();
    let active = selection.active.as_ref() == Some(id);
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
    let mut depth = 0;
    let mut up = tree.parent(id);
    while let Some(parent) = up {
        depth += 1;
        up = tree.parent(&parent);
    }
    let paint_depth = if matches!(key, LayerRowKey::Effects(..) | LayerRowKey::Filters(..)) { depth + 1 } else { depth };
    RowFacts {
        info: tree.info(id),
        sub,
        active,
        target: if active { selection.target } else { crate::ui::tree::LayerPart::Pixels },
        hovered: tree.hovered().as_ref() == Some(id),
        effects_open: tree.effects_open(id),
        pictures,
        paint_depth,
        children: matches!(key, LayerRowKey::Layer(_)) && !tree.children(Some(id)).is_empty(),
    }
}
