//! `LayersPanel`: the whole panel, its output and events (F11.01).
//!
//! The panel shows the app's [`LayerTree`] and reports what the user did as [`LayersEvent`]s in
//! the order they happened; the app applies them with its own commands and undo (owner
//! question 1). It holds no document and no selection of its own.

mod body;
mod context;
mod drag;
mod events;
mod footer;
mod menu;
mod row;
#[cfg(feature = "suite")]
#[cfg(spike_full)]
pub(crate) mod stories;

pub use drag::{LayersDrag, document_hash};
pub use events::{
    ActivateOn, LayerColumn, LayerDrop, LayerMove, LayerPosition, LayerSelect, LayerToggle, LayersEvent, MaskMove, MenuTarget, RowTransfer,
    SubRowMove,
};
pub use footer::{LayersFooterAction, LayersFooterButton};
pub use menu::{LayersMenuAction, LayersPanelCommands, LayersPanelKeys, panel_rows};
#[cfg(feature = "screen-testing")]
pub(crate) use row::FX_BADGE;

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use craft_ui::contract::{
    Act, Bind, CollectionEvent, CommandSet as _, Commands as _, Entry, Handlers, MemoProps, MemoView, Outbox, ShowContainer as _,
};
use craft_ui::contract::{Reader, Response, Ui};
use craft_ui::layout_components::Stack;
use craft_ui::list::{ListWords, RowEvent};
use craft_ui::menu::MenuRow;
use craft_ui::primitives::textures::{ThumbSource, Thumbnails};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::memory::Remember as _;

use body::{LayersRowInput, LazyRows, MapState, ModelParts, SourceOf, ToggleSweeps, TreeOf, map_events, reveal_plan, show_body, start_rename};
use context::{HostCell, HostDrop, HostDrops, LentTree, PanelContext, TrailingCell, TreeRead};
use footer::{FooterFns, FooterView};
use menu::{CloseMenu, MenuCell};
use menu::{RowMenu, show_row_menus};
use std::marker::PhantomData;

use super::filter::{FilterBy, LayerFilter, LayerFilterBar};
use super::options::LayersSettings;
use super::rows::{BlendRows, LayerPropertyEdit};
use super::thumbs::LayerThumb;
use super::tree::{LayerInfo, LayerProperties, LayerRowKey, LayerTree};

craft_ui::words! {
    /// The words of the Layers panel's rows, footer and menus. Patterns with `{row}`, `{layer}` and
    /// `{mask}` are whole phrases, so a language puts the name where its grammar wants it.
    pub struct LayersPanelWords {
        list: "layersPanel.list" = "Layers";
        visibility: "layersPanel.visibility" = "Visibility {row}";
        lock_cell: "layersPanel.lockCell" = "Lock {row}";
        unlock: "layersPanel.unlock" = "Unlock {row}";
        unlock_layer: "layersPanel.unlockLayer" = "Unlock Layer";
        link_mask: "layersPanel.linkMask" = "Link {mask} of {layer}";
        unlink_mask: "layersPanel.unlinkMask" = "Unlink {mask} of {layer}";
        expand_effects: "layersPanel.expandEffects" = "Expand effects {layer}";
        collapse_effects: "layersPanel.collapseEffects" = "Collapse effects {layer}";
        smart_filters: "layersPanel.smartFilters" = "Smart Filters";
        effect_of: "layersPanel.effectOf" = "effect of {layer}";
        smart_filter_of: "layersPanel.smartFilterOf" = "Smart Filter of {layer}";
        blending_options: "layersPanel.blendingOptions" = "Blending Options ({row})";
        kind_pixel: "layersPanel.kindPixel" = "pixel layer";
        kind_group: "layersPanel.kindGroup" = "group";
        kind_adjustment: "layersPanel.kindAdjustment" = "adjustment layer";
        kind_fill: "layersPanel.kindFill" = "fill layer";
        kind_text: "layersPanel.kindText" = "type layer";
        kind_shape: "layersPanel.kindShape" = "shape layer";
        kind_smart_object: "layersPanel.kindSmartObject" = "smart object";
        kind_artboard: "layersPanel.kindArtboard" = "artboard";
        kind_path: "layersPanel.kindPath" = "path";
        kind_image: "layersPanel.kindImage" = "image";
        kind_object: "layersPanel.kindObject" = "object";
        kind_frame: "layersPanel.kindFrame" = "frame";
        kind_layer: "layersPanel.kindLayer" = "layer";
        kind_guide: "layersPanel.kindGuide" = "guide";
        kind_spine: "layersPanel.kindSpine" = "spine";
        clipped: "layersPanel.clipped" = "clipped";
        locked: "layersPanel.locked" = "locked";
        linked: "layersPanel.linked" = "linked";
        layer_mask: "layersPanel.layerMask" = "layer mask";
        vector_mask: "layersPanel.vectorMask" = "vector mask";
        disabled_mask: "layersPanel.disabledMask" = "disabled mask";
        has_effects: "layersPanel.hasEffects" = "effects";
        has_smart_filters: "layersPanel.hasSmartFilters" = "Smart Filters";
        hidden: "layersPanel.hidden" = "hidden";
        pixels_targeted: "layersPanel.pixelsTargeted" = "pixels targeted";
        layer_mask_targeted: "layersPanel.layerMaskTargeted" = "layer mask targeted";
        vector_mask_targeted: "layersPanel.vectorMaskTargeted" = "vector mask targeted";
        filter_mask_targeted: "layersPanel.filterMaskTargeted" = "filter mask targeted";
        frame_shape_targeted: "layersPanel.frameShapeTargeted" = "frame targeted";
        frame_content_targeted: "layersPanel.frameContentTargeted" = "frame content targeted";
        link_layers: "layersPanel.linkLayers" = "Link layers";
        add_mask: "layersPanel.addMask" = "Add a mask";
        add_style: "layersPanel.addStyle" = "Add a layer style";
        add_adjustment: "layersPanel.addAdjustment" = "Create new fill or adjustment layer";
        new_group: "layersPanel.newGroup" = "Create a new group";
        new_layer: "layersPanel.newLayer" = "Create a new layer";
        filter_options: "layersPanel.filterOptions" = "Filter Options";
        row_menu: "layersPanel.rowMenu" = "Layer";
        label_color_menu: "layersPanel.labelColorMenu" = "Label Color";
    }
}

