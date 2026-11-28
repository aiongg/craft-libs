//! The edge press of a collection on the model (`ListModel::edge_press`): with its modifiers held, the line between
//! two adjacent rows is a target of its own (Photoshop's Alt-click between two layers clips the upper one).
//!
//! The bands are one node of their own: a view under the rows' content node, shown after the band rows, so its hit
//! shapes lie over theirs. Its props are the order and the lines between adjacent band rows, each with its bands in
//! the content's coordinates; its body reads one memo of the edge test over those lines and declares each band the
//! test takes as a part that takes hits only while the rule's modifiers are held (`PartBuilder::only_with`), with the
//! test's cursor. So a modifier change runs no node (ui-rt resolves the parts and the cursor with the modifiers it
//! holds), a collection run whose band rows hold keeps the node, and a write the test reads evaluates the memo once
//! and runs the node only when a cursor changed. A click on a band reaches the collection's `on_event` at event time
//! as `CollectionEvent::EdgePressed`, and nothing runs.

use std::any::Any;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::hit::LINE_REACH;
use craft_behavior::{ColumnKey, Cursor, ItemLayout as _, Metrics, ModClaims, PartKey, ScrollPos, Sense};
use craft_keymap::Mods;
use craft_ui_rt::{Call, Gesture, PointerButton, Rangef, Rect};

use super::ItemsHooks;
use super::model::{ModelShared, Order, lent};
use crate::contract::collection::CollectionEvent;
use crate::contract::{
    Collection, Common, Component, Cx, HandleCx, Instance, NodeInput, PartsCx, Props as _, Reader, Response, Role, Show as _, Took, Ui, View,
};
use crate::runtime::memory::sub;
use crate::style::{ComponentStyle, StyleCx};

/// The band of the line between two rows that an edge press takes; the index is the band's place in the node's bands.
const EDGE: PartKey = PartKey::new("items_edge");

/// The key of the edge bands' node among the children of the rows' content node.
const EDGE_NODE: &str = "craft-list-edge";

/// One line between two adjacent band rows: the row above it (the row below is the next one in the order) and its
/// bands, relative to the content's rect. A line has more than one band where toggle cells cross it: a toggle cell
/// keeps its press.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EdgeLine {
    above: usize,
    bands: Vec<Rect>,
}

/// The edge bands' node's props: the order the lines index, the lines between adjacent band rows, the modifiers the
/// bands take hits under and the collection's model.
pub(crate) struct EdgeRows<K> {
    order: Order<K>,
    lines: Arc<Vec<EdgeLine>>,
    mods: Mods,
    shared: Rc<ModelShared<K>>,
}

impl<K> PartialEq for EdgeRows<K> {
    fn eq(&self, other: &Self) -> bool {
        self.order == other.order && self.lines == other.lines && self.mods == other.mods && Rc::ptr_eq(&self.shared, &other.shared)
    }
}

/// What the content step shows the edge bands' node with: the node typed over the lent app, at the content's rect.
pub(super) struct EdgePlace<'a, K> {
    place: fn(&mut Ui<'_, '_>, &dyn Any, Rect, EdgeRows<K>),
    app: &'a dyn Any,
    rect: Rect,
    rows: EdgeRows<K>,
}

impl<K> EdgePlace<'_, K> {
    /// Shows the node in the rows' content flow, after the band rows.
    pub(super) fn show(self, ui: &mut Ui<'_, '_>) {
        (self.place)(ui, self.app, self.rect, self.rows);
    }
}

