//! A collection on the model (api-redesign 2.4): the keys, the `selected` test and the `row` closure read the app the
//! host lends. The collection's run reads its key order through a memo; each band row is a view keyed by its key,
//! whose memo of its selected and lead facts its item's paint and access read as paint facts (a flip repaints the row
//! and runs nothing); a press picks at event time with `selected` and calls the collection's `on_event` handler with
//! the app.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{ColumnKey, Cursor, DisplayOrder, ItemSource, TypeAhead};
use craft_keymap::Mods;
use craft_ui_rt::{BuildCx, Call, EventCx, InteractFact, MemoCell, NodeId, Rangef, Rect, Runtime, State};

use super::edge::{EdgeBand, EdgeRule};
use super::model_input::SweepStart;
use super::rename::{OpenRename, RenameEnd, RenameEndBy, RenameTarget, RenameWatch};
use crate::contract::collection::{CollectionEvent, ColumnAlign, ContextMenuRequest, DropAt, DropKind, DropPlace, ListDrag, OpenChange, RowState};
use crate::contract::run::RunAt;
use crate::contract::{Handlers, ItemOutput, LiveCursor, Memo, Outcome as _, PaintFact, Props, Reader, Response, Show, Ui, View};
use crate::primitives::Id;
use crate::runtime::access::{Name, Role, SubNode};
use crate::runtime::env::ItemFacts;
use crate::style::Flags;

/// A key order the model's `keys` gives: a source of rows compared by value, so an equal order marks nothing.
pub trait RowOrder<K>: ItemSource<K> {
    /// The order equals `other`, an order of the same type.
    fn same(&self, other: &dyn Any) -> bool;
    /// The order as `Any`, for `same`.
    fn as_any(&self) -> &dyn Any;
}

impl<K, O: ItemSource<K> + PartialEq + 'static> RowOrder<K> for O {
    fn same(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<O>().is_some_and(|other| other == self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The value of a collection's order memo.
pub(crate) struct Order<K>(pub(crate) Arc<dyn RowOrder<K>>);

impl<K> Clone for Order<K> {
    fn clone(&self) -> Self {
        Order(Arc::clone(&self.0))
    }
}

impl<K> PartialEq for Order<K> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.same(other.0.as_any())
    }
}

/// The order of a collection on the model with its toggle state read through the model (`ListModel::toggled`,
/// `ListModel::toggle_enabled`) and the lent app: the rules that flip, sweep and key toggle cells read it as they read
/// any source. Without those setters every cell is off and open.
pub(crate) struct ModelSource<'s, K> {
    pub(crate) order: Arc<dyn RowOrder<K>>,
    app: &'s dyn Any,
    toggled: Option<ToggleFn<K>>,
    toggle_enabled: Option<ToggleFn<K>>,
    text: Option<TextFn<K>>,
}

impl<'s, K> ModelSource<'s, K> {
    pub(crate) fn new(order: Arc<dyn RowOrder<K>>, app: &'s dyn Any, model: &ListModel<K>) -> Self {
        Self::of(order, app, &model.fns)
    }

    pub(crate) fn of(order: Arc<dyn RowOrder<K>>, app: &'s dyn Any, fns: &ModelFns<K>) -> Self {
        ModelSource { order, app, toggled: fns.toggled.clone(), toggle_enabled: fns.toggle_enabled.clone(), text: fns.text.clone() }
    }
}

impl<K> DisplayOrder<K> for ModelSource<'_, K> {
    fn len(&self) -> usize {
        self.order.len()
    }

    fn key(&self, at: usize) -> K {
        self.order.key(at)
    }

    fn index_of(&self, key: &K) -> Option<usize>
    where
        K: PartialEq,
    {
        self.order.index_of(key)
    }

    fn depth(&self, at: usize) -> usize {
        self.order.depth(at)
    }

    fn paint_depth(&self, at: usize) -> usize {
        self.order.paint_depth(at)
    }

    fn has_children(&self, at: usize) -> bool {
        self.order.has_children(at)
    }

    fn open(&self, at: usize) -> bool {
        self.order.open(at)
    }

    fn is_section(&self, at: usize) -> bool {
        self.order.is_section(at)
    }

    fn section_stop(&self, at: usize) -> bool {
        self.order.section_stop(at)
    }

    fn selectable_section(&self, at: usize) -> bool {
        self.order.selectable_section(at)
    }

    fn section_stops_before(&self, at: usize) -> usize {
        self.order.section_stops_before(at)
    }

    fn enabled(&self, at: usize) -> bool {
        self.order.enabled(at)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        match &self.text {
            Some(text) => text(self.app, &self.order.key(at)).map(std::borrow::Cow::Owned),
            None => self.order.text(at),
        }
    }

    fn revision(&self) -> Option<u64> {
        self.order.revision()
    }
}

impl<K> ItemSource<K> for ModelSource<'_, K> {
    fn size_hint(&self, at: usize) -> craft_behavior::SizeHint {
        self.order.size_hint(at)
    }

    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        self.toggled.as_ref().is_some_and(|toggled| toggled(self.app, &self.order.key(at), column))
    }

    fn toggle_enabled(&self, at: usize, column: &ColumnKey) -> bool {
        self.toggle_enabled.as_ref().is_none_or(|enabled| enabled(self.app, &self.order.key(at), column))
    }

    fn sub_row(&self, at: usize) -> Option<usize> {
        self.order.sub_row(at)
    }

    fn row_version(&self, at: usize) -> Option<u64> {
        self.order.row_version(at)
    }

    fn row_kind(&self, at: usize) -> u32 {
        self.order.row_kind(at)
    }
}

/// The source `show_model` hands the collection driver: the rows come from the model's order.
pub(crate) struct NoRows;

impl<K> DisplayOrder<K> for NoRows {
    fn len(&self) -> usize {
        0
    }

    fn key(&self, _: usize) -> K {
        unreachable!("a collection on the model takes its rows from its keys")
    }
}

impl<K> ItemSource<K> for NoRows {}

/// What a band row's `row` closure gets: its key, its state, its rect and cells, and the `Ui` to show its item in.
pub struct RowUi<'u, 'a, 'c, K> {
    key: &'u K,
    state: RowState,
    rect: Rect,
    cells: Vec<(ColumnKey, Rect)>,
    depth: usize,
    has_children: bool,
    /// The row's cell of whether it is the collection's first ([`RowUi::first`]).
    first: State<bool>,
    item: Id,
    list_input: Option<&'u dyn Any>,
    row_input: Option<&'u dyn Any>,
    /// The collection's model: where the row's label sits, and where the row's item output is reported.
    shared: &'u ModelShared<K>,
    /// The row's selection memo, which its item's paint reads ([`RowUi::selected`] reads it in the run).
    selection: Memo<RowSel>,
    ui: &'u mut Ui<'a, 'c>,
}

impl<'a, 'c, K> RowUi<'_, 'a, 'c, K> {
    /// The row's key.
    pub fn key(&self) -> &K {
        self.key
    }

    /// The row's state: the collection's facts but its selected and lead facts, which the item's paint reads as paint
    /// facts (contract-rt 8), so a pick repaints the rows that flip and runs none. [`RowUi::selected`] and
    /// [`RowUi::lead`] read them in the run. `first` is not set: [`RowUi::first`] reads it.
    pub fn state(&self) -> &RowState {
        &self.state
    }

    /// Whether the row is the collection's first, read by the run: only a row that reads it runs again when an
    /// insertion, a deletion or a move changes it. A row reads it only where it changes the row's structure (a group
    /// head under `GroupHeads::Rule` shows a rule unless it is first).
    pub fn first(&mut self) -> bool {
        self.ui.get(self.first)
    }

    /// Whether the row is selected, read by the run: a pick that flips it runs the row again.
    pub fn selected(&mut self) -> bool {
        self.ui.read(self.selection).selected
    }

    /// Whether the row shows the lead, read by the run: a move of the lead that flips it runs the row again.
    pub fn lead(&mut self) -> bool {
        self.ui.read(self.selection).lead
    }

    /// The row's rect, in the rows' content coordinates.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The row's cells in the collection's columns.
    pub fn cells(&self) -> &[(ColumnKey, Rect)] {
        &self.cells
    }

    /// The depth the row's indent shows in a tree (`DisplayOrder::paint_depth`).
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// The row has children in a tree (it shows a disclosure); `RowState::open` says whether they show.
    pub fn has_children(&self) -> bool {
        self.has_children
    }

    /// The input the collection component gives its rows (`ListModel::list_input`: ui-widgets' `ListDress`) as `T`;
    /// `None` without one or of another type.
    pub fn list_input<T: 'static>(&self) -> Option<&T> {
        self.list_input.and_then(|input| input.downcast_ref::<T>())
    }

    /// The app's row input (`ListModel::row_input`) as `T`; `None` without one or of another type.
    pub fn row_input<T: 'static>(&self) -> Option<&T> {
        self.row_input.and_then(|input| input.downcast_ref::<T>())
    }

    /// The `Ui` of the row's view.
    pub fn ui(&mut self) -> &mut Ui<'a, 'c> {
        self.ui
    }

    /// Tells the collection where the row's label lies (the item's `ItemOutput::label_rect`, in the rows' content
    /// coordinates): a rename of the row puts its editor there, else over the whole row.
    pub fn label(&mut self, rect: Rect) {
        if self.state.renaming {
            self.shared.state.label.set(Some((self.item, rect.translate(-self.rect.min.to_vec2()))));
        }
    }

    /// Shows `item` as the row: at the row's rect, with the row's id, so it reads the facts the collection gives it.
    /// The collection takes the item's output as it does an item fn's: a rename puts its editor over the item's label,
    /// and its open request, menu request and event reach the collection's `on_event` handler as
    /// `CollectionEvent::Open`, `ContextMenu` and `Item` with the app, after this build pass. `E` is the collection's
    /// item event type.
    pub fn show<I, E: 'static>(&mut self, item: I) -> Response
    where
        I: crate::contract::Component + Props + Show,
        I::Output: ItemOutput<E>,
    {
        self.show_with::<I, E, ()>(item, |_, _| ()).0
    }

    /// [`show`](Self::show), then `after` with the item's output and the row's `Ui`: what the row's run shows beside
    /// the item at the places its output reports (a list row's texture thumbnails, each a view of its own). Structure
    /// is shown from a run, never from an item's paint.
    pub fn show_with<I, E: 'static, R>(&mut self, item: I, after: impl FnOnce(&I::Output, &mut Ui<'a, 'c>) -> R) -> (Response, R)
    where
        I: crate::contract::Component + Props + Show,
        I::Output: ItemOutput<E>,
    {
        let out = Props::id(item, self.item).show_at(self.ui, self.rect);
        let shown = after(&out, self.ui);
        let response = out.response().clone();
        if let Some(label) = out.label_rect() {
            self.label(label);
        }
        let report =
            ItemReport { open: out.open_request(), menu: out.menu_request(), event: out.into_event().map(|event| Box::new(event) as Box<dyn Any>) };
        if (report.open.is_some() || report.menu.is_some() || report.event.is_some())
            && let Some(typed) = self.shared.typed.get()
        {
            let report_item = typed.report;
            report_item(self.shared, self.ui.build_cx(), self.key, report);
        }
        (response, shown)
    }
}

