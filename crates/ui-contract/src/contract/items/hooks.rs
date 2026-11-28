//! The item step's hooks: the collection driver's calls into a collection's rows (`run::show_items`).
//!
//! The driver runs them in this order on a run of the collection's node: `read` (step 4), `extent` (step 5, also in a
//! measuring run, with the `Ui` of the build it runs in), `sized`, `geometry`, `parts` (step 7), `sensed` (8),
//! `updated` (9), `apply` (11), `paint` (before the component's own paint, 13), `content` (13, whenever the
//! collection's scope build reaches it or its rows view is marked, with the `Ui` of the collection node's build) and
//! `settle` (15). `sense`, `key_role`, `sized` and `first_line` are facts the driver
//! asks when it needs them.

use super::drag::Drags;
use super::header::HeaderMemory;
use super::measure::{KeptRow, RowSizes, collect_cells};
use super::members::Member;
use super::press::ItemsInstance;
use super::{Anchor, Held, ItemsHooks, LastLayout, LayoutStamp, Lead, Placement, Renaming, Rows, Source, key_hash};
use super::{request, rows};
use crate::contract::ValueOf;
use crate::contract::collection::{
    CollectionEvent, CollectionProps, ColumnLayout, DropKind, Gestures, HoverLead, ItemsOut, ListDrag, Rename, RowState, ShownRow,
};
use crate::contract::cx::BodyCx;
use crate::contract::rt::items::{BandPlace, RowFacts, RowPlaces, RowsView, rows_view};
use crate::contract::run::{Measuring, ShapeHooks};
use crate::contract::{
    Bind, Collection, Context, Cx, Internal, ItemCx, ItemOutput as _, PaintUi, PartsCx, Props, Scroll, Show as _, Sizing, Ui, UiBuilder,
};
use crate::primitives::Id;
use crate::runtime::env::{AppValues, Env, ItemFacts};
use crate::runtime::focus;
use crate::runtime::memory::{MemoryStage, sub};
use crate::style::ComponentStyle as _;
use craft_behavior::layout_memory::measure_tolerance;
use craft_behavior::{Axis, CancelReason, EditEvent, Intent, ItemLayout, Mixed, Proposal, ScrollPos, SelectionModel, Sense};
use craft_keymap::Chord;
use craft_ui_rt::{Pos2, Rect, Vec2};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

impl<C: Collection> ShapeHooks<C> for ItemsHooks<'_, '_, C> {
    fn watches_presses(&self, comp: &C) -> crate::contract::rt::node::PressWatch {
        use crate::contract::rt::node::PressWatch;
        if comp.model().is_some() { PressWatch::Now } else { PressWatch::Run }
    }

    fn access(&self, _comp: &C, access: &mut crate::runtime::access::Access) {
        self.access_nodes(access);
    }

    /// A collection that keeps focus on press senses the press without taking focus.
    fn sense(&self, comp: &C, own: Sense) -> Sense {
        if comp.items().focus_on_press { own } else { own.difference(Sense::TAKE_FOCUS).union(Sense::KEEP_FOCUS) }
    }

    fn key_role(&self, comp: &C) -> Option<craft_behavior::KeyRole> {
        let props = comp.items();
        let role = craft_behavior::KeyRole::new()
            .reorderable(props.reorder.map(|rule| rule.keys))
            .reorder_axis(props.overflow)
            .pages(props.pages)
            .rename(props.rename)
            .type_ahead(props.type_ahead)
            .digits(props.digit_keys)
            .space(true)
            .multi_select(matches!(props.select, crate::contract::collection::SelectMode::Multi | crate::contract::collection::SelectMode::Cells))
            .moves(true)
            .deletes(props.deletable)
            .owner_arrows(props.item_keys == crate::contract::collection::ItemKeys::Owner)
            .stacked(self.stacked(comp))
            .home_row(self.layout.as_ref().map_or(0, |layout| layout.first_navigable()));
        Some(role)
    }

    fn lead_shows_focus(&self) -> bool {
        true
    }

    fn list_keys(&self) -> Option<crate::contract::rt::focus::ListKeys> {
        let tree = self.layout.as_ref().is_some_and(|layout| matches!(layout.nav(), craft_behavior::NavShape::Tree));
        Some(crate::contract::rt::focus::ListKeys { tree, lead: self.lead.key.is_some() })
    }

    /// On the model, the order this run shows: the node's order memo (`ModelRun::begin`); its toggle state reads the
    /// model's `toggled` and `toggle_enabled` with the lent app.
    fn begin(&mut self, comp: &mut C, at: crate::contract::run::RunAt<'_, '_>) {
        let (Some(model), Some(app)) = (comp.model(), self.app) else { return };
        let run = super::model::ModelRun::begin(model, app, comp.items().focus_on_press, at, super::model::TypedFns::of::<C::ItemEvent>());
        self.source = Source::Model(super::model::ModelSource::new(Arc::clone(&run.order), app, model));
        self.model = Some(run);
    }

    /// Step 4. `stage` is the collection node's memory: in a measuring run the driver lends the kept node's memory
    /// when the node exists, so its kept row measures serve.
    fn read(&mut self, comp: &mut C, stage: &mut MemoryStage, id: Id, env: &Env) {
        let ctx = stage.ctx().clone();
        self.sizes = RowSizes::read(stage, id);
        let natural = comp.items().natural_height;
        let overflow = comp.items().overflow;
        self.capped = comp.items().max_rows.is_some();
        debug_assert!(
            !shares_scroll(comp.items(), env) || natural || self.capped,
            "a collection owns its scroll: show it outside a body that scrolls along its rows, cap its rows, or give it the natural height (16.3)"
        );
        self.scrolls = scrolls_rows(comp.items(), env);
        self.own_wheel = crate::contract::Component::sense(comp).intersects(Sense::WHEELS);
        self.overflow = overflow;
        self.selection = match comp.selection() {
            Some(bind) => match bind.get() {
                Some(Mixed::Same(held)) => held,
                _ => C::Selection::default(),
            },
            None => stage.session::<Held<C::Selection>>(sub(id, "selection")).0.clone(),
        };
        self.selection_at_read = self.selection.clone();
        self.renaming = stage.session::<Renaming<C::Key>>(sub(id, "rename")).clone();
        // A rename whose editor ended it at event time (`RenameWatch`) is over: the end reached `on_event` with its call,
        // and the rows of this run show without the editor.
        if self.model.as_ref().is_some_and(|run| run.rename_ended) {
            self.renaming = Renaming::default();
        }
        // The pass walks the collection's view of the source. The view keeps the row whose rename runs, or is asked
        // for, whether or not it matches, so the row is named in place.
        let kept = self.renaming.key.clone().or_else(|| request::peek_rename::<C::Key>(&ctx, id));
        if let Source::Given(given) = self.source
            && let Some(view) = comp.filtered(given, env, kept.as_ref())
        {
            self.source = Source::Filtered(view);
        }
        let (previous, stamp) = stage.session::<LastLayout<C::ItemLayout>>(sub(id, "item_layout")).0.take().unzip();
        (self.previous, self.layout_stamp) = (previous, stamp.flatten());
        self.anchor = stage.session::<Anchor<C::Key>>(sub(id, "anchor")).0.clone();
        let bound = comp.column_layout().map(|bind| match bind.get() {
            Some(Mixed::Same(layout)) => layout,
            _ => ColumnLayout::default(),
        });
        self.column_layout_at_read = bound.clone();
        let hosted: Vec<_> = comp.items().columns.iter().map(|spec| spec.key.clone()).filter(|key| comp.hosts_header(key)).collect();
        self.header.read(stage, id, comp.items(), bound, hosted);
        self.drags = stage.session::<Drags<C::Key>>(sub(id, "drags")).clone();
        self.lead = stage.session::<Lead<C::Key>>(sub(id, "lead")).clone();
        // A collection in a layer starts from `lead_on_open` at every opening of the layer: a closed layer drops its
        // nodes, and their memory with them.
        let stamp = comp.items().rows_stamp;
        if stamp != self.lead.stamp {
            self.lead = Lead::default();
            self.lead.stamp = stamp;
            // The selection follows the lead: the one the collection holds goes with it.
            if comp.selection().is_none() {
                self.selection = C::Selection::default();
            }
        }
        // A selection can hold items this source does not show; a lead that was never a shown row is not a lead that left.
        if self.lead.key.is_none() {
            self.lead.key = self.selection.lead().filter(|key| self.index_of(key).is_some()).cloned();
        }
        (self.lead_at_read, self.renaming_at_read) = (self.lead.key.clone(), self.renaming.key.clone());
        // The rows view holds the offset (`rt/items.rs`): step 5 reads it from the collection's build; a bound
        // offset is the app's.
        let bound = comp.scroll().and_then(|bind| match bind.get() {
            Some(Mixed::Same(pos)) => Some(pos),
            _ => None,
        });
        self.scroll_bound = bound.is_some();
        let bound = bound.filter(|_| self.scrolls).unwrap_or_default();
        (self.offset, self.offset_x) = (bound.y, bound.x);
        self.offset_at_read = self.offset;
        self.offset_x_at_read = self.offset_x;
    }

