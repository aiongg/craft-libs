//! The parts of the Layers panel's rows an app puts together itself: `LayerParts` sets up the list, builds each row and
//! turns what the list reports into the panel's events. `LayersPanel` shows its own rows through them.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{ColumnWidth, CopyKeys, IconId, Selection};
use craft_keymap::{Chord, Mods};
use craft_ui::contract::{
    Bind, CollectionEvent, CollectionResponse, ColumnSpec, DragScope, DropAt, DropKind, DropPlace, ItemCx, ListDrag, PendingDrop, Props as _,
    ReorderRule, ToggleColumn, Tracked,
};
use craft_ui::list::{List, ListRow, ListWords, RowEvent};
use craft_ui::primitives::textures::{ThumbSource, Thumbnails};
use craft_ui::runtime::drag;
use craft_ui::runtime::env::{Env, Label};
use egui::{Id, Rect, Response, Ui};

use super::body::{Claims, LayerRows, ToggleSweeps, list_selection, map_events};
use super::drag::{
    LayersDrag, accepts_drop, accepts_gap, accepts_part_drop, clip_cursor, document_hash, layer_drop, mask_release_event, own_mask, reorderable,
};
use super::events::{LayerColumn, LayerDrop, LayerMove, LayersEvent};
use super::menu::OpenMenu;
use super::row::{EYE, LOCK, NAME, build_row};
use super::{CellMenu, LayerRowLook, LayersPanelWords, RenameOn};
use crate::ui::options::LayersOptions;
use crate::ui::thumbs::LayerThumb;
use crate::ui::tree::{LayerInfo, LayerRowKey, LayerSelection, LayerTree, sub_row_of};

/// The first number of a trailing part an app adds to a layer row
/// ([`TrailingPart::new`](craft_ui::list::TrailingPart::new)); the panel's own parts stay below it.
pub const FIRST_APP_PART: u16 = 100;

/// The thumbnail cache and the app's source of the rows' pictures.
pub(super) struct ThumbHost<'a, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) thumbnails: &'a Thumbnails<LayerThumb<Id>>,
    pub(super) source: &'a dyn ThumbSource<LayerThumb<Id>>,
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Clone for ThumbHost<'_, Id> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Copy for ThumbHost<'_, Id> {}

/// The rows of a Layers panel an app assembles itself, over its [`LayerTree`].
///
/// ```ignore
/// Stack::new().fill().header(|ui, _| my_header(ui)).show(ui, |ui, stack| {
///     let rows = LayerRows::new(stack, &tree, &filter);
///     let memory = stack.memory::<LayerListMemory<LayerId>>();
///     let parts = LayerParts::new(ui, &tree).thumbnails(&thumbs, &source);
///     let mut selection = parts.start(ui, memory);
///     let shown = parts
///         .list(ui, &rows, &mut selection)
///         .show_items(ui, &rows, &mut |_, item| my_change(parts.row(&rows, item, memory)));
///     let out = parts.finish(ui, &rows, memory, &selection, shown);
///     app.apply(out.events);
/// })
/// ```
///
/// Selection, the list's keys, drags with their drop rules, renames, the eye and lock sweeps, scrolling and the rows'
/// access names work as in [`LayersPanel`](super::LayersPanel), which shows its rows through the same functions. The
/// app shows the menus itself: a right-click is the list's `CollectionEvent::ContextMenu` in `shown.events`.
///
/// Experimental: it may change in any release.
pub struct LayerParts<'a, T: LayerTree> {
    /// The place the rows' list takes its id from.
    scope: Id,
    /// The rows' list, which drags name.
    pub(super) list: Id,
    /// The hash of the document the panel shows, which the drags it starts carry.
    pub(super) document: Option<u64>,
    pub(super) tree: &'a T,
    pub(super) selection: LayerSelection<T::Id>,
    pub(super) options: Cow<'a, LayersOptions>,
    pub(super) thumbs: Option<ThumbHost<'a, T::Id>>,
    pub(super) words: Arc<LayersPanelWords>,
    pub(super) list_words: Arc<ListWords>,
    pub(super) lock_column: bool,
    /// The app's key that flips the selected layers' eyes.
    visibility_key: Option<Chord>,
    /// Rows of layers with effects show the `fx` badge and the effects disclosure.
    pub(super) effects_parts: bool,
    /// The modifiers whose presses on an eye or lock are the app's.
    pub(super) claims: Claims,
    /// The modifiers held this pass: the thumbnails' load cursor follows them.
    pub(super) held: Mods,
    /// How the rows are drawn.
    pub(super) look: LayerRowLook,
    /// Which click renames a row.
    pub(super) rename_on: RenameOn,
    /// Which of the selected rows a drag carries.
    pub(super) drag_scope: DragScope,
    /// Alt copies the dragged rows.
    pub(super) drag_copies: bool,
    /// Only a primary press selects; a right-click leaves the selection.
    pub(super) primary_picks: bool,
    /// Which menu a right-click on an eye or a lock opens.
    pub(super) cell_menu: CellMenu,
}