/// What the panel keeps between passes, in its root slot.
/// Toggle sweeps in progress, shared by the panel's run and its list's `on_event`: a sweep's edits arrive from both.
type SharedSweeps = Arc<Mutex<Option<(LayerRowLook, ToggleSweeps)>>>;

#[derive(Clone)]
pub(super) struct Session<Id> {
    sweeps: SharedSweeps,
    filter: LayerFilter,
    _id: PhantomData<fn() -> Id>,
}

impl<Id> Default for Session<Id> {
    fn default() -> Self {
        Session { sweeps: Arc::default(), filter: LayerFilter::default(), _id: PhantomData }
    }
}

/// The sweeps for `look`, made again when the look changed.
fn sweeps_for(held: &mut Option<(LayerRowLook, ToggleSweeps)>, look: LayerRowLook) -> &mut ToggleSweeps {
    if held.as_ref().is_some_and(|(at, _)| *at != look) {
        *held = None;
    }
    &mut held.get_or_insert_with(|| (look, ToggleSweeps::for_look(look))).1
}

#[cfg(feature = "screen-testing")]
thread_local! {
    static ROW_RUNS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[cfg(feature = "screen-testing")]
fn note_row_run<K: std::hash::Hash>(key: &K) {
    ROW_RUNS.with(|runs| runs.borrow_mut().push(craft_ui_rt::hash_key(key)));
}

#[cfg(feature = "screen-testing")]
thread_local! {
    static FOOTER_RUNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "screen-testing")]
fn note_footer_run() {
    FOOTER_RUNS.with(|runs| runs.set(runs.get() + 1));
}

#[cfg(feature = "screen-testing")]
thread_local! {
    static ROWS_VIEW_RUNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "screen-testing")]
fn note_rows_view_run() {
    ROWS_VIEW_RUNS.with(|runs| runs.set(runs.get() + 1));
}

/// The runs of the body of the view that shows the panel's list since the last call.
#[cfg(feature = "screen-testing")]
pub fn take_rows_view_runs() -> u32 {
    ROWS_VIEW_RUNS.with(|runs| runs.replace(0))
}

#[cfg(feature = "screen-testing")]
thread_local! {
    static WALKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "screen-testing")]
fn note_walk() {
    WALKS.with(|walks| walks.set(walks.get() + 1));
}

/// The walks of the tree that the panel's list order took since the last call.
#[cfg(feature = "screen-testing")]
pub fn take_walks() -> u32 {
    WALKS.with(|walks| walks.replace(0))
}

/// The runs of the panel's footer view since the last call.
#[cfg(feature = "screen-testing")]
pub fn take_footer_runs() -> u32 {
    FOOTER_RUNS.with(|runs| runs.replace(0))
}

