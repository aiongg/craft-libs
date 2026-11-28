//! Collections on craft-ui-rt (docs/contract-rt.md section 15.5): the rows view, the band, the
//! row facts cells, the member rows' sub-variants and the reveal by kept extents.
//!
//! - **Rows view.** A collection's rows lie in one `ScrollNode` (the scroll body containers use)
//!   under the collection's node, with one content node holding the band rows in the layout's
//!   coordinates. A wheel step or a glide moves the content node in layout: nothing runs. When the
//!   view leaves the band the last build covered, the scroll node's miss cell marks it and the
//!   collection's build reaches its rows again.
//! - **Band.** The rows the layout puts in the view grown by the scroll body's overscan on each
//!   scrolling edge, from the kept `ItemLayout` extents. The item fn is called for these rows only.
//! - **Band rows** (`MEMBERS = false`) are leaf nodes under the content node, each keyed by the
//!   `Id` the collection gives it (`item_node`), so a row keeps its node while its key holds,
//!   whatever its position.
//! - **Row facts.** What the collection knows of a row (its flags, its place in the set, its cells'
//!   columns, a held press) lives in one cell per row, which the row's run reads (tracked). The
//!   collection writes a cell only when the row's facts change, so a selection change runs the
//!   rows whose facts moved and keeps the others. On the model a row's selected and lead facts are
//!   paint facts of its item (contract-rt 8): a pick repaints the rows that flip and runs none.
//!   Hover is never a row fact: a row reads its own `Hovered` fact in paint, so a hover swaps that
//!   row's paint variant and runs nothing.
//! - **Member rows** (`MEMBERS = true`) are parts of the collection's node. Its paint records one
//!   sub-list per member row and pointer look the row's paint read; ui-rt's paint shows each row's
//!   sub-list for the look of that row's part, so a hover over a member row repaints the
//!   collection's node from kept lists and runs nothing.
//! - **Reveal.** A row out of the view is brought in by the scroll node's glide, aimed from the kept
//!   extents; the collection runs only to move its lead, and builds the rows the glide brings into
//!   the band.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{ItemLayout, ScrollPos};
use craft_theme::Tokens;
use craft_ui_rt::{BuildCx, DisplayList, NodeId, Pos2, Rect, State, Vec2};

use crate::runtime::access::SetPosition;

use super::node::{Placed, Pointer, ScopeNode};
use super::scroll::{ScrollKept, ScrollNode, overscan};
use super::ui::{Flow, Ui};
use crate::contract::Scroll;
use crate::primitives::Id;
use crate::runtime::env::ItemFacts;
use crate::style::Flags;

/// The child keys of a collection's rows view under its node.
#[derive(Hash)]
enum Region {
    Rows,
    Content,
}

/// Where a collection's rows stand in one build.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RowsView {
    /// The rows' view, in window coordinates.
    pub(crate) rect: Rect,
    /// The scroll offset the rows view holds.
    pub(crate) offset: ScrollPos,
    /// The rect rows are built for, in the layout's content coordinates: the view at the offset
    /// and the overscan beyond each scrolling edge; the whole content when the rows do not scroll.
    pub(crate) band: Rect,
}

impl RowsView {
    /// The view of rows at `rect` scrolled to `offset`; `scrolls` is false for rows shown whole.
    pub(crate) fn new(rect: Rect, offset: ScrollPos, scrolls: bool) -> RowsView {
        let local = Rect::from_min_size(Pos2::new(offset.x as f32, offset.y as f32), rect.size());
        let band = if scrolls { overscan(local) } else { Rect::EVERYTHING };
        RowsView { rect, offset, band }
    }

    /// Where the content's origin lies on the window: the view's corner less the offset.
    pub(crate) fn content_origin(&self) -> Pos2 {
        self.rect.min - Vec2::new(self.offset.x as f32, self.offset.y as f32)
    }