/// What a band row's item asked for in its output (`RowUi::show`), its event erased.
pub(crate) struct ItemReport {
    open: Option<OpenChange<()>>,
    menu: Option<Rect>,
    event: Option<Box<dyn Any>>,
}

/// Reports a band row's item output to its collection's handler, typed over the collection's key and item event.
pub(crate) type ReportFn<K> = fn(&ModelShared<K>, &mut BuildCx<'_>, &K, ItemReport);

/// Queues the calls of the collection's `on_event` handler for what the band row `key`'s item asked for: its open
/// request as `Open`, its menu request as `ContextMenu` at the menu part's bottom start corner, its event as `Item`.
pub(crate) fn report_item<K: Clone + 'static, E: 'static>(shared: &ModelShared<K>, cx: &mut BuildCx<'_>, key: &K, report: ItemReport) {
    let Some(node) = shared.node.get() else { return };
    let mut events: Vec<CollectionEvent<K, E>> = Vec::new();
    if let Some(ask) = report.open {
        events.push(CollectionEvent::Open(OpenChange { key: key.clone(), open: ask.open, all: ask.all }));
    }
    if let Some(rect) = report.menu {
        events.push(CollectionEvent::ContextMenu(ContextMenuRequest { key: key.clone(), at: rect.left_bottom(), column: None, part: None }));
    }
    if let Some(event) = report.event {
        let event = event
            .downcast::<E>()
            .unwrap_or_else(|_| panic!("a band row's item reports events of another type than its collection's {}", std::any::type_name::<E>()));
        events.push(CollectionEvent::Item(key.clone(), *event));
    }
    let handlers = shared.handlers.borrow();
    for event in events {
        if let Some(call) = handlers.call(event, node) {
            cx.queue_call(call);
        }
    }
}

/// A row input compared by value (`ListModel::list_input`, `ListModel::row_input`).
trait RowInput {
    fn same(&self, other: &dyn RowInput) -> bool;
    fn as_any(&self) -> &dyn Any;
}

impl<T: PartialEq + 'static> RowInput for T {
    fn same(&self, other: &dyn RowInput) -> bool {
        other.as_any().downcast_ref::<T>().is_some_and(|other| other == self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What a collection's `keys` closure reads besides the app (`ListModel::keys`), compared by value.
trait KeysDeps {
    fn same(&self, other: &dyn KeysDeps) -> bool;
    fn as_any(&self) -> &dyn Any;
}

impl<D: PartialEq + 'static> KeysDeps for D {
    fn same(&self, other: &dyn KeysDeps) -> bool {
        other.as_any().downcast_ref::<D>().is_some_and(|other| other == self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

type OrderFn<K> = Rc<dyn Fn(&dyn Any) -> Arc<dyn RowOrder<K>>>;

/// A collection's `keys`: the closure over the app and the deps it captured.
pub(crate) struct KeysFn<K> {
    order: OrderFn<K>,
    deps: Rc<dyn KeysDeps>,
}

impl<K> Clone for KeysFn<K> {
    fn clone(&self) -> Self {
        KeysFn { order: Rc::clone(&self.order), deps: Rc::clone(&self.deps) }
    }
}

/// The order memo a collection's node holds, with the deps its closure captured.
type HeldOrder<K> = Option<(Rc<dyn KeysDeps>, MemoCell<Order<K>>)>;
type SelectedFn<K> = Rc<dyn Fn(&dyn Any, &K, &mut Reader<'_>) -> bool>;
type RowFn<K> = Rc<dyn for<'u, 'a, 'c> Fn(&dyn Any, &mut RowUi<'u, 'a, 'c, K>)>;
type LeadFn<K> = Rc<dyn Fn(&dyn Any, &mut Reader<'_>) -> Option<K>>;
type ToggleFn<K> = Rc<dyn Fn(&dyn Any, &K, &ColumnKey) -> bool>;
pub(crate) type TextFn<K> = Rc<dyn Fn(&dyn Any, &K) -> Option<String>>;
type KeyTestFn<K> = Rc<dyn Fn(&dyn Any, &K) -> bool>;
type AcceptsFn<K> = Rc<dyn Fn(&dyn Any, &dyn RowOrder<K>, &ListDrag<K>, Option<&K>, usize) -> bool>;
/// A drop kind of a collection on the model: its payload type, its place and its test over the app, the order and the
/// payload.
pub(crate) struct ModelDrop<K> {
    payload: std::any::TypeId,
    place: DropPlace,
    accepts: Rc<dyn Fn(&dyn Any, &dyn RowOrder<K>, &dyn Any, &DropAt<K>) -> bool>,
}

impl<K> Clone for ModelDrop<K> {
    fn clone(&self) -> Self {
        ModelDrop { payload: self.payload, place: self.place, accepts: Rc::clone(&self.accepts) }
    }
}

impl<K: 'static> ModelDrop<K> {
    /// The drop kind over `app` and `order`, as the collection's run and its drag steps read every kind.
    pub(crate) fn bound<'s>(&self, app: &'s dyn Any, order: Arc<dyn RowOrder<K>>) -> DropKind<'s, K> {
        let accepts = Rc::clone(&self.accepts);
        DropKind::erased(self.payload, self.place, Rc::new(move |payload: &dyn Any, at: &DropAt<K>| accepts(app, &*order, payload, at)))
    }
}
/// The closures of a collection on the model, over the app behind `dyn Any`; the typed setters check the app's type.
pub(crate) struct ModelFns<K> {
    pub(crate) keys: Option<KeysFn<K>>,
    pub(crate) selected: Option<SelectedFn<K>>,
    pub(crate) row: Option<RowFn<K>>,
    pub(crate) lead: Option<LeadFn<K>>,
    pub(crate) row_lead: Option<SelectedFn<K>>,
    pub(crate) toggled: Option<ToggleFn<K>>,
    pub(crate) toggle_enabled: Option<ToggleFn<K>>,
    pub(crate) edge: Option<EdgeRule<K>>,
    pub(crate) text: Option<TextFn<K>>,
    pub(crate) can_rename: Option<KeyTestFn<K>>,
    pub(crate) can_drag: Option<KeyTestFn<K>>,
    pub(crate) accepts: Option<AcceptsFn<K>>,
    pub(crate) drops: Vec<ModelDrop<K>>,
}

impl<K> Clone for ModelFns<K> {
    fn clone(&self) -> Self {
        ModelFns {
            keys: self.keys.clone(),
            selected: self.selected.clone(),
            row: self.row.clone(),
            lead: self.lead.clone(),
            row_lead: self.row_lead.clone(),
            toggled: self.toggled.clone(),
            toggle_enabled: self.toggle_enabled.clone(),
            edge: self.edge.clone(),
            text: self.text.clone(),
            can_rename: self.can_rename.clone(),
            can_drag: self.can_drag.clone(),
            accepts: self.accepts.clone(),
            drops: self.drops.clone(),
        }
    }
}

impl<K> Default for ModelFns<K> {
    fn default() -> Self {
        ModelFns {
            keys: None,
            selected: None,
            row: None,
            lead: None,
            row_lead: None,
            toggled: None,
            toggle_enabled: None,
            edge: None,
            text: None,
            can_rename: None,
            can_drag: None,
            accepts: None,
            drops: Vec::new(),
        }
    }
}

/// The app's type, as the typed setters saw it: the row views and the order memo are typed over it.
struct Lent<K> {
    place: fn(&mut Ui<'_, '_>, &dyn Any, Rect, u64, BandRow<K>),
    order: fn(&mut BuildCx<'_>, &dyn Any, Option<MemoCell<Order<K>>>, OrderFn<K>) -> MemoCell<Order<K>>,
    follow: fn(&mut BuildCx<'_>, &dyn Any, Option<MemoCell<Option<K>>>, LeadFn<K>) -> MemoCell<Option<K>>,
    edge: fn(&mut BuildCx<'_>, &dyn Any, u64, EdgeDeps<K>) -> MemoCell<Option<Cursor>>,
}

impl<K> Clone for Lent<K> {
    fn clone(&self) -> Self {
        Lent { place: self.place, order: self.order, follow: self.follow, edge: self.edge }
    }
}

/// A collection's model: the closures its typed setters store (`keys`, `selected`, `row`, `lead`) and its row input.
/// The `on_event` handler is the component's (`Handlers`, for `CollectionEvent`).
pub struct ListModel<K> {
    fns: ModelFns<K>,
    inputs: RowInputs,
    lent: Option<Lent<K>>,
}

/// The two inputs of a collection's band rows besides the app's data, compared by value once per run with the other
/// facts the band shares (`RowCommon`): the collection component's (`ListModel::list_input`) and the app's
/// (`ListModel::row_input`).
#[derive(Clone, Default)]
pub(crate) struct RowInputs {
    list: Option<Rc<dyn RowInput>>,
    row: Option<Rc<dyn RowInput>>,
}

impl PartialEq for RowInputs {
    fn eq(&self, other: &Self) -> bool {
        fn same(a: &Option<Rc<dyn RowInput>>, b: &Option<Rc<dyn RowInput>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a.same(&**b),
                (None, None) => true,
                _ => false,
            }
        }
        same(&self.list, &other.list) && same(&self.row, &other.row)
    }
}

impl<K> Default for ListModel<K> {
    fn default() -> Self {
        ListModel { fns: ModelFns::default(), inputs: RowInputs::default(), lent: None }
    }
}

impl<K> std::fmt::Debug for ListModel<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListModel").finish_non_exhaustive()
    }
}

/// The app the host lends, as `A`.
fn lent<A: 'static>(app: &dyn Any) -> &A {
    app.downcast_ref::<A>()
        .unwrap_or_else(|| panic!("a collection's model reads the app as {}, but the host lends another", std::any::type_name::<A>()))
}

/// The order `keys` gave, as `O`.
fn order_as<K, O: 'static>(order: &dyn RowOrder<K>) -> &O {
    order
        .as_any()
        .downcast_ref::<O>()
        .unwrap_or_else(|| panic!("a collection's test reads its order as {}, but its keys give another", std::any::type_name::<O>()))
}

impl<K: Clone + PartialEq + std::hash::Hash + 'static> ListModel<K> {
    fn lend<A: 'static>(&mut self) {
        self.lent = Some(Lent { place: place_row::<A, K>, order: order_memo::<A, K>, follow: lead_memo::<A, K>, edge: edge_memo::<A, K> });
    }

    /// The rows' keys in display order (an `ItemSource`, compared by value): the collection reconciles its rows when
    /// the order changes. `keys` is the closure of a memo of the collection's node, as [`Ui::memo`]'s is: it captures
    /// nothing that changes, and what it needs from the caller comes as `deps`, so a run of the collection with equal
    /// `deps` evaluates nothing and one with other `deps` evaluates it again with them.
    pub fn keys<A: 'static, D: PartialEq + 'static, O: ItemSource<K> + PartialEq + 'static>(
        &mut self,
        deps: D,
        keys: impl Fn(&A, &D) -> Arc<O> + 'static,
    ) {
        self.lend::<A>();
        let deps = Rc::new(deps);
        let held = Rc::clone(&deps);
        let order: OrderFn<K> = Rc::new(move |app: &dyn Any| -> Arc<dyn RowOrder<K>> { keys(lent::<A>(app), &held) });
        self.fns.keys = Some(KeysFn { order, deps });
    }

    /// Whether the row of a key is selected: read by each band row's memo, and at a press to resolve the pick. It reads
    /// the app and the memos it is given through its [`Reader`]: a selection the app builds is one memo of the view that
    /// shows the collection ([`Ui::memo_cell`]), so a write builds it once, a write that leaves it equal evaluates no
    /// row's memo, and a pick tests each row against it.
    pub fn selected<A: 'static>(&mut self, selected: impl Fn(&A, &K, &mut Reader<'_>) -> bool + 'static) {
        self.lend::<A>();
        self.fns.selected = Some(Rc::new(move |app: &dyn Any, key: &K, reader: &mut Reader<'_>| selected(lent::<A>(app), key, reader)));
    }

    /// Shows a band row: called when the row is new, its selected or lead fact flips, or a value it read changed.
    pub fn row<A: 'static>(&mut self, row: impl for<'u, 'a, 'c> Fn(&A, &mut RowUi<'u, 'a, 'c, K>) + 'static) {
        self.lend::<A>();
        self.fns.row = Some(Rc::new(move |app: &dyn Any, ui: &mut RowUi<'_, '_, '_, K>| row(lent::<A>(app), ui)));
    }

    /// The app's active item (Layers' active layer): the collection's lead until its input moves the lead, and again
    /// once the row the input moved it to leaves the order. Read in a memo of the collection's node, as the keys are,
    /// so a change flips the old and the new lead row alone. A key that moves the lead reports `LeadMoved`. It reads
    /// memos through its [`Reader`] as `selected` does.
    pub fn lead<A: 'static>(&mut self, lead: impl Fn(&A, &mut Reader<'_>) -> Option<K> + 'static) {
        self.lend::<A>();
        self.fns.lead = Some(Rc::new(move |app: &dyn Any, reader: &mut Reader<'_>| lead(lent::<A>(app), reader)));
    }

    /// Whether the app's active item is the row of a key: `lead` asked of one row, for an app that keeps each item's
    /// active fact in a tracked value of its own. With it, each band row's memo reads its own row's answer instead of
    /// `lead`'s memo, so a change of the app's lead evaluates only the rows whose answer flips. `lead` still gives the
    /// lead the input starts from.
    pub fn row_lead<A: 'static>(&mut self, lead: impl Fn(&A, &K, &mut Reader<'_>) -> bool + 'static) {
        self.lend::<A>();
        self.fns.row_lead = Some(Rc::new(move |app: &dyn Any, key: &K, reader: &mut Reader<'_>| lead(lent::<A>(app), key, reader)));
    }

    /// The text of a key's row, asked when it is needed (type-ahead, a rename's draft, a drag's badge) and never by the
    /// keys, so the order holds no names and a rename walks nothing. Without it the order's own text is used.
    pub fn text<A: 'static>(&mut self, text: impl Fn(&A, &K) -> Option<String> + 'static) {
        self.lend::<A>();
        self.fns.text = Some(Rc::new(move |app: &dyn Any, key: &K| text(lent::<A>(app), key)));
    }

    /// Whether the cell of a key's row in the toggle column `column` is on: read by each band row (its cells' access
    /// facts), so a write restarts that row alone, and by a toggle press, Space and a sweep to resolve the flip.
    pub fn toggled<A: 'static>(&mut self, toggled: impl Fn(&A, &K, &ColumnKey) -> bool + 'static) {
        self.lend::<A>();
        self.fns.toggled = Some(Rc::new(move |app: &dyn Any, key: &K, column: &ColumnKey| toggled(lent::<A>(app), key, column)));
    }

    /// Whether the cell of a key's row in the toggle column `column` flips (a locked layer's lock cell does not): read
    /// as `toggled` is; a closed cell paints inactive and a press on it is a press on the row.
    pub fn toggle_enabled<A: 'static>(&mut self, enabled: impl Fn(&A, &K, &ColumnKey) -> bool + 'static) {
        self.lend::<A>();
        self.fns.toggle_enabled = Some(Rc::new(move |app: &dyn Any, key: &K, column: &ColumnKey| enabled(lent::<A>(app), key, column)));
    }

    /// While exactly `mods` are held, the line between two adjacent rows is a target of its own where `line` holds
    /// (Photoshop's Alt-click between two layers clips the upper one): the band around the line shows `cursor`'s
    /// cursor and a press there reports `CollectionEvent::EdgePressed`, picking neither row. `line` reads the order
    /// `keys` gave (of type `O`) and names the row above the line by its place; the collection's placement reads it,
    /// so it reads nothing else. `cursor` reads the app for the key of the row above, in a memo of the row below, so
    /// a write it reads runs only the rows whose cursor changed. The band is a part of the row below the line, across
    /// the row but for its toggle cells (a toggle cell keeps its press).
    pub fn edge_press<A: 'static, O: 'static>(
        &mut self,
        mods: Mods,
        line: impl Fn(&O, usize) -> bool + 'static,
        cursor: impl Fn(&A, &K) -> Option<craft_behavior::Cursor> + 'static,
    ) {
        self.lend::<A>();
        let line = move |order: &dyn RowOrder<K>, above: usize| {
            let order = order
                .as_any()
                .downcast_ref::<O>()
                .unwrap_or_else(|| panic!("a collection's edge press reads its order as {}, but its keys give another", std::any::type_name::<O>()));
            line(order, above)
        };
        let cursor = move |app: &dyn Any, above: &K| cursor(lent::<A>(app), above);
        self.fns.edge = Some(EdgeRule { mods, line: Rc::new(line), cursor: Rc::new(cursor) });
    }

    /// Which rows may be renamed, asked of the app the host lends; a rename request on another row does nothing.
    pub fn can_rename<A: 'static>(&mut self, test: impl Fn(&A, &K) -> bool + 'static) {
        self.lend::<A>();
        self.fns.can_rename = Some(Rc::new(move |app: &dyn Any, key: &K| test(lent::<A>(app), key)));
    }

    /// Which rows may be dragged, asked of the app the host lends.
    pub fn can_drag<A: 'static>(&mut self, test: impl Fn(&A, &K) -> bool + 'static) {
        self.lend::<A>();
        self.fns.can_drag = Some(Rc::new(move |app: &dyn Any, key: &K| test(lent::<A>(app), key)));
    }

    /// Where the collection's own drag may land, asked of the app the host lends and the order `keys` gave (of type
    /// `O`): the test gets the drag, the row under the pointer and the position before which the dragged rows would go.
    pub fn accepts<A: 'static, O: 'static>(&mut self, test: impl Fn(&A, &O, &ListDrag<K>, Option<&K>, usize) -> bool + 'static) {
        self.lend::<A>();
        self.fns.accepts = Some(Rc::new(move |app: &dyn Any, order: &dyn RowOrder<K>, drag: &ListDrag<K>, over: Option<&K>, insert: usize| {
            test(lent::<A>(app), order_as::<K, O>(order), drag, over, insert)
        }));
    }

    /// Takes drops of payload type `P` that did not start in the collection, at `place`, where `accepts` passes for
    /// the app the host lends, the order `keys` gave (of type `O`), the payload and the place under the pointer. Kinds
    /// are tried in the order they are added, after the collection's own (`Collection::drops`).
    pub fn takes_drop<A: 'static, O: 'static, P: Send + Sync + 'static>(
        &mut self,
        place: DropPlace,
        accepts: impl Fn(&A, &O, &P, &DropAt<K>) -> bool + 'static,
    ) {
        self.lend::<A>();
        let accepts = move |app: &dyn Any, order: &dyn RowOrder<K>, payload: &dyn Any, at: &DropAt<K>| {
            payload.downcast_ref::<P>().is_some_and(|payload| accepts(lent::<A>(app), order_as::<K, O>(order), payload, at))
        };
        self.fns.drops.push(ModelDrop { payload: std::any::TypeId::of::<P>(), place, accepts: Rc::new(accepts) });
    }

    /// The model's rename test of `key` over the lent `app`; `None` without one.
    pub(crate) fn may_rename(&self, app: &dyn Any, key: &K) -> Option<bool> {
        self.fns.can_rename.as_ref().map(|test| test(app, key))
    }

    /// The model's drag test of `key` over the lent `app`; `None` without one.
    pub(crate) fn may_drag(&self, app: &dyn Any, key: &K) -> Option<bool> {
        self.fns.can_drag.as_ref().map(|test| test(app, key))
    }

    /// The model's test of where its own drag lands, over the lent `app` and the run's `order`; `None` without one.
    pub(crate) fn may_land(&self, app: &dyn Any, order: &dyn RowOrder<K>, drag: &ListDrag<K>, over: Option<&K>, insert: usize) -> Option<bool> {
        self.fns.accepts.as_ref().map(|test| test(app, order, drag, over, insert))
    }

    /// The model's drop kinds, which the run binds to the lent app and its order (`ModelDrop::bound`).
    pub(crate) fn fns_drops(&self) -> &[ModelDrop<K>] {
        &self.fns.drops
    }

    /// What the rows show besides the app's data (a panel's look settings): handed to `row` (`RowUi::row_input`), and
    /// compared in each band row's props, so a change runs every band row and an equal one none.
    pub fn row_input<T: PartialEq + 'static>(&mut self, input: T) {
        self.inputs.row = Some(Rc::new(input));
    }

    /// What the collection component gives its rows (ui-widgets' `ListDress`: the row height and the list's other row
    /// settings): handed to `row` (`RowUi::list_input`) and compared in each band row's props as `row_input` is.
    pub fn list_input<T: PartialEq + 'static>(&mut self, input: T) {
        self.inputs.list = Some(Rc::new(input));
    }
}