/// The rows the panel's list ran since the last call, as `craft_ui_rt::hash_key` of each row's `LayerRowKey`, in order.
#[cfg(feature = "screen-testing")]
pub fn take_row_runs() -> Vec<u64> {
    ROW_RUNS.with(|runs| std::mem::take(&mut *runs.borrow_mut()))
}

type FooterFn<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// The Layers panel over the app's [`LayerTree`].
///
/// ```ignore
/// let tree = DocLayers::new(&doc, &ui_state);
/// let out = LayersPanel::new(&tree)
///     .settings(&prefs.layers)
///     .thumbnails(&app.layer_thumbs, &DocLayerThumbs::new(&doc))
///     .filter(Bind::bound(&mut ui_state.layer_filter))
///     .row_menu(|target| layer_menu_rows(&doc, target))
///     .show(ui);
/// for event in out.events { app.apply(event) }
/// ```
///
/// Top to bottom: the filter bar ([`LayerFilterBar`], while Show Filters is on and
/// [`filter_bar`](Self::filter_bar) is not off), the blend, Opacity, Lock and Fill rows
/// ([`BlendRows`] over `tree.properties()`), the rows (a [`List`](craft_ui::list::List) in tree
/// mode filling the height left), the footer. Row heights and thumbnail sizes come from the control
/// size and the Panel Options' thumbnail size.
///
/// - **Keys**: the rows are one Tab stop (the list's keys: arrows, Home, End and Page with Shift;
///   Cmd/Ctrl moves the lead alone; Left and Right close and open a group, Alt for every group;
///   Cmd/Ctrl+] and [ move the selected layers, Shift to the ends; Enter activates; F2 renames; the app's
///   [`visibility_key`](Self::visibility_key) flips the selected layers' eyes). Shift+Right and Shift+Left open and
///   close the active layer's effects, Alt for every layer ([`LayersPanelKeys`], on the panel's scope, so they work
///   wherever focus is in the panel). The panel-menu rows and the stacking keys outside the rows are the app's
///   commands ([`LayersPanelCommands`]).
/// - **Pointer**: clicks select (Cmd/Ctrl toggles, Shift extends, the empty space clears), the eye
///   and lock columns sweep, Alt-click on an eye shows only that layer, the eye's right-click opens
///   its colour menu, a modified thumbnail click is a [`LayersEvent::ThumbClick`], double clicks
///   rename or activate, rows drag to reorder (Alt copies) and onto the footer, a mask thumbnail drags onto
///   another layer's row to move the mask there and the `fx` badge to move every effect (Alt copies). The empty space's
///   right-click opens the host's menu for no row ([`MenuTarget::row`] `None`). With Cmd/Ctrl held over a thumbnail
///   that loads a selection, the cursor is the pointing hand with the operation's mark.
/// - **Right to left**: the list and the footer mirror.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(LayersPanel<'static, (), crate::ui::mock::FakeLayers>))]
pub struct LayersPanel<'a, A, T: LayerTree> {
    tree: TreeOf<A, T>,
    settings: Option<Rc<dyn Fn(&A) -> &LayersSettings>>,
    thumbnails: Option<(Thumbnails<LayerThumb<T::Id>>, SourceOf<A, T::Id>)>,
    handlers: Handlers,
    filter: Option<Bind<'a, LayerFilter>>,
    lock_column: bool,
    visibility_key: Option<craft_keymap::Chord>,
    blend_rows: bool,
    filter_bar: bool,
    filter_types: Vec<FilterBy>,
    find_name: bool,
    row_menu: Option<Box<RowMenu<'a, T::Id>>>,
    trailing: Option<Rc<dyn TrailingCell<T::Id>>>,
    reveal: Option<(T::Id, Groups)>,
    rename: Option<T::Id>,
    document: Option<u64>,
    look: LayerRowLook,
    drops: Option<Rc<dyn HostDrops<A, T>>>,
    footer: Option<FooterFn<'a>>,
    deletable: bool,
}

/// How a layer row is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LayerRowLook {
    /// The row look of the base: an eye and a label.
    #[default]
    EyeLabel,
    /// VectorCraft: each row shows `LayerInfo::color` as a stripe, `Heavy` on `LayerKind::Layer` rows and `Thick` on
    /// the others; the active layer's row gets a corner mark and no target brackets, and the eye cell no label fill.
    ColorBar,
}

/// What a reveal ([`LayersPanel::reveal`]) does with the closed groups that hold the layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Groups {
    /// They open ([`LayersEvent::Open`]) and the layer's own row scrolls into view.
    Open,
    /// They stay closed and the row of the outermost one scrolls into view: the row that stands for the layer.
    Keep,
}