    /// Step 5 in both runs: what the rows take in the room `at` gives.
    fn pass_extent(&mut self, comp: &mut C, at: &Measuring<'_, '_>, _style: &C::Style, _shown: Option<Arc<ValueOf<C>>>) -> Vec2 {
        let id = at.resolved.id;
        #[cfg(feature = "testing")]
        super::measure::counts::count(&super::measure::counts::COLLECTION_MEASURES, id);
        self.record_largest(comp, at, id);
        self.items_extent(comp, at, id)
    }

    fn sized(&self, comp: &C, size: Vec2) -> Vec2 {
        let sizing = comp.props(Internal::new()).sizing;
        // A collection that measured its width from its content takes that width; the column it sits in holds it.
        // Otherwise it fills the width its room gives.
        let wide = self.content_sized(comp) || self.from_content.0 || !self.room.x.is_finite();
        let width = if wide { size.x } else { self.room.x };
        let (height, tall) = match (self.scrolls && self.room.y.is_finite(), sizing) {
            (true, Sizing::Fill | Sizing::FillHeight) if !self.from_content.1 && !self.capped => (self.room.y, false),
            (true, Sizing::Fill | Sizing::FillHeight) => (size.y.min(self.room.y), true),
            (true, Sizing::Content | Sizing::FillWidth) => (size.y.min(self.room.y), true),
            (false, _) => (size.y, true),
        };
        self.asked.set(Some(Vec2::new(if wide { size.x } else { 0.0 }, if tall { self.rows_asked } else { 0.0 })));
        Vec2::new(width, height)
    }

    fn asked(&self) -> Option<Vec2> {
        self.asked.get()
    }

    /// The surface the props name, under the header and the rows, as a container's lies under its regions, and a live
    /// marquee over the rows.
    fn paint(&self, comp: &C, ui: &mut PaintUi<'_>, rect: Rect) {
        if let Some(kind) = comp.props(Internal::new()).surface {
            ui.draw().surface(rect, kind, crate::style::Corners::All);
        }
        if let Some(layout) = self.layout.as_deref() {
            let offset = ScrollPos { x: self.offset_x, y: self.offset };
            self.paint_marquee(ui, layout, (self.below_header(rect), offset, ui.env.direction.is_rtl()));
        }
    }

    /// The member rows' looks this run recorded; empty for a collection of band rows.
    fn take_member_looks(&mut self) -> Vec<crate::contract::rt::items::MemberLooks> {
        std::mem::take(&mut self.member_looks)
    }

    /// A collection whose rows run along X is one line; one whose rows run along Y has no line of its own.
    fn first_line(&self, comp: &C, height: f32) -> Option<f32> {
        (comp.items().overflow == Axis::X).then_some(height / 2.0)
    }

    fn geometry(&mut self, _: &C, _mcx: &crate::contract::MeasureCx<'_, C>, (_, content): (Rect, Rect), _rtl: bool) -> Option<Rc<dyn std::any::Any>> {
        let view = RowsView::new(self.below_header(content), ScrollPos { x: self.offset_x, y: self.offset }, self.scrolls);
        let layout = self.layout.take()?;
        let mut band = Vec::new();
        view.band_rows(&*layout, &mut band);
        let (_, order) = self.held_rows(&layout, band);
        let rects: Vec<(C::Key, Rect)> = order.iter().map(|&at| (self.source.key(at), view.row_rect(&*layout, at))).collect();
        self.row_parts.clear();
        for (&at, (key, rect)) in order.iter().zip(&rects) {
            let shown = rect.intersect(view.rect);
            if C::MEMBERS && !self.source.section_stop(at) && shown.is_positive() {
                self.row_parts.push((key_hash(key), at, shown));
            }
        }
        self.layout = Some(layout);
        Some(Rc::new(Rows { rects, offset: view.offset, view: view.rect }))
    }

    /// The header's parts and the member rows' parts. The rows' scroll bar is the rows view's; the edge bands are parts
    /// of the band rows (`edge.rs`).
    fn parts(&mut self, comp: &mut C, _: Rect, pcx: &mut PartsCx<'_, C>) {
        self.header.parts(pcx, self.offset_x as f32);
        self.row_parts(pcx);
        self.notch = comp.items().wheel_notch(pcx.tokens.typography.body.line_height);
    }

    /// The rows' wheel is the rows view's (`rt/items.rs`): a wheel step moves the content node in layout and runs
    /// nothing. A collection that senses the wheel itself (a tab strip stepping its tabs) takes it on its own node.
    fn sensed(&mut self, _comp: &mut C, cx: &mut Cx<'_, C>) {
        cx.core.collection_selection = Some(Box::new(self.selection.clone()));
    }

    fn updated(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        let rect = self.rows_rect(cx);
        let view = rect.height();
        let rtl = cx.core.flow.is_rtl();
        let unclamped = self.offset;
        self.offset = self.offset.clamp(0.0, self.max_offset(view));
        // The rows view moves by as much as the anchor moved the offset and the clamp kept, so the offset the rows are
        // placed at is the one the rows view lays them out at: rows that fit after an insert above the first row in view
        // stay at the top, and a cut at the end of rows scrolled to their end moves them down once.
        self.keep_place -= (unclamped - self.offset) as f32;
        let header_held = self.header_step(cx);
        self.offset_x = self.offset_x.clamp(0.0, f64::from((self.content.x - rect.width()).max(0.0)));
        // On the model the lead is the list's cell, which the input calls move: the run's own steps start from it.
        if let Some(run) = &self.model {
            self.lead.key.clone_from(&run.lead);
        }
        self.take_model_sweep();
        self.open_lead(comp);
        self.follow_lead_source(comp);
        // A lead set in place (from the selection, `open_lead`, a row that left) has not rested yet: a lead that comes
        // back to a row it rested on before reports the rest again.
        if self.lead.rested != self.lead.key {
            self.lead.rested = None;
        }
        let lead_at = self.lead.key.as_ref().and_then(|key| self.index_of(key));
        let props = comp.items().clone();
        let Some(layout) = self.layout.take() else { return };
        let offset = ScrollPos { x: self.offset_x, y: self.offset };
        let at = Placement { rect, offset, rtl };
        // A key on the model moved the lead out of view since the last run: the rows scroll to it.
        if let Some(key) = self.model.as_mut().and_then(|run| run.reveal.take())
            && let Some(lead) = self.index_of(&key)
        {
            self.reveal_with(&layout, lead);
        }
        // A press lands on the rows the user saw: the rows view's kept offset, which only layout moves.
        self.presses_in_order(comp, cx, &props, &layout, at);
        if props.select_under_drag {
            self.drag_select(comp, cx, &layout, at);
        }
        self.drag_step(comp, cx, &layout, (rect, offset, rtl), &props);
        self.marquee_step(comp, cx, &layout, (rect, offset, rtl), &props);
        self.edge_glide();
        if props.hover_lead != HoverLead::Off {
            self.hover_lead(comp, cx, &layout, at, props.hover_lead);
        }
        self.navigate(comp, cx, &layout, view, header_held);
        self.switch_page(comp, cx, &props, &layout);
        let lead_at = self.lead.key.as_ref().and_then(|key| self.index_of(key)).or(lead_at);
        if matches!(props.select, crate::contract::SelectMode::Multi | crate::contract::SelectMode::Cells)
            && !header_held
            && self.renaming.key.is_none()
            && cx.core.intents.untaken(&Intent::Cancel)
            && !self.placed().rows().is_empty()
            && cx.core.intents.take(Intent::Cancel)
        {
            self.change(craft_behavior::SelectionChange::Clear);
        }
        self.intent_actions(comp, cx, &props, lead_at, header_held);
        self.context_key(cx, &layout, at, lead_at);
        self.delete_key(cx, &props, lead_at);
        self.toggle_by_access(cx, &layout, at);
        self.node_by_access(comp, cx, &props, &layout, at);
        self.reorder_and_rename(comp, cx, &props, lead_at);
        self.requested_rename(comp, cx, &props, &layout);
        self.pressed_rename(comp, cx, &props);
        self.requested_reveal(comp, &layout);
        self.type_ahead(comp, cx, &layout, lead_at);
        request::record_lead(cx.context(), cx.core.id, self.lead.key.as_ref().and_then(|key| self.index_of(key)));
        if let Some(at) = self.page_reveal.take().filter(|&at| layout.shown(at)) {
            cx.core.reveal = Some(self.screen(&layout, rect, at, ScrollPos::default(), rtl));
        }
        self.refresh_instance(&props, &layout, at, cx);
        self.layout = Some(layout);
    }

