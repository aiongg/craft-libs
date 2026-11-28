use std::any::Any;

use emath::{Rect, Vec2};

use crate::access::AccessCx;
use crate::build::BuildCx;
use crate::event::{Event, EventCx, Handled};
use crate::geom::Constraints;
use crate::id::NodeId;
use crate::layout::LayoutCx;
use crate::paint::PaintCx;
use crate::platform::ImePurpose;

/// One kind of node: what component authors implement (the contract bridge implements it for
/// craft's `Component`s). Hooks map to the phases: `build` creates children, `layout` sizes and
/// places them, `paint` records display lists and hit shapes, `event` handles routed input, and
/// `access` describes the node to assistive technologies. Each runs only when its phase is dirty
/// for this node.
///
/// The parent creates a fresh value on each of its builds; the node keeps the
/// newest value and its `Local` across builds.
///
/// A child whose `props_key` is unchanged and that has no dirty mark keeps its whole subtree:
/// its build, layout and paint do not run. So the key must cover every prop that build, layout
/// or paint use. Callbacks need not be in it: the node always stores the newest value.
pub trait Element: 'static {
    /// What the parent's `show` returns: events this node emitted since the parent last built.
    type Output: Default + 'static;
    /// State the node keeps across builds (cell handles, text layouts).
    type Local: 'static;

    fn props_key(&self) -> u64;
    fn init(&self, cx: &mut BuildCx<'_>) -> Self::Local;

    /// Creates the children with [`BuildCx::child`].
    fn build(&self, local: &mut Self::Local, cx: &mut BuildCx<'_>) {
        let _ = (local, cx);
    }

    /// Lays out and places every child, and returns this node's size. The default stacks the
    /// children at the origin.
    fn layout(&self, local: &mut Self::Local, cx: &mut LayoutCx<'_>, c: Constraints) -> Vec2 {
        let _ = local;
        let mut size = c.min;
        for i in 0..cx.child_count() {
            let child = cx.child_at(i);
            let s = cx.layout_child(child, c.loosen());
            cx.place_child(child, Vec2::ZERO);
            size = size.max(s);
        }
        size
    }

    /// Records this node's own display list, in its local coordinates. Children paint themselves.
    fn paint(&self, local: &Self::Local, cx: &mut PaintCx<'_>) {
        let _ = (local, cx);
    }

    /// True when the node's size depends only on its constraints, so a relayout inside it
    /// never reaches its parent. Nodes with tight constraints are boundaries anyway.
    fn relayout_boundary(&self) -> bool {
        false
    }

    /// Handles an event routed to this node (see [`crate::Event`] for which events bubble).
    /// [`Handled::Yes`] stops bubbling; a press's `Down` handled here makes this node the
    /// press's owner for its later phases.
    fn event(&self, local: &mut Self::Local, cx: &mut EventCx<'_>, ev: &Event) -> Handled {
        let _ = (local, cx, ev);
        Handled::No
    }

    /// The node's access node; `None` makes it a generic container. The runtime sets bounds
    /// (the node's rect), transform (its offset) and children. Called when the node built or
    /// resized, came into view, or asked for it; a move only patches the transform.
    fn access(&self, local: &Self::Local, cx: &mut AccessCx<'_>) -> Option<accesskit::Node> {
        let _ = (local, cx);
        None
    }

    /// Updates the node's kept access node in place after its owner asked for a patch
    /// ([`crate::BuildCx::patch_access_of`]: a collection item's place in its set moved). `node`
    /// is the node [`Element::access`] last returned, with the runtime's bounds and transform.
    /// Returns whether it changed, or `None` when the element cannot patch it, which builds it
    /// again through [`Element::access`].
    fn patch_access(&self, local: &Self::Local, node: &mut accesskit::Node) -> Option<bool> {
        let _ = (local, node);
        None
    }

    /// The node takes key focus, read from its last outputs: a press focuses it, and focus inside it
    /// falls back to it. Tab order is tree order, over the stops its owner keeps in it.
    fn focusable(&self, local: &Self::Local) -> bool {
        let _ = local;
        false
    }

    /// While focused, the node keeps its focus on a primary press that holds drafts
    /// ([`Event::PressKept`] with `holds`), whatever shape takes the press.
    fn holds_drafts(&self, local: &Self::Local) -> bool {
        let _ = local;
        false
    }

    /// While focused, the node gives its focus up on a primary press on a shape that takes no
    /// focus (no focusable node holds it): a text field commits, read-only text a press focused
    /// lets go. A node that keeps it (a button, a canvas) returns false, as does every node under a
    /// [`crate::BuildCx::keep_focus_on_empty_presses`] node.
    fn releases_focus(&self, local: &Self::Local) -> bool {
        let _ = local;
        false
    }

    /// The node a primary press on this node's shape `part` focuses in this node's place: a band row's own shape hands
    /// its presses on to its collection, which takes the focus. `None`: the press focuses the nearest stop from this
    /// node.
    fn press_focus(&self, local: &Self::Local, part: u64) -> Option<NodeId> {
        let _ = (local, part);
        None
    }

    /// A value ancestors read with [`EventCx::tag_below`] to tell which child a bubbled event
    /// came from (a row's item key). Zero is no tag.
    fn tag(&self) -> u64 {
        0
    }

    /// The node takes text input while it has focus: the runtime runs a platform IME session.
    fn text_input(&self) -> Option<ImePurpose> {
        None
    }

    /// The IME cursor rect in local coordinates, read after each layout while the node has an
    /// IME session.
    fn ime_cursor(&self, local: &Self::Local) -> Option<Rect> {
        let _ = local;
        None
    }

    /// The committed text around the caret when its revision is not `since` (the revision the
    /// session last sent; `None` at a session's start), read with the cursor while the node has an
    /// IME session. `None` when there is nothing new to send, so an unchanged text is never copied.
    fn ime_surrounding(&self, local: &Self::Local, since: Option<u64>) -> Option<crate::platform::ImeSurrounding> {
        let _ = (local, since);
        None
    }

    /// Whether the node's kept paint covers what its paint reads now: a node whose paint picks one of several kept
    /// lists by tracked values (craft's paint facts) answers false when the values in `store` (peeked, not read) pick
    /// a list it has not recorded. The runtime asks each node a write marked for paint before the frame paints; a
    /// node that answers false takes `LOOK` ([`crate::InlineState::look`]) and records that list in the frame's build.
    fn paint_holds(&self, local: &Self::Local, store: &crate::state::Store) -> bool {
        let _ = (local, store);
        true
    }

    /// Runs this inline node's content alone, without its owner's build: the node is a restart root
    /// ([`BuildCx::restartable`]) that a mark queued. `app` is the app the host lent for the frame, lent mutably (a
    /// legacy entry scope's body writes it); `state` holds the marks the node carried. Only restart roots are called.
    fn restart(&self, local: &mut Self::Local, app: &mut dyn Any, cx: &mut BuildCx<'_>, state: crate::build::InlineState) {
        let _ = (local, app, cx, state);
        unreachable!("only a restart root restarts");
    }
}