impl<'a, A: 'static, T: LayerTree + 'static> LayersPanel<'a, A, T> {
    /// The panel showing the app's tree, read through `tree` from the app the host lends (`|app| &app.layers`, a
    /// `Tracked` deref): the display order and each row read it through memos, so an edit reruns only the rows whose
    /// facts moved.
    pub fn new(tree: impl Fn(&A) -> &T + 'static) -> Self {
        Self {
            tree: Rc::new(tree),
            settings: None,
            thumbnails: None,
            handlers: Handlers::default(),
            filter: None,
            lock_column: false,
            visibility_key: None,
            blend_rows: true,
            filter_bar: true,
            filter_types: FilterBy::ALL.to_vec(),
            find_name: false,
            row_menu: None,
            trailing: None,
            reveal: None,
            rename: None,
            document: None,
            look: LayerRowLook::default(),
            drops: None,
            footer: None,
            deletable: false,
        }
    }

    /// The panel's persisted section: the Panel Options and Show Filters. Without it the panel uses
    /// [`LayersSettings::default`].
    pub fn settings(mut self, settings: impl Fn(&A) -> &LayersSettings + 'static) -> Self {
        self.settings = Some(Rc::new(settings));
        self
    }

    /// The thumbnail cache and the app's source of the rows' pictures (one [`LayerThumb`] key per
    /// thumbnail). Without it the rows draw no pictures.
    pub fn thumbnails(
        mut self,
        thumbnails: Thumbnails<LayerThumb<T::Id>>,
        source: impl (Fn(&A) -> &dyn ThumbSource<LayerThumb<T::Id>>) + 'static,
    ) -> Self {
        self.thumbnails = Some((thumbnails, Rc::new(source)));
        self
    }

    /// The filter bar's criteria, which the app stores; the bar edits them. Without it the panel
    /// keeps its own.
    pub fn filter(mut self, filter: Bind<'a, LayerFilter>) -> Self {
        self.filter = Some(filter);
        self
    }

    /// A lock toggle column after the eye (default off): its edits are [`LayersEvent::Toggle`] with
    /// [`LayerColumn::Lock`].
    pub fn lock_column(mut self, lock_column: bool) -> Self {
        self.lock_column = lock_column;
        self
    }

    /// The app's key that flips the eyes of the selected layers as one gesture while the rows have focus (PhotoCraft's
    /// Cmd+, for Hide Layers), shown in the eye's tooltip.
    pub fn visibility_key(mut self, key: craft_keymap::Chord) -> Self {
        self.visibility_key = Some(key);
        self
    }

    /// Shows the blend, Opacity, Lock and Fill rows (default on).
    pub fn blend_rows(mut self, blend_rows: bool) -> Self {
        self.blend_rows = blend_rows;
        self
    }

    /// Allows the filter bar (default on; it shows while Show Filters is on). An app that filters
    /// `children()` itself turns it off.
    pub fn filter_bar(mut self, filter_bar: bool) -> Self {
        self.filter_bar = filter_bar;
        self
    }

    /// The filter types the filter bar offers (default: all of [`FilterBy::ALL`]), listed in the order `FilterBy` declares
    /// them. A filter whose type is not offered falls back to the first offered type: the bar shows it, the rows are
    /// listed as if it were chosen, and the correction is a [`LayersEvent::Filter`]. An empty list draws no bar.
    pub fn filter_types(mut self, types: impl Into<Vec<FilterBy>>) -> Self {
        self.filter_types = types.into();
        self
    }

    /// Find Layers (PhotoCraft's Select › Find Layers): this pass the filter bar switches to Name and its field takes
    /// the focus with its text selected, so typing replaces it. A hidden filter bar stays hidden and takes no focus.
    pub fn focus_filter_name(mut self) -> Self {
        self.find_name = true;
        self
    }

    /// How the rows are drawn; the base's eye and label by default.
    pub fn row_look(mut self, look: LayerRowLook) -> Self {
        self.look = look;
        self
    }

