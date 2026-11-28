//! A component's run inside its scope's build, and the keep decision before it (docs/contract-rt.md
//! sections 3.3, 4, 7, 8 and 15).
//!
//! The real `contract::Component` hooks run here in the pipeline's order: 1 env and 2 style
//! ([`begin`], also for a kept node, whose settled `Cx` reads them), 3 id (the reconcile,
//! `Flow::child`), 4 value, 5 measure (or the node's size cache), 6 place, 7 parts, 8 sense, 9
//! update, 10 overlay, 11 apply, 12 state and 13 paint (once per recorded pointer look), 15 settle,
//! 16 report (access once per run, never per look), 17 finish with the bound command's fire. A node
//! whose type, component key and room are unchanged and that carries no mark runs none of them:
//! `finish` gets a settled `Cx` built from what the node kept. A kept leaf whose steps 1 and 2 read
//! what they read at its last kept visit takes that visit's steps 1, 2 and 4 too (`keep_thin`).

use std::cell::{Cell, RefCell, RefMut};
use std::sync::Arc;

use craft_behavior::{Flow as Geometry, Intent, PartRef, PressPhase, PressState, Proposal};
use craft_theme::Tokens;
use craft_ui_rt::{BuildCx, Gesture, HitShape, InlineState, InteractFact, NodeId, PointerButton, Pos2, Rect, Sense, Vec2, Writes as _};
use smallvec::SmallVec;

use super::access::Access;
use super::focus::RingShape;
use super::key::{component_key, fold, type_key};
use super::node::{ComponentNode, Kept, KeptPart, KeptSteps, NodeInput, PaintLook, Painted, Place, Pointer, part_id};
use super::overlay::PopupStates;
use super::response::{self, InputFacts};
use super::sweep;
use super::tip;
use super::ui::{Flow, Ui};
use crate::contract::Context;
use crate::contract::Response;
use crate::contract::cx::RunIo;
use crate::contract::overlay::{drive_toggles, note_activation, run_overlay};
use crate::contract::paint_ui::{Shown, UiHost};
use crate::contract::run::{Measuring, NoShape, ShapeHooks, ShowAt, TypeFacts, core_for, paint_ui};
use crate::contract::steps::{self, MeasureIn, ValueStep};
use crate::contract::{Activation, ActivationRule, Common, Component, Cx, CxCore, Id, Internal, Meta, Resolved, TipFn, Validity, ValueOf};
use crate::primitives::{Canvas, FrameServices, PartResult, Services};
use crate::runtime::access::{Role, fold};
use crate::runtime::commands::{CommandBoard, CommandChain, FireSource, InboxCells, InboxIn, register_inboxes};
use crate::runtime::env::{AppValues, Env};
use crate::runtime::memory::{MemoryStage, sub};

/// What steps 1 and 2 resolve before the keep decision: `Common` moved out of the component, the env
/// the node shows in, the bound command and the style from the window's cache.
pub(crate) struct Begun<C: Component> {
    pub(crate) env: Env,
    pub(crate) common: Common,
    pub(crate) step1: steps::EnvStep,
    pub(crate) style: Arc<C::Style>,
    pub(crate) facts: TypeFacts,
}

impl<C: Component> Begun<C> {
    /// `Common` after step 1, for the node `id`.
    pub(crate) fn resolved(&self, id: Id) -> Resolved<'_> {
        steps::resolved(id, &self.step1, &self.common)
    }

    /// The node `id` is an instance of its `Common::command_scope`: its steps, and what it shows, run with the
    /// instance on the env's command chain, so the scope's commands reach it while it holds key focus. Style
    /// resolved before this, under the env its parent placed it in.
    pub(crate) fn enter_instance(&mut self, id: Id) {
        if let Some(env) = instance_env(&self.env, &self.common, id) {
            self.env = env;
        }
    }
}

/// `env` with the node `id` on its command chain, when `common` makes it an instance of a command scope that `env`'s
/// chain does not end in (`Begun::enter_instance`).
fn instance_env(env: &Env, common: &Common, id: Id) -> Option<Env> {
    let scope = common.command_scope?;
    (env.view().command_chain().innermost(scope.name()) != Some(id))
        .then(|| env.derive_local(|scoped| scoped.inherited_mut().commands = scoped.commands.pushed(scope, id)))
}

/// Steps 1 and 2 under the env the node's parent places it in. `Env::of` registers its reads for the
/// scope that shows the node, so an env write reruns that scope (contract-rt 15.13 item 6).
pub(crate) fn begin<C: Component>(component: &mut C, ui: &mut Ui<'_, '_>) -> Begun<C> {
    let env = Env::of(ui);
    begin_in(component, ui, env)
}

/// Steps 1 and 2 under `env`: the env the parent hands the node (a composite's child inherits its
/// enabled state and size through it).
pub(crate) fn begin_in<C: Component>(component: &mut C, ui: &mut Ui<'_, '_>, env: Env) -> Begun<C> {
    let common = std::mem::take(component.common_mut(Internal::new()));
    begin_common(component, common, ui, env)
}

/// Steps 1 and 2 under `env` with `common` already taken out of the component.
fn begin_common<C: Component>(component: &C, common: Common, ui: &mut Ui<'_, '_>, env: Env) -> Begun<C> {
    let step1 = steps::env(&env, &common, steps::variants::<C>(common.variant, &env), &mut |command| ui.resolve_command(command.clone()));
    let ctx = ui.ctx.clone();
    begun(component, common, env, step1, ui.build_cx(), &ctx)
}

/// Steps 1 and 2 of a node, run in the node `cx` builds: its bound command resolves there, so the node itself reads the
/// command's state and runs again when it changes, and a visit that keeps the node thin (`keep_thin`) leaves that read
/// in place. `chain` is the command chain of the cursor that shows the node.
fn begin_node<C: Component>(component: &C, common: Common, cx: &mut BuildCx<'_>, ctx: &Context, (env, chain): (Env, &CommandChain)) -> Begun<C> {
    let step1 = steps::env(&env, &common, steps::variants::<C>(common.variant, &env), &mut |command| {
        super::commands::resolve_in(cx, ctx, chain, command.clone())
    });
    begun(component, common, env, step1, cx, ctx)
}

fn begun<C: Component>(component: &C, common: Common, env: Env, step1: steps::EnvStep, cx: &mut BuildCx<'_>, ctx: &Context) -> Begun<C> {
    let style = steps::style::<C>(cx, ctx, &steps::style_cx(&env, &step1), component.style_key());
    Begun { env, common, step1, style, facts: TypeFacts::of::<C>() }
}

/// Keeps the band row `id` its collection kept before building it (the source's row version and the collection's
/// inputs held, docs/contract-rt.md 15.5): the row's node stays as it is, placed at `rect` in `ui`'s flow, and nothing
/// of it runs. Returns false, keeping nothing, when the node is missing, has never run, or carries a mark or the path:
/// the collection then builds the row.
pub(crate) fn keep_row(ui: &mut Ui<'_, '_>, id: Id, rect: Rect) -> bool {
    let parent = ui.cx.node();
    let Some(peeked) = ui.cx.peek::<ComponentNode>(parent, id.value()) else { return false };
    if peeked.state.marked
        || peeked.state.path
        || peeked.state.deliver
        || peeked.state.look
        || peeked.local.key.is_none()
        || peeked.local.painted.is_none()
    {
        return false;
    }
    let node = peeked.node;
    crate::layout::replay(&ui.ctx, &peeked.local.column_reports);
    ui.cx.keep_keyed(id.value());
    ui.cx.count_kept();
    place_in(&mut ui.flow, Some(node), ShowAt::Rect(rect), rect.size());
    true
}

/// Whether `component`, built afresh for the band row `id` its collection kept, has the key the row's node holds: a
/// debug check that the source's row version covers everything the row is built from.
#[cfg(debug_assertions)]
pub(crate) fn kept_row_key_holds<C: Component>(ui: &Ui<'_, '_>, id: Id, mut component: C) -> bool {
    let common = std::mem::take(component.common_mut(Internal::new()));
    let key = component_key(&component, &common);
    ui.cx.peek::<ComponentNode>(ui.cx.node(), id.value()).is_some_and(|peeked| peeked.local.key == key)
}

/// The proposal a show measures its component with in its room: its least size under a least sweep, else its ideal
/// size. A run caches its size under it.
pub(crate) fn shown_proposal(env: &Env) -> Proposal {
    if env.least { Proposal::Min } else { Proposal::Ideal }
}

/// Whether a node keeps its outputs: it ran before with this component key and carries no mark.
/// The bridge's own key decides (ui-rt's `key_moved` is not consulted), so a run that writes its
/// binding keeps the key taken after the write. Its room may have moved: what it shows depends on
/// its size, which the size cache or `measure` gives for the new room.
pub(crate) fn holds(kept: &Kept, key: Option<u128>, state: InlineState) -> bool {
    !state.new && !state.marked && key.is_some() && kept.key == key && kept.painted.is_some()
}

/// The sweep group of a sweeping toggle: the id of the layout it is shown in.
pub(crate) fn sweep_tag<C: Component>(component: &C, flow: &Flow) -> u64 {
    if component.sweep_value().is_some() { flow.id.value() | 1 } else { 0 }
}

/// The build of one run, lent per call (INT-1b decision 2): the canvas borrows the paint services
/// per draw, and `PaintUi::child`, `MeasureCx::child` and a collection's content build a `Ui` over
/// it per call. The children shown through it are placed in `flow`, the node's own flow.
pub(crate) struct RunHost<'h, 'b, 'c> {
    cx: HostBuild<'h, 'b, 'c>,
    flow: RefCell<Option<Flow>>,
    ctx: Context,
    env: Env,
    scale: f32,
}

/// The build a host lends per call: its own, or the run's, which the run's core shares for the hooks' window reads
/// (`RunIo::build`).
enum HostBuild<'h, 'b, 'c> {
    Own(RefCell<&'b mut BuildCx<'c>>),
    Shared(&'h RefCell<&'b mut BuildCx<'c>>),
}

impl<'h, 'b, 'c> RunHost<'h, 'b, 'c> {
    pub(crate) fn new(cx: &'b mut BuildCx<'c>, flow: Flow, ctx: Context, env: Env) -> RunHost<'h, 'b, 'c> {
        let scale = cx.scale();
        RunHost { cx: HostBuild::Own(RefCell::new(cx)), flow: RefCell::new(Some(flow)), ctx, env, scale }
    }

    /// A host over the run's build `build`, which the run's core reads through between the host's calls.
    pub(crate) fn shared(build: &'h RefCell<&'b mut BuildCx<'c>>, flow: Flow, ctx: Context, env: Env) -> RunHost<'h, 'b, 'c> {
        let scale = build.borrow_mut().scale();
        RunHost { cx: HostBuild::Shared(build), flow: RefCell::new(Some(flow)), ctx, env, scale }
    }

    /// The run's build, for a step that needs it between draws.
    pub(crate) fn cx(&self) -> RefMut<'_, &'b mut BuildCx<'c>> {
        match &self.cx {
            HostBuild::Own(cx) => cx.borrow_mut(),
            HostBuild::Shared(cx) => cx.borrow_mut(),
        }
    }

    /// The flow the children were placed in.
    pub(crate) fn into_flow(self) -> Flow {
        self.flow.into_inner().expect("no `Ui` over the run outlives it")
    }

    fn services<R>(&self, f: impl FnOnce(&FrameServices<'_>) -> R) -> R {
        let mut cx = self.cx();
        let fonts = crate::fonts::stack_facts(&mut cx);
        let (text, images) = cx.paint_services();
        f(&FrameServices::new(text, images, self.scale, fonts).with_context(self.ctx.clone()))
    }
}

impl UiHost for &RunHost<'_, '_, '_> {
    fn with_ui(&mut self, f: &mut dyn FnMut(&mut Ui<'_, '_>)) {
        let mut cx = self.cx();
        let flow = self.flow.borrow_mut().take().expect("one `Ui` over a run at a time");
        let mut ui = Ui { cx: &mut **cx, flow, ctx: self.ctx.clone(), env: self.env.clone() };
        f(&mut ui);
        *self.flow.borrow_mut() = Some(ui.flow);
    }
}

impl Services for RunHost<'_, '_, '_> {
    fn scale(&self) -> f32 {
        self.scale
    }

    fn fonts(&self) -> crate::fonts::StackFacts {
        self.services(|s| s.fonts())
    }

    fn layout(&self, text: &craft_ui_rt::RichText) -> craft_ui_rt::TextLayout {
        self.services(|s| s.layout(text))
    }

    fn metrics(&self, layout: &craft_ui_rt::TextLayout) -> Arc<craft_ui_rt::TextMetrics> {
        self.services(|s| s.metrics(layout))
    }

    fn image(&self, key: craft_ui_rt::ImageKey, options: craft_ui_rt::ImageOptions, make: &mut dyn FnMut() -> Arc<craft_ui_rt::RgbaImage>) {
        self.services(|s| s.image(key, options, make));
    }

    fn image_if(
        &self,
        key: craft_ui_rt::ImageKey,
        options: craft_ui_rt::ImageOptions,
        make: &mut dyn FnMut() -> Option<Arc<craft_ui_rt::RgbaImage>>,
    ) -> bool {
        self.services(|s| s.image_if(key, options, make))
    }

    fn face_over_interface(&self, key: &str, load: &mut dyn FnMut() -> Option<crate::fonts::FaceBytes>) -> crate::fonts::FaceState {
        self.services(|s| s.face_over_interface(key, load))
    }

    fn face(&self, key: &str, job: crate::primitives::FaceJob<'_>) -> crate::fonts::FaceState {
        self.services(|s| s.face(key, job))
    }

    fn face_bytes(&self, key: &str) -> Option<crate::fonts::FaceBytes> {
        self.services(|s| s.face_bytes(key))
    }

    fn max_image_side(&self) -> u32 {
        self.services(|s| s.max_image_side())
    }
}

/// Shows a leaf under `place`, the env its parent hands it: keeps it, or runs its hooks. In a
/// measuring run it only reports its size: a kept node's from its size cache, otherwise `measure`'s.
pub(crate) fn show_leaf<C: Component>(slot: &mut Option<C>, ui: &mut Ui<'_, '_>, (at, place): (ShowAt, Env), tip: Option<TipFn<'_>>) -> C::Output {
    let component = slot.take().expect("a component is shown once");
    show_shaped(component, ui, (at, place), tip, &mut NoShape)
}