/// The interaction state of a collection on the model: the lead, in cells the band rows' memos read (a lead move
/// flips the old and the new lead row alone), and the anchor of range picks, which no row reads.
pub(crate) struct ListState<K> {
    /// The lead the list's input moved. It stays where the input put it while its row is in the order, whatever the app
    /// selects (a Cmd click that leaves the active item where it is, a duplicate that makes the copy active), as the
    /// bridge's lead does. No row reads it: each band row reads its own cell of `lead_cells`.
    pub(crate) lead: State<Option<K>>,
    /// Each band row's cell of the list's own lead, by key hash: on for the row `lead` names. The placement makes the
    /// cell (a keyed cell of the rows' content node, freed when the row leaves the band) and the input writes only the
    /// cells of the old and the new lead.
    pub(crate) lead_cells: RefCell<HashMap<u64, State<bool>>>,
    /// `lead` is none, so the app's lead shows. Read only by the rows the app's lead names, after their own answer: the
    /// input's first move flips those rows and no other.
    pub(crate) follows: State<bool>,
    /// The memo of the app's lead (`ListModel::lead`): the lead while the input has moved none, or after the row it
    /// moved left the order.
    pub(crate) follow: Cell<Option<MemoCell<Option<K>>>>,
    pub(crate) anchor: RefCell<Option<K>>,
    /// The collection node's focus, which the lead shows only with, for a collection that takes focus on press.
    pub(crate) focused: Cell<Option<State<bool>>>,
    /// A key's lead out of view: a count the collection's run reads, so a request runs it once, and the key it scrolls
    /// to. `reveal_seen` is the count its last run took.
    pub(crate) reveal: State<u64>,
    pub(crate) reveal_key: RefCell<Option<K>>,
    pub(crate) reveal_seen: Cell<u64>,
    pub(crate) typing: RefCell<TypeAhead>,
    /// A plain press whose release as a click picks its row (a selected row: narrows the selection to it): its key and
    /// modifiers. A drag drops it.
    pub(crate) held: RefCell<Option<(K, Mods)>>,
    /// A second click on the rename column, whose release as a click asks the collection's run for the row's rename.
    pub(crate) rename_press: RefCell<Option<K>>,
    /// The renames asked for, counted: the collection's run reads the count, so an ask runs it once, and the key it
    /// renames. `rename_asks_seen` is the count its last run took.
    pub(crate) rename_asks: State<u64>,
    pub(crate) rename_ask: RefCell<Option<K>>,
    pub(crate) rename_asks_seen: Cell<u64>,
    /// The sweep a press on a sweepable toggle cell began, until a run takes it over or the release ends it.
    pub(crate) sweep: RefCell<Option<SweepStart<K>>>,
    /// Where the label of the row being renamed lies, row-relative (`RowUi::label`).
    pub(crate) label: Cell<Option<(Id, Rect)>>,
    /// The rename open on a band row, as the collection's last run showed its editor: the editor's end takes it at
    /// event time (`RenameWatch`).
    pub(crate) renaming: RefCell<Option<OpenRename<K>>>,
    /// The renames that ended at event time, counted: the collection's run reads the count, so an end runs it once to
    /// take the editor away. `rename_seen` is the count its last run took.
    pub(crate) rename_ended: State<u64>,
    pub(crate) rename_seen: Cell<u64>,
    /// What every band row shared at the last run (`RowCommon`): a run that builds an equal value hands its rows this
    /// one, so their props compare it by pointer, and only a change visits the whole band.
    pub(crate) band: RefCell<Option<Rc<RowCommon>>>,
    /// The keys the gestures held at the last run (`GestureKeys`): a gesture that moves visits only its old and new
    /// key's rows.
    pub(crate) gestures: RefCell<GestureKeys<K>>,
    /// The key hashes of the rows the last run placed (the band and the rows a gesture holds): a key that leaves them
    /// drops its row and its cells (`ModelRun::drop_left`).
    pub(crate) placed: RefCell<Vec<u64>>,
    /// The key hash of the row the last run placed first: only it and the row first now write their `first` cells.
    pub(crate) first: Cell<Option<u64>>,
    /// The rename editor the last run showed among the rows: the content node keeps what its build does not reach, so
    /// a run that shows no editor, or another one, drops it.
    pub(crate) editor: Cell<Option<NodeId>>,
}