    /// The rows take a `P` dragged from outside the list, before, after or into a layer, wherever `accepts` passes.
    pub fn takes_drop<P: Send + Sync + 'static>(mut self, accepts: impl Fn(&P, &T::Id, LayerPosition) -> bool + 'static) -> Self
    where
        A: 'static,
        T: 'static,
    {
        self.drops = Some(Rc::new(HostDrop { accepts, payload: PhantomData::<fn() -> P> }));
        self
    }

    /// The host's footer, in the panel's footer slot in place of the panel's own buttons: the panel then reports no
    /// `Footer` or `FooterDrop` and never calls `LayerTree::footer`. Its buttons take their clicks through
    /// [`FooterBar::on_pick`](craft_ui::sections::FooterBar::on_pick), which runs the host's handler with the app at the
    /// click, as the panel's own buttons do, so a pick's edit builds in the frame's one round.
    pub fn footer(mut self, footer: impl FnMut(&mut Ui) + 'a) -> Self {
        self.footer = Some(Box::new(footer));
        self
    }

    /// Delete or Backspace in the rows reports [`LayersEvent::Delete`]; off by default.
    pub fn deletable(mut self, on: bool) -> Self {
        self.deletable = on;
        self
    }

    /// The host's row menu: called with where it was opened (a layer row, an effects row) each pass
    /// while a row menu is chosen; a pick is [`LayersEvent::Menu`]. A right-click outside the
    /// selection selects the row first.
    pub fn row_menu(mut self, menu: impl Fn(&MenuTarget<T::Id>) -> Vec<MenuRow<String>> + 'a) -> Self {
        self.row_menu = Some(Box::new(menu));
        self
    }

    /// The host's component at each layer row's trailing end, after the indicators and never dropped for the name
    /// (Illustrator's target circle, a selection square): `build` makes the layer's component from the app the host
    /// lends, and the component reports through its own handlers.
    pub fn trailing<C: craft_ui::contract::Show + 'static>(mut self, build: impl Fn(&A, &T::Id, &LayerInfo) -> C + 'static) -> Self {
        self.trailing = Some(Rc::new(HostCell { build, component: PhantomData }));
        self
    }

    /// Handles what the panel reports (`LayersEvent`) with the app the host lends: a pick at the press, every other
    /// event after the build pass that made it.
    pub fn on_event(mut self, handler: impl FnMut(&mut Act<'_, A>, LayersEvent<T::Id>) + 'static) -> Self {
        self.handlers.set(handler);
        self
    }

    /// Reveals `layer` this pass: its row, or with [`Groups::Keep`] the row of its outermost closed group, scrolls
    /// into view when it is not wholly in view; with [`Groups::Open`] its closed groups open ([`LayersEvent::Open`]).
    /// The app calls it in the pass its active layer changes, with the layer and its own rule for the groups.
    pub fn reveal(mut self, layer: T::Id, groups: Groups) -> Self {
        self.reveal = Some((layer, groups));
        self
    }

    /// The document the panel shows: the rows keep their scroll position and lead per document, so each document
    /// shows again where it was left. Without it every document shares one.
    pub fn document(mut self, key: impl std::hash::Hash) -> Self {
        self.document = Some(drag::document_hash(key));
        self
    }

    /// Opens the rename field of `layer`'s row this pass, where the layer is renamable: the app calls
    /// it in the pass it handles its Rename Layer command from the row menu.
    pub fn start_rename(mut self, layer: T::Id) -> Self {
        self.rename = Some(layer);
        self
    }

    /// Draws the panel over the available rect with the app the host lends: the filter bar and [`BlendRows`] in the
    /// header, the rows, the footer. Its events go to [`on_event`](Self::on_event), in that order.
    pub fn show(self, app: &A, ui: &mut Ui) -> Response {
        let LayersPanel {
            tree: tree_of,
            settings,
            thumbnails,
            handlers,
            mut filter,
            lock_column,
            visibility_key,
            blend_rows,
            filter_bar,
            filter_types,
            find_name,
            row_menu,
            trailing,
            reveal,
            rename,
            document,
            look,
            drops,
            footer: mut host_footer,
            deletable,
        } = self;
        // Read only where a part needs it: each read makes the running node a reader of the app's tree.
        let lent = LentTree { app, tree: &*tree_of };
        let tree: &dyn TreeRead<T> = &lent;
        let env = Env::of(ui);
        let words = env.words::<LayersPanelWords>();
        let list_words = env.words::<ListWords>();
        let fallback = LayersSettings::default();
        let settings = settings.as_ref().map_or(&fallback, |settings| settings(app));
        let list = match document {
            Some(document) => ui.scope_id().with(("layers-rows", document)),
            None => ui.scope_id().with("layers-rows"),
        };
        let cx = PanelContext {
            list,
            document,
            tree,
            options: &settings.options,
            words: &words,
            list_words: &list_words,
            lock_column,
            visibility_key,
            look,
            deletable,
        };
        // The selection the app builds over its tree, once per write that changes what it reads: each band row's
        // selection and facts memos, the list's lead and its event-time picks read this memo, never the tree's selection.
        let selection = ui.memo_cell(app, (), {
            let tree_of = tree_of.clone();
            move |app: &A, _: &(), _: &mut Reader<'_>| tree_of(app).selection()
        });
        // The footer's view reads the accessor and handlers of the panel's latest run from one cell of the panel's node.
        let footer_fns = host_footer.is_none().then(|| {
            let fresh = || FooterFns { tree_of: tree_of.clone(), handlers: handlers.clone() };
            let cell = ui.state(|| Rc::new(RefCell::new(fresh())));
            let fns = ui.get(cell);
            *fns.borrow_mut() = fresh();
            fns
        });
        let current = RefCell::new(LayerFilter::default());
        let unlock_label = words.unlock_layer.clone();
        // The open menu: the list's handler opens it, the run shows it, and the run's own call closes it.
        let menu_cell: MenuCell<T::Id> = ui.state(|| None);
        let mut closer = Handlers::default();
        closer.set(move |act: &mut Act<'_, A>, _: CloseMenu| menu_cell.set(act, None));

        let shown = Stack::new()
            .fill()
            .command_scope(LayersPanelKeys::SCOPE)
            .header(|ui, stack| {
                let held = |filter: &mut Option<Bind<'_, LayerFilter>>, stack: &mut craft_ui::contract::BodyCx<'_>| -> LayerFilter {
                    match filter.as_mut() {
                        Some(bind) => bind.reborrow().read(stack).and_then(|value| value.same().cloned()).unwrap_or_default(),
                        None => stack.memory::<Session<T::Id>>().filter.clone(),
                    }
                };
                let before = held(&mut filter, stack);
                let mut edited = false;
                if filter_bar && settings.show_filters && !filter_types.is_empty() {
                    let modes = cx.tree().blend_modes(false, &before.mode);
                    match filter.as_mut() {
                        Some(bind) => {
                            let out = LayerFilterBar::new(bind.reborrowed())
                                .filter_types(filter_types.as_slice())
                                .blend_modes(&modes)
                                .focus_name(find_name)
                                .show(ui);
                            edited = out.edit.is_some();
                            if let Some(edit) = out.edit {
                                ui.call(&handlers, LayersEvent::<T::Id>::Filter(Box::new(edit)));
                            }
                        }
                        None => {
                            let own = &mut stack.memory::<Session<T::Id>>().filter;
                            edited = LayerFilterBar::new(Bind::bound(own))
                                .filter_types(filter_types.as_slice())
                                .blend_modes(&modes)
                                .focus_name(find_name)
                                .show(ui)
                                .changed;
                        }
                    }
                }
                let mut listed = held(&mut filter, stack);
                if !filter_types.is_empty() {
                    listed.by = listed.by.among(&filter_types);
                }
                // A filter the bar just applied deselects the layers it hides; the list picks no row in their place.
                if edited && let Some(select) = listed.deselect_hidden(cx.tree()) {
                    ui.call(&handlers, LayersEvent::Select(select));
                }
                *current.borrow_mut() = listed;
                if blend_rows {
                    let tree = cx.tree();
                    let properties = tree.properties();
                    let modes =
                        tree.blend_modes(properties.as_ref().is_some_and(|p| p.group), properties.as_ref().map_or("normal", |p| &p.blend_key));
                    let mut edits = Vec::new();
                    let props = BlendProps { properties: properties.as_ref(), modes: &modes, edits: Outbox::new(&mut edits) };
                    let _ = MemoView::new("layers-blend-rows", props, show_blend_rows).show(ui);
                    for edit in edits {
                        ui.call(&handlers, LayersEvent::<T::Id>::Properties(edit));
                    }
                }
            })
            .footer(|ui, _| match (host_footer.as_mut(), &footer_fns) {
                (Some(footer), _) => footer(ui),
                (None, Some(fns)) => ui.view(app, FooterView { list, fns: Rc::clone(fns) }),
                (None, None) => {}
            })
            .show(ui, |ui, stack| {
                let filter = current.borrow().clone();
                let plan = match reveal.clone() {
                    Some(reveal) => reveal_plan(cx.tree(), Some(reveal)),
                    None => body::RevealPlan { target: None, opens: Vec::new() },
                };
                let opened = plan.opened();
                let thumbs = cx.options.thumbnail_size;
                let mut commands = Vec::new();
                while let Some((key, _)) = stack.take_command::<LayersPanelKeys>() {
                    commands.extend(key.event(cx.tree()));
                }
                let session = stack.memory::<Session<T::Id>>();
                if let Some(layer) = rename.clone() {
                    start_rename(ui, list, layer);
                }
                let row_input = LayersRowInput {
                    list,
                    document,
                    options: settings.options.clone(),
                    words: Arc::clone(&words),
                    lock_column,
                    look,
                    thumbs: thumbnails.as_ref().map(|(cache, _)| cache.clone()),
                };
                let reveal = plan.target.is_some().then(|| {
                    let rows = LazyRows { tree, filter: &filter, opened: &opened, thumbs, model: OnceCell::new() };
                    body::reveal_key(&cx, &rows, &plan)
                });
                let fresh = RowsFns {
                    tree: tree_of.clone(),
                    selection,
                    source: thumbnails.as_ref().map(|(_, source)| source.clone()),
                    trailing: trailing.clone(),
                    handlers: handlers.clone(),
                    sweeps: session.sweeps.clone(),
                    menu: menu_cell,
                    drops: drops.clone(),
                };
                let cell = ui.state(|| Rc::new(RefCell::new(RowsCell { fns: None, response: None, preview: None })));
                let rows_cell = ui.get(cell);
                rows_cell.borrow_mut().fns = Some(fresh);
                let data = RowsData {
                    visibility_key,
                    deletable,
                    filter: filter.clone(),
                    opened: opened.clone(),
                    row_input,
                    reveal: reveal.flatten(),
                    unlock_label: unlock_label.clone(),
                };
                ui.view(app, RowsView { data, cell: Rc::clone(&rows_cell) });
                let response = rows_cell.borrow().response.clone().expect("the rows' view has run once");
                let mut reported: Vec<LayersEvent<T::Id>> = plan.opens.iter().cloned().map(LayersEvent::Open).collect();
                let open = ui.get(menu_cell);
                let (picked, closed) = show_row_menus(ui, &cx, &response, row_menu.as_deref(), open);
                if closed {
                    ui.call(&closer, CloseMenu);
                }
                reported.extend(picked);
                reported.extend(commands);
                for event in reported {
                    ui.call(&handlers, event);
                }
            });
        shown.output
    }
}

/// The view that shows the rows' list and turns its pending drop into the panel's drop preview. The list on the model
/// restarts alone (a new order, a reveal, a rename asked for); this view runs when its data change or when the list's
/// output does (a new drop result), not for the panel's runs. Its data are compared; its accessors and handlers are the
/// panel's latest run's, in one cell of the panel's node, as the footer view takes them.
struct RowsView<A, T: LayerTree> {
    data: RowsData<T::Id>,
    cell: Rc<RefCell<RowsCell<A, T>>>,
}

impl<A, T: LayerTree> PartialEq for RowsView<A, T> {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data && Rc::ptr_eq(&self.cell, &other.cell)
    }
}