/// Shows a component with the shape `hooks` add to a leaf's run (a collection, 15.5).
pub(crate) fn show_shaped<C: Component>(
    component: C,
    ui: &mut Ui<'_, '_>,
    (at, place): (ShowAt, Env),
    tip: Option<TipFn<'_>>,
    hooks: &mut dyn ShapeHooks<C>,
) -> C::Output {
    show_node(component, ui, (at, place), tip, hooks, |component, kept, state, cx, show, hooks| {
        node_body(component, kept, state, cx, show, hooks, C::finish)
    })
}

/// What the build of a component's node takes from the show that reaches it, or from the entry a collection on the
/// model restarts from (`contract::run::ModelEntry`).
pub(crate) struct NodeShow<'a, 't> {
    pub(crate) id: Id,
    pub(crate) key: Option<u128>,
    pub(crate) at: ShowAt,
    /// The env the parent places the node in.
    pub(crate) place: Env,
    pub(crate) room: Vec2,
    /// The component's common props, its handlers taken out.
    pub(crate) common: Common,
    /// The show's handlers; `None` for a restart, which keeps the ones the last show gave the node.
    pub(crate) handlers: Option<crate::contract::Handlers>,
    /// The env of the cursor the node is shown from, whose command chain its command resolves in.
    pub(crate) shown_in: &'a Env,
    /// The window's styles generation.
    pub(crate) styles: u64,
    pub(crate) element: (u64, Option<craft_ui_rt::ImePurpose>),
    pub(crate) tip: Option<TipFn<'t>>,
    pub(crate) context: Context,
    /// The flow the node is placed in: its caller's, or a restart's own at the node's laid-out place.
    pub(crate) flow: &'a mut Flow,
    /// A collection on the model: whether its model's inputs and its env key equal its last show's (its owner's show
    /// keeps it when they do, docs/contract-rt.md 2.5). `None` elsewhere: a kept shape's content holds only while its
    /// owner runs to reach a marked node elsewhere (`content_holds`).
    pub(crate) inputs_hold: Option<bool>,
}

/// [`show_shaped`] with the node's build given to `node`, which gets the component, the node, its marks and what the
/// show hands it: a collection on the model keeps its instance and its entry on the node there.
pub(crate) fn show_node<'t, C: Component>(
    mut component: C,
    ui: &mut Ui<'_, '_>,
    (at, place): (ShowAt, Env),
    tip: Option<TipFn<'t>>,
    hooks: &mut dyn ShapeHooks<C>,
    node: impl FnOnce(C, &mut Kept, InlineState, &mut BuildCx<'_>, NodeShow<'_, 't>, &mut dyn ShapeHooks<C>) -> C::Output,
) -> C::Output {
    let mut common = std::mem::take(component.common_mut(Internal::new()));
    // The handlers go to the node this show reaches (a measuring run reaches none).
    let handlers = std::mem::take(&mut common.handlers);
    let (id, child) = ui.flow.child(type_key::<C>(), common.id.clone());
    let key = component_key(&component, &common);
    let room = ui.flow.room();
    let tag = sweep_tag(&component, &ui.flow);
    let shaped = hooks.shaped();
    let styles = ui.ctx.styles().generation();
    if let Some(under) = ui.flow.measuring {
        let peeked = under.and_then(|u| ui.cx.peek::<ComponentNode>(u, child));
        // A kept leaf whose steps read what its last kept visit's read answers from its size cache with that visit's
        // steps (the thin keep).
        let thin = peeked.as_ref().filter(|_| !shaped && !place.least).and_then(|p| {
            let held = thin_steps::<C>(p.local, p.state, key, (&place, &common, ui.env.view().command_chain(), styles))?;
            Some((held, p.local.cached(Proposal::Ideal, room)?, &p.local.column_reports))
        });
        if let Some((held, size, reports)) = thin {
            #[cfg(feature = "testing")]
            steps::counts::count(&steps::counts::THIN_KEEPS);
            crate::layout::replay(&ui.ctx, reports);
            let rect = place_in(&mut ui.flow, None, at, size);
            let style = held.style.downcast_ref::<C::Style>().expect("a node keeps its own type's style");
            let resolved = steps::resolved(id, &held.step1, &common);
            let env = instance_env(&place, &common, id).unwrap_or(place);
            return finish_measured_with(component, (id, rect), (&env, &resolved, &held.step1, style), held_value::<C>(held), ui.ctx.clone());
        }
        let node = peeked.as_ref().map(|p| p.node);
        let mut begun = begin_common(&component, common, ui, place);
        begun.enter_instance(id);
        let command = begun.step1.command.clone();
        // A kept node answers from its size cache and hands the open column groups its captured reports. A shaped
        // node does so only while its content holds (`content_holds`).
        let reaching = ui.cx.reaching();
        let peeked = under.and_then(|u| ui.cx.peek::<ComponentNode>(u, child));
        let cached =
            peeked.filter(|p| !begun.env.least && holds(p.local, key, p.state) && (!shaped || content_holds(p.state, reaching))).and_then(|p| {
                let size = p.local.cached(Proposal::Ideal, room)?;
                crate::layout::replay(&ui.ctx, &p.local.column_reports);
                Some(size)
            });
        let mut stage = MemoryStage::open_peek(&ui.ctx, id);
        let value = steps::value(&mut component, &mut stage, id, command.as_deref());
        hooks.begin(&mut component, crate::contract::run::RunAt::Measuring(&mut *ui.cx, node));
        hooks.read(&mut component, &mut stage, id, &begun.env);
        let ctx = ui.ctx.clone();
        let size = cached.unwrap_or_else(|| measure(&mut component, &begun, id, room, &value, ui.cx, node, &ctx, (&stage, hooks)));
        let rect = place_in(&mut ui.flow, None, at, size);
        return finish_measured(component, id, rect, &begun, value, ctx);
    }
    let element = (tag, component.text_input());
    if !shaped {
        let proposal = shown_proposal(&place);
        let parent = ui.cx.node();
        let thin = ui.cx.peek::<ComponentNode>(parent, child).and_then(|p| {
            let held = thin_steps::<C>(p.local, p.state, key, (&place, &common, ui.env.view().command_chain(), styles))?;
            let size = p.local.cached(proposal, room).filter(|size| *size == p.local.size && held.element == element)?;
            Some((p.node, size))
        });
        if let Some((node, size)) = thin {
            return keep_thin(component, (&common, handlers), ui, (id, child, node), (at, place), size);
        }
    }
    let context = ui.ctx.clone();
    let Ui { cx, flow, env: shown_in, .. } = ui;
    let element_node = ComponentNode { key: key.map_or(0, fold), tag, text: element.1 };
    cx.keyed(child, |cx| {
        cx.inline(element_node, |kept, state, cx| {
            let show = NodeShow {
                id,
                key,
                at,
                place,
                room,
                common,
                handlers: Some(handlers),
                shown_in,
                styles,
                element,
                tip,
                context,
                flow,
                inputs_hold: None,
            };
            node(component, kept, state, cx, show, hooks)
        })
    })
}

/// The build of a component's node (steps 1 to 17 or a keep): `finish` makes the show's output from the component and
/// its settled or run `Cx`; a collection on the model's exit gives the instance back with its response.
pub(crate) fn node_body<C: Component, R>(
    mut component: C,
    kept: &mut Kept,
    state: InlineState,
    cx: &mut BuildCx<'_>,
    show: NodeShow<'_, '_>,
    hooks: &mut dyn ShapeHooks<C>,
    finish: impl FnOnce(C, Cx<'_, C>) -> R,
) -> R {
    let NodeShow { id, key, at, place, room, common, handlers, shown_in, styles, element, tip, context, flow, inputs_hold } = show;
    let shaped = hooks.shaped();
    if let Some(handlers) = handlers {
        handlers.check(cx.runtime());
        kept.handlers = handlers;
    }
    let inputs = (!shaped).then(|| steps::StepInputs::of::<C>(&place, &common, shown_in.view().command_chain(), styles));
    let mut begun = begin_node(&component, common, cx, &context, (place, shown_in.view().command_chain()));
    begun.enter_instance(id);
    let command = begun.step1.command.clone();
    // A band row's facts from its collection, read in its node so that a change runs the row (15.5). Its hooks
    // and its measure see them through `EnvView::facts_of`, as a measuring run's rows do.
    let row = super::items::row_facts(cx, id);
    // Facts a band row view gave in this build run the row when they moved: no cell write marks it.
    let given = row.as_ref().filter(|(_, given)| *given).map(|(facts, _)| Arc::clone(facts));
    let given_moved = given.is_some() && kept.given_facts != given;
    if given.is_some() && kept.band_of.is_none() {
        kept.band_of = cx.provided::<super::items::RowFacts>();
    }
    kept.given_facts = given;
    let row = row.map(|(facts, _)| facts);
    let banded = row.is_some();
    kept.press_to = row.as_ref().and_then(|_| super::node::DescendantWatch::press_owner(cx));
    kept.on_lead = row.as_ref().is_some_and(|row| row.flags.contains(crate::style::Flags::LEAD));
    if let Some(row) = row {
        begun.env = begun.env.derive_local(|scoped| scoped.item_facts = Some(row));
    }
    // A shape records a look by running: its paint draws from what its run's steps 4 to 11 set up (a
    // collection's rows and marquee), which a look recorded alone on the kept node would not have.
    let kept_outputs = holds(kept, key, state) && !given_moved && !(shaped && state.look);
    if kept_outputs {
        cx.count_kept();
    }
    // The kept stage runs in this window for this node, and answers `appeared` for the run that created the
    // node; its session and saved slots go back to the runtime's store when the run ends.
    kept.memory = std::mem::take(&mut kept.memory).within(&context, id).appearing(state.new);
    // What a kept visit of a leaf outside a collection's band showed, for the thin keep of its next visits.
    let mut settled_leaf = None;
    let out = (|| {
        let value = steps::value(&mut component, &mut kept.memory, id, command.as_deref());
        // A kept shape whose content holds keeps its children and reports what its last pass reported: no
        // step 4, no step 5, no content (15.5).
        if shaped
            && kept_outputs
            && content_holds(state, inputs_hold.unwrap_or(cx.reaching()))
            && let Some(size) = kept.cached(shown_proposal(&begun.env), room).filter(|size| *size == kept.size)
        {
            let rect = place_in(flow, Some(cx.node()), at, size);
            crate::layout::replay(&context, &kept.column_reports);
            cx.keep_children();
            return keep_shaped(component, kept, cx, rect, &begun, value, context, hooks, finish);
        }
        hooks.begin(&mut component, crate::contract::run::RunAt::Node(&mut *cx, &kept.handlers));
        hooks.read(&mut component, &mut kept.memory, id, &begun.env);
        // A shape's step 5 runs whenever the build reaches it and its content does not hold: its content (a
        // collection's rows) lays out from what step 5 found (15.4).
        let cached = kept.cached(shown_proposal(&begun.env), room).filter(|_| kept_outputs && !shaped);
        // A band row that is not a shape takes the rect its collection gives as its size: the collection's
        // measure sized it and made its column reports, so it runs no step 5 of its own (15.5).
        let given = match at {
            ShowAt::Rect(rect) if banded && !shaped => Some(rect.size()),
            _ => None,
        };
        let size = match given.or(cached) {
            Some(size) => size,
            None => {
                let node = Some(cx.node());
                measure(&mut component, &begun, id, room, &value, cx, node, &context, (&kept.memory, hooks))
            }
        };
        let rect = place_in(flow, Some(cx.node()), at, size);
        if kept_outputs && size == kept.size {
            kept.cache(shown_proposal(&begun.env), room, size);
            // Kept, it reports nothing: the column reports its last run captured join the open groups.
            crate::layout::replay(&context, &kept.column_reports);
            if state.look {
                let shown = (value.value.clone(), value.mixed);
                record_look(&mut component, kept, cx, rect, &begun, &flow.tokens, context.clone(), shown);
            }
            if shaped {
                // The shape's content reconciles its children itself; its kept hooks stay.
                let tokens = flow.tokens.clone();
                return settle_shaped(component, kept, cx, rect, &begun, value, context, &tokens, hooks, finish);
            }
            if state.path {
                // A node in one of its children is marked: reach the ones its paint showed (the look just
                // recorded reached them), then its layer children.
                if !state.look {
                    let shown = (value.value.clone(), value.mixed);
                    reach_painted(&mut component, kept, cx, rect, &begun, &flow.tokens, context.clone(), shown);
                }
                reach_layers(&mut component, kept, cx, rect, &begun, &flow.tokens, context.clone());
            } else if state.look {
                // The look's paint reconciled the children it shows; the layer children stay.
                cx.keep_unreached();
            } else {
                cx.keep_children();
            }
            if !banded {
                settled_leaf = Some((value.value.clone(), value.mixed));
            }
            return settle(component, kept, cx, rect, &begun, value, context, finish);
        }
        let tokens = super::env::tokens(cx);
        let capture = context.clone();
        crate::layout::begin_capture(&capture);
        let out = run_shaped(
            component,
            kept,
            cx,
            Ran {
                id,
                key,
                place: Place { room },
                size,
                rect,
                tokens: &tokens,
                sweep: flow.sweep,
                begun: &begun,
                value,
                tip,
                context,
                flow_reveal: &mut flow.reveal,
            },
            hooks,
            finish,
        );
        kept.column_reports = crate::layout::end_capture(&capture);
        out
    })();
    kept.memory.flush();
    kept.steps = settled_leaf.zip(inputs).map(|((shown, mixed), inputs)| KeptSteps {
        inputs,
        step1: begun.step1,
        style: begun.style,
        shown: (shown.map(|shown| -> Arc<dyn std::any::Any + Send + Sync> { shown }), mixed),
        element,
    });
    out
}

/// The steps a kept leaf's last kept visit recorded, when this show may take them instead of running steps 1, 2 and 4
/// (the thin keep): the node holds its key, carries no mark or delivery and owns no marked node, nothing under it
/// queued a request, and its steps under `env` (`common` taken out of the component, its command resolving in `chain`,
/// the window's styles at generation `styles`) read what they read then.
fn thin_steps<'k, C: Component>(
    kept: &'k Kept,
    state: InlineState,
    key: Option<u128>,
    (env, common, chain, styles): (&Env, &Common, &CommandChain, u64),
) -> Option<&'k KeptSteps> {
    let held = kept.steps.as_ref()?;
    (holds(kept, key, state)
        && !state.path
        && !state.deliver
        && !state.look
        && !super::node::DescendantWatch::queued(kept)
        && held.inputs.hold::<C>(env, common, chain, styles))
    .then_some(held)
}