    /// A delivery visit runs step 9 on the presses the collection's instance delivered (a run takes them in its own
    /// step 9), with the layout the rows were shown in, and keeps what it changed: the lead, the press state and the
    /// rename. The selection goes through the apply step after it; the rows show the change when the content runs.
    fn delivered(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        if !cx.core.run.settled {
            return;
        }
        if self.layout.is_none() {
            self.layout.clone_from(&self.previous);
        }
        self.updated(comp, cx);
        let id = cx.core.id;
        *cx.core.memory.session::<Lead<C::Key>>(sub(id, "lead")) = self.lead.clone();
        *cx.core.memory.session::<Drags<C::Key>>(sub(id, "drags")) = self.drags.clone();
        *cx.core.memory.session::<Renaming<C::Key>>(sub(id, "rename")) = self.renaming.clone();
    }

    fn apply(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) -> bool {
        if self.selection == self.selection_at_read {
            return false;
        }
        let id = cx.core.id;
        match comp.selection() {
            Some(mut bind) => {
                let (label, doc_key) = (cx.core.label_arc(), cx.core.resolved.doc_key);
                let before = self.selection_at_read.clone();
                bind.apply(&EditEvent::set(Mixed::Same(before), self.selection.clone(), label, doc_key));
                true
            }
            None => {
                cx.core.memory.session::<Held<C::Selection>>(sub(id, "selection")).0 = self.selection.clone();
                false
            }
        }
    }

