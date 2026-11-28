//! Views (`contract::View`, docs/contract-rt.md section 2.5): a scope node that keeps its owned props and the place it
//! was entered at, and restarts alone. The view's `ScopeNode` is a ui-rt restart root: a mark under it stops there and
//! the build pass runs the view through [`restart`], with the app the host lent, instead of its owners' builds. A legacy
//! entry scope (`rt/legacy.rs`, section 2.6) is the same node with a body that takes the app mutably.

use std::any::{Any, TypeId};
use std::marker::PhantomData;

use craft_behavior::Proposal;
use craft_ui_rt::{BuildCx, InlineState, Pos2, Rect, State, Vec2};

use super::node::{Kept, ScopeNode};
use super::scope::{ScopeAt, ScopeRun, ScopeShow, hide_scope, keep_scope, measure_scope, run_scope, settle_scope};
use super::sweep::Sweep;
use super::ui::Ui;
use crate::contract::{Id, IdSource, Memo, Reader, View};
use crate::runtime::env::Env;

/// A view's props with its app type erased: what the node keeps to compare the next props and to restart the body.
pub(super) trait ErasedView {
    /// The props are equal to `other`, a value of the same props type.
    fn same(&self, other: &dyn Any) -> bool;
    /// The body over `app`, the app the host lent (any app for a view over `()`). A view's body reads it shared; a
    /// legacy entry scope's body writes it.
    fn body(&self, app: &mut dyn Any, ui: &mut Ui<'_, '_>);
}

struct Props<A, V> {
    view: V,
    app: PhantomData<fn(&A)>,
}

impl<A: 'static, V: View<A>> ErasedView for Props<A, V> {
    fn same(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<V>().is_some_and(|other| *other == self.view)
    }

    fn body(&self, app: &mut dyn Any, ui: &mut Ui<'_, '_>) {
        let app: &dyn Any = app;
        let unit: &dyn Any = &();
        let app = if TypeId::of::<A>() == TypeId::of::<()>() { unit } else { app };
        let app = app.downcast_ref::<A>().expect("the build pass restarts a view only with its app's type lent");
        self.view.body(app, ui);
    }
}

/// What a view's node keeps besides its subtree: the props and the entry its body restarts from.
pub(crate) struct ViewEntry {
    props: Box<dyn ErasedView>,
    /// Where it started at its last run or keep, in window coordinates.
    start: Pos2,
    room: Vec2,
    gap: f32,
    /// The scroll body's view around it (window coordinates), `None` outside every scroll body.
    view: Option<Rect>,
    sweep: Option<State<Sweep>>,
    /// The env the body it was shown in gave (`Env::run_in`); `None` directly under the window root's cursor.
    env: Option<Env>,
    /// What the scope around it hands down beyond its style inputs (`Scoped::scope_key`) when it was entered.
    env_key: u128,
    /// Out of its scroll body's view: its nodes went and it read nothing, so nothing restarts it.
    hidden: bool,
    /// A `Lazy` under it stayed out of view at its last run, which the scroll body around it builds from.
    limited: bool,
    /// A reveal its last restart found, handed to the flow around it at its owner's next visit.
    reveal: Option<Pos2>,
}

