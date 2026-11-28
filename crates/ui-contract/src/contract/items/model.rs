//! A collection on the model (api-redesign 2.4): the keys, the `selected` test and the `row` closure read the app the
//! host lends. The collection's run reads its key order through a memo; each band row is a view keyed by its key,
//! whose memo of its selected and lead facts restarts it alone when they flip; a press picks at event time with
//! `selected` and calls the collection's `on_event` handler with the app.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{ColumnKey, DisplayOrder, ItemSource, TypeAhead};
use craft_keymap::Mods;
use craft_ui_rt::{BuildCx, InteractFact, MemoCell, MemoCx, Rect, State};

use super::model_input::SweepStart;
use crate::contract::collection::RowState;
use crate::contract::{Props, Show, Ui, View};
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
    list_input: Option<&'u dyn Any>,
    row_input: Option<&'u dyn Any>,
    /// Where the row's label sits (row-relative), for the rename editor of the row being renamed.
    label: &'u Cell<Option<(Id, Rect)>>,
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
            self.label.set(Some((self.item, rect.translate(-self.rect.min.to_vec2()))));
        }
    }

    /// Shows `item` as the row: at the row's rect, with the row's id, so it reads the facts the collection gives it.
    pub fn show<I: crate::contract::Component + Props + Show>(&mut self, item: I) -> I::Output {
        Props::id(item, self.item).show_at(self.ui, self.rect)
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
    follow: fn(&mut BuildCx<'_>, &dyn Any, Option<MemoCell<Option<K>>>, LeadFn<K>) -> MemoCell<Option<K>>,
}

impl<K> Clone for Lent<K> {
    fn clone(&self) -> Self {
        Lent { place: self.place, order: self.order, follow: self.follow }
    }
}

/// A collection's model: the closures its typed setters store (`keys`, `selected`, `row`, `lead`) and its row input.
/// The `on_event` handler is the component's (`Handlers`, for `CollectionEvent`).
pub struct ListModel<K> {
    fns: ModelFns<K>,
    inputs: RowInputs,
    lent: Option<Lent<K>>,
}

/// The two inputs of a collection's band rows besides the app's data, each compared by value in the rows' props: the
/// collection component's (`ListModel::list_input`) and the app's (`ListModel::row_input`).
#[derive(Clone, Default)]
struct RowInputs {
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

impl<K: Clone + PartialEq + std::hash::Hash + 'static> ListModel<K> {
    fn lend<A: 'static>(&mut self) {
        self.lent = Some(Lent { place: place_row::<A, K>, order: order_memo::<A, K>, follow: lead_memo::<A, K> });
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

    /// The app's active item, which is the collection's lead (Layers' active layer): read in a memo of the collection's
    /// node, as the keys are, so a change flips the old and the new lead row alone. A key that moves the lead reports
    /// `LeadMoved` and the app moves its active item.
    pub fn lead<A: 'static>(&mut self, lead: impl Fn(&A) -> Option<K> + 'static) {
        self.lend::<A>();
        self.fns.lead = Some(Rc::new(move |app: &dyn Any| lead(lent::<A>(app))));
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

/// The interaction state of a collection on the model: the lead and whether the collection shows it, in cells of its
/// node that the band rows' memos read (a lead move flips the old and the new lead row alone), and the anchor of
/// range picks, which no row reads.
pub(crate) struct ListState<K> {
    /// The list's own lead, when the app gives no `ListModel::lead`.
    pub(crate) lead: State<Option<K>>,
    /// The memo of the app's lead (`ListModel::lead`), which is the lead when it is set.
    pub(crate) follow: Cell<Option<MemoCell<Option<K>>>>,
    pub(crate) shows_lead: State<bool>,
    pub(crate) anchor: RefCell<Option<K>>,
    /// The collection node's focus, which the lead shows only with, for a collection that takes focus on press.
    pub(crate) focused: Cell<Option<State<bool>>>,
    /// A key's lead out of view: a count the collection's run reads, so a request runs it once, and the key it scrolls
    /// to. `reveal_seen` is the count its last run took.
    pub(crate) reveal: State<u64>,
    pub(crate) reveal_key: RefCell<Option<K>>,
    pub(crate) reveal_seen: Cell<u64>,
    pub(crate) typing: RefCell<TypeAhead>,
    /// A plain press on a selected row, which a release as a click narrows the selection to: its key and modifiers.
    pub(crate) held: RefCell<Option<(K, Mods)>>,
    /// The sweep a press on a sweepable toggle cell began, until a run takes it over or the release ends it.
    pub(crate) sweep: RefCell<Option<SweepStart<K>>>,
    /// Where the label of the row being renamed lies, row-relative (`RowUi::label`).
    pub(crate) label: Cell<Option<(Id, Rect)>>,
}

impl<K: Clone + 'static> ListState<K> {
    /// The lead now: the app's (`ListModel::lead`) when it gives one, else the list's own.
    pub(crate) fn lead_now(&self, store: &craft_ui_rt::Store) -> Option<K> {
        match self.follow.get() {
            Some(follow) => store.peek(follow.state()).clone(),
            None => store.peek(self.lead).clone(),
        }
    }
}

/// What a collection on the model keeps on its node: its closures (replaced in place at each run) and its state.
pub(crate) struct ModelShared<K> {
    pub(crate) fns: RefCell<ModelFns<K>>,
    pub(crate) state: ListState<K>,
    /// The order memo, which an input call reads as it is when the call runs.
    pub(crate) order: Cell<Option<MemoCell<Order<K>>>>,
}

/// A collection run's model: what the content step builds the band rows from and the instance picks with.
pub(crate) struct ModelRun<K> {
    /// The node's model; `None` in a measuring run, which has no node and places no row.
    pub(crate) shared: Option<Rc<ModelShared<K>>>,
    pub(crate) order: Arc<dyn RowOrder<K>>,
    place: fn(&mut Ui<'_, '_>, &dyn Any, Rect, u64, BandRow<K>),
    inputs: RowInputs,
    /// The lead as the input calls left it, for the run's own steps (the rename key, a reveal).
    pub(crate) lead: Option<K>,
    /// The key a key's lead moved out of view since the last run: the run scrolls its rows to it.
    pub(crate) reveal: Option<K>,
    /// The lead shows only while the collection has focus (`CollectionProps::focus_on_press`).
    reads_focus: bool,
}

impl<K: Clone + PartialEq + std::hash::Hash + 'static> ModelRun<K> {
    /// The model of a run of the collection: on its node (`cx`) the order is a memo the node reads, so an order that
    /// changes runs the collection and an equal one nothing, and the lead follows the app's active item
    /// (`ListModel::lead`); a measuring run (no node) takes the order now.
    pub(crate) fn begin(model: &ListModel<K>, app: &dyn Any, reads_focus: bool, cx: Option<&mut BuildCx<'_>>) -> ModelRun<K> {
        let lent = model.lent.clone().expect("a collection on the model has typed setters");
        let keys = model.fns.keys.clone().expect("a collection on the model has its keys");
        let (mut lead_now, mut reveal) = (None, None);
        let (shared, order) = match cx {
            Some(cx) => {
                let lead = cx.slot("craft-list-lead", || None::<K>);
                let shows_lead = cx.slot("craft-list-shows-lead", || false);
                let reveal_count = cx.slot("craft-list-reveal", || 0_u64);
                let slot = cx.slot("craft-list-model", || {
                    let state = ListState {
                        lead,
                        follow: Cell::new(None),
                        shows_lead,
                        anchor: RefCell::new(None),
                        focused: Cell::new(None),
                        reveal: reveal_count,
                        reveal_key: RefCell::new(None),
                        reveal_seen: Cell::new(0),
                        typing: RefCell::new(TypeAhead::new()),
                        held: RefCell::new(None),
                        sweep: RefCell::new(None),
                        label: Cell::new(None),
                    };
                    Rc::new(ModelShared { fns: RefCell::new(ModelFns::default()), state, order: Cell::new(None) })
                });
                let shared = Rc::clone(cx.peek_state(slot));
                *shared.fns.borrow_mut() = model.fns.clone();
                // The app's lead is a memo the rows read, as the order is: the run reads neither, so a lead or a
                // document change runs no list content.
                let follow = model.fns.lead.clone().map(|lead| (lent.follow)(cx, app, shared.state.follow.get(), lead));
                shared.state.follow.set(follow);
                let node = cx.node();
                shared.state.focused.set(if reads_focus { cx.interaction_fact_cell(node, InteractFact::Focused) } else { None });
                lead_now = shared.state.lead_now(cx.runtime().store());
                let count = reveal_count.get(&mut *cx);
                if shared.state.reveal_seen.replace(count) != count {
                    reveal = shared.state.reveal_key.borrow_mut().take();
                }
                let holder = cx.slot("craft-list-order", || None::<MemoCell<Order<K>>>);
                let held = *cx.peek_state(holder);
                let cell = (lent.order)(cx, app, held, keys);
                if held.is_none() {
                    holder.set(&mut *cx, Some(cell));
                }
                shared.order.set(Some(cell));
                (Some(shared), cell.get(&mut *cx).0)
            }
            None => (None, keys(app)),
        };
        ModelRun { shared, order, place: lent.place, inputs: model.inputs.clone(), lead: lead_now, reveal, reads_focus }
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
            shared: Rc::clone(self.shared.as_ref().expect("band rows are placed on the collection's node")),
            inputs: self.inputs.clone(),
            reads_focus: self.reads_focus,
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

fn lead_memo<A: 'static, K: Clone + PartialEq + 'static>(
    cx: &mut BuildCx<'_>,
    app: &dyn Any,
    held: Option<MemoCell<Option<K>>>,
    lead: LeadFn<K>,
) -> MemoCell<Option<K>> {
    let evaluate = move |app: &A, _: &mut craft_ui_rt::MemoCx<'_>| lead(app);
    match held {
        Some(cell) => {
            cx.rememo(cell, lent::<A>(app), evaluate);
            cell
        }
        None => cx.memo_cell(lent::<A>(app), evaluate),
    }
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
    inputs: RowInputs,
    reads_focus: bool,
}

impl<K: PartialEq> PartialEq for BandRow<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.item == other.item
            && self.base == other.base
            && self.state == other.state
            && self.cells == other.cells
            && self.depth == other.depth
            && Rc::ptr_eq(&self.shared, &other.shared)
            && self.inputs == other.inputs
            && self.reads_focus == other.reads_focus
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
    reads_focus: bool,
}

impl<K: Clone> Clone for SelDeps<K> {
    fn clone(&self) -> Self {
        SelDeps { key: self.key.clone(), shared: Rc::clone(&self.shared), reads_focus: self.reads_focus }
    }
}

impl<K: PartialEq> PartialEq for SelDeps<K> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && Rc::ptr_eq(&self.shared, &other.shared) && self.reads_focus == other.reads_focus
    }
}

