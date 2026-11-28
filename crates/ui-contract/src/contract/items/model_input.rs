//! Input on a collection on the model, resolved at event time with the app the host lends: presses on rows and toggle
//! cells, their releases, and the keys at the lead. The collection's instance takes each and queues one call; the call
//! reads the order memo, `selected` (peeking the memos it reads) and the list's lead and anchor as they are when it
//! runs, moves the lead cell and calls the collection's `on_event` handler. Nothing is delivered, so the collection does
//! not run; a lead that a key moves out of view runs it once, to scroll the rows.

use std::any::Any;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{
    CancelReason, ColumnKey, DisplayOrder as _, EditEvent, GestureId, Granularity, Intent, ItemLayout, ItemSource as _, Mixed, MoveMods, NavMove,
    NavState, NavStep, ScrollPos, SelectionChange,
};
use craft_keymap::Mods;
use craft_ui_rt::{Call, NodeId, Pos2, Rangef, Rect, Runtime, Vec2};

use super::model::{ModelShared, ModelSource, RowOrder};
use super::pick::{Picker, range};
use super::toggle_press::TogglePress;
use crate::contract::collection::{CollectionEvent, DeleteTarget, LeadSource, OpenChange, SelectMode, SpaceAction, ToggleColumn, ToggleEdit};
use crate::contract::{Handlers, Reader};

/// The sweep a press on a sweepable toggle cell began: the run that takes the drag after it goes on with it
/// (`ItemsHooks::take_model_sweep`), and a release with no drag commits it.
pub(crate) struct SweepStart<K> {
    pub(crate) key: K,
    pub(crate) column: ColumnKey,
    pub(crate) on: bool,
    pub(crate) mods: Mods,
    /// Where the pressed cell lies across the rows (logical).
    pub(crate) span: Rangef,
    /// The flips of the press, open until the release commits them or a cancel undoes them.
    pub(crate) open: Vec<(GestureId, ToggleEdit<K>, ToggleEdit<K>)>,
}

/// An intent at the lead that a collection on the model takes at event time.
#[derive(Clone, Debug)]
pub(crate) enum ModelKey {
    Move(NavMove, MoveMods),
    Space,
    TogglePick,
    Activate,
    Delete,
    /// Typed text, with the time it was typed: type-ahead.
    Text(Arc<str>, f64),
}