impl<'u, 'c> Ui<'u, 'c> {
    /// Shows `view` as a child scope (`contract::View`): it runs now when it is new, its props differ, the env or room
    /// it is shown in moved, or a value its last run read changed; otherwise its node and subtree are kept. `app` is
    /// the app the host lends for the frame, or `&()` for a view that reads none.
    ///
    /// # Panics
    /// At the view's first build, when `A` is neither the lent app's type nor `()`.
    pub fn view<A: 'static, V: View<A>>(&mut self, app: &A, view: V) {
        let erase = |view: V| -> Box<dyn ErasedView> { Box::new(Props { view, app: PhantomData::<fn(&A)> }) };
        self.enter((TypeId::of::<A>(), std::any::type_name::<A>()), super::key::type_key::<V>(), view, erase, &mut |view, ui| view.body(app, ui));
    }

    /// Enters a restart root shown in this flow: a view (`Ui::view`) or a legacy entry scope (`Ui::legacy`). `props` are
    /// compared with the kept ones (`ErasedView::same`), `body` runs the scope's body on them in its owner's build, and
    /// `erase` keeps them for the next compare and for a restart. `wants` is the app type the body takes, and its name.
    pub(super) fn enter<P: 'static>(
        &mut self,
        (wants, name): (TypeId, &'static str),
        type_key: u64,
        props: P,
        erase: impl FnOnce(P) -> Box<dyn ErasedView>,
        body: &mut dyn FnMut(&P, &mut Ui<'_, '_>),
    ) {
        let scope = ScopeShow { id: IdSource::Auto, type_key, memo: Some(0), estimate: 0.0, reveal: false, lazy: true };
        let at = ScopeAt::next(self, &scope);
        let env_key = self.env.scope_key();
        if let Some(under) = self.flow.measuring {
            // A kept view answers from its size cache; on a miss its body runs as a measuring run and fills the cache.
            // The run is no one's reads: the view's own run reads what it shows, and its restart on a size change
            // runs the node that placed it.
            let room = at.place.room;
            let holds = |p: &craft_ui_rt::Peek<'_, Kept>| holds_entry(p, &props, env_key);
            let kept = |p: &craft_ui_rt::Peek<'_, Kept>| holds(p).then(|| p.local.cached(Proposal::Ideal, room)).flatten().map(|size| ((), size));
            let mut measured = Vec2::ZERO;
            let shown = craft_ui_rt::untracked(|| {
                measure_scope(self, &at, under, kept, &mut |ui| {
                    body(&props, ui);
                    measured = ui.flow.content_size();
                })
            });
            if shown.is_some_and(|shown| shown.fresh) {
                // The view's run in this pass (a new view's first run, one with new props) caches it too.
                let measures = self.cx.pass_cell((MEASURED, at.id), Vec::new);
                measures.update(&mut *self.cx, |measures: &mut Vec<(Vec2, Vec2)>| measures.push((room, measured)));
                if let Some(p) = under.and_then(|under| self.cx.peek::<ScopeNode>(under, at.child)).filter(|p| holds(p)) {
                    p.local.cache(Proposal::Ideal, room, measured);
                }
            }
            return;
        }
        let env = Env::inherited();
        let Ui { cx, flow, .. } = self;
        cx.keyed(at.child, |cx| {
            cx.inline(ScopeNode { key: 0, clip: false }, |kept, state, cx| {
                if state.new {
                    let lent = cx.lent_type();
                    assert!(wants == TypeId::of::<()>() || wants == lent, "a scope over `{name}` is shown in a frame that lends another app");
                    cx.restartable(wants);
                }
                if hide_scope(cx, kept, &at, flow) {
                    // Its reads go with this visit, so no write restarts a view that shows nothing.
                    cx.runs();
                    if let Some(entry) = &mut kept.view {
                        entry.hidden = true;
                    }
                    return;
                }
                let shown = kept.id != Id::NULL;
                let same = kept.view.as_ref().is_some_and(|e| !e.hidden && e.props.same(&props) && e.env_key == env_key);
                if shown && same && !state.must_run() && kept.place == at.place {
                    if !state.path {
                        let entry = kept.view.as_mut().expect("a kept view holds its entry");
                        entry.start = at.start;
                        entry.view = flow.view;
                        flow.limited |= entry.limited;
                        if let Some(reveal) = entry.reveal.take() {
                            flow.reveal.get_or_insert(reveal);
                        }
                        keep_scope(cx, kept, flow);
                        return;
                    }
                    // Kept but for a marked node under it: its body runs only to reach that node, on its kept props.
                    cx.reach_only();
                }
                let run = ScopeRun { id: at.id, start: at.start, region: at.region, gap: at.gap, view: flow.view, sweep: flow.sweep, tokens: None };
                let (_, inner) = run_scope(cx, kept, state, run, &mut |ui| body(&props, ui));
                flow.absorb(&inner);
                flow.allocate(Some(cx.node()), inner.content_size(), false);
                settle_scope(cx, kept, &inner, shown);
                sized_in(kept, at.place.room);
                if let Some(measures) = cx.find_pass_cell::<Vec<(Vec2, Vec2)>>((MEASURED, at.id)) {
                    for (room, size) in cx.peek_state(measures) {
                        kept.cache(Proposal::Ideal, *room, *size);
                    }
                }
                kept.id = at.id;
                kept.note_id(cx, at.id);
                kept.place = at.place;
                kept.view = Some(Box::new(ViewEntry {
                    props: erase(props),
                    start: at.start,
                    room: at.place.room,
                    gap: at.gap,
                    view: flow.view,
                    sweep: flow.sweep,
                    env,
                    env_key,
                    hidden: false,
                    limited: inner.limited,
                    reveal: None,
                }));
            })
        });
    }
}

