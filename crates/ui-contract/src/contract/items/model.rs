//! A collection on the model (api-redesign 2.4): the keys, the `selected` test and the `row` closure read the app the
//! host lends. The collection's run reads its key order through a memo; each band row is a view keyed by its key,
//! whose memo of its selected and lead facts restarts it alone when they flip; a press picks at event time with
//! `selected` and calls the collection's `on_event` handler with the app.

use std::any::Any;
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{ColumnKey, DisplayOrder, ItemLayout, ItemSource, ScrollPos, SelectionChange};
use craft_keymap::Mods;
use craft_tracked::Tracked;
use craft_ui_rt::{BuildCx, MemoCell, Pos2, Rect, Vec2};

use crate::contract::collection::{CollectionEvent, LeadSource, RowState, SelectMode};
use crate::contract::{Handlers, Props, Show, Ui, View};
use crate::primitives::Id;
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
    item: Id,
    input: Option<&'u dyn Any>,
    ui: &'u mut Ui<'a, 'c>,
}

impl<'a, 'c, K> RowUi<'_, 'a, 'c, K> {
    /// The row's key.
    pub fn key(&self) -> &K {
        self.key
    }

    /// The row's state: selected, lead and the collection's other facts.
    pub fn state(&self) -> &RowState {
        &self.state
    }

    /// The row's rect, in the rows' content coordinates.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The row's cells in the collection's columns.
    pub fn cells(&self) -> &[(ColumnKey, Rect)] {
        &self.cells
    }

    /// The row's nesting depth in a tree.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// The collection's row input (`ListModel::row_input`) as `T`; `None` without one or of another type.
    pub fn input<T: 'static>(&self) -> Option<&T> {
        self.input.and_then(|input| input.downcast_ref::<T>())
    }

    /// The `Ui` of the row's view.
    pub fn ui(&mut self) -> &mut Ui<'a, 'c> {
        self.ui
    }

    /// Shows `item` as the row: at the row's rect, with the row's id, so it reads the facts the collection gives it.
    pub fn show<I: crate::contract::Component + Props + Show>(&mut self, item: I) -> I::Output {
        Props::id(item, self.item).show_at(self.ui, self.rect)
    }
}

/// A row input compared by value (`ListModel::row_input`).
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

type KeysFn<K> = Rc<dyn Fn(&dyn Any) -> Arc<dyn RowOrder<K>>>;
type SelectedFn<K> = Rc<dyn Fn(&dyn Any, &K) -> bool>;
type RowFn<K> = Rc<dyn for<'u, 'a, 'c> Fn(&dyn Any, &mut RowUi<'u, 'a, 'c, K>)>;
type LeadFn<K> = Rc<dyn Fn(&dyn Any) -> Option<K>>;

/// The closures of a collection on the model, over the app behind `dyn Any`; the typed setters check the app's type.
pub(crate) struct ModelFns<K> {
    pub(crate) keys: Option<KeysFn<K>>,
    pub(crate) selected: Option<SelectedFn<K>>,
    pub(crate) row: Option<RowFn<K>>,
    pub(crate) lead: Option<LeadFn<K>>,
}

impl<K> Clone for ModelFns<K> {
    fn clone(&self) -> Self {
        ModelFns { keys: self.keys.clone(), selected: self.selected.clone(), row: self.row.clone(), lead: self.lead.clone() }
    }
}

impl<K> Default for ModelFns<K> {
    fn default() -> Self {
        ModelFns { keys: None, selected: None, row: None, lead: None }
    }
}

/// The app's type, as the typed setters saw it: the row views and the order memo are typed over it.
struct Lent<K> {
    place: fn(&mut Ui<'_, '_>, &dyn Any, Rect, u64, BandRow<K>),
    order: fn(&mut BuildCx<'_>, &dyn Any, Option<MemoCell<Order<K>>>, KeysFn<K>) -> MemoCell<Order<K>>,
}

impl<K> Clone for Lent<K> {
    fn clone(&self) -> Self {
        Lent { place: self.place, order: self.order }
    }
}

/// A collection's model: the closures its typed setters store (`keys`, `selected`, `row`, `lead`) and its row input.
/// The `on_event` handler is the component's (`Handlers`, for `CollectionEvent`).
pub struct ListModel<K> {
    fns: ModelFns<K>,
    input: Option<Rc<dyn RowInput>>,
    lent: Option<Lent<K>>,
}

impl<K> Default for ListModel<K> {
    fn default() -> Self {
        ListModel { fns: ModelFns::default(), input: None, lent: None }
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

impl<K: Clone + PartialEq + std::hash::Hash + 'static> ListModel<K> {
    fn lend<A: 'static>(&mut self) {
        self.lent = Some(Lent { place: place_row::<A, K>, order: order_memo::<A, K> });
    }