impl<'s, C: Collection> ItemsHooks<'s, '_, C> {
    /// The edge bands' node of a collection on the model with an edge press, over the band rows `order` (display
    /// places, in any order) of `layout`, at `rect`: the content's rect, whose corner is the layout's origin. A line
    /// joins two rows next to each other in the order that are both enabled, shown and not section stops; its band
    /// reaches as far from the line as a line's hit does (`LINE_REACH`), across the row but for its toggle cells.
    /// `None` without an edge press or off the model.
    pub(super) fn edge_rows(&self, layout: &C::ItemLayout, order: &[usize], rect: Rect) -> Option<EdgePlace<'s, C::Key>> {
        let model = self.model.as_ref()?;
        let shared = Rc::clone(model.shared.as_ref()?);
        let app = self.app?;
        let mods = shared.fns.borrow().edge.as_ref()?.mods;
        let mut rows = order.to_vec();
        rows.sort_unstable();
        rows.dedup();
        let toggles: Vec<ColumnKey> = self.header.toggle_columns().map(|(key, _)| key).collect();
        let usable = |at: usize| self.source.enabled(at) && layout.shown(at) && !self.source.section_stop(at);
        let (mut lines, mut cells) = (Vec::new(), Vec::new());
        for pair in rows.windows(2) {
            let (above, below) = (pair[0], pair[1]);
            if below != above + 1 || !usable(above) || !usable(below) {
                continue;
            }
            let row = layout.rect(below, ScrollPos::default());
            cells.clear();
            layout.cells(below, ScrollPos::default(), &mut cells);
            let cut: Vec<Rangef> = cells.iter().filter(|(key, _)| toggles.contains(key)).map(|(_, cell)| cell.x_range()).collect();
            let across = Rangef::new(row.top() - LINE_REACH, row.top() + LINE_REACH);
            let bands = outside(row.x_range(), cut).into_iter().map(|along| Rect::from_x_y_ranges(along, across)).collect();
            lines.push(EdgeLine { above, bands });
        }
        let rows = EdgeRows { order: Order(Arc::clone(&model.order)), lines: Arc::new(lines), mods, shared };
        Some(EdgePlace { place: model.edges, app, rect, rows })
    }
}

/// The parts of `span` outside every range of `cut`, in order.
fn outside(span: Rangef, mut cut: Vec<Rangef>) -> Vec<Rangef> {
    cut.sort_by(|a, b| a.min.total_cmp(&b.min));
    let mut out = Vec::new();
    let mut from = span.min;
    for range in cut {
        if range.min > from {
            out.push(Rangef::new(from, range.min.min(span.max)));
        }
        from = from.max(range.max);
    }
    if from < span.max {
        out.push(Rangef::new(from, span.max));
    }
    out.retain(|range| range.max > range.min);
    out
}

/// Shows the edge bands' node of a collection over the lent app `A` (`Lent::edges`).
pub(crate) fn place_edges<A: 'static, K: Clone + PartialEq + std::hash::Hash + 'static>(
    ui: &mut Ui<'_, '_>,
    app: &dyn Any,
    rect: Rect,
    rows: EdgeRows<K>,
) {
    ui.view_at(rect, craft_ui_rt::hash_key(&EDGE_NODE), lent::<A>(app), Edges::<A, K> { rows, app: PhantomData });
}

/// The edge bands' node, typed over the lent app.
struct Edges<A, K> {
    rows: EdgeRows<K>,
    app: PhantomData<fn(&A)>,
}

impl<A, K> PartialEq for Edges<A, K> {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows
    }
}

/// What the edge test's memo depends on besides the app: the order, the lines and the model holding the test.
struct EdgeDeps<K> {
    order: Order<K>,
    lines: Arc<Vec<EdgeLine>>,
    shared: Rc<ModelShared<K>>,
}

impl<K> Clone for EdgeDeps<K> {
    fn clone(&self) -> Self {
        EdgeDeps { order: self.order.clone(), lines: Arc::clone(&self.lines), shared: Rc::clone(&self.shared) }
    }
}

impl<K> PartialEq for EdgeDeps<K> {
    fn eq(&self, other: &Self) -> bool {
        self.order == other.order && self.lines == other.lines && Rc::ptr_eq(&self.shared, &other.shared)
    }
}

impl<K> EdgeDeps<K> {
    /// The cursor the edge test gives each line, `None` for a line it refuses.
    fn cursors(&self, app: &dyn Any) -> Vec<Option<Cursor>> {
        let Some(rule) = self.shared.fns.borrow().edge.clone() else { return Vec::new() };
        self.lines.iter().map(|line| (rule.test)(app, &*self.order.0, line.above, line.above + 1)).collect()
    }
}

