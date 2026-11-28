//! Scopes (docs/contract-rt.md section 2.3): the window root, and the keyed scopes `MemoView` and `Lazy` show
//! ([`show_scope`]). A memo scope runs its closure only when it must; otherwise it returns its kept value and keeps
//! its subtree. Inside a scroll body either scope out of view keeps only its extent.

use craft_ui_rt::{BuildCx, Pos2, Rect, Vec2};

use super::env::EnvCells;
use super::node::{Place, ScopeNode};
use super::pending::JobBoard;
use super::response::{begin_reads, end_reads};
use super::sweep::Sweep;
use super::ui::{Flow, Ui};
use crate::contract::{Id, IdSource, Shown};
use crate::contract::{MemoKey, MemoProps};
use crate::runtime::shift::RecordShift;

/// The content of a window's inline root: call it from the closure passed to
/// `Driver::step_with`/`Runtime::frame_with`. The root scope runs whenever ui-rt runs that closure:
/// input reached a node under it, or a read in it changed (it reads the viewport and the tokens,
/// and the interaction facts its code reads from responses).
pub fn window_root<R>(cx: &mut BuildCx<'_>, f: impl FnOnce(&mut Ui<'_, '_>) -> R) -> R {
    window_root_with(cx, WindowEnv::default(), f)
}

/// What the host gives a window root: cells it writes (a language change, a theme switch) and the board
/// its jobs deliver through. A window with none gets cells of its own and a board no thread wakes.
#[derive(Default, Clone)]
pub struct WindowEnv {
    /// The env cells of the window.
    pub cells: Option<EnvCells>,
    /// The background jobs of the window.
    pub jobs: Option<JobBoard>,
    /// The app's commands: the window root runs the command a key no node took is bound to.
    pub commands: Option<super::commands::CommandBoard>,
}

/// [`window_root`] with what the app host gives every window (`craft_ui::app`): its env cells, job board and
/// command board. Public at `runtime::windows::window_root_with`.
pub fn window_root_with<R>(cx: &mut BuildCx<'_>, env: WindowEnv, f: impl FnOnce(&mut Ui<'_, '_>) -> R) -> R {
    let window = cx.window();
    cx.inline(ScopeNode { key: 0, clip: false }, |kept, state, cx| {
        cx.count_scope();
        cx.runs();
        if state.new {
            cx.mark_changed();
        }
        let cells = match (env.cells, kept.env) {
            (Some(given), _) => given,
            (None, Some(own)) => own,
            (None, None) => {
                let tokens = cx.env().tokens;
                EnvCells::owned(cx, tokens)
            }
        };
        kept.env = Some(cells);
        kept.window_root = true;
        cx.provide(cells);
        cx.provide(kept.menu.get_or_insert_with(Default::default).clone());
        cx.provide(kept.alt_claims.get_or_insert_with(Default::default).clone());
        cx.provide(kept.focus_part.get_or_insert_with(Default::default).clone());
        crate::fonts::refresh_facts(cx, cells);
        let ids = cx.slot("craft-node-ids", super::ids::NodeIds::default);
        let ids = cx.peek_state(ids).clone();
        cx.provide(ids);
        if let Some(jobs) = env.jobs {
            cx.provide(jobs);
        }
        if let Some(commands) = env.commands {
            cx.provide(commands.clone());
            kept.commands = Some(commands);
        }
        crate::contract::context::Context::enter_root(cx, Some(cells));
        let reads = begin_reads(cx, true);
        let viewport = cx.env().viewport.get(cx);
        let tokens = super::env::tokens(cx);
        let gap = tokens.space.gap.stack;
        let region = Rect::from_min_size(Pos2::ZERO, viewport);
        let sweep = match kept.sweep {
            Some(cell) => cell,
            None => *kept.sweep.insert(cx.state(Sweep::default())),
        };
        let flow = Flow::new(Id::NULL.with(("craft-window", window)), Pos2::ZERO, region, gap, tokens).with_sweep(Some(sweep));
        let mut ui = Ui::new(cx, flow);
        let out = f(&mut ui);
        let Ui { cx, mut flow, .. } = ui;
        end_reads(reads, cx);
        super::node::set_drawn(&mut kept.drawn, cx, flow.take_drawn(Pos2::ZERO));
        if kept.placed != flow.placed || kept.size != viewport {
            kept.placed = flow.placed;
            kept.size = viewport;
            cx.request_layout();
        }
        out
    })
}