/// The value step 4 showed at the visit that recorded `held`: under the held key the binding gives it still.
fn held_value<C: Component>(held: &KeptSteps) -> ValueStep<ValueOf<C>> {
    let value = held.shown.0.clone().map(|shown| shown.downcast::<ValueOf<C>>().unwrap_or_else(|_| unreachable!("a node keeps its own value type")));
    ValueStep { value, mixed: held.shown.1, cancelled: None }
}

/// The thin keep (contract-rt 3.3): a kept leaf whose steps read what its last kept visit's read (`thin_steps`) stays
/// as it is without its inline reconcile: kept at its place in its parent's children, placed at `size` from its size
/// cache, its column reports handed to the open groups, and `finish` run on its settled `Cx` with the steps that visit
/// recorded. No env step, style lookup, memory move or value step runs.
fn keep_thin<C: Component>(
    component: C,
    (common, handlers): (&Common, crate::contract::Handlers),
    ui: &mut Ui<'_, '_>,
    (id, child, node): (Id, u64, NodeId),
    (at, place): (ShowAt, Env),
    size: Vec2,
) -> C::Output {
    #[cfg(feature = "testing")]
    steps::counts::count(&steps::counts::THIN_KEEPS);
    let rect = place_in(&mut ui.flow, Some(node), at, size);
    let context = ui.ctx.clone();
    let env = instance_env(&place, common, id).unwrap_or(place);
    let interaction = ui.cx.interaction(node);
    let parent = ui.cx.node();
    let kept = ui.cx.peek_mut::<ComponentNode>(parent, child).expect("a thin keep peeked the node");
    kept.handlers = handlers;
    crate::layout::replay(&context, &kept.column_reports);
    let response = Response::new(kept.id, rect, Some(node), interaction, kept.dragging, InputFacts::default());
    let Kept { steps: Some(held), memory, popups, parts, .. } = kept else { unreachable!("a thin keep found the node's steps") };
    let style = held.style.downcast_ref::<C::Style>().expect("a node keeps its own type's style");
    let value = held_value::<C>(held);
    let resolved = steps::resolved(id, &held.step1, common);
    let out = {
        let mut core = settled_core(&env, &resolved, memory, (&*popups, &parts[..]), response, &held.step1, RunIo::settled(context));
        place_core(&mut core, &component, style, rect, &resolved, env.direction.is_rtl());
        finish_with(component, &mut core, style, value)
    };
    memory.flush();
    ui.cx.keep_keyed(child);
    out
}

/// Whether a kept shaped node's content holds: the build reaches it only for marked nodes elsewhere (`reaching`: the
/// scopes above it read nothing that changed, so its source and item fn build what they built), no node under it is
/// marked (`state.path`) and its instance delivered nothing (`state.deliver`). Its rows view and rows then stay as
/// they are (15.5).
fn content_holds(state: InlineState, reaching: bool) -> bool {
    reaching && !state.path && !state.deliver
}

/// The output of a kept shaped node whose content holds (`content_holds`): `finish` on the settled `Cx` with what its
/// last pass reported (`ShapeHooks::report_kept`). Its children are kept by the caller; nothing below it is reached.
#[allow(clippy::too_many_arguments)]
fn keep_shaped<C: Component, R>(
    component: C,
    kept: &mut Kept,
    cx: &mut BuildCx<'_>,
    rect: Rect,
    begun: &Begun<C>,
    value: ValueStep<ValueOf<C>>,
    context: Context,
    hooks: &mut dyn ShapeHooks<C>,
    finish: impl FnOnce(C, Cx<'_, C>) -> R,
) -> R {
    hooks.keep(&component, cx, &kept.handlers);
    let node = cx.node();
    let response = Response::new(kept.id, rect, Some(node), cx.interaction(node), kept.dragging, InputFacts::default());
    let resolved = begun.resolved(kept.id);
    let mut core =
        settled_core(&begun.env, &resolved, &mut kept.memory, (&kept.popups, &kept.parts), response, &begun.step1, RunIo::settled(context));
    place_core(&mut core, &component, &begun.style, rect, &resolved, begun.env.direction.is_rtl());
    let mut cxx =
        Cx { core: &mut core, style: &*begun.style, shown: value.value, mixed: value.mixed, events: Vec::new(), applied: 0, validity: Validity::Ok };
    if let Some(held) = kept.value.as_deref() {
        hooks.report_kept(&component, &mut cxx, held);
    }
    finish(component, cxx)
}

/// Step 6: the rect the node takes: the next place in the flow, or the rect it is shown at.
fn place_in(flow: &mut Flow, node: Option<NodeId>, at: ShowAt, size: Vec2) -> Rect {
    match at {
        ShowAt::Flow => flow.allocate(node, size, false),
        ShowAt::Rect(rect) => flow.place_at(node, rect),
    }
}

/// The flow a run measures and paints its children in: the node's room from `origin`, so a child
/// shown from `paint` has the room it was measured in and answers from its size cache (owner rules:
/// a body reuses its last measurement while its inputs are unchanged). `under` is the node whose
/// kept children answer `MeasureCx::child`.
fn run_flow(id: Id, origin: Pos2, room: Vec2, tokens: Arc<Tokens>, under: Option<Option<NodeId>>) -> Flow {
    let flow = Flow::new(id, origin, Rect::from_min_size(origin, room), 0.0, tokens);
    match under {
        Some(node) => flow.measuring(node),
        None => flow,
    }
}

/// Step 5: `measure` over the room's content width, plus padding, the shape's extent and the style's
/// floors. `node` is the node whose kept children answer `MeasureCx::child` (none when nothing is
/// kept).
#[allow(clippy::too_many_arguments)]
fn measure<C: Component>(
    component: &mut C,
    begun: &Begun<C>,
    id: Id,
    room: Vec2,
    value: &ValueStep<ValueOf<C>>,
    cx: &mut BuildCx<'_>,
    node: Option<NodeId>,
    ctx: &Context,
    (memory, hooks): (&MemoryStage, &mut dyn ShapeHooks<C>),
) -> Vec2 {
    // What `measure` reads (env cells through `EnvView`) is read by `cx`'s node, so a write reruns the node and its
    // kept size is not reused across it.
    let reads = response::begin_reads(cx, false);
    let size = measure_reading(component, begun, id, room, value, cx, node, ctx, (memory, hooks));
    response::end_reads(reads, cx);
    size
}

#[allow(clippy::too_many_arguments)]
fn measure_reading<C: Component>(
    component: &mut C,
    begun: &Begun<C>,
    id: Id,
    room: Vec2,
    value: &ValueStep<ValueOf<C>>,
    cx: &mut BuildCx<'_>,
    node: Option<NodeId>,
    ctx: &Context,
    (memory, hooks): (&MemoryStage, &mut dyn ShapeHooks<C>),
) -> Vec2 {
    cx.count_measure();
    let resolved = begun.resolved(id);
    let tokens = super::env::tokens(cx);
    let host = RunHost::new(cx, run_flow(id, Pos2::ZERO, room, tokens, Some(node)), ctx.clone(), begun.env.clone());
    let mut lent: &RunHost<'_, '_, '_> = &host;
    let cell: RefCell<&mut dyn UiHost> = RefCell::new(&mut lent);
    let proposal = shown_proposal(&begun.env);
    let room_x = (!begun.env.least && !begun.env.content_column).then_some(room.x);
    let input = MeasureIn { env: &begun.env, proposal, room: room_x, host: &cell };
    let content = component.measure(&steps::measure_cx::<C>(&input, &begun.style, &resolved, value.value.as_deref()));
    let extent = match hooks.shaped() {
        true => {
            let scx = steps::style_cx(&begun.env, &begun.step1);
            let at = Measuring { ui: &cell, at: ShowAt::Flow, room, place: &begun.env, env: &begun.env, scx: &scx, resolved: &resolved, memory };
            hooks.pass_extent(component, &at, &begun.style, value.value.clone())
        }
        false => Vec2::ZERO,
    };
    let size = hooks.sized(component, steps::measure(&*begun.style, &input, content, extent, &resolved));
    crate::layout::shrink_cap(&begun.env, room, size)
}

/// The facts of a run decided before its hooks.
pub(crate) struct Ran<'a, C: Component> {
    pub(crate) id: Id,
    pub(crate) key: Option<u128>,
    pub(crate) place: Place,
    pub(crate) size: Vec2,
    pub(crate) rect: Rect,
    pub(crate) tokens: &'a Arc<Tokens>,
    pub(crate) sweep: Option<craft_ui_rt::State<sweep::Sweep>>,
    pub(crate) begun: &'a Begun<C>,
    pub(crate) value: ValueStep<ValueOf<C>>,
    pub(crate) tip: Option<TipFn<'a>>,
    pub(crate) context: Context,
    /// The reveal the enclosing flow hands its scroll body (`Ui::scroll_to_rect`).
    pub(crate) flow_reveal: &'a mut Option<Pos2>,
}

/// A band row's facts from its collection, which `show_shaped` puts in the node's env: the node's run and every
/// settled `Cx` of it carry them, so a look recorded on either follows the row's flag facts (contract-rt 8).
fn row_facts_of(env: &Env, id: Id) -> Option<Arc<crate::runtime::env::ItemFacts>> {
    env.item_facts.clone().filter(|facts| facts.item == id)
}

/// The `Cx` a kept node's `finish` gets: no input, the kept facts, `is_settled` true. The parts the last run
/// declared (`parts`, in the coordinates of the response's rect) answer their rects as in that run, idle: a kept
/// node's `finish` reads back the rects its `parts` declared (a row's label) as its real runs do. A band row's
/// settled `Cx` carries its row facts as its run's does.
fn settled_core<'a>(
    begun_env: &'a Env,
    resolved: &'a Resolved<'a>,
    memory: &'a mut MemoryStage,
    (popups, parts): (&'a PopupStates, &[KeptPart]),
    response: Response,
    begun: &steps::EnvStep,
    run: RunIo<'a>,
) -> CxCore<'a> {
    let (rect, row) = (response.rect, row_facts_of(begun_env, response.id));
    let mut core = core_for(begun_env, resolved, memory, popups, response, begun.command.clone(), run);
    core.results = part_results(parts, Sense::empty(), &[], (rect.min, rect), false, (None, None)).1;
    core.row = row;
    core
}

/// The output of a kept node: `finish` on a settled `Cx` with the kept facts and no input.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settle<C: Component, R>(
    component: C,
    kept: &mut Kept,
    cx: &mut BuildCx<'_>,
    rect: Rect,
    begun: &Begun<C>,
    value: ValueStep<ValueOf<C>>,
    context: Context,
    finish: impl FnOnce(C, Cx<'_, C>) -> R,
) -> R {
    let node = cx.node();
    let interact = cx.interaction(node);
    let delivery = std::mem::take(&mut kept.delivery);
    let delivering = !delivery.is_empty();
    let in_facts = delivered_facts(&delivery.inputs, rect.min, kept.dragging);
    let response = Response::new(kept.id, rect, Some(node), interact, kept.dragging, in_facts);
    let resolved = begun.resolved(kept.id);
    let calls = RefCell::new(Vec::new());
    let io = RunIo { settled: true, calls: Some(&calls), ..RunIo::new(&delivery.inputs, context) };
    let mut core = settled_core(&begun.env, &resolved, &mut kept.memory, (&kept.popups, &kept.parts), response, &begun.step1, io);
    place_core(&mut core, &component, &begun.style, rect, &resolved, begun.env.direction.is_rtl());
    take_delivery(
        &mut core,
        (&kept.parts, kept.sense, interact.hovered, (cx.hovered_part(node), cx.pressed_part(node))),
        (delivery.outs, delivery.activation),
        kept.instance.clone(),
    );
    core.press_on_lead = kept.press_on_lead;
    let mut component = component;
    let mut cxx =
        Cx { core: &mut core, style: &*begun.style, shown: value.value, mixed: value.mixed, events: Vec::new(), applied: 0, validity: Validity::Ok };
    if delivering {
        if deliver_steps(&mut component, &mut cxx, &mut NoShape) {
            kept.key = component_key(&component, &begun.common);
        }
        fire_delivery(&component, &mut cxx, cx, (resolved.enabled, &mut kept.focus));
    }
    let out = finish(component, cxx);
    crate::contract::instance::queue_calls(calls.take(), &kept.handlers, cx);
    // A request the body made while the node was kept: the node runs in this frame to take it.
    super::node::DescendantWatch::after_build(kept, cx);
    out
}

/// A delivery visit's input facts: the delivered inputs sensed as a run's step 8 senses its queue.
fn delivered_facts(inputs: &[NodeInput], origin: Pos2, dragging: bool) -> InputFacts {
    if inputs.is_empty() { InputFacts::default() } else { input_facts(inputs, origin, dragging).0 }
}

/// Hands a delivery to a settled core: the press phase and part results of the delivered inputs (the core's input),
/// the delivered outputs and activation, and the node's instance.
fn take_delivery(
    core: &mut CxCore<'_>,
    (parts, sense, hovered, parts_now): (&[KeptPart], Sense, bool, (Option<u64>, Option<u64>)),
    (outs, activation): (Vec<crate::contract::instance::Delivered>, Option<Activation>),
    instance: Option<crate::contract::instance::InstanceRef>,
) {
    if !core.run.input.is_empty() {
        let rect = core.rect;
        let (own, results) = part_results(parts, sense, core.run.input, (rect.min, rect), hovered, parts_now);
        core.results = results;
        core.press = own.press;
    }
    core.delivered = outs;
    core.activation = activation;
    core.instance = instance;
}