impl<K: Clone + 'static> ListState<K> {
    /// The lead now, read with no tracking (the input calls, a run's own steps): the list's own, else the app's.
    pub(crate) fn lead_now(&self, store: &craft_ui_rt::Store) -> Option<K> {
        store.peek(self.lead).clone().or_else(|| self.follow.get().and_then(|follow| store.peek(follow.state()).clone()))
    }

    /// Asks the collection's next run to rename the row `key` (a double click on its name).
    pub(crate) fn ask_rename(&self, store: &mut craft_ui_rt::Store, key: K) {
        *self.rename_ask.borrow_mut() = Some(key);
        self.rename_asks.update(store, |count| *count += 1);
    }

    /// The list's input moves the lead to `key`: the old and the new lead row's cells flip, and the rows of the app's
    /// lead stop following it.
    pub(crate) fn move_lead(&self, store: &mut craft_ui_rt::Store, key: K)
    where
        K: PartialEq + std::hash::Hash,
    {
        let old = store.peek(self.lead).clone();
        if old.as_ref() == Some(&key) {
            return;
        }
        if let Some(old) = &old {
            self.own_cell(store, old, false);
        }
        self.own_cell(store, &key, true);
        self.lead.set(store, Some(key));
        self.follows.set_if_changed(store, false);
    }

    /// The row the input moved the lead to left the order: the app's lead shows again.
    pub(crate) fn drop_lead(&self, store: &mut craft_ui_rt::Store)
    where
        K: std::hash::Hash,
    {
        if let Some(old) = store.peek(self.lead).clone() {
            self.own_cell(store, &old, false);
        }
        self.lead.set(store, None);
        self.follows.set_if_changed(store, true);
    }

    /// Sets the own-lead cell of `key`'s band row, if the row has one: a row out of the band makes its cell on
    /// placement, from `lead`.
    fn own_cell(&self, store: &mut craft_ui_rt::Store, key: &K, on: bool)
    where
        K: std::hash::Hash,
    {
        let cell = self.lead_cells.borrow().get(&super::key_hash(key)).copied();
        if let Some(cell) = cell.filter(|cell| store.holds(*cell)) {
            cell.set_if_changed(store, on);
        }
    }
}