/// `component.show(cx)`: craft's call shape.
pub trait Show: Element + Sized {
    fn show(self, cx: &mut BuildCx<'_>) -> Self::Output {
        cx.child(self)
    }
}

impl<E: Element> Show for E {}

pub(crate) trait AnyElement {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn build(&mut self, cx: &mut BuildCx<'_>);
    fn layout(&mut self, cx: &mut LayoutCx<'_>, c: Constraints) -> Vec2;
    fn paint(&self, cx: &mut PaintCx<'_>);
    fn relayout_boundary(&self) -> bool;
    fn event(&mut self, cx: &mut EventCx<'_>, ev: &Event) -> Handled;
    fn access(&self, cx: &mut AccessCx<'_>) -> Option<accesskit::Node>;
    fn patch_access(&self, node: &mut accesskit::Node) -> Option<bool>;
    fn focusable(&self) -> bool;
    fn holds_drafts(&self) -> bool;
    fn releases_focus(&self) -> bool;
    fn press_focus(&self, part: u64) -> Option<NodeId>;
    fn tag(&self) -> u64;
    fn text_input(&self) -> Option<ImePurpose>;
    fn ime_cursor(&self) -> Option<Rect>;
    fn ime_surrounding(&self, since: Option<u64>) -> Option<crate::platform::ImeSurrounding>;
    fn restart(&mut self, app: &mut dyn Any, cx: &mut BuildCx<'_>, state: crate::build::InlineState);
    fn paint_holds(&self, store: &crate::state::Store) -> bool;
}

pub(crate) struct ElementBox<E: Element> {
    pub(crate) el: E,
    pub(crate) local: Option<E::Local>,
}

impl<E: Element> ElementBox<E> {
    pub(crate) fn new(el: E) -> ElementBox<E> {
        ElementBox { el, local: None }
    }
}

impl<E: Element> AnyElement for ElementBox<E> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn build(&mut self, cx: &mut BuildCx<'_>) {
        let local = match &mut self.local {
            Some(local) => local,
            None => self.local.insert(self.el.init(cx)),
        };
        self.el.build(local, cx);
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_>, c: Constraints) -> Vec2 {
        match &mut self.local {
            Some(local) => self.el.layout(local, cx, c),
            None => c.min,
        }
    }

    fn paint(&self, cx: &mut PaintCx<'_>) {
        if let Some(local) = &self.local {
            self.el.paint(local, cx);
        }
    }

    fn relayout_boundary(&self) -> bool {
        self.el.relayout_boundary()
    }

    fn event(&mut self, cx: &mut EventCx<'_>, ev: &Event) -> Handled {
        match &mut self.local {
            Some(local) => self.el.event(local, cx, ev),
            None => Handled::No,
        }
    }

    fn access(&self, cx: &mut AccessCx<'_>) -> Option<accesskit::Node> {
        self.local.as_ref().and_then(|local| self.el.access(local, cx))
    }

    fn patch_access(&self, node: &mut accesskit::Node) -> Option<bool> {
        self.local.as_ref().and_then(|local| self.el.patch_access(local, node))
    }

    fn focusable(&self) -> bool {
        self.local.as_ref().is_some_and(|local| self.el.focusable(local))
    }

    fn holds_drafts(&self) -> bool {
        self.local.as_ref().is_some_and(|local| self.el.holds_drafts(local))
    }

    fn releases_focus(&self) -> bool {
        self.local.as_ref().is_some_and(|local| self.el.releases_focus(local))
    }

    fn press_focus(&self, part: u64) -> Option<NodeId> {
        self.local.as_ref().and_then(|local| self.el.press_focus(local, part))
    }

    fn tag(&self) -> u64 {
        self.el.tag()
    }

    fn text_input(&self) -> Option<ImePurpose> {
        self.el.text_input()
    }

    fn ime_cursor(&self) -> Option<Rect> {
        self.local.as_ref().and_then(|local| self.el.ime_cursor(local))
    }

    fn ime_surrounding(&self, since: Option<u64>) -> Option<crate::platform::ImeSurrounding> {
        self.local.as_ref().and_then(|local| self.el.ime_surrounding(local, since))
    }

    fn restart(&mut self, app: &mut dyn Any, cx: &mut BuildCx<'_>, state: crate::build::InlineState) {
        let local = match &mut self.local {
            Some(local) => local,
            None => self.local.insert(self.el.init(cx)),
        };
        self.el.restart(local, app, cx, state);
    }

    fn paint_holds(&self, store: &crate::state::Store) -> bool {
        self.local.as_ref().is_none_or(|local| self.el.paint_holds(local, store))
    }
}

/// The node of an inline root ([`crate::Runtime::set_inline_root`]): its children come from the
/// host's closure in each frame that reaches it, and it stacks them at its origin.
pub(crate) struct InlineRoot;

impl Element for InlineRoot {
    type Output = ();
    type Local = ();

    fn props_key(&self) -> u64 {
        0
    }

    fn init(&self, _: &mut BuildCx<'_>) {}
}