    /// Step 13 on rt (docs/contract-rt.md 15.5): the band rows as nodes in the rows view, or the member rows as parts
    /// of the collection's node; the header, the empty state and the marquee. It runs whenever the collection's scope
    /// build reaches it, as a container's body does, so the item fn sees the app's rows; a row whose key and facts
    /// hold keeps its node and runs nothing.
    fn content(&mut self, comp: &mut C, ui: &mut Ui, env: &Env, cx: &mut Cx<'_, C>, values: &AppValues) {
        // The lead as this run left it: the rest timer reads the lead row's hover, which only the build's Id map reaches.
        self.rest_lead(ui, cx);
        let Some(mut layout) = self.layout.take() else { return };
        let (id, ctx) = (cx.core.id, ui.ctx().clone());
        let rect = self.rows_rect(cx);
        let surface = comp.props(Internal::new()).surface;
        let rtl = env.direction.is_rtl();
        // The rows sit on the surface the collection paints, else on the one the collection sits on.
        let own = surface.or_else(|| cx.style.surface().and_then(|look| look.kind_in(&cx.core.state)));
        let base_env = Self::rows_env(comp, env, id, cx.core.resolved.size, own).derive(|scoped| scoped.extend_values(values));
        let known = self.known(comp, false);
        let view = RowsView::new(rect, ScrollPos { x: self.offset_x, y: self.offset }, self.scrolls);
        // A key move, a rename request or `Collection::reveal` brings its row into view by the rows view's glide,
        // aimed from the kept extents.
        let reveal = self.revealing.take().and_then(|at| view.reveal(&*layout, at));
        let sheet = Self::selects_cells(comp);
        let columns: Vec<u64> = match layout.grid() {
            Some(grid) => grid.sections.iter().flat_map(|section| section.columns.clone().map(u64::from)).collect(),
            None => (0..layout.column_count() as u64).collect(),
        };
        let grid = layout.grid().map(|grid| self.grid_screen(&layout, grid, view.rect, rtl));
        let mut band = Vec::new();
        view.band_rows(&*layout, &mut band);
        // The rows a gesture holds (the lead, the anchor, the renamed and the grabbed row) are built though out of the
        // band: their key handling and editor live on their nodes.
        let (_, order) = self.held_rows(&layout, band);
        self.visible = order.iter().copied().min().unwrap_or(0)..order.iter().copied().max().map_or(0, |last| last + 1);
        if self.scrolls && !ui.is_measuring() {
            let top = view.offset.y as f32;
            self.anchor = order
                .iter()
                .map(|&at| (at, layout.rect(at, ScrollPos::default())))
                .filter(|(_, row)| row.max.y > top)
                .min_by(|(_, a), (_, b)| a.min.y.total_cmp(&b.min.y))
                .map(|(at, row)| (self.source.key(at), row.min.y));
            cx.core.memory.session::<Anchor<C::Key>>(sub(id, "anchor")).0 = self.anchor.clone();
        }
        // A section row the component declares as its own `section_part` reports its own node; any other one is the
        // collection's sub-node: a heading named by the row's text.
        self.sub_nodes.clear();
        self.claims.clear();
        let sections: Vec<usize> = order.iter().copied().filter(|&at| self.source.section_stop(at) && layout.shown(at)).collect();
        for at in sections {
            if crate::contract::cx::Pointer::part_if_declared(cx, super::section_part(&self.source.key(at))).is_none() {
                let row = self.screen(&layout, rect, at, view.offset, rtl);
                self.report_section_node(at, row, cx.core.resolved.enabled, cx.core.rect.min);
            }
        }
        self.header.paint(ui, cx, comp, env, id, rtl);
        let len = self.source.len();
        let tree = matches!(layout.nav(), craft_behavior::NavShape::Tree);
        let focused = cx.core.focus.focused;
        let striped = comp.items().striped;
        let mut stripe: Option<(usize, usize)> = None;
        let placed = known.placed.clone();
        let menu_open = self.drags.menu.is_some();
        let fit = self.header.fit.as_ref().map(|(column, _)| column.clone());
        let mut fit_widest = 0.0_f32;
        let aligns = self.header.aligns();
        let mut shown_rows: Vec<ShownRow<C::Key>> = Vec::with_capacity(order.len());
        let mut members = Vec::new();
        let mut moved = false;
        let size = layout.content_size();
        let extent = Vec2::new(size.x as f32, size.y as f32);
        // The rows view scrolls along the axis the rows overflow; a sheet's sideways scroll is shared with its header.
        let scroll = self.scrolls.then(|| if self.overflow == Axis::X { Scroll::horizontal() } else { Scroll::vertical() });
        // A bound offset is the app's: it sets the rows view's. While the rows view glides, step 5 took the offset the
        // glide paid out and the settle step writes it back, so the jump never pulls the glide back.
        let jump = (self.scrolls && self.scroll_bound).then(|| Vec2::new(self.offset_x as f32, self.offset as f32));
        // A marquee follows the glide under it: the rows view's offset is read tracked, one run per glide frame. A
        // drag's drop zones follow it with no run (`Kept::drop_map`), and its mark moves with the rows' content node.
        let follow = self.drags.edge_rate != 0.0 && self.drags.marquee.is_some();
        let zones = cx.core.run.drop_map.borrow().clone();
        // The mark of the drop under the drag, drawn over the rows: the zones keep it, so a settled pass draws it too.
        let drop_mark = zones.as_ref().and_then(|zones| zones.borrow().mark.clone());
        let mark_env = env.clone();
        // A drag's or marquee's edge scroll is a glide of the rows view: ui-rt moves the rows in layout each frame and
        // runs nothing until the glide brings unbuilt rows into the band or the rate changes.
        self.middle_scroll(comp, ui, cx);
        if let Some(velocity) = self.glide.take() {
            crate::contract::rt::scroll::glide(ui.build_cx(), id, velocity);
        }
        // The zones set the edge glide between runs, and the rows view marks the run (a read of `stale`) when the rows
        // it moves change the result under the still pointer.
        if let Some(zones) = &zones {
            let stale = ui.build_cx().slot("craft-drop-stale", || 0u32);
            stale.get(ui.build_cx());
            let mut map = zones.borrow_mut();
            map.glide = crate::contract::rt::scroll::glide_cell(ui.build_cx(), id);
            map.stale = Some(stale);
        }
        // Each band row is visited once: a row whose versioned inputs and rect hold since its last build keeps its
        // node unbuilt (`KeptRow`), the others are built. A child the build no longer produces (the editor of a rename
        // that ended, a row that left the band) goes.
        let mut next_kept = HashMap::new();
        let keep_place = self.keep_place;
        let (on_model, mut offset_cell) = (self.model.is_some(), None);
        // On the model what every band row shares is built once and compared with the last run's as one value: a kept
        // row's placement then allocates nothing, and only a change of it changes every row's props. The gestures'
        // keys are compared the same way: a gesture that moves changes its old and new key's rows alone.
        let common = if on_model && !ui.is_measuring() {
            let cells = self.band_cells(&*layout, &order);
            let common = self.row_common(&ctx, id, &cx.core.env, cells, (cx.core.resolved.enabled, striped));
            let gestures = super::model::GestureKeys {
                grabbed: self.drags.grabbed.clone(),
                menu: self.drags.menu.as_ref().map(|request| request.key.clone()),
                renaming: known.renaming.clone(),
                keyed: self.keyed_activation.clone(),
            };
            self.model.as_mut().map(|model| {
                model.gestures(gestures);
                model.band(common)
            })
        } else {
            None
        };
        let toggle_count = self.header.toggle_columns().count();
        self.claims.reserve(order.len() * toggle_count);
        // On the model every band row has the cells of `common`: the toggle columns among them are each row's claims.
        let band_model = on_model && self.app.is_some() && common.is_some();
        let claimed_columns: Vec<craft_behavior::ColumnKey> = match &common {
            Some(common) => {
                self.header.toggle_columns().map(|(column, _)| column).filter(|column| common.cells.iter().any(|(held, _)| held == column)).collect()
            }
            None => Vec::new(),
        };
        // The cells of the row being placed, one buffer for the run.
        let mut row_cells: Vec<(craft_behavior::ColumnKey, Rect)> = Vec::new();
        // The window's id map, which takes the place in the set of each band row off the model.
        let node_ids = (!ui.is_measuring() && !band_model).then(|| crate::contract::rt::ids::NodeIds::of(ui.build_cx())).flatten();
        // On the model the content node keeps the rows its build does not reach: a row whose props, room and env hold
        // is left unreached and placed by its index (`RowPlaces`); a key that leaves drops its row (`drop_left`).
        let (mut placed_keys, mut band_nodes, mut first_key, mut editor) = (Vec::new(), Vec::new(), None, None);
        let first_before = self.model.as_ref().and_then(|model| model.first_placed());
        let mut place_rows = |ui: &mut Ui, facts: Option<&RowFacts>| {
            if on_model && facts.is_some() {
                ui.build_cx().keep_unreached();
            }
            for at in order {
                if self.source.section_stop(at) {
                    continue;
                }
                let key = self.source.key(at);
                let hash = key_hash(&key);
                let item_id = sub(id, ("key", hash));
                let row = view.row_rect(&*layout, at);
                let odd = striped && {
                    let run = self.stripe_run(stripe, at);
                    stripe = Some((at, run));
                    run.is_multiple_of(2) && !self.source.is_section(at)
                };
                let (known_state, mut flags) = self.known_row(at, &known, odd);
                // What the measure step measured the row under: its known state, before this pass's gestures.
                let measuring = (layout.is_auto(at) && !layout.auto_widths()).then(|| (known_state.clone(), flags));
                // Hover is the row's own `Hovered` fact, read in its paint: never a row fact, so a hover runs nothing.
                let state = RowState {
                    dragging: self.drags.grabbed.as_ref() == Some(&key),
                    menu_open: self.drags.menu.as_ref().is_some_and(|request| request.key == key) && menu_open,
                    activated_by_key: self.keyed_activation.as_ref() == Some(&key),
                    ..known_state
                };
                // A list that never takes key focus (a popup list: the host forwards its keys) shows its lead always.
                flags.set(crate::style::Flags::LEAD, state.lead && (focused || !comp.items().focus_on_press));
                flags.set(crate::style::Flags::DRAGGING, state.dragging);
                // A band row on the model takes its cells from the spans every band row shares (`RowCommon::cells`).
                if !(band_model && facts.is_some()) || cfg!(debug_assertions) {
                    row_cells.clear();
                    layout.cells(at, ScrollPos::default(), &mut row_cells);
                    for (_, cell) in &mut row_cells {
                        *cell = cell.translate(view.content_origin().to_vec2());
                    }
                }
                let position = self.row_position(at, columns.len(), tree);
                if sheet && let Some(facts) = facts {
                    facts.put_cells(ui.build_cx(), item_id, self.cell_flag_list(&placed, at, &columns, focused));
                }
                // On the model the row is a view keyed by its key: kept, it moves to its rect without a run; its own
                // memo of its selected and lead facts is a paint fact of its item, so a flip repaints it and runs nothing.
                if let (Some(model), Some(facts), Some(app), Some(common)) = (&self.model, facts, self.app, &common) {
                    #[cfg(feature = "testing")]
                    if model.names(&key) {
                        super::measure::counts::count(&super::measure::counts::ROWS_NAMED, item_id);
                    }
                    // The collection claims the parts of the row's toggle cells, which the row reports under its cells.
                    self.claims.extend(claimed_columns.iter().map(|column| super::TOGGLE_CELL.at(key_hash(&(&key, column)))));
                    debug_assert!(
                        row_cells.len() == common.cells.len()
                            && row_cells.iter().zip(&common.cells).all(|((column, cell), (held, span))| {
                                column == held
                                    && (cell.left() - row.left() - span.min).abs() < 0.01
                                    && (cell.right() - row.left() - span.max).abs() < 0.01
                            }),
                        "a band row on the model has the cell spans every band row shares"
                    );
                    let renaming = state.renaming;
                    let place = super::model::RowPlace {
                        item: item_id,
                        rect: row,
                        gesture: super::model::RowGesture {
                            dragging: state.dragging,
                            menu_open: state.menu_open,
                            renaming,
                            activated_by_key: state.activated_by_key,
                        },
                        order: super::model::OrderFacts {
                            current: state.current,
                            open: state.open,
                            sub_row: state.sub_row,
                            depth: self.source.paint_depth(at),
                            has_children: self.source.has_children(at),
                            section: self.source.is_section(at),
                            enabled: self.source.enabled(at),
                        },
                        paint: flags & (crate::style::Flags::STRIPED | crate::style::Flags::UNDIVIDED),
                    };
                    // The row declares the band of the edge line at its top: the run reads the order for it, never the
                    // modifiers or the cursor.
                    let above = self.edge_above(&*layout, at);
                    // A row is shown when it enters, its props may differ (`names`), its room or env moved or a cell
                    // write marked it; any other row stays unreached. Only the rows entering or leaving the first
                    // place write their `first` cells (an entering row makes its cell false).
                    if state.first {
                        first_key = Some(hash);
                    }
                    let first = (state.first || first_before == Some(hash)).then_some(state.first);
                    let (node, shown) = model.place_row(ui, app, (key.clone(), hash), place, common, above, (model.names(&key), first));
                    if shown {
                        ui.build_cx().count_band_row();
                    }
                    // The row's place in the set goes to its item's access node through the placement (`RowPlaces`).
                    if let Some(node) = node {
                        band_nodes.push(BandPlace { node, at, item: item_id, place: position });
                    }
                    placed_keys.push(hash);
                    // The rename editor is the collection's, over the label the row's closure told: its end is the
                    // run's event.
                    if renaming {
                        let label = model.label(item_id, row);
                        self.rename_row(comp, ui, (&ctx, id, &cx.core), (at, &key), label);
                        editor = ui.build_cx().last_child().zip(node);
                    }
                    continue;
                }
                ui.build_cx().count_band_row();
                let cells = std::mem::take(&mut row_cells);
                let measure_inputs = measuring.and_then(|(known, known_flags)| self.row_inputs(comp, at, (&known, known_flags), &cells).versioned());
                let column_keys: Vec<craft_behavior::ColumnKey> = cells.iter().map(|(key, _)| key.clone()).collect();
                let toggle_keys: Vec<craft_behavior::ColumnKey> = self.header.toggle_columns().map(|(key, _)| key).collect();
                // On the model the toggle cells' state is the band row's memo's: the run reads none of it.
                let closed_toggles: Vec<craft_behavior::ColumnKey> =
                    toggle_keys.iter().filter(|key| !self.toggle_shown_open(at, key)).cloned().collect();
                // A band row reports the toggles of the collection's toggle columns under its own cells; a member
                // has no node to report them under.
                let toggle_nodes = match facts {
                    Some(_) => self.toggle_cell_nodes(&ctx, id, (at, &key), (cells.as_slice(), cx.core.resolved.enabled), &cx.core.env),
                    None => Vec::new(),
                };
                let row_facts = ItemFacts {
                    item: item_id,
                    flags,
                    columns: column_keys,
                    toggles: toggle_keys,
                    toggle_keys: self.header.toggle_keys(),
                    closed_toggles,
                    aligns: aligns.clone(),
                    menu_open: state.menu_open,
                    toggle_nodes,
                    paint_flags: Vec::new(),
                    edge: None,
                };
                let shown_cells = cells.clone();
                // The row's facts reach it before it is built: a change marks the row, and a marked row is built. Its
                // place in the set goes to its access node alone, kept or built: an insertion above it runs nothing in it.
                if let Some(facts) = facts {
                    facts.put(ui.build_cx(), item_id, row_facts);
                    if let Some(ids) = &node_ids {
                        ids.set_place(ui.build_cx(), item_id, position);
                    }
                }
                let inputs = self.row_inputs(comp, at, (&state, flags), &cells);
                macro_rules! item_cx {
                    ($cells:expr) => {
                        ItemCx {
                            key: &key,
                            at,
                            rect: row,
                            row: state.clone(),
                            depth: self.source.depth(at),
                            set: position,
                            row_index: at,
                            row_count: len,
                            column_count: columns.len(),
                            env: cx.core.env,
                            id: sub(item_id, "item"),
                            cells: $cells,
                            grid: grid.as_ref(),
                            tip: None,
                            detail: None,
                            openers: Vec::new(),
                            item: item_id,
                            memory: &mut *cx.core.memory,
                        }
                    };
                }
                // A band row whose source version and collection inputs hold since its last build keeps its node,
                // unbuilt (15.5): no item fn, no measure, no key. What the collection reads of its output is what
                // that build left.
                if facts.is_some()
                    && fit.is_none()
                    && !state.renaming
                    && let Some(kept) = self.sizes.kept.get(&hash).filter(|kept| kept.inputs.keeps(&inputs) && kept.rect == row).cloned()
                    && crate::contract::rt::run::keep_row(ui, item_id, row)
                {
                    #[cfg(debug_assertions)]
                    {
                        let mut icx = item_cx!(cells);
                        let built = Props::id(comp.dress((self.item)(&key, &mut icx), &state), item_id);
                        drop(icx);
                        debug_assert!(
                            crate::contract::rt::run::kept_row_key_holds(ui, item_id, built),
                            "a band row kept by its source's row_version builds another row: the version misses one of its inputs"
                        );
                    }
                    self.slow_click_label(&key, kept.label);
                    shown_rows.push(ShownRow::new(key.clone(), item_id, row, shown_cells));
                    if let Some(shown) = shown_rows.last_mut() {
                        shown.openers = self.item_openers(ui, cx.core.input(), cx.core.resolved.enabled, kept.openers.clone());
                    }
                    next_kept.insert(hash, kept);
                    continue;
                }
                let mut icx = item_cx!(cells);
                #[cfg(feature = "testing")]
                super::measure::counts::count(&super::measure::counts::ROW_ITEMS, item_id);
                ui.build_cx().count_item_fn();
                let item = (self.item)(&key, &mut icx);
                let mut item = comp.dress(item, &state);
                let tip = icx.tip.take();
                let detail = icx.take_detail(layout.is_auto(at));
                let openers = std::mem::take(&mut icx.openers);
                drop(icx);
                item = Props::id(item, item_id);
                let kept_openers = openers.clone();
                // An auto row takes the height its measure gives at the row's width; a kept row answers from its size
                // cache and runs nothing. A height other than the layout's moves the rows after it: the collection
                // builds again in this frame, laid out by the new heights.
                let built_at = row;
                let mut row = row;
                if layout.auto_widths() {
                    let widths = Vec2::new(item.measure_in(ui, Proposal::Ideal).x, item.measure_in(ui, Proposal::Min).x);
                    self.sizes.keep_shown_widths(hash, widths);
                    Arc::make_mut(&mut layout).set_width(at, widths.x, widths.y);
                    let wide = view.row_rect(&*layout, at);
                    moved |= wide != row;
                    row = wide;
                }
                if layout.is_auto(at) && detail.is_none() {
                    // The height the measure step took at this width serves: the row is not measured twice.
                    let tolerance = measure_tolerance(ui.pixels_per_point());
                    let measured = match self.sizes.height_at(hash, row.width(), measure_inputs.as_ref(), tolerance) {
                        Some(height) => height,
                        None => {
                            let measured = item.measure_in(ui, Proposal::Width(row.width())).y;
                            self.sizes.keep_shown_height(hash, Vec2::new(row.width(), measured));
                            self.sizes.measured_under(hash, measure_inputs);
                            let fit = rows::fits(&item).then_some(row.width());
                            if self.sizes.keep_shown_fit(hash, fit) {
                                Arc::make_mut(&mut layout).set_fit(at, fit);
                            }
                            measured
                        }
                    };
                    if measured != row.height() {
                        let held = Arc::make_mut(&mut layout);
                        held.set_height(at, measured);
                        moved = true;
                        row = view.row_rect(&*layout, at);
                    }
                }
                if let Some(column) = &fit {
                    fit_widest = fit_widest.max(self.cell_width(&mut item, ui, hash, column).unwrap_or_default());
                }
                // A member has no node of its own: it reports as a sub-node of the collection's.
                let row_node = if C::MEMBERS { super::members::item_node(id, &key) } else { item_id };
                shown_rows.push(ShownRow::new(key.clone(), row_node, row, shown_cells.clone()));
                let Some(facts) = facts else {
                    debug_assert!(tip.is_none() && detail.is_none(), "a member of a collection's run takes no rich tooltip and no detail body");
                    let shown = shown_rows.len() - 1;
                    members.push(Member { at, key, item, row, clip: rect, flags, position, renaming: state.renaming, openers, shown });
                    continue;
                };
                let has_detail = detail.is_some();
                let out = match tip {
                    Some(tip) => item.show_at_with_tip(ui, row, tip),
                    None => item.show_at(ui, row),
                };
                if let Some(body) = detail {
                    // The body's stops follow the leaf's: it shows inside the item's scope, under the leaf.
                    let below = Rect::from_min_size(Pos2::new(row.min.x, row.max.y), Vec2::new(row.width(), f32::INFINITY));
                    let total = ui.scope_builder(UiBuilder::new().max_rect(below).id_salt(sub(item_id, "detail")), |body_ui| {
                        body(body_ui);
                        row.height() + body_ui.min_rect().height()
                    });
                    if total != row.height() {
                        self.sizes.keep_shown_height(hash, Vec2::new(row.width(), total));
                        Arc::make_mut(&mut layout).set_height(at, total);
                        moved = true;
                    }
                }
                let label = out.label_rect().unwrap_or(row);
                self.slow_click_label(&key, label);
                if let Some(shown) = shown_rows.last_mut() {
                    shown.openers = self.item_openers(ui, cx.core.input(), cx.core.resolved.enabled, openers);
                }
                self.report_item_output(cx.core, id, &key, out);
                // A row with a detail body is built whenever the content runs (its body is not a node). A row shown at
                // another rect than the one its cells were taken at is built again in the next round (its height or
                // width moved): its node holds the cells of the old rect. Neither is kept by its inputs.
                if !has_detail && row == built_at {
                    next_kept.insert(hash, KeptRow { inputs, rect: row, label, openers: kept_openers });
                }
                if state.renaming {
                    self.rename_row(comp, ui, (&ctx, id, &cx.core), (at, &key), label);
                }
            }
            if let (Some(model), Some(facts), true) = (&self.model, facts, common.is_some()) {
                let shown_editor = editor.take().map(|(editor, row)| (row, editor));
                let ended = (std::mem::take(&mut placed_keys), first_key, shown_editor.map(|(_, editor)| editor));
                model.drop_left(ui, ended, |hash| facts.forget(sub(id, ("key", hash))));
                let rows = Arc::clone(&layout);
                let stamp = (Arc::as_ptr(&layout) as *const () as usize, extent);
                let rect = Rc::new(move |at: usize| rows.rect(at, ScrollPos::default()));
                facts.place_by_index(RowPlaces { rows: std::mem::take(&mut band_nodes), rect, stamp, editor: shown_editor });
            }
        };
        Env::run_in(ui, base_env.clone(), |ui| {
            if C::MEMBERS {
                place_rows(ui, None);
                // Member rows are parts of the collection's node: the mark goes over them there.
                if let Some((mark, preview)) = &drop_mark {
                    let draw = ui.draw();
                    let canvas = draw.canvas();
                    canvas.over(|| crate::contract::ghost::record_drop_mark(&draw, canvas, &mark_env.tokens, &mark_env.view(), *mark, preview));
                }
            } else {
                let offset_out = on_model.then_some(&mut offset_cell);
                rows_view(ui, view, (scroll, jump, follow, keep_place, zones.clone()), extent, offset_out, |ui, facts| {
                    if let Some(at) = reveal {
                        ui.flow.reveal = Some(at);
                    }
                    place_rows(ui, Some(facts));
                    if let Some((mark, preview)) = &drop_mark {
                        let draw = ui.draw();
                        let canvas = draw.canvas();
                        canvas.over(|| crate::contract::ghost::record_drop_mark(&draw, canvas, &mark_env.tokens, &mark_env.view(), *mark, preview));
                    }
                });
            }
        });
        if !ui.is_measuring() {
            self.sizes.kept = next_kept;
        }
        if let Some(cell) = offset_cell {
            cx.core.instance(ItemsInstance::default).offset_cell = Some(cell);
        }
        if C::MEMBERS {
            Env::run_in(ui, base_env, |ui| self.show_members(comp, ui, cx, ((&ctx, id, rtl), env), members, &mut shown_rows));
        }
        if moved && !ui.is_measuring() {
            ui.build_cx().rebuild();
        }
        if self.header.fit.is_some() {
            self.header.apply_fit(ui, &cx.core.env, fit_widest);
            self.take_column_events();
        }
        self.shown = shown_rows;
        cx.core.grid = crate::contract::GridPlace::grid(len, columns.len());
        self.content = extent;
        // The renamed item left the source (removed, renamed or hidden by the app, or folded away): its editor is
        // gone, so the rename ends rather than waiting for the item to return and open the old draft again.
        if let Some(key) = self.renaming.key.clone()
            && !self.ended_rename
            && !ui.is_measuring()
            && self.index_of(&key).is_none()
        {
            let before = Rename { key, name: self.renaming.draft.clone() };
            self.events.push(CollectionEvent::Rename(EditEvent::cancel(self.renaming.gesture, CancelReason::Removed, Some(Mixed::Same(before)))));
            self.ended_rename = true;
        }
        if self.ended_rename {
            // The rows of this pass were built with the rename's state: the next round builds the renamed row again,
            // without its editor, whatever the round reaches.
            if !ui.is_measuring() {
                ui.build_cx().rebuild();
            }
            self.renaming = Renaming::default();
            if let Some(shared) = self.model.as_ref().and_then(|run| run.shared.as_ref()) {
                shared.state.renaming.borrow_mut().take();
            }
            if self.refocus {
                ui.request_focus(focus::FocusTarget::Id(id));
            }
            self.refocus = false;
        }
        if self.source.is_empty() {
            let mut open = true;
            ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(sub(id, "empty")), |empty_ui| {
                Env::run_in(empty_ui, env.derive(|scoped| scoped.extend_values(values)), |empty_ui| {
                    let (resolved, view) = (cx.core.resolved, cx.core.env);
                    let mut bcx = BodyCx::new(sub(id, "body"), view, resolved, rect, &mut *cx.core.memory, &mut open, None, None);
                    comp.empty(empty_ui, &mut bcx);
                });
            });
        }
        self.layout = Some(layout);
    }

    fn settle(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        let id = cx.core.id;
        // A collection's focus move reveals through its lead (`page_reveal`), never the collection's whole rect. A
        // header cell's reveal moves the sideways offset the header and the rows share, to show the whole cell.
        if let Some(part) = cx.core.focus.part.filter(|_| cx.core.focus.focused)
            && self.scrolls
            && let Some(by) = self.header.reveal_x(part, cx.core.flow.is_rtl())
        {
            let max = f64::from((self.content.x - self.rows_rect(cx).width()).max(0.0));
            self.offset_x = (self.offset_x + by).clamp(0.0, max);
        }
        // A bound offset is the app's: the read took it, and a move of this run goes back through the binding.
        if self.scrolls
            && self.scroll_bound
            && (self.offset != self.offset_at_read || self.offset_x != self.offset_x_at_read)
            && let Some(mut bind) = comp.scroll()
        {
            let (label, doc_key) = (cx.core.label_arc(), cx.core.resolved.doc_key);
            let (before, after) = (ScrollPos { x: self.offset_x_at_read, y: self.offset_at_read }, ScrollPos { x: self.offset_x, y: self.offset });
            bind.apply(&EditEvent::set(Mixed::Same(before), after, label, doc_key));
        }
        *cx.core.memory.session::<Lead<C::Key>>(sub(id, "lead")) = self.lead.clone();
        self.keep_layout(cx, id);
        let requests = std::mem::take(&mut cx.core.column_requests);
        if !requests.is_empty() {
            self.header.apply_requests(cx.context(), requests, cx.core.flow.is_rtl());
            self.take_column_events();
        }
        if let Some(before) = self.column_layout_at_read.take()
            && *self.header.layout() != before
            && let Some(mut bind) = comp.column_layout()
        {
            let (label, doc_key) = (cx.core.label_arc(), cx.core.resolved.doc_key);
            bind.apply(&EditEvent::set(Mixed::Same(before), self.header.layout().clone(), label, doc_key));
        }
        *cx.core.memory.session::<HeaderMemory>(sub(id, "columns")) = self.header.persist();
        // The menu a request of this pass asks for opens after the collection shows, so it counts as open in this
        // pass; an older request goes once no menu hung from the collection is open.
        let asked = self.events.iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_)));
        if !asked && !crate::contract::overlay::container_open::opened_from(cx.context(), id) {
            self.drags.menu = None;
        }
        *cx.core.memory.session::<Drags<C::Key>>(sub(id, "drags")) = self.drags.clone();
        self.header.report(cx, &mut self.sub_nodes);
        *cx.core.memory.session::<Renaming<C::Key>>(sub(id, "rename")) = self.renaming.clone();
        self.outputs(comp, cx);
    }

    /// A kept collection reports what its last run left (the drop preview, the latch, the menu request) with the rows
    /// this build reached; it has no events of its own.
    fn settled(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        // Its step 5 and content ran on what the read step took: the row sizes, kept rows and layout go back. The
        // content took the rename editor's input, which may have ended the rename.
        self.keep_layout(cx, cx.core.id);
        *cx.core.memory.session::<Renaming<C::Key>>(sub(cx.core.id, "rename")) = self.renaming.clone();
        self.outputs(comp, cx);
    }

    fn keep(&mut self, comp: &C, cx: &mut craft_ui_rt::BuildCx<'_>, handlers: &crate::contract::Handlers) {
        if let Some(model) = comp.model() {
            super::model::refresh_kept(model, cx, handlers);
        }
    }

    fn take_kept(&mut self) -> Option<Box<dyn std::any::Any>> {
        self.reported.take().map(|reported| Box::new(reported) as Box<dyn std::any::Any>)
    }

    /// The selection, shown rows, visible positions, drop and menu the last pass reported, moved with the collection's
    /// rect; no events.
    fn report_kept(&mut self, comp: &C, cx: &mut Cx<'_, C>, held: &dyn std::any::Any) {
        let Some(held) = held.downcast_ref::<Reported<C::Key, C::Selection>>() else { return };
        let by = cx.core.rect.min - held.origin;
        let moved = |rect: Rect| rect.translate(by);
        let shown = held
            .shown
            .iter()
            .map(|row| {
                let mut row = row.clone();
                row.rect = moved(row.rect);
                row.cells.iter_mut().for_each(|(_, cell)| *cell = moved(*cell));
                row.openers.iter_mut().for_each(|(_, response)| response.rect = moved(response.rect));
                row
            })
            .collect();
        let mut menu = held.menu.clone();
        if let Some(menu) = &mut menu {
            menu.at += by;
        }
        cx.core.collection_selection = Some(Box::new(held.selection.clone()));
        cx.core.collection_events = Some(Box::new(ItemsOut::<C::Key, C::ItemEvent> {
            events: Vec::new(),
            shown,
            activation_clicks: 0,
            pending_drop: held.pending_drop.clone(),
            menu,
            auto_scrolling: held.auto_scrolling,
        }));
        cx.core.visible_rows = held.visible.clone();
        cx.core.gestures = Gestures::of(comp.items());
    }
}