/// What the rows' view shows besides the app, compared at each panel run: a change runs the view.
#[derive(Clone, PartialEq)]
struct RowsData<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    visibility_key: Option<craft_keymap::Chord>,
    deletable: bool,
    filter: LayerFilter,
    opened: Vec<Id>,
    row_input: LayersRowInput<Id>,
    /// The row a reveal scrolls to this pass.
    reveal: Option<LayerRowKey<Id>>,
    unlock_label: craft_ui::runtime::env::Label,
}

/// The rows' view's cell on the panel's node: the accessors and handlers of the panel's latest run, and what the view's
/// last run gives back (the list's response, which the row menus open from, and the drop preview it last reported).
struct RowsCell<A, T: LayerTree> {
    fns: Option<RowsFns<A, T>>,
    response: Option<Response>,
    preview: Option<LayerMove<T::Id>>,
}

struct RowsFns<A, T: LayerTree> {
    tree: TreeOf<A, T>,
    selection: craft_ui::contract::Memo<super::tree::LayerSelection<T::Id>>,
    source: Option<SourceOf<A, T::Id>>,
    trailing: Option<Rc<dyn TrailingCell<T::Id>>>,
    handlers: Handlers,
    sweeps: SharedSweeps,
    menu: MenuCell<T::Id>,
    drops: Option<Rc<dyn HostDrops<A, T>>>,
}