/// What a keyed scope is: a `MemoView` (its closure runs only when its key, place or reads moved, or a node under it
/// is marked) or a `Lazy` (its closure runs whenever its owner's build reaches it in view).
pub(crate) struct ScopeShow {
    /// The scope's craft `Id` source and its ui-rt type key.
    pub(crate) id: IdSource,
    pub(crate) type_key: u64,
    /// The memo key (props, `fn`, scope); `None` for a `Lazy`.
    pub(crate) memo: Option<u64>,
    /// The extent down the scroll axis before the first run.
    pub(crate) estimate: f32,
    /// The scroll body glides until the scope starts at the view's start.
    pub(crate) reveal: bool,
    /// Out of a scroll body's view the scope keeps only its extent (`MemoView`, `Lazy`); an env scope always shows.
    pub(crate) lazy: bool,
}

/// How a kept value moves with its scope (`Shift::shifted`); `None` keeps it as it is.
pub(crate) type ShiftFn<R> = Option<fn(&R, &RecordShift) -> R>;

/// What a memo scope keeps of its last run: the value and where the scope started, so a keep at another position
/// returns the value moved (`Shift`).
struct KeptValue<R> {
    value: R,
    origin: Pos2,
}

/// Where a keyed scope sits in the flow of the `Ui` that shows it: its craft `Id` and ui-rt child key, where it starts,
/// its room, the region its content lays out in and the gap its content puts between children.
pub(crate) struct ScopeAt {
    pub(crate) id: Id,
    pub(crate) child: u64,
    pub(crate) start: Pos2,
    pub(crate) place: Place,
    pub(crate) region: Rect,
    pub(crate) estimate: Vec2,
    pub(crate) gap: f32,
    lazy: bool,
}

impl ScopeAt {
    /// The place of the next child of `ui`'s flow for `scope`: counted as that child.
    pub(crate) fn next(ui: &mut Ui<'_, '_>, scope: &ScopeShow) -> ScopeAt {
        let (id, child) = ui.flow.child(scope.type_key, scope.id);
        let start = ui.flow.next_min();
        let room = ui.flow.room();
        if scope.reveal {
            ui.flow.reveal = Some(start);
        }
        // A memo scope's content is a layout room of its own (its place's room); a lazy one runs in the column below it.
        let region = match scope.memo {
            Some(_) => Rect::from_min_size(start, room),
            None => Rect::from_min_size(start, Vec2::new(room.x, f32::INFINITY)),
        };
        let gap = ui.flow.tokens.space.gap.stack;
        ScopeAt { id, child, start, place: Place { room }, region, estimate: Vec2::new(room.x, scope.estimate), gap, lazy: scope.lazy }
    }

    /// Whether content of `extent` from the start meets `view` (always outside a scroll body or for a scope that always
    /// shows).
    pub(crate) fn in_view(&self, extent: Vec2, view: Option<Rect>) -> bool {
        !self.lazy || view.is_none_or(|v| v.intersects(Rect::from_min_size(self.start, extent)))
    }
}