/// A delivery visit's steps between sensing and finish: the component's and the shape's `delivered`, then the apply
/// step. True when it wrote through the component's binding.
fn deliver_steps<C: Component>(component: &mut C, cxx: &mut Cx<'_, C>, hooks: &mut dyn ShapeHooks<C>) -> bool {
    component.delivered(cxx);
    hooks.delivered(component, cxx);
    let wrote = steps::apply_values(component, cxx).wrote();
    hooks.apply(component, cxx) || wrote
}

/// Step 17 for a delivery: its activation fires the bound command and closes the layers it happened in, as a run's
/// activation does; then the focus moves it asked for, which the node's kept focus part follows as after a run.
fn fire_delivery<C: Component>(component: &C, cxx: &mut Cx<'_, C>, cx: &mut BuildCx<'_>, (enabled, focus): (bool, &mut super::focus::FocusKept)) {
    let board = cx.provided::<CommandBoard>();
    let activated = component.activated(cxx) && enabled;
    let injected = cxx.core.injected.take().filter(|_| enabled);
    let fired = activated || injected.is_some();
    // The delivered activation is the click its instance resolved from an input the delivery does not carry, so the
    // response reports it as the click a run's queue would have shown.
    cxx.core.response.note_activation(activated && cxx.core.activation.is_some());
    steps::before_finish(cxx.core, fired, injected, board.as_ref(), cx);
    if fired {
        note_activation(cx, cxx.core.keep_open);
    }
    // The focus moves the delivery asked for (a secondary press on a row takes focus), as a run applies its own.
    let moves = std::mem::take(&mut *cxx.core.run.focus_requests.borrow_mut());
    follow_focus_moves(focus, cxx.core.id, &moves);
    if !moves.is_empty() {
        let ring = (focus.ring, focus.ring_shape.clone());
        place_ring(focus, &cxx.core.results, cxx.core.rect.min);
        if (focus.ring, &focus.ring_shape) != (ring.0, &ring.1) {
            cx.request_paint();
        }
    }
    for target in moves {
        super::ids::request_focus(cx, target);
    }
}

/// The part the node keeps as focused follows the focus moves its own run or delivery asked for: a move to one of its
/// parts, or to the node itself.
fn follow_focus_moves(focus: &mut super::focus::FocusKept, id: Id, moves: &[crate::runtime::focus::FocusTarget]) {
    for target in moves {
        if let crate::runtime::focus::FocusTarget::Part(target, part) = target
            && *target == id
        {
            focus.part = Some(*part);
        } else if matches!(target, crate::runtime::focus::FocusTarget::Id(target) if *target == id) {
            focus.part = None;
        }
    }
}

/// Keeps the child node that shows the instance's own content (`Instance::paints`) where it covers the node, after
/// the build reconciled the node's other children. A run creates it the first time; a keep or a delivery keeps it.
fn instance_child(kept: &mut Kept, cx: &mut BuildCx<'_>, size: Vec2, run: bool) {
    use crate::contract::instance::{INSTANCE_CHILD, InstanceNode};
    let Some(instance) = kept.instance.clone().filter(|instance| instance.borrow().paints_any()) else {
        kept.instance_node = None;
        return;
    };
    let node = match (run, kept.instance_node) {
        (false, Some(node)) if cx.keep_keyed(INSTANCE_CHILD) => node,
        // A run refreshed what the instance shows (an editor's text and caret, placed by the run): the child's element
        // is the same, so it is told to paint again.
        _ => cx.keyed(INSTANCE_CHILD, |cx| {
            cx.inline(InstanceNode { instance }, |_, _, cx| {
                cx.request_paint();
                cx.node()
            })
        }),
    };
    kept.instance_node = Some(node);
    kept.placed.push(super::node::Placed { node, offset: Vec2::ZERO, size });
}

/// The output of a component a measuring run reached: `finish` on a settled `Cx` with no node
/// behind it, so its response has no interaction state and logs no reads.
pub(crate) fn finish_measured<C: Component>(
    component: C,
    id: Id,
    rect: Rect,
    begun: &Begun<C>,
    value: ValueStep<ValueOf<C>>,
    context: Context,
) -> C::Output {
    let resolved = begun.resolved(id);
    finish_measured_with(component, (id, rect), (&begun.env, &resolved, &begun.step1, &begun.style), value, context)
}

/// [`finish_measured`] with the env the node shows in and its steps 1 and 2.
fn finish_measured_with<C: Component>(
    component: C,
    (id, rect): (Id, Rect),
    (env, resolved, step1, style): (&Env, &Resolved<'_>, &steps::EnvStep, &C::Style),
    value: ValueStep<ValueOf<C>>,
    context: Context,
) -> C::Output {
    let response = Response::new(id, rect, None, Default::default(), false, InputFacts::default());
    let mut stage = MemoryStage::open_peek(&context, id);
    let popups = PopupStates::default();
    let mut core = settled_core(env, resolved, &mut stage, (&popups, &[]), response, step1, RunIo::measuring(context));
    core.rect = rect;
    core.content_rect = rect;
    core.visible = rect;
    finish_with(component, &mut core, style, value)
}

fn finish_with<'a, C: Component>(component: C, core: &'a mut CxCore<'a>, style: &'a C::Style, value: ValueStep<ValueOf<C>>) -> C::Output {
    component.finish(Cx { core, style, shown: value.value, mixed: value.mixed, events: Vec::new(), applied: 0, validity: Validity::Ok })
}

/// The geometry fields of a core: the rect, the content rect inside the padding (mirrored for right
/// to left) and the visible rect.
fn place_core<C: Component>(core: &mut CxCore<'_>, component: &C, style: &C::Style, rect: Rect, resolved: &Resolved<'_>, rtl: bool) {
    let flow = Geometry::new(rect, rtl && !resolved.ltr_axis);
    core.rect = rect;
    core.content_rect = flow.inset(steps::padding(component.padding(rect, style), resolved.pad));
    core.flow = flow;
    core.visible = rect;
}

/// Steps 7 to 17 of a leaf (no shape hooks).
pub(crate) fn run<C: Component>(component: C, kept: &mut Kept, cx: &mut BuildCx<'_>, ran: Ran<'_, C>) -> C::Output {
    run_shaped(component, kept, cx, ran, &mut NoShape, C::finish)
}