/// What a collection reported at the end of a pass, at `origin`, its rect's corner then: a later kept visit whose
/// content holds reports it again (`ShapeHooks::report_kept`).
pub(super) struct Reported<K, S> {
    origin: Pos2,
    selection: S,
    shown: Vec<ShownRow<K>>,
    visible: std::ops::Range<usize>,
    pending_drop: Option<crate::contract::collection::PendingDrop<K>>,
    menu: Option<crate::contract::collection::ContextMenuRequest<K>>,
    auto_scrolling: bool,
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Keeps the row sizes and the layout with its stamp for the next pass of the collection `id`.
    fn keep_layout(&mut self, cx: &mut Cx<'_, C>, id: Id) {
        std::mem::take(&mut self.sizes).keep(cx.core.memory, id);
        cx.core.memory.session::<LastLayout<C::ItemLayout>>(sub(id, "item_layout")).0 =
            self.layout.clone().map(|layout| (layout, self.layout_stamp.clone()));
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The collection's response parts `finish` takes (`Cx::collection_response`).
    fn outputs(&mut self, comp: &C, cx: &mut Cx<'_, C>) {
        let shown = std::mem::take(&mut self.shown);
        let menu = self.drags.menu.clone().filter(|request| self.index_of(&request.key).is_some());
        self.reported = Some(Reported {
            origin: cx.core.rect.min,
            selection: self.selection.clone(),
            shown: shown.clone(),
            visible: self.visible.clone(),
            pending_drop: self.drags.pending.clone(),
            menu: menu.clone(),
            auto_scrolling: self.auto_scrolling(),
        });
        cx.core.collection_selection = Some(Box::new(self.selection.clone()));
        let mut events = std::mem::take(&mut self.events);
        // On the model the run's events (a drop, a reorder, a rename's end, a sweep's release) reach the collection's
        // `on_event` handler after the build, as the input calls' do; the output carries none.
        if comp.model().is_some() {
            for event in events.drain(..) {
                cx.core.call::<CollectionEvent<C::Key, C::ItemEvent>>(event);
            }
        }
        cx.core.collection_events = Some(Box::new(ItemsOut {
            events,
            shown,
            activation_clicks: self.activation_clicks,
            pending_drop: self.drags.pending.clone(),
            menu,
            auto_scrolling: self.auto_scrolling(),
        }));
        cx.core.visible_rows = self.visible.clone();
        cx.core.gestures = Gestures::of(comp.items());
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The width `item` (the row `key`) gives its cell in `column` at its ideal width; `None` when it has no cell
    /// there. A row that answers from its size cache reports no cells: the ones it reported when it last ran serve.
    fn cell_width(&mut self, item: &mut impl crate::contract::Show, ui: &mut Ui, key: u64, column: &craft_behavior::ColumnKey) -> Option<f32> {
        let (_, reported) = collect_cells(|| item.measure_in(ui, Proposal::Ideal));
        if let Some(cells) = reported {
            self.sizes.keep_cells(key, cells);
        }
        self.sizes.cells_of(key)?.iter().find(|(held, _)| held == column).map(|(_, width)| *width)
    }

    /// Goes on renaming after a Shift+Enter commit: the field holds the applied name `name`, selected whole when focus
    /// is requested again, and the next commit is its own undo step.
    fn continue_rename(&mut self, core: &crate::contract::CxCore<'_>, name: String) {
        self.renaming.draft = name;
        self.renaming.focused = false;
        self.renaming.proposed = false;
        self.renaming.gesture = core.next_gesture_id();
        self.refocus = false;
    }

    /// The rename editor of the row `(at, key)` being renamed, over its label rect `label`, and the end of the rename
    /// it reports.
    pub(super) fn rename_row(
        &mut self,
        comp: &mut C,
        row_ui: &mut Ui,
        (ctx, id, core): (&Context, Id, &crate::contract::CxCore<'_>),
        (at, key): (usize, &C::Key),
        label: Rect,
    ) {
        let len = self.source.len();
        let mut draft = std::mem::take(&mut self.renaming.draft);
        let name = self.source.text(at).map(|text| text.into_owned()).unwrap_or_default();
        // The editor is the renamed row's: a rename of another row opens a new editor, with no focus, selection,
        // scroll or undo steps carried over from an earlier one.
        let editor = row_ui.child(label, ("rename", key_hash(key)), |ui| comp.rename_editor(ui, Bind::bound(&mut draft), label, &name));
        self.renaming.draft = draft;
        if let Some(editor) = editor {
            let gesture = self.renaming.gesture;
            let shifted = editor.submitted && editor.submit_mods.shift;
            let before = Mixed::Same(Rename { key: key.clone(), name: name.clone() });
            let (end, escaped) = rename_input(row_ui, &editor, &mut self.renaming.focused, &mut self.refocus);
            // A pass that only measures keeps no focus, so it neither opens nor ends the hold.
            let real = !row_ui.is_measuring();
            let has_focus = row_ui.is_focused(editor.response.id);
            // The field lost the focus with nothing typed (a click elsewhere): the text field reports no event for an
            // unedited name, so the rename ends here, as it does by Tab and as a typed name does by committing.
            let blurred = real && self.renaming.held && !has_focus;
            self.renaming.held |= real && has_focus;
            match end {
                None if !editor.events.is_empty() => {}
                None if escaped => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, CancelReason::Escape, Some(before))));
                    self.ended_rename = true;
                    self.refocus = true;
                }
                Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => {
                    let after = Rename { key: key.clone(), name: after };
                    let applied = after.name.clone();
                    self.events.push(CollectionEvent::Rename(EditEvent::commit(gesture, before, after)));
                    if shifted {
                        self.continue_rename(core, applied);
                    } else {
                        self.ended_rename = true;
                    }
                }
                Some(EditEvent::Cancel { reason, .. }) => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, reason, Some(before))));
                    self.ended_rename = true;
                }
                // Enter on a proposed draft nobody typed in commits it. Enter on the row's own name opens no edit run: the
                // rename ends with no event and no undo step, as a text field's empty commit does.
                None if editor.submitted => {
                    let applied = self.renaming.draft.clone();
                    if self.renaming.proposed {
                        let after = Rename { key: key.clone(), name: applied.clone() };
                        self.events.push(CollectionEvent::Rename(EditEvent::commit(gesture, before, after)));
                    }
                    if shifted {
                        self.continue_rename(core, applied);
                    } else {
                        self.ended_rename = true;
                        self.refocus = true;
                    }
                }
                None if editor.left_by_tab.is_some() => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, CancelReason::Blur, Some(before))));
                    self.ended_rename = true;
                }
                None if blurred => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, CancelReason::Blur, Some(before))));
                    self.ended_rename = true;
                }
                _ => {}
            }
            if let Some(forward) = editor.left_by_tab.filter(|_| self.ended_rename) {
                // Tab continues the rename on the next renamable row; past the last one focus returns to the collection.
                let renamable = |row: &usize| !self.source.section_stop(*row) && self.can_rename(comp, &self.source.key(*row));
                let next = if forward { (at + 1..len).find(renamable) } else { (0..at).rev().find(renamable) };
                self.refocus = next.is_none();
                if let Some(next) = next {
                    request::request_rename(ctx, id, &self.source.key(next));
                }
            }
            // On the model the editor's Enter, Escape and focus loss end the rename at event time (`RenameWatch`): the
            // collection keeps the open rename that end reports.
            if let Some(shared) = self.model.as_ref().and_then(|run| run.shared.as_ref()) {
                let open = editor.response.node().filter(|_| !self.ended_rename).map(|editor| super::rename::OpenRename {
                    key: key.clone(),
                    gesture: self.renaming.gesture,
                    name,
                    proposed: self.renaming.proposed,
                    editor,
                });
                *shared.state.renaming.borrow_mut() = open;
            }
        }
    }
}