impl<K> ListModel<K> {
    /// Whether this model gives its collection the inputs `other` gives: equal keys deps and row inputs. The closures
    /// are not compared: a show that keeps the collection hands its node this model's (`refresh_kept`).
    pub(crate) fn same_inputs(&self, other: &ListModel<K>) -> bool {
        let deps = match (&self.fns.keys, &other.fns.keys) {
            (Some(a), Some(b)) => Rc::ptr_eq(&a.deps, &b.deps) || a.deps.same(&*b.deps),
            (None, None) => true,
            _ => false,
        };
        deps && self.inputs == other.inputs
    }
}

/// A kept visit of a collection on the model (its owner's show keeps it unrun): its node's model takes this show's
/// closures and handlers, which its input calls and band rows use until its next run.
pub(crate) fn refresh_kept<K: 'static>(model: &ListModel<K>, cx: &mut BuildCx<'_>, handlers: &Handlers) {
    let Some(slot) = cx.find_slot_of::<Rc<ModelShared<K>>>(cx.node(), "craft-list-model") else { return };
    let shared = Rc::clone(cx.peek_state(slot));
    *shared.fns.borrow_mut() = model.fns.clone();
    *shared.handlers.borrow_mut() = handlers.clone();
}

/// What a collection on the model keeps on its node: its closures (replaced in place at each run) and its state.
pub(crate) struct ModelShared<K> {
    pub(crate) fns: RefCell<ModelFns<K>>,
    pub(crate) state: ListState<K>,
    /// The order memo, which an input call reads as it is when the call runs.
    pub(crate) order: Cell<Option<MemoCell<Order<K>>>>,
    /// The collection's node and handlers, which its band rows report their items' outputs to (`RowUi::show`) with
    /// the reporter typed over the collection's item event.
    pub(crate) node: Cell<Option<NodeId>>,
    pub(crate) handlers: RefCell<Handlers>,
    pub(crate) typed: Cell<Option<TypedFns<K>>>,
}

/// The collection's calls typed over its key and item event, which its band rows and its rename editor reach it with.
pub(crate) struct TypedFns<K> {
    /// Reports a band row's item output (`RowUi::show`).
    pub(crate) report: ReportFn<K>,
    /// The call that reports a rename's end at event time and ends the rename.
    pub(crate) end_rename: EndRenameFn<K>,
}

impl<K> Clone for TypedFns<K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K> Copy for TypedFns<K> {}

impl<K: Clone + PartialEq + std::hash::Hash + 'static> TypedFns<K> {
    /// The calls of a collection whose items report events of type `E`.
    pub(crate) fn of<E: 'static>() -> Self {
        TypedFns { report: report_item::<K, E>, end_rename: end_rename::<K, E> }
    }
}

/// The call that ends the open rename `open` of the collection `node` as `end` says, with its state and handlers.
pub(crate) type EndRenameFn<K> = fn(&ListState<K>, Handlers, NodeId, OpenRename<K>, &RenameEnd) -> Call;

/// Counts the end in the collection's rename cell, which runs it once to take the editor away, and reports the rename
/// event the end makes to the collection's `on_event` handler with the app.
fn end_rename<K: Clone + 'static, E: 'static>(state: &ListState<K>, handlers: Handlers, node: NodeId, open: OpenRename<K>, end: &RenameEnd) -> Call {
    let (ended, event) = (state.rename_ended, super::rename::end_event::<K, E>(&open, end));
    Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
        let count = *rt.store().peek(ended);
        ended.set(rt.store_mut(), count + 1);
        if let Some(call) = event.and_then(|event| handlers.call(event, node)) {
            call(app, rt);
        }
    })
}

impl<K: Clone + 'static> RenameTarget for ModelShared<K> {
    fn end(&self, editor: NodeId, end: &RenameEnd, cx: &mut EventCx<'_>) -> bool {
        let (Some(node), Some(typed)) = (self.node.get(), self.typed.get()) else { return false };
        let open = {
            let mut held = self.state.renaming.borrow_mut();
            if held.as_ref().is_none_or(|open| open.editor != editor) {
                return false;
            }
            held.take().expect("the open rename was just checked")
        };
        let call = (typed.end_rename)(&self.state, self.handlers.borrow().clone(), node, open, end);
        cx.queue_call(call);
        // Enter and Escape give the focus back to the collection, as the run's end does; a focus loss leaves it where
        // it went.
        if end.by != RenameEndBy::Blur {
            cx.focus_node(node);
        }
        true
    }
}

/// A collection run's model: what the content step builds the band rows from and the instance picks with.
pub(crate) struct ModelRun<K> {
    /// The node's model; `None` in a measuring run, which has no node and places no row.
    pub(crate) shared: Option<Rc<ModelShared<K>>>,
    pub(crate) order: Arc<dyn RowOrder<K>>,
    place: fn(&mut Ui<'_, '_>, &dyn Any, Rect, u64, BandRow<K>),
    edge: fn(&mut BuildCx<'_>, &dyn Any, u64, EdgeDeps<K>) -> MemoCell<Option<Cursor>>,
    inputs: RowInputs,
    /// The lead as the input calls left it, for the run's own steps (the rename key, a reveal).
    pub(crate) lead: Option<K>,
    /// The key a key's lead moved out of view since the last run: the run scrolls its rows to it.
    pub(crate) reveal: Option<K>,
    /// The open rename ended at event time since the last run: the run drops its rename state, so the renamed row
    /// shows without its editor.
    pub(crate) rename_ended: bool,
    /// The row a double click on its name asked to rename since the last run.
    pub(crate) rename_ask: Option<K>,
    /// The lead shows only while the collection has focus (`CollectionProps::focus_on_press`).
    reads_focus: bool,
    /// What the band shares changed since the last run (`ModelRun::band`): every band row's props change.
    pub(crate) band_changed: bool,
    /// The keys of the rows whose gesture facts changed since the last run (`ModelRun::gestures`): the old and the new
    /// key of each gesture that moved. Only these rows' props change with the gestures.
    pub(crate) gesture_keys: Vec<K>,
}

/// The slot of a collection's node that holds its order memo.
const ORDER_SLOT: &str = "craft-list-order";

impl<K: Clone + PartialEq + std::hash::Hash + 'static> ModelRun<K> {
    /// The model of a run of the collection: on its node (`cx`) the order is a memo the node reads, so an order that
    /// changes runs the collection and an equal one nothing, and the lead follows the app's active item
    /// (`ListModel::lead`). A measuring run reads the same memo when the collection's node holds one, so its scope too
    /// runs again only when the order changes. Before the node's first run it takes the order with no read: that run
    /// follows in the same build and reads the order through its memo from then on.
    pub(crate) fn begin(model: &ListModel<K>, app: &dyn Any, reads_focus: bool, at: RunAt<'_, '_>, typed: TypedFns<K>) -> ModelRun<K> {
        let lent = model.lent.clone().expect("a collection on the model has typed setters");
        let keys = model.fns.keys.clone().expect("a collection on the model has its keys");
        let (mut lead_now, mut reveal, mut rename_ended, mut rename_ask) = (None, None, false, None);
        let (shared, order) = match at {
            RunAt::Node(cx, handlers) => {
                let lead = cx.slot("craft-list-lead", || None::<K>);
                let follows = cx.slot("craft-list-follows", || true);
                let reveal_count = cx.slot("craft-list-reveal", || 0_u64);
                let renames_ended = cx.slot("craft-list-renames-ended", || 0_u64);
                let rename_asks = cx.slot("craft-list-rename-asks", || 0_u64);
                let slot = cx.slot("craft-list-model", || {
                    let state = ListState {
                        lead,
                        lead_cells: RefCell::new(HashMap::new()),
                        follows,
                        follow: Cell::new(None),
                        anchor: RefCell::new(None),
                        focused: Cell::new(None),
                        reveal: reveal_count,
                        reveal_key: RefCell::new(None),
                        reveal_seen: Cell::new(0),
                        typing: RefCell::new(TypeAhead::new()),
                        held: RefCell::new(None),
                        rename_press: RefCell::new(None),
                        rename_asks,
                        rename_ask: RefCell::new(None),
                        rename_asks_seen: Cell::new(0),
                        sweep: RefCell::new(None),
                        label: Cell::new(None),
                        renaming: RefCell::new(None),
                        rename_ended: renames_ended,
                        rename_seen: Cell::new(0),
                        band: RefCell::new(None),
                        gestures: RefCell::new(GestureKeys::default()),
                        placed: RefCell::new(Vec::new()),
                        first: Cell::new(None),
                        editor: Cell::new(None),
                    };
                    Rc::new(ModelShared {
                        fns: RefCell::new(ModelFns::default()),
                        state,
                        order: Cell::new(None),
                        node: Cell::new(None),
                        handlers: RefCell::new(Handlers::default()),
                        typed: Cell::new(None),
                    })
                });
                let shared = Rc::clone(cx.peek_state(slot));
                *shared.fns.borrow_mut() = model.fns.clone();
                *shared.handlers.borrow_mut() = handlers.clone();
                shared.node.set(Some(cx.node()));
                shared.typed.set(Some(typed));
                // The rename editor this collection shows hands it the end of its edit at event time.
                cx.provide(RenameWatch(Rc::clone(&shared) as Rc<dyn RenameTarget>));
                // The app's lead is a memo the rows read, as the order is: the run reads neither, so a lead or a
                // document change runs no list content.
                let follow = model.fns.lead.clone().map(|lead| (lent.follow)(cx, app, shared.state.follow.get(), lead));
                shared.state.follow.set(follow);
                let node = cx.node();
                shared.state.focused.set(if reads_focus { cx.interaction_fact_cell(node, InteractFact::Focused) } else { None });
                let count = reveal_count.get(&mut *cx);
                if shared.state.reveal_seen.replace(count) != count {
                    reveal = shared.state.reveal_key.borrow_mut().take();
                }
                let ended = renames_ended.get(&mut *cx);
                rename_ended = shared.state.rename_seen.replace(ended) != ended;
                let asks = rename_asks.get(&mut *cx);
                if shared.state.rename_asks_seen.replace(asks) != asks {
                    rename_ask = shared.state.rename_ask.borrow_mut().take();
                }
                // The order memo takes this run's closure only when its deps changed: a run with equal deps (the
                // collection marked by its order, or an owner's run for other reasons) evaluates no order.
                let holder = cx.slot(ORDER_SLOT, || -> HeldOrder<K> { None });
                let held = cx.peek_state(holder).as_ref().map(|(deps, cell)| (deps.same(&*keys.deps), *cell));
                let cell = match held {
                    Some((true, cell)) => cell,
                    held => {
                        let cell = (lent.order)(cx, app, held.map(|(_, cell)| cell), keys.order);
                        holder.set(&mut *cx, Some((keys.deps, cell)));
                        cell
                    }
                };
                shared.order.set(Some(cell));
                let order = cell.get(&mut *cx).0;
                // The row the input moved the lead to left the order: the app's lead takes over, as the bridge's lead
                // moves to the host's current item.
                if cx.peek_state(lead).as_ref().is_some_and(|own| order.index_of(own).is_none()) {
                    shared.state.drop_lead(craft_ui_rt::Writes::store_mut(&mut *cx));
                }
                lead_now = shared.state.lead_now(cx.runtime().store());
                (Some(shared), order)
            }
            RunAt::Measuring(cx, node) => {
                let held = node
                    .and_then(|node| cx.find_slot_of::<HeldOrder<K>>(node, ORDER_SLOT))
                    .and_then(|slot| cx.peek_state(slot).as_ref().map(|(_, cell)| *cell));
                // A measuring run reads no order: the node's memo, peeked, or the keys taken once before the node exists.
                // An order change runs the node, whose restart path measures it again.
                match held {
                    Some(cell) => (None, cx.peek_state(cell.state()).0.clone()),
                    None => (None, craft_ui_rt::untracked(|| (keys.order)(app))),
                }
            }
        };
        ModelRun {
            shared,
            order,
            place: lent.place,
            edge: lent.edge,
            inputs: model.inputs.clone(),
            lead: lead_now,
            reveal,
            rename_ended,
            rename_ask,
            reads_focus,
            band_changed: false,
            gesture_keys: Vec::new(),
        }
    }