/// The pass cell (`BuildCx::pass_cell`) where the measuring runs of a view's body in a build pass leave the rooms and
/// sizes they measured, keyed with the view's craft `Id`: the view's own run in that pass, on the same props, caches
/// them.
const MEASURED: &str = "craft-view-measured";

/// Whether the view kept on `p` holds for a measure: shown, with `props` and the env key it ran with, and nothing it
/// or anything under it read changed.
fn holds_entry<P: 'static>(p: &craft_ui_rt::Peek<'_, Kept>, props: &P, env_key: u128) -> bool {
    let same = p.local.view.as_ref().is_some_and(|entry| !entry.hidden && entry.props.same(props) && entry.env_key == env_key);
    same && !p.state.path && !p.state.marked
}

/// After a run of the view's body in `room` that its owner lays out again: its size cache holds only that run's size.
fn sized_in(kept: &Kept, room: Vec2) {
    let mut sizes = kept.sizes.borrow_mut();
    sizes.clear();
    sizes.push((Proposal::Ideal, room, kept.size));
}

impl Ui<'_, '_> {
    /// Shows `view` at `rect`, keyed by `key` among this scope's children instead of by its order: a collection's band
    /// row. It runs when it is new, its props differ, the env it is shown in moved, or a value its last run read
    /// changed. Kept, it moves to `rect` without a run, so rows that a change above them shifts run nothing. Its body's
    /// region is `rect`; a restart starts it at its laid-out place.
    ///
    /// # Panics
    /// At the view's first build, when `A` is neither the lent app's type nor `()`.
    pub fn view_at<A: 'static, V: View<A>>(&mut self, rect: Rect, key: u64, app: &A, view: V) {
        let child = craft_ui_rt::hash_key(&("craft-view-at", key));
        let env_key = self.env.scope_key();
        if self.flow.measuring.is_some() {
            return;
        }
        let Ui { cx, flow, .. } = self;
        cx.keyed(child, |cx| {
            cx.inline(ScopeNode { key: 0, clip: false }, |kept, state, cx| {
                if state.new {
                    let (wants, lent) = (TypeId::of::<A>(), cx.lent_type());
                    assert!(
                        wants == TypeId::of::<()>() || wants == lent,
                        "a view over `{}` is shown in a frame that lends another app",
                        std::any::type_name::<A>()
                    );
                    cx.restartable(wants);
                    // What the view shows has its own access nodes: the view only places it.
                    cx.access_transparent();
                }
                let shown = kept.id != Id::NULL;
                let same = kept.view.as_ref().is_some_and(|e| e.props.same(&view) && e.env_key == env_key && e.room == rect.size());
                if shown && same && !state.must_run() {
                    if !state.path {
                        let entry = kept.view.as_mut().expect("a kept view holds its entry");
                        entry.start = rect.min;
                        cx.keep_children();
                        crate::layout::replay_kept(cx, &kept.column_reports);
                        flow.place_at(Some(cx.node()), rect);
                        return;
                    }
                    cx.reach_only();
                }
                // What only a run needs: a kept row moves without them.
                let id = crate::runtime::memory::sub(flow.id, ("view", key));
                let env = Env::inherited();
                let run = ScopeRun { id, start: rect.min, region: rect, gap: 0.0, view: flow.view, sweep: flow.sweep, tokens: None };
                let (_, inner) = run_scope(cx, kept, state, run, &mut |ui| view.body(app, ui));
                flow.absorb(&inner);
                flow.place_at(Some(cx.node()), rect);
                settle_scope(cx, kept, &inner, shown);
                kept.id = id;
                kept.note_id(cx, id);
                kept.view = Some(Box::new(ViewEntry {
                    props: Box::new(Props { view, app: PhantomData }),
                    start: rect.min,
                    room: rect.size(),
                    gap: 0.0,
                    view: flow.view,
                    sweep: flow.sweep,
                    env,
                    env_key,
                    hidden: false,
                    limited: inner.limited,
                    reveal: None,
                }));
            })
        });
    }
}