/// What the rows keep between passes, which the app holds for them, one per list
/// (`stack.memory::<LayerListMemory<LayerId>>()`): the selection's anchor, the eye or lock sweep in progress and the
/// rows a mask drag is over.
///
/// Experimental: it may change in any release.
#[derive(Clone)]
pub struct LayerListMemory<Id> {
    /// The selection anchor the list left, with the layers of the pick that left it.
    pub(super) anchor: Option<LayerRowKey<Id>>,
    pub(super) produced: Vec<Id>,
    /// The menu the last context request chose.
    pub(super) menu: Option<OpenMenu<Id>>,
    /// The eye or lock sweep in progress, with the claims its readers were made for.
    sweeps: Option<(Claims, ToggleSweeps)>,
    /// The layer of each row shown, at its visible rect, in the last pass of the panel's own mask thumbnail drag.
    mask_rows: Vec<(Id, Rect)>,
    /// Whether the pointer was in the window in the previous pass of that drag.
    mask_pointer_in: bool,
    /// This pass: the panel's own mask thumbnail is dragged.
    mask_drag: bool,
    /// This pass: the rows shown while `mask_drag`, to find the one under a release no target takes.
    shown: Vec<(LayerRowKey<Id>, Rect)>,
    /// This pass: the layer whose row the list shows hovered.
    hovered: Option<Id>,
}

impl<Id> Default for LayerListMemory<Id> {
    fn default() -> Self {
        LayerListMemory {
            anchor: None,
            produced: Vec::new(),
            menu: None,
            sweeps: None,
            mask_rows: Vec::new(),
            mask_pointer_in: false,
            mask_drag: false,
            shown: Vec::new(),
            hovered: None,
        }
    }
}

impl<Id> LayerListMemory<Id> {
    /// The sweep readers for `claims`. The claims are added when the readers are made, so an app that changes them
    /// starts new ones.
    pub(super) fn sweeps_for(&mut self, claims: &Claims) -> &mut ToggleSweeps {
        if self.sweeps.as_ref().is_some_and(|(held, _)| held != claims) {
            self.sweeps = None;
        }
        &mut self.sweeps.get_or_insert_with(|| (claims.clone(), ToggleSweeps::claiming(claims))).1
    }
}

/// What [`LayerParts::finish`] returns.
///
/// Experimental: it may change in any release.
#[derive(Debug)]
#[must_use = "the app applies the rows' events"]
#[non_exhaustive]
pub struct LayerListOutput<Id> {
    /// What the user did in the rows this pass, in order.
    pub events: Vec<LayersEvent<Id>>,
    /// The layer move a release of the held rows would make, while Preview on Canvas When Reordering Layers is on.
    pub drop_preview: Option<LayerMove<Id>>,
    /// The layer whose row is under the pointer.
    pub hovered: Option<Id>,
    /// The list.
    pub response: Response,
}