    /// What every band row of this run shares, compared with the last run's as one value: an equal one is the last
    /// run's, which the rows' props compare by pointer, and another one replaces it and changes every row's props
    /// (`band_changed`). The rows' inputs and whether the lead reads focus join the collection's facts here.
    pub(crate) fn band(&mut self, mut common: RowCommon) -> Rc<RowCommon> {
        common.inputs = self.inputs.clone();
        common.reads_focus = self.reads_focus;
        let shared = self.shared.as_ref().expect("band rows are placed on the collection's node");
        let mut held = shared.state.band.borrow_mut();
        match &*held {
            Some(band) if **band == common => Rc::clone(band),
            _ => {
                self.band_changed = true;
                let band = Rc::new(common);
                *held = Some(Rc::clone(&band));
                band
            }
        }
    }

    /// Takes the keys the gestures hold this run (`now`) and keeps the old and the new key of each gesture that moved
    /// since the last run (`gesture_keys`): the rows whose gesture facts changed.
    pub(crate) fn gestures(&mut self, now: GestureKeys<K>) {
        let shared = self.shared.as_ref().expect("band rows are placed on the collection's node");
        let old = std::mem::replace(&mut *shared.state.gestures.borrow_mut(), now.clone());
        self.gesture_keys.clear();
        for (old, now) in [(old.grabbed, &now.grabbed), (old.menu, &now.menu), (old.renaming, &now.renaming), (old.keyed, &now.keyed)] {
            if old.as_ref() != now.as_ref() {
                self.gesture_keys.extend(old);
                self.gesture_keys.extend(now.clone());
            }
        }
    }

    /// Whether the band row `key`'s props may differ from its last placement's by what this run knows: the band
    /// changed, or a gesture moved to or from the row. An entering row has no last placement.
    pub(crate) fn names(&self, key: &K) -> bool {
        self.band_changed || self.gesture_keys.contains(key)
    }

    /// The sweep a press on a toggle cell began at event time, for the run that takes its drag.
    pub(crate) fn take_sweep(&self) -> Option<SweepStart<K>> {
        self.shared.as_ref()?.state.sweep.borrow_mut().take()
    }

    /// Where the rename editor of the band row `item` at `row` goes: the label its row closure told (`RowUi::label`),
    /// else the whole row.
    pub(crate) fn label(&self, item: Id, row: Rect) -> Rect {
        let label = self.shared.as_ref().and_then(|shared| shared.state.label.get()).filter(|(held, _)| *held == item);
        label.map_or(row, |(_, label)| label.translate(row.min.to_vec2()))
    }

    /// Places the band row `key` at `place.rect` as a view keyed by `key`. Its props hold its key and item, what every
    /// band row shares (`common`, one value per run), its gesture facts and the handles of its cells, so an insertion,
    /// a deletion or a move changes no kept row's props. Its facts of the order and its paint flags are keyed cells of
    /// the rows' content node, written here only when they differ: a change of its order facts runs the row, which
    /// reads them, and a flip of a paint flag repaints it and runs nothing. Its `first` cell is written only with
    /// `first` (the rows entering or leaving the first place). On a collection with an edge press (`above` is `Some`)
    /// its cursor memo is a keyed cell too, whose deps are the key of the row above the edge line at the row's top
    /// (`None` at the top or where the line is none): a line that appears, moves or goes changes the memo's value,
    /// which the row's paint reads, and leaves its props equal.
    ///
    /// The view is shown when it enters, its props may differ (`named`), its room or env moved or a cell write marked
    /// it; else it is left unreached, kept where the content's layout places it by its index. Returns the row's node
    /// and whether it was shown.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn place_row(
        &self,
        ui: &mut Ui<'_, '_>,
        app: &dyn Any,
        (key, hash): (K, u64),
        place: RowPlace,
        common: &Rc<RowCommon>,
        above: Option<Option<K>>,
        (named, first): (bool, Option<bool>),
    ) -> (Option<craft_ui_rt::NodeId>, bool) {
        let shared = self.shared.as_ref().expect("band rows are placed on the collection's node");
        let cx = ui.build_cx();
        let RowPlace { item, rect, gesture, order, paint } = place;
        let order = cx.keyed_value(("craft-list-order", hash), order);
        let paint = cx.keyed_value(("craft-list-paint", hash), paint);
        let first = first.map(|first| cx.keyed_value(("craft-list-first", hash), first));
        let edge = above.map(|above| (self.edge)(cx, app, hash, EdgeDeps { above, shared: Rc::clone(shared) }));
        // Decided after the writes: a row they marked runs in this build, as it is reached.
        let kept = if named { None } else { ui.kept_view_at(hash, rect.size()) };
        if kept.is_some() {
            return (kept, false);
        }
        let cx = ui.build_cx();
        let first = first.unwrap_or_else(|| cx.keyed_state(("craft-list-first", hash), || false));
        let own = cx.peek_state(shared.state.lead).as_ref() == Some(&key);
        let lead = cx.keyed_state(("craft-list-lead", hash), || own);
        shared.state.lead_cells.borrow_mut().insert(hash, lead);
        let row = BandRow { key, item, common: Rc::clone(common), gesture, order, paint, first, lead, edge, shared: Rc::clone(shared) };
        (self.place)(ui, app, rect, hash, row);
        (ui.view_at_node(hash), true)
    }

    /// Ends a placement whose rows are `placed` (key hashes): a key the last run placed and this one does not drops its
    /// row's view and its keyed cells, and leaves `lead_cells` and the row facts (`forget`, by the row's item id).
    /// The rename editor this run showed (`editor`) replaces the last run's, which goes.
    pub(crate) fn drop_left(
        &self,
        ui: &mut Ui<'_, '_>,
        (placed, first, editor): (Vec<u64>, Option<u64>, Option<NodeId>),
        mut forget: impl FnMut(u64),
    ) {
        let shared = self.shared.as_ref().expect("band rows are placed on the collection's node");
        shared.state.first.set(first);
        if let Some(old) = shared.state.editor.replace(editor).filter(|old| Some(*old) != editor) {
            ui.build_cx().drop_child(old);
        }
        let old = std::mem::replace(&mut *shared.state.placed.borrow_mut(), placed);
        let now = shared.state.placed.borrow();
        for hash in old.into_iter().filter(|hash| !now.contains(hash)) {
            ui.drop_view_at(hash);
            let cx = ui.build_cx();
            cx.drop_keyed::<OrderFacts>(("craft-list-order", hash));
            cx.drop_keyed::<Flags>(("craft-list-paint", hash));
            cx.drop_keyed::<bool>(("craft-list-first", hash));
            cx.drop_keyed::<bool>(("craft-list-lead", hash));
            cx.drop_keyed::<MemoCell<Option<Cursor>>>(("craft-list-edge", hash));
            shared.state.lead_cells.borrow_mut().remove(&hash);
            forget(hash);
        }
    }

    /// The key hash of the row the last run placed first.
    pub(crate) fn first_placed(&self) -> Option<u64> {
        self.shared.as_ref()?.state.first.get()
    }
}