impl Ui<'_, '_> {
    /// The node of the view [`Ui::view_at`] shows under `key` in this scope, when a call at a rect of `size` would keep
    /// it unrun and reach nothing under it: shown in this scope's env at that size, and neither it nor a node under it
    /// marked. A collection on the model leaves such a row unreached (its props hold) and places it by its index.
    pub(crate) fn kept_view_at(&self, key: u64, size: Vec2) -> Option<craft_ui_rt::NodeId> {
        let child = craft_ui_rt::hash_key(&("craft-view-at", key));
        let p = self.cx.peek::<ScopeNode>(self.cx.node(), child)?;
        let entry = p.local.view.as_ref()?;
        let holds = p.local.id != Id::NULL && !entry.hidden && entry.env_key == self.env.scope_key() && entry.room == size;
        let quiet = !p.state.marked && !p.state.path && !p.state.deliver && !p.state.look;
        (holds && quiet).then_some(p.node)
    }

    /// The node of the view [`Ui::view_at`] showed under `key` in this scope.
    pub(crate) fn view_at_node(&self, key: u64) -> Option<craft_ui_rt::NodeId> {
        self.cx.keyed_child(craft_ui_rt::hash_key(&("craft-view-at", key))).map(|child| child.node)
    }

    /// Drops the view [`Ui::view_at`] showed under `key` in this scope, in a build that keeps its unreached children.
    pub(crate) fn drop_view_at(&mut self, key: u64) {
        self.cx.drop_keyed_child(craft_ui_rt::hash_key(&("craft-view-at", key)));
    }
}

impl Ui<'_, '_> {
    /// Calls `handlers`' handler for `E` with `event` and the lent app after this build pass, before the next round, as
    /// [`CxCore::call`](crate::contract::CxCore::call) does for a component: for an event a pattern's run made (a
    /// pattern has no instance, report 4.1). Nothing happens in a measuring run or when `handlers` has none for `E`.
    ///
    /// # Panics
    /// When `handlers` were written for another app type than the one the host lends.
    pub fn call<E: 'static>(&mut self, handlers: &crate::contract::Handlers, event: E) {
        if self.is_measuring() {
            return;
        }
        handlers.check(self.cx.runtime());
        if let Some(call) = handlers.call(event, self.cx.node()) {
            self.cx.queue_call(call);
        }
    }
}