    /// The rows of `layout` in the band, in display order.
    pub(crate) fn band_rows<L: ItemLayout>(&self, layout: &L, out: &mut Vec<usize>) {
        if self.band == Rect::EVERYTHING {
            let size = layout.content_size();
            layout.visible(ScrollPos::default(), Vec2::new(size.x as f32, size.y as f32).max(self.rect.size()), out);
            return;
        }
        let at = ScrollPos { x: f64::from(self.band.min.x.max(0.0)), y: f64::from(self.band.min.y.max(0.0)) };
        let size = Vec2::new(self.band.max.x - at.x as f32, self.band.max.y - at.y as f32);
        layout.visible(at, size, out);
    }

    /// Row `at`'s rect on the window in this build: its kept extent placed at the content's origin.
    /// A row's place in the content does not depend on the offset, so a wheel step keeps it.
    pub(crate) fn row_rect<L: ItemLayout>(&self, layout: &L, at: usize) -> Rect {
        layout.rect(at, ScrollPos::default()).translate(self.content_origin().to_vec2())
    }

    /// Where the scroll node glides to show row `at` whole (`Flow::reveal`, window coordinates of
    /// the content position that comes to the view's start), from the kept extents; `None` when
    /// the row is already in view.
    pub(crate) fn reveal<L: ItemLayout>(&self, layout: &L, at: usize) -> Option<Pos2> {
        let row = layout.rect(at, ScrollPos::default());
        let view = Rect::from_min_size(Pos2::new(self.offset.x as f32, self.offset.y as f32), self.rect.size());
        if view.contains_rect(row) {
            return None;
        }
        // The least move that shows the row: its start at the view's start when it lies before the
        // view, its end at the view's end when it lies after.
        let mut to = view.min;
        if row.min.y < view.min.y || row.height() > view.height() {
            to.y = row.min.y;
        } else if row.max.y > view.max.y {
            to.y = row.max.y - view.height();
        }
        if row.min.x < view.min.x || row.width() > view.width() {
            to.x = row.min.x;
        } else if row.max.x > view.max.x {
            to.x = row.max.x - view.width();
        }
        Some(self.content_origin() + to.to_vec2())
    }

    /// Whether row `at` lies in the band the last build covered: a reveal of a row outside it builds
    /// the rows again once the glide brings it in.
    pub(crate) fn in_band<L: ItemLayout>(&self, layout: &L, at: usize) -> bool {
        self.band.intersects(layout.rect(at, ScrollPos::default()))
    }
}

/// The offset the rows view under the collection node `collection` holds, read without reaching
/// it: the read step lays the rows out at it. Zero before the first build.
pub(crate) fn kept_offset(cx: &BuildCx<'_>, collection: Option<NodeId>) -> ScrollPos {
    let Some(node) = collection else { return ScrollPos::default() };
    cx.peek::<ScrollNode>(node, Region::Rows).map_or(ScrollPos::default(), |p| {
        let offset = p.local.offset;
        ScrollPos { x: f64::from(offset.x), y: f64::from(offset.y) }
    })
}

/// Whether the collection's rows view glides (a reveal), read untracked from the `Ui` its step 5 measures on: the glide
/// sets the offset, and the first row in view does not keep its place meanwhile.
pub(crate) fn rows_glide(ui: &Ui<'_, '_>) -> bool {
    let Some(node) = ui.flow.measuring.unwrap_or_else(|| Some(ui.cx.node())) else { return false };
    ui.cx.peek::<ScrollNode>(node, Region::Rows).is_some_and(|p| p.local.glides())
}

/// The offset the collection's rows view holds, read untracked from the `Ui` its step 5 measures on: that flow
/// measures under the collection's node (the one building in a real run, the kept one in a parent's measuring run),
/// so the band, the rows' rects and the content node's origin all take the offset layout last placed the rows at.
/// Zero for a collection with no node yet.
pub(crate) fn rows_offset(ui: &Ui<'_, '_>) -> ScrollPos {
    let node = ui.flow.measuring.unwrap_or_else(|| Some(ui.cx.node()));
    kept_offset(ui.cx, node)
}

