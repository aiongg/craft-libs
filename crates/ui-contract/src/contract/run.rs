//! The pipeline's shared pieces: where a component is placed, what the pipeline reads of a type's
//! constants, the run's `CxCore` and `PaintUi`, and the face run. The driver that runs the steps in
//! order lives in `contract/rt/run.rs` (docs/contract-rt.md section 15).

use super::cx::RunIo;
use super::steps;
use super::{Component, CxCore, Internal, PaintUi, Resolved, Show, Validity};
use crate::contract::Id;
use crate::contract::collection::CollectionResponse;
use crate::contract::rt::Pointer;
use crate::contract::rt::node::ComponentNode;
use crate::primitives::{Canvas, FaceRecord, PaintRecord, PartResult};
use crate::runtime::access::{Access, Role};
use crate::runtime::commands::ResolvedCommand;
use crate::runtime::env::Env;
use crate::runtime::memory::MemoryStage;
use crate::style::{Ink, StateSet, StyleView};
use craft_behavior::{Flow, Input, PartRef, PressState, Proposal};
use craft_ui_rt::{Rect, Sense, Vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) use crate::contract::rt::container::{measure_container, show_container, show_container_taking};
pub(crate) use crate::contract::rt::show_leaf;

/// What a shape adds to a leaf's run at the driver's steps (contract-rt 15.4, 15.5): a collection's
/// rows. Each hook defaults to the leaf's behaviour; `content` runs whenever the build reaches the
/// node (its own hooks kept or not), as a container's body does.
/// Where a shaped component's run takes place.
pub(crate) enum RunAt<'a, 'b> {
    /// In its node's build, with the handlers the node keeps.
    Node(&'a mut craft_ui_rt::BuildCx<'b>, &'a super::Handlers),
    /// In a measuring run under the node `cx` builds; the component's own node when it has one.
    Measuring(&'a mut craft_ui_rt::BuildCx<'b>, Option<craft_ui_rt::NodeId>),
}

pub(crate) trait ShapeHooks<C: Component> {
    /// The shape adds steps: its step 5 and `content` run whenever the build reaches it. Only the
    /// leaf's `NoShape` says no.
    fn shaped(&self) -> bool {
        true
    }

    /// Whether the node's body is open in this run, as a container's body sees it (`BodyCx::is_open`): a closed
    /// layer container's node in its owner's flow is not. A leaf has no body and is always open.
    fn open(&self) -> bool {
        true
    }

    /// Step 8: the sense of the node's own shape, from the component's.
    fn sense(&self, _comp: &C, own: Sense) -> Sense {
        own
    }

    /// The node watches the presses the nodes under it take (`NodeInput::DescendantPress`): a collection, for its run
    /// or, on the model, at event time for its instance.
    fn watches_presses(&self, _comp: &C) -> crate::contract::rt::node::PressWatch {
        crate::contract::rt::node::PressWatch::None
    }

    /// The key role the focused node's key stage reads, where the component's `KeyUse` does not
    /// say it all.
    fn key_role(&self, _comp: &C) -> Option<craft_behavior::KeyRole> {
        None
    }

    /// The node shows focus on its lead item, never with a ring round itself (a collection).
    fn lead_shows_focus(&self) -> bool {
        false
    }

    /// What a text field that drives this node reads of it at key time; `None` for a node that is no collection.
    fn list_keys(&self) -> Option<crate::contract::rt::focus::ListKeys> {
        None
    }

    /// Before step 4: what the shape reads from the lent app, as the node's own tracked reads in the node's build (a
    /// collection's key order on the model).
    fn begin(&mut self, _comp: &mut C, _at: RunAt<'_, '_>) {}

    /// Step 4: the shape's part of the value step (selection snapshot, scroll offset).
    fn read(&mut self, _comp: &mut C, _stage: &mut MemoryStage, _id: Id, _env: &Env) {}

    /// Step 5: what the shape's content adds to the component's measured content.
    fn pass_extent(&mut self, _comp: &mut C, _at: &Measuring<'_, '_>, _style: &C::Style, _shown: Option<Arc<crate::contract::ValueOf<C>>>) -> Vec2 {
        Vec2::ZERO
    }

    /// Step 5's size after the style's padding and floors: a collection that fills takes the room
    /// its parent gives instead of its rows' width.
    fn sized(&self, _comp: &C, size: Vec2) -> Vec2 {
        size
    }