impl Ui<'_, '_> {
    /// A value derived from the app (Compose's `derivedStateOf` under `remember(deps)`): `f` runs now with `deps`, and
    /// again at a settle when a value it read changed (a `Tracked` field of the app, a [`Memo`] it read through its
    /// [`Reader`]); the node that runs this call reruns only when the result differs (`PartialEq`). The memo belongs to
    /// that node (a view's) and goes with it; it is identified by its call site and its ordinal there, as `Auto` ids are
    /// counted. `f` captures nothing that changes: what it needs from the view's props comes as `deps`, and a run of the
    /// node with other `deps` evaluates it again with them.
    #[track_caller]
    pub fn memo<A: 'static, D: Clone + PartialEq + 'static, T: Clone + PartialEq + 'static>(
        &mut self,
        app: &A,
        deps: D,
        f: impl Fn(&A, &D, &mut Reader<'_>) -> T + 'static,
    ) -> T {
        let memo = self.memo_cell(app, deps, f);
        self.read(memo)
    }

    /// A cell of the node that runs this call (Compose's `remember { mutableStateOf(init()) }`): made with `init` at its
    /// first run, the same cell in every run, freed with the node. A pattern keeps its own state there (it has no
    /// instance, report 4.1): its handlers write it through `Act` (`State::set`), and a run that reads it ([`Ui::get`])
    /// runs again when a write changes it. Identified by its call site and its ordinal there, as [`Ui::memo`] is.
    #[track_caller]
    pub fn state<T: 'static>(&mut self, init: impl FnOnce() -> T) -> craft_ui_rt::State<T> {
        let site = std::panic::Location::caller();
        let (_, child) = self.flow.child(craft_ui_rt::hash_key(&("craft-state", site.file(), site.line(), site.column())), IdSource::Auto);
        // A measuring run makes no cell on the node it runs in: it takes the measured node's own cell, or one that lives
        // until the end of the build pass before that node has one.
        if let Some(under) = self.flow.measuring {
            return match under.and_then(|node| self.cx.find_slot_of::<T>(node, ("craft-state", child))) {
                Some(state) => state,
                None => self.cx.pass_cell(("craft-state", child), init),
            };
        }
        self.cx.slot(("craft-state", child), init)
    }

    /// The value of `state`, read by the running node: a write that changes it runs the node again. A measuring run
    /// reads it untracked.
    pub fn get<T: Clone + 'static>(&mut self, state: craft_ui_rt::State<T>) -> T {
        if self.is_measuring() {
            return self.cx.peek_state(state).clone();
        }
        state.get(&mut *self.cx)
    }

    /// [`Ui::memo`] as a handle, which the running node does not read: other memos read it (a panel's selection, read
    /// by each band row's memo), a collection's `selected` and `lead` closures read it, and an event-time pick peeks it,
    /// each through its [`Reader`]; the node reads it with [`Ui::read`] where its run needs the value. Identified as
    /// [`Ui::memo`] is.
    #[track_caller]
    pub fn memo_cell<A: 'static, D: Clone + PartialEq + 'static, T: PartialEq + 'static>(
        &mut self,
        app: &A,
        deps: D,
        f: impl Fn(&A, &D, &mut Reader<'_>) -> T + 'static,
    ) -> Memo<T> {
        let site = std::panic::Location::caller();
        let (_, child) = self.flow.child(craft_ui_rt::hash_key(&("craft-memo", site.file(), site.line(), site.column())), IdSource::Auto);
        let evaluate = move |deps: D| move |app: &A, mcx: &mut craft_ui_rt::MemoCx<'_>| f(app, &deps, &mut Reader::tracking(mcx));
        // A measuring run makes no memo on the node it runs in: it takes the measured node's memo when it holds these
        // deps, else a memo that lives until the end of the build pass, which nothing reads past it.
        if let Some(under) = self.flow.measuring {
            let cx = &mut *self.cx;
            let held = under
                .and_then(|node| cx.find_slot_of::<Option<(D, craft_ui_rt::MemoCell<T>)>>(node, ("craft-memo", child)))
                .and_then(|holder| cx.peek_state(holder).as_ref().filter(|(held, _)| *held == deps).map(|(_, cell)| *cell));
            if let Some(cell) = held {
                return Memo(cell);
            }
            let holder = cx.pass_cell(("craft-memo", child), || None::<(D, craft_ui_rt::MemoCell<T>)>);
            let held = cx.peek_state(holder).as_ref().map(|(held, cell)| (*held == deps, *cell));
            let cell = match held {
                Some((true, cell)) => return Memo(cell),
                Some((false, cell)) => {
                    cx.rememo(cell, app, evaluate(deps.clone()));
                    cell
                }
                None => cx.pass_memo(app, evaluate(deps.clone())),
            };
            holder.set(&mut *cx, Some((deps, cell)));
            return Memo(cell);
        }
        let cx = &mut *self.cx;
        let holder = cx.slot(("craft-memo", child), || None::<(D, craft_ui_rt::MemoCell<T>)>);
        let held = cx.peek_state(holder).as_ref().map(|(held, cell)| (*held == deps, *cell));
        let cell = match held {
            Some((true, cell)) => return Memo(cell),
            Some((false, cell)) => {
                cx.rememo(cell, app, evaluate(deps.clone()));
                cell
            }
            None => cx.memo_cell(app, evaluate(deps.clone())),
        };
        holder.set(&mut *cx, Some((deps, cell)));
        Memo(cell)
    }

    /// The value of `memo`, read by the running node: a change of it runs the node again. A measuring run peeks it.
    pub fn read<T: Clone + 'static>(&mut self, memo: Memo<T>) -> T {
        if self.is_measuring() {
            return self.cx.peek_state(memo.0.state()).clone();
        }
        memo.0.get(&mut *self.cx)
    }
}