/// What the collection's placement knows of one band row besides its key: its item id and rect, its gesture facts,
/// its facts of the order and its paint flags.
pub(crate) struct RowPlace {
    pub(crate) item: Id,
    pub(crate) rect: Rect,
    pub(crate) gesture: RowGesture,
    pub(crate) order: OrderFacts,
    /// `STRIPED` and `UNDIVIDED` as the row's place among the rows gives them (`ItemsHooks::paint_flags`).
    pub(crate) paint: Flags,
}

/// The keys the collection's gestures hold in a run: the grabbed row, the row whose menu is open, the renamed row and
/// the row the activation key activated.
#[derive(Clone, PartialEq)]
pub(crate) struct GestureKeys<K> {
    pub(crate) grabbed: Option<K>,
    pub(crate) menu: Option<K>,
    pub(crate) renaming: Option<K>,
    pub(crate) keyed: Option<K>,
}

impl<K> Default for GestureKeys<K> {
    fn default() -> Self {
        GestureKeys { grabbed: None, menu: None, renaming: None, keyed: None }
    }
}

/// A band row's gesture facts, in its props: a gesture that moves changes the props of its old and new key's rows
/// alone (`ModelRun::gesture_keys`).
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct RowGesture {
    pub(crate) dragging: bool,
    pub(crate) menu_open: bool,
    pub(crate) renaming: bool,
    pub(crate) activated_by_key: bool,
}

/// A band row's facts of its place in the order, in a keyed cell of the rows' content node that the row's run reads:
/// the collection writes it only when they differ, so an order change runs only the rows whose facts changed.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct OrderFacts {
    /// The collection's current item (`CollectionProps::current`).
    pub(crate) current: bool,
    /// A tree row whose children show.
    pub(crate) open: bool,
    pub(crate) sub_row: Option<usize>,
    /// The depth its indent shows (`DisplayOrder::paint_depth`).
    pub(crate) depth: usize,
    pub(crate) has_children: bool,
    /// A section row: no toggle cells.
    pub(crate) section: bool,
    /// The row is enabled (`DisplayOrder::enabled`); the collection's own state is the band's (`RowCommon::enabled`).
    pub(crate) enabled: bool,
}

/// What every band row of a collection's run shares, built once per run and compared with the last run's as one value
/// (`ModelRun::band`): the collection's toggle columns and their keys, its columns' alignments and cell spans, the
/// access node of each toggle column's cells as the header names them, whether it is enabled and striped, the rows'
/// inputs and whether the lead reads focus. A band row builds its item facts and cells from it when it runs.
#[derive(PartialEq)]
pub(crate) struct RowCommon {
    /// The collection, which serves the toggle cells' access requests.
    pub(crate) owner: Id,
    pub(crate) toggles: Vec<ColumnKey>,
    pub(crate) toggle_keys: Vec<(ColumnKey, craft_keymap::Chord)>,
    pub(crate) aligns: Vec<(ColumnKey, ColumnAlign, bool)>,
    pub(crate) toggle_cells: Vec<ToggleCell>,
    /// Each column's cell across a row, from the row's left edge: a row's cells are these spans at its height.
    pub(crate) cells: Vec<(ColumnKey, Rangef)>,
    /// The collection is enabled: a row's toggle cells take presses when the row is enabled too.
    pub(crate) enabled: bool,
    /// The list is striped: its rows read `STRIPED` as a paint fact.
    pub(crate) striped: bool,
    pub(crate) inputs: RowInputs,
    pub(crate) reads_focus: bool,
}

/// The access node of a toggle column's cells, as the column's header names it.
#[derive(PartialEq)]
pub(crate) struct ToggleCell {
    pub(crate) column: ColumnKey,
    pub(crate) role: Role,
    pub(crate) name: String,
    pub(crate) shortcut: Option<String>,
}

impl RowCommon {
    /// The access nodes of the toggle cells of the row `key`, served by the collection: a band row is a node of its
    /// own, so it reports them under its cells (`Access::adopt`). `open`: the row's cells take presses.
    fn toggle_nodes<K: std::hash::Hash>(&self, key: &K, open: bool) -> Vec<(ColumnKey, SubNode)> {
        self.toggle_cells
            .iter()
            .filter(|cell| self.cells.iter().any(|(held, _)| *held == cell.column))
            .map(|cell| {
                let part = super::TOGGLE_CELL.at(super::key_hash(&(key, &cell.column)));
                let mut node = SubNode::new(part, cell.role);
                node.name = Name::Text(cell.name.clone());
                node.disabled = !open;
                if let Some(shortcut) = &cell.shortcut {
                    node.shortcut(shortcut.clone());
                }
                node.served_by(self.owner, part);
                (cell.column.clone(), node)
            })
            .collect()
    }

    /// The cells of a row at `rect`.
    fn cells_at(&self, rect: Rect) -> Vec<(ColumnKey, Rect)> {
        self.cells
            .iter()
            .map(|(column, span)| {
                (column.clone(), Rect::from_x_y_ranges(Rangef::new(span.min + rect.left(), span.max + rect.left()), rect.y_range()))
            })
            .collect()
    }
}

fn place_row<A: 'static, K: Clone + PartialEq + std::hash::Hash + 'static>(
    ui: &mut Ui<'_, '_>,
    app: &dyn Any,
    rect: Rect,
    hash: u64,
    row: BandRow<K>,
) {
    ui.view_at(rect, hash, lent::<A>(app), Typed::<A, K> { row, app: PhantomData });
}

fn lead_memo<A: 'static, K: Clone + PartialEq + 'static>(
    cx: &mut BuildCx<'_>,
    app: &dyn Any,
    held: Option<MemoCell<Option<K>>>,
    lead: LeadFn<K>,
) -> MemoCell<Option<K>> {
    let evaluate = move |app: &A, mcx: &mut craft_ui_rt::MemoCx<'_>| lead(app, &mut Reader::tracking(mcx));
    match held {
        Some(cell) => {
            cx.rememo(cell, lent::<A>(app), evaluate);
            cell
        }
        None => cx.memo_cell(lent::<A>(app), evaluate),
    }
}

fn order_memo<A: 'static, K: 'static>(cx: &mut BuildCx<'_>, app: &dyn Any, held: Option<MemoCell<Order<K>>>, keys: OrderFn<K>) -> MemoCell<Order<K>> {
    let evaluate = move |app: &A, _: &mut craft_ui_rt::MemoCx<'_>| Order(keys(app));
    match held {
        Some(cell) => {
            cx.rememo(cell, lent::<A>(app), evaluate);
            cell
        }
        None => cx.memo_cell(lent::<A>(app), evaluate),
    }
}

/// The cursor memo of the band row `hash`: a keyed memo of the rows' content node, given the key of the row above its
/// top edge line at each placement. A new key above evaluates it then, and the row's paint, which reads it, repaints
/// only when the cursor changed.
fn edge_memo<A: 'static, K: Clone + PartialEq + 'static>(
    cx: &mut BuildCx<'_>,
    app: &dyn Any,
    hash: u64,
    deps: EdgeDeps<K>,
) -> MemoCell<Option<Cursor>> {
    cx.keyed_memo(("craft-list-edge", hash), lent::<A>(app), deps, |deps: &EdgeDeps<K>| {
        let deps = deps.clone();
        move |app: &A, _: &mut craft_ui_rt::MemoCx<'_>| deps.read(app)
    })
}

/// A band row's props: what the collection hands it besides the app's data. Its selected and lead facts and its toggle
/// cells' state are not among them: the row's memos read them, so a pick repaints only the rows that flip and a toggle
/// write restarts only the rows whose cells flip. Nor are its facts of the order or its paint flags: they are cells the
/// row reads (`OrderFacts`, `STRIPED` and `UNDIVIDED`), so an order change leaves every kept row's props equal.
pub(crate) struct BandRow<K> {
    key: K,
    item: Id,
    /// What every band row shares, one value per run (`ModelRun::band`).
    common: Rc<RowCommon>,
    gesture: RowGesture,
    /// The row's facts of the order, which its run reads.
    order: State<OrderFacts>,
    /// The row's `STRIPED` and `UNDIVIDED` flags, which its paint reads as paint facts.
    paint: State<Flags>,
    /// Whether the row is the collection's first, read on demand by the run ([`RowUi::first`]): a change runs only the
    /// rows that read it.
    first: State<bool>,
    /// The row's cell of the list's own lead (`ListState::lead_cells`).
    lead: State<bool>,
    /// The row's cursor memo, on a collection with an edge press: the cursor of the edge line at the row's top, `None`
    /// where none lies there. The row declares that line's band with the memo as its live cursor.
    edge: Option<MemoCell<Option<Cursor>>>,
    shared: Rc<ModelShared<K>>,
}

impl<K: PartialEq> PartialEq for BandRow<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.item == other.item
            && (Rc::ptr_eq(&self.common, &other.common) || self.common == other.common)
            && self.gesture == other.gesture
            && self.order == other.order
            && self.paint == other.paint
            && self.first == other.first
            && self.lead == other.lead
            && self.edge.map(MemoCell::state) == other.edge.map(MemoCell::state)
            && Rc::ptr_eq(&self.shared, &other.shared)
    }
}

impl<K> BandRow<K> {
    /// The toggle columns whose cells in this row its toggle memo reads: none for a section row.
    fn toggles(&self, section: bool) -> &[ColumnKey] {
        if section { &[] } else { &self.common.toggles }
    }
}

/// The selected and lead facts of a band row: the value of its selection memo.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct RowSel {
    selected: bool,
    lead: bool,
}