impl<K: PartialEq + 'static> SelDeps<K> {
    fn read(&self, app: &dyn Any, cx: &mut MemoCx<'_>) -> RowSel {
        let selected = self.shared.fns.borrow().selected.clone();
        let selected = selected.is_some_and(|selected| selected(app, &self.key));
        let state = &self.shared.state;
        // A collection that takes focus on press shows its lead only while it has focus; one that never takes it (a
        // popup list: the host forwards its keys) shows it always.
        let focused = !self.reads_focus || state.focused.get().is_some_and(|focused| focused.get(cx));
        let is_lead = |lead: &Option<K>| lead.as_ref() == Some(&self.key);
        let lead = focused
            && state.shows_lead.get(cx)
            && match state.follow.get() {
                Some(follow) => follow.with(cx, is_lead),
                None => state.lead.with(cx, is_lead),
            };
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
        let deps = SelDeps { key: row.key.clone(), shared: Rc::clone(&row.shared), reads_focus: row.reads_focus };
        let sel = ui.memo_in(app, deps, |app: &A, deps: &SelDeps<K>, cx: &mut MemoCx<'_>| deps.read(app, cx));
        let mut facts = (*row.base).clone();
        facts.flags.set(Flags::SELECTED, sel.selected);
        facts.flags.set(Flags::LEAD, sel.lead);
        if let Some(rows) = ui.build_cx().provided::<crate::contract::rt::items::RowFacts>() {
            rows.give(row.item, Arc::new(facts));
        }
        let rect = ui.flow.region;
        let cells = row.cells.iter().map(|(column, cell)| (column.clone(), cell.translate(rect.min.to_vec2()))).collect();
        let state = RowState { selected: sel.selected, lead: sel.lead, ..row.state.clone() };
        let show = row.shared.fns.borrow().row.clone().expect("a collection on the model has its row closure");
        let (list_input, row_input) = (row.inputs.list.as_deref().map(RowInput::as_any), row.inputs.row.as_deref().map(RowInput::as_any));
        let label = &row.shared.state.label;
        let mut row_ui = RowUi { key: &row.key, state, rect, cells, depth: row.depth, item: row.item, list_input, row_input, label, ui };
        show(app, &mut row_ui);
    }
}