    /// The rows' keys in display order (an `ItemSource`, compared by value): the collection reconciles its rows when
    /// the order changes.
    pub fn keys<A: 'static, O: ItemSource<K> + PartialEq + 'static>(&mut self, keys: impl Fn(&A) -> Arc<O> + 'static) {
        self.lend::<A>();
        self.fns.keys = Some(Rc::new(move |app: &dyn Any| -> Arc<dyn RowOrder<K>> { keys(lent::<A>(app)) }));
    }

    /// Whether the row of a key is selected: read by each band row, and at a press to resolve the pick.
    pub fn selected<A: 'static>(&mut self, selected: impl Fn(&A, &K) -> bool + 'static) {
        self.lend::<A>();
        self.fns.selected = Some(Rc::new(move |app: &dyn Any, key: &K| selected(lent::<A>(app), key)));
    }

    /// Shows a band row: called when the row is new, its selected or lead fact flips, or a value it read changed.
    pub fn row<A: 'static>(&mut self, row: impl for<'u, 'a, 'c> Fn(&A, &mut RowUi<'u, 'a, 'c, K>) + 'static) {
        self.lend::<A>();
        self.fns.row = Some(Rc::new(move |app: &dyn Any, ui: &mut RowUi<'_, '_, '_, K>| row(lent::<A>(app), ui)));
    }

    /// The app's active item, which the collection's lead follows (Layers' active layer).
    pub fn lead<A: 'static>(&mut self, lead: impl Fn(&A) -> Option<K> + 'static) {
        self.lend::<A>();
        self.fns.lead = Some(Rc::new(move |app: &dyn Any| lead(lent::<A>(app))));
    }

    /// What the rows show besides the app's data (a panel's look settings): handed to `row`, and compared in each band
    /// row's props, so a change runs every band row and an equal one none.
    pub fn row_input<T: PartialEq + 'static>(&mut self, input: T) {
        self.input = Some(Rc::new(input));
    }
}

/// The interaction state of a collection on the model, which the band rows read through their memo: the lead (shown
/// only while the collection shows its lead) and the anchor of range picks.
pub(crate) struct ListState<K> {
    /// The lead's key hash: what a band row's memo compares its own key's hash with.
    lead: Tracked<Option<u64>>,
    /// The lead as last written, read untracked.
    lead_now: Option<K>,
    shows_lead: Tracked<bool>,
    shows_now: bool,
    pub(crate) anchor: Option<K>,
}

impl<K: Clone + PartialEq + std::hash::Hash> ListState<K> {
    pub(crate) fn lead_now(&self) -> Option<&K> {
        self.lead_now.as_ref()
    }

    pub(crate) fn set_lead(&mut self, lead: Option<K>) {
        if self.lead_now != lead {
            *self.lead = lead.as_ref().map(super::key_hash);
            self.lead_now = lead;
        }
    }

    pub(crate) fn set_shows_lead(&mut self, shows: bool) {
        if self.shows_now != shows {
            self.shows_now = shows;
            *self.shows_lead = shows;
        }
    }
}

/// What a collection on the model keeps on its node: its closures (replaced in place at each run) and its state.
pub(crate) struct ModelShared<K> {
    pub(crate) fns: RefCell<ModelFns<K>>,
    pub(crate) state: RefCell<ListState<K>>,
}

impl<K> ModelShared<K> {
    fn new() -> Self {
        let state = ListState { lead: Tracked::new(None), lead_now: None, shows_lead: Tracked::new(false), shows_now: false, anchor: None };
        ModelShared { fns: RefCell::new(ModelFns::default()), state: RefCell::new(state) }
    }
}

/// A collection run's model: what the content step builds the band rows from and the instance picks with.
pub(crate) struct ModelRun<K> {
    pub(crate) shared: Rc<ModelShared<K>>,
    pub(crate) order: Arc<dyn RowOrder<K>>,
    place: fn(&mut Ui<'_, '_>, &dyn Any, Rect, u64, BandRow<K>),
    input: Option<Rc<dyn RowInput>>,
}