/// What a band row's selection memo depends on besides the app: its key, its own-lead cell and its collection's state.
/// The memo reads only what `selected` reads (memos of the showing view, as a panel's selection), the row's own-lead
/// cell, and, while the row is not the list's own lead, what `row_lead` reads for the row (else the app's lead memo);
/// the list's `follows` cell and focus only while the row leads. So a document write that leaves those equal
/// evaluates it not at all, and a lead move evaluates the rows it flips.
struct SelDeps<K> {
    key: K,
    item: Id,
    lead: State<bool>,
    shared: Rc<ModelShared<K>>,
    reads_focus: bool,
}

impl<K: Clone> Clone for SelDeps<K> {
    fn clone(&self) -> Self {
        SelDeps { key: self.key.clone(), item: self.item, lead: self.lead, shared: Rc::clone(&self.shared), reads_focus: self.reads_focus }
    }
}

impl<K: PartialEq> PartialEq for SelDeps<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.item == other.item
            && self.lead == other.lead
            && Rc::ptr_eq(&self.shared, &other.shared)
            && self.reads_focus == other.reads_focus
    }
}

impl<K: Clone + PartialEq + 'static> SelDeps<K> {
    fn read(&self, app: &dyn Any, reader: &mut Reader<'_>) -> RowSel {
        #[cfg(feature = "testing")]
        super::measure::counts::count(&super::measure::counts::ROW_SELECTIONS, self.item);
        let (selected, row_lead) = {
            let fns = self.shared.fns.borrow();
            (fns.selected.clone(), fns.row_lead.clone())
        };
        let selected = selected.is_some_and(|selected| selected(app, &self.key, reader));
        let state = &self.shared.state;
        // The list's own lead, else the app's while the list has none: the app's lead is asked of this row first, so
        // only the rows it names read `follows`.
        let own = reader.with_state(self.lead, |on| *on);
        let lead = own || {
            let app_lead = match row_lead {
                Some(row_lead) => row_lead(app, &self.key, reader),
                None => state.follow.get().is_some_and(|follow| reader.with_state(follow.state(), |lead| lead.as_ref() == Some(&self.key))),
            };
            app_lead && reader.with_state(state.follows, |follows| *follows)
        };
        // A collection that takes focus on press shows its lead only while it has focus; one that never takes it (a
        // popup list: the host forwards its keys) shows it always. Only a lead row reads the focus.
        let lead = lead && (!self.reads_focus || state.focused.get().is_some_and(|focused| reader.with_state(focused, |on| *on)));
        RowSel { selected, lead }
    }
}

/// What a band row's toggle memo depends on besides the app: its key, the collection's toggle columns (none for a
/// section row), and its collection's state.
struct ToggleDeps<K> {
    key: K,
    common: Rc<RowCommon>,
    section: bool,
    shared: Rc<ModelShared<K>>,
}

impl<K: Clone> Clone for ToggleDeps<K> {
    fn clone(&self) -> Self {
        ToggleDeps { key: self.key.clone(), common: Rc::clone(&self.common), section: self.section, shared: Rc::clone(&self.shared) }
    }
}

impl<K: PartialEq> PartialEq for ToggleDeps<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.section == other.section
            && (Rc::ptr_eq(&self.common, &other.common) || self.common.toggles == other.common.toggles)
            && Rc::ptr_eq(&self.shared, &other.shared)
    }
}

impl<K: Clone + PartialEq + 'static> ToggleDeps<K> {
    /// Each toggle column's cell in the row, as `(on, open)`.
    fn read(&self, app: &dyn Any) -> Vec<(bool, bool)> {
        if self.section {
            return Vec::new();
        }
        let fns = self.shared.fns.borrow();
        self.common
            .toggles
            .iter()
            .map(|column| {
                let on = fns.toggled.as_ref().is_some_and(|toggled| toggled(app, &self.key, column));
                let open = fns.toggle_enabled.as_ref().is_none_or(|enabled| enabled(app, &self.key, column));
                (on, open)
            })
            .collect()
    }
}

/// What a band row's cursor memo depends on besides the app: the key of the row above its top edge line (`None` at the
/// top or where the line is none) and its collection's model, whose rule gives the cursor.
pub(crate) struct EdgeDeps<K> {
    above: Option<K>,
    shared: Rc<ModelShared<K>>,
}

impl<K: Clone> Clone for EdgeDeps<K> {
    fn clone(&self) -> Self {
        EdgeDeps { above: self.above.clone(), shared: Rc::clone(&self.shared) }
    }
}

impl<K: PartialEq> PartialEq for EdgeDeps<K> {
    fn eq(&self, other: &Self) -> bool {
        self.above == other.above && Rc::ptr_eq(&self.shared, &other.shared)
    }
}

impl<K> EdgeDeps<K> {
    /// The cursor of the line above the row: the rule's cursor for the row above, `None` without a line or where the
    /// rule gives none.
    fn read(&self, app: &dyn Any) -> Option<Cursor> {
        let above = self.above.as_ref()?;
        #[cfg(feature = "testing")]
        super::measure::counts::count_edge_cursor();
        let cursor = Rc::clone(&self.shared.fns.borrow().edge.as_ref()?.cursor);
        cursor(app, above)
    }
}

/// A band row typed over the lent app.
struct Typed<A, K> {
    row: BandRow<K>,
    app: PhantomData<fn(&A)>,
}

impl<A, K: PartialEq> PartialEq for Typed<A, K> {
    fn eq(&self, other: &Self) -> bool {
        self.row == other.row
    }
}

impl<A: 'static, K: Clone + PartialEq + std::hash::Hash + 'static> View<A> for Typed<A, K> {
    fn body(&self, app: &A, ui: &mut Ui) {
        let row = &self.row;
        // The row's facts of the order, read by the run: an order change runs the rows whose facts it changed.
        let order = ui.get(row.order);
        let common = &row.common;
        // Two memos: a pick flips the selection memo of the rows it changes, and a document write evaluates only the
        // toggle memos, whose cells read the document. The run does not read the selection memo: the row's paint reads
        // its selected and lead facts, so a pick repaints the rows that flip and runs none (contract-rt 8).
        let deps = SelDeps { key: row.key.clone(), item: row.item, lead: row.lead, shared: Rc::clone(&row.shared), reads_focus: common.reads_focus };
        let selection = ui.memo_cell(app, deps, |app: &A, deps: &SelDeps<K>, reader: &mut Reader<'_>| deps.read(app, reader));
        let deps = ToggleDeps { key: row.key.clone(), common: Rc::clone(common), section: order.section, shared: Rc::clone(&row.shared) };
        let toggles = ui.memo(app, deps, |app: &A, deps: &ToggleDeps<K>, _: &mut Reader<'_>| deps.read(app));
        // The cursor memo is the collection's, given the key above at placement: the row's paint reads it, the run
        // only hands it on, so a line that appears or goes above the row repaints it and runs nothing.
        let edge = row.edge.and_then(|cell| {
            let mods = row.shared.fns.borrow().edge.as_ref()?.mods;
            Some(EdgeBand { cursor: LiveCursor::project(cell.state(), Clone::clone), mods })
        });
        let mut flags = Flags::empty();
        flags.set(Flags::EXPANDED, order.open);
        flags.set(Flags::CURRENT, order.current);
        flags.set(Flags::DRAGGING, row.gesture.dragging);
        let mut facts = ItemFacts {
            item: row.item,
            flags,
            columns: common.cells.iter().map(|(column, _)| column.clone()).collect(),
            toggles: common.toggles.clone(),
            toggle_keys: common.toggle_keys.clone(),
            closed_toggles: if order.section { common.toggles.clone() } else { Vec::new() },
            aligns: common.aligns.clone(),
            menu_open: row.gesture.menu_open,
            toggle_nodes: common.toggle_nodes(&row.key, common.enabled && order.enabled && !order.section),
            paint_flags: Vec::new(),
            edge,
        };
        let cell = selection.0.state();
        facts.paint_flags = vec![
            (Flags::SELECTED, PaintFact::project(cell, 0, |sel: &RowSel| sel.selected)),
            (Flags::LEAD, PaintFact::project(cell, 1, |sel: &RowSel| sel.lead)),
            (Flags::UNDIVIDED, PaintFact::project(row.paint, 0, |flags: &Flags| flags.contains(Flags::UNDIVIDED))),
        ];
        if common.striped {
            facts.paint_flags.push((Flags::STRIPED, PaintFact::project(row.paint, 1, |flags: &Flags| flags.contains(Flags::STRIPED))));
        }
        for (column, &(on, open)) in row.toggles(order.section).iter().zip(&toggles) {
            if !open {
                facts.closed_toggles.push(column.clone());
            }
            if let Some((_, node)) = facts.toggle_nodes.iter_mut().find(|(held, _)| held == column) {
                node.flags.set(Flags::CHECKED, on);
                node.disabled |= !open;
            }
        }
        if let Some(rows) = ui.build_cx().provided::<crate::contract::rt::items::RowFacts>() {
            rows.give(row.item, Arc::new(facts));
        }
        let rect = ui.flow.region;
        let state = RowState {
            dragging: row.gesture.dragging,
            renaming: row.gesture.renaming,
            menu_open: row.gesture.menu_open,
            activated_by_key: row.gesture.activated_by_key,
            current: order.current,
            open: order.open,
            sub_row: order.sub_row,
            ..RowState::default()
        };
        let show = row.shared.fns.borrow().row.clone().expect("a collection on the model has its row closure");
        let (list_input, row_input) = (common.inputs.list.as_deref().map(RowInput::as_any), common.inputs.row.as_deref().map(RowInput::as_any));
        let mut row_ui = RowUi {
            key: &row.key,
            state,
            rect,
            cells: common.cells_at(rect),
            depth: order.depth,
            has_children: order.has_children,
            first: row.first,
            item: row.item,
            list_input,
            row_input,
            shared: &row.shared,
            selection,
            ui,
        };
        show(app, &mut row_ui);
    }
}
