//! Retained instances (docs/contract-rt.md section 4): the part of a component that takes input in ui-rt's event
//! phase. A component's run creates its instance with [`CxCore::instance`] and refreshes the owned facts its input
//! handling needs; the node keeps it. An input the instance takes either changes only the instance (it asks for
//! paint or layout, or nothing) or queues an output: the owner's next build reaches the kept node and its `show()`
//! returns the output from a delivery visit, which runs the component's `delivered` hook, the apply step and the
//! activation's effects, and no measure, parts, paint or children.

use std::any::Any;
use std::cell::{RefCell, RefMut};
use std::marker::PhantomData;
use std::rc::Rc;

use craft_ui_rt::{Constraints, Element, Event, EventCx, Handled, LayoutCx, NodeId, PaintCx, Pos2, Rect, Vec2};

use super::{Activation, CxCore, NodeInput};

/// A component's retained instance: owned (`'static`) facts and the input handling that needs only them.
pub trait Instance: 'static {
    /// What a taken input hands the next `show()`.
    type Out: 'static;

    /// One resolved input. [`Took::No`] leaves it to the component's run, which takes it from the node's queue.
    fn handle(&mut self, input: &NodeInput, cx: &mut HandleCx<'_, '_, Self::Out>) -> Took;

    /// The instance shows content of its own (an editor's text and caret): the node keeps a child node, over the
    /// run's display list, whose display list [`Instance::paint`] records. [`HandleCx::repaint`] repaints that child
    /// alone. The run never draws this content.
    fn paints(&self) -> bool {
        false
    }

    /// Records the child node's display list (see [`Instance::paints`]).
    fn paint(&self, _cx: &mut InstancePaint<'_, '_>) {}

    /// Completes the node's access node as it is rebuilt: an editor reports its value, selection and text runs after
    /// an edit it made alone (see [`HandleCx::request_access`]).
    fn access(&self, _cx: &mut InstanceAccess<'_>) {}
}

/// What an instance's [`Instance::access`] writes: the node's access node as its run's report left it, and the text
/// facts that replace the run's.
pub struct InstanceAccess<'a> {
    node: &'a mut accesskit::Node,
    text: Option<(crate::runtime::access::text::TextFacts, Pos2)>,
}

impl<'a> InstanceAccess<'a> {
    pub(crate) fn new(node: &'a mut accesskit::Node) -> InstanceAccess<'a> {
        InstanceAccess { node, text: None }
    }

    /// The node's access node.
    pub fn node(&mut self) -> &mut accesskit::Node {
        self.node
    }

    /// The instance's own text facts, written in place of the ones the run reported: the value, the selection and
    /// the text-run sub-nodes. Their lines are in window coordinates, with the node at `origin`.
    pub(crate) fn text(&mut self, facts: crate::runtime::access::text::TextFacts, origin: Pos2) {
        self.text = Some((facts, origin));
    }

    /// The text facts the instance gave, and the node's origin they were placed from.
    pub(crate) fn take_text(&mut self) -> Option<(crate::runtime::access::text::TextFacts, Pos2)> {
        self.text.take()
    }
}

/// Whether an instance took an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// Taken: nothing is queued for the run, and nothing is marked that the handler did not ask for.
    Yes,
    /// Left to the component's run.
    No,
}

/// What an instance's handler reaches: the delivery it queues for the next `show()` and ui-rt's event services.
pub struct HandleCx<'h, 'e, O> {
    event: &'h mut EventCx<'e>,
    delivery: &'h mut Delivery,
    handlers: &'h super::Handlers,
    /// The node's hold on the next Escape, as its last run asked for it ([`CxCore::hold_escape`]).
    holds_escape: &'h mut bool,
    paint_node: Option<NodeId>,
    out: PhantomData<fn(O)>,
}

impl<'e, O: 'static> HandleCx<'_, 'e, O> {
    /// Queues `out` for the next `show()` of the component, which returns it without running the component.
    pub fn deliver(&mut self, out: O) {
        self.delivery.outs.push((self.delivery.inputs.len(), Box::new(out)));
        self.event.request_delivery();
    }

    /// Hands `input` itself to the delivery: an input whose result needs the component's props (a collection's pick
    /// resolves against its source). The delivery visit senses it as a run's step 8 does (`Cx::input`, the press
    /// phase, part results) and the component's `delivered` hook resolves it.
    pub fn deliver_input(&mut self, input: NodeInput) {
        self.delivery.inputs.push(input);
        self.event.request_delivery();
    }

    /// The delivery's activation: `Cx::activation`, the bound command's fire and the layer close, as a run's
    /// activation does.
    pub fn activate(&mut self, activation: Activation) {
        self.delivery.activation = Some(activation);
        self.event.request_delivery();
    }

