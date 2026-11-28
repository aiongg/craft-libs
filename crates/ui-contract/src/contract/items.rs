//! The item step (17.3): the collection's side of steps 4 to 17 and its content sub-steps I1 to I5.

pub(super) mod rows;

use super::collection::{CollectionEvent, ColumnLayout, LeadSource, ShownRow};
use super::{Collection, ItemFn};
use crate::contract::Ui;
use craft_behavior::{Axis, GestureId, ItemSource, ScrollPos, TypeAhead};
use craft_ui_rt::Pos2;
use craft_ui_rt::Rect;
use craft_ui_rt::Vec2;
use std::ops::Range;
use std::sync::Arc;

/// Runs `body` with the item facts of the item at `at` of a set installed and the id that position gives the item, so
/// measuring and showing an item see one id and one environment.
fn with_item_facts<R>(ui: &mut Ui, at: crate::runtime::access::SetPosition, body: impl FnOnce(&mut Ui, crate::primitives::Id) -> R) -> R {
    use crate::runtime::env::{Env, ItemFacts};
    // The id comes from the position so two items of one set never share one, and an item keeps its id while its
    // position holds.
    let id = ui.scope_id().with(("shown item", at.index));
    let facts = ItemFacts {
        item: id,
        flags: crate::style::Flags::empty(),
        columns: Vec::new(),
        toggles: Vec::new(),
        toggle_keys: Vec::new(),
        closed_toggles: Vec::new(),
        aligns: Vec::new(),
        menu_open: false,
        toggle_nodes: Vec::new(),
        paint_flags: Vec::new(),
        edge: None,
    };
    let env = Env::of(ui).derive_local(|scoped| scoped.item_facts = Some(Arc::new(facts)));
    Env::run_in(ui, env, |ui| body(ui, id))
}

/// Gives the item `id` its place `at` in the set before it is shown, as a collection gives its rows theirs; a measuring
/// flow shows no node.
fn place(ui: &mut Ui, id: crate::primitives::Id, at: crate::runtime::access::SetPosition) {
    if !ui.is_measuring() {
        crate::contract::rt::ids::set_place(ui.build_cx(), id, at);
    }
}

/// Measures `item` as the item at `at` of a set, under the id and the item facts [`show_item`] shows it with.
pub fn measure_item<C>(ui: &mut Ui, item: &mut C, at: crate::runtime::access::SetPosition, proposal: craft_behavior::Proposal) -> Vec2
where
    C: super::Component + super::Props + super::Show,
{
    with_item_facts(ui, at, |ui, id| super::run::measure_under(item, ui, Some(id), proposal, None))
}

/// Shows `item` in `rect` as the item at `at` of a set, with the item facts a collection installs.
pub fn show_item<C>(ui: &mut Ui, rect: Rect, item: C, at: crate::runtime::access::SetPosition) -> C::Output
where
    C: super::Component + super::Props + super::Show,
{
    with_item_facts(ui, at, |ui, id| {
        place(ui, id, at);
        super::Props::id(item, id).show_at(ui, rect)
    })
}

/// Shows `item` in the flow of `ui` as the item at `at` of a set, taking the room the flow gives it.
pub fn show_item_in_flow<C>(ui: &mut Ui, item: C, at: crate::runtime::access::SetPosition) -> C::Output
where
    C: super::Component + super::Props + super::Show,
{
    with_item_facts(ui, at, |ui, id| {
        place(ui, id, at);
        super::Props::id(item, id).show(ui)
    })
}

mod drag;
mod edge;
pub use edge::{EDGE_BAND, EdgeBand};
pub(super) mod empty_text;
pub(crate) mod header;
mod marquee;
mod request;

pub use drag::{SweepApply, SweepStep};
pub use header::ColumnCommands;
pub(crate) use header::HeaderFacts;
#[doc(hidden)]
pub use press::item_part_open;
#[doc(hidden)]
pub use request::lead_position;
pub use request::request_rename;