/// A collection's input on the model, which its instance holds between runs (the instance is not generic).
pub(crate) trait ModelPress {
    /// The call a primary press at `point` (node coordinates) with `mods` makes, `None` off every row.
    fn press(&self, point: Pos2, mods: Mods, clicks: u32, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call>;
    /// The call a primary press on an open toggle cell makes.
    fn toggle(&self, press: TogglePress, handlers: &Handlers, node: NodeId) -> Option<Call>;
    /// The call a press that a part of a row claimed makes at `point` (node coordinates): the lead moves to the row,
    /// and the selection stays as it is.
    fn claimed(&self, point: Pos2, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call>;
    /// The call a press on a row's edge band at `point` (node coordinates) with `mods` makes: the collection reports
    /// `CollectionEvent::EdgePressed` for the line nearest the point, and neither the lead nor the selection moves.
    fn edge(&self, point: Pos2, mods: Mods, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call>;
    /// The key `intent` is, when the model takes it at event time; `None` leaves it to the run. A horizontal arrow
    /// reads in the collection's direction; `now` is the event's time.
    fn takes(&self, intent: &Intent, horizontal: bool, now: f64) -> Option<ModelKey>;
    /// The call a key at the lead makes, with the rows view at `offset`.
    fn key(&self, key: ModelKey, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call>;
    /// The call the end of a press with no drag makes: a click (`Ok(true)`), a release that is no click, or a cancel
    /// (`Err`). `None` when the press left nothing for its end.
    fn release(&self, end: Result<bool, CancelReason>, handlers: &Handlers, node: NodeId) -> Option<Call>;
    /// The press became a drag: the row it held picks nothing, so the selection stays as it was, and a second click
    /// asks for no rename.
    fn dragged(&self);
    /// The call a focus move into (`gained`) or out of the collection makes: `CollectionEvent::Focus`.
    fn focus(&self, gained: bool, handlers: &Handlers, node: NodeId) -> Option<Call>;
}

/// What a collection's last run left for its input on the model.
pub(crate) struct Press<K, E> {
    /// The order of the last run: a press hit-tests the rows the user saw. Calls read the order memo as it is then.
    pub(crate) order: Arc<dyn RowOrder<K>>,
    pub(crate) layout: Arc<dyn ItemLayout + Send + Sync>,
    pub(crate) shared: Rc<ModelShared<K>>,
    /// The rows' rect in the node's coordinates, whether the layout mirrors them and whether they flow right to left.
    pub(crate) rows: Rect,
    pub(crate) mirrored: bool,
    pub(crate) rtl: bool,
    /// The collection scrolls its rows itself (else the page around it does).
    pub(crate) scrolls: bool,
    pub(crate) props: KeyProps,
    /// The collection's label, which its toggle edits carry.
    pub(crate) label: Arc<str>,
    /// The collection's toggle columns, in order: Space toggles the first one the lead row takes.
    pub(crate) toggles: Vec<(ColumnKey, ToggleColumn)>,
    /// The layout column a double click renames in (`CollectionProps::rename_column`, with `rename` on).
    pub(crate) rename_column: Option<usize>,
    pub(crate) folder: Rc<craft_i18n::Folder>,
    pub(crate) event: PhantomData<fn(E)>,
}

/// The collection props a press or key on the model reads.
#[derive(Clone, Copy)]
pub(crate) struct KeyProps {
    pub(crate) mode: SelectMode,
    pub(crate) beside_current: bool,
    pub(crate) allow_empty: bool,
    pub(crate) marquee: bool,
    pub(crate) arrows_select: bool,
    pub(crate) arrows_wrap: bool,
    pub(crate) space: SpaceAction,
    pub(crate) deletable: bool,
    pub(crate) delete_target: DeleteTarget,
}

/// What a call reads when it runs: the order memo, the lead and the anchor as earlier calls left them.
struct Now<K> {
    order: Arc<dyn RowOrder<K>>,
    lead: Option<usize>,
    anchor: Option<usize>,
}

impl<K: Clone + PartialEq + std::hash::Hash + 'static, E: 'static> Press<K, E> {
    fn now(shared: &ModelShared<K>, fallback: &Arc<dyn RowOrder<K>>, rt: &Runtime) -> Now<K> {
        let order = shared.order.get().map_or_else(|| Arc::clone(fallback), |cell| Arc::clone(&rt.store().peek(cell.state()).0));
        let lead = shared.state.lead_now(rt.store()).and_then(|key| order.index_of(&key));
        let anchor = shared.state.anchor.borrow().as_ref().and_then(|key| order.index_of(key));
        Now { order, lead, anchor }
    }

    /// `point` (node coordinates) in the rows' own coordinates.
    fn local(&self, point: Pos2) -> Pos2 {
        let local = point - self.rows.min.to_vec2();
        if self.mirrored { Pos2::new(self.rows.width() - local.x, local.y) } else { local }
    }

    /// What a primary press at `point` (node coordinates) at scroll `offset` is on: a row that takes it, a section
    /// row (which takes no press here), or the empty space, which a disabled row counts as. A press above the rows
    /// (on the header) is on neither.
    fn hit(&self, point: Pos2, offset: Vec2) -> Option<Hit> {
        if self.local(point).y < 0.0 {
            return None;
        }
        let at = self.rows.contains(point).then(|| self.layout.hit(self.local(point), ScrollPos { x: f64::from(offset.x), y: f64::from(offset.y) }));
        Some(match at.flatten().filter(|&at| self.order.enabled(at) && self.layout.shown(at)) {
            Some(at) if self.order.is_section(at) => Hit::Section,
            Some(at) => Hit::Row(at),
            None => Hit::Empty,
        })
    }

    /// Whether `point` (node coordinates) at scroll `offset` lies in the rename column.
    fn on_rename_column(&self, point: Pos2, offset: Vec2) -> bool {
        self.rename_column.is_some()
            && self.layout.column_at(self.local(point), ScrollPos { x: f64::from(offset.x), y: f64::from(offset.y) }) == self.rename_column
    }

    /// What a primary press on the row `key` with `mods` makes, with the app, when its call runs: the pick, or a hold
    /// of the row until the release, the anchor and the lead. A second click on the rename column (`names`) asks for
    /// the row's rename at the release.
    fn press_row(
        shared: &ModelShared<K>,
        fallback: &Arc<dyn RowOrder<K>>,
        props: KeyProps,
        (key, mods, clicks, names): (K, Mods, u32, bool),
        (handlers, node): (&Handlers, NodeId),
        app: &mut dyn Any,
        rt: &mut Runtime,
    ) {
        let now = Self::now(shared, fallback, rt);
        let Some(at) = now.order.index_of(&key) else { return };
        let selected = shared.fns.borrow().selected.clone();
        let store = rt.store();
        let test = |at: usize| selected.as_ref().is_some_and(|selected| selected(&*app, &now.order.key(at), &mut Reader::peeking(store)));
        let picker = Picker {
            order: &*now.order,
            selected: &test,
            lead: now.lead,
            anchor: now.anchor,
            seed: None,
            mode: props.mode,
            beside_current: props.beside_current,
        };
        let (extend, toggle) = (mods.shift, mods.cmd);
        let plain = !(extend || toggle);
        // A plain press on a selected row of a multiple selection (or of a single one that may be empty) leaves
        // the selection whole, so a drag carries all of it; a release as a click narrows it to the row. A plain press
        // on a row outside the selection picks it when it ends as a click, so a drag carries the row and leaves the
        // selection as it was.
        let holds = match props.mode {
            SelectMode::Multi => true,
            SelectMode::Single => props.allow_empty,
            _ => false,
        };
        let names = names && !now.order.section_stop(at);
        let state = &shared.state;
        let mut events: Vec<CollectionEvent<K, E>> = Vec::new();
        if picker.keeps(at, clicks) {
            // The rename the second click asks for stands for the activation, when the run finds the row renamable.
            if !names {
                events.push(CollectionEvent::Activate(key.clone()));
            }
        } else if plain && if test(at) { holds } else { picker.change(at, false, false).is_some() } {
            *state.held.borrow_mut() = Some((key.clone(), mods));
        } else if let Some(event) = pick(&picker, at, (extend, toggle), (LeadSource::Pointer, mods)) {
            events.push(retype(event));
        }
        if names {
            *state.rename_press.borrow_mut() = Some(key.clone());
        }
        if !extend {
            *state.anchor.borrow_mut() = Some(key.clone());
        }
        // A modified click on a pick kept beside the current item changes the pick only: the lead stays.
        if !(props.beside_current && !plain) && moves_lead(state, rt, &key) {
            events.insert(0, CollectionEvent::LeadMoved { key: key.clone(), by: LeadSource::Pointer });
        }
        emit(events, handlers, node, app, rt);
    }
}

/// What a press on the rows is on (`Press::hit`).
enum Hit {
    Row(usize),
    Section,
    Empty,
}

impl<K: Clone + PartialEq + std::hash::Hash + 'static, E: 'static> Press<K, E> {
    /// What a primary press on the empty space with `mods` makes, with the app, as the bridge's press does: a double
    /// click reports `EmptyActivated`, and a press that may empty the selection clears it when it holds a row. A
    /// modified press under a marquee starts the marquee instead.
    fn press_empty(
        shared: &ModelShared<K>,
        fallback: &Arc<dyn RowOrder<K>>,
        props: KeyProps,
        (mods, clicks): (Mods, u32),
        (handlers, node): (&Handlers, NodeId),
        app: &mut dyn Any,
        rt: &mut Runtime,
    ) {
        let mut events: Vec<CollectionEvent<K, E>> = Vec::new();
        if clicks == 2 {
            events.push(CollectionEvent::EmptyActivated);
        }
        let clears = props.allow_empty && !(props.marquee && (mods.shift || mods.cmd || mods.alt)) && !matches!(props.mode, SelectMode::None);
        if clears {
            let order = Self::now(shared, fallback, rt).order;
            let selected = shared.fns.borrow().selected.clone();
            if selected.is_some_and(|selected| (0..order.len()).any(|at| selected(&*app, &order.key(at), &mut Reader::peeking(rt.store())))) {
                events.push(CollectionEvent::Selection { change: SelectionChange::Clear, by: LeadSource::Pointer, mods });
            }
        }
        emit(events, handlers, node, app, rt);
    }
}

/// Calls the collection's `on_event` handler with each of `events`, in order, with the app.
fn emit<K: 'static, E: 'static>(events: Vec<CollectionEvent<K, E>>, handlers: &Handlers, node: NodeId, app: &mut dyn Any, rt: &mut Runtime) {
    for event in events {
        if let Some(call) = handlers.call::<CollectionEvent<K, E>>(event, node) {
            call(app, rt);
        }
    }
}

/// Moves the lead to `key`; whether it moved. The lead stays there until the input moves it again or its row leaves the
/// order.
fn moves_lead<K: Clone + PartialEq + std::hash::Hash + 'static>(state: &super::model::ListState<K>, rt: &mut Runtime, key: &K) -> bool {
    if state.lead_now(rt.store()).as_ref() == Some(key) {
        return false;
    }
    state.move_lead(rt.store_mut(), key.clone());
    true
}

/// The pick a press or key makes on the row at `at`: the selection change it reports, if it changes anything, and the
/// anchor it leaves.
fn pick<K: Clone + PartialEq>(
    picker: &Picker<'_, K>,
    at: usize,
    (extend, toggle): (bool, bool),
    by: (LeadSource, Mods),
) -> Option<CollectionEvent<K, ()>> {
    let change = picker.change(at, extend, toggle)?;
    let plain = !(extend || toggle);
    if plain && picker.leaves_as_is(at, &change) {
        return (by.0 == LeadSource::Pointer).then(|| CollectionEvent::Picked { key: picker.order.key(at), mods: by.1 });
    }
    Some(CollectionEvent::Selection { change, by: by.0, mods: by.1 })
}

/// A selection event of `pick`, as an event of the collection's item event type.
fn retype<K, E>(event: CollectionEvent<K, ()>) -> CollectionEvent<K, E> {
    match event {
        CollectionEvent::Selection { change, by, mods } => CollectionEvent::Selection { change, by, mods },
        CollectionEvent::Picked { key, mods } => CollectionEvent::Picked { key, mods },
        _ => unreachable!("a pick reports a selection change or a pick"),
    }
}

impl<K: Clone + PartialEq + std::hash::Hash + 'static, E: 'static> ModelPress for Press<K, E> {
    fn press(&self, point: Pos2, mods: Mods, clicks: u32, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call> {
        let (fallback, shared, handlers, props) = (Arc::clone(&self.order), Rc::clone(&self.shared), handlers.clone(), self.props);
        let at = match self.hit(point, offset)? {
            Hit::Row(at) => at,
            Hit::Section => return None,
            Hit::Empty => {
                return Some(Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
                    Self::press_empty(&shared, &fallback, props, (mods, clicks), (&handlers, node), app, rt);
                }));
            }
        };
        let key = self.order.key(at);
        let names = clicks == 2 && self.on_rename_column(point, offset);
        Some(Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
            Self::press_row(&shared, &fallback, props, (key, mods, clicks, names), (&handlers, node), app, rt);
        }))
    }

