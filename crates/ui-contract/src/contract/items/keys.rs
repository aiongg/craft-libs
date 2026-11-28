//! Keyboard moves and actions at the lead: navigation, pages, sections, Space, Delete, the menu key and type-ahead.

use super::lead::PickBy;
use super::rows;
use super::{ItemsHooks, Placement, Typing};
use crate::contract::collection::{
    CollectionEvent, CollectionProps, ContextMenuRequest, LeadSource, OpenChange, SelectMode, SpaceAction, ToggleColumn,
};
use crate::contract::{Collection, Cx};
use crate::runtime::memory::sub;
use craft_behavior::{
    ColumnKey, Granularity, Intent, ItemLayout, ItemSource, MoveMods, NavMove, NavState, NavStep, Outline, SelectionChange, TypeAhead, nav,
};

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The pass's moves: lead, selection, expand and collapse.
    pub(super) fn navigate(&mut self, comp: &C, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, view: f32, header_held: bool) {
        let len = self.source.len();
        let mode = Self::select_mode(comp);
        let cells = layout.column_count() > 0 && Self::selects_cells(comp);
        let page = self.page_rows(layout, view);
        while !header_held && let Some((mv, mods)) = cx.core.intents.take_move() {
            if len == 0 {
                break;
            }
            if self.row_child_move(cx, layout, mv, mods) {
                continue;
            }
            let lead = self.lead.key.as_ref().and_then(|key| self.index_of(key));
            if let Some(at) = lead.filter(|&at| self.source.section_stop(at))
                && let Some(open) = section_move(&*self.source, at, mv, mods)
            {
                self.events.extend(open.map(CollectionEvent::Open));
                continue;
            }
            // A range of cells that extends moves from its head, which is not the lead (the active cell).
            let start = lead
                .map(|at| (at, self.lead.column))
                .map(|lead| if cells && mods.extend { self.cell_head(comp, layout).unwrap_or(lead) } else { lead });
            let mut state = NavState::new().page(page).wrap(comp.items().arrows_wrap).column(start.map_or(self.lead.column, |(_, column)| column));
            state.lead = start.map(|(at, _)| at);
            state.anchor = lead.map(|at| self.anchor_at(at)).filter(|_| mods.extend);
            let step = nav_step(&*self.source, layout, &mut state, mv, mods, lead.is_some());
            match step {
                NavStep::Moved(to) if cells => {
                    let reveal = self.cell_move(comp, layout, mv, to, state.column, mods);
                    self.reveal_with(layout, reveal);
                }
                NavStep::Column(column) if cells => {
                    if let Some((at, _)) = start {
                        let reveal = self.cell_move(comp, layout, mv, at, column, mods);
                        self.reveal_with(layout, reveal);
                    }
                }
                // An arrow at the edge of the grid still runs the rules: it collapses the selection to the active cell.
                NavStep::Stay if cells && !mods.lead && rows::cell_direction(mv, mods).is_some() => {
                    if let Some((at, column)) = start {
                        self.cell_move(comp, layout, mv, at, column, mods);
                    }
                }
                NavStep::Column(column) => self.lead.column = column,
                NavStep::Moved(to) => {
                    self.move_lead(to, LeadSource::Keys);
                    if mods.extend && matches!(mode, SelectMode::Multi | SelectMode::Cells) {
                        let anchor = state.anchor.unwrap_or(to);
                        self.change_by(SelectionChange::Set(self.range(anchor, to)), PickBy::Keys);
                    } else if !mods.lead && !mods.extend && comp.items().arrows_select {
                        self.pick_by(comp, to, false, false, PickBy::Keys);
                    }
                    self.reveal_with(layout, to);
                }
                NavStep::Expand(at) => self.events.push(CollectionEvent::Open(OpenChange::new(self.source.key(at), true))),
                NavStep::Collapse(at) => self.events.push(CollectionEvent::Open(OpenChange::new(self.source.key(at), false))),
                _ => {}
            }
        }
    }

    /// Ctrl+Tab and its platform equivalents at a collection of pages: the lead and the selection move to the next
    /// (or previous) item that can be taken, wrapping at the ends.
    pub(super) fn switch_page(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, layout: &C::ItemLayout) {
        if !props.pages {
            return;
        }
        let forward = if cx.core.intents.take_exact(&Intent::switch_page(true)) {
            true
        } else if cx.core.intents.take_exact(&Intent::switch_page(false)) {
            false
        } else {
            return;
        };
        let len = self.source.len();
        let Some(from) = self.lead.key.as_ref().and_then(|key| self.index_of(key)) else { return };
        let takes = |row: &usize| self.source.enabled(*row) && !self.source.is_section(*row) && layout.shown(*row);
        let to = (1..len).map(|step| if forward { (from + step) % len } else { (from + len - step) % len }).find(takes);
        if let Some(to) = to {
            self.move_lead(to, LeadSource::Keys);
            self.pick_by(comp, to, false, false, PickBy::Keys);
            self.reveal_with(layout, to);
        }
    }

    /// Space, Ctrl+Space, the toggle columns' keys and activation at the lead.
    pub(super) fn intent_actions(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, lead_at: Option<usize>, header_held: bool) {
        if !header_held
            && cx.core.intents.take(Intent::Space)
            && let Some(row) = lead_at
        {
            self.space_key(comp, cx, props, row);
        }
        if !header_held
            && cx.core.intents.take(Intent::TogglePick)
            && let Some(row) = lead_at
        {
            self.pick_by(comp, row, false, true, PickBy::Keys);
        }
        self.column_keys(cx, lead_at.filter(|_| !header_held));
        // The pass's `update_inputs` turned an `Activate` intent into the keyed activation.
        let activated = cx.core.intents.take(Intent::Activate) || cx.core.activation.is_some_and(|activation| activation.by_key);
        // A disabled lead does not run, as a press on it does not.
        if activated
            && !header_held
            && let Some(row) = lead_at.filter(|&row| !self.source.enabled(row))
        {
            self.events.push(CollectionEvent::Refused(self.source.key(row)));
        } else if activated
            && !header_held
            && let Some(row) = lead_at
        {
            // Where the arrows leave the selection, Enter picks the lead it activates.
            if !props.arrows_select && !self.holds(row) {
                self.pick_by(comp, row, false, false, PickBy::Keys);
            }
            let key = self.source.key(row);
            self.keyed_activation = Some(key.clone());
            self.events.push(CollectionEvent::Activate(key));
        }
    }

    /// The context-menu key at the lead: the event's request is at the row's bottom start corner, and the context
    /// request a `Trigger::Context` opener reads (9.2 rule 3) is the row's rect. With no lead the intent stays
    /// untaken, so the collection's own context request covers it, as a secondary release on its empty area does.
    pub(super) fn context_key(&mut self, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, at: Placement, lead_at: Option<usize>) {
        if let Some(row) = lead_at
            && cx.core.intents.take(Intent::ContextMenu)
        {
            let rect = self.screen(layout, at.rect, row, at.offset, at.rtl);
            cx.core.request_context(rect);
            let place = self.on_screen(rect.left_bottom());
            self.ask_menu(ContextMenuRequest { key: self.source.key(row), at: place, column: None, part: None });
        }
    }

    /// Delete and Backspace at the lead of a `deletable` collection: the request names the rows `acted_on` names. The
    /// keys stay untaken (shortcut candidates) in a collection that is not `deletable`.
    pub(super) fn delete_key(&mut self, cx: &mut Cx<'_, C>, props: &CollectionProps, lead_at: Option<usize>) {
        if !props.deletable {
            return;
        }
        let forward = cx.core.intents.take_exact(&Intent::delete(true, Granularity::Unit));
        let back = cx.core.intents.take_exact(&Intent::delete(false, Granularity::Unit));
        if !(forward || back) {
            return;
        }
        if props.delete_target == crate::contract::DeleteTarget::FocusOrHover {
            let picked = self.placed().rows();
            if !picked.is_empty() {
                self.events.push(CollectionEvent::Delete(self.keys_at(&picked)));
                return;
            }
            let current = props.current.as_deref().and_then(|key| key.downcast_ref::<C::Key>()).and_then(|key| self.index_of(key));
            if let Some(row) = current.or(lead_at) {
                self.events.push(CollectionEvent::Delete(self.keys_at(&[row])));
            }
            return;
        }
        let Some(row) = lead_at else { return };
        self.events.push(CollectionEvent::Delete(self.keys_at(&self.acted_on(row))));
    }

    /// Space on the lead row `row`, as `CollectionProps.space` says.
    fn space_key(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, row: usize) {
        match props.space {
            SpaceAction::Activate => match Self::select_mode(comp) {
                SelectMode::None => self.events.push(CollectionEvent::Activate(self.source.key(row))),
                mode => self.pick_by(comp, row, false, mode != SelectMode::Single, PickBy::Keys),
            },
            SpaceAction::ToggleCell => self.toggle_by_key(cx, row),
            SpaceAction::Preview => self.events.push(CollectionEvent::Preview(self.source.key(row))),
            SpaceAction::None => {}
        }
    }

    /// The keys of the toggle columns, claimed while the collection has focus: each flips its column at the lead.
    fn column_keys(&mut self, cx: &mut Cx<'_, C>, lead_at: Option<usize>) {
        let keyed: Vec<_> = self.header.toggle_columns().filter_map(|(column, toggle)| Some((toggle.key?, column, toggle))).collect();
        for (chord, column, toggle) in keyed {
            crate::contract::Focus::claim(cx, chord);
            while crate::contract::Focus::take_claimed(cx, chord) {
                if let Some(row) = lead_at.filter(|&row| self.source.toggle_enabled(row, &column)) {
                    self.toggle_column(cx, row, column.clone(), toggle);
                }
            }
        }
    }

    /// Flips the first enabled toggle cell of row `row`.
    fn toggle_by_key(&mut self, cx: &mut Cx<'_, C>, row: usize) {
        let Some((column, toggle)) = self.header.toggle_columns().find(|(column, _)| self.source.toggle_enabled(row, column)) else { return };
        self.toggle_column(cx, row, column, toggle);
    }

    /// Flips the cell of `column` in row `row`; when the row is selected, the same cell of every selected row follows
    /// to the value the row took, as a sweep would.
    fn toggle_column(&mut self, cx: &mut Cx<'_, C>, row: usize, column: ColumnKey, toggle: ToggleColumn) {
        let selected = self.holds(row);
        let others: Vec<usize> =
            if selected && !toggle.exclusive { self.placed().rows().into_iter().filter(|&at| at != row).collect() } else { Vec::new() };
        let mods = super::press_mods(cx.core.input());
        let Some(on) = self.flip_toggle(cx, row, column.clone(), toggle, mods) else { return };
        for at in others {
            if self.source.enabled(at)
                && !self.source.is_section(at)
                && self.source.toggle_enabled(at, &column)
                && self.source.toggled(at, &column) != on
            {
                self.flip_toggle(cx, at, column.clone(), toggle, mods);
            }
        }
    }

    /// The stacking keys move the selection (or the lead's row); the rename command starts an edit of its name.
    pub(super) fn reorder_and_rename(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, lead_at: Option<usize>) {
        if let Some(mv) = crate::contract::reorder::take_move_item(&mut cx.core.intents)
            && props.reorder.is_some()
            && let Some(at) = lead_at
            && !self.source.section_stop(at)
            && self.can_drag(comp, &self.source.key(at))
        {
            self.key_reorder(comp, cx, props, at, mv);
        }
        if props.rename
            && cx.core.intents.take(Intent::Rename)
            && let Some(at) = lead_at
            && !self.source.section_stop(at)
            && self.can_rename(comp, &self.source.key(at))
        {
            self.begin_rename(comp, cx, at);
        }
    }

    /// Typed text moves the lead to the next row whose label starts with it.
    pub(super) fn type_ahead(&mut self, comp: &C, cx: &mut Cx<'_, C>, layout: &C::ItemLayout, lead_at: Option<usize>) {
        let (ctx, id, len) = (cx.context().clone(), cx.core.id, self.source.len());
        let folder = cx.core.env.folder();
        while let Some(text) = cx.core.intents.take_text() {
            let now = ctx.time();
            let mut typing = cx.core.memory.session::<Typing>(sub(id, "typing")).0.clone();
            let mut prefix = String::new();
            for letter in text.chars() {
                prefix = typing.push(letter, now).to_owned();
            }
            cx.core.memory.session::<Typing>(sub(id, "typing")).0 = typing;
            let source = &*self.source;
            if let Some(to) = TypeAhead::pick(&prefix, lead_at, len, |at| source.text(at).unwrap_or_default(), |text| folder.key(text)) {
                self.move_lead(to, LeadSource::Keys);
                self.pick_by(comp, to, false, false, PickBy::Keys);
                self.reveal_with(layout, to);
            }
        }
    }
}