use drag::Drags;
use header::Header;

mod access;
mod geometry;
mod hooks;
mod keys;
mod lead;
mod measure;
#[cfg(feature = "testing")]
pub(crate) use measure::counts;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use measure::counts::{
    take_collection_measures, take_edge_cursors, take_layout_builds, take_place_patches, take_row_builds, take_row_items, take_row_measures,
    take_row_selections, take_rows_named, take_widest_runs,
};
pub(crate) use measure::report_cell_width;
mod members;
pub use members::item_node;
mod model;
mod model_input;
pub(crate) use model::NoRows;
pub use model::{ListModel, RowOrder, RowUi};
mod output;
mod pick;
mod press;
pub(crate) mod rename;
mod reveal;
pub(crate) mod toggle_press;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use toggle_press::take_toggle_rows_built;

/// The rows the item step builds in a pass and where it puts them: what `PartsCx::rect_of`, `offset` and `rows_view`
/// read.
pub(super) struct Rows<K> {
    pub(super) rects: Vec<(K, Rect)>,
    pub(super) offset: ScrollPos,
    /// The rows' rect less the scroll bar's track while the bar shows.
    pub(super) view: Rect,
}

const SECTION: craft_behavior::PartKey = craft_behavior::PartKey::new("section");
/// The sub-node of a toggle cell of an item row; the index is the hash of the row's key and the column.
const TOGGLE_CELL: craft_behavior::PartKey = craft_behavior::PartKey::new("toggle_cell");
/// The hover-only part over an item row's rect; the index is the hash of the row's key. The parts under the pointer
/// (`pointer::parts_under`) name the row it is over, under the row's own shapes, so a memoized view around the
/// collection replays while the pointer moves within one row.
const ROW: craft_behavior::PartKey = craft_behavior::PartKey::new("items_row");
/// The part an item row's own access node stands for in the collection: AccessKit requests on the row's node reach
/// the collection under this part, the index being the hash of the row's key.
const ITEM_NODE: craft_behavior::PartKey = craft_behavior::PartKey::new("item_node");

/// The part of a collection that stands for the section row `key` (`ItemSource::section_stop`): the item step builds
/// no row for it, so the access node that AccessKit focus goes to while the section holds the lead, and the pointer
/// part over it, are this part of the collection. A component that senses and reports its own section headers
/// declares them as this part, so the lead, the pointer and the access tree treat them as the collection's section
/// rows. One that only paints them paints each as the face of a sense-less part of its own over `PartsCx::rect_of`,
/// and the collection keeps their press, keys and node.
pub fn section_part<K: std::hash::Hash>(key: &K) -> craft_behavior::PartRef {
    SECTION.at(key_hash(key))
}

#[derive(Clone)]
struct Lead<K> {
    key: Option<K>,
    at: usize,
    /// A sheet's lead cell column.
    column: usize,
    /// The `CollectionProps.rows_stamp` of the pass that last set the lead.
    stamp: Option<u64>,
    /// The lead `CollectionEvent::Rested` was reported for: one report per lead change.
    rested: Option<K>,
}

impl<K> Default for Lead<K> {
    fn default() -> Self {
        Lead { key: None, at: 0, column: 0, stamp: None, rested: None }
    }
}

#[derive(Clone)]
struct Renaming<K> {
    key: Option<K>,
    draft: String,
    gesture: GestureId,
    focused: bool,
    /// The field has held the focus: losing it afterwards ends the rename.
    held: bool,
    /// The field opened with a draft the collection proposed that differs from the row's text.
    proposed: bool,
}

impl<K> Default for Renaming<K> {
    fn default() -> Self {
        Renaming { key: None, draft: String::new(), gesture: GestureId::default(), focused: false, held: false, proposed: false }
    }
}

#[derive(Clone, Default)]
struct Typing(TypeAhead);