/// A scope's content in a measuring run of the flow around it: `kept` answers for a scope that would be kept (its kept
/// value and size), else the content runs as a measuring run. `None` out of view.
pub(crate) fn measure_scope<R>(
    ui: &mut Ui<'_, '_>,
    at: &ScopeAt,
    under: Option<craft_ui_rt::NodeId>,
    kept: impl FnOnce(&craft_ui_rt::Peek<'_, super::node::Kept>) -> Option<(R, Vec2)>,
    content: &mut dyn FnMut(&mut Ui<'_, '_>) -> R,
) -> Option<Shown<R>> {
    let peeked = under.and_then(|u| ui.cx.peek::<ScopeNode>(u, at.child));
    let node = peeked.as_ref().map(|p| p.node);
    let shown = peeked.as_ref().filter(|p| p.local.id != Id::NULL).map(|p| p.local.size);
    let extent = shown.unwrap_or(at.estimate);
    if !at.in_view(extent, ui.flow.view) {
        ui.flow.allocate(None, extent, false);
        return None;
    }
    if let Some((value, size)) = peeked.as_ref().and_then(kept) {
        ui.flow.allocate(None, size, false);
        return Some(Shown { value, fresh: false });
    }
    let flow = Flow::new(at.id, at.start, at.region, at.gap, ui.flow.tokens.clone()).in_view(ui.flow.view).measuring(node);
    let mut inner = Ui::new(ui.cx, flow);
    let value = content(&mut inner);
    let size = inner.flow.content_size();
    ui.flow.absorb(&inner.flow);
    ui.flow.allocate(None, size, false);
    Some(Shown { value, fresh: true })
}

/// A scope out of the view of its scroll body: it keeps its extent and its nodes go. `true` when it is.
pub(crate) fn hide_scope(cx: &mut BuildCx<'_>, kept: &mut super::node::Kept, at: &ScopeAt, flow: &mut Flow) -> bool {
    let extent = if kept.id != Id::NULL { kept.size } else { at.estimate };
    if at.in_view(extent, flow.view) {
        return false;
    }
    flow.limited = true;
    flow.allocate(Some(cx.node()), extent, false);
    if !kept.placed.is_empty() {
        kept.placed.clear();
        cx.request_layout();
    }
    true
}

/// A scope kept as its last run left it: its subtree stays, its column reports go to the open groups again and it
/// takes its kept size in `flow`.
pub(crate) fn keep_scope(cx: &mut BuildCx<'_>, kept: &super::node::Kept, flow: &mut Flow) {
    cx.keep_children();
    crate::layout::replay(&crate::contract::Context::of_build(cx), &kept.column_reports);
    flow.allocate(Some(cx.node()), kept.size, false);
}

/// What a scope's content gets to run in its node: the flow's start facts, and whether its reads and tokens are its
/// own (a memo scope or a view) or its owner's (a `Lazy`).
pub(crate) struct ScopeRun {
    pub(crate) id: Id,
    pub(crate) start: Pos2,
    pub(crate) region: Rect,
    pub(crate) gap: f32,
    pub(crate) view: Option<Rect>,
    pub(crate) sweep: Option<craft_ui_rt::State<Sweep>>,
    /// The tokens of the owner's flow, for a scope whose reads are its owner's; `None`: the scope reads them itself.
    pub(crate) tokens: Option<std::sync::Arc<craft_theme::Tokens>>,
}

/// Runs a scope's content in its node (`cx`): its column reports and drawing are kept on `kept`. Returns the value and
/// the content's flow; the caller places the node.
pub(crate) fn run_scope<R>(
    cx: &mut BuildCx<'_>,
    kept: &mut super::node::Kept,
    state: craft_ui_rt::InlineState,
    run: ScopeRun,
    content: &mut dyn FnMut(&mut Ui<'_, '_>) -> R,
) -> (R, Flow) {
    cx.count_scope();
    cx.runs();
    if state.new {
        cx.mark_changed();
    }
    let own = run.tokens.is_none();
    let tokens = match run.tokens {
        Some(tokens) => tokens,
        None => super::env::tokens(cx),
    };
    let reads = own.then(|| begin_reads(cx, false));
    let mut inner = Ui::new(cx, Flow::new(run.id, run.start, run.region, run.gap, tokens).in_view(run.view).with_sweep(run.sweep));
    let ctx = inner.ctx().clone();
    crate::layout::begin_capture(&ctx);
    let value = content(&mut inner);
    kept.column_reports = crate::layout::end_capture(&ctx);
    let Ui { cx, flow: mut inner, .. } = inner;
    if let Some(reads) = reads {
        end_reads(reads, cx);
    }
    super::node::set_drawn(&mut kept.drawn, cx, inner.take_drawn(run.start));
    (value, inner)
}

/// Takes over what a scope's content placed: its children's places and its size, with the node's layout requested
/// when either moved. Returns whether the size moved.
pub(crate) fn settle_scope(cx: &mut BuildCx<'_>, kept: &mut super::node::Kept, inner: &Flow, shown: bool) -> bool {
    let size = inner.content_size();
    let resized = kept.size != size;
    if kept.placed != inner.placed || resized || !shown {
        kept.placed = inner.placed.clone();
        kept.size = size;
        cx.mark_changed();
        cx.request_layout();
    }
    resized
}

/// Shows a keyed scope in the flow of `ui` (module docs). `None` when it is out of the view of the scroll body it is
/// in: it keeps its extent then, and its nodes go. `Shown::fresh` is true when `content` ran in this build.
pub(crate) fn show_scope<R: Clone + 'static>(
    ui: &mut Ui<'_, '_>,
    scope: ScopeShow,
    shift: ShiftFn<R>,
    content: &mut dyn FnMut(&mut Ui<'_, '_>) -> R,
) -> Option<Shown<R>> {
    let at = ScopeAt::next(ui, &scope);
    if let Some(under) = ui.flow.measuring {
        // A kept memo scope answers with its kept size and value.
        let kept = |p: &craft_ui_rt::Peek<'_, super::node::Kept>| {
            (scope.memo.is_some() && p.local.key == scope.memo.map(u128::from) && !p.state.path && !p.state.marked && p.local.place == at.place)
                .then(|| kept_value::<R>(p.local, at.start, shift).map(|v| (v, p.local.size)))
                .flatten()
        };
        return measure_scope(ui, &at, under, kept, content);
    }
    let Ui { cx, flow, .. } = ui;
    let key = scope.memo.unwrap_or(0);
    cx.keyed(at.child, |cx| {
        cx.inline(ScopeNode { key, clip: false }, |kept, state, cx| {
            if hide_scope(cx, kept, &at, flow) {
                return None;
            }
            let shown = kept.id != Id::NULL;
            if scope.memo.is_some()
                && shown
                && !state.must_run()
                && !state.path
                && kept.place == at.place
                && let Some(value) = kept_value::<R>(kept, at.start, shift)
            {
                keep_scope(cx, kept, flow);
                return Some(Shown { value, fresh: false });
            }
            // Kept but for a marked node under it: its content runs only to reach that node, on the inputs of its
            // last run.
            if scope.memo.is_some() && shown && !state.must_run() && state.path && kept.place == at.place {
                cx.reach_only();
            }
            let run = ScopeRun {
                id: at.id,
                start: at.start,
                region: at.region,
                gap: at.gap,
                view: flow.view,
                sweep: flow.sweep,
                tokens: scope.memo.is_none().then(|| flow.tokens.clone()),
            };
            let (value, inner) = run_scope(cx, kept, state, run, content);
            flow.absorb(&inner);
            flow.allocate(Some(cx.node()), inner.content_size(), false);
            settle_scope(cx, kept, &inner, shown);
            kept.id = at.id;
            kept.note_id(cx, at.id);
            kept.place = at.place;
            if scope.memo.is_some() {
                kept.key = Some(u128::from(key));
                kept.value = Some(Box::new(KeptValue { value: value.clone(), origin: at.start }));
            }
            Some(Shown { value, fresh: true })
        })
    })
}