    /// What this pass's step 5 asked of the room along the axes the node takes from its content, before the room
    /// capped it (0 along an axis the room decides alone); `None` when no step 5 ran. A restart of a collection on the
    /// model whose ask changed runs its owner, which lays it out from the new ask.
    fn asked(&self) -> Option<Vec2> {
        None
    }

    /// The node's first line from its top, for row alignment, at its measured height: a collection
    /// whose rows run along X is one line. `None` defers to the component.
    fn first_line(&self, _comp: &C, _height: f32) -> Option<f32> {
        None
    }

    /// What the shape lays out before `parts`, from the rect and the content rect: a collection's rows
    /// for `PartsCx::rect_of`.
    fn geometry(
        &mut self,
        _comp: &C,
        _cx: &crate::contract::MeasureCx<'_, C>,
        _rects: (Rect, Rect),
        _rtl: bool,
    ) -> Option<std::rc::Rc<dyn std::any::Any>> {
        None
    }

    /// Step 7, after the component's own `parts`.
    fn parts(&mut self, _comp: &mut C, _rect: Rect, _pcx: &mut crate::contract::PartsCx<'_, C>) {}

    /// Step 8, after the sense step.
    fn sensed(&mut self, _comp: &mut C, _cx: &mut super::Cx<'_, C>) {}

    /// Step 9, after the component's `update`.
    fn updated(&mut self, _comp: &mut C, _cx: &mut super::Cx<'_, C>) {}

    /// The shape's part of a delivery: after the component's `delivered`, before the apply step. In a delivery visit
    /// the settled `Cx` carries the delivered inputs (`Cx::input`, the press phase); a run takes them in its own steps.
    fn delivered(&mut self, _comp: &mut C, _cx: &mut super::Cx<'_, C>) {}

    /// Step 11, after the value step's apply. True when it wrote through the component's binding (a collection's
    /// selection), so the node keeps the key of the written value.
    fn apply(&mut self, _comp: &mut C, _cx: &mut super::Cx<'_, C>) -> bool {
        false
    }

    /// Step 13, into the node's paint before the component's own paint: what lies under the shape's
    /// content (a collection's surface).
    fn paint(&self, _comp: &C, _ui: &mut PaintUi<'_>, _rect: Rect) {}

    /// Step 16, after the component's own `access`: the shape's sub-nodes (a collection's toggle cells and section
    /// headings).
    fn access(&self, _comp: &C, _access: &mut Access) {}

    /// After `content`: the member rows' looks this run recorded, for the node's `Kept.members`.
    fn take_member_looks(&mut self) -> Vec<crate::contract::rt::items::MemberLooks> {
        Vec::new()
    }

    /// Step 13, after the paint: the shape's children, on a `Ui` over the node's build. On a kept
    /// node it gets the settled `Cx`.
    fn content(&mut self, _comp: &mut C, _ui: &mut super::Ui, _env: &Env, _cx: &mut super::Cx<'_, C>, _values: &crate::runtime::env::AppValues) {}

    /// Step 15, after the settle step.
    fn settle(&mut self, _comp: &mut C, _cx: &mut super::Cx<'_, C>) {}

    /// On a kept node, after `content`: the outputs `finish` reports on the settled `Cx`, from what the last run kept
    /// and the content this build reached (a collection's visible rows, latch and drop preview).
    fn settled(&mut self, _comp: &mut C, _cx: &mut super::Cx<'_, C>) {}

    /// After the settle step of a run, or `settled` on a kept node: what the node reported this pass, which the
    /// driver keeps on the node for a later kept visit that reaches nothing below it (`report_kept`).
    fn take_kept(&mut self) -> Option<Box<dyn std::any::Any>> {
        None
    }

    /// A kept visit that reaches nothing below the node (its content holds: `report_kept` follows): what the show
    /// hands the node beyond its handlers (a collection on the model's closures) goes to it here.
    fn keep(&mut self, _comp: &C, _cx: &mut craft_ui_rt::BuildCx<'_>, _handlers: &crate::contract::Handlers) {}

    /// A kept visit that reaches nothing below the node (its content holds: docs/contract-rt.md 15.5): no step 4, no
    /// step 5 and no `content` ran. Reports on the settled `Cx` what the node's last pass reported, `held` as
    /// `take_kept` gave it.
    fn report_kept(&mut self, _comp: &C, _cx: &mut super::Cx<'_, C>, _held: &dyn std::any::Any) {}
}

/// A leaf adds nothing to its run.
pub(crate) struct NoShape;

impl<C: Component> ShapeHooks<C> for NoShape {
    fn shaped(&self) -> bool {
        false
    }
}

/// What a shape's step 5 reads: the run's build (children measure through it), the room, the env
/// the parent places the node in and its own, its style context and resolved props.
pub(crate) struct Measuring<'a, 's> {
    /// The run's `Ui`, lent per call.
    pub ui: &'a RefCell<&'s mut (dyn super::paint_ui::UiHost + 's)>,
    /// Where the node is placed.
    pub at: ShowAt,
    /// The node's room.
    pub room: Vec2,
    /// The env the parent installed, under which the node's children are placed.
    pub place: &'a Env,
    pub env: &'a Env,
    pub scx: &'a crate::style::StyleCx<'s>,
    pub resolved: &'a Resolved<'s>,
    /// The node's memory stage (the kept node's in a measuring run, else a fresh one): motion reads
    /// such as `StyleCx::exiting` go through it (`StyleCx::owned_by`).
    pub memory: &'a MemoryStage,
}

impl Measuring<'_, '_> {
    /// Runs `f` on the run's `Ui`.
    pub(crate) fn with_ui<R>(&self, f: impl FnOnce(&mut super::Ui<'_, '_>) -> R) -> R {
        super::paint_ui::host_ui(&mut **self.ui.borrow_mut(), f)
    }
}

/// Shows a collection (15.5): its node runs the leaf steps with the item step's hooks, and its rows
/// reconcile in `content` whenever the build reaches it. The item step reads the collection's view of
/// `source` (`Collection::filtered`) itself, so the view keeps the row whose rename runs.
pub(crate) fn show_items<'r, C: crate::contract::Collection>(
    slot: &mut Option<C>,
    ui: &mut super::Ui,
    source: &dyn craft_behavior::ItemSource<C::Key>,
    item: &mut super::ItemFn<'r, C>,
) -> C::Output {
    let component = slot.take().expect("a collection is shown once");
    let mut hooks = crate::contract::items::ItemsHooks::<C>::new(source, item);
    hooks.lend(None);
    in_theme(component, ui, |component, ui, place| crate::contract::rt::run::show_shaped(component, ui, (ShowAt::Flow, place), None, &mut hooks))
}

/// Shows a collection on the model with the app the host lends (`ShowCollection::show_model`): a restart root. Its
/// node keeps the instance and the entry it was shown at (`ModelEntry`) and restarts alone on them; its owner's show
/// keeps it unrun while its model's inputs and env hold. Its output is its collection response: `finish` is not
/// called, so every show and restart leaves the instance on the node (docs/contract-rt.md 2.5).
pub(crate) fn show_model<C, A: 'static>(component: C, ui: &mut super::Ui, app: &A) -> CollectionResponse<C::Key, C::ItemEvent>
where
    C: crate::contract::Collection
        + Component<Output = CollectionResponse<<C as crate::contract::Collection>::Key, <C as crate::contract::Collection>::ItemEvent>>
        + 'static,
{
    let mut item = no_item::<C>;
    let mut hooks = crate::contract::items::ItemsHooks::<C>::new(&crate::contract::items::NoRows, &mut item);
    hooks.lend(Some(app));
    in_theme(component, ui, |component, ui, place| {
        let (env, env_key) = (Env::inherited(), ui.env.scope_key());
        crate::contract::rt::run::show_node(component, ui, (ShowAt::Flow, place), None, &mut hooks, |component, kept, state, cx, mut show, hooks| {
            if state.new {
                cx.restartable(std::any::TypeId::of::<A>());
            }
            let held = kept.collection.take().and_then(|entry| entry.into_any().downcast::<ModelEntry<C>>().ok());
            show.inputs_hold = Some(held.as_ref().is_some_and(|held| held.parts.env_key == env_key && same_model(&held.instance, &component)));
            // A reveal a restart found goes to the flow around the collection at its owner's next visit.
            if let Some(reveal) = held.as_ref().and_then(|held| held.reveal) {
                show.flow.reveal.get_or_insert(reveal);
            }
            let asked = held.and_then(|held| held.asked);
            let parts = EntryParts {
                place: show.place.clone(),
                shown_in: show.shown_in.clone(),
                common: show.common.clone(),
                room: show.room,
                tag: show.element.0,
                context: show.context.clone(),
                env,
                env_key,
            };
            let (instance, out) = crate::contract::rt::run::node_body(component, kept, state, cx, show, hooks, keep_instance::<C>);
            let asked = hooks.asked().or(asked);
            kept.collection = Some(Box::new(ModelEntry { instance, parts, output: ModelOutput::of(&out), reveal: None, asked }));
            out
        })
    })
}

/// A collection on the model builds its rows as views, never through an item fn.
fn no_item<'r, C: crate::contract::Collection>(_: &C::Key, _: &mut super::ItemCx<'_, 'r, C::Key>) -> C::Item<'r> {
    unreachable!("a collection on the model builds its rows as views, never through an item fn")
}

/// The exit of a collection on the model: the instance back for its node, and its collection response.
fn keep_instance<C: crate::contract::Collection>(component: C, mut cx: super::Cx<'_, C>) -> (C, CollectionResponse<C::Key, C::ItemEvent>) {
    (component, cx.collection_response())
}

/// Whether the model of `held` and that of `now` give the collection the same inputs: equal keys deps and row inputs.
fn same_model<C: crate::contract::Collection>(held: &C, now: &C) -> bool {
    match (held.model(), now.model()) {
        (Some(held), Some(now)) => held.same_inputs(now),
        _ => false,
    }
}

/// Shows `component` under the theme its props give, if any: a collection with a theme is shown inside a scope that
/// gives it and its rows that theme, as a container is (`rt::container::show_container`); the scope always runs its
/// content. The collection is an instance of its command scope as a container is (`Begun::enter_instance`).
fn in_theme<C: crate::contract::Collection>(
    mut component: C,
    ui: &mut super::Ui,
    show: impl FnOnce(C, &mut super::Ui, Env) -> C::Output,
) -> C::Output {
    if let Some(scope) = component.props(Internal::new()).command_scope {
        component.common_mut(Internal::new()).command_scope = Some(scope);
    }
    let theme = component.props(Internal::new()).theme.clone();
    let place = Env::of(ui);
    let Some(theme) = theme else {
        return show(component, ui, place);
    };
    use crate::contract::rt::scope::{ScopeShow, show_scope};
    let scope = crate::runtime::env::EnvScope::new().theme(theme);
    let shown = ScopeShow {
        id: crate::contract::IdSource::Auto,
        type_key: crate::contract::rt::key::type_key::<crate::runtime::env::EnvScope>(),
        memo: None,
        estimate: 0.0,
        reveal: false,
        lazy: false,
    };
    let (mut slot, mut out, mut show) = (Some(component), None, Some(show));
    let _ = show_scope(ui, shown, None, &mut |ui| {
        scope.enter(ui);
        let themed = Env::of(ui);
        let place = place.derive(|scoped| scoped.inherited_mut().tokens = themed.tokens.clone());
        if let (Some(component), Some(show)) = (slot.take(), show.take()) {
            out = Some(show(component, ui, place));
        }
    });
    out.expect("a theme scope with no out-of-view rule always runs its content")
}

/// What a collection's node on the model was shown with, besides its instance: what its restart builds from.
struct EntryParts {
    /// The env its parent placed it in (a themed collection's carries the theme's tokens).
    place: Env,
    /// The env of the cursor it was shown from.
    shown_in: Env,
    /// Its common props, the handlers taken out: the node keeps the last show's handlers.
    common: super::Common,
    room: Vec2,
    /// The node's sweep tag.
    tag: u64,
    context: super::Context,
    /// The env the body around it gave (`Env::run_in`), which a restart builds in.
    env: Option<Env>,
    /// What the scope around it handed down beyond its style inputs (`Scoped::scope_key`).
    env_key: u128,
}

/// What the owner of a collection on the model reads of its output, compared after each restart: a change runs the
/// owner (`BuildCx::rebuild_owner`), whose show then keeps the collection and takes this output from the node. The
/// input facts are left out (a kept collection's response carries none), and so are the visible positions: on the
/// model the rows are named by the order and the layout, and an insertion above the view moves every position.
#[derive(PartialEq)]
struct ModelOutput<K> {
    rect: Rect,
    dragged: bool,
    pending_drop: Option<crate::contract::collection::PendingDrop<K>>,
    menu: Option<crate::contract::collection::ContextMenuRequest<K>>,
    auto_scrolling: bool,
}

impl<K: Clone> ModelOutput<K> {
    fn of<E>(out: &CollectionResponse<K, E>) -> Self {
        ModelOutput {
            rect: out.response.rect,
            dragged: out.response.dragged(),
            pending_drop: out.pending_drop.clone(),
            menu: out.menu.clone(),
            auto_scrolling: out.auto_scrolling,
        }
    }
}

/// A collection's node on the model: its instance from the last show or restart and what it restarts from.
struct ModelEntry<C: crate::contract::Collection> {
    instance: C,
    parts: EntryParts,
    /// What the last show or restart gave its owner.
    output: ModelOutput<C::Key>,
    /// A reveal a restart found, for the flow around the collection at its owner's next visit.
    reveal: Option<craft_ui_rt::Pos2>,
    /// What its last step 5 asked of its room along the axes it takes from its content (`ShapeHooks::asked`).
    asked: Option<Vec2>,
}

impl<C> crate::contract::rt::node::RestartCollection for ModelEntry<C>
where
    C: crate::contract::Collection
        + Component<Output = CollectionResponse<<C as crate::contract::Collection>::Key, <C as crate::contract::Collection>::ItemEvent>>
        + 'static,
{
    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }

    fn restart(
        self: Box<Self>,
        kept: &mut crate::contract::rt::node::Kept,
        app: &mut dyn std::any::Any,
        cx: &mut craft_ui_rt::BuildCx<'_>,
        state: craft_ui_rt::InlineState,
    ) {
        let ModelEntry { instance, parts, output, reveal, asked } = *self;
        let app: &dyn std::any::Any = app;
        let mut item = no_item::<C>;
        let mut hooks = crate::contract::items::ItemsHooks::<C>::new(&crate::contract::items::NoRows, &mut item);
        hooks.lend(Some(app));
        // Layout moves content (a scroll) without a build: the place a build would use now is the laid-out one.
        let origin = cx.laid_out_origin().unwrap_or(output.rect.min);
        let tokens = crate::contract::rt::env::tokens(cx);
        let mut flow = crate::contract::rt::ui::Flow::new(kept.id, origin, Rect::from_min_size(origin, parts.room), 0.0, tokens);
        flow.sweep = kept.sweep;
        let size = kept.size;
        let show = crate::contract::rt::run::NodeShow {
            id: kept.id,
            key: crate::contract::rt::key::component_key(&instance, &parts.common),
            at: ShowAt::Flow,
            place: parts.place.clone(),
            room: parts.room,
            common: parts.common.clone(),
            handlers: None,
            shown_in: &parts.shown_in,
            styles: parts.context.styles().generation(),
            element: (parts.tag, instance.text_input()),
            tip: None,
            context: parts.context.clone(),
            flow: &mut flow,
            inputs_hold: Some(false),
        };
        let run = || crate::contract::rt::run::node_body(instance, kept, state, cx, show, &mut hooks, keep_instance::<C>);
        let (instance, out) = match parts.env.clone() {
            Some(env) => Env::entered(env, run),
            None => run(),
        };
        let now = ModelOutput::of(&out);
        let reveal = flow.reveal.take().or(reveal);
        // The room is the one its owner gave it last: a collection sized from its content, whose content asks for
        // another size, is laid out again by its owner.
        let ask = hooks.asked();
        if kept.size != size || now != output || reveal.is_some() || ask.is_some_and(|ask| Some(ask) != asked) {
            cx.rebuild_owner();
        }
        kept.collection = Some(Box::new(ModelEntry { instance, parts, output: now, reveal, asked: ask.or(asked) }));
    }
}

/// Where a component is placed.
#[derive(Clone, Copy)]
pub(crate) enum ShowAt {
    Flow,
    Rect(Rect),
}

/// The flags a host owns for its faces.
pub(crate) const HOST_FLAGS: crate::style::Flags = crate::style::Flags::INVALID.union(crate::style::Flags::WARN);

/// A run's `CxCore` before step 7: the resolved props, the node's memory, the response and the bound
/// command; geometry, input and focus are filled by the driver.
pub(crate) fn core_for<'a>(
    env: &'a Env,
    resolved: &'a Resolved<'a>,
    memory: &'a mut MemoryStage,
    popups: &'a crate::contract::rt::overlay::PopupStates,
    response: crate::contract::Response,
    command: Option<Arc<ResolvedCommand>>,
    run: RunIo<'a>,
) -> CxCore<'a> {
    let rect = Rect::NOTHING;
    CxCore {
        env: env.view(),
        resolved,
        id: resolved.id,
        rect,
        content_rect: rect,
        visible: rect,
        flow: Flow::new(rect, false),
        response,
        command,
        state: StateSet::default(),
        stated: false,
        parted: false,
        ink: env.ink,
        intents: Default::default(),
        memory,
        paint: RefCell::new(PaintRecord::default()),
        results: HashMap::new(),
        face_mode: false,
        active: None,
        focus: Default::default(),
        lent: Default::default(),
        activation: None,
        activation_rule: Default::default(),
        injected: None,
        keep_open: false,
        open: true,
        part_clicked: false,
        collection_selection: None,
        activated_member: None,
        press: PressState::IDLE,
        cursor: None,
        part_cursors: Vec::new(),
        captures: Default::default(),
        reveal: None,
        part_tips: Vec::new(),
        header_stops: Vec::new(),
        roving_member: false,
        press_cancel: None,
        scroll_moves: Vec::new(),
        value_parts: Default::default(),
        own_reset_parts: Default::default(),
        state_layer_parts: Default::default(),
        toggles: Vec::new(),
        reset_part: None,
        roving_arrival: None,
        roving_lead: None,
        collection_events: None,
        visible_rows: 0..0,
        header: Default::default(),
        column_requests: Vec::new(),
        gestures: Default::default(),
        texts: None,
        selections: Vec::new(),
        faded: false,
        node: false,
        fade: None,
        focus_shapes: Vec::new(),
        focus_shape: None,
        editor: None,
        editor_inputs: Vec::new(),
        text_invalid: false,
        text_unparsed: None,
        text_takes_pointer: false,
        text_read: std::cell::Cell::new(false),
        grid: crate::runtime::access::GridPlace::default(),
        escape_to_list: false,
        text_access: RefCell::new(None),
        value_text: RefCell::new(None),
        submitted: false,
        escaped: false,
        row: None,
        instance: None,
        delivered: Vec::new(),
        press_on_lead: false,
        popups,
        run,
    }
}

/// The `PaintUi` of one recorded look: content paint into `canvas` (in window coordinates, recorded
/// in the node's), the state step's ink and flags, the parts' results and the look's pointer state.
pub(crate) fn paint_ui<'a>(
    host: &'a mut (dyn crate::contract::paint_ui::UiHost + 'a),
    canvas: &'a Canvas<'a>,
    env: &'a Env,
    core: &'a CxCore<'_>,
    style: &'a dyn StyleView,
    pointer: Pointer,
) -> PaintUi<'a> {
    let focus = core.active.map(|part| (part, core.state.has(crate::style::Flags::FOCUS_VISIBLE)));
    PaintUi {
        env,
        ink: core.ink,
        data: crate::primitives::DataMode::of(&core.state),
        id: core.id,
        rect: core.rect,
        record: &core.paint,
        results: &core.results,
        active: focus.filter(|_| core.state.has(crate::style::Flags::FOCUSED)),
        // Only a composite with parts paints faces, so the others skip the look list.
        text: if core.results.is_empty() { None } else { style.texts().first().map(|text| &text.color) },
        muted: if core.results.is_empty() { None } else { style.texts().get(1).map(|text| &text.color) },
        flags: core.state.flags_unread() & HOST_FLAGS,
        enabled: core.resolved.enabled,
        size: core.resolved.size,
        selections: &core.selections,
        fade: core.fade,
        node: core.node,
        canvas,
        host_canvas: None,
        pointer,
        children: RefCell::default(),
        host,
    }
}

/// What the pipeline reads of a component type's constants.
#[derive(Clone, Copy)]
pub(crate) struct TypeFacts {
    pub name: &'static str,
    pub role: Role,
    pub alt_roles: &'static [Role],
    pub input: Input,
    pub overlays: bool,
    pub parts: bool,
    pub stops: bool,
    pub labelled_after: bool,
    pub binds_view: bool,
    /// `DISABLED` is `Faded`.
    pub faded: bool,
    /// `RULE`.
    pub rule: bool,
}

impl TypeFacts {
    pub(crate) fn of<C: Component>() -> Self {
        TypeFacts {
            name: std::any::type_name::<C>(),
            role: C::ROLE,
            alt_roles: C::ALT_ROLES,
            input: C::INPUT,
            overlays: C::OVERLAYS,
            parts: C::PARTS,
            stops: C::STOPS,
            labelled_after: C::LABELLED_AFTER,
            binds_view: C::BINDS_VIEW,
            faded: C::DISABLED == super::DisabledLook::Faded,
            rule: C::RULE,
        }
    }

    /// Whether the component's input is a text part or an editor.
    pub(crate) fn text(&self) -> bool {
        matches!(self.input, Input::Text | Input::Editor)
    }
}

/// Measures `comp` as `show` would in `ui`'s room, without a node: steps 1, 2, 4 (read only) and 5
/// (`Show::measure_in`, a composite's `MeasureCx::child` and `face`). `id` is the id the show would
/// give it (`None`: one under `ui`'s scope); `under` is the composite's resolved `enabled`, `size`
/// and inside label a child or face of it shows under. A child a measuring flow's node keeps with the
/// same component key answers from its size cache for the room, so a composite measured again with
/// unchanged inputs runs none of its children's `measure` (owner rules: a body reuses its last
/// measurement while its inputs are unchanged).
pub(crate) fn measure_under<C: Component>(
    comp: &mut C,
    ui: &mut crate::contract::Ui<'_, '_>,
    id: Option<Id>,
    proposal: Proposal,
    under: Option<&crate::contract::cx::Under>,
) -> Vec2 {
    let env = Env::of(ui);
    let env = match under {
        Some(under) => crate::contract::cx::child_env(&env, under),
        None => env,
    };
    let common = std::mem::take(comp.common_mut(Internal::new()));
    let room = ui.flow.room();
    // A component given its own id (a collection's row) measures as the node that id reconciles.
    let id = id.or(match &common.id {
        crate::contract::IdSource::Id(id) => Some(*id),
        _ => None,
    });
    // The node this show would reconcile, while it holds its key: it answers every proposal it measured since its
    // last run from its size cache, and caches what this measure finds.
    let under = ui.flow.measuring.unwrap_or_else(|| Some(ui.cx.node()));
    let kept_at = match (id, under) {
        (Some(id), Some(parent))
            if ui.cx.peek::<ComponentNode>(parent, id.value()).is_some_and(|kept| {
                crate::contract::rt::run::holds(kept.local, crate::contract::rt::key::component_key(comp, &common), kept.state)
            }) =>
        {
            Some((parent, id.value()))
        }
        _ => None,
    };
    if let Some(size) = kept_at.and_then(|(parent, key)| ui.cx.peek::<ComponentNode>(parent, key)?.local.cached(proposal, room)) {
        *comp.common_mut(Internal::new()) = common;
        return size;
    }
    let step1 = steps::env(&env, &common, steps::variants::<C>(common.variant, &env), &mut |command| ui.resolve_command(command.clone()));
    let ctx = ui.ctx.clone();
    let style = steps::style::<C>(ui.build_cx(), &ctx, &steps::style_cx(&env, &step1), comp.style_key());
    let id = id.unwrap_or_else(|| ui.id().with("measure"));
    let resolved = steps::resolved(id, &step1, &common);
    let mut stage = MemoryStage::open_peek(ui.ctx(), id);
    let value = steps::value(comp, &mut stage, id, step1.command.as_deref());
    ui.build_cx().count_measure();
    let size = {
        let host: RefCell<&mut dyn super::paint_ui::UiHost> = RefCell::new(&mut *ui);
        let input = steps::MeasureIn { env: &env, proposal, room: Some(room.x), host: &host };
        let content = comp.measure(&steps::measure_cx::<C>(&input, &style, &resolved, value.value.as_deref()));
        steps::measure(&*style, &input, content, Vec2::ZERO, &resolved)
    };
    if let Some(kept) = kept_at.and_then(|(parent, key)| ui.cx.peek::<ComponentNode>(parent, key)) {
        kept.local.cache(proposal, room, size);
    }
    *comp.common_mut(Internal::new()) = common;
    size
}

/// What a face reads of the composite that paints it.
pub(crate) struct FaceSource<'a> {
    pub id: Id,
    pub result: &'a PartResult,
    /// `Some(keyboard visible)` when the part is the active part of the focused composite.
    pub focus: Option<bool>,
    /// The text colour of the host part, which a face reads through `StyleCx::host_ink`.
    pub ink: Option<&'a crate::style::Stateful<crate::style::StyleColor>>,
    /// The muted text colour of the host part, which a face reads through `StyleCx::host_muted_ink`.
    pub muted: Option<&'a crate::style::Stateful<crate::style::StyleColor>>,
    /// The flags the host owns for its faces: whether its value is invalid or warns.
    pub flags: crate::style::Flags,
    /// Whether the host is enabled: a face of a disabled host paints with the Disabled state.
    pub enabled: bool,
    /// The host is faded (`DisabledLook::Faded`): its faces paint their enabled look inside its fade.
    pub faded: bool,
    /// The host's step 16 fills the part's sub-node from the face's record.
    pub reported: bool,
}

/// The craft `Id` of the face of `part` in composite `owner`.
fn face_id(owner: Id, part: PartRef) -> Id {
    owner.with(("face", part.key, part.index))
}

/// A face run: steps 1, 2, 4 (read only), 12 and 13 of the face component, inside the composite's
/// paint, recording into the host's canvas at the call position. It has no node, senses nothing,
/// keeps no memory and fires nothing; the pointer facts it reads are the host part's, through the
/// part's result, so they count as the host paint's reads. Returns the face's first text baseline
/// and, for a reported face, the record step 16 fills the part's sub-node from.
pub(crate) fn paint_face<C: Show>(
    ui: &mut (dyn super::paint_ui::UiHost + '_),
    env: &Env,
    host: &Canvas<'_>,
    source: &FaceSource<'_>,
    part: PartRef,
    mut face: C,
) -> (Option<f32>, Option<FaceRecord>) {
    let scale = host.pixels_per_point();
    let context = super::paint_ui::host_ui(ui, |ui| ui.ctx().clone());
    let common = std::mem::take(face.common_mut(Internal::new()));
    debug_assert!(common.tooltip.is_none(), "a face instance carries no tooltip; use `PartBuilder::tooltip`");
    let step1 = steps::env(env, &common, steps::variants::<C>(common.variant, env), &mut |_| None);
    let scx = steps::style_cx(env, &step1);
    let scx = source.ink.map_or(scx, |ink| scx.hosted(ink, source.muted));
    let style = steps::style_cached::<C>(&scx, face.style_key());
    let id = face_id(source.id, part);
    let resolved = steps::resolved(id, &step1, &common);
    let mut stage = MemoryStage::open(&context, id);
    stage.face = true;
    let value = steps::value(&mut face, &mut stage, id, step1.command.as_deref());
    let rect = source.result.rect;
    // A face of a faded host paints its enabled rest look: the host shows no hover or press.
    let part_state = steps::part_state(source.result, source.faded || (step1.enabled && source.enabled), !source.faded, source.focus);
    let response = crate::contract::Response::new(id, source.result.rect, None, Default::default(), false, Default::default());
    let popups = crate::contract::rt::overlay::PopupStates::default();
    let mut core = core_for(env, &resolved, &mut stage, &popups, response, step1.command.clone(), RunIo::settled(context));
    core.face_mode = true;
    core.faded = source.faded;
    let flow = Flow::new(rect, env.direction.is_rtl());
    core.rect = rect;
    core.content_rect = flow.inset(face.padding(rect, &style));
    core.flow = flow;
    core.visible = rect;
    let cx = super::Cx::<C> {
        core: &mut core,
        style: &style,
        shown: value.value,
        mixed: value.mixed,
        events: Vec::new(),
        applied: 0,
        validity: Validity::Ok,
    };
    // A face shows its own inputs as the state step reads them for a component.
    let flags = part_state.flags_unread() | source.flags | steps::value_flags(&face, &cx);
    let state = part_state.with_flags(flags);
    cx.core.state = state;
    cx.core.stated = true;
    cx.core.ink = steps::surface_ink(StyleView::surface(&*style), &state, env.ink);
    if let Some(items) = steps::surface_items(env, cx.core, &*style, scale) {
        host.extend(items);
    }
    let no_parts = HashMap::new();
    {
        let mut pui = paint_ui(ui, host, env, cx.core, &*style, Pointer::Rest);
        // A face of an inactive part paints its data as `draw_part` does for the host.
        pui.data = if source.result.inactive { crate::primitives::DataMode::Inactive } else { crate::primitives::DataMode::of(&state) };
        pui.results = &no_parts;
        pui.active = None;
        pui.text = None;
        pui.muted = None;
        pui.flags = crate::style::Flags::empty();
        pui.enabled = step1.enabled && source.enabled;
        pui.selections = &[];
        pui.fade = None;
        pui.node = false;
        face.paint(&mut pui, &cx);
    }
    let baseline = cx.core.paint.borrow().baseline;
    if !source.reported {
        return (baseline, None);
    }
    let name = cx.core.paint.borrow().elided.clone().unwrap_or_else(|| step1.label.as_str().to_owned());
    let mut access = Access::default();
    face.access(&mut access, &cx);
    let record = FaceRecord {
        part,
        name,
        flags,
        role: C::ROLE,
        numeric: access.numeric,
        expanded: access.expanded,
        enabled: step1.enabled,
        baseline,
        value: access.value,
        color: access.color,
    };
    (baseline, Some(record))
}