impl<'a, T: LayerTree> LayerParts<'a, T> {
    /// The rows' parts over `tree`, in the scope of `ui`.
    pub fn new(ui: &Ui, tree: &'a Tracked<T>) -> Self {
        let env = Env::of(ui);
        let scope = ui.scope_id();
        let tree: &'a T = tree;
        LayerParts {
            scope,
            list: scope.with("layers-rows"),
            document: None,
            tree,
            selection: tree.selection(),
            options: Cow::Owned(LayersOptions::default()),
            thumbs: None,
            words: env.words::<LayersPanelWords>(),
            list_words: env.words::<ListWords>(),
            lock_column: false,
            visibility_key: None,
            effects_parts: true,
            claims: Claims::default(),
            held: craft_ui::runtime::pointer::mods(ui.ctx()),
            look: LayerRowLook::default(),
            rename_on: RenameOn::default(),
            drag_scope: DragScope::default(),
            drag_copies: true,
            primary_picks: false,
            cell_menu: CellMenu::default(),
        }
    }

    /// The Panel Options: thumbnail size and contents, mask badges, the reorder preview.
    #[must_use]
    pub fn options(mut self, options: &'a LayersOptions) -> Self {
        self.options = Cow::Borrowed(options);
        self
    }

    /// The thumbnail cache and the app's source of the rows' pictures. Without it the rows draw no pictures.
    #[must_use]
    pub fn thumbnails(mut self, thumbnails: &'a Thumbnails<LayerThumb<T::Id>>, source: &'a dyn ThumbSource<LayerThumb<T::Id>>) -> Self {
        self.thumbs = Some(ThumbHost { thumbnails, source });
        self
    }

    /// The document the rows show: they keep their scroll position and lead per document.
    #[must_use]
    pub fn document(self, key: impl std::hash::Hash) -> Self {
        self.of_document(Some(document_hash(key)))
    }

    /// [`document`](Self::document) with its hash.
    pub(super) fn of_document(mut self, document: Option<u64>) -> Self {
        self.document = document;
        self.list = match document {
            Some(document) => self.scope.with(("layers-rows", document)),
            None => self.scope.with("layers-rows"),
        };
        self
    }

    /// A lock toggle column after the eye (default off).
    #[must_use]
    pub fn lock_column(mut self, on: bool) -> Self {
        self.lock_column = on;
        self
    }

    /// The app's key that flips the eyes of the selected layers while the rows have focus.
    #[must_use]
    pub fn visibility_key(mut self, key: Chord) -> Self {
        self.visibility_key = Some(key);
        self
    }

    /// A press with exactly `mods` on a cell of `column` is the app's: it is a [`LayersEvent::CellClick`] and flips
    /// nothing. Without a claim, Alt on an eye shows only that layer.
    #[must_use]
    pub fn claims(mut self, column: LayerColumn, mods: Mods) -> Self {
        self.claims.add(column, mods);
        self
    }

    /// The id of the rows' list, which `request_rename`, `commit_rename` and a focus request name.
    pub fn list_id(&self) -> Id {
        self.list
    }

    /// Begins the rows' pass, before [`list`](Self::list): the tree's selection as the list holds it.
    pub fn start(&self, ui: &Ui, memory: &mut LayerListMemory<T::Id>) -> Selection<LayerRowKey<T::Id>> {
        memory.hovered = None;
        memory.shown.clear();
        memory.mask_drag = drag::active::<LayersDrag<T::Id>>(ui.ctx()).is_some_and(|drag| own_mask(self.list, &drag).is_some());
        list_selection(self, memory)
    }