/// Builds the band rows of a collection into its rows view: `build` shows each row at its
/// [`RowsView::row_rect`] on the `Ui` it is given, whose flow is the content node's. `extent` is the
/// layout's whole content size. A measuring run builds no row and returns `None`.
///
/// With `scroll` the view is the scroll body's: the content node moves by its offset in layout.
/// Without it the rows are shown whole in one content node. `jump` sets the offset first: a bound
/// offset the app moved (`ScrollKept::jump_to`). With `follow` (a drag or marquee while the rows view
/// glides) the collection reads the offset layout pays out, tracked, so its marquee follows the moving
/// rows with one run per glide frame. `keep_place` is how far the collection moved the offset to keep
/// its first row in view in place (`ItemsHooks::keep_anchor`): the rows view keeps no anchor of its
/// own, since the collection placed its rows at the moved offset. With `zones` (a collection's drop
/// zones for the drag over it) the rows view checks the rows it moves under the drag's still pointer
/// against them, and the zones read the offset layout pays out untracked. A reveal the rows ask for
/// goes on to the scroll bodies around the collection.
pub(crate) fn rows_view<R>(
    ui: &mut Ui<'_, '_>,
    view: RowsView,
    (scroll, jump, follow, keep_place, zones): (Option<Scroll>, Option<Vec2>, bool, f32, Option<super::drag::SharedDropMap>),
    extent: Vec2,
    offset_out: Option<&mut Option<State<Vec2>>>,
    build: impl FnOnce(&mut Ui<'_, '_>, &RowFacts) -> R,
) -> Option<R> {
    if ui.flow.measuring.is_some() {
        return None;
    }
    let (id, tokens) = (ui.flow.id, ui.flow.tokens.clone());
    // The rows fade into the surface they sit on.
    let fade = super::scroll::fade_under(&crate::runtime::env::Env::of(ui));
    let Ui { cx, flow, .. } = ui;
    let ((out, inner, node), placed) = match scroll {
        Some(scroll) => cx.keyed(Region::Rows, |cx| {
            cx.inline(ScrollNode { scroll }, |sk: &mut ScrollKept, _, cx| {
                sk.subscribe(cx);
                let placed = follow.then(|| sk.offset_cell(cx));
                if let Some(out) = offset_out {
                    *out = Some(sk.offset_cell(cx));
                }
                if let Some(zones) = &zones {
                    zones.borrow_mut().placed = Some(sk.offset_cell(cx));
                }
                sk.zones = zones;
                match jump {
                    Some(offset) => sk.jump_to(offset),
                    None => sk.keep_place(keep_place),
                }
                let at = RowsView { offset: ScrollPos { x: f64::from(sk.offset.x), y: f64::from(sk.offset.y) }, ..view };
                let (out, mut inner, content) = content_node(cx, id, at, extent, &tokens, build);
                sk.finish_build(cx, view.rect, content, &mut inner, (scroll, false), &tokens, fade);
                ((out, inner, cx.node()), placed)
            })
        }),
        None => (content_node(cx, id, view, extent, &tokens, build), None),
    };
    // The collection's own build reads the offset layout pays out, so its run (the drop spot, the sweep) follows it.
    if let Some(placed) = placed {
        placed.get(*cx);
    }
    flow.absorb(&inner);
    let placed = Placed { node, offset: view.rect.min - flow.origin, size: view.rect.size() };
    match flow.placed.iter_mut().find(|p| p.node == node) {
        Some(p) => *p = placed,
        None => flow.placed.push(placed),
    }
    Some(out)
}