    /// Calls the node's handler for `E` with `event` and the lent app, once this event's dispatch ends (before the
    /// next event and before any build). False when the node has no handler for `E`: the component's `show()` then
    /// takes the input as an output (`deliver`, `activate`).
    pub fn call<E: 'static>(&mut self, event: E) -> bool {
        let Some(call) = self.handlers.call(event, self.event.node()) else { return false };
        self.event.queue_call(call);
        true
    }

    /// Queues the call `make` builds from the node's handlers and its id, run with the lent app once this event's
    /// dispatch ends: an input whose result needs the app (a collection's pick reads `selected`). False when `make`
    /// builds none.
    pub(crate) fn queue_with(&mut self, make: impl FnOnce(&super::Handlers, NodeId) -> Option<craft_ui_rt::Call>) -> bool {
        let Some(call) = make(self.handlers, self.event.node()) else { return false };
        self.event.queue_call(call);
        true
    }

    /// Whether the node has a handler for `E`.
    pub fn handles<E: 'static>(&self) -> bool {
        self.handlers.has::<E>()
    }

    /// An output queued before this input is not delivered yet: an input that follows it must go the same way, so the
    /// delivery sees both in order.
    pub fn pending(&self) -> bool {
        !self.delivery.is_empty()
    }

    /// The instance's own content changed: the child node that shows it paints again (the node itself when the
    /// instance shows nothing of its own).
    pub fn repaint(&mut self) {
        match self.paint_node {
            Some(node) => self.event.request_paint_of(node),
            None => self.event.request_paint(),
        }
    }

    /// A fact the instance reports in [`Instance::access`] changed: the node's access node is rebuilt in this frame,
    /// after its paint.
    pub fn request_access(&mut self) {
        self.event.request_access();
    }

    /// The node holds the next Escape, as a run does with [`CxCore::hold_escape`]: an edit the instance made alone
    /// opened a draft that Escape reverts. The node's next run sets the hold again.
    pub fn hold_escape(&mut self) {
        *self.holds_escape = true;
    }

    /// A fact ui-rt's layout reads changed (a scroll offset kept in a cell).
    pub fn relayout(&mut self) {
        self.event.request_layout();
    }

    /// The node's rect, in window coordinates.
    pub fn rect(&self) -> Rect {
        self.event.window_rect(self.event.node()).unwrap_or(Rect::NOTHING)
    }

    /// `window` in the node's coordinates.
    pub fn to_local(&self, window: Pos2) -> Pos2 {
        self.event.to_local(window)
    }

    /// ui-rt's event services: cells, focus, drag, hit tests, forwarding, time, clipboard and IME.
    pub fn event(&mut self) -> &mut EventCx<'e> {
        self.event
    }
}

/// What an instance's [`Instance::paint`] records into: the child node's display list, in the node's coordinates.
pub struct InstancePaint<'p, 'c> {
    cx: &'p mut PaintCx<'c>,
}

impl<'c> InstancePaint<'_, 'c> {
    /// The child node's paint context.
    pub fn canvas(&mut self) -> &mut PaintCx<'c> {
        self.cx
    }

    /// The frame time. Reading it repaints the child node at every frame while its paint keeps reading it.
    pub fn time(&mut self) -> f64 {
        self.cx.time()
    }

    /// Text layout and images over the frame's engine, for content the instance places itself: at `scale`, with the
    /// window's font stack facts `fonts` and the document faces of `ctx`, as the run that refreshed the instance had
    /// them.
    pub(crate) fn services<R>(
        &mut self,
        (scale, fonts, ctx): (f32, crate::fonts::StackFacts, &crate::contract::Context),
        f: impl FnOnce(&crate::primitives::FrameServices<'_>) -> R,
    ) -> R {
        let (text, images) = self.cx.paint_services();
        f(&crate::primitives::FrameServices::new(Some(text), images, scale, fonts).with_context(ctx.clone()))
    }
}

/// What a node's instance queued for the next `show()`. Its inputs and outputs are one sequence in arrival order:
/// each output records how many of the inputs came before it, and the delivery applies them in that order.
#[derive(Default)]
pub(crate) struct Delivery {
    pub(crate) activation: Option<Activation>,
    pub(crate) outs: Vec<Delivered>,
    pub(crate) inputs: Vec<NodeInput>,
}

/// A delivered output and the number of delivered inputs that came before it.
pub(crate) type Delivered = (usize, Box<dyn Any>);

impl Delivery {
    pub(crate) fn is_empty(&self) -> bool {
        self.activation.is_none() && self.outs.is_empty() && self.inputs.is_empty()
    }
}

/// What an instance's handler writes on its node: the delivery for the next `show()`, the handlers it calls and the
/// node's hold on Escape.
pub(crate) type Queues<'a> = (&'a mut Delivery, &'a super::Handlers, &'a mut bool);