/// The rename editor's end, and whether Escape ended it. The editor is a node of its own: it takes its keys and
/// reports Escape as a cancel (`Component::ESCAPE`), so the collection reads both from its response.
fn rename_input(
    ui: &mut Ui,
    editor: &crate::contract::EditResponse<String>,
    focused: &mut bool,
    refocus: &mut bool,
) -> (Option<EditEvent<String>>, bool) {
    let id = editor.response.id;
    if !*focused {
        ui.request_focus(focus::FocusTarget::Id(id));
        *focused = true;
    }
    // The rename field applies its name on commit, so a commit in the pass that began the edit reports one `Set`.
    let end = editor
        .events
        .iter()
        .rev()
        .find(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. } | EditEvent::Cancel { .. }))
        .cloned();
    let escaped = matches!(end, Some(EditEvent::Cancel { reason: CancelReason::Escape, .. }));
    if end.is_some() {
        *refocus = ui.is_focused(id);
    }
    (end, escaped)
}

/// The height of the first `rows` rows of `layout` over `len` items: the rows it lays out, and the row height `row` for
/// each one it does not have.
pub(super) fn rows_height(layout: &impl ItemLayout, len: usize, rows: u16, row: f32) -> f32 {
    let rows = usize::from(rows);
    let laid = rows.min(len);
    let top = if len == 0 { 0.0 } else { layout.rect(0, ScrollPos::default()).min.y };
    let built = if laid == 0 { 0.0 } else { layout.rect(laid - 1, ScrollPos::default()).max.y - top };
    built + (rows - laid) as f32 * row
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Keeps the first row in view in its place when rows before it came, went or changed height: the offset moves by
    /// as much as the row moved in `layout`, before the band is chosen and any row is placed, so the rows that stay
    /// keep their rects (and their runs). An offset the app holds, a glide and a drag's edge scroll move by
    /// themselves.
    fn keep_anchor(&mut self, at: &Measuring<'_, '_>, layout: &C::ItemLayout) {
        self.keep_place = 0.0;
        if !self.scrolls || self.scroll_bound || self.glides() || at.with_ui(|ui| crate::contract::rt::items::rows_glide(ui)) {
            return;
        }
        let Some((key, top)) = &self.anchor else { return };
        let Some(row) = self.index_of(key).filter(|&row| layout.shown(row)) else { return };
        let moved = layout.rect(row, ScrollPos::default()).min.y - top;
        if moved != 0.0 {
            self.offset += f64::from(moved);
            self.keep_place = moved;
        }
    }

    /// Step 5 in both runs: what the rows take in the room `measuring` gives. The auto rows in view are measured
    /// first (`measure_ahead`), so the collection takes its size, and places its rows, by this pass's measure.
    fn items_extent(&mut self, comp: &C, at: &Measuring<'_, '_>, id: Id) -> Vec2 {
        let (env, room) = (at.place, at.room);
        // The layout reads the component's own motion memory (`StyleCx::exiting`): an item leaving its source keeps
        // its room until its exit ends.
        let scx = &at.scx.owned_by(at.memory, id, env.motion);
        if self.scrolls && (!self.scroll_bound || self.glides()) {
            let kept = at.with_ui(|ui| crate::contract::rt::items::rows_offset(ui));
            (self.offset, self.offset_x) = (kept.y, kept.x);
        }
        self.room = room;
        self.indent_step = scx.control().icon;
        let room = Self::inner_room(comp, scx.tokens, room);
        // Where the enclosing body does not give the width, the collection takes its width from its content, whether
        // it fills or fills the width, as a container does. Held in a content-sized column it measures so, and shows
        // across the width the column settles on.
        let held = env.content_column;
        self.from_content = (!env.gives_width() && (at.with_ui(|ui| ui.is_measuring()) || !held), env.content.1);
        self.header.measure(scx);
        let bounded = room.x.is_finite();
        let item = comp.measures_items().then(|| self.sizes.largest()).flatten();
        // Under a body that does not give the width, the measuring run lays the rows out at the width the collection
        // asks for, so the height it reports is the one it has at that width (a grid's rows at its columns).
        let from_content = self.from_content.0 && !self.content_sized(comp);
        let asked = (from_content && !self.source.is_empty()).then(|| at.with_ui(|ui| self.width_from_content(comp, (ui, env), id, room, item, scx)));
        let width = match (bounded, self.content_sized(comp)) {
            (true, false) => asked.unwrap_or(room.x),
            // No rows: the empty state has no ideal width, so it takes the room, or none where the room is unbounded.
            (_, _) if self.source.is_empty() => {
                if bounded {
                    room.x
                } else {
                    0.0
                }
            }
            // An unbounded room (a horizontally scrolling body) takes the widest row, as a content-sized collection does.
            (_, _) => {
                let floor = env.get::<crate::contract::overlay::LayerFloor>().0;
                let widest = self.sizes.largest().map_or(0.0, |took| took.x);
                // Columns side by side at their own widths: a `Content` column takes its widest cell, not the share of
                // the widest row it would get.
                let columns = if self.header.has_columns() { self.header.content_width() } else { 0.0 };
                widest.max(columns).max(comp.ideal_width(item, self.source.len(), scx)).max(floor).min(room.x)
            }
        };
        let previous = self.layout.take().or_else(|| self.previous.take()).map(|held| Arc::try_unwrap(held).unwrap_or_else(|held| (*held).clone()));
        let source = &*self.source;
        let mut stamp = source.revision().map(|revision| LayoutStamp {
            revision,
            rows: comp.items().rows_stamp,
            count: source.len(),
            width,
            item,
            row: comp.items().row_height.of(scx),
            extent: comp.items().row_extent,
            env: env.key.clone(),
        });
        // The layout of the last pass serves while what it was built from holds: no row is walked to build it again.
        let held = stamp.is_some() && stamp == self.layout_stamp;
        let (mut layout, mut rebuilt) = match previous {
            Some(previous) if held => (previous, false),
            previous => (at.with_ui(|ui| super::with_measuring(ui, scx, |scx| comp.item_layout_from(previous, source, width, item, scx))), true),
        };
        // An auto-width layout sets its items side by side: where its width comes from its rows, it takes their run at
        // their ideal widths, not the widest one (a tab strip in a bar's unbounded row).
        let run = (layout.auto_widths() && (asked.is_some() || !bounded) && !self.source.is_empty())
            .then(|| self.run_in(room).min(room.x))
            .filter(|run| *run > width);
        let (width, asked) = match run {
            Some(run) => {
                let source = &*self.source;
                layout = at.with_ui(|ui| super::with_measuring(ui, scx, |scx| comp.item_layout_from(Some(layout), source, run, item, scx)));
                rebuilt = true;
                if let Some(stamp) = &mut stamp {
                    stamp.width = run;
                }
                (run, asked.map(|asked| asked.max(run)))
            }
            None => (width, asked),
        };
        if self.header.has_columns() {
            layout.set_columns(&self.header.columns(width));
        }
        // A layout built anew takes the row sizes the collection measured; a kept one holds them.
        if rebuilt {
            #[cfg(feature = "testing")]
            super::measure::counts::count(&super::measure::counts::LAYOUT_BUILDS, id);
            self.restore_sizes(&mut layout);
        }
        self.layout_stamp = stamp;
        self.measure_ahead(comp, at, id, &mut layout, (width, room));
        self.keep_anchor(at, &layout);
        let content = layout.content_size();
        self.content = Vec2::new(content.x as f32, content.y as f32);
        let props = comp.items();
        let row = props.row_height.of(scx);
        let floor = rows_height(&layout, self.source.len(), props.min_rows, row);
        let cap = props.max_rows.map(|rows| rows_height(&layout, self.source.len(), rows, row).max(floor));
        self.columns = layout.column_count() as u32;
        self.layout = Some(Arc::new(layout));
        let empty = if self.source.is_empty() { at.with_ui(|ui| comp.empty_height(width, ui, scx)) } else { 0.0 };
        let rows = self.content.y.max(empty).max(floor);
        let height = cap.map_or(rows, |cap| rows.min(cap)) + self.header.height;
        // The height the rows ask for before the room caps it, which `sized` reports as the collection's ask.
        self.rows_asked = height;
        if !(self.scrolls && room.y.is_finite()) {
            let wide = if from_content {
                asked.unwrap_or_else(|| at.with_ui(|ui| self.width_from_content(comp, (ui, env), id, room, item, scx)))
            } else {
                self.content.x
            };
            return Vec2::new(wide, height);
        }
        // A scrolling collection in a bounded room: `Content` takes its rows up to the room, `Fill` the room.
        let wide = if self.content_sized(comp) {
            self.content.x
        } else if from_content {
            asked.unwrap_or_else(|| at.with_ui(|ui| self.width_from_content(comp, (ui, env), id, room, item, scx)))
        } else {
            0.0
        };
        match comp.props(Internal::new()).sizing {
            // Under a body sized from its content along the height, the rows take up to the room, as a content-sized
            // collection's do: the body has no room of its own to hand it.
            Sizing::Fill | Sizing::FillHeight => Vec2::new(wide, if self.from_content.1 || self.capped { height.min(room.y) } else { 0.0 }),
            Sizing::Content | Sizing::FillWidth => Vec2::new(wide, height.min(room.y)),
        }
    }
}