/// A memo scope's kept value, moved to `start` when the scope starts elsewhere than where it ran.
fn kept_value<R: Clone + 'static>(kept: &super::node::Kept, start: Pos2, shift: ShiftFn<R>) -> Option<R> {
    let kept = kept.value.as_ref()?.downcast_ref::<KeptValue<R>>()?;
    let offset = start - kept.origin;
    Some(match shift {
        Some(shift) if offset != Vec2::ZERO => shift(&kept.value, &RecordShift::by(offset)),
        _ => kept.value.clone(),
    })
}

/// A memo scope keyed by `props` with no out-of-view rule: an env scope's subtree. Its closure runs only when the
/// props key or the place moved, a read in its last run changed, or a node under it was marked.
pub(crate) fn memo<P: MemoProps, R: Clone + 'static>(ui: &mut Ui<'_, '_>, props: &P, mut content: impl FnMut(&mut Ui<'_, '_>, &P) -> R) -> R {
    let mut key = MemoKey::new();
    key.feed_hash(&P::identity());
    props.key(&mut key);
    let scope = ScopeShow {
        id: IdSource::Auto,
        type_key: super::key::type_key::<P>(),
        memo: Some(super::key::fold(key.finish())),
        estimate: 0.0,
        reveal: false,
        lazy: false,
    };
    match show_scope(ui, scope, None, &mut |ui| content(ui, props)) {
        Some(shown) => shown.value,
        None => unreachable!("a scope with no out-of-view rule always shows"),
    }
}