/// The item layout of the last pass and what it was built from, kept per collection in session memory.
#[derive(Clone)]
struct LastLayout<L>(Option<(Arc<L>, Option<LayoutStamp>)>);

impl<L> Default for LastLayout<L> {
    fn default() -> Self {
        LastLayout(None)
    }
}

/// What a collection's item layout is built from besides the component's own settings: the source's revision and
/// rows stamp, the item count, the width, the largest item's measure, the row height in the env and where the row
/// heights come from (`RowExtent`). While it holds, the layout of the last pass serves as it is (with the row sizes it
/// took), and nothing walks every row; a source without a revision builds the layout every pass.
#[derive(Clone, PartialEq)]
struct LayoutStamp {
    revision: u64,
    rows: Option<u64>,
    count: usize,
    width: f32,
    item: Option<Vec2>,
    row: f32,
    extent: super::RowExtent,
    env: crate::style::EnvKey,
}

/// The first row in view at the collection's last placement and its top in the layout, kept per collection in
/// session memory.
#[derive(Clone)]
struct Anchor<K>(Option<(K, f32)>);

impl<K> Default for Anchor<K> {
    fn default() -> Self {
        Anchor(None)
    }
}

#[derive(Clone)]
struct Held<S>(S);

impl<S: Default> Default for Held<S> {
    fn default() -> Self {
        Held(S::default())
    }
}