/// The content node: the band rows placed in content coordinates, the facts cells provided to them.
fn content_node<R>(
    cx: &mut BuildCx<'_>,
    id: Id,
    view: RowsView,
    extent: Vec2,
    tokens: &Arc<Tokens>,
    build: impl FnOnce(&mut Ui<'_, '_>, &RowFacts) -> R,
) -> (R, Flow, NodeId) {
    cx.keyed(Region::Content, |cx| {
        cx.inline(ScopeNode { key: 0, clip: false }, |ck, _, cx| {
            let origin = view.content_origin();
            let region = Rect::from_min_size(origin, extent.max(view.rect.size()));
            let band = if view.band == Rect::EVERYTHING { None } else { Some(view.band.translate(origin.to_vec2())) };
            let mut flow = Flow::new(id, origin, region, 0.0, tokens.clone()).in_view(band);
            let facts = RowFacts::of(cx);
            let mut ui = Ui::new(cx, flow);
            let out = build(&mut ui, &facts);
            let Ui { cx, flow: built, .. } = ui;
            flow = built;
            facts.drop_unshown();
            // On the model the band rows lie where their index places them: the rows a build reached place nothing.
            let places = facts.0.borrow_mut().places.take();
            if let Some(places) = places {
                let mut listed: Vec<NodeId> = places.rows.iter().map(|row| row.node).collect();
                if let Some((row, editor)) = places.editor
                    && let Some(at) = listed.iter().position(|node| *node == row)
                {
                    listed.insert(at + 1, editor);
                }
                cx.arrange_children(listed);
                flow.placed.retain(|placed| !places.rows.iter().any(|row| row.node == placed.node));
                ck.rows.get_or_insert_with(|| facts.clone());
                if facts.placed(cx, places) {
                    cx.request_layout();
                }
            }
            // What the rows' build drew over them (a drop mark) is the content node's own, so it moves with the
            // rows when layout glides them.
            super::node::set_drawn(&mut ck.drawn, cx, flow.take_drawn(origin));
            // The content is as large as the whole layout, though only the band is built: the scroll
            // body's bars, fades and clamp read the extent, and it records the band it covered.
            flow.extent = Rect::from_min_size(origin, extent);
            flow.limited = band.is_some();
            if ck.placed != flow.placed || ck.size != extent {
                ck.placed = flow.placed.clone();
                ck.size = extent;
                cx.request_layout();
            }
            (out, flow, cx.node())
        })
    })
}

/// The facts cells of a collection's band rows, kept on its content node and provided to the rows
/// under it. A row reads its own cell ([`row_facts`]); the collection writes a cell only when that
/// row's facts change.
#[derive(Clone, Default)]
pub(crate) struct RowFacts(Rc<RefCell<RowFactsMap>>);

#[derive(Default)]
struct RowFactsMap {
    cells: HashMap<Id, State<Arc<ItemFacts>>>,
    /// A sheet's rows: the flags of each cell by column position.
    cell_flags: HashMap<Id, State<Arc<[(u64, Flags)]>>>,
    /// The facts the band row views of a collection on the model gave their rows (`RowFacts::give`).
    given: HashMap<Id, Arc<ItemFacts>>,
    /// The rows given facts in the build that runs now.
    shown: Vec<Id>,
    /// The rows are a collection's on the model: the content node keeps the rows its build does not reach, so their
    /// facts stay until the collection forgets them ([`RowFacts::forget`]).
    keeps: bool,
    /// The band rows' placement by index this build gave ([`RowFacts::place_by_index`]).
    places: Option<RowPlaces>,
    /// The band rows' placement the content node lays out and their items' access nodes read ([`RowFacts::placed`]).
    placed: Option<RowPlaces>,
}