impl<K: Clone + PartialEq + std::hash::Hash + 'static> ModelRun<K> {
    /// The model of a run of the collection: on its node (`cx`) the order is a memo the node reads, so an order that
    /// changes runs the collection and an equal one nothing; a measuring run (no node) takes the order now.
    pub(crate) fn begin(model: &ListModel<K>, app: &dyn Any, cx: Option<&mut BuildCx<'_>>) -> ModelRun<K> {
        let lent = model.lent.clone().expect("a collection on the model has typed setters");
        let keys = model.fns.keys.clone().expect("a collection on the model has its keys");
        let (shared, order) = match cx {
            Some(cx) => {
                let slot = cx.slot("craft-list-model", || Rc::new(ModelShared::<K>::new()));
                let shared = Rc::clone(cx.peek_state(slot));
                *shared.fns.borrow_mut() = model.fns.clone();
                let holder = cx.slot("craft-list-order", || None::<MemoCell<Order<K>>>);
                let held = *cx.peek_state(holder);
                let cell = (lent.order)(cx, app, held, keys);
                if held.is_none() {
                    holder.set(&mut *cx, Some(cell));
                }
                (shared, cell.get(&mut *cx).0)
            }
            None => (Rc::new(ModelShared::new()), keys(app)),
        };
        ModelRun { shared, order, place: lent.place, input: model.input.clone() }
    }

    /// The lead the app's active item gives (`ListModel::lead`), else the collection's own.
    pub(crate) fn follow_lead(&self, app: &dyn Any) {
        let lead = self.shared.fns.borrow().lead.clone();
        if let Some(lead) = lead {
            self.shared.state.borrow_mut().set_lead(lead(app));
        }
    }

    /// Shows the band row `key` at `rect` as a view keyed by `key`: kept, it moves without a run.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn place_row(
        &self,
        ui: &mut Ui<'_, '_>,
        app: &dyn Any,
        (key, hash, item): (K, u64, Id),
        rect: Rect,
        mut base: ItemFacts,
        state: RowState,
        cells: &[(ColumnKey, Rect)],
        depth: usize,
    ) {
        base.flags.remove(Flags::SELECTED | Flags::LEAD);
        let cells = cells.iter().map(|(column, cell)| (column.clone(), cell.translate(-rect.min.to_vec2()))).collect();
        let row = BandRow {
            key,
            item,
            base: Arc::new(base),
            state: RowState { selected: false, lead: false, ..state },
            cells: Arc::new(cells),
            depth,
            shared: Rc::clone(&self.shared),
            input: self.input.clone(),
        };
        (self.place)(ui, app, rect, hash, row);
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

fn order_memo<A: 'static, K: 'static>(cx: &mut BuildCx<'_>, app: &dyn Any, held: Option<MemoCell<Order<K>>>, keys: KeysFn<K>) -> MemoCell<Order<K>> {
    let evaluate = move |app: &A, _: &mut craft_ui_rt::MemoCx<'_>| Order(keys(app));
    match held {
        Some(cell) => {
            cx.rememo(cell, lent::<A>(app), evaluate);
            cell
        }
        None => cx.memo_cell(lent::<A>(app), evaluate),
    }
}

/// A band row's props: what the collection hands it besides the app's data. Its selected and lead facts are not among
/// them: the row's memo reads them, so a pick restarts only the rows that flip.
pub(crate) struct BandRow<K> {
    key: K,
    item: Id,
    /// The row's facts without `SELECTED` and `LEAD`.
    base: Arc<ItemFacts>,
    /// The row's state without `selected` and `lead`.
    state: RowState,
    /// The row's cells relative to its rect, so a row that moves keeps equal props.
    cells: Arc<Vec<(ColumnKey, Rect)>>,
    depth: usize,
    shared: Rc<ModelShared<K>>,
    input: Option<Rc<dyn RowInput>>,
}

impl<K: PartialEq> PartialEq for BandRow<K> {
    fn eq(&self, other: &Self) -> bool {
        let input = match (&self.input, &other.input) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a.same(&**b),
            (None, None) => true,
            _ => false,
        };
        self.key == other.key
            && self.item == other.item
            && self.base == other.base
            && self.state == other.state
            && self.cells == other.cells
            && self.depth == other.depth
            && Rc::ptr_eq(&self.shared, &other.shared)
            && input
    }
}