    /// The list of the rows, set up as the panel's: the eye, lock and name columns, renames, the drop rules and what a
    /// drag carries. It is a plain [`List`], so the app may set any option of it.
    pub fn list<'l>(&'l self, ui: &Ui, rows: &'l LayerRows<'_, T>, selection: &'l mut Selection<LayerRowKey<T::Id>>) -> List<'l, LayerRowKey<T::Id>> {
        let tree = self.tree;
        // Where a drop finds its place by its neighbors alone.
        let relaxed = rows.flattened();
        let order = rows.keys();
        let list_id = self.list;
        let document = self.document;
        let ctx = ui.ctx().clone();

        let eye = self.visibility_key.map_or(ToggleColumn::sweepable(), |key| ToggleColumn::sweepable().key(key));
        let mut columns = vec![ColumnSpec::toggle(EYE, Label::Empty, eye).icon(IconId::new("eye"))];
        if self.lock_column {
            columns.push(ColumnSpec::toggle(LOCK, Label::Empty, ToggleColumn::sweepable()).icon(IconId::new("lock")));
        }
        columns.push(ColumnSpec::new(NAME, Label::Empty, ColumnWidth::fill(1.0)));

        // The space below the rows is the bottom of the top level, except in a flattened view, whose drops land beside the
        // neighbouring listed layers wherever their groups are.
        let reorder = ReorderRule::new().into_groups();
        let reorder = if self.drag_copies { reorder.copy_with(CopyKeys::Alt) } else { reorder };
        let list = List::new(self.words.list.clone())
            .id(list_id)
            .tree(true)
            .reorder(if relaxed { reorder } else { reorder.below_rows_at_top_level() })
            .allow_empty(true)
            // Cmd/Ctrl+A with the rows focused is the app's Select All (pixels); selecting every layer is its own command.
            .select_all(false)
            .rename(true)
            .drag_scope(self.drag_scope)
            .primary_picks(self.primary_picks)
            .columns(columns)
            .selection(Bind::bound(selection))
            .can_rename(move |key| match key {
                LayerRowKey::Layer(id) => tree.info(id).renamable,
                sub => sub_row_of(tree, sub).is_some_and(|row| row.renamable),
            })
            .rename_draft(move |key| key.is_layer().then(|| tree.info(key.layer()).rename_draft).flatten())
            .accepts(move |drag: &ListDrag<LayerRowKey<T::Id>>, over, insert| accepts_gap(drag, rows, order, (over, insert)))
            .accepts_move(move |mv| accepts_drop(tree, mv, order, relaxed, drag::drop_modifiers(&ctx)))
            .top_level_takes(move |drag| relaxed || tree.top_level_takes(&drag.keys))
            .top_level_only(move |drag| tree.top_level_only(&drag.keys))
            .drag_payload(move |drag: &ListDrag<LayerRowKey<T::Id>>| Some(LayersDrag::of_rows(drag, document)))
            .takes_drop(DropKind::new(DropPlace::Onto, move |drag: &LayersDrag<T::Id>, at: &DropAt<LayerRowKey<T::Id>>| {
                accepts_part_drop(tree, list_id, drag, at)
            }))
            .edge_press(Mods::ALT, move |above: &LayerRowKey<T::Id>, below: &LayerRowKey<T::Id>| clip_cursor(tree, above, below));
        match self.rename_on {
            RenameOn::Name => list.rename_column(NAME).rename_on_name_only(true),
            RenameOn::Column => list.rename_column(NAME),
            RenameOn::SlowClick => list.slow_click_rename(true),
        }
    }

    /// The default row of `item`: a plain [`ListRow`] with its cells, state and depth set, which the app may change.
    pub fn row<'r>(&'r self, rows: &LayerRows<'_, T>, item: &ItemCx<'_, '_, LayerRowKey<T::Id>>, memory: &mut LayerListMemory<T::Id>) -> ListRow<'r> {
        self.row_with_info(rows, item, memory).0
    }