/// An instance behind its type, as the node keeps it.
pub(crate) trait AnyInstance: 'static {
    fn handle_any(
        &mut self,
        input: &NodeInput,
        event: &mut EventCx<'_>,
        queues: Queues<'_>,
        paint_node: Option<NodeId>,
    ) -> Took;
    fn paints_any(&self) -> bool;
    fn paint_any(&self, cx: &mut PaintCx<'_>);
    fn access_any(&self, cx: &mut InstanceAccess<'_>);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<I: Instance> AnyInstance for I {
    fn handle_any(
        &mut self,
        input: &NodeInput,
        event: &mut EventCx<'_>,
        (delivery, handlers, holds_escape): Queues<'_>,
        paint_node: Option<NodeId>,
    ) -> Took {
        self.handle(input, &mut HandleCx { event, delivery, handlers, holds_escape, paint_node, out: PhantomData })
    }

    fn paints_any(&self) -> bool {
        self.paints()
    }

    fn paint_any(&self, cx: &mut PaintCx<'_>) {
        self.paint(&mut InstancePaint { cx });
    }

    fn access_any(&self, cx: &mut InstanceAccess<'_>) {
        self.access(cx);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The node's instance, shared with the child node that shows its content.
pub(crate) type InstanceRef = Rc<RefCell<Box<dyn AnyInstance>>>;

/// The key of the child node that shows an instance's own content, among the node's children.
pub(crate) const INSTANCE_CHILD: &str = "instance content";

/// The child node that shows an instance's own content: it covers its node and paints what the instance records.
pub(crate) struct InstanceNode {
    pub(crate) instance: InstanceRef,
}

impl Element for InstanceNode {
    type Output = ();
    type Local = ();

    fn props_key(&self) -> u64 {
        Rc::as_ptr(&self.instance).cast::<()>() as usize as u64
    }

    fn init(&self, _: &mut craft_ui_rt::BuildCx<'_>) {}

    fn layout(&self, _: &mut (), _: &mut LayoutCx<'_>, constraints: Constraints) -> Vec2 {
        constraints.constrain(Vec2::ZERO)
    }

    fn paint(&self, _: &(), cx: &mut PaintCx<'_>) {
        self.instance.borrow().paint_any(cx);
    }

    fn event(&self, _: &mut (), _: &mut EventCx<'_>, _: &Event) -> Handled {
        Handled::No
    }
}

/// Offers `input` to the node's instance. `None` when the node has none or it left the input to the run.
pub(crate) fn offer(
    instance: Option<&InstanceRef>,
    input: &NodeInput,
    event: &mut EventCx<'_>,
    queues: Queues<'_>,
    paint_node: Option<NodeId>,
) -> Option<()> {
    let took = instance?.borrow_mut().handle_any(input, event, queues, paint_node);
    (took == Took::Yes).then_some(())
}

/// A handler call a run made, waiting for the node's handlers (`CxCore::call`).
pub(crate) type PendingCall = Box<dyn FnOnce(&super::Handlers, NodeId) -> Option<craft_ui_rt::Call>>;

/// Queues the handler calls of a run or delivery visit of the node `cx` builds, against its handlers.
pub(crate) fn queue_calls(calls: Vec<PendingCall>, handlers: &super::Handlers, cx: &mut craft_ui_rt::BuildCx<'_>) {
    let node = cx.node();
    for pending in calls {
        if let Some(call) = pending(handlers, node) {
            cx.queue_call(call);
        }
    }
}

impl CxCore<'_> {
    /// Calls the node's handler for `E` with `event` and the lent app after this build pass, before the next round:
    /// for an input the run resolved (a component without an instance, an editor's commit). Nothing happens when the
    /// node has no handler for `E`, or in a measuring run or a keep that takes no input.
    pub fn call<E: 'static>(&self, event: E) {
        if let Some(calls) = self.run.calls {
            calls.borrow_mut().push(Box::new(move |handlers, node| handlers.call(event, node)));
        }
    }

    /// The node's retained instance: created by `make` at the first call, the kept one after; an instance of another
    /// type is replaced. The run refreshes the instance's owned facts through it. A measuring run has no node: its
    /// instance goes with the run.
    pub fn instance<I: Instance>(&mut self, make: impl FnOnce() -> I) -> RefMut<'_, I> {
        let fits = self.instance.as_ref().is_some_and(|cell| cell.borrow().as_any().is::<I>());
        if !fits {
            match &self.instance {
                Some(cell) => *cell.borrow_mut() = Box::new(make()),
                None => self.instance = Some(Rc::new(RefCell::new(Box::new(make())))),
            }
        }
        let cell = self.instance.as_ref().expect("the instance was just made");
        RefMut::map(cell.borrow_mut(), |boxed| boxed.as_any_mut().downcast_mut::<I>().expect("the instance has type I"))
    }

    /// The outputs the node's instance delivered to this `show()`, oldest first; empty on a run or a keep with no
    /// delivery. Outputs of another type stay for another reader.
    pub fn delivered<I: Instance>(&mut self) -> Vec<I::Out> {
        self.delivered_in_order::<I>().into_iter().map(|(_, out)| out).collect()
    }

    /// [`CxCore::delivered`] with each output's place in the delivery: the number of the core's inputs that arrived
    /// before it.
    pub(crate) fn delivered_in_order<I: Instance>(&mut self) -> Vec<(usize, I::Out)> {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.delivered).into_iter().partition(|(_, out)| out.is::<I::Out>());
        self.delivered = rest;
        mine.into_iter().filter_map(|(after, out)| out.downcast::<I::Out>().ok().map(|out| (after, *out))).collect()
    }
}
