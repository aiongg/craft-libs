//! Leaf views (`contract::LeafView`, docs/contract-rt.md section 2.5): a view whose body shows one component over its
//! region is that component's node. The node keeps the view's props and the place it was entered at beside the
//! component's outputs, is a ui-rt restart root as a view's `ScopeNode` is, and runs the body and the component in one
//! build: no scope node, no scope run and settle, no keyed child, and no transparent access visit between them.

use std::any::{Any, TypeId};
use std::marker::PhantomData;

use craft_ui_rt::{BuildCx, ImePurpose, InlineState, NodeId, Pos2, Rect, State, Vec2};

use super::key::{component_key, type_key};
use super::node::{ComponentNode, Kept};
use super::response::{begin_reads, end_reads};
use super::run::{NodeShow, node_body, sweep_tag};
use super::sweep::Sweep;
use super::ui::{Flow, Ui};
use crate::contract::run::{NoShape, ShowAt};
use crate::contract::{Component, Id, Internal, LeafView, Memo, Reader, Show};
use crate::runtime::env::Env;

/// A leaf view's props with its app type erased: what the node keeps to compare the next props and to restart the body.
trait ErasedLeaf {
    /// The props are equal to `other`, a value of the same props type.
    fn same(&self, other: &dyn Any) -> bool;
    /// The body over `app`, the app the host lent (any app for a view over `()`).
    fn body(&self, app: &dyn Any, ui: &mut LeafUi<'_, '_>);
}

struct Props<A, V> {
    view: V,
    app: PhantomData<fn(&A)>,
}

impl<A: 'static, V: LeafView<A>> ErasedLeaf for Props<A, V> {
    fn same(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<V>().is_some_and(|other| *other == self.view)
    }

    fn body(&self, app: &dyn Any, ui: &mut LeafUi<'_, '_>) {
        let unit: &dyn Any = &();
        let app = if TypeId::of::<A>() == TypeId::of::<()>() { unit } else { app };
        let app = app.downcast_ref::<A>().expect("the build pass restarts a view only with its app's type lent");
        self.view.body(app, ui);
    }
}

/// What a leaf view's node keeps besides the component's outputs: the props and the entry its body restarts from.
pub(crate) struct LeafEntry {
    props: Box<dyn ErasedLeaf>,
    /// The id of the body's cursor, which its memos and cells are keyed under.
    id: Id,
    /// Where it started at its last run or keep, in window coordinates.
    start: Pos2,
    room: Vec2,
    /// The scroll body's view around it (window coordinates), `None` outside every scroll body.
    view: Option<Rect>,
    sweep: Option<State<Sweep>>,
    /// The env the body it was shown in gave (`Env::run_in`); `None` directly under the window root's cursor.
    env: Option<Env>,
    /// What the scope around it hands down beyond its style inputs (`Scoped::scope_key`) when it was entered.
    env_key: u128,
    /// The element facts of the component its body showed: its sweep tag and its text input.
    element: (u64, Option<ImePurpose>),
    /// A reveal its last restart found, handed to the flow around it at its owner's next visit.
    reveal: Option<Pos2>,
}

/// The cursor of a leaf view's body: the memos and cells of the view's node, and [`LeafUi::show`], which shows the one
/// component in that node over the view's region.
pub struct LeafUi<'u, 'c> {
    ui: Ui<'u, 'c>,
    node: Option<LeafNode<'u>>,
}

/// What showing the component needs of the node, taken by the one show.
struct LeafNode<'u> {
    el: &'u mut ComponentNode,
    kept: &'u mut Kept,
    state: InlineState,
    /// The flow the node is placed in: its owner's, or a restart's own at the node's laid-out place.
    flow: &'u mut Flow,
}

impl<'u, 'c> LeafUi<'u, 'c> {
    /// Shows `component` as the view's node over the view's region. The body shows exactly one component.
    ///
    /// # Panics
    /// When the body shows a second component.
    pub fn show<C: Component + Show>(&mut self, mut component: C) -> C::Output {
        let LeafNode { el, kept, state, flow } = self.node.take().expect("a leaf view's body shows one component");
        let mut common = std::mem::take(component.common_mut(Internal::new()));
        let handlers = std::mem::take(&mut common.handlers);
        let place = Env::of(&self.ui);
        let Ui { cx, flow: body, ctx, env } = &mut self.ui;
        let (id, _) = body.child(type_key::<C>(), common.id.clone());
        let key = component_key(&component, &common);
        let element = (sweep_tag(&component, body), component.text_input());
        (el.tag, el.text) = element;
        let rect = body.region;
        // The component is shown from the body's cursor and placed in its env, as a show from the body would be.
        let show = NodeShow {
            id,
            key,
            at: ShowAt::Rect(rect),
            place,
            room: rect.size(),
            common,
            handlers: Some(handlers),
            shown_in: env,
            styles: ctx.styles().generation(),
            element,
            tip: None,
            context: ctx.clone(),
            flow,
            inputs_hold: None,
        };
        node_body(component, kept, state, cx, show, &mut NoShape, C::finish)
    }