impl<A: 'static, T: LayerTree + 'static> craft_ui::contract::View<A> for RowsView<A, T> {
    fn body(&self, app: &A, ui: &mut Ui<'_, '_>) {
        #[cfg(feature = "screen-testing")]
        note_rows_view_run();
        let RowsData { visibility_key, deletable, filter, opened, row_input, reveal, unlock_label } = &self.data;
        let RowsFns { tree: tree_of, selection, source, trailing, handlers, sweeps, menu, drops } =
            self.cell.borrow().fns.as_ref().map(RowsFns::clone).expect("the panel's run gives the rows' view its accessors");
        let env = Env::of(ui);
        let words = env.words::<LayersPanelWords>();
        let list_words = env.words::<ListWords>();
        let lent = LentTree { app, tree: &*tree_of };
        let tree: &dyn TreeRead<T> = &lent;
        let cx = PanelContext {
            list: row_input.list,
            document: row_input.document,
            tree,
            options: &row_input.options,
            words: &words,
            list_words: &list_words,
            lock_column: row_input.lock_column,
            visibility_key: *visibility_key,
            look: row_input.look,
            deletable: *deletable,
        };
        let thumbs = row_input.options.thumbnail_size;
        let rows = LazyRows { tree, filter, opened, thumbs, model: OnceCell::new() };
        let on_event =
            list_handler(&cx, tree_of.clone(), handlers.clone(), sweeps, (filter.clone(), opened.clone(), thumbs), unlock_label.clone(), menu);
        let parts = ModelParts {
            tree: tree_of.clone(),
            selection,
            source,
            trailing,
            filter: filter.clone(),
            opened: opened.clone(),
            row_input: row_input.clone(),
            drops,
            on_event,
        };
        let body = show_body(ui, app, &cx, parts, &rows, reveal.clone());
        let preview = {
            let mut cell = self.cell.borrow_mut();
            cell.response = Some(body.response);
            (body.drop_preview != cell.preview).then(|| {
                cell.preview = body.drop_preview.clone();
                body.drop_preview
            })
        };
        if let Some(preview) = preview {
            ui.call(&handlers, LayersEvent::DropPreview(preview));
        }
    }
}

