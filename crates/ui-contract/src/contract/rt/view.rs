//! Views (`contract::View`, docs/contract-rt.md section 2.5): a scope node that keeps its owned props and the place it
//! was entered at, and restarts alone. The view's `ScopeNode` is a ui-rt restart root: a mark under it stops there and
//! the build pass runs the view through [`restart`], with the app the host lent, instead of its owners' builds.

use std::any::{Any, TypeId};
use std::marker::PhantomData;

use craft_ui_rt::{BuildCx, InlineState, Pos2, Rect, State, Vec2};

use super::node::{Kept, ScopeNode};
use super::scope::{ScopeAt, ScopeRun, ScopeShow, hide_scope, keep_scope, measure_scope, run_scope, settle_scope};
use super::sweep::Sweep;
use super::ui::Ui;
use crate::contract::{Id, IdSource, View};
use crate::runtime::env::Env;

/// A view's props with its app type erased: what the node keeps to compare the next props and to restart the body.
trait ErasedView {
    /// The props are equal to `other`, a value of the same view type.
    fn same(&self, other: &dyn Any) -> bool;
    /// The body over `app`, the app the host lent (any app for a view over `()`).
    fn body(&self, app: &dyn Any, ui: &mut Ui<'_, '_>);
}

struct Props<A, V> {
    view: V,
    app: PhantomData<fn(&A)>,
}

impl<A: 'static, V: View<A>> ErasedView for Props<A, V> {
    fn same(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<V>().is_some_and(|other| *other == self.view)
    }

    fn body(&self, app: &dyn Any, ui: &mut Ui<'_, '_>) {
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
        let scope = ScopeShow { id: IdSource::Auto, type_key: super::key::type_key::<V>(), memo: Some(0), estimate: 0.0, reveal: false, lazy: true };
        let at = ScopeAt::next(self, &scope);
        let env_key = self.env.scope_key();
        if let Some(under) = self.flow.measuring {
            let kept = |p: &craft_ui_rt::Peek<'_, Kept>| {
                let entry = p.local.view.as_ref()?;
                let same = !entry.hidden && entry.props.same(&view) && entry.env_key == env_key;
                (same && !p.state.path && !p.state.marked && p.local.place == at.place).then_some(((), p.local.size))
            };
            let _ = measure_scope(self, &at, under, kept, &mut |ui| view.body(app, ui));
            return;
        }
        let env = Env::inherited();
        let Ui { cx, flow, .. } = self;
        cx.keyed(at.child, |cx| {
            cx.inline(ScopeNode { key: 0, clip: false }, |kept, state, cx| {
                if state.new {
                    let (wants, lent) = (TypeId::of::<A>(), cx.lent_type());
                    assert!(
                        wants == TypeId::of::<()>() || wants == lent,
                        "a view over `{}` is shown in a frame that lends another app",
                        std::any::type_name::<A>()
                    );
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
                let same = kept.view.as_ref().is_some_and(|e| !e.hidden && e.props.same(&view) && e.env_key == env_key);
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
                let (_, inner) = run_scope(cx, kept, state, run, &mut |ui| view.body(app, ui));
                flow.absorb(&inner);
                flow.allocate(Some(cx.node()), inner.content_size(), false);
                settle_scope(cx, kept, &inner, shown);
                kept.id = at.id;
                kept.note_id(cx, at.id);
                kept.place = at.place;
                kept.view = Some(Box::new(ViewEntry {
                    props: Box::new(Props { view, app: PhantomData }),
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

/// Runs the view kept on `kept` alone (its node's [`craft_ui_rt::Element::restart`]): its body on the kept props, at
/// the node's place from the last layout, in the env and room it was entered with. When its size, its column reports,
/// what its scroll body builds from (`limited`) or a reveal changed, the node that placed it runs; otherwise nothing
/// above it does.
pub(crate) fn restart(kept: &mut Kept, app: &dyn Any, cx: &mut BuildCx<'_>, state: InlineState) {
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
    let mut body = |ui: &mut Ui<'_, '_>| props.body(app, ui);
    let (_, inner) = match entry.env.clone() {
        Some(env) => Env::entered(env, || run_scope(cx, kept, state, run, &mut body)),
        None => run_scope(cx, kept, state, run, &mut body),
    };
    let resized = settle_scope(cx, kept, &inner, true);
    let limited = std::mem::replace(&mut entry.limited, inner.limited);
    if inner.reveal.is_some() {
        entry.reveal = inner.reveal;
    }
    if resized || kept.column_reports != reports || limited != inner.limited || inner.reveal.is_some() {
        cx.rebuild_owner();
    }
    kept.view = Some(entry);
}