    /// [`Ui::memo`] of the view's node.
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

    /// [`Ui::memo_cell`] of the view's node.
    #[track_caller]
    pub fn memo_cell<A: 'static, D: Clone + PartialEq + 'static, T: PartialEq + 'static>(
        &mut self,
        app: &A,
        deps: D,
        f: impl Fn(&A, &D, &mut Reader<'_>) -> T + 'static,
    ) -> Memo<T> {
        self.ui.memo_cell(app, deps, f)
    }

    /// [`Ui::read`] in the view's node.
    pub fn read<T: Clone + 'static>(&mut self, memo: Memo<T>) -> T {
        self.ui.read(memo)
    }

    /// [`Ui::state`] of the view's node.
    #[track_caller]
    pub fn state<T: 'static>(&mut self, init: impl FnOnce() -> T) -> State<T> {
        self.ui.state(init)
    }

    /// [`Ui::get`] in the view's node.
    pub fn get<T: Clone + 'static>(&mut self, state: State<T>) -> T {
        self.ui.get(state)
    }

    /// The view's region, in window coordinates: where its component shows.
    pub fn region(&self) -> Rect {
        self.ui.flow.region
    }

    pub(crate) fn build_cx(&mut self) -> &mut BuildCx<'c> {
        self.ui.cx
    }
}

impl Ui<'_, '_> {
    /// Shows the leaf view `view` at `rect`, keyed by `key` among this scope's children instead of by its order: a
    /// collection's band row. Its node is the node of the one component its body shows over `rect`. It runs when it is
    /// new, its props differ, the env it is shown in or its size moved, or a value its last run read changed (the
    /// body's or the component's). Kept, it moves to `rect` without a run, so rows that a change above them shifts run
    /// nothing; a restart starts it at its laid-out place.
    ///
    /// # Panics
    /// At the view's first build, when `A` is neither the lent app's type nor `()`.
    pub fn leaf_at<A: 'static, V: LeafView<A>>(&mut self, rect: Rect, key: u64, app: &A, view: V) {
        if self.flow.measuring.is_some() {
            return;
        }
        let env_key = self.env.scope_key();
        let Ui { cx, flow, .. } = self;
        let placeholder = ComponentNode { key: 0, tag: 0, text: None };
        cx.keyed(leaf_child(key), |cx| {
            cx.inline_with(placeholder, |el, kept, state, cx| {
                if state.new {
                    let (wants, lent) = (TypeId::of::<A>(), cx.lent_type());
                    assert!(
                        wants == TypeId::of::<()>() || wants == lent,
                        "a view over `{}` is shown in a frame that lends another app",
                        std::any::type_name::<A>()
                    );
                    cx.restartable(wants);
                }
                let shown = kept.id != Id::NULL;
                let same = kept.leaf.as_ref().is_some_and(|e| e.props.same(&view) && e.env_key == env_key && e.room == rect.size());
                if shown && same && !state.must_run() {
                    let entry = kept.leaf.as_mut().expect("a kept leaf view holds its entry");
                    (el.tag, el.text) = entry.element;
                    if !state.path && !state.deliver {
                        entry.start = rect.min;
                        if let Some(reveal) = entry.reveal.take() {
                            flow.reveal.get_or_insert(reveal);
                        }
                        cx.keep_children();
                        crate::layout::replay_kept(cx, &kept.column_reports);
                        flow.place_at(Some(cx.node()), rect);
                        return;
                    }
                    // Kept but for a delivery to it or a marked node under it: its body runs to show the component,
                    // on its kept props, and the build reaches only the marked nodes under it.
                    cx.reach_only();
                }
                let id = crate::runtime::memory::sub(flow.id, ("view", key));
                let env = Env::inherited();
                let entry = Box::new(LeafEntry {
                    props: Box::new(Props { view, app: PhantomData::<fn(&A)> }),
                    id,
                    start: rect.min,
                    room: rect.size(),
                    view: flow.view,
                    sweep: flow.sweep,
                    env,
                    env_key,
                    element: (el.tag, el.text),
                    reveal: None,
                });
                run_leaf(el, kept, state, cx, flow, entry, app);
            })
        });
    }

    /// The node of the leaf view [`Ui::leaf_at`] shows under `key` in this scope, when a call at a rect of `size` would
    /// keep it unrun and reach nothing under it: shown in this scope's env at that size, and neither it nor a node
    /// under it marked. A collection on the model leaves such a row unreached (its props hold) and places it by its
    /// index.
    pub(crate) fn kept_leaf_at(&self, key: u64, size: Vec2) -> Option<NodeId> {
        let p = self.cx.peek::<ComponentNode>(self.cx.node(), leaf_child(key))?;
        let entry = p.local.leaf.as_ref()?;
        let holds = p.local.id != Id::NULL && entry.env_key == self.env.scope_key() && entry.room == size;
        let quiet = !p.state.marked && !p.state.path && !p.state.deliver;
        (holds && quiet).then_some(p.node)
    }

    /// The node of the leaf view [`Ui::leaf_at`] showed under `key` in this scope.
    pub(crate) fn leaf_at_node(&self, key: u64) -> Option<NodeId> {
        self.cx.keyed_child(leaf_child(key)).map(|child| child.node)
    }

    /// Drops the leaf view [`Ui::leaf_at`] showed under `key` in this scope, in a build that keeps its unreached
    /// children.
    pub(crate) fn drop_leaf_at(&mut self, key: u64) {
        self.cx.drop_keyed_child(leaf_child(key));
    }
}