/// A collection's band rows on the model as its content node lays them out: each row's node with its index in the
/// order, and the rect of an index in the content (the kept `ItemLayout`'s extent). The layout places every row from
/// its index, so an insertion above kept rows moves them with no visit and no per-row write.
#[derive(Clone)]
pub(crate) struct RowPlaces {
    pub(crate) rows: Vec<BandPlace>,
    /// The rect of row `at` in the content's coordinates.
    pub(crate) rect: Rc<dyn Fn(usize) -> Rect>,
    /// Names the layout `rect` reads: an equal stamp and equal rows place every row where it was.
    pub(crate) stamp: (usize, Vec2),
    /// The rename editor shown over a row (the row's node, the editor's): listed right after its row.
    pub(crate) editor: Option<(NodeId, NodeId)>,
}

/// A band row as the content node places it: its view's node, its index in the order, and its item's `Id` and place in
/// the set, which the item's access node reads at access time ([`RowFacts::place_of`]).
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct BandPlace {
    pub(crate) node: NodeId,
    pub(crate) at: usize,
    pub(crate) item: Id,
    pub(crate) place: SetPosition,
}

impl RowPlaces {
    /// Places the rows under the content node being laid out.
    fn place(&self, cx: &mut craft_ui_rt::LayoutCx<'_>, shift: Vec2) {
        for row in &self.rows {
            let rect = (self.rect)(row.at);
            cx.layout_child(row.node, craft_ui_rt::Constraints::tight(rect.size()));
            cx.place_child(row.node, rect.min.to_vec2() - shift);
        }
    }

    /// Every row lies where `other` placed it.
    fn same_rects(&self, other: &RowPlaces) -> bool {
        self.stamp == other.stamp
            && self.rows.len() == other.rows.len()
            && self.rows.iter().zip(&other.rows).all(|(a, b)| a.node == b.node && a.at == b.at)
    }
}

impl RowFacts {
    /// The content node's record, created at its first build and provided to the rows under it.
    fn of(cx: &mut BuildCx<'_>) -> RowFacts {
        let facts = cx.slot("row facts", RowFacts::default);
        let facts = cx.peek_state(facts).clone();
        facts.0.borrow_mut().shown.clear();
        cx.provide(facts.clone());
        facts
    }

    /// Sets row `id`'s facts before the row is shown: a change marks the row, which then runs in
    /// this build; the same facts mark nothing.
    pub(crate) fn put(&self, cx: &mut BuildCx<'_>, id: Id, facts: ItemFacts) {
        let mut map = self.0.borrow_mut();
        if !map.shown.contains(&id) {
            map.shown.push(id);
        }
        match map.cells.get(&id).copied() {
            Some(cell) => {
                if **cx.peek_state(cell) != facts {
                    cell.set(cx, Arc::new(facts));
                }
            }
            None => {
                let cell = cx.slot(("row facts", id), || Arc::new(facts.clone()));
                if **cx.peek_state(cell) != facts {
                    cell.set(cx, Arc::new(facts));
                }
                map.cells.insert(id, cell);
            }
        }
    }

    /// Gives row `id` its facts from its band row view's run, which shows the row next (a collection on the model). The
    /// view restarts whenever the facts change, so they need no cell: the row runs when they differ from the facts it
    /// last ran with, in this build, and no write queues a second build of it.
    pub(crate) fn give(&self, id: Id, facts: Arc<ItemFacts>) {
        let mut map = self.0.borrow_mut();
        if !map.shown.contains(&id) {
            map.shown.push(id);
        }
        map.given.insert(id, facts);
    }

    /// Keeps row `id`'s facts through this build without setting them: a band row kept as a view, whose own body gave
    /// them at its last run.
    pub(crate) fn hold(&self, id: Id) {
        let mut map = self.0.borrow_mut();
        if !map.shown.contains(&id) {
            map.shown.push(id);
        }
    }