/// The step a move takes over `order` laid out by `layout` from `state`. The ends of the outline, and the first move
/// into it (`had_lead` false), land on an item, not on a section stop. A collection shown with an item fn and one on
/// the model move by it.
pub(super) fn nav_step<K>(
    order: &dyn ItemSource<K>,
    layout: &dyn ItemLayout,
    state: &mut NavState,
    mv: NavMove,
    mods: MoveMods,
    had_lead: bool,
) -> NavStep {
    let outline = Outline::new(order).columns(layout.column_count()).layout(layout);
    match nav::step(layout.nav(), &outline, state, mv, mods) {
        NavStep::Moved(to)
            if order.section_stop(to) && !order.selectable_section(to) && (!had_lead || matches!(mv, NavMove::Start | NavMove::End)) =>
        {
            let forward = !matches!(mv, NavMove::End | NavMove::Back | NavMove::Up | NavMove::PageUp);
            NavStep::Moved(off_section(order, layout, to, forward))
        }
        step => step,
    }
}

/// The nearest row from `at` in the direction that is an item the lead can take, `at` when there is none.
fn off_section<K>(order: &dyn ItemSource<K>, layout: &dyn ItemLayout, at: usize, forward: bool) -> usize {
    let item = |row: &usize| order.enabled(*row) && !order.is_section(*row) && layout.shown(*row);
    let found = if forward { (at..order.len()).find(item) } else { (0..=at).rev().find(item) };
    found.unwrap_or(at)
}

/// Forward and Back on the lead section `at` open and close it when it has children, the tree rule; whether or not
/// they do, a plain Forward or Back is the section's and moves nothing else. `None` when the move is not the
/// section's; else the open change it asks for, if any.
pub(super) fn section_move<K>(order: &dyn ItemSource<K>, at: usize, mv: NavMove, mods: MoveMods) -> Option<Option<OpenChange<K>>> {
    let wanted = match mv {
        NavMove::Forward => true,
        NavMove::Back => false,
        _ => return None,
    };
    if mods != MoveMods::PLAIN {
        return None;
    }
    Some((order.has_children(at) && order.open(at) != wanted).then(|| OpenChange::new(order.key(at), wanted)))
}

/// The page a Page Up or Page Down moves by in a view `view` high: the rows of the first row's height that fit, less
/// one, at least one.
pub(super) fn page_rows(layout: &dyn ItemLayout, len: usize, view: f32) -> usize {
    let row = if len == 0 { 0.0 } else { layout.rect(0, craft_behavior::ScrollPos::default()).height() };
    if row > 0.0 { ((view / row) as usize).saturating_sub(1).max(1) } else { 1 }
}