    /// [`row`](Self::row) with what the row's layer shows; `None` for a row the tree no longer has.
    pub(super) fn row_with_info<'r>(
        &'r self,
        rows: &LayerRows<'_, T>,
        item: &ItemCx<'_, '_, LayerRowKey<T::Id>>,
        memory: &mut LayerListMemory<T::Id>,
    ) -> (ListRow<'r>, Option<LayerInfo>) {
        let key = item.key;
        if item.row.hovered
            && let LayerRowKey::Layer(id) = key
        {
            memory.hovered = Some(id.clone());
        }
        // The list may build a row more than once in a pass; the last build is where it shows.
        if memory.mask_drag {
            memory.shown.retain(|(shown, _)| shown != key);
            memory.shown.push((key.clone(), item.rect));
        }
        let (row, info) = build_row(self, key);
        let row = row.cells(item.cells()).state(item.row.clone());
        let row = match rows.rows().get(item.at) {
            Some(shown) if shown.has_children => row.depth(shown.paint_depth).group(shown.open),
            Some(shown) => row.depth(shown.paint_depth),
            None => row,
        };
        (row, info)
    }

    /// Ends the rows' pass: what the list reported in `shown`, as the panel's events. `selection` is the one
    /// [`start`](Self::start) gave and the list wrote to.
    pub fn finish(
        &self,
        ui: &Ui,
        rows: &LayerRows<'_, T>,
        memory: &mut LayerListMemory<T::Id>,
        selection: &Selection<LayerRowKey<T::Id>>,
        shown: CollectionResponse<LayerRowKey<T::Id>, RowEvent>,
    ) -> LayerListOutput<T::Id> {
        let CollectionResponse { response, events: reported, pending_drop, .. } = shown;
        let ctx = ui.ctx();
        let drop_preview = match &pending_drop {
            Some(PendingDrop::Reorder(mv)) if self.options.preview_on_canvas_when_reordering => {
                match layer_drop(mv, rows.keys(), &|id| self.tree.parent(id), &reorderable(self.tree), rows.flattened()) {
                    Some(LayerDrop::Layers(layers)) => Some(layers),
                    _ => None,
                }
            }
            _ => None,
        };
        let selection_changed = reported.iter().any(|event| matches!(event, CollectionEvent::Selection { .. }));
        let primary_click = ctx.input(|input| input.pointer.primary_pressed() || input.pointer.primary_released());
        let mut events = Vec::new();
        map_events(self, rows, memory, reported, primary_click, &mut events);
        if memory.mask_drag {
            // A row counts where it shows: inside the list and its clip.
            let clip = response.rect.intersect(ui.clip_rect());
            // A pass that sees no pointer in the window (it left, and a release there reaches no position) keeps no rows, so
            // such a release is over none. A touch lift or a pen leaving while pressed sends the release and the pointer's
            // departure together, which clears the position: a release with a position, after a pass that had the pointer in
            // the window, still counts as in it.
            let (now_in, released_at) = ctx.input(|input| {
                let released = input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: false, .. }));
                (input.pointer.latest_pos().is_some(), released)
            });
            let in_window = now_in || (released_at && memory.mask_pointer_in);
            memory.mask_pointer_in = now_in;
            let shown = std::mem::take(&mut memory.shown);
            memory.mask_rows =
                if in_window { shown.into_iter().map(|(key, rect)| (key.layer().clone(), rect.intersect(clip))).collect() } else { Vec::new() };
        } else if !memory.mask_rows.is_empty() {
            let layer = response.layer_id;
            // A release over a layer above the list, a floating area or a modal, is not over the rows under it.
            let released = drag::ended_with::<LayersDrag<T::Id>>(ctx, layer).filter(|end| {
                let screen = ctx.layer_transform_to_global(layer).map_or(end.at, |map| map * end.at);
                ctx.layer_id_at(screen) == Some(layer)
            });
            events.extend(mask_release_event(self.list, released, &std::mem::take(&mut memory.mask_rows)));
        }
        if selection_changed {
            let mut layers: Vec<T::Id> = Vec::new();
            for key in &selection.items {
                if !layers.contains(key.layer()) {
                    layers.push(key.layer().clone());
                }
            }
            memory.anchor = selection.anchor.as_ref().map(|key| LayerRowKey::Layer(key.layer().clone()));
            memory.produced = layers;
        }
        LayerListOutput { events, drop_preview, hovered: memory.hovered.take(), response }
    }
}