    /// Sets the flags of row `id`'s cells (a sheet's `SELECTED` and `LEAD` by column position) before the row is
    /// shown: a change marks the row, the same flags mark nothing.
    pub(crate) fn put_cells(&self, cx: &mut BuildCx<'_>, id: Id, flags: Vec<(u64, Flags)>) {
        let mut map = self.0.borrow_mut();
        let cell = match map.cell_flags.get(&id).copied() {
            Some(cell) => cell,
            None => {
                let cell = cx.slot(("cell flags", id), || Arc::from(flags.clone()));
                map.cell_flags.insert(id, cell);
                cell
            }
        };
        if **cx.peek_state(cell) != *flags {
            cell.set(cx, Arc::from(flags));
        }
    }

    /// The rows are a collection's on the model, which keeps the rows its build does not reach and forgets the ones
    /// that leave ([`RowFacts::forget`]); its band rows lie where their index places them (`places`).
    pub(crate) fn place_by_index(&self, places: RowPlaces) {
        let mut map = self.0.borrow_mut();
        map.keeps = true;
        map.places = Some(places);
    }

    /// Takes `places` as the band rows' placement: the items whose place in the set changed patch their kept access
    /// nodes, and nothing runs. Returns whether a row lies elsewhere than the last placement put it.
    fn placed(&self, cx: &mut BuildCx<'_>, places: RowPlaces) -> bool {
        let mut map = self.0.borrow_mut();
        let held = map.placed.take();
        let moved = held.as_ref().is_none_or(|held| !held.same_rects(&places));
        if let Some(held) = &held {
            let ids = super::ids::NodeIds::of(cx);
            // The rows keep their order across most changes: each search starts after the last row found.
            let mut from = 0;
            for row in &places.rows {
                let n = held.rows.len();
                let Some(found) = (0..n).map(|i| (from + i) % n).find(|&i| held.rows[i].item == row.item) else { continue };
                from = found + 1;
                if held.rows[found].place != row.place
                    && let Some(node) = ids.as_ref().and_then(|ids| ids.node_of(row.item))
                {
                    #[cfg(feature = "testing")]
                    crate::contract::items::counts::count_place_patch(row.item);
                    cx.patch_access_of(node);
                }
            }
        }
        map.placed = Some(places);
        moved
    }

    /// Lays out the band rows under the content node at their last placement.
    pub(crate) fn place(&self, cx: &mut craft_ui_rt::LayoutCx<'_>, shift: Vec2) {
        if let Some(places) = &self.0.borrow().placed {
            places.place(cx, shift);
        }
    }

    /// The place in the set of the band row whose item is `item`, at the last placement.
    pub(crate) fn place_of(&self, item: Id) -> Option<SetPosition> {
        self.0.borrow().placed.as_ref()?.rows.iter().find(|row| row.item == item).map(|row| row.place)
    }

    /// Forgets row `id`, which left the band of a collection on the model.
    pub(crate) fn forget(&self, id: Id) {
        let mut map = self.0.borrow_mut();
        map.given.remove(&id);
        map.cells.remove(&id);
        map.cell_flags.remove(&id);
    }

    /// Forgets the rows this build did not give facts: rows that left the band or the source. Their
    /// cells are the content node's slots and go with it; a row that comes back finds its slot again.
    /// A collection on the model forgets its leaving rows itself.
    fn drop_unshown(&self) {
        let mut map = self.0.borrow_mut();
        if map.keeps {
            return;
        }
        let RowFactsMap { cells, cell_flags, given, shown, .. } = &mut *map;
        cells.retain(|id, _| shown.contains(id));
        cell_flags.retain(|id, _| shown.contains(id));
        given.retain(|id, _| shown.contains(id));
    }
}

/// The facts the collection gave the row `id` in the build that runs now (the row steps' `EnvView::facts_of` on rt),
/// and whether its band row view gave them (`RowFacts::give`). Facts in a cell are read so that the row's node builds
/// again when they change. `None` outside a collection's rows.
pub(crate) fn row_facts(cx: &mut BuildCx<'_>, id: Id) -> Option<(Arc<ItemFacts>, bool)> {
    let facts = cx.provided::<RowFacts>()?;
    let map = facts.0.borrow();
    if let Some(given) = map.given.get(&id) {
        return Some((Arc::clone(given), true));
    }
    let cell = map.cells.get(&id).copied()?;
    drop(map);
    Some((cell.get(cx), false))
}