/// Whether a body around the collection, as its scope `env` names it, scrolls along the rows' overflow axis too: the
/// scroll along that axis belongs to the collection, so such a body is a second owner.
fn shares_scroll(props: &CollectionProps, env: &Env) -> bool {
    env.scroll_owner.is_some() && if props.overflow == Axis::X { env.unbounded.0 } else { env.unbounded.1 }
}

/// Whether the collection scrolls its rows itself in the scope `env`: a capped one does, bounded by its rows, inside a
/// scrolling body too; one with the natural height, or inside a body that scrolls along its rows, leaves the scroll to
/// that body. Its rows' scope names it as their scroll owner then (`rows_env`).
pub(super) fn scrolls_rows(props: &CollectionProps, env: &Env) -> bool {
    props.max_rows.is_some() || (!props.natural_height && !shares_scroll(props, env))
}

impl<'s, C: Collection> ItemsHooks<'s, '_, C> {
    /// Whether the row of `key` may be renamed: on the model, its test over the lent app, else the collection's.
    pub(super) fn can_rename(&self, comp: &C, key: &C::Key) -> bool {
        comp.model().zip(self.app).and_then(|(model, app)| model.may_rename(app, key)).unwrap_or_else(|| comp.can_rename(key))
    }

    /// Whether the row of `key` may be dragged: on the model, its test over the lent app, else the collection's.
    pub(super) fn can_drag(&self, comp: &C, key: &C::Key) -> bool {
        comp.model().zip(self.app).and_then(|(model, app)| model.may_drag(app, key)).unwrap_or_else(|| comp.can_drag(key))
    }

    /// Where the collection's own drag may land: on the model, its test over the lent app and the run's order, else
    /// the collection's.
    pub(super) fn accepts(&self, comp: &C, drag: &ListDrag<C::Key>, over: Option<&C::Key>, insert: usize) -> bool {
        let order = self.model.as_ref().map(|run| &*run.order);
        let model = comp.model().zip(self.app).zip(order);
        model.and_then(|((model, app), order)| model.may_land(app, order, drag, over, insert)).unwrap_or_else(|| comp.accepts(drag, over, insert))
    }

    /// What the collection takes from drags that did not start in it, in order: the collection's kinds, then on the
    /// model its kinds over the lent app and the run's order.
    pub(super) fn drops<'k>(&self, comp: &'k C) -> Vec<DropKind<'k, C::Key>>
    where
        's: 'k,
    {
        let mut kinds = comp.drops().to_vec();
        if let (Some(model), Some(app), Some(run)) = (comp.model(), self.app, self.model.as_ref()) {
            let app: &'k dyn std::any::Any = app;
            kinds.extend(model.fns_drops().iter().map(|kind| kind.bound(app, Arc::clone(&run.order))));
        }
        kinds
    }
}