/// The selected and lead facts of a band row: the value of its memo.
#[derive(Clone, Copy, PartialEq)]
struct RowSel {
    selected: bool,
    lead: bool,
}

/// What a band row's memo depends on besides the app: its key and its collection's state.
struct SelDeps<K> {
    key: K,
    shared: Rc<ModelShared<K>>,
}

impl<K: Clone> Clone for SelDeps<K> {
    fn clone(&self) -> Self {
        SelDeps { key: self.key.clone(), shared: Rc::clone(&self.shared) }
    }
}

impl<K: PartialEq> PartialEq for SelDeps<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && Rc::ptr_eq(&self.shared, &other.shared)
    }
}

impl<K: PartialEq + std::hash::Hash> SelDeps<K> {
    fn read(&self, app: &dyn Any) -> RowSel {
        let selected = self.shared.fns.borrow().selected.clone();
        let selected = selected.is_some_and(|selected| selected(app, &self.key));
        let state = self.shared.state.borrow();
        let lead = *state.shows_lead && *state.lead == Some(super::key_hash(&self.key));
        RowSel { selected, lead }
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
        let deps = SelDeps { key: row.key.clone(), shared: Rc::clone(&row.shared) };
        let sel = ui.memo(app, deps, |app: &A, deps: &SelDeps<K>| deps.read(app));
        let mut facts = (*row.base).clone();
        facts.flags.set(Flags::SELECTED, sel.selected);
        facts.flags.set(Flags::LEAD, sel.lead);
        if let Some(rows) = ui.build_cx().provided::<crate::contract::rt::items::RowFacts>() {
            rows.put(ui.build_cx(), row.item, facts);
        }
        let rect = ui.flow.region;
        let cells = row.cells.iter().map(|(column, cell)| (column.clone(), cell.translate(rect.min.to_vec2()))).collect();
        let state = RowState { selected: sel.selected, lead: sel.lead, ..row.state.clone() };
        let show = row.shared.fns.borrow().row.clone().expect("a collection on the model has its row closure");
        let input = row.input.as_deref().map(RowInput::as_any);
        let mut row_ui = RowUi { key: &row.key, state, rect, cells, depth: row.depth, item: row.item, input, ui };
        show(app, &mut row_ui);
    }
}

/// The pick rules of a collection on the model, over its order and its `selected` test: what a press on a row
/// changes in the selection.
pub(crate) struct Picker<'p, K> {
    pub(crate) order: &'p dyn ItemSource<K>,
    pub(crate) selected: &'p dyn Fn(&K) -> bool,
    pub(crate) lead: Option<usize>,
    pub(crate) anchor: Option<usize>,
    pub(crate) mode: SelectMode,
    pub(crate) beside_current: bool,
}

impl<K: Clone + PartialEq> Picker<'_, K> {
    /// The rows from `from` to `to` that a range takes, in the direction of the range.
    fn range(&self, from: usize, to: usize) -> Vec<K> {
        let keys = (from.min(to)..=from.max(to))
            .filter(|&at| self.order.enabled(at) && (!self.order.is_section(at) || self.order.selectable_section(at)))
            .map(|at| self.order.key(at));
        if from <= to { keys.collect() } else { keys.rev().collect() }
    }

    /// What a primary click on row `at` with Shift (`extend`) or Cmd/Ctrl (`toggle`) changes; `None` when it leaves
    /// the selection as it was (a plain click on the sole selected row).
    pub(crate) fn click(&self, at: usize, extend: bool, toggle: bool) -> Option<SelectionChange<K>> {
        if self.order.section_stop(at) && !self.order.selectable_section(at) {
            return None;
        }
        let key = self.order.key(at);
        let anchor = self.anchor.or(self.lead).unwrap_or(at);
        let change = match self.mode {
            SelectMode::None => return None,
            SelectMode::Single => SelectionChange::Set(vec![key.clone()]),
            SelectMode::Multi | SelectMode::Cells if extend && toggle => {
                // Shift+Cmd: the range joins the selection; the anchor's key goes first and the key of `at` last.
                let mut keys: Vec<K> = (0..self.order.len()).map(|at| self.order.key(at)).filter(|key| (self.selected)(key)).collect();
                let anchor_key = self.order.key(anchor);
                if let Some(held) = keys.iter().position(|key| *key == anchor_key) {
                    keys[..=held].rotate_right(1);
                }
                let added: Vec<K> = self.range(anchor, at).into_iter().filter(|key| !keys.contains(key)).collect();
                keys.extend(added);
                if let Some(held) = keys.iter().position(|held| *held == key) {
                    keys[held..].rotate_left(1);
                }
                SelectionChange::Set(keys)
            }
            SelectMode::Multi | SelectMode::Cells if extend => SelectionChange::Set(self.range(anchor, at)),
            SelectMode::Multi | SelectMode::Cells if toggle => SelectionChange::Toggle(key.clone()),
            SelectMode::Multi | SelectMode::Cells if self.beside_current => SelectionChange::Clear,
            SelectMode::Multi | SelectMode::Cells => SelectionChange::Set(vec![key.clone()]),
        };
        let unchanged = matches!(&change, SelectionChange::Set(keys) if keys.len() == 1 && keys[0] == key)
            && (self.selected)(&key)
            && !(0..self.order.len()).any(|other| other != at && (self.selected)(&self.order.key(other)));
        (!unchanged).then_some(change)
    }
}