/// The flags the collection gave column position `column` of the row `id`'s cells, read so that the row's node
/// builds again when they change. Empty outside a sheet's rows.
pub(crate) fn cell_flags(cx: &mut BuildCx<'_>, id: Id, column: u64) -> Flags {
    let Some(facts) = cx.provided::<RowFacts>() else { return Flags::empty() };
    let Some(cell) = facts.0.borrow().cell_flags.get(&id).copied() else { return Flags::empty() };
    cell.get(cx).iter().find(|(at, _)| *at == column).map_or(Flags::empty(), |(_, flags)| *flags)
}

/// A member row the collection runs as a part of its node (`run::run_member`).
pub(crate) struct MemberRun {
    /// The collection's `Id`.
    pub(crate) owner: Id,
    /// The member's own `Id` (`items::members::item_id`).
    pub(crate) id: Id,
    /// The collection node's part the row is: `(ROW, key hash)`; its input and hover arrive on it.
    pub(crate) part: craft_behavior::PartRef,
    /// The part its access sub-node takes in the collection's node: `(ITEM_NODE, key hash)`.
    pub(crate) node: craft_behavior::PartRef,
    pub(crate) rect: Rect,
    pub(crate) clip: Rect,
    pub(crate) position: crate::runtime::access::SetPosition,
    pub(crate) flags: Flags,
    pub(crate) enabled: bool,
}

/// What a member's run gives the collection: its output, its paint per look and its parts' tooltips.
pub(crate) struct MemberRan<O> {
    pub(crate) output: O,
    pub(crate) looks: MemberLooks,
    pub(crate) tips: Vec<super::tip::PartTip>,
    /// The member's access sub-node, while the access tree is on.
    pub(crate) access: Option<crate::runtime::access::SubNode>,
}

/// One member row's recorded paint: its sub-list, whose state-keyed values the collection node's paint resolves for the
/// row's pointer look, keyed by the row's part in the collection's node.
#[derive(Clone, Debug)]
pub(crate) struct MemberLooks {
    /// The ui-rt part id of the row's `(ROW, row)` part.
    pub(crate) part: u64,
    pub(crate) list: DisplayList,
    /// The pointer facts the sub-list's values vary by.
    pub(crate) varies: craft_ui_rt::Varies,
    /// The member's parts, kept as the collection node's hit shapes (`run::member_part` ids).
    pub(crate) parts: Vec<super::node::KeptPart>,
}

/// The member rows' lists to paint for the pointer's place, each with its pointer facts: the row's look `Rest` except
/// for the row whose part `hovered` names (`Hover`, or `Press` when `pressed`) where its values vary by it, and the
/// collection node's hovered part and the part holding the press (`pressed_part`) for the looks of its members'
/// parts. The collection node's paint calls this with the hovered part of its node from ui-rt's hit record.
pub(crate) fn member_lists(
    rows: &[MemberLooks],
    hovered: Option<u64>,
    pressed: bool,
    pressed_part: Option<u64>,
) -> impl Iterator<Item = (&DisplayList, craft_ui_rt::Pointed)> {
    rows.iter().map(move |row| {
        let over = hovered.is_some_and(|part| super::run::member_part_of(row.part, part));
        let node = match () {
            _ if over && pressed && row.varies.press => Pointer::Press,
            _ if over && (row.varies.hover || row.varies.press) => Pointer::Hover,
            _ => Pointer::Rest,
        };
        let parts = over && (row.varies.part_hover || row.varies.part_press);
        let at = craft_ui_rt::Pointed { node, hovered: hovered.filter(|_| parts), pressed: pressed_part.filter(|_| parts), facts: 0 };
        (&row.list, at)
    })
}