impl<A, T: LayerTree> Clone for RowsFns<A, T> {
    fn clone(&self) -> Self {
        RowsFns {
            tree: Rc::clone(&self.tree),
            selection: self.selection,
            source: self.source.clone(),
            trailing: self.trailing.clone(),
            handlers: self.handlers.clone(),
            sweeps: Arc::clone(&self.sweeps),
            menu: self.menu,
            drops: self.drops.clone(),
        }
    }
}

/// The list's `on_event`: maps a `CollectionEvent` to the panel's events at event time, reading the tree from the
/// app the handler gets, and runs the panel's handler with them.
fn list_handler<A: 'static, T: LayerTree + 'static>(
    cx: &PanelContext<'_, T>,
    tree_of: TreeOf<A, T>,
    handlers: Handlers,
    sweeps: SharedSweeps,
    (filter, opened, thumbs): (LayerFilter, Vec<T::Id>, craft_ui::list::ThumbSize),
    lock_label: craft_ui::runtime::env::Label,
    menu_cell: MenuCell<T::Id>,
) -> Box<dyn FnMut(&mut Act<'_, A>, CollectionEvent<LayerRowKey<T::Id>, RowEvent>)> {
    let (list, document, options, words, list_words) = (cx.list, cx.document, cx.options.clone(), cx.words.clone(), cx.list_words.clone());
    let (lock_column, visibility_key, look, deletable) = (cx.lock_column, cx.visibility_key, cx.look, cx.deletable);
    Box::new(move |act: &mut Act<'_, A>, event| {
        let mut events = Vec::new();
        let mut menu = None;
        {
            let app: &A = &*act.app;
            let lent = LentTree { app, tree: &*tree_of };
            let tree: &dyn TreeRead<T> = &lent;
            let cx = PanelContext {
                list,
                document,
                tree,
                options: &options,
                words: &words,
                list_words: &list_words,
                lock_column,
                visibility_key,
                look,
                deletable,
            };
            let rows = LazyRows { tree, filter: &filter, opened: &opened, thumbs, model: OnceCell::new() };
            let mut held = sweeps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let state = MapState { menu: &mut menu, sweeps: sweeps_for(&mut held, look) };
            map_events(&cx, &rows, &lock_label, state, vec![event], &mut events);
        }
        // A context request opens its menu, and a right-click on an unselected row selects it, in the same call.
        if let Some(open) = menu {
            menu_cell.set(&mut *act, Some(open));
        }
        for event in events {
            handlers.run(act, event);
        }
    })
}

#[derive(MemoProps)]
struct BlendProps<'a> {
    properties: Option<&'a LayerProperties>,
    modes: &'a [Entry<String>],
    edits: Outbox<'a, LayerPropertyEdit>,
}

fn show_blend_rows(props: &mut BlendProps<'_>, ui: &mut Ui) {
    for edit in BlendRows::new(props.properties, props.modes).show(ui).events {
        props.edits.send(edit);
    }
}