/// Steps 7 to 17 after `measure` and the place, with the shape's hooks at steps 7, 8, 9, 11, 13 and
/// 15. The node's layout, paint and access run in this frame.
pub(crate) fn run_shaped<C: Component, R>(
    mut component: C,
    kept: &mut Kept,
    cx: &mut BuildCx<'_>,
    ran: Ran<'_, C>,
    hooks: &mut dyn ShapeHooks<C>,
    finish: impl FnOnce(C, Cx<'_, C>) -> R,
) -> R {
    cx.count_run();
    cx.runs();
    cx.mark_changed();
    let node = cx.node();
    let Ran { id, key, place, size, rect, tokens, sweep, begun, value, tip, context, flow_reveal } = ran;
    // Before the core borrows the node's memory and popups for the run.
    kept.note_id(cx, id);
    let resolved = begun.resolved(id);
    let facts = begun.facts;
    let style = &*begun.style;
    let rtl = begun.env.direction.is_rtl() && !resolved.ltr_axis;
    let board = cx.provided::<CommandBoard>();
    // Interaction reads of the hooks below (a `Response` read in `update`, `parts` or `access`) are
    // build reads of this node (contract-rt 15.6 rule 2). `finish`'s reads belong to the scope that
    // shows the node, which reads its output.
    let reads = response::begin_reads(cx, false);

    // 8 sense, from the queue the node's retained half filled since its last run, and what its watch took from the
    // nodes under it (a collection's presses, the context requests a reader of `Cx::context_requests` gets).
    // What the node's instance delivered and the pass did not deliver in a visit goes first: it came first.
    let delivery = std::mem::take(&mut kept.delivery);
    let mut input = delivery.inputs;
    input.append(&mut kept.queue);
    input.extend(super::node::MenuBar::take(cx));
    input.extend(super::node::LoneAltClaims::take(cx));
    input.extend(super::node::DescendantWatch::take(kept));
    super::node::DescendantWatch::provide(kept, cx, hooks.watches_presses(&component));
    let (mut in_facts, dragging) = input_facts(&input, rect.min, kept.dragging);
    in_facts.disabled = !resolved.enabled;
    kept.dragging = dragging;
    let interact = cx.interaction(node);
    let response = Response::new(id, rect, Some(node), interact, dragging, in_facts);
    let cells = kept.memory.recall::<InboxCells>(sub(id, "inbox"));
    let inbox = InboxIn::read(&cells, cx);
    let row = row_facts_of(&begun.env, id);
    let stop = own_stop(&component, &resolved);
    // Only a stop can hold focus: the node's own, or a press-only one its last run kept for its selection parts. The
    // fact is taken without a read: what in the run uses it logs the read (`CxCore::read_focused`), so a focus move
    // reruns only the stops whose run used it.
    let focused = kept.focus.stop.is_some() && interact.focused;
    let swept = match (component.sweep_value(), sweep) {
        (Some(_), Some(cell)) => sweep::take(cx, cell, node),
        _ => None,
    };
    // The text engine `update` borrows for `Cx::layout_doc`, lent from the build for that call alone.
    let update_text = crate::contract::cx::UpdateText::new();
    let context_watch = Cell::new(false);
    let hover_point = cx.hover_point(node);
    // The run's build from here on: its hosts and the core's window reads (`RunIo::build`) borrow it per call.
    let calls = RefCell::new(Vec::new());
    let build = RefCell::new(cx);
    let mut core = core_for(
        &begun.env,
        &resolved,
        &mut kept.memory,
        &kept.popups,
        response,
        begun.step1.command.clone(),
        RunIo {
            text: Some(&update_text),
            ime_history: kept.ime.history(),
            ime_body: kept.ime.body.clone().into(),
            hover_point,
            drag_over: kept.drag_over.clone(),
            context_watch: Some(&context_watch),
            calls: Some(&calls),
            build: Some(&build),
            ..RunIo::new(&input, context.clone())
        },
    );
    place_core(&mut core, &component, style, rect, &resolved, begun.env.direction.is_rtl());
    // The popups live on the node; `PopupHandle` reads and changes them through the run's core.
    core.popups.begin_run(&build.borrow());
    core.run.inbox = inbox;
    core.run.swept = swept;
    core.row = row.clone();
    core.instance = kept.instance.clone();
    core.delivered = delivery.outs;
    core.press_on_lead = kept.press_on_lead;
    core.parted = true;
    core.node = true;
    core.faded = facts.faded && !resolved.enabled;
    core.focus = super::focus::facts(&kept.focus, focused, interact.focus_visible);
    let (parts, subs, claimed) = (&kept.parts, &kept.access_subs, &kept.access_claimed);
    core.intents = super::intents::of_queue(core.run.input, |sub| super::node::request_part(parts, subs, claimed, sub), || rtl);
    crate::runtime::access::scope::push_label_reset(&mut core);
    let mut cxx = Cx {
        core: &mut core,
        style,
        shown: value.value,
        mixed: value.mixed,
        events: value.cancelled.into_iter().collect(),
        applied: 0,
        validity: Validity::Ok,
    };

    // 7 parts: declared in node coordinates and kept as hit shapes until the next run.
    let own = hooks.sense(&component, own_sense(&component, &resolved));
    // A band row's own shape holds its presses, which it hands on to its collection (`Kept::press_to`): its press
    // look is its own interaction.
    let sense = match row {
        Some(_) if kept.press_to.is_some() => Sense::HOVER | Sense::CLICK | Sense::DRAG,
        Some(_) if own.intersects(Sense::HOVER | Sense::CLICK | Sense::DRAG) => Sense::HOVER,
        Some(_) => Sense::empty(),
        None => own,
    };
    let mut parts = steps::PartsStep::default();
    let shaped = hooks.shaped();
    if facts.parts || shaped {
        let host =
            RunHost::shared(&build, run_flow(id, Pos2::ZERO, place.room, tokens.clone(), Some(Some(node))), context.clone(), begun.env.clone());
        let mut lent: &RunHost<'_, '_, '_> = &host;
        let cell: RefCell<&mut dyn UiHost> = RefCell::new(&mut lent);
        let input = MeasureIn { env: &begun.env, proposal: Proposal::Ideal, room: Some(place.room.x), host: &cell };
        let items =
            hooks.geometry(&component, &steps::measure_cx::<C>(&input, style, &resolved, cxx.shown.as_deref()), (rect, cxx.core.content_rect), rtl);
        let mut extra = |c: &mut C, r: Rect, pcx: &mut crate::contract::PartsCx<'_, C>| hooks.parts(c, r, pcx);
        steps::declare_parts(&mut component, &cxx, rect, &mut parts, &input, Some((node, interact)), items, &mut extra);
    }
    kept.parts = steps::kept_parts(&parts, rect.min);
    let part_tips: Vec<tip::PartTip> = parts
        .decls
        .iter()
        .zip(&kept.parts)
        .filter_map(|((_, extras), kept)| {
            let text = crate::contract::tooltip::resolve_spec(&cxx.core.env, extras.tooltip.as_ref()?.spec(), resolved.enabled);
            Some(tip::PartTip { id: kept.id, text, rect: bounds(kept.shape) })
        })
        .collect();
    kept.sense = sense;
    kept.claim = cxx.core.env.field_label().and_then(|label| label.claim).map(|claim| claim.translate(Pos2::ZERO - rect.min));
    kept.sweep = sweep;
    kept.toggle = component.sweep_value();
    kept.cursor = component.cursor();
    let parts_now = (build.borrow().hovered_part(node), build.borrow().pressed_part(node));
    let results = part_results(&kept.parts, own, cxx.core.run.input, (rect.min, rect), interact.hovered, parts_now);
    cxx.core.results = results.1;
    cxx.core.press = results.0.press;
    cxx.core.toggles = steps::toggles(&parts);
    cxx.core.value_parts = steps::declared_with(&parts, |extras| extras.value);
    cxx.core.state_layer_parts = steps::declared_with(&parts, |extras| extras.state_layer);
    cxx.core.own_reset_parts = steps::declared_with(&parts, |extras| extras.own_reset);
    cxx.core.focus_shapes = steps::focus_shapes(&parts);
    // The active part follows focus, so a component with parts that sense reads `Focused`.
    if kept.parts.iter().any(|p| !p.sense.is_empty()) {
        cxx.core.read_focused();
    }
    cxx.core.active = cxx.core.focus.part.filter(|part| cxx.core.results.contains_key(&(part.key, part.index)));
    cxx.core.activation_rule = ActivationRule::new(steps::takes_activation(&resolved), own.takes_press());
    cxx.core.activation = delivery.activation.or_else(|| activation_of(cxx.core.activation_rule, cxx.core.run.input));
    hooks.sensed(&mut component, &mut cxx);
    // 8b the editor part takes the run's input in queue order.
    crate::contract::editor::run(&mut cxx, &mut parts.text, component.keys());
    // 8b the text part runs the editing engine over the same queue; selection parts take their edit commands.
    let scope = build.borrow().provided::<crate::primitives::text_adapter::ScopeEscape>().unwrap_or_default();
    let access = build.borrow().access_enabled();
    let bar_returns_here = bar_returns_here(&build.borrow());
    let text_keys = {
        let host =
            RunHost::shared(&build, run_flow(id, Pos2::ZERO, place.room, tokens.clone(), Some(Some(node))), context.clone(), begun.env.clone());
        let text_in = crate::contract::text::TextIn {
            services: &host,
            keys: component.keys(),
            rtl,
            scrubs: own.contains(Sense::DRAG),
            scope,
            access,
            bar_returns_here,
        };
        crate::contract::text::run(&mut cxx, &mut parts.text, text_in)
    };
    crate::contract::text::yield_pointer(cxx.core, &mut kept.parts);

    // 9 update, then the stops it decides (a member that joins its body's roving group).
    steps::gesture_gate(&component, &mut cxx);
    steps::update_inputs(cxx.core);
    drive_toggles(cxx.core, facts.overlays, std::any::type_name::<C>());
    steps::edit_intents(&mut component, &mut cxx);
    steps::scrub_by_label(&component, &mut cxx);
    update_text.lend(&mut build.borrow_mut());
    cxx.core.open = hooks.open();
    component.update(&mut cxx);
    update_text.give_back(&mut build.borrow_mut());
    hooks.updated(&mut component, &mut cxx);
    component.delivered(&mut cxx);
    hooks.delivered(&mut component, &mut cxx);
    steps::record_context(cxx.core);
    if let Some(cursor) = crate::contract::cx::run_cursor(cxx.core) {
        kept.cursor = Some(cursor);
    }
    // A node whose only stops are selection parts is a stop too, focused by a press on a part and out of Tab order.
    let selection_only = !stop && resolved.enabled && !parts.text.selections.is_empty();
    kept.focus.stop = if stop {
        Some(text_keys.or_else(|| cxx.core.editor.as_ref().map(|editor| editor.keys)).unwrap_or_else(|| component.keys()))
    } else if selection_only {
        Some(text_keys.unwrap_or_else(|| parts.text.selections[0].keys()))
    } else {
        None
    };
    kept.focus.press_only = (facts.text() && resolved.read_only) || selection_only;
    kept.focus.text = text_keys.is_some() || cxx.core.editor.is_some();
    kept.focus.role = hooks.key_role(&component);
    // Typed letters reach a node whose key role takes them (a collection with type-ahead) as `Intent::Text`.
    if kept.focus.role.is_some_and(|role| role.type_ahead) {
        kept.focus.stop = kept.focus.stop.map(|keys| keys.with_type_ahead());
    }
    kept.focus.scope = component.focus_scope();
    kept.focus.roving = component.roving();
    kept.focus.holds_escape = cxx.core.run.holds_escape.get();
    kept.focus.drives = cxx.core.run.drives.get();
    kept.focus.list_keys = hooks.list_keys();
    build.borrow_mut().keep_focus_on_empty_presses(kept.focus.keeps_focus_on_empty_presses());
    build.borrow_mut().take_released_focus(kept.focus.takes_released_focus());

    // 10 overlay: the popups show their content as layer children of this node.
    if facts.overlays {
        let toggling = toggle_rects(cxx.core);
        let host = RunHost::shared(&build, run_flow(id, rect.min, place.room, tokens.clone(), None), context.clone(), begun.env.clone());
        let mut lent: &RunHost<'_, '_, '_> = &host;
        run_overlay(&mut component, &mut cxx, &mut lent, &begun.env, toggling, true);
    }

    // 11 apply: the run's edits reach the binding, and the shown value follows.
    let wrote = steps::apply_values(&mut component, &mut cxx).wrote();
    let wrote = hooks.apply(&mut component, &mut cxx) || wrote;
    steps::register_reset(&mut component, &mut cxx);
    let message = crate::runtime::access::scope::note_message(cxx.core, steps::validity_of(&cxx.validity));

    // 12 state and 13 paint, once per pointer look the paint read (section 8, 15.6); then the
    // shape's content (a collection's rows), whose children join the ones the paint showed.
    let open = facts.overlays && cxx.core.popups.any_open();
    let host = RunHost::shared(&build, run_flow(id, rect.min, place.room, tokens.clone(), None), context.clone(), begun.env.clone());
    let at = Pointing { origin: rect.min, clip: Rect::EVERYTHING, now: host.cx().interaction(node) };
    let Recorded { look, values, read, children, facts, now } =
        record_paint(&mut component, &mut cxx, &host, begun, (own, &kept.parts), open, &*hooks, at, &[], false);
    let mut painted = Painted::new(read.facts, now, look);
    // The look with every paint fact off as well, when the look now depends on one that is on: a row shown selected
    // keeps its unselected look, so a deselect repaints it. The paint shows its children again, which keeps them
    // (`BuildCx::reshow`); a look that shows other children or reads other facts is left to `record_look`. Its
    // recording sets the core's state from the facts it paints with: the run's state comes back after it.
    if read.facts & now != 0 {
        let (state, ink) = (cxx.core.state, cxx.core.ink.clone());
        let flow = run_flow(id, rect.min, place.room, tokens.clone(), None);
        let (off, clean) = build.borrow_mut().reshow(|cx| {
            let host = RunHost::new(cx, flow, context.clone(), begun.env.clone());
            record_paint(&mut component, &mut cxx, &host, begun, (own, &kept.parts), open, &*hooks, at, &facts, true)
        });
        (cxx.core.state, cxx.core.ink) = (state, ink);
        if clean && off.children == children && off.facts.len() == facts.len() {
            painted.add(off.read.facts, off.now, off.look);
        }
    }
    // The look of the paint facts now (and the all-off look); the others are recorded when they first show
    // (`record_look`). Pointer reads its state-keyed values could not hold (a branch on hover, arithmetic on a colour):
    // the node reruns when one flips.
    let mut cx = host.cx();
    kept.facts = facts;
    if read.hover {
        cx.read_interaction(node, InteractFact::Hovered);
    }
    if read.press {
        cx.read_interaction(node, InteractFact::Pressed);
    }
    if read.part {
        cx.read_hovered_part(node);
        cx.read_pressed_part(node);
    }
    drop(cx);
    kept.painted = Some(painted);
    kept.shown = children;
    kept.parts.extend(crate::contract::text::selection_parts(cxx.core, rect.min));
    crate::runtime::access::scope::note_line(cxx.core);
    if shaped {
        let mut lent: &RunHost<'_, '_, '_> = &host;
        crate::contract::paint_ui::host_ui(&mut lent, |ui| hooks.content(&mut component, ui, &begun.env, &mut cxx, &values));
        kept.members = hooks.take_member_looks();
    }
    // A live cursor is drawn for its value now; one it takes later without a run is drawn by the paint that shows it.
    let live: Vec<craft_behavior::Cursor> = {
        let build = host.cx();
        let store = build.runtime().store();
        kept.parts.iter().chain(kept.members.iter().flat_map(|row| &row.parts)).filter_map(|p| p.live.as_ref()?.peek(store)).collect()
    };
    let cursors = kept.cursor.iter().chain(live.iter()).chain(
        kept.parts
            .iter()
            .chain(kept.members.iter().flat_map(|row| &row.parts))
            .flat_map(|p| p.cursor.iter().chain(p.held_cursors.iter().map(|(_, cursor)| cursor))),
    );
    let pointers = super::cursor::painted_pointers(&host, &begun.env, cursors);
    kept.pointers = pointers;
    let lives = kept.parts.iter().chain(kept.members.iter().flat_map(|row| &row.parts)).any(|p| p.live.is_some());
    kept.live_art = lives.then(|| super::cursor::LiveArt::new(&begun.env));
    let mut flow = host.into_flow();
    super::node::set_drawn(&mut kept.drawn, &mut build.borrow_mut(), flow.take_drawn(rect.min));
    kept.placed = flow.placed;

    // 15 settle: edits a paint adopted reach the binding; a reveal goes to the scroll owner.
    let settled = steps::settle(&mut component, &mut cxx);
    hooks.settle(&mut component, &mut cxx);
    if shaped {
        kept.value = hooks.take_kept();
    }
    let wrote = wrote || settled.wrote();
    let reveal = cxx.core.reveal.take();

    // 16 report: the access node, once per run and only while the window's access tree is on, then
    // the tooltip and the kept retained facts.
    kept.close_guard = component.close_guard();
    kept.type_name = std::any::type_name::<C>();
    kept.command = begun.step1.command.as_ref().map(|command| craft_keymap::CommandRef::clone(&command.command));
    kept.drag = component.drag_source();
    kept.drop = component.drop_target();
    let access_on = build.borrow().access_enabled();
    let mut built =
        access_on.then(|| report::<C>((&component, &*hooks), &cxx, &resolved, own, &kept.parts, &mut kept.fold, &mut build.borrow_mut())).flatten();
    *kept.ime.text_runs.get_mut() = match (built.as_mut(), cxx.core.text_access.borrow().as_ref()) {
        (Some(built), Some(facts)) => crate::runtime::access::text::write(built, facts, build.borrow().node(), rect.min),
        _ => Vec::new(),
    };
    let (access, subs, claimed, described_while) =
        built.map_or((None, Vec::new(), Vec::new(), None), |b| (Some(b.node), b.subs, b.claimed, b.described_while));
    kept.access = access;
    kept.access_described_while = described_while;
    kept.access_subs = subs;
    kept.access_claimed = claimed;
    // The node stands for the control folded into it: the control's focus and the requests aimed at the node.
    kept.access_stands =
        kept.access.as_ref().and_then(|_| fold::offered(&context, id)).and_then(|folded| super::ids::node_of(&build.borrow(), folded.inner));
    kept.access_active = kept.access.is_some() && row.as_ref().is_some_and(|row| row.flags.contains(craft_theme::Flags::LEAD));
    for (text, politeness) in std::mem::take(&mut cxx.core.run.announcements) {
        let politeness = match politeness {
            crate::runtime::access::Politeness::Polite => craft_ui_rt::AnnouncePoliteness::Polite,
            crate::runtime::access::Politeness::Assertive => craft_ui_rt::AnnouncePoliteness::Assertive,
        };
        build.borrow_mut().announce(text, politeness);
    }
    let tip_text = crate::contract::tooltip::text_of(cxx.core, component.shows_label(), <C as Meta>::CANVAS_CONTROL, message.as_deref());
    // The parts' tooltips: the component's own parts', then its members' (a collection's).
    let part_tips = part_tips.into_iter().chain(std::mem::take(&mut cxx.core.part_tips)).collect();
    tip::show(&mut kept.tip, tip_text, part_tips, true, &mut build.borrow_mut(), id, rect, tokens);
    let _ = tip;
    if let Some((target, spec)) = cxx.core.run.level.take() {
        super::motion::Level::aim(kept.level.get_mut(), target, spec);
    }
    response::end_reads(reads, &mut build.borrow_mut());

    // What the run asked of its node, applied after it: the menu-bar registration, a build wake (a
    // wheel ease paying out, a popup's dwell), the drag it started and the press it cancelled.
    // A node that registers neither now nor in its last run has nothing to tell the window's records.
    let was_bar = std::mem::replace(&mut kept.menu_bar, cxx.core.run.menu_bar.get());
    if was_bar.is_some() || kept.menu_bar.is_some() {
        super::node::MenuBar::register(kept.menu_bar, &mut build.borrow_mut());
    }
    let claims = cxx.core.run.lone_alt_claim.get();
    if std::mem::replace(&mut kept.lone_alt, claims) || claims {
        super::node::LoneAltClaims::register(claims, &mut build.borrow_mut());
    }
    super::keys::KeyCaptures::keep(&mut kept.captures, std::mem::take(&mut cxx.core.captures), &mut build.borrow_mut());
    kept.scroll_owner = cxx.core.run.scroll_owner.get();
    kept.drop_types = cxx.core.run.drop_types.take();
    kept.drop_map = cxx.core.run.drop_map.take();
    kept.drop_under_modal = cxx.core.run.drop_under_modal.get();
    kept.notch = component.wheel_notch();
    super::ime::after_run(&mut kept.ime, &cxx.core.run, rect.min, &mut build.borrow_mut());
    let wake = cxx.core.run.wake.get().then(|| build.borrow().now());
    if let Some(at) = [wake, cxx.core.run.build_at.get()].into_iter().flatten().reduce(f64::min) {
        build.borrow_mut().request_build_at(Some(at));
    }
    if let Some(source) = cxx.core.run.drag_start.borrow_mut().take() {
        kept.drag_session = build.borrow_mut().start_drag(source.start(tokens));
    }
    if let Some(reason) = cxx.core.press_cancel.take().filter(|_| kept.press.is_some()) {
        build.borrow_mut().cancel_press(reason);
    }
    if cxx.core.run.surrender.get() {
        build.borrow_mut().surrender_focus();
    }

    // Focus: the ring's shape for the part that holds focus (or the node's own), then the moves the
    // run asked for, applied after the run.
    let focus_moves = std::mem::take(&mut *cxx.core.run.focus_requests.borrow_mut());
    follow_focus_moves(&mut kept.focus, id, &focus_moves);
    kept.focus.ring_look = stop
        .then(|| crate::style::StyleView::focus(style))
        .flatten()
        .map(|look| craft_ui_rt::Stroke::new(look.stroke.width, crate::primitives::items::rgba(look.stroke.color)));
    kept.focus.own_ring = kept.focus.ring_look.and_then(|_| own_ring(&cxx, rect, !hooks.lead_shows_focus()));
    kept.focus.part_rings = if kept.focus.ring_look.is_some() { cxx.core.focus_shapes.clone() } else { Vec::new() };
    place_ring(&mut kept.focus, &cxx.core.results, rect.min);

    cxx.core.keep_text_reads();
    // 17 finish: the activation fires the bound command once, at event time on the board's handler.
    let activated = component.activated(&cxx) && resolved.enabled;
    let injected = cxx.core.injected.take().filter(|_| resolved.enabled);
    let fired = activated || injected.is_some();
    steps::before_finish(cxx.core, fired, injected, board.as_ref(), &mut build.borrow_mut());
    if fired {
        // The layers the activation happened in close, unless it keeps them open.
        note_activation(&mut build.borrow_mut(), cxx.core.keep_open);
    }
    let wants = std::mem::take(&mut cxx.core.run.inbox.wants);
    let fires = std::mem::take(&mut cxx.core.run.fires);
    kept.id = id;
    kept.key = if wrote { component_key(&component, &begun.common) } else { key };
    kept.place = place;
    kept.size = size;
    // The size cache holds only this run's size.
    // The size cache holds only this run's size (a field borrow: the run's core still borrows the node's memory).
    {
        let mut sizes = kept.sizes.borrow_mut();
        sizes.clear();
        sizes.push((shown_proposal(&begun.env), place.room, size));
    }
    // The run's context facts, taken before `finish` consumes the core's borrow.
    let (late, made) = (cxx.core.run.context_asks.take(), cxx.core.run.context_made.get());
    let layer_asks = cxx.core.run.layer_asks.take();
    // The instance the run made or refreshed stays with the node; `finish` does not reach it.
    kept.instance = cxx.core.instance.take();
    let out = finish(component, cxx);
    let cx = build.into_inner();
    crate::contract::instance::queue_calls(calls.take(), &kept.handlers, cx);
    instance_child(kept, cx, size, true);
    // The run's layer requests, in order, then its focus moves, as `Ui` applies them in a build.
    for ask in layer_asks {
        ask.apply(cx);
    }
    for target in focus_moves {
        super::ids::request_focus(cx, target);
    }
    // Context requests: asks made after the context step (item content) come back as this node's own input in a
    // build of this frame; the run's requests go to the watches above; a read of the requests below keeps the watch.
    kept.queue.extend(late.iter().map(|&rect| NodeInput::ContextRequest { id, rect }));
    if !late.is_empty() {
        cx.rebuild();
    }
    let requests: Vec<(Id, Rect)> = made.into_iter().chain(late).map(|rect| (id, rect)).collect();
    super::node::DescendantWatch::note_context(cx, &requests);
    kept.context_watch = context_watch.get();
    super::node::DescendantWatch::after_build(kept, cx);
    if let Some(rect) = reveal
        && flow_reveal.is_none()
    {
        // Item 6: the nearest scroll body around glides to it, as for `Ui::scroll_to_rect`.
        *flow_reveal = Some(rect.min);
    }
    if let Some(board) = board {
        // Commands the run fired (`Cx::fire`) run after it, in order, from this node.
        for (command, source, mods) in fires {
            if !board.enabled(&command) {
                continue;
            }
            let fired = crate::runtime::commands::Fired::new(command, source, crate::runtime::commands::FirePhase::Press, cx.now()).mods(mods);
            board.run_from(cx, &fired);
        }
        let node = cx.node();
        register_inboxes(wants, node, id, &mut kept.memory, &board, cx);
    }
    out
}

/// Runs a member of a collection's run (`Collection::MEMBERS`, 15.5) at its row, as a part of the collection's
/// node. `ui` is the collection's content `Ui` and `input` the queue the collection's node took this run. The
/// member's steps run in a node's order: style, sense, parts, update, then state, paint and paint_over once per
/// pointer look its paint read, and finish. It has no node, stop, popup or value of its own: its parts' hit shapes
/// and its looks go back to the collection's node through `MemberRan::looks`, its parts under ids salted with the
/// row's part (`member_part`), so the collection's node takes their presses and gives them back here.
pub(crate) fn run_member<I: Component>(
    mut item: I,
    ui: &mut Ui<'_, '_>,
    run: &super::items::MemberRun,
    input: &[NodeInput],
) -> super::items::MemberRan<I::Output> {
    let begun = begin(&mut item, ui);
    let id = run.id;
    let resolved = begun.resolved(id);
    let style = &*begun.style;
    let rtl = begun.env.direction.is_rtl() && !resolved.ltr_axis;
    let origin = ui.flow.origin;
    let room = ui.flow.room();
    let tokens = ui.flow.tokens.clone();
    let context = ui.ctx.clone();
    let node = ui.cx.node();
    let row = part_id(run.part);
    // The member's share of the collection's queue: presses on its row (as its own shape, part 0) and on its parts.
    let local: Vec<NodeInput> = input
        .iter()
        .filter_map(|i| match i {
            NodeInput::Pointer { part, .. } if *part == row => {
                let mut own = i.clone();
                if let NodeInput::Pointer { part, .. } = &mut own {
                    *part = 0;
                }
                Some(own)
            }
            NodeInput::Pointer { part, .. } if member_part_of(row, *part) => Some(i.clone()),
            _ => None,
        })
        .collect();
    // The row's pointer state, read untracked: a hover moving between rows repaints the collection's kept looks.
    let hovered = ui.cx.hovered_part(node).filter(|part| *part == row || member_part_of(row, *part));
    let pressed = hovered.is_some() && ui.cx.interaction(node).pressed;
    let now = craft_ui_rt::Interact { hovered: hovered.is_some(), pressed, ..Default::default() };
    let (mut in_facts, dragging) = input_facts(&local, origin, false);
    in_facts.disabled = !run.enabled;
    let response = Response::new(id, run.rect, None, now, dragging, in_facts);
    let mut memory = MemoryStage::open(&context, id);
    let popups = PopupStates::default();
    let mut core = core_for(&begun.env, &resolved, &mut memory, &popups, response, begun.step1.command.clone(), RunIo::new(&local, context.clone()));
    place_core(&mut core, &item, style, run.rect, &resolved, begun.env.direction.is_rtl());
    core.visible = run.rect.intersect(run.clip);
    core.row = Some(Arc::new(crate::runtime::env::ItemFacts {
        item: id,
        flags: run.flags,
        columns: Vec::new(),
        toggles: Vec::new(),
        toggle_keys: Vec::new(),
        closed_toggles: Vec::new(),
        aligns: Vec::new(),
        menu_open: false,
        toggle_nodes: Vec::new(),
        paint_flags: Vec::new(),
        edge: None,
    }));
    core.parted = true;
    core.faded = begun.facts.faded && !run.enabled;
    let mut cxx = Cx { core: &mut core, style, shown: None, mixed: false, events: Vec::new(), applied: 0, validity: Validity::Ok };

    // 7 parts, in the collection node's coordinates under salted ids.
    let own = if run.enabled { own_sense(&item, &resolved) } else { Sense::HOVER };
    let mut parts = steps::PartsStep::default();
    if begun.facts.parts {
        let host = RunHost::new(&mut *ui.cx, run_flow(id, Pos2::ZERO, room, tokens.clone(), Some(Some(node))), context.clone(), begun.env.clone());
        let mut lent: &RunHost<'_, '_, '_> = &host;
        let cell: RefCell<&mut dyn UiHost> = RefCell::new(&mut lent);
        let measure_in = MeasureIn { env: &begun.env, proposal: Proposal::Ideal, room: Some(run.rect.width()), host: &cell };
        steps::declare_parts(&mut item, &cxx, run.rect, &mut parts, &measure_in, Some((node, now)), None, &mut |_, _, _| {});
    }
    let mut member_parts = steps::kept_parts(&parts, origin);
    for kept in &mut member_parts {
        kept.id = member_part(row, kept.part);
    }
    // 8 sense
    let parts_now = (hovered, ui.cx.pressed_part(node));
    let results = part_results(&member_parts, own, &local, (origin, run.rect), now.hovered, parts_now);
    cxx.core.results = results.1;
    cxx.core.press = results.0.press;
    cxx.core.toggles = steps::toggles(&parts);
    cxx.core.value_parts = steps::declared_with(&parts, |extras| extras.value);
    cxx.core.state_layer_parts = steps::declared_with(&parts, |extras| extras.state_layer);
    cxx.core.activation_rule = ActivationRule::new(steps::takes_activation(&resolved), own.takes_press());
    cxx.core.activation = activation_of(cxx.core.activation_rule, &local);

    // 9 update
    steps::update_inputs(cxx.core);
    item.update(&mut cxx);

    // 12 state and 13 paint, once per pointer look the paint read, at the row inside its clip.
    let host = RunHost::new(&mut *ui.cx, run_flow(id, origin, room, tokens, None), context, begun.env.clone());
    let at = Pointing { origin, clip: run.clip, now };
    let Recorded { look: painted, read, .. } =
        record_paint(&mut item, &mut cxx, &host, &begun, (own, &member_parts), false, &NoShape, at, &[], false);
    // Pointer reads the row's state-keyed values could not hold: the collection reruns when the row's pointer state
    // flips.
    let mut cx = host.cx();
    if read.hover || read.part {
        cx.read_hovered_part(node);
    }
    if read.press {
        cx.read_interaction(node, InteractFact::Pressed);
    }
    if read.part {
        cx.read_pressed_part(node);
    }
    drop(cx);
    drop(host);

    // 16 the parts' tooltips, shown by the collection's node: each part's own, else the member's, under the part; the
    // member's own over its row.
    let own_tip = resolved.tooltip.map(|tooltip| crate::contract::tooltip::resolve_spec(&cxx.core.env, tooltip.spec(), run.enabled));
    let mut tips: Vec<tip::PartTip> = parts
        .decls
        .iter()
        .zip(&member_parts)
        .filter_map(|((_, extras), kept)| {
            let text = extras
                .tooltip
                .as_ref()
                .map(|tooltip| crate::contract::tooltip::resolve_spec(&cxx.core.env, tooltip.spec(), run.enabled))
                .or_else(|| own_tip.clone())?;
            Some(tip::PartTip { id: kept.id, text, rect: bounds(kept.shape) })
        })
        .collect();
    tips.extend(own_tip.map(|text| tip::PartTip { id: row, text, rect: run.rect.translate(Pos2::ZERO - origin) }));
    let mut list = painted.content;
    list.items.extend(painted.overlay.items);
    let looks = super::items::MemberLooks { part: row, list, varies: painted.varies, parts: member_parts };
    // 16 the member's access node, only while the window's access tree is on: a sub-node of the collection's node
    // that the collection's access hook adds (`ShapeHooks::access`).
    let access = ui.cx.access_enabled().then(|| member_access(&item, &cxx, run)).flatten();
    let output = item.finish(cxx);
    memory.flush();
    super::items::MemberRan { output, looks, tips, access }
}

/// A member's own sub-node of the collection's node: the facts its `access` declared, named by its label (the full
/// text when elided) unless it names itself, with its row's place, flags and bounds.
fn member_access<I: Component>(item: &I, cx: &Cx<'_, I>, run: &super::items::MemberRun) -> Option<crate::runtime::access::SubNode> {
    use crate::runtime::access::{Name, SubNode};
    if matches!(I::ROLE, Role::None) {
        return None;
    }
    let mut access = Access::default();
    item.access(&mut access, cx);
    let name = match std::mem::replace(&mut access.name, Name::FromLabel) {
        Name::FromLabel => Name::Text(cx.core.paint.borrow().elided.clone().unwrap_or_else(|| cx.core.resolved.label.to_owned())),
        name => name,
    };
    let mut sub = SubNode::new(run.node, access.role.unwrap_or(I::ROLE));
    sub.name = name;
    sub.description = access.description;
    sub.value = access.value;
    sub.numeric = access.numeric;
    sub.expanded = access.expanded;
    sub.position = Some(run.position);
    sub.flags = run.flags;
    sub.custom_actions = access.custom_actions.into_iter().map(|(id, label)| (id, cx.core.env.resolve(&label))).collect();
    sub.disabled = !run.enabled;
    sub.bounds(run.rect);
    Some(sub)
}

/// The ui-rt part id of a member's part `part` in the collection's node, for the member whose row part id is
/// `row`: the row's high half with the part's low half, so the collection's node tells which member a press is on
/// without the member's declarations (`member_part_of`).
pub(crate) fn member_part(row: u64, part: PartRef) -> u64 {
    (row & !0xFFFF_FFFF) | (part_id(part) & 0xFFFF_FFFF) | 1
}

/// Whether the collection-node part id `part` is the row `row`'s, or one of its member's parts.
pub(crate) fn member_part_of(row: u64, part: u64) -> bool {
    part >> 32 == row >> 32
}

/// Whether the focus is on the window's menu bar, or in what it opened, and F10 took it from this node: the node's
/// text part keeps its selection for the bar's menus. An untracked read: a focus move to the bar runs the node that lost
/// it.
fn bar_returns_here(cx: &BuildCx<'_>) -> bool {
    let Some(menu) = cx.provided::<super::node::MenuBar>() else { return false };
    let rt = cx.runtime();
    let focused = rt.focused(cx.window());
    let within = |bar: NodeId| {
        let mut at = focused;
        while let Some(node) = at {
            if node == bar {
                return true;
            }
            at = rt.parent(node);
        }
        false
    };
    menu.returns_to(within) == Some(cx.node())
}

/// The ring the node paints: round the part that holds focus, with the shape its `focus_shape` declared, else round
/// the node's own shape as its run placed it; none for a node with no ring look. A run and a delivery that moved
/// focus both place it here, from the part rects of their pass.
fn place_ring(focus: &mut super::focus::FocusKept, results: &crate::primitives::sensing::PartResults, origin: Pos2) {
    let shape = match focus.part.and_then(|part| results.get(&(part.key, part.index)).map(|result| (part, result.rect))) {
        Some((part, rect)) => {
            let declared = focus.part_rings.iter().find(|(key, _)| *key == (part.key, part.index)).map(|(_, shape)| shape);
            Some(RingShape::of(declared, rect, craft_ui_rt::CornerRadii::ZERO, origin))
        }
        None => focus.own_ring.clone(),
    };
    (focus.ring, focus.ring_shape) = match (focus.ring_look, shape) {
        (Some(look), Some(shape)) => (Some(look), shape),
        _ => (None, RingShape::Bounds),
    };
}

/// The ring round a stop's own shape (`whole`): the shape `Cx::focus_shape` set, else its rect with its surface's
/// corners. `None` on a `Well` surface or where its lead item shows the focus (`whole` false).
fn own_ring<C: Component>(cx: &Cx<'_, C>, rect: Rect, whole: bool) -> Option<RingShape> {
    let surface = crate::style::StyleView::surface(cx.style);
    if !whole || surface.is_some_and(|look| look.kind == Some(crate::style::SurfaceKind::Well)) {
        return None;
    }
    let radii = surface.map_or(craft_ui_rt::CornerRadii::ZERO, |look| crate::primitives::items::radii(look.radius));
    Some(RingShape::of(cx.core.focus_shape.as_ref(), rect, radii, rect.min))
}

/// The window rects of the parts that toggle a popup, which `OverlayUi::anchor_part` anchors to.
fn toggle_rects(core: &CxCore<'_>) -> Vec<(PartRef, Rect)> {
    core.toggles.iter().filter_map(|t| core.results.get(&(t.part.key, t.part.index)).map(|r| (t.part, r.rect))).collect()
}

/// The output of a kept shaped node (a collection): its content runs on the settled `Cx` (the
/// collection's rows reconcile, each keeping its node when its key and facts hold), and its layer
/// children are reached; its own hooks stay kept.
#[allow(clippy::too_many_arguments)]
fn settle_shaped<C: Component, R>(
    mut component: C,
    kept: &mut Kept,
    cx: &mut BuildCx<'_>,
    rect: Rect,
    begun: &Begun<C>,
    value: ValueStep<ValueOf<C>>,
    context: Context,
    tokens: &Arc<Tokens>,
    hooks: &mut dyn ShapeHooks<C>,
    finish: impl FnOnce(C, Cx<'_, C>) -> R,
) -> R {
    reach_layers(&mut component, kept, cx, rect, begun, tokens, context.clone());
    super::node::DescendantWatch::provide(kept, cx, hooks.watches_presses(&component));
    let node = cx.node();
    let interact = cx.interaction(node);
    let delivery = std::mem::take(&mut kept.delivery);
    let delivering = !delivery.is_empty();
    let in_facts = delivered_facts(&delivery.inputs, rect.min, kept.dragging);
    let response = Response::new(kept.id, rect, Some(node), interact, kept.dragging, in_facts);
    let resolved = begun.resolved(kept.id);
    let room = kept.place.room;
    let calls = RefCell::new(Vec::new());
    let io = RunIo { settled: true, calls: Some(&calls), ..RunIo::new(&delivery.inputs, context.clone()) };
    let mut core = settled_core(&begun.env, &resolved, &mut kept.memory, (&kept.popups, &kept.parts), response, &begun.step1, io);
    place_core(&mut core, &component, &begun.style, rect, &resolved, begun.env.direction.is_rtl());
    take_delivery(
        &mut core,
        (&kept.parts, kept.sense, interact.hovered, (cx.hovered_part(node), cx.pressed_part(node))),
        (delivery.outs, delivery.activation),
        kept.instance.clone(),
    );
    core.press_on_lead = kept.press_on_lead;
    // The content builds with the node's focus as a run's does: a collection's rows show its lead only while it holds
    // focus.
    core.focus = super::focus::facts(&kept.focus, kept.focus.stop.is_some() && interact.focused, interact.focus_visible);
    // A collection's drop zones and mark, as its last run found them: the rows view keeps checking them and the
    // content draws the mark again.
    *core.run.drop_map.borrow_mut() = kept.drop_map.clone();
    core.open = hooks.open();
    let mut cxx =
        Cx { core: &mut core, style: &*begun.style, shown: value.value, mixed: value.mixed, events: Vec::new(), applied: 0, validity: Validity::Ok };
    // A delivery: the outputs become edits and events before the content shows, so it shows what they changed.
    let wrote = delivering && deliver_steps(&mut component, &mut cxx, hooks);
    let mut values = AppValues::default();
    component.content_env(&cxx, &mut values);
    let host = RunHost::new(cx, run_flow(kept.id, rect.min, room, tokens.clone(), None), context, begun.env.clone());
    {
        let mut lent: &RunHost<'_, '_, '_> = &host;
        crate::contract::paint_ui::host_ui(&mut lent, |ui| hooks.content(&mut component, ui, &begun.env, &mut cxx, &values));
    }
    hooks.settled(&mut component, &mut cxx);
    kept.value = hooks.take_kept();
    let mut flow = host.into_flow();
    let drawn = flow.take_drawn(rect.min);
    if delivering {
        fire_delivery(&component, &mut cxx, cx, (resolved.enabled, &mut kept.focus));
    }
    if wrote {
        kept.key = component_key(&component, &begun.common);
    }
    let out = finish(component, cxx);
    crate::contract::instance::queue_calls(calls.take(), &kept.handlers, cx);
    super::node::set_drawn(&mut kept.drawn, cx, drawn);
    kept.placed = flow.placed;
    instance_child(kept, cx, rect.size(), false);
    // A request the item content made while the node was kept: the node runs in this frame to take it.
    super::node::DescendantWatch::after_build(kept, cx);
    out
}

/// The component's own Tab stop exists only when its own sense holds `FOCUS` (a disabled one with a reason keeps
/// it); parts that sense only presses, such as selection parts, are no Tab stops.
pub(crate) fn own_stop<C: Component>(component: &C, resolved: &Resolved<'_>) -> bool {
    C::STOPS && own_sense(component, resolved).contains(Sense::FOCUS)
}

/// What the component senses itself: a disabled one that shows a reason on focus stays a Tab stop
/// and senses nothing else; one bound to an edit command keeps the focus where it is on a press.
fn own_sense<C: Component>(component: &C, resolved: &Resolved<'_>) -> Sense {
    let sense = component.sense();
    match resolved.enabled {
        true if resolved.command.is_some_and(|command| command.edit) => sense.difference(Sense::TAKE_FOCUS).union(Sense::KEEP_FOCUS),
        true => sense,
        false if steps::takes_focus(resolved) => Sense::HOVER | sense.intersection(Sense::FOCUS),
        false => Sense::HOVER,
    }
}

/// The activation of a run: the last input of its queue that activates by `rule`.
fn activation_of(rule: ActivationRule, input: &[NodeInput]) -> Option<Activation> {
    input.iter().rev().find_map(|i| rule.of(i))
}

/// Step 16's access node: the description, value words and access key from the resolved props,
/// then the component's own `access`, then the side label of its label scope; the label, the
/// state flags and the actions its sense and popups give. Built once per run.
fn report<C: Component>(
    (component, shape): (&C, &dyn ShapeHooks<C>),
    cx: &Cx<'_, C>,
    resolved: &Resolved<'_>,
    sense: Sense,
    parts: &[KeptPart],
    fold_entry: &mut Option<fold::FoldEntry>,
    build: &mut BuildCx<'_>,
) -> Option<super::access::Built> {
    let Role::Node(role) = C::ROLE else { return None };
    build.count_access_build();
    let mut access = Access::default();
    if let Some(description) = resolved.description {
        access.description(description);
    }
    if let Some(words) = component.value_text(cx) {
        access.value(words);
    }
    if let Some(key) = resolved.access_key {
        access.access_key(key);
    }
    component.access(&mut access, cx);
    shape.access(component, &mut access);
    // Custom action labels name words: the node carries their text in the scope's language.
    let env = &cx.core.env;
    for (_, label) in access.custom_actions.iter_mut().chain(access.nodes.iter_mut().flat_map(|sub| sub.custom_actions.iter_mut())) {
        *label = env.resolve(label);
    }
    crate::contract::cx::apply_field_label(cx.core, &mut access);
    // A control shown with `PaintUi::inner` folds into its owner's node: it hands the owner its value
    // text and keeps no node of its own. An owner whose `access` set no value carries its control's.
    let ctx = cx.core.context();
    if let Some(owner) = fold::owner_of(ctx, cx.core.id) {
        fold::offer(ctx, owner, fold::Folded { inner: cx.core.id, value: access.value.take() });
        fold_entry.get_or_insert_with(|| fold::entry(ctx, cx.core.id));
        return None;
    }
    if access.value.is_none() {
        access.value = fold::offered(ctx, cx.core.id).and_then(|folded| folded.value);
    }
    let mut flags = cx.core.state.flags_unread();
    flags.set(craft_theme::Flags::SELECTED, resolved.selected.unwrap_or(flags.contains(craft_theme::Flags::SELECTED)));
    let pressable: SmallVec<[PartRef; 4]> = parts.iter().filter(|p| p.sense.takes_press()).map(|p| p.part).collect();
    let facts = super::access::NodeFacts {
        // The label names the node whether or not the face paints it: an icon button's label is its only name.
        label: resolved.label,
        flags,
        selected: resolved.selected,
        enabled: resolved.enabled,
        pressable: &pressable,
        parts,
        clickable: sense.takes_press(),
        focusable: !sense.intersection(Sense::FOCUS).is_empty(),
        context_menu: cx.core.popups.offers_context_menu() || crate::contract::overlay::offers_context_menu(build, build.node()),
    };
    super::access::finish(access, role, &facts)
}

/// Runs the overlay and tooltip passes of a node that keeps its own outputs while a build reaches
/// its layer children (a marked node under one of them, or a container whose body runs): the popups
/// keep their bodies unless marked, and a popup that opened or closed here makes the node run in
/// this frame.
pub(crate) fn reach_layers<C: Component>(
    component: &mut C,
    kept: &mut Kept,
    cx: &mut BuildCx<'_>,
    rect: Rect,
    begun: &Begun<C>,
    tokens: &Arc<Tokens>,
    context: Context,
) {
    let id = kept.id;
    if C::OVERLAYS {
        let node = cx.node();
        let response = Response::new(id, rect, Some(node), cx.interaction(node), kept.dragging, InputFacts::default());
        let resolved = begun.resolved(id);
        let mut core = settled_core(
            &begun.env,
            &resolved,
            &mut kept.memory,
            (&kept.popups, &kept.parts),
            response,
            &begun.step1,
            RunIo::settled(context.clone()),
        );
        place_core(&mut core, component, &begun.style, rect, &resolved, begun.env.direction.is_rtl());
        core.popups.begin_run(cx);
        let mut cxx = Cx { core: &mut core, style: &*begun.style, shown: None, mixed: false, events: Vec::new(), applied: 0, validity: Validity::Ok };
        let host = RunHost::new(cx, run_flow(id, rect.min, kept.place.room, tokens.clone(), None), context, begun.env.clone());
        let changed = {
            let mut lent: &RunHost<'_, '_, '_> = &host;
            run_overlay(component, &mut cxx, &mut lent, &begun.env, Vec::new(), false)
        };
        drop(host);
        drop(cxx);
        if changed {
            cx.rebuild();
        }
    }
    tip::show(&mut kept.tip, None, Vec::new(), false, cx, id, rect, tokens);
}

/// A kept node with `PATH` (15.6 rule 5): the children its last run's paint showed stay as that run reconciled them.
/// When one of them carries `BUILD` or `PATH`, its component exists only in the paint, so the paint runs once more on
/// the node's settled `Cx`, in the current pointer state: the children reconcile there (the marked one runs, the
/// others keep their outputs) and what the paint draws is dropped, since the kept looks stay. When the paint shows
/// other children there than in its run, the node runs in a later round of this frame.
#[allow(clippy::too_many_arguments)]
fn reach_painted<C: Component>(
    component: &mut C,
    kept: &mut Kept,
    cx: &mut BuildCx<'_>,
    rect: Rect,
    begun: &Begun<C>,
    tokens: &Arc<Tokens>,
    context: Context,
    (value, mixed): (Option<Arc<ValueOf<C>>>, bool),
) {
    let node = cx.node();
    if !kept.shown.iter().any(|shown| cx.keyed_child(shown.id.value()).is_some_and(|child| child.on_path)) {
        cx.keep_unreached();
        return;
    }
    let id = kept.id;
    let interact = cx.interaction(node);
    let takes_press = kept.sense.takes_press();
    let look = match (interact.hovered, interact.pressed) {
        (_, true) if takes_press => Pointer::Press,
        (true, _) | (_, true) => Pointer::Hover,
        _ => Pointer::Rest,
    };
    let response = Response::new(id, rect, Some(node), interact, kept.dragging, InputFacts::default());
    let resolved = begun.resolved(id);
    let mut core =
        settled_core(&begun.env, &resolved, &mut kept.memory, (&kept.popups, &kept.parts), response, &begun.step1, RunIo::settled(context.clone()));
    place_core(&mut core, component, &begun.style, rect, &resolved, begun.env.direction.is_rtl());
    core.node = true;
    core.faded = begun.facts.faded && !resolved.enabled;
    let mut cxx = Cx { core: &mut core, style: &*begun.style, shown: value, mixed, events: Vec::new(), applied: 0, validity: Validity::Ok };
    let host = RunHost::new(cx, run_flow(id, rect.min, kept.place.room, tokens.clone(), None), context, begun.env.clone());
    let facts = node_facts(cxx.core.row.as_deref(), &kept.facts, host.cx().runtime().store(), false);
    let ((children, _), _) = crate::style::with_facts(facts, || {
        crate::style::pointer_reads(|| {
            steps::state(component, &mut cxx, false, look, takes_press, begun.env.ink);
            let canvas = Canvas::new(&host, rect.min, Rect::EVERYTHING);
            let fade = steps::fade(&canvas, &begun.env, cxx.core);
            let mut lent: &RunHost<'_, '_, '_> = &host;
            host.cx().count_paint();
            let mut pui = paint_ui(&mut lent, &canvas, &begun.env, cxx.core, &*begun.style, look);
            component.paint(&mut pui, &cxx);
            let mut children = pui.children.take();
            drop(pui);
            let mut pui = paint_ui(&mut lent, &canvas, &begun.env, cxx.core, &*begun.style, look);
            component.paint_over(&mut pui, &cxx);
            children.extend(pui.children.take());
            drop(pui);
            steps::unfade(&canvas, cxx.core, fade);
            drop(canvas.finish());
            children
        })
    });
    drop(host);
    drop(cxx);
    if children != kept.shown {
        cx.rebuild();
    }
}

/// A kept node with `LOOK`: a paint fact flipped to a combination none of its kept looks covers (contract-rt 8). Steps
/// 12 and 13 run once on the node's settled `Cx`, in the current pointer state, with the facts numbered as its kept
/// looks number them, and the look joins the kept ones; nothing else of the node runs. The paint reconciles the
/// children it shows. When it shows other children than the run's, or reads a paint fact its looks did not, the node
/// runs in a later round of this frame. A shape (a collection, a container) records a look by running instead.
#[allow(clippy::too_many_arguments)]
fn record_look<C: Component>(
    component: &mut C,
    kept: &mut Kept,
    cx: &mut BuildCx<'_>,
    rect: Rect,
    begun: &Begun<C>,
    tokens: &Arc<Tokens>,
    context: Context,
    (value, mixed): (Option<Arc<ValueOf<C>>>, bool),
) {
    let node = cx.node();
    let id = kept.id;
    let interact = cx.interaction(node);
    let response = Response::new(id, rect, Some(node), interact, kept.dragging, InputFacts::default());
    let resolved = begun.resolved(id);
    let mut core =
        settled_core(&begun.env, &resolved, &mut kept.memory, (&kept.popups, &kept.parts), response, &begun.step1, RunIo::settled(context.clone()));
    place_core(&mut core, component, &begun.style, rect, &resolved, begun.env.direction.is_rtl());
    core.node = true;
    core.faded = begun.facts.faded && !resolved.enabled;
    let open = begun.facts.overlays && core.popups.any_open();
    let mut cxx = Cx { core: &mut core, style: &*begun.style, shown: value, mixed, events: Vec::new(), applied: 0, validity: Validity::Ok };
    let host = RunHost::new(cx, run_flow(id, rect.min, kept.place.room, tokens.clone(), None), context, begun.env.clone());
    host.cx().count_look();
    let at = Pointing { origin: rect.min, clip: Rect::EVERYTHING, now: interact };
    let Recorded { look, read, children, facts, now, .. } =
        record_paint(component, &mut cxx, &host, begun, (kept.sense, &kept.parts), open, &NoShape, at, &kept.facts, false);
    drop(host);
    drop(cxx);
    if children != kept.shown || facts.len() != kept.facts.len() {
        cx.rebuild();
        return;
    }
    if let Some(painted) = kept.painted.as_mut() {
        painted.add(read.facts, now, look);
    }
}

/// Steps 12 and 13, once, in the current pointer state (section 8): a value that varies by pointer state keeps its
/// value per pointer look (`Item::Looks`), which the node's paint resolves from its interaction state. The children
/// the paint shows reconcile here. The pointer facts a paint read that its values could not hold (a branch on hover,
/// arithmetic on a colour through `StyleColor::egui`) come back as `read`; the run makes them build reads.
#[allow(clippy::too_many_arguments)]
fn record_paint<C: Component>(
    component: &mut C,
    cxx: &mut Cx<'_, C>,
    host: &RunHost<'_, '_, '_>,
    begun: &Begun<C>,
    (sense, parts): (Sense, &[KeptPart]),
    open: bool,
    hooks: &dyn ShapeHooks<C>,
    at: Pointing,
    held: &[(crate::contract::PaintFact, Option<crate::style::Flags>)],
    off: bool,
) -> Recorded {
    let now = at.now;
    let takes_press = sense.takes_press() || parts.iter().any(|p| p.sense.takes_press());
    let scale = host.scale;
    let mut values = AppValues::default();
    // The label that names the control shows its press and hover as the control's own.
    let (label_hover, label_press) = cxx.core.env.field_label().map_or((false, false), |label| label.hover_of(cxx.core.id));
    // A faded component shows no hover or press (`steps::state`, its faces in `run::paint_face`): it keeps its rest
    // look alone.
    let faded = cxx.core.faded;
    let current = if faded {
        Pointer::Rest
    } else if (now.pressed || label_press) && takes_press {
        Pointer::Press
    } else if now.hovered || label_hover || label_press {
        Pointer::Hover
    } else {
        Pointer::Rest
    };
    let facts = node_facts(cxx.core.row.as_deref(), held, host.cx().runtime().store(), off);
    let (((content, overlay, children), mut read), facts) = crate::style::with_facts(facts, || {
        crate::style::pointer_reads(|| {
            steps::state(component, cxx, open, current, takes_press, begun.env.ink);
            cxx.core.paint.borrow_mut().slots = 0;
            let canvas = Canvas::new(host, at.origin, at.clip);
            let fade = steps::fade(&canvas, &begun.env, cxx.core);
            if let Some(items) = steps::surface_items(&begun.env, cxx.core, &*begun.style, scale) {
                canvas.extend(items);
            }
            steps::paint_part_layers(&canvas, &begun.env, cxx.core);
            let mut lent: &RunHost<'_, '_, '_> = host;
            host.cx().count_paint();
            let mut pui = paint_ui(&mut lent, &canvas, &begun.env, cxx.core, &*begun.style, current);
            // What lies under the shape's content (a collection's surface), then the component's paint.
            hooks.paint(component, &mut pui, cxx.core.rect);
            component.paint(&mut pui, cxx);
            let mut children = pui.children.take();
            drop(pui);
            component.content_env(cxx, &mut values);
            let mut pui = paint_ui(&mut lent, &canvas, &begun.env, cxx.core, &*begun.style, current);
            component.paint_over(&mut pui, cxx);
            children.extend(pui.children.take());
            // Where a drop of the drag over the node would land, over its content and children.
            if let Some(mark) = cxx.core.run.drop_mark.get() {
                let preview = cxx.core.run.drag_over.as_ref().map(|(data, ..)| super::drag::preview_of(data)).unwrap_or_default();
                let draw = pui.draw();
                canvas.over(|| crate::contract::ghost::record_drop_mark(&draw, &canvas, &begun.env.tokens, &cxx.core.env, mark, &preview));
            }
            drop(pui);
            steps::unfade(&canvas, cxx.core, fade);
            let (content, overlay) = canvas.finish();
            (content, overlay, children)
        })
    });
    // A look with a focus entry: the node reruns when focus or its visibility flips.
    if read.focus {
        cxx.core.read_focus_visible();
    }
    if faded {
        (read.hover, read.press, read.part) = (false, false, false);
    }
    read.press &= takes_press;
    let now = facts.iter().enumerate().fold(0u8, |now, (at, fact)| now | u8::from(fact.now) << at);
    let facts = facts.into_iter().map(|fact| (fact.fact, fact.flag)).collect();
    Recorded { look: PaintLook::new(content, overlay, takes_press), values, read, children, facts, now }
}

/// The paint facts a node's looks start recording with, each with its value now: the flags its row facts give as
/// facts (`ItemFacts::paint_flags`), then the facts its kept looks added (`held`), so a look recorded on the settled
/// `Cx` numbers them as the run did. With `off`, every one of them is off.
fn node_facts(
    row: Option<&crate::runtime::env::ItemFacts>,
    held: &[(crate::contract::PaintFact, Option<crate::style::Flags>)],
    store: &craft_ui_rt::Store,
    off: bool,
) -> Vec<crate::style::NodeFact> {
    let flags = row.map_or(&[][..], |row| &row.paint_flags[..]);
    let mut facts: Vec<crate::style::NodeFact> = flags
        .iter()
        .take(crate::style::MAX_FLAG_FACTS)
        .map(|(flag, fact)| crate::style::NodeFact { fact: fact.clone(), flag: Some(*flag), now: !off && fact.peek(store) })
        .collect();
    for (fact, _) in held.iter().skip(facts.len()) {
        facts.push(crate::style::NodeFact { fact: fact.clone(), flag: None, now: !off && fact.peek(store) });
    }
    facts
}

/// What `record_paint` recorded: the look, the app values the content takes, the pointer reads that become build
/// reads and the paint facts the look depends on (`read.facts`), the children the paint showed, the paint facts the
/// node's looks are keyed by (bit i is fact i) and their values while it recorded (`now`).
struct Recorded {
    look: PaintLook,
    values: AppValues,
    read: crate::style::PointerReads,
    children: Vec<Shown>,
    facts: Vec<(crate::contract::PaintFact, Option<crate::style::Flags>)>,
    now: u8,
}

/// Where a run records its looks: the canvas origin (the node's top left) and clip, and the pointer state of
/// the place it records for (`Interact` of its node, or of a member's row part).
#[derive(Clone, Copy)]
struct Pointing {
    origin: Pos2,
    clip: Rect,
    now: craft_ui_rt::Interact,
}

/// The response's input facts from a run's queue, and whether a drag of the node's press runs after
/// it (`dragging` before it).
fn input_facts(input: &[NodeInput], origin: Pos2, mut dragging: bool) -> (InputFacts, bool) {
    let mut facts = InputFacts::default();
    for i in input {
        match i {
            NodeInput::Pointer { gesture, pos, button, .. } => {
                facts.pointer = Some(*pos + origin.to_vec2());
                match *gesture {
                    Gesture::LongPress => facts.long_pressed = true,
                    Gesture::DragStart { .. } => {
                        facts.drag_started = true;
                        dragging = true;
                    }
                    Gesture::Drag { delta } => facts.drag_delta += delta,
                    Gesture::Up { click, clicks } => {
                        if click && *button == PointerButton::Primary {
                            facts.clicked = true;
                            facts.double_clicked |= clicks == 2;
                        }
                        facts.secondary_clicked |= click && *button == PointerButton::Secondary;
                        facts.drag_stopped |= dragging;
                        dragging = false;
                    }
                    Gesture::Cancel(_) => {
                        facts.drag_stopped |= dragging;
                        dragging = false;
                    }
                    Gesture::Down { .. } => facts.pressed |= *button == PointerButton::Primary,
                }
            }
            NodeInput::ContextClick { pos, .. } => {
                facts.pointer = Some(*pos + origin.to_vec2());
                facts.secondary_clicked = true;
            }
            NodeInput::Access(a) => {
                let click = a.action == accesskit::Action::Click && a.sub.is_none();
                facts.clicked |= click;
                facts.activated |= click;
                facts.context |= a.action == accesskit::Action::ShowContextMenu && a.sub.is_none();
            }
            NodeInput::Intent { intent: Intent::Activate, .. } => {
                facts.clicked = true;
                facts.activated = true;
            }
            NodeInput::Intent { intent: Intent::ContextMenu, .. } => facts.context = true,
            NodeInput::Focus { gained, .. } => {
                facts.gained_focus |= *gained;
                facts.lost_focus |= !*gained;
            }
            _ => {}
        }
    }
    (facts, dragging)
}

/// The press state of part `id` (0: the node's own shape) after `input`, with the node's origin at `origin`.
pub(crate) fn press_of(input: &[NodeInput], id: u64, origin: Pos2) -> PressState {
    let mut state = PressState::IDLE;
    for i in input {
        let NodeInput::Pointer { gesture, pos, part, start, mods, .. } = i else { continue };
        if *part != id {
            continue;
        }
        let at = *pos + origin.to_vec2();
        let mut start = *start;
        start.origin += origin.to_vec2();
        let phase = match *gesture {
            Gesture::Down { .. } => PressPhase::down(start),
            Gesture::LongPress => PressPhase::held(start, at),
            Gesture::DragStart { .. } => PressPhase::drag_start(start, at),
            Gesture::Drag { delta } => PressPhase::drag(start, at, drag_delta(state.phase) + delta),
            Gesture::Up { click, .. } => PressPhase::release(start, at, click),
            Gesture::Cancel(reason) => PressPhase::cancel(start, reason),
        };
        state = PressState::new(phase).mods(*mods).captured(phase.is_drag());
    }
    state
}

/// The press and hover results of the run's own shape (`rect`) and its kept parts, from its queue (the last phase on
/// each, drag moves summed): positions in the queue and the kept shapes are relative to `origin`, the node's top left;
/// the results are in window coordinates.
fn part_results(
    kept: &[KeptPart],
    sense: Sense,
    input: &[NodeInput],
    (origin, rect): (Pos2, Rect),
    hovered: bool,
    (hovered_part, pressed_part): (Option<u64>, Option<u64>),
) -> (PartResult, crate::primitives::sensing::PartResults) {
    let press_of = |id: u64| press_of(input, id, origin);
    let own = PartResult { rect, press: press_of(0), hovered, sense, ..PartResult::IDLE };
    let results = kept
        .iter()
        .map(|p| {
            let result = PartResult {
                rect: bounds(p.shape).translate(origin.to_vec2()),
                press: press_of(p.id),
                sense: p.sense,
                inactive: p.inactive,
                on_node: Some((p.id, look_now(p.id, hovered_part, pressed_part))),
                ..PartResult::IDLE
            };
            ((p.part.key, p.part.index), result)
        })
        .collect();
    (own, results)
}

/// The pointer look the part with ui-rt id `id` shows now, given its node's hovered and pressed parts.
fn look_now(id: u64, hovered: Option<u64>, pressed: Option<u64>) -> Pointer {
    craft_ui_rt::Pointed { node: Pointer::Rest, hovered, pressed, facts: 0 }.look_of(craft_ui_rt::LookOf::Part(id))
}

fn drag_delta(phase: PressPhase) -> Vec2 {
    match phase {
        PressPhase::Drag { delta, .. } => delta,
        _ => Vec2::ZERO,
    }
}

fn bounds(shape: HitShape) -> Rect {
    match shape {
        HitShape::Rect(r) | HitShape::RoundedRect(r, _) => r,
        HitShape::Circle(c, radius) => Rect::from_center_size(c, Vec2::splat(2.0 * radius)),
    }
}

/// The ui-rt part id of a declared part (re-exported for the parts step).
pub(crate) fn kept_part_id(part: PartRef) -> u64 {
    part_id(part)
}

/// Fires `command` from code (`Cx::fire`, `Ui::fire`): the board runs its handler with the lent app before the next
/// build round.
pub(crate) fn fire(board: &CommandBoard, cx: &mut BuildCx<'_>, fired: &crate::runtime::commands::Fired) -> bool {
    board.run_from(cx, fired)
}

/// The source a component's own activation fires its bound command with.
pub(crate) fn activation_source(activation: Option<Activation>) -> FireSource {
    match activation {
        Some(Activation { by_key: true, .. }) => FireSource::Key,
        _ => FireSource::Pointer,
    }
}