impl<A: 'static, K: Clone + PartialEq + std::hash::Hash + 'static> View<A> for Edges<A, K> {
    fn body(&self, app: &A, ui: &mut Ui) {
        let rows = &self.rows;
        #[cfg(feature = "testing")]
        super::measure::counts::count(&super::measure::counts::EDGE_RUNS, ui.flow.id);
        let deps = EdgeDeps { order: rows.order.clone(), lines: Arc::clone(&rows.lines), shared: Rc::clone(&rows.shared) };
        let cursors = ui.memo(app, deps, |app: &A, deps: &EdgeDeps<K>, _: &mut Reader<'_>| deps.cursors(app));
        let rect = ui.flow.region;
        let (mut bands, mut lines) = (Vec::new(), Vec::new());
        for (line, cursor) in rows.lines.iter().zip(&cursors) {
            let Some(cursor) = cursor else { continue };
            let at = lines.len();
            lines.push((rows.order.0.key(line.above), rows.order.0.key(line.above + 1)));
            bands.extend(line.bands.iter().map(|band| (at, band.translate(rect.min.to_vec2()), cursor.clone())));
        }
        let shared = Rc::clone(&rows.shared);
        let press: EdgeCall = Rc::new(move |at: usize, mods: Mods| {
            let (above, below) = lines.get(at)?.clone();
            let typed = shared.typed.get()?;
            (typed.edge)(&shared, above, below, mods)
        });
        let id = sub(ui.flow.id, "bands");
        let _ = EdgeBands { common: Common::new(), bands, only: ModClaims::NONE.with(rows.mods), press }.id(id).show_at(ui, rect);
    }
}

/// The call a click on the band of line `at` makes with the modifiers its press went down with.
type EdgeCall = Rc<dyn Fn(usize, Mods) -> Option<Call>>;

/// Reports a click on an edge band to the collection's `on_event`, typed over its key and item event.
pub(crate) type EdgePressFn<K> = fn(&ModelShared<K>, K, K, Mods) -> Option<Call>;

/// The call of the collection's `on_event` handler with `CollectionEvent::EdgePressed` for the line between `above`
/// and `below`.
pub(crate) fn edge_pressed<K: Clone + 'static, E: 'static>(shared: &ModelShared<K>, above: K, below: K, mods: Mods) -> Option<Call> {
    let node = shared.node.get()?;
    shared.handlers.borrow().call(CollectionEvent::<K, E>::EdgePressed { above, below, mods }, node)
}

/// The look of the edge bands: none, they draw nothing.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct EdgeBandsStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The edge bands the test takes, as parts of one node with no shape of its own.
#[derive(crate::contract::Component)]
// Unkeyed: it runs exactly when its view's body runs, which is when its bands or cursors moved.
#[component(unregistered, unkeyed)]
struct EdgeBands {
    #[common]
    common: Common,
    /// Each band: its line, its rect and the test's cursor.
    #[key(skip)]
    bands: Vec<(usize, Rect, Cursor)>,
    /// The modifiers the bands take hits under.
    #[key(skip)]
    only: ModClaims,
    #[key(skip)]
    press: EdgeCall,
}

impl Component for EdgeBands {
    const ROLE: Role = Role::None;
    const STOPS: bool = false;
    type Style = EdgeBandsStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: EdgeBandsStyleKey) -> EdgeBandsStyle {
        EdgeBandsStyle { metrics: Metrics::new() }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, _: Rect, pcx: &mut PartsCx<'_, Self>) {
        for (part, (_, band, cursor)) in self.bands.iter().enumerate() {
            pcx.part(EDGE.at(part as u64), *band)
                .sense(Sense::CLICK)
                .only_with(self.only)
                .cursor(cursor.clone())
                .pointer_only("The edge press is a pointer shortcut; the app's commands do the same from the keyboard");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let parts =
            self.bands.iter().enumerate().map(|(part, (line, _, _))| (crate::contract::rt::node::part_id(EDGE.at(part as u64)), *line)).collect();
        let mut instance = cx.core.instance(EdgeInstance::default);
        instance.parts = parts;
        instance.press = Some(Rc::clone(&self.press));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.core.response.clone()
    }
}

/// The edge bands' input: a primary press on a band is the band's, and its click reports the line.
#[derive(Default)]
struct EdgeInstance {
    /// Each band's ui-rt part id with its line.
    parts: Vec<(u64, usize)>,
    press: Option<EdgeCall>,
    /// The line of the press under way and the modifiers it went down with.
    held: Option<(usize, Mods)>,
}

impl Instance for EdgeInstance {
    type Out = ();

    fn handle(&mut self, input: &NodeInput, cx: &mut HandleCx<'_, '_, ()>) -> Took {
        let NodeInput::Pointer { gesture, button: PointerButton::Primary, part, mods, .. } = input else { return Took::No };
        match gesture {
            Gesture::Down { .. } => {
                self.held = self.parts.iter().find(|(id, _)| id == part).map(|&(_, line)| (line, *mods));
            }
            Gesture::Up { click, .. } => {
                let Some((line, mods)) = self.held.take() else { return Took::No };
                if *click && let Some(call) = self.press.as_ref().and_then(|press| press(line, mods)) {
                    cx.event().queue_call(call);
                }
                return Took::Yes;
            }
            Gesture::Cancel(_) => return if self.held.take().is_some() { Took::Yes } else { Took::No },
            _ => {}
        }
        if self.held.is_some() { Took::Yes } else { Took::No }
    }
}