/// The child key of the leaf view shown under `key`.
fn leaf_child(key: u64) -> u64 {
    craft_ui_rt::hash_key(&("craft-leaf-at", key))
}

/// Runs the body of the leaf view `entry` holds in its node, placed in `flow`, and keeps the entry on the node. The
/// body's reads are the node's, with the component's: a run of the component replaces both, a kept component adds the
/// body's to its own.
fn run_leaf(
    el: &mut ComponentNode,
    kept: &mut Kept,
    state: InlineState,
    cx: &mut BuildCx<'_>,
    flow: &mut Flow,
    mut entry: Box<LeafEntry>,
    app: &dyn Any,
) {
    let reads = begin_reads(cx, false);
    let region = Rect::from_min_size(entry.start, entry.room);
    let tokens = super::env::tokens(cx);
    let body = Flow::new(entry.id, entry.start, region, 0.0, tokens).in_view(entry.view).with_sweep(entry.sweep);
    let mut leaf = LeafUi { ui: Ui::new(&mut *cx, body), node: Some(LeafNode { el: &mut *el, kept: &mut *kept, state, flow }) };
    entry.props.body(app, &mut leaf);
    let shown = leaf.node.is_none();
    drop(leaf);
    debug_assert!(shown, "a leaf view's body shows its component");
    end_reads(reads, cx);
    entry.element = (el.tag, el.text);
    kept.leaf = Some(entry);
}

/// Runs the leaf view kept on `kept` alone (its node's [`craft_ui_rt::Element::restart`]): its body on the kept props,
/// at the node's place from the last layout, in the env and room it was entered with. When the component's size, its
/// column reports or a reveal changed, the node that placed it runs; otherwise nothing above it does.
pub(crate) fn restart(el: &mut ComponentNode, kept: &mut Kept, app: &mut dyn Any, cx: &mut BuildCx<'_>, state: InlineState) {
    let Some(mut entry) = kept.leaf.take() else { return };
    if !state.marked {
        cx.reach_only();
    }
    // Layout moves content (a scroll) without a build: the place a build would use now is the laid-out one.
    let start = cx.laid_out_origin().unwrap_or(entry.start);
    entry.start = start;
    let tokens = super::env::tokens(cx);
    let mut flow = Flow::new(entry.id, start, Rect::from_min_size(start, entry.room), 0.0, tokens).in_view(entry.view).with_sweep(entry.sweep);
    let (size, reports) = (kept.size, kept.column_reports.clone());
    let app: &dyn Any = app;
    match entry.env.clone() {
        Some(env) => Env::entered(env, || run_leaf(el, kept, state, cx, &mut flow, entry, app)),
        None => run_leaf(el, kept, state, cx, &mut flow, entry, app),
    }
    let entry = kept.leaf.as_mut().expect("a run keeps the entry");
    if flow.reveal.is_some() {
        entry.reveal = flow.reveal;
    }
    if kept.size != size || kept.column_reports != reports || flow.reveal.is_some() {
        cx.rebuild_owner();
    }
}