/// Runs the view kept on `kept` alone (its node's [`craft_ui_rt::Element::restart`]): its body on the kept props, at
/// the node's place from the last layout, in the env and room it was entered with. When its size, its column reports,
/// what its scroll body builds from (`limited`) or a reveal changed, the node that placed it runs; otherwise nothing
/// above it does.
pub(crate) fn restart(kept: &mut Kept, app: &mut dyn Any, cx: &mut BuildCx<'_>, state: InlineState) {
    if kept.view.as_ref().is_none_or(|entry| entry.hidden) {
        cx.keep_children();
        return;
    }
    let Some(mut entry) = kept.view.take() else { return };
    if !state.marked && state.path {
        cx.reach_only();
    }
    // Layout moves content (a scroll) without a build: the place a build would use now is the laid-out one.
    let start = cx.laid_out_origin().unwrap_or(entry.start);
    entry.start = start;
    let run = ScopeRun {
        id: kept.id,
        start,
        region: Rect::from_min_size(start, entry.room),
        gap: entry.gap,
        view: entry.view,
        sweep: entry.sweep,
        tokens: None,
    };
    let reports = kept.column_reports.clone();
    let props = &entry.props;
    let mut body = |ui: &mut Ui<'_, '_>| props.body(&mut *app, ui);
    let (_, inner) = match entry.env.clone() {
        Some(env) => Env::entered(env, || run_scope(cx, kept, state, run, &mut body)),
        None => run_scope(cx, kept, state, run, &mut body),
    };
    let resized = settle_scope(cx, kept, &inner, true);
    let limited = std::mem::replace(&mut entry.limited, inner.limited);
    if inner.reveal.is_some() {
        entry.reveal = inner.reveal;
    }
    // A restart that keeps the view's size, column reports and scroll facts keeps its owner's layout, which the sizes
    // cached for other rooms (its owner's measuring runs) are part of; one that changes them runs the owner, which
    // measures again.
    if resized || kept.column_reports != reports || limited != inner.limited || inner.reveal.is_some() {
        sized_in(kept, entry.room);
        cx.rebuild_owner();
    } else {
        kept.cache(Proposal::Ideal, entry.room, kept.size);
    }
    kept.view = Some(entry);
}