    fn toggle(&self, press: TogglePress, handlers: &Handlers, node: NodeId) -> Option<Call> {
        let key = self.order.key(press.at);
        let (column, toggle, cell) = press.cell;
        let mods = press.mods;
        let (fallback, shared, handlers, label) = (Arc::clone(&self.order), Rc::clone(&self.shared), handlers.clone(), Arc::clone(&self.label));
        let props = self.props;
        Some(Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
            let now = Self::now(&shared, &fallback, rt);
            let Some(at) = now.order.index_of(&key) else { return };
            let fns = shared.fns.borrow().clone();
            let source = ModelSource::of(Arc::clone(&now.order), &*app, &fns);
            // A closed cell (`ListModel::toggle_enabled`) takes no flip: the press is a press on its row.
            let Some((on, flips)) = super::drag::toggle_flips(&source, at, &column, toggle) else {
                drop(source);
                Self::press_row(&shared, &fallback, props, (key, mods, 1, false), (&handlers, node), app, rt);
                return;
            };
            drop(source);
            let mut events: Vec<CollectionEvent<K, E>> = Vec::new();
            let mut open = Vec::new();
            for (row, value) in flips {
                let gesture = crate::contract::cx::new_gesture_id();
                let before = ToggleEdit { key: now.order.key(row), column: column.clone(), on: !value, mods };
                let after = ToggleEdit { key: now.order.key(row), column: column.clone(), on: value, mods };
                if toggle.sweepable {
                    // A flip of a sweep stays open until the release, so Escape can restore it.
                    events.push(CollectionEvent::Toggle(EditEvent::begin(gesture, Mixed::Same(before.clone()), Arc::clone(&label), None)));
                    events.push(CollectionEvent::Toggle(EditEvent::update(gesture, after.clone())));
                    open.push((gesture, before, after));
                } else {
                    events.push(CollectionEvent::Toggle(EditEvent::set(Mixed::Same(before), after, Arc::clone(&label), None)));
                }
            }
            if toggle.sweepable {
                *shared.state.sweep.borrow_mut() =
                    Some(SweepStart { key: key.clone(), column: column.clone(), on, mods, span: cell.x_range(), open });
            }
            emit(events, &handlers, node, app, rt);
        }))
    }

    fn focus(&self, gained: bool, handlers: &Handlers, node: NodeId) -> Option<Call> {
        handlers.call(CollectionEvent::<K, E>::Focus(gained), node)
    }

    fn claimed(&self, point: Pos2, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call> {
        let Hit::Row(at) = self.hit(point, offset)? else { return None };
        let key = self.order.key(at);
        let (shared, handlers) = (Rc::clone(&self.shared), handlers.clone());
        Some(Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
            let state = &shared.state;
            let mut events: Vec<CollectionEvent<K, E>> = Vec::new();
            if moves_lead(state, rt, &key) {
                events.push(CollectionEvent::LeadMoved { key, by: LeadSource::Pointer });
            }
            emit(events, &handlers, node, app, rt);
        }))
    }

    fn edge(&self, point: Pos2, mods: Mods, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call> {
        let Hit::Row(at) = self.hit(point, offset)? else { return None };
        let row = self.layout.rect(at, ScrollPos { x: f64::from(offset.x), y: f64::from(offset.y) });
        // The band lies across the line at its lower row's top, reaching into the row above: the line nearest the
        // point is the band's.
        let y = self.local(point).y;
        let below = if y - row.top() <= row.bottom() - y { at } else { at + 1 };
        let above = below.checked_sub(1)?;
        if below >= self.order.len() {
            return None;
        }
        let (above, below) = (self.order.key(above), self.order.key(below));
        handlers.call(CollectionEvent::<K, E>::EdgePressed { above, below, mods }, node)
    }

    fn takes(&self, intent: &Intent, horizontal: bool, now: f64) -> Option<ModelKey> {
        Some(match intent {
            Intent::Move(mv, mods) => {
                let mv = match (horizontal && self.rtl, *mv) {
                    (true, NavMove::Back) => NavMove::Forward,
                    (true, NavMove::Forward) => NavMove::Back,
                    (_, mv) => mv,
                };
                ModelKey::Move(mv, *mods)
            }
            Intent::Space => ModelKey::Space,
            Intent::TogglePick => ModelKey::TogglePick,
            Intent::Activate => ModelKey::Activate,
            Intent::Text(text) => ModelKey::Text(Arc::clone(text), now),
            intent
                if self.props.deletable
                    && (*intent == Intent::delete(true, Granularity::Unit) || *intent == Intent::delete(false, Granularity::Unit)) =>
            {
                ModelKey::Delete
            }
            _ => return None,
        })
    }

    #[expect(clippy::too_many_lines, reason = "one match over the keys a collection takes at its lead, each arm short")]
    fn key(&self, key: ModelKey, offset: Vec2, handlers: &Handlers, node: NodeId) -> Option<Call> {
        let (fallback, shared, handlers, props) = (Arc::clone(&self.order), Rc::clone(&self.shared), handlers.clone(), self.props);
        let (layout, toggles, folder, label) = (Arc::clone(&self.layout), self.toggles.clone(), Rc::clone(&self.folder), Arc::clone(&self.label));
        let page = super::keys::page_rows(&*self.layout, self.order.len(), self.rows.height());
        let reveals = {
            let (scrolls, layout, view) = (self.scrolls, Arc::clone(&self.layout), self.rows.size());
            move |at: usize| !scrolls || !Rect::from_min_size(offset.to_pos2(), view).contains_rect(layout.rect(at, ScrollPos::default()))
        };
        Some(Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
            let now = Self::now(&shared, &fallback, rt);
            let order = &*now.order;
            if order.is_empty() {
                return;
            }
            let selected = shared.fns.borrow().selected.clone();
            let store = rt.store();
            let test = |at: usize| selected.as_ref().is_some_and(|selected| selected(&*app, &order.key(at), &mut Reader::peeking(store)));
            let picker = Picker { order, selected: &test, lead: now.lead, anchor: now.anchor, seed: None, mode: props.mode, beside_current: false };
            let keys = (LeadSource::Keys, Mods::NONE);
            let mut events: Vec<CollectionEvent<K, E>> = Vec::new();
            // The row the lead moves to, and the anchor a pick leaves.
            let mut moved = None;
            let mut anchor = None;
            // A pick with no Shift: the anchor it leaves is its row.
            let picked = |at: usize, toggle: bool, events: &mut Vec<CollectionEvent<K, E>>| {
                if let Some(event) = pick(&picker, at, (false, toggle), keys) {
                    events.push(retype(event));
                }
                Some(order.key(at))
            };
            let lead = now.lead;
            match key {
                ModelKey::Move(mv, mods) => {
                    if let Some(at) = lead.filter(|&at| order.section_stop(at))
                        && let Some(open) = super::keys::section_move(order, at, mv, mods)
                    {
                        events.extend(open.map(CollectionEvent::Open));
                    } else {
                        let mut nav = NavState::new().page(page).wrap(props.arrows_wrap);
                        nav.lead = lead;
                        nav.anchor = lead.map(|lead| now.anchor.unwrap_or(lead)).filter(|_| mods.extend);
                        match super::keys::nav_step(order, &*layout, &mut nav, mv, mods, lead.is_some()) {
                            NavStep::Moved(to) => {
                                moved = Some(to);
                                if mods.extend && matches!(props.mode, SelectMode::Multi | SelectMode::Cells) {
                                    let from = nav.anchor.unwrap_or(to);
                                    events.push(CollectionEvent::Selection {
                                        change: SelectionChange::Set(range(order, from, to)),
                                        by: keys.0,
                                        mods: keys.1,
                                    });
                                    anchor = Some(order.key(from));
                                } else if !mods.lead && !mods.extend && props.arrows_select {
                                    anchor = picked(to, false, &mut events);
                                }
                            }
                            NavStep::Expand(at) => events.push(CollectionEvent::Open(OpenChange::new(order.key(at), true))),
                            NavStep::Collapse(at) => events.push(CollectionEvent::Open(OpenChange::new(order.key(at), false))),
                            _ => {}
                        }
                    }
                }
                ModelKey::Space => match (lead, props.space) {
                    (Some(row), SpaceAction::Activate) => match props.mode {
                        SelectMode::None => events.push(CollectionEvent::Activate(order.key(row))),
                        mode => anchor = picked(row, mode != SelectMode::Single, &mut events),
                    },
                    (Some(row), SpaceAction::ToggleCell) => {
                        let fns = shared.fns.borrow().clone();
                        let order = &ModelSource::of(Arc::clone(&now.order), &*app, &fns);
                        let first = toggles.iter().find(|(column, _)| order.toggle_enabled(row, column));
                        if let Some((column, toggle)) = first
                            && let Some((on, mut flips)) = super::drag::toggle_flips(order, row, column, *toggle)
                        {
                            // A selected row's cell takes the same cell of every selected row with it, as a sweep would.
                            if test(row) && !toggle.exclusive {
                                let others = (0..order.len()).filter(|&at| {
                                    at != row
                                        && test(at)
                                        && order.enabled(at)
                                        && super::drag::toggle_open(order, at, column)
                                        && order.toggled(at, column) != on
                                });
                                flips.extend(others.map(|at| (at, on)).collect::<Vec<_>>());
                            }
                            for (at, value) in flips {
                                let before = ToggleEdit { key: order.key(at), column: column.clone(), on: !value, mods: Mods::NONE };
                                let after = ToggleEdit { key: order.key(at), column: column.clone(), on: value, mods: Mods::NONE };
                                events.push(CollectionEvent::Toggle(EditEvent::set(Mixed::Same(before), after, Arc::clone(&label), None)));
                            }
                        }
                    }
                    (Some(row), SpaceAction::Preview) => events.push(CollectionEvent::Preview(order.key(row))),
                    _ => {}
                },
                ModelKey::TogglePick => {
                    if let Some(row) = lead {
                        anchor = picked(row, true, &mut events);
                    }
                }
                ModelKey::Activate => match lead {
                    // A disabled lead does not run, as a press on it does not.
                    Some(row) if !order.enabled(row) => events.push(CollectionEvent::Refused(order.key(row))),
                    Some(row) => {
                        // Where the arrows leave the selection, Enter picks the lead it activates.
                        if !props.arrows_select && !test(row) {
                            anchor = picked(row, false, &mut events);
                        }
                        events.push(CollectionEvent::Activate(order.key(row)));
                    }
                    None => {}
                },
                ModelKey::Delete => {
                    let all_selected = || (0..order.len()).filter(|&at| test(at)).collect::<Vec<_>>();
                    let rows = match (props.delete_target, lead) {
                        (DeleteTarget::FocusOrHover, lead) => {
                            Some(all_selected()).filter(|rows| !rows.is_empty()).or_else(|| lead.map(|row| vec![row]))
                        }
                        // The selection when the lead is in it (its rows of the lead's kind), else the lead alone.
                        (_, Some(row)) if test(row) => {
                            let sub = order.sub_row(row).is_some();
                            Some(all_selected().into_iter().filter(|&at| order.sub_row(at).is_some() == sub).collect())
                        }
                        (_, lead) => lead.map(|row| vec![row]),
                    };
                    if let Some(rows) = rows {
                        events.push(CollectionEvent::Delete(rows.into_iter().map(|at| order.key(at)).collect()));
                    }
                }
                ModelKey::Text(text, time) => {
                    let mut typing = shared.state.typing.borrow_mut();
                    let mut prefix = String::new();
                    for letter in text.chars() {
                        prefix = typing.push(letter, time).to_owned();
                    }
                    drop(typing);
                    // A row's text is asked now, of the app (`ListModel::text`), else of the order.
                    let named = shared.fns.borrow().text.clone();
                    let name = |at: usize| {
                        let name = match &named {
                            Some(named) => named(&*app, &order.key(at)).map(std::borrow::Cow::Owned),
                            None => order.text(at),
                        };
                        name.unwrap_or_default()
                    };
                    let to = craft_behavior::TypeAhead::pick(&prefix, lead, order.len(), name, |text| folder.key(text));
                    if let Some(to) = to {
                        moved = Some(to);
                        anchor = picked(to, false, &mut events);
                    }
                }
            }
            let state = &shared.state;
            if let Some(key) = anchor {
                *state.anchor.borrow_mut() = Some(key);
            }
            if let Some(to) = moved {
                let key = order.key(to);
                // A lead a key moved has rested at once.
                if moves_lead(state, rt, &key) {
                    events.insert(0, CollectionEvent::Rested(key.clone()));
                    events.insert(0, CollectionEvent::LeadMoved { key: key.clone(), by: LeadSource::Keys });
                }
                // A lead out of view runs the collection once, which scrolls its rows to it.
                if reveals(to) {
                    *state.reveal_key.borrow_mut() = Some(key);
                    let tick = *rt.store().peek(state.reveal) + 1;
                    state.reveal.set(rt.store_mut(), tick);
                }
            }
            emit(events, &handlers, node, app, rt);
        }))
    }

    fn release(&self, end: Result<bool, CancelReason>, handlers: &Handlers, node: NodeId) -> Option<Call> {
        let state = &self.shared.state;
        if state.held.borrow().is_none() && state.sweep.borrow().is_none() && state.rename_press.borrow().is_none() {
            return None;
        }
        let (fallback, shared, handlers, props) = (Arc::clone(&self.order), Rc::clone(&self.shared), handlers.clone(), self.props);
        Some(Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
            let held = shared.state.held.borrow_mut().take();
            let sweep = shared.state.sweep.borrow_mut().take();
            // A second click on the rename column, ended as a click, asks the collection's run for the rename.
            if let (Some(key), Ok(true)) = (shared.state.rename_press.borrow_mut().take(), end) {
                shared.state.ask_rename(rt.store_mut(), key);
            }
            let mut events: Vec<CollectionEvent<K, E>> = Vec::new();
            if let (Some((key, mods)), Ok(true)) = (held, end) {
                let now = Self::now(&shared, &fallback, rt);
                if let Some(at) = now.order.index_of(&key) {
                    let selected = shared.fns.borrow().selected.clone();
                    let store = rt.store();
                    let test = |at: usize| selected.as_ref().is_some_and(|selected| selected(&*app, &now.order.key(at), &mut Reader::peeking(store)));
                    let picker = Picker {
                        order: &*now.order,
                        selected: &test,
                        lead: now.lead,
                        anchor: now.anchor,
                        seed: None,
                        mode: props.mode,
                        beside_current: props.beside_current,
                    };
                    let event = match props.mode {
                        SelectMode::Single if test(at) => {
                            Some(CollectionEvent::Selection { change: SelectionChange::Clear, by: LeadSource::Pointer, mods })
                        }
                        _ => pick(&picker, at, (false, false), (LeadSource::Pointer, mods)).map(retype),
                    };
                    events.extend(event);
                }
            }
            for (gesture, before, after) in sweep.map(|sweep| sweep.open).unwrap_or_default() {
                events.push(CollectionEvent::Toggle(match end {
                    Ok(_) => EditEvent::commit(gesture, Mixed::Same(before), after),
                    Err(reason) => EditEvent::cancel(gesture, reason, Some(Mixed::Same(before))),
                }));
            }
            emit(events, &handlers, node, app, rt);
        }))
    }

    fn dragged(&self) {
        self.shared.state.held.borrow_mut().take();
        self.shared.state.rename_press.borrow_mut().take();
    }
}