/// A collection's press on the model, which its instance holds between runs: the order and layout of its last run and
/// where its rows sit.
pub(crate) trait ModelPress {
    /// The call a primary press at `point` (node coordinates) with `mods` makes, `None` off every row.
    fn press(&self, point: Pos2, mods: Mods, clicks: u32, offset: Vec2, handlers: &Handlers, node: craft_ui_rt::NodeId) -> Option<craft_ui_rt::Call>;
}

pub(crate) struct Press<K, E> {
    pub(crate) order: Arc<dyn RowOrder<K>>,
    pub(crate) layout: Arc<dyn ItemLayout + Send + Sync>,
    pub(crate) shared: Rc<ModelShared<K>>,
    /// The rows' rect in the node's coordinates, and whether the layout mirrors them.
    pub(crate) rows: Rect,
    pub(crate) mirrored: bool,
    pub(crate) mode: SelectMode,
    pub(crate) beside_current: bool,
    pub(crate) event: PhantomData<fn(E)>,
}

impl<K: Clone + PartialEq + std::hash::Hash + 'static, E: 'static> ModelPress for Press<K, E> {
    fn press(&self, point: Pos2, mods: Mods, clicks: u32, offset: Vec2, handlers: &Handlers, node: craft_ui_rt::NodeId) -> Option<craft_ui_rt::Call> {
        if !self.rows.contains(point) {
            return None;
        }
        let local = point - self.rows.min.to_vec2();
        let local = if self.mirrored { Pos2::new(self.rows.width() - local.x, local.y) } else { local };
        let at = self.layout.hit(local, ScrollPos { x: f64::from(offset.x), y: f64::from(offset.y) })?;
        if !self.order.enabled(at) || self.order.is_section(at) || !self.layout.shown(at) {
            return None;
        }
        let (order, shared, handlers) = (Arc::clone(&self.order), Rc::clone(&self.shared), handlers.clone());
        let (mode, beside_current) = (self.mode, self.beside_current);
        Some(Box::new(move |app: &mut dyn Any, rt: &mut craft_ui_rt::Runtime| {
            let key = order.key(at);
            let selected = shared.fns.borrow().selected.clone();
            let test = |key: &K| selected.as_ref().is_some_and(|selected| selected(&*app, key));
            let (extend, toggle) = (mods.shift, mods.cmd);
            let event = {
                let state = shared.state.borrow();
                let index = |key: Option<&K>| key.and_then(|key| order.index_of(key));
                let picker = Picker {
                    order: &*order,
                    selected: &test,
                    lead: index(state.lead_now()),
                    anchor: index(state.anchor.as_ref()),
                    mode,
                    beside_current,
                };
                if clicks > 1 && test(&key) {
                    CollectionEvent::Activate(key.clone())
                } else {
                    match picker.click(at, extend, toggle) {
                        Some(change) => CollectionEvent::Selection { change, by: LeadSource::Pointer, mods },
                        None => CollectionEvent::Picked { key: key.clone(), mods },
                    }
                }
            };
            {
                let mut state = shared.state.borrow_mut();
                if !extend {
                    state.anchor = Some(key.clone());
                }
                state.set_lead(Some(key));
                state.set_shows_lead(true);
            }
            if let Some(call) = handlers.call::<CollectionEvent<K, E>>(event, node) {
                call(app, rt);
            }
        }))
    }
}