/// The rows the item step walks in a pass: the source the caller gave, or the view `Collection::filtered` made of it,
/// which the hooks own for the pass.
enum Source<'s, K> {
    Given(&'s dyn ItemSource<K>),
    Filtered(Box<dyn ItemSource<K> + 's>),
    /// The order of a collection on the model, as its order memo holds it, with its toggle state from the model.
    Model(model::ModelSource<'s, K>),
}

impl<'s, K> std::ops::Deref for Source<'s, K> {
    type Target = dyn ItemSource<K> + 's;

    fn deref(&self) -> &(dyn ItemSource<K> + 's) {
        match self {
            Source::Given(given) => *given,
            Source::Filtered(view) => &**view,
            Source::Model(order) => order,
        }
    }
}

pub(super) struct ItemsHooks<'s, 'r, C: Collection> {
    /// The rows of the pass: the read step applies the collection's filter once (`Collection::filtered`).
    source: Source<'s, C::Key>,
    item: &'s mut ItemFn<'r, C>,
    layout: Option<Arc<C::ItemLayout>>,
    /// The layout's column count this pass, which a row pick's whole-row cells span.
    columns: u32,
    /// The layout of the last pass, which serves while its stamp holds (`LayoutStamp`), else `Collection::item_layout_from`
    /// may reuse it.
    previous: Option<Arc<C::ItemLayout>>,
    /// What the layout of this pass (or, before step 5, of the last pass) was built from; `None` without a revision.
    layout_stamp: Option<LayoutStamp>,
    content: Vec2,
    /// What step 5 asked of the room along the axes the collection takes from its content (`ShapeHooks::asked`).
    asked: std::cell::Cell<Option<Vec2>>,
    /// The height step 5's rows ask for before the room caps it (`ItemsHooks::items_extent`).
    rows_asked: f32,
    room: Vec2,
    /// One step of a tree's indent: the icon side at the collection's size, as its rows indent.
    indent_step: f32,
    /// The axes (x, y) the collection takes from its content under a body sized from its content: the height in every
    /// run, the width in every run except the real run of a collection held in a content-sized column, which shows
    /// across the width the column settles on.
    from_content: (bool, bool),
    scrolls: bool,
    /// The collection senses the wheel itself (a tab strip stepping its tabs): the wheel is its own, not the rows'
    /// scroll.
    own_wheel: bool,
    /// The collection shows at most `max_rows` rows: its height is bounded by its rows, whatever its sizing.
    capped: bool,
    /// The distance one wheel notch scrolls the rows, from `CollectionProps::notch`.
    notch: craft_behavior::WheelNotch,
    /// The axis the rows overflow along.
    overflow: Axis,
    selection: C::Selection,
    selection_at_read: C::Selection,
    events: Vec<CollectionEvent<C::Key, C::ItemEvent>>,
    /// The click count of the press behind this pass's pointer activation, 0 when no pointer activated.
    activation_clicks: u8,
    /// The row the activation key activated this pass, which reads it as `RowState::activated_by_key`.
    keyed_activation: Option<C::Key>,
    visible: Range<usize>,
    /// The rows built this pass with their rects, for `collection_response`.
    shown: Vec<ShownRow<C::Key>>,
    offset: f64,
    offset_at_read: f64,
    offset_x: f64,
    offset_x_at_read: f64,
    /// The app holds the offset (`Component::scroll`); otherwise the rows view does (`rt/items.rs`).
    scroll_bound: bool,
    /// The first row in view and its top in the layout: the last placement's from the read step, this placement's
    /// once the content step placed the rows. Rows that come or go before it move the offset with it before any row
    /// is placed (`items_extent`), so the rows that stay keep their rects and run nothing.
    anchor: Option<(C::Key, f32)>,
    /// How far `items_extent` moved the offset to keep the anchor in place, which the rows view takes.
    keep_place: f32,
    /// The bound column layout as the read step found it; `None` while the header keeps its own memory.
    column_layout_at_read: Option<ColumnLayout>,
    lead: Lead<C::Key>,
    /// The lead row and the renaming row as step 4 read them: a row's measure at step 5 reads them
    /// (`known_row`).
    lead_at_read: Option<C::Key>,
    renaming_at_read: Option<C::Key>,
    renaming: Renaming<C::Key>,
    ended_rename: bool,
    /// What this pass reported, for a later kept visit whose content holds (`ShapeHooks::take_kept`).
    reported: Option<hooks::Reported<C::Key, C::Selection>>,
    /// The editor of the rename that ended still held focus, so focus goes back to the collection.
    refocus: bool,
    /// What the collection measured of its rows, read from its node's memory at step 4 and kept at step 15.
    sizes: measure::RowSizes,
    header: Header,
    drags: Drags<C::Key>,
    /// The row a key move brought to the lead in a collection without its own scroll: the page's scroll owner shows it.
    page_reveal: Option<usize>,
    /// The row this pass scrolls into view, placed before the rows are built (`place_reveal`).
    revealing: Option<usize>,
    /// The item rows that declare their `ROW` part this pass: the hash of the row's key, the row and its rect in the
    /// rows' view.
    row_parts: Vec<(u64, usize, Rect)>,
    /// The member rows' recorded looks this run (`MEMBERS`), which the driver keeps on the collection's node.
    member_looks: Vec<crate::contract::rt::items::MemberLooks>,
    /// The edge scroll rate a drag or marquee in an edge band asked for this run (`edge_scroll`), zero for none.
    edge_rate: f32,
    /// The glide velocity of the rows view this run starts, changes or stops (`edge_glide`), applied in `content`.
    glide: Option<Vec2>,
    /// Drop zones set the rows view's glide between runs (this run's zones or the last run's): the run states its
    /// edge rate again, so the glide follows the run's pointer and stops with the drag.
    zones_glide: bool,
    /// The access sub-nodes the rows declared this run (toggle cells, the collection's section headings).
    sub_nodes: Vec<crate::runtime::access::SubNode>,
    /// The parts of the toggle cells the band rows report under their cells, which the collection serves.
    claims: Vec<craft_behavior::PartRef>,
    /// The app the host lends to a collection shown on the model (`ShowCollection::show_model`).
    app: Option<&'s dyn std::any::Any>,
    /// The model of this run: the band rows are views built from it.
    model: Option<model::ModelRun<C::Key>>,
}

/// The primary-ness, click count, position in the layout's coordinates and scroll offset of a press on a row.
#[derive(Clone, Copy)]
struct RowPress {
    primary: bool,
    clicks: u32,
    origin: Pos2,
    offset: ScrollPos,
}

/// Where the rows sit in the collection's pass: the rows rect, the scroll offset and the reading direction.
#[derive(Clone, Copy)]
struct Placement {
    rect: Rect,
    offset: ScrollPos,
    rtl: bool,
}

impl<'s, 'r, C: Collection> ItemsHooks<'s, 'r, C> {
    pub(super) fn new(source: &'s dyn ItemSource<C::Key>, item: &'s mut ItemFn<'r, C>) -> Self {
        ItemsHooks {
            source: Source::Given(source),
            item,
            layout: None,
            columns: 0,
            previous: None,
            layout_stamp: None,
            content: Vec2::ZERO,
            asked: std::cell::Cell::new(None),
            rows_asked: 0.0,
            room: Vec2::ZERO,
            indent_step: 0.0,
            from_content: (false, false),
            scrolls: true,
            own_wheel: false,
            capped: false,
            notch: craft_behavior::WheelNotch::DEFAULT,
            overflow: Axis::Y,
            selection: C::Selection::default(),
            selection_at_read: C::Selection::default(),
            events: Vec::new(),
            activation_clicks: 0,
            keyed_activation: None,
            visible: 0..0,
            shown: Vec::new(),
            offset: 0.0,
            offset_at_read: 0.0,
            offset_x: 0.0,
            offset_x_at_read: 0.0,
            scroll_bound: false,
            anchor: None,
            keep_place: 0.0,
            column_layout_at_read: None,
            lead: Lead::default(),
            renaming: Renaming::default(),
            ended_rename: false,
            reported: None,
            refocus: false,
            sizes: measure::RowSizes::default(),
            header: Header::default(),
            drags: Drags::default(),
            page_reveal: None,
            revealing: None,
            lead_at_read: None,
            renaming_at_read: None,
            row_parts: Vec::new(),
            member_looks: Vec::new(),
            sub_nodes: Vec::new(),
            claims: Vec::new(),
            edge_rate: 0.0,
            glide: None,
            zones_glide: false,
            app: None,
            model: None,
        }
    }

    /// The app the host lends to a collection shown on the model; `None` for one shown with `show_items`.
    pub(super) fn lend(&mut self, app: Option<&'s dyn std::any::Any>) {
        self.app = app;
    }
}

/// The modifiers of the newest pointer input in the run's queue `input`: the ones held at the press the run handles.
/// Empty when the run had no pointer input.
fn press_mods(input: &[crate::contract::rt::NodeInput]) -> craft_keymap::Mods {
    input
        .iter()
        .rev()
        .find_map(|event| match event {
            crate::contract::rt::NodeInput::Pointer { mods, .. } => Some(*mods),
            _ => None,
        })
        .unwrap_or_default()
}

/// The newest pointer input of the run's queue `input` with the given button that ended its press (`Gesture::Up`), or
/// for the secondary button a click no shape took (`NodeInput::ContextClick`), with where it ended.
fn released(input: &[crate::contract::rt::NodeInput], button: craft_ui_rt::PointerButton) -> Option<Pos2> {
    release(input, button).map(|(pos, ..)| pos)
}

/// `released` with the modifiers held at the release and the ui-rt part id of the collection's node it went down on
/// (0 for the node's own shape).
fn release(input: &[crate::contract::rt::NodeInput], button: craft_ui_rt::PointerButton) -> Option<(Pos2, craft_keymap::Mods, u64)> {
    input.iter().rev().find_map(|event| match event {
        crate::contract::rt::NodeInput::Pointer { gesture: craft_ui_rt::Gesture::Up { .. }, pos, button: held, mods, part, .. }
            if *held == button =>
        {
            Some((*pos, *mods, *part))
        }
        crate::contract::rt::NodeInput::ContextClick { pos, mods, part } if button == craft_ui_rt::PointerButton::Secondary => {
            Some((*pos, *mods, *part))
        }
        _ => None,
    })
}

/// The declared part of the collection's node whose ui-rt part id is `part`; `None` for the node's own shape.
fn declared_part(core: &crate::contract::CxCore<'_>, part: u64) -> Option<craft_behavior::PartRef> {
    if part == 0 {
        return None;
    }
    core.results
        .keys()
        .map(|&(key, index)| craft_behavior::PartRef { key, index })
        .find(|declared| crate::contract::rt::node::part_id(*declared) == part)
}

/// Whether a part with key `key` is a row's area (a member row's or its item's part), not a part an item declares.
fn row_area(key: craft_behavior::PartKey) -> bool {
    key == ROW || key == ITEM_NODE
}

/// What a pressed part inside the collection is: the component that declared it and its part (`None` for that
/// component's own shape).
#[derive(Clone, Copy)]
struct HitPart {
    owner: crate::primitives::Id,
    part: Option<craft_behavior::PartRef>,
}

/// The newest press a descendant of the collection's node (a band row's node or a part one of its children declares)
/// took, as the driver queues it on the collection (`NodeInput::DescendantPress`): the pressed part, the gesture, where
/// the pointer is in the collection's coordinates and the part's sense and claims.
fn descendant_press(
    input: &[crate::contract::rt::NodeInput],
) -> Option<(HitPart, craft_ui_rt::Gesture, Pos2, craft_behavior::Sense, craft_behavior::ModClaims)> {
    input.iter().rev().find_map(|event| match event {
        crate::contract::rt::NodeInput::DescendantPress { owner, part, gesture, pos, sense, claims, .. } => {
            Some((HitPart { owner: *owner, part: *part }, *gesture, *pos, *sense, *claims))
        }
        _ => None,
    })
}

/// The newest pointer position in the run's queue `input`.
fn last_pointer(input: &[crate::contract::rt::NodeInput]) -> Option<Pos2> {
    input.iter().rev().find_map(|event| match event {
        crate::contract::rt::NodeInput::Pointer { pos, .. } => Some(*pos),
        _ => None,
    })
}

fn key_hash<K: std::hash::Hash>(key: &K) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

// `StyleCx::face` sits here, with the measuring it calls, not in `style`: `style` is below `contract`.
impl crate::style::StyleCx<'_> {
    /// The size `face` has, measured in the build the collection hook lends this context
    /// (`StyleCx::measuring_host`), so a collection's `item_layout` measures a button's label and icon in the run it
    /// lays out in. Zero in a context no collection lent a build, which has nothing to measure in.
    pub fn face<S: crate::contract::Show>(&self, mut face: S) -> craft_ui_rt::Vec2 {
        let Some(host) = self.measuring_host() else { return craft_ui_rt::Vec2::ZERO };
        let mut size = craft_ui_rt::Vec2::ZERO;
        host.with_ui(&mut |ui| size = crate::contract::measure_under(&mut face, ui, None, craft_behavior::Proposal::Ideal, None));
        size
    }
}

impl crate::style::MeasuringHost for std::cell::RefCell<&mut (dyn crate::contract::paint_ui::UiHost + '_)> {
    fn with_ui(&self, f: &mut dyn FnMut(&mut Ui<'_, '_>)) {
        self.borrow_mut().with_ui(f);
    }
}

/// Runs `f` with `scx` lending the build of `ui` to `StyleCx::face`, for a collection's `item_layout`.
fn with_measuring<R>(ui: &mut Ui, scx: &crate::style::StyleCx<'_>, f: impl FnOnce(&crate::style::StyleCx<'_>) -> R) -> R {
    let host: &mut dyn crate::contract::paint_ui::UiHost = ui;
    let host = std::cell::RefCell::new(host);
    f(&scx.clone().with_measuring(&host))
}
