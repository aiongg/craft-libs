use std::hash::Hash;
use std::sync::Arc;

use craft_theme::Tokens;

use crate::element::{AnyElement, Element, ElementBox};
use crate::id::{ChildKey, IdSet, NodeId, WindowId, hash_key};
use crate::layer::{Layer, LayerSpec};
use crate::runtime::{Hosted, HostedWindow, Runtime};
use crate::state::{Access, Phase, Reader, Reads, State, Store, Writes};
use crate::text::{RichText, TextEngine, TextLayout};
use crate::tree::{Dirty, Node};
use crate::window::Env;

/// The build context of one node. Children are reconciled against the node's previous children by
/// id: an explicit key inside [`BuildCx::keyed`], else the position among unkeyed siblings.
pub struct BuildCx<'a> {
    rt: &'a mut Runtime,
    node: NodeId,
    window: WindowId,
    children: Vec<NodeId>,
    layered: Vec<NodeId>,
    pos: u32,
    scope: Option<(u64, u32)>,
    /// What the build does with the children it does not reach ([`BuildCx::keep_children`],
    /// [`BuildCx::keep_unreached`]).
    leave: Leave,
    /// The build only reaches the marked nodes below this node ([`BuildCx::reaching`]).
    reach: bool,
    /// The frame's text engine, under an inline root: content built inline measures its text in
    /// the build.
    text: Option<&'a mut dyn TextEngine>,
    /// This visit runs the node's build ([`BuildCx::runs`]): its reads replace the earlier runs' reads.
    runs: bool,
    /// Inside [`BuildCx::reshow`]: a child already reconciled in this build reconciles to the same node again, and
    /// the children it had not reached are noted here.
    reshow: Option<Vec<NodeId>>,
    /// The order of the children a build that keeps its unreached children gives them ([`BuildCx::arrange_children`]).
    arranged: Option<Vec<NodeId>>,
    /// The paint slot whose reader runs in this context ([`read_slots`]): its reads are that reader's, not the node's.
    slot: Option<u64>,
}

/// What fills a paint slot of a node ([`BuildCx::read_slot`]): a 'static reader over an app the host lends, which reads
/// what the slot shows (a texture's state) and returns its items in the node's local coordinates. Its reads are its own
/// ([`Reader::PaintSlot`]): a write to one runs the reader alone with the lent app and fills the slot, so the node
/// repaints and nothing builds (Compose's draw-phase read).
#[derive(Clone)]
pub struct SlotReader {
    app: std::any::TypeId,
    read: std::rc::Rc<dyn Fn(&dyn std::any::Any, &mut BuildCx<'_>) -> crate::display::DisplayList>,
}

impl SlotReader {
    /// A reader over the app `A`; a reader over `()` runs under any lent app.
    pub fn new<A: 'static>(read: impl Fn(&A, &mut BuildCx<'_>) -> crate::display::DisplayList + 'static) -> SlotReader {
        let read = move |app: &dyn std::any::Any, cx: &mut BuildCx<'_>| {
            let unit: &dyn std::any::Any = &();
            match app.downcast_ref::<A>().or_else(|| unit.downcast_ref::<A>()) {
                Some(app) => read(app, cx),
                None => crate::display::DisplayList::default(),
            }
        };
        SlotReader { app: std::any::TypeId::of::<A>(), read: std::rc::Rc::new(read) }
    }
}

/// The observer that ran before [`BuildCx::begin_tracking`], given back by [`BuildCx::end_tracking`].
pub struct Tracking(crate::track::Previous);

/// Why an inline node is reached in its owner's build: the facts the owner decides on, before
/// running the node's hooks or keeping its outputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineState {
    /// The node was created by this call.
    pub new: bool,
    /// Its props key differs from the last build's.
    pub key_moved: bool,
    /// It carried `BUILD`: queued input or a changed read of its own.
    pub marked: bool,
    /// It carried `PATH`: a node it owns is marked, so its content must be reached.
    pub path: bool,
    /// It carried `DELIVER`: its retained instance queued an output that its `show()` returns in this build
    /// ([`crate::EventCx::request_delivery`]).
    pub deliver: bool,
    /// It carried `LOOK`: its kept paint lacks the look its paint facts show now, which it records in this build
    /// without running its hooks ([`crate::Element::paint_holds`]).
    pub look: bool,
}

/// What a build does with the node's children it does not reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    /// They go.
    Go,
    /// Every child stays as it was; the build reconciles none ([`BuildCx::keep_children`]).
    KeepAll,
    /// They stay where they were; the ones it reaches are reconciled ([`BuildCx::keep_unreached`]).
    KeepUnreached,
}

/// An inline child of the building node, found by its key ([`BuildCx::keyed_child`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyedChild {
    pub node: NodeId,
    /// It is marked, holds a delivery or lacks a look, or a node it owns is: the build must reach it.
    pub on_path: bool,
}

/// What an inline node kept, read without reconciling it ([`BuildCx::peek`]).
pub struct Peek<'p, L> {
    pub node: NodeId,
    pub local: &'p L,
    /// Its marks as they stand; `new` and `key_moved` are always false.
    pub state: InlineState,
}

impl InlineState {
    /// The node's own hooks must run: it is new, its key moved, or it is marked.
    pub fn must_run(&self) -> bool {
        self.new || self.key_moved || self.marked
    }
}

impl Reads for BuildCx<'_> {
    fn access(&mut self) -> Access<'_> {
        let reader = self.reader();
        Access { store: &mut self.rt.store, reader: Some(reader) }
    }
}

impl Writes for BuildCx<'_> {
    fn store_mut(&mut self) -> &mut Store {
        &mut self.rt.store
    }
}

impl<'a> BuildCx<'a> {
    /// Takes the frame's text engine out of the build for a scope in which code that holds no
    /// build lays text out (a component hook between draws); [`Self::return_text_engine`] puts it
    /// back. Records no read: code that used the engine records it with [`Self::text_engine`]
    /// once the engine is back. `None` outside an inline root or while lent.
    pub fn lend_text_engine(&mut self) -> Option<&'a mut dyn TextEngine> {
        self.text.take()
    }

    /// Puts back the engine [`Self::lend_text_engine`] took.
    pub fn return_text_engine(&mut self, engine: Option<&'a mut dyn TextEngine>) {
        if engine.is_some() {
            self.text = engine;
        }
    }
}

impl BuildCx<'_> {
    /// Whose reads this context's are: the node's build, or the paint slot reader running in it.
    fn reader(&self) -> Reader {
        match self.slot {
            Some(key) => Reader::PaintSlot(self.node, key),
            None => Reader::Node(self.node, Phase::Build),
        }
    }

    pub fn node(&self) -> NodeId {
        self.node
    }

    pub fn window(&self) -> WindowId {
        self.window
    }

    /// Asks the platform to change this node's window (a build that shows a title or closes the
    /// window after a prompt).
    pub fn window_command(&mut self, cmd: crate::platform::WindowCommand) {
        let window = self.window;
        self.rt.window_command(window, cmd);
    }

    /// Asks for a new window whose content the host builds inline; the driver opens it after this
    /// step and this node then gets [`crate::Event::WindowOpened`].
    pub fn open_inline_window(&mut self, spec: crate::platform::WindowSpec) {
        let node = self.node;
        self.rt.queue_inline_window(node, spec);
    }

    /// The window `key` this node hosts: a window whose content this node's build creates
    /// ([`BuildCx::window_content`]), so content borrowed from the build (a container's body) shows
    /// in it. The first ask queues the window (`spec` makes its spec); the driver opens it after
    /// this step and this node builds again. Every build of this node that wants the window asks
    /// for it again: a build that leaves it out closes it, and so does this node's removal. A
    /// window the user closed stays [`HostedWindow::Closed`] while the node keeps asking.
    pub fn hosted_window(&mut self, key: impl Hash, spec: impl FnOnce() -> crate::platform::WindowSpec) -> HostedWindow {
        let (node, key) = (self.node, hash_key(&key));
        if let Some(hosted) = self.rt.hosted.iter_mut().find(|h| h.requester == node && h.key == key) {
            hosted.asked = true;
            return hosted.state;
        }
        self.rt.hosted.push(Hosted { requester: node, key, state: HostedWindow::Opening, asked: true });
        self.rt.queue_hosted_window(node, key, spec());
        HostedWindow::Opening
    }

    /// Where the window `key` this node hosts stands, without asking for it; `None` before the
    /// first ask, or after a build that left it out.
    pub fn hosted_state(&self, key: impl Hash) -> Option<HostedWindow> {
        let (node, key) = (self.node, hash_key(&key));
        self.rt.hosted.iter().find(|h| h.requester == node && h.key == key).map(|h| h.state)
    }

    /// Builds the content of `window`, a window this node hosts ([`BuildCx::hosted_window`]),
    /// inside this build: `content` creates the window root's children as a host's `roots`
    /// closure does for an inline root. Input and marks under the window build this node again.
    /// `None` when `window` is not open as this node's hosted window.
    pub fn window_content<R>(&mut self, window: WindowId, content: impl FnOnce(&mut BuildCx<'_>) -> R) -> Option<R> {
        let node = self.node;
        if !self.rt.hosted.iter().any(|h| h.requester == node && h.state == HostedWindow::Open(window)) {
            return None;
        }
        let root = self.rt.windows.get(&window)?.app_root;
        let text = self.text.as_deref_mut().map(|t| -> &mut dyn TextEngine { t });
        build_root(self.rt, root, text, |_, cx| content(cx))
    }

    pub(crate) fn runtime_mut(&mut self) -> &mut Runtime {
        self.rt
    }

    /// The runtime, read only: the tree and the nodes' `Local`s, for a service that walks them.
    pub fn runtime(&self) -> &Runtime {
        self.rt
    }

    /// Queues `call` for the lent app ([`Runtime::queue_call`]): it runs before the next build round.
    pub fn queue_call(&mut self, call: crate::runtime::Call) {
        self.rt.queue_call(call);
    }

    /// A cell's value without recording a read: state the build looks at but does not depend on.
    pub fn peek_state<T: 'static>(&self, state: State<T>) -> &T {
        self.rt.store.peek(state)
    }

    pub fn env(&self) -> Env {
        self.rt.env_of(self.node)
    }

    pub fn tokens(&mut self) -> Arc<Tokens> {
        let tokens = self.env().tokens;
        tokens.get(self)
    }

    /// The window's scale, read in build: a scale change runs the reading node again.
    pub fn scale(&mut self) -> f32 {
        let scale = self.env().scale;
        scale.get(self)
    }

    /// The frame's text engine; `None` outside an inline root (an element's own build measures
    /// text in layout). Lending it records a read of the font stack's generation, so a stack
    /// change runs the node again.
    pub fn text_engine(&mut self) -> Option<&mut dyn TextEngine> {
        self.read_text_stack();
        self.text.as_deref_mut().map(|t| -> &mut dyn TextEngine { t })
    }

    /// Shapes `text` at the window's scale with the frame's engine; `None` outside an inline root.
    pub fn text_layout_rich(&mut self, text: &RichText) -> Option<TextLayout> {
        let scale = self.scale();
        self.read_text_stack();
        Some(self.text.as_deref_mut()?.layout_rich(text, scale))
    }

    fn read_text_stack(&mut self) {
        if self.text.is_some() {
            let stack = self.env().text_stack;
            stack.get(self);
        }
    }

    /// The text engine and the image store together, for code that lays out text and registers
    /// images while it records a paint (a component's run). Lending the engine records a read of
    /// the font stack's generation, as [`Self::text_engine`] does.
    pub fn paint_services(&mut self) -> (Option<&mut dyn TextEngine>, &mut crate::display::ImageStore) {
        self.read_text_stack();
        (self.text.as_deref_mut().map(|t| -> &mut dyn TextEngine { t }), &mut self.rt.images)
    }

    /// The images renderers upload. A component registers the pixels its display lists name (a
    /// thumbnail, an icon mask) by key; a key already there is left alone.
    pub fn images(&mut self) -> &mut crate::display::ImageStore {
        &mut self.rt.images
    }

    /// A cell owned by this node, freed when the node goes. Call it from `Element::init`.
    pub fn state<T: 'static>(&mut self, value: T) -> State<T> {
        let state = self.rt.store.create(value);
        if let Some(n) = self.rt.tree.nodes.get_mut(&self.node) {
            n.owned.push(state.slot_ref());
        }
        state
    }

    /// A cell owned by this node under `key`, created with `init` on first use and freed with the
    /// node: per-node memory that needs no id map. The same key gives the same cell in every build.
    pub fn slot<T: 'static>(&mut self, key: impl Hash, init: impl FnOnce() -> T) -> State<T> {
        let key = hash_key(&(std::any::TypeId::of::<T>(), key));
        match self.rt.tree.nodes.contains_key(&self.node) {
            true => self.keyed_slot(self.node, key, init).expect("the node is in the tree"),
            false => self.rt.store.create(init()),
        }
    }

    /// [`slot`](Self::slot) on another node of the tree: the cell `node` owns under `key`, made on first use and freed
    /// with `node`. Code that finds a node through its own id map keeps a fact there that the node's readers track
    /// (an opener's open state, written by the popup it opens). `None` when `node` is not in the tree.
    pub fn slot_of<T: 'static>(&mut self, node: NodeId, key: impl Hash, init: impl FnOnce() -> T) -> Option<State<T>> {
        let key = hash_key(&(std::any::TypeId::of::<T>(), key));
        self.keyed_slot(node, key, init)
    }

    /// The cell `node` owns under `key` ([`slot_of`](Self::slot_of)) when it was made; never makes one. A node asks
    /// this of itself for a fact only some nodes carry, so the others own no cell.
    pub fn find_slot_of<T: 'static>(&self, node: NodeId, key: impl Hash) -> Option<State<T>> {
        let key = hash_key(&(std::any::TypeId::of::<T>(), key));
        let n = self.rt.tree.nodes.get(&node)?;
        n.slots.iter().find(|(k, _)| *k == key).map(|(_, at)| State::from_slot(*at))
    }

    fn keyed_slot<T: 'static>(&mut self, node: NodeId, key: u64, init: impl FnOnce() -> T) -> Option<State<T>> {
        let n = self.rt.tree.nodes.get(&node)?;
        if let Some((_, at)) = n.slots.iter().find(|(k, _)| *k == key) {
            return Some(State::from_slot(*at));
        }
        let state = self.rt.store.create(init());
        self.rt.tree.nodes.get_mut(&node)?.slots.push((key, state.slot_ref()));
        Some(state)
    }

    /// A memo owned by this node, freed with it, evaluated now with `app` ([`Store::memo`]): a scope derives its env
    /// values from its parent's cells this way, so the nodes that read them rerun when a settle finds a new value.
    pub fn memo_cell<A: 'static, T: PartialEq + 'static>(
        &mut self,
        app: &A,
        f: impl Fn(&A, &mut crate::state::MemoCx<'_>) -> T + 'static,
    ) -> crate::state::MemoCell<T> {
        let memo = self.rt.store.memo(app, f);
        if let Some(n) = self.rt.tree.nodes.get_mut(&self.node) {
            n.owned.push(memo.state().slot_ref());
        }
        memo
    }

    /// A memo freed at the end of this build pass ([`Store::pass_memo`]): a measuring run's memo ahead of the node
    /// that will own it.
    pub fn pass_memo<A: 'static, T: PartialEq + 'static>(
        &mut self,
        app: &A,
        f: impl Fn(&A, &mut crate::state::MemoCx<'_>) -> T + 'static,
    ) -> crate::state::MemoCell<T> {
        self.rt.store.pass_memo(app, f)
    }

    /// The cell `key` names until the end of this build pass ([`Store::pass_cell`]): a measuring run's state ahead of
    /// the node that will own it, and what it hands that node's run.
    pub fn pass_cell<T: 'static>(&mut self, key: impl Hash, init: impl FnOnce() -> T) -> State<T> {
        self.rt.store.pass_cell(key, init)
    }

    /// The cell [`BuildCx::pass_cell`] made for `key` in this build pass, if it did.
    pub fn find_pass_cell<T: 'static>(&self, key: impl Hash) -> Option<State<T>> {
        self.rt.store.find_pass_cell(key)
    }

    /// Gives `cell` (a memo this node owns and reads) the closure `f` and evaluates it now with `app`; true when the
    /// value changed ([`Store::rememo`]).
    pub fn rememo<A: 'static, T: PartialEq + 'static>(
        &mut self,
        cell: crate::state::MemoCell<T>,
        app: &A,
        f: impl Fn(&A, &mut crate::state::MemoCx<'_>) -> T + 'static,
    ) -> bool {
        self.rt.store.rememo(cell, app, f)
    }

    /// A cell this node keeps under `key` while its builds ask for it (Compose's `remember` inside a keyed item): made
    /// with `init` at the first ask, the same cell at every later one, and freed at the end of a build of this node
    /// that leaves its children as it made them without asking for it, or with the node. A collection keeps a fact of
    /// each band row this way, which lives as long as the row's node does.
    pub fn keyed_state<T: 'static>(&mut self, key: impl Hash, init: impl FnOnce() -> T) -> State<T> {
        let key = hash_key(&(std::any::TypeId::of::<T>(), key));
        if let Some(cell) = self.ask_keyed(key) {
            return State::from_slot(cell.at);
        }
        let state = self.rt.store.create(init());
        self.push_keyed(key, state.slot_ref(), None);
        state
    }

    /// A cell this node keeps under `key` as [`BuildCx::keyed_state`] keeps its cell, holding `value`: an ask with
    /// another value writes it and marks its readers at once, so a reader the same build reaches next runs in it; an
    /// ask with an equal value writes nothing. A collection hands each band row the facts of its place in the order
    /// this way, written only where they changed.
    pub fn keyed_value<T: PartialEq + 'static>(&mut self, key: impl Hash, value: T) -> State<T> {
        let key = hash_key(&(std::any::TypeId::of::<T>(), key));
        if let Some(cell) = self.ask_keyed(key) {
            let state = State::from_slot(cell.at);
            if *self.rt.store.peek(state) != value {
                state.set(&mut self.rt.store, value);
                self.rt.apply_marks();
            }
            return state;
        }
        let state = self.rt.store.create(value);
        self.push_keyed(key, state.slot_ref(), None);
        state
    }

    /// A memo this node keeps under `key` while its builds ask for it, freed as [`BuildCx::keyed_state`]'s cell is
    /// (Compose's `derivedStateOf` per item): `make(&deps)` gives its closure at the first ask, and again at an ask
    /// with other `deps`, which evaluates it now with `app` and, when its value changed, marks its readers at once, so
    /// a reader the same build reaches next runs in it. An ask with equal `deps` evaluates nothing.
    pub fn keyed_memo<A: 'static, D: PartialEq + 'static, T: PartialEq + 'static, F: Fn(&A, &mut crate::state::MemoCx<'_>) -> T + 'static>(
        &mut self,
        key: impl Hash,
        app: &A,
        deps: D,
        make: impl FnOnce(&D) -> F,
    ) -> crate::state::MemoCell<T> {
        let key = hash_key(&(std::any::TypeId::of::<crate::state::MemoCell<T>>(), key));
        let node = self.node;
        if let Some(cell) = self.ask_keyed(key) {
            let memo = crate::state::MemoCell::from_slot(cell.at);
            if cell.deps.as_ref().and_then(|held| held.downcast_ref::<D>()) == Some(&deps) {
                return memo;
            }
            let f = make(&deps);
            if let Some(cell) = self.rt.tree.nodes.get_mut(&node).and_then(|n| n.keyed.iter_mut().find(|cell| cell.key == key)) {
                cell.deps = Some(Box::new(deps));
            }
            if self.rt.store.rememo_marking(memo, app, f) {
                self.rt.apply_marks();
            }
            return memo;
        }
        let memo = self.rt.store.memo(app, make(&deps));
        self.push_keyed(key, memo.state().slot_ref(), Some(Box::new(deps)));
        memo
    }

    /// The keyed cell of this node under `key`, marked as asked for in this build.
    fn ask_keyed(&mut self, key: u64) -> Option<&crate::tree::KeyedCell> {
        let cell = self.rt.tree.nodes.get_mut(&self.node)?.keyed.iter_mut().find(|cell| cell.key == key)?;
        cell.asked = true;
        Some(cell)
    }

    fn push_keyed(&mut self, key: u64, at: (u32, u32), deps: Option<Box<dyn std::any::Any>>) {
        match self.rt.tree.nodes.get_mut(&self.node) {
            Some(n) => n.keyed.push(crate::tree::KeyedCell { key, at, deps, asked: true }),
            // A node that is not in the tree keeps nothing: the cell goes at the end of the pass.
            None => self.rt.store.free_at_pass_end(at),
        }
    }

    /// Provides `value` to this node and everything it owns: [`BuildCx::provided`] and
    /// [`crate::PaintCx::provided`] on those nodes find it. The nearest provider wins. Providing
    /// again replaces the value.
    pub fn provide<T: 'static>(&mut self, value: T) {
        let ty = std::any::TypeId::of::<T>();
        if let Some(n) = self.rt.tree.nodes.get_mut(&self.node) {
            let value: std::rc::Rc<dyn std::any::Any> = std::rc::Rc::new(value);
            let first = n.provided.is_empty();
            match n.provided.iter_mut().find(|(t, _)| *t == ty) {
                Some(entry) => entry.1 = value,
                None => n.provided.push((ty, value)),
            }
            if first {
                self.rt.tree.providers_moved();
            }
        }
    }

    /// The nearest value of type `T` this node or a node above it provides.
    pub fn provided<T: Clone + 'static>(&self) -> Option<T> {
        self.rt.tree.provided::<T>(self.node)
    }

    /// The nearest value of type `T` a node above `node` provides, passing over what `node` provides
    /// itself: a request a node makes walks up through every watcher above it.
    pub fn provided_above<T: Clone + 'static>(&self, node: NodeId) -> Option<T> {
        self.rt.tree.provided_above::<T>(node)
    }

    /// Whether `node`'s inline build is running: this build happens inside it. A request for a
    /// node that is building reaches it in the run that is under way; marking it would build it
    /// again.
    pub fn is_building(&self, node: NodeId) -> bool {
        self.rt.tree.nodes.get(&node).is_some_and(|n| n.building)
    }

    /// Children created inside `f` are named by `key`, so they keep their nodes when siblings are
    /// inserted, removed or reordered.
    pub fn keyed<R>(&mut self, key: impl Hash, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.scope.replace((hash_key(&key), 0));
        let out = f(self);
        self.scope = saved;
        out
    }

    /// The child shown last in this build, for anchoring a layer child to it.
    pub fn last_child(&self) -> Option<NodeId> {
        self.children.last().copied()
    }

    /// Reconciles one child and returns what it emitted since this node last built.
    pub fn child<E: Element>(&mut self, el: E) -> E::Output {
        let id = self.next_child();
        reconcile(self.rt, id, self.node, self.node, self.window, el)
    }

    fn next_child(&mut self) -> NodeId {
        let key = match &mut self.scope {
            Some((k, i)) => {
                *i += 1;
                ChildKey::Keyed(*k, *i - 1)
            }
            None => {
                self.pos += 1;
                ChildKey::Pos(self.pos - 1)
            }
        };
        let id = self.node.child(key);
        self.push_child(id);
        id
    }

    /// Lists `id` among the children this build reached. A child reached again keeps its first place, inside
    /// [`BuildCx::reshow`]; outside it, a node that shows one child twice is a mistake.
    fn push_child(&mut self, id: NodeId) {
        if self.children.contains(&id) {
            debug_assert!(self.reshow.is_some(), "a node shows two children with one key");
            return;
        }
        if let Some(fresh) = &mut self.reshow {
            fresh.push(id);
        }
        self.children.push(id);
    }

    /// Runs `f`, which shows again children this build has shown (a node's paint recorded for a second look): each
    /// child already reconciled in this build reconciles to the same node again (a child whose props held is a keep)
    /// and keeps its first place. True when `f` reached no other child. A child `f` reaches that the build had not
    /// reached goes with its subtree: what `f` shows adds no child to the build. Unkeyed children after `f` take the
    /// places they would have had without it.
    pub fn reshow<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (R, bool) {
        let (outer, pos) = (self.reshow.replace(Vec::new()), self.pos);
        let out = f(self);
        let fresh = std::mem::replace(&mut self.reshow, outer).unwrap_or_default();
        self.pos = pos;
        for &id in &fresh {
            self.children.retain(|&child| child != id);
            self.rt.remove_subtree(id);
        }
        (out, fresh.is_empty())
    }

    /// Reconciles an inline child: a node whose content this build creates, through `f`, instead
    /// of its own `Element::build`. The node keeps `el` (its props key decides
    /// [`InlineState::key_moved`]) and its `Local`, which `f` gets with the node's facts and a
    /// context for the node's own children. Its `BUILD` and `PATH` marks are cleared before `f`
    /// runs. Children `f` does not reach go, unless `f` calls [`BuildCx::keep_children`].
    ///
    /// Nothing is marked for layout, paint or access: `f` calls [`BuildCx::mark_changed`] or
    /// [`BuildCx::request_layout`] for what changed, so a kept node costs no phase work.
    pub fn inline<E: Element, R>(&mut self, el: E, f: impl FnOnce(&mut E::Local, InlineState, &mut BuildCx<'_>) -> R) -> R {
        let id = self.next_child();
        let node = self.node;
        self.inline_at(id, node, false, el, f)
    }

    /// Reconciles an inline child on `layer` of this node's window, placed by `spec`: a popup,
    /// menu, tooltip, toast, dialog or drag preview whose content this build creates, as
    /// [`BuildCx::inline`] does for a child in place. It is this node's for build and output (it
    /// goes when a build of this node leaves it out, or this node goes) and lies on the layer for
    /// layout, paint and input, above everything on the layers below. `key` names it among this
    /// node's children on that layer.
    pub fn inline_layer<E: Element, R>(
        &mut self,
        layer: Layer,
        key: impl Hash,
        spec: LayerSpec,
        el: E,
        f: impl FnOnce(&mut E::Local, InlineState, &mut BuildCx<'_>) -> R,
    ) -> R {
        let id = self.node.child(ChildKey::Layer(layer.index(), hash_key(&key)));
        if self.layered.contains(&id) {
            debug_assert!(self.reshow.is_some(), "a node shows two layer children with one key");
        } else {
            self.layered.push(id);
        }
        let Some(w) = self.rt.windows.get_mut(&self.window) else {
            return f(&mut el.init(self), InlineState::default(), self);
        };
        let parent = w.layer(layer);
        if w.layered.insert(id, spec) != Some(spec) {
            w.relayout = true;
        }
        // Listed before it builds, so what it puts on the same layer lies above it.
        self.list_on_layer(parent, id);
        self.inline_at(id, parent, true, el, f)
    }

    fn inline_at<E: Element, R>(
        &mut self,
        id: NodeId,
        parent: NodeId,
        on_layer: bool,
        el: E,
        f: impl FnOnce(&mut E::Local, InlineState, &mut BuildCx<'_>) -> R,
    ) -> R {
        let (owner, window) = (self.node, self.window);
        let props_key = el.props_key();
        let mut state = InlineState::default();
        let reused = match self.rt.tree.nodes.get_mut(&id) {
            Some(node) if node.inline && node.parent == Some(parent) && node.owner == Some(owner) => {
                let mut boxed = node.element.take();
                match boxed.as_mut().and_then(|b| b.as_any_mut().downcast_mut::<ElementBox<E>>()) {
                    Some(slot) => {
                        slot.el = el;
                        state.key_moved = node.props_key != props_key;
                        node.props_key = props_key;
                        Ok(boxed)
                    }
                    None => {
                        node.element = boxed;
                        Err(el)
                    }
                }
            }
            _ => Err(el),
        };
        let mut boxed: Box<dyn AnyElement> = match reused {
            Ok(Some(boxed)) => boxed,
            Ok(None) => unreachable!("a reused node holds its element"),
            Err(el) => {
                if self.rt.tree.nodes.contains_key(&id) {
                    self.rt.remove_subtree(id);
                    if on_layer {
                        self.list_on_layer(parent, id);
                    }
                }
                let depth = self.rt.tree.depth(owner) + 1;
                let mut node = Node::new(Some(parent), Some(owner), window, depth, None, props_key);
                node.inline = true;
                // The runtime places layer children itself, so their size never reaches the layer.
                node.boundary |= on_layer;
                self.rt.tree.nodes.insert(id, node);
                self.rt.access_dirty(id);
                state.new = true;
                Box::new(ElementBox::new(el))
            }
        };
        self.rt.counters.reached += 1;
        let Some(node) = self.rt.tree.nodes.get_mut(&id) else { unreachable!("the node was just reconciled") };
        state.marked = node.dirty.has(Dirty::BUILD);
        state.path = node.dirty.has(Dirty::PATH);
        state.deliver = node.dirty.has(Dirty::DELIVER);
        state.look = node.dirty.has(Dirty::LOOK);
        node.dirty.remove(Dirty::BUILD);
        node.dirty.remove(Dirty::PATH);
        node.dirty.remove(Dirty::DELIVER);
        node.dirty.remove(Dirty::LOOK);
        let old = std::mem::take(&mut node.children);
        let old_layered = std::mem::take(&mut node.layered);
        let text = self.text.as_deref_mut().map(|t| -> &mut dyn TextEngine { t });
        let reach = self.reach && !state.must_run();
        let mut cx = BuildCx {
            rt: &mut *self.rt,
            node: id,
            window,
            children: Vec::new(),
            layered: Vec::new(),
            pos: 0,
            scope: None,
            leave: Leave::Go,
            reach,
            text,
            runs: false,
            reshow: None,
            arranged: None,
            slot: None,
            slot: None,
        };
        let slot = boxed.as_any_mut().downcast_mut::<ElementBox<E>>().expect("the element's type was checked");
        let local = match &mut slot.local {
            Some(local) => local,
            None => slot.local.insert(slot.el.init(&mut cx)),
        };
        cx.rt.tree.nodes.get_mut(&id).expect("the node was just reconciled").building = true;
        let since = cx.rt.store.begin_run();
        let out = f(local, state, &mut cx);
        let BuildCx { children, layered, leave, runs, arranged, .. } = cx;
        if runs {
            self.rt.store.end_run(Reader::Node(id, Phase::Build), since);
        }
        finish_children(self.rt, id, (old, old_layered), (children, layered), (leave, arranged));
        if !self.rt.hosted.is_empty() {
            self.rt.settle_hosted(id, leave != Leave::Go);
        }
        if let Some(node) = self.rt.tree.nodes.get_mut(&id) {
            node.building = false;
            node.element = Some(boxed);
        }
        out
    }

    /// The inline child of `parent` that `keyed(key, |cx| cx.inline(el, ..))` reconciles, when it
    /// exists with an element of type `E`: its `Local` and marks, left as they are. A measuring run
    /// asks a kept child for its size this way, so it reaches and changes no node.
    pub fn peek<E: Element>(&self, parent: NodeId, key: impl Hash) -> Option<Peek<'_, E::Local>> {
        let id = parent.child(ChildKey::Keyed(hash_key(&key), 0));
        let node = self.rt.tree.nodes.get(&id)?;
        if !node.inline || node.parent != Some(parent) {
            return None;
        }
        let local = node.element.as_ref()?.as_any().downcast_ref::<ElementBox<E>>()?.local.as_ref()?;
        let state = InlineState {
            new: false,
            key_moved: false,
            marked: node.dirty.has(Dirty::BUILD),
            path: node.dirty.has(Dirty::PATH),
            deliver: node.dirty.has(Dirty::DELIVER),
            look: node.dirty.has(Dirty::LOOK),
        };
        Some(Peek { node: id, local, state })
    }

    /// The `Local` of the inline child of `parent` that `keyed(key, |cx| cx.inline(el, ..))` reconciles, when it exists
    /// with an element of type `E`, to change without reconciling it: a node that keeps the child
    /// ([`BuildCx::keep_keyed`]) updates what the child keeps for its owner's build. Its marks are left as they are.
    pub fn peek_mut<E: Element>(&mut self, parent: NodeId, key: impl Hash) -> Option<&mut E::Local> {
        let id = parent.child(ChildKey::Keyed(hash_key(&key), 0));
        let node = self.rt.tree.nodes.get_mut(&id)?;
        if !node.inline || node.parent != Some(parent) {
            return None;
        }
        node.element.as_mut()?.as_any_mut().downcast_mut::<ElementBox<E>>()?.local.as_mut()
    }

    /// The inline child of this node that `keyed(key, |cx| cx.inline(..))` reconciles, and whether it is on the path
    /// of this build: marked itself (`BUILD`) or owning a marked node (`PATH`). A build that only reaches the marked
    /// nodes below ([`BuildCx::reaching`]) reaches the children on its path and keeps the others
    /// ([`BuildCx::keep_unreached`]). `None` when no such child exists.
    pub fn keyed_child(&self, key: impl Hash) -> Option<KeyedChild> {
        let id = self.node.child(ChildKey::Keyed(hash_key(&key), 0));
        let node = self.rt.tree.nodes.get(&id).filter(|node| node.inline && node.parent == Some(self.node))?;
        Some(KeyedChild {
            node: id,
            on_path: node.dirty.has(Dirty::BUILD) || node.dirty.has(Dirty::PATH) || node.dirty.has(Dirty::DELIVER) || node.dirty.has(Dirty::LOOK),
        })
    }

    /// Keeps the inline child of this node that `keyed(key, |cx| cx.inline(..))` reconciles, as it is and without
    /// reaching it, where that call would place it among this build's children: a collection keeps a row whose inputs
    /// held while it reconciles the others. Returns false, and keeps nothing, when no such child exists.
    pub fn keep_keyed(&mut self, key: impl Hash) -> bool {
        let id = self.node.child(ChildKey::Keyed(hash_key(&key), 0));
        let kept = self.rt.tree.nodes.get(&id).is_some_and(|node| node.inline && node.parent == Some(self.node));
        if kept {
            self.rt.counters.reached += 1;
            self.push_child(id);
        }
        kept
    }

    /// Drops the inline child of this node that `keyed(key, |cx| cx.inline(..))` reconciles, with everything under it,
    /// in a build that keeps the children it does not reach ([`BuildCx::keep_unreached`]): a collection drops the row
    /// of a key that left its band and keeps the others unreached. Returns false when no such child exists.
    pub fn drop_keyed_child(&mut self, key: impl Hash) -> bool {
        let id = self.node.child(ChildKey::Keyed(hash_key(&key), 0));
        self.drop_child(id)
    }

    /// Drops the inline child `node` of this node, with everything under it, in a build that keeps the children it
    /// does not reach and has not reached `node`: what an earlier build showed and this one no longer shows (a
    /// collection's rename editor once the rename ended). Returns false when `node` is no such child.
    pub fn drop_child(&mut self, node: NodeId) -> bool {
        let owned = self.rt.tree.nodes.get(&node).is_some_and(|n| n.inline && n.parent == Some(self.node)) && !self.children.contains(&node);
        if owned {
            self.rt.remove_subtree(node);
        }
        owned
    }

    /// Frees the cell this node keeps under `key` for values of type `T` ([`BuildCx::keyed_state`],
    /// [`BuildCx::keyed_value`]; `T` is `MemoCell<V>` for a [`BuildCx::keyed_memo`]) now. A build that keeps its
    /// unreached children keeps the cells it does not ask for: the collection frees a leaving row's cells this way.
    pub fn drop_keyed<T: 'static>(&mut self, key: impl Hash) {
        let key = hash_key(&(std::any::TypeId::of::<T>(), key));
        let Some(node) = self.rt.tree.nodes.get_mut(&self.node) else { return };
        if let Some(at) = node.keyed.iter().position(|cell| cell.key == key) {
            let cell = node.keyed.swap_remove(at);
            self.rt.store.free_slot(cell.at.0, cell.at.1);
        }
    }

    /// The inline child of this node on `layer` that `inline_layer(layer, key, ..)` reconciles, when
    /// it exists with an element of type `E`: its `Local` and marks, left as they are. An owner
    /// reads a layer child's dismissal this way before deciding to show it again.
    pub fn peek_layer<E: Element>(&self, layer: Layer, key: impl Hash) -> Option<Peek<'_, E::Local>> {
        let id = self.node.child(ChildKey::Layer(layer.index(), hash_key(&key)));
        let node = self.rt.tree.nodes.get(&id)?;
        if !node.inline || node.owner != Some(self.node) {
            return None;
        }
        let local = node.element.as_ref()?.as_any().downcast_ref::<ElementBox<E>>()?.local.as_ref()?;
        let state = InlineState {
            new: false,
            key_moved: false,
            marked: node.dirty.has(Dirty::BUILD),
            path: node.dirty.has(Dirty::PATH),
            deliver: node.dirty.has(Dirty::DELIVER),
            look: node.dirty.has(Dirty::LOOK),
        };
        Some(Peek { node: id, local, state })
    }

    /// The frame time, read without recording a read: a build that schedules itself with
    /// [`BuildCx::request_build_at`] reads the clock this way.
    pub fn now(&self) -> f64 {
        self.rt.time
    }

    /// This node builds again at frame time `at`. A node keeps its earliest pending build wake, so
    /// one deadline never pushes back another (a timeout and a dwell of one node); a wake no longer
    /// needed costs one build, which asks again for what it still waits on. `None` asks for nothing.
    pub fn request_build_at(&mut self, at: Option<f64>) {
        let node = self.node;
        match (self.slot, at) {
            // A paint slot's reader reads again then, and its node does not build.
            (Some(key), Some(at)) => match self.rt.slot_wakes.iter_mut().find(|(n, k, _)| (*n, *k) == (node, key)) {
                Some((_, _, was)) => *was = was.min(at),
                None => self.rt.slot_wakes.push((node, key, at)),
            },
            (Some(_), None) => {}
            (None, _) => self.rt.set_build_wake(node, at),
        }
    }

    /// This node gets [`crate::Event::Hover`] when the pointer enters or leaves it or a node under
    /// it (a tooltip's owner times its delay from it), and [`crate::Event::HoverPart`] when the
    /// pointer moves to another of its parts meanwhile.
    pub fn hover_events(&mut self, on: bool) {
        if let Some(n) = self.rt.tree.nodes.get_mut(&self.node) {
            n.hover_events = on;
        }
    }

    /// While this node or a node under it holds the focus, a primary press no shape takes, or one on
    /// a shape that takes no focus, leaves the focus where it is (a trapping scope, a document
    /// canvas); elsewhere the first gives the focus up, and the second gives up the focus of a node
    /// that releases it ([`crate::Element::releases_focus`]).
    pub fn keep_focus_on_empty_presses(&mut self, on: bool) {
        if let Some(n) = self.rt.tree.nodes.get_mut(&self.node) {
            n.keeps_focus = on;
        }
    }

    /// A node under this one that gives its focus up on a press (a text field committing) hands it
    /// to this node, the nearest such above it, instead of to none: a pane, whose keys keep working
    /// after the click.
    pub fn take_released_focus(&mut self, on: bool) {
        if let Some(n) = self.rt.tree.nodes.get_mut(&self.node) {
            n.takes_released_focus = on;
        }
    }

    /// `node` builds in a later build round of this frame: a request addressed to it by id (a
    /// collection asked to start a rename) or a runtime-wide edit (a cancel of every running gesture)
    /// reached this build.
    pub fn request_build_of(&mut self, node: NodeId) {
        self.rt.tree.mark_build(node);
    }

    /// This visit runs the node's build, not a keep: the reads it makes in this visit replace the ones earlier runs
    /// made, so a cell it no longer reads no longer reruns it. A visit that does not call it (a kept visit) adds its
    /// reads to the earlier ones. A plain element's build and an inline root's content always run.
    pub fn runs(&mut self) {
        self.runs = true;
    }

    /// App model (`Tracked`) reads from now on are this node's build reads, until [`BuildCx::end_tracking`]: a scope
    /// whose reads belong to its node opens it where its build starts.
    pub fn begin_tracking(&mut self) -> Tracking {
        let reader = self.reader();
        Tracking(crate::track::observe(Some(reader), self.rt.store.log()))
    }

    /// Ends [`BuildCx::begin_tracking`]: the reads and writes logged so far are applied in their order, and a write
    /// marks at once the nodes that read the value before it, in this frame or an earlier one.
    pub fn end_tracking(&mut self, tracking: Tracking) {
        crate::track::restore(tracking.0);
        self.rt.store.drain();
        self.rt.apply_marks();
    }

    /// This inline node runs again in a later build round of this frame: what its build decided
    /// from turned out stale (a reused measurement its content no longer matches).
    pub fn rebuild(&mut self) {
        let node = self.node;
        self.rt.tree.mark_build(node);
    }

    /// The build leaves this node's children and layer children as they were: an inline node whose
    /// content is kept. Call it before reconciling any child.
    pub fn keep_children(&mut self) {
        debug_assert!(self.children.is_empty() && self.layered.is_empty(), "keep_children after reconciling a child");
        self.leave = Leave::KeepAll;
    }

    /// The build keeps the children and layer children it does not reach, where they were, and reconciles the ones
    /// it reaches: a node that reaches only the children on its path ([`BuildCx::keyed_child`]). A kept child
    /// that is still on the path when the build ends (a marked node the build did not reach) makes this node build
    /// again in a later round of the frame.
    pub fn keep_unreached(&mut self) {
        self.leave = Leave::KeepUnreached;
    }

    /// In a build that keeps its unreached children ([`BuildCx::keep_unreached`]), puts the children `order` names
    /// first, in that order, reached or kept; the others follow as they were. A collection's content node keeps its
    /// rows unreached and lists them in display order, the order the access tree reads them in.
    pub fn arrange_children(&mut self, order: Vec<NodeId>) {
        self.arranged = Some(order);
    }

    /// Whether this build only reaches the marked nodes below this node: an owner up the tree runs again although
    /// nothing it reads changed and its key and place held (a memo scope reached through `PATH`,
    /// [`BuildCx::reach_only`]), and neither this node nor any owner between them is new, moved or marked. What the
    /// node builds from its owner's inputs is then what its last build had, so a node reached this way may keep
    /// every child that is not on the path ([`BuildCx::keyed_child`]).
    pub fn reaching(&self) -> bool {
        self.reach
    }

    /// Declares that this build only reaches the marked nodes below this node: it runs again only because a node
    /// under it is marked (`PATH`), while nothing it read changed and its key and place held. The inline children
    /// it reconciles that are neither new, moved nor marked build with [`BuildCx::reaching`] true.
    pub fn reach_only(&mut self) {
        self.reach = true;
    }

    /// This inline node restarts alone: a mark under it or on it queues the node itself instead of its owners, and the
    /// build pass runs its content through [`Element::restart`] with the app the host lends, of type `app` (`()`:
    /// whatever app is lent). Its owner's build reaches it only when the owner runs for its own reasons.
    pub fn restartable(&mut self, app: std::any::TypeId) {
        if let Some(node) = self.rt.tree.nodes.get_mut(&self.node) {
            node.restart = Some(app);
        }
    }

    /// The type of the app the host lends for this frame (`()` when it lends none).
    pub fn lent_type(&self) -> std::any::TypeId {
        self.rt.lent
    }

    /// The node that placed this one runs in the next build round: a restart root's content changed the size it
    /// takes, which its owner lays out.
    pub fn rebuild_owner(&mut self) {
        if let Some(owner) = self.rt.tree.owner(self.node) {
            self.rt.tree.mark_build(owner);
        }
    }

    /// The window position of this node from the last layout, `None` before its first.
    pub fn laid_out_origin(&self) -> Option<emath::Pos2> {
        let node = self.rt.tree.nodes.get(&self.node)?;
        node.constraints.map(|_| crate::hit::window_origin(&self.rt.tree, self.node).to_pos2())
    }

    /// Whether this node's window sends an access tree. A node builds its access node only then;
    /// turning the tree on rebuilds every node of the window once.
    pub fn access_enabled(&self) -> bool {
        self.rt.access_enabled(self.window)
    }

    /// `node`'s access node is rebuilt in this frame (a relation of it named a node that exists now).
    pub fn request_access_of(&mut self, node: NodeId) {
        self.rt.access_dirty(node);
    }

    /// `node`'s element patches its kept access node in this frame ([`crate::Element::patch_access`]):
    /// a fact its access node shows changed outside its run (its place in its set), and nothing runs.
    pub fn patch_access_of(&mut self, node: NodeId) {
        self.rt.access_patch(node);
    }

    /// Starts a drag session from this node's open press, as `EventCx::start_drag` does from an
    /// event: for a build that decided to drag (a run's `update` asking for it). Returns false (and
    /// starts nothing) when no press of the node's window runs or a drag already runs.
    pub fn start_drag(&mut self, start: crate::DragStart) -> bool {
        let node = self.node;
        self.rt.start_drag(node, start)
    }

    /// Ends the composition of `node`'s IME session ([`crate::ImeRequest::Reset`]): its editor
    /// refused an input method edit, or ended the composition itself, so the platform's view of the
    /// text is stale. Late events of the composition are dropped. Nothing happens when the
    /// window's session is not `node`'s. `node` is this node or the component a body reports for.
    pub fn interrupt_ime(&mut self, node: NodeId) {
        self.rt.interrupt_ime(node);
    }

    /// Puts `text` on the platform's clipboard for this node's window (a selection's Copy).
    pub fn set_clipboard(&mut self, text: impl Into<String>) {
        let window = self.window;
        self.rt.clipboard.push((window, crate::input::ClipboardRequest::Set(text.into())));
    }

    /// Asks the platform for the clipboard's text; it arrives as [`crate::Event::Paste`] at the
    /// focused node of this node's window (an editor's Paste).
    pub fn request_paste(&mut self) {
        let window = self.window;
        self.rt.clipboard.push((window, crate::input::ClipboardRequest::Read));
    }

    /// Ends `window`'s open press as the host did (`PressCancel::Host`): its owner gets the cancel.
    pub fn cancel_press(&mut self, reason: craft_behavior::PressCancel) {
        let window = self.window;
        self.rt.cancel_press(window, reason);
    }

    /// Announces `text` to assistive technology in this node's window: the texts of one frame
    /// become one live status node. The same text made twice in a frame is kept once; nothing
    /// is kept while the access tree is off.
    pub fn announce(&mut self, text: impl Into<String>, politeness: crate::access::Politeness) {
        let window = self.window;
        if let Some(w) = self.rt.windows.get_mut(&window).filter(|w| w.access.enabled) {
            w.access.announcer.announce(text.into(), politeness);
        }
    }

    /// This node paints differently from what its paint recorded (a focus ring it draws moved) and nothing else
    /// changed: it paints again in this frame.
    pub fn request_paint(&mut self) {
        let node = self.node;
        self.rt.tree.mark_paint(node);
    }

    /// This node's outputs changed: its layout, paint and access node run in this frame.
    pub fn mark_changed(&mut self) {
        let node = self.node;
        self.rt.access_dirty(node);
        self.rt.tree.mark_layout(node);
        self.rt.tree.mark_paint(node);
    }

    /// Puts `list` (in `node`'s local coordinates) in `node`'s paint slot `key` in place of what it held, and
    /// repaints `node`: its paint replays the lists it recorded with the slot's new items in place, and nothing
    /// builds. A slot the node's lists no longer reserve drops its items at that paint.
    pub fn fill_slot(&mut self, node: NodeId, key: u64, list: crate::display::DisplayList) {
        let Some(n) = self.rt.tree.nodes.get_mut(&node) else { return };
        let list = std::sync::Arc::new(list);
        match n.slot_lists.iter_mut().find(|(k, _)| *k == key) {
            Some((_, kept)) => *kept = list,
            None => n.slot_lists.push((key, list)),
        }
        self.rt.tree.mark_paint(node);
    }

    /// `reader` fills `node`'s paint slot `key` from now on, in place of the one it had: it runs before the next build
    /// round with the lent app and fills the slot, and again whenever something it read changes. It stays while the
    /// node's display lists reserve the slot.
    pub fn read_slot(&mut self, node: NodeId, key: u64, reader: SlotReader) {
        let Some(n) = self.rt.tree.nodes.get_mut(&node) else { return };
        match n.slot_readers.iter_mut().find(|(k, _)| *k == key) {
            Some((_, kept)) => *kept = reader,
            None => n.slot_readers.push((key, reader)),
        }
        if !self.rt.store.slot_reads.contains(&(node, key)) {
            self.rt.store.slot_reads.push((node, key));
        }
    }

    /// This node's layout runs in this frame (its children moved).
    pub fn request_layout(&mut self) {
        let node = self.node;
        self.rt.tree.mark_layout(node);
    }

    /// Counts a run of a contract component's hooks in the frame's report.
    pub fn count_run(&mut self) {
        self.rt.counters.runs += 1;
    }

    /// Counts a run of a contract component's `paint` hook in the frame's report.
    pub fn count_paint(&mut self) {
        self.rt.counters.paints += 1;
    }

    /// Counts a run of a contract component's `measure` hook in the frame's report.
    pub fn count_measure(&mut self) {
        self.rt.counters.measures += 1;
    }

    /// Counts an access node a contract run built in the frame's report.
    pub fn count_access_build(&mut self) {
        self.rt.counters.access_builds += 1;
    }

    /// Counts a look a contract component recorded alone, without a run ([`crate::Element::paint_holds`]).
    pub fn count_look(&mut self) {
        self.rt.counters.looks += 1;
    }

    /// Counts a contract component that held its outputs, or a band row its collection kept unbuilt.
    pub fn count_kept(&mut self) {
        self.rt.counters.kept += 1;
    }

    /// Counts a band row a collection's placement visited.
    pub fn count_band_row(&mut self) {
        self.rt.counters.band_rows += 1;
    }

    /// Counts a call of a collection's item fn.
    pub fn count_item_fn(&mut self) {
        self.rt.counters.item_fns += 1;
    }

    /// Counts a run of a scope's closure in the frame's report.
    pub fn count_scope(&mut self) {
        self.rt.counters.scopes += 1;
    }

    /// For the layer child being built: what its modal block lets through ([`crate::ModalReach`]),
    /// as its content decided in this build. Its owner's next show of it keeps it in the spec.
    pub fn set_layer_reach(&mut self, reach: Option<crate::ModalReach>) {
        let node = self.node;
        self.set_layer_reach_of(node, reach);
    }

    /// [`set_layer_reach`](Self::set_layer_reach) for the layer child `node` of this node's window, from another
    /// node's build: a canvas's host passed its running tool's gestures, which the modal over it lets through at once.
    pub fn set_layer_reach_of(&mut self, node: NodeId, reach: Option<crate::ModalReach>) {
        if let Some(spec) = self.rt.windows.get_mut(&self.window).and_then(|w| w.layered.get_mut(&node)) {
            spec.reach = reach;
        }
    }

    /// Shows `el` on `layer` of this node's window, placed by `spec`, above everything on the
    /// layers below. It is this node's child for build and output: it stays while this node shows
    /// it in each build and goes when a build leaves it out or this node goes. Keys name it among
    /// this node's children on the same layer.
    pub fn layer<E: Element>(&mut self, layer: Layer, key: impl Hash, spec: LayerSpec, el: E) -> E::Output {
        let id = self.node.child(ChildKey::Layer(layer.index(), hash_key(&key)));
        if self.layered.contains(&id) {
            debug_assert!(false, "a node shows two layer children with one key");
            return E::Output::default();
        }
        self.layered.push(id);
        let Some(w) = self.rt.windows.get_mut(&self.window) else {
            return E::Output::default();
        };
        let parent = w.layer(layer);
        if w.layered.insert(id, spec) != Some(spec) {
            w.relayout = true;
        }
        // Listed before it builds, so what it puts on the same layer lies above it.
        self.list_on_layer(parent, id);
        let out = reconcile(self.rt, id, parent, self.node, self.window, el);
        self.list_on_layer(parent, id);
        out
    }

    /// Brings the layer child `node`, with the layer children opened from inside it on the same layer, in front of
    /// the other children of its layer, as a press on a floating window does. Nothing for a node that is not a layer
    /// child, or one in front already.
    pub fn raise_layer_child(&mut self, node: NodeId) {
        let Some(root) = self.rt.window_node(self.window) else { return };
        let Some(layer) = self.rt.tree.nodes.get(&node).and_then(|n| n.parent) else { return };
        if self.rt.tree.nodes.get(&layer).and_then(|n| n.parent) != Some(root) {
            return;
        }
        let Some(children) = self.rt.tree.nodes.get(&layer).map(|n| n.children.clone()) else { return };
        let tree = &self.rt.tree;
        // A layer child belongs to the family when its owner chain (parents, and from a layer child its owner) meets `node`.
        let in_family = |child: NodeId| {
            let mut at = child;
            loop {
                if at == node {
                    return true;
                }
                let Some(n) = tree.nodes.get(&at) else { return false };
                let up = match n.parent {
                    Some(parent) if tree.nodes.get(&parent).and_then(|p| p.parent) == Some(root) => n.owner,
                    parent => parent,
                };
                match up {
                    Some(up) if up != root => at = up,
                    _ => return false,
                }
            }
        };
        let (family, rest): (Vec<NodeId>, Vec<NodeId>) = children.iter().partition(|&&child| in_family(child));
        let raised: Vec<NodeId> = rest.into_iter().chain(family).collect();
        if raised == children {
            return;
        }
        if let Some(n) = self.rt.tree.nodes.get_mut(&layer) {
            n.children = raised;
        }
        self.rt.access_path(layer);
        self.rt.tree.mark_layout(layer);
        self.rt.tree.mark_paint(layer);
        if let Some(w) = self.rt.windows.get_mut(&self.window) {
            w.relayout = true;
        }
    }

    fn list_on_layer(&mut self, layer: NodeId, id: NodeId) {
        if let Some(p) = self.rt.tree.nodes.get_mut(&layer)
            && !p.children.contains(&id)
        {
            p.children.push(id);
        }
    }
}

/// Reconciles node `id` under `parent`, owned by `owner`: the kept node takes the new element and
/// rebuilds when its props key moved or it is build-dirty; otherwise a new node replaces it.
fn reconcile<E: Element>(rt: &mut Runtime, id: NodeId, parent: NodeId, owner: NodeId, window: WindowId, el: E) -> E::Output {
    let props_key = el.props_key();
    let kept = match rt.tree.nodes.get_mut(&id) {
        Some(node) if node.parent == Some(parent) && node.owner == Some(owner) => {
            match node.element.as_mut().and_then(|b| b.as_any_mut().downcast_mut::<ElementBox<E>>()) {
                Some(slot) => {
                    slot.el = el;
                    let changed = node.props_key != props_key;
                    node.props_key = props_key;
                    Ok(changed || node.dirty.has(Dirty::BUILD))
                }
                None => Err(el),
            }
        }
        _ => Err(el),
    };
    let rebuild = match kept {
        Ok(rebuild) => rebuild,
        Err(el) => {
            let in_layer = rt.tree.nodes.get(&parent).is_some_and(Node::is_fixed);
            if rt.tree.nodes.contains_key(&id) {
                rt.remove_subtree(id);
            }
            let depth = rt.tree.depth(owner) + 1;
            let mut node = Node::new(Some(parent), Some(owner), window, depth, Some(Box::new(ElementBox::new(el))), props_key);
            // The runtime places layer children itself, so their size never reaches the layer.
            node.boundary = in_layer;
            rt.tree.nodes.insert(id, node);
            true
        }
    };
    if rebuild {
        build_node(rt, id);
    }
    rt.tree.nodes.get_mut(&id).and_then(|n| n.outbox.take()).and_then(|b| b.downcast::<E::Output>().ok()).map(|b| *b).unwrap_or_default()
}

/// The children of a build that kept the ones it did not reach: the old list, then the reached ones it did not hold.
fn merge_reached(mut old: Vec<NodeId>, new: Vec<NodeId>) -> Vec<NodeId> {
    if old.len() > 16 {
        let held: IdSet = old.iter().copied().collect();
        old.extend(new.into_iter().filter(|child| !held.contains(child)));
    } else {
        for child in new {
            if !old.contains(&child) {
                old.push(child);
            }
        }
    }
    old
}

fn gone(old: Vec<NodeId>, new: &[NodeId]) -> Vec<NodeId> {
    if old.as_slice() == new {
        return Vec::new();
    }
    if new.len() > 16 {
        let keep: IdSet = new.iter().copied().collect();
        old.into_iter().filter(|c| !keep.contains(c)).collect()
    } else {
        old.into_iter().filter(|c| !new.contains(c)).collect()
    }
}

/// Runs one node's build and reconciles its children and layer children. Children with unchanged
/// props and no dirty mark are not entered.
pub(crate) fn build_node(rt: &mut Runtime, id: NodeId) {
    let Some(node) = rt.tree.nodes.get_mut(&id) else {
        return;
    };
    node.dirty.remove(Dirty::BUILD);
    let window = node.window;
    let Some(mut el) = node.element.take() else {
        return;
    };
    let old = std::mem::take(&mut node.children);
    let old_layered = std::mem::take(&mut node.layered);
    let mut cx = BuildCx {
        rt,
        node: id,
        window,
        children: Vec::with_capacity(old.len()),
        layered: Vec::with_capacity(old_layered.len()),
        pos: 0,
        scope: None,
        leave: Leave::Go,
        reach: false,
        text: None,
        runs: true,
        reshow: None,
        arranged: None,
        slot: None,
    };
    let since = cx.rt.store.begin_run();
    let tracking = cx.begin_tracking();
    el.build(&mut cx);
    cx.end_tracking(tracking);
    let BuildCx { children, layered, leave, arranged, .. } = cx;
    rt.store.end_run(Reader::Node(id, Phase::Build), since);
    finish_children(rt, id, (old, old_layered), (children, layered), (leave, arranged));
    if !rt.hosted.is_empty() {
        rt.settle_hosted(id, leave != Leave::Go);
    }
    if let Some(node) = rt.tree.nodes.get_mut(&id) {
        node.element = Some(el);
    }
    rt.counters.built += 1;
    rt.access_dirty(id);
    rt.tree.mark_layout(id);
    rt.tree.mark_paint(id);
}

/// Runs an inline root's build: `content` creates its children. Marks its layout only when its
/// child list changed; the children mark what they changed themselves.
pub(crate) fn build_inline_root(
    rt: &mut Runtime,
    id: NodeId,
    app: &mut dyn std::any::Any,
    content: &mut crate::runtime::Roots<'_>,
    text: &mut dyn TextEngine,
) {
    let _ = build_root(rt, id, Some(text), |window, cx| content(app, window, cx));
}

/// Runs the restart root `id` alone ([`BuildCx::restartable`]): its content through [`Element::restart`] with the
/// lent `app`, as its owner's build would through [`BuildCx::inline`], with the marks it carried. `false` when it is
/// gone or holds no element.
/// Runs the paint slot readers that are queued ([`BuildCx::read_slot`], a write a reader read) with `app`, each in a
/// context of its node whose reads are the reader's, and fills their slots. A reader over another app than the lent
/// one waits in `held`. A reader whose own run wrote what it read runs once more; a write after that waits for the
/// next round.
pub(crate) fn read_slots(rt: &mut Runtime, app: &mut dyn std::any::Any, held: &mut Vec<(NodeId, u64)>, text: &mut dyn TextEngine) {
    rt.store.drain();
    for _ in 0..2 {
        if rt.store.slot_reads.is_empty() {
            break;
        }
        for (id, key) in std::mem::take(&mut rt.store.slot_reads) {
            let Some(node) = rt.tree.nodes.get(&id) else { continue };
            let Some(reader) = node.slot_readers.iter().find(|(k, _)| *k == key).map(|(_, r)| r.clone()) else { continue };
            if reader.app != std::any::TypeId::of::<()>() && reader.app != rt.lent {
                held.push((id, key));
                continue;
            }
            let window = node.window;
            rt.counters.slot_reads += 1;
            let mut cx = BuildCx {
                rt: &mut *rt,
                node: id,
                window,
                children: Vec::new(),
                layered: Vec::new(),
                pos: 0,
                scope: None,
                leave: Leave::KeepAll,
                reach: false,
                text: Some(&mut *text),
                runs: false,
                reshow: None,
                arranged: None,
                slot: Some(key),
            };
            let since = cx.rt.store.begin_run();
            let tracking = cx.begin_tracking();
            let list = (reader.read)(&*app, &mut cx);
            cx.end_tracking(tracking);
            cx.fill_slot(id, key, list);
            rt.store.end_run(Reader::PaintSlot(id, key), since);
        }
        rt.store.drain();
    }
}

pub(crate) fn build_restart(rt: &mut Runtime, id: NodeId, app: &mut dyn std::any::Any, text: &mut dyn TextEngine) -> bool {
    let Some(node) = rt.tree.nodes.get_mut(&id) else { return false };
    let state = InlineState {
        new: false,
        key_moved: false,
        marked: node.dirty.has(Dirty::BUILD),
        path: node.dirty.has(Dirty::PATH),
        deliver: node.dirty.has(Dirty::DELIVER),
        look: node.dirty.has(Dirty::LOOK),
    };
    node.dirty.remove(Dirty::BUILD);
    node.dirty.remove(Dirty::PATH);
    node.dirty.remove(Dirty::DELIVER);
    node.dirty.remove(Dirty::LOOK);
    let window = node.window;
    let Some(mut el) = node.element.take() else { return false };
    let old = std::mem::take(&mut node.children);
    let old_layered = std::mem::take(&mut node.layered);
    node.building = true;
    rt.counters.restarts += 1;
    rt.counters.reached += 1;
    let text = Some(text).map(|t| -> &mut dyn TextEngine { t });
    let mut cx = BuildCx {
        rt,
        node: id,
        window,
        children: Vec::new(),
        layered: Vec::new(),
        pos: 0,
        scope: None,
        leave: Leave::Go,
        reach: false,
        text,
        runs: false,
        reshow: None,
        arranged: None,
        slot: None,
    };
    let since = cx.rt.store.begin_run();
    el.restart(app, &mut cx, state);
    let BuildCx { children, layered, leave, runs, arranged, .. } = cx;
    if runs {
        rt.store.end_run(Reader::Node(id, Phase::Build), since);
    }
    finish_children(rt, id, (old, old_layered), (children, layered), (leave, arranged));
    if !rt.hosted.is_empty() {
        rt.settle_hosted(id, leave != Leave::Go);
    }
    if let Some(node) = rt.tree.nodes.get_mut(&id) {
        node.building = false;
        node.element = Some(el);
    }
    true
}

/// The build of the inline root `id`, by the host's `roots` closure or a hosting node's build
/// (`BuildCx::window_content`); `None` when the node is gone.
fn build_root<R>(
    rt: &mut Runtime,
    id: NodeId,
    text: Option<&mut dyn TextEngine>,
    content: impl FnOnce(WindowId, &mut BuildCx<'_>) -> R,
) -> Option<R> {
    let node = rt.tree.nodes.get_mut(&id)?;
    node.dirty.remove(Dirty::BUILD);
    node.dirty.remove(Dirty::PATH);
    let window = node.window;
    let mut el = node.element.take()?;
    let old = std::mem::take(&mut node.children);
    let old_layered = std::mem::take(&mut node.layered);
    // A reborrow for the build alone: the engine outlives this call, the build's borrow of `rt` must not.
    let text = text.map(|t| -> &mut dyn TextEngine { t });
    let mut cx = BuildCx {
        rt,
        node: id,
        window,
        children: Vec::new(),
        layered: Vec::new(),
        pos: 0,
        scope: None,
        leave: Leave::Go,
        reach: false,
        text,
        runs: true,
        reshow: None,
        arranged: None,
        slot: None,
    };
    let since = cx.rt.store.begin_run();
    // Creates the root's `Local` on the first build; the element's own build adds nothing.
    el.build(&mut cx);
    let out = content(window, &mut cx);
    let BuildCx { children, layered, leave, arranged, .. } = cx;
    // A root's content runs whole on every visit.
    rt.store.end_run(Reader::Node(id, Phase::Build), since);
    if let Some(node) = rt.tree.nodes.get_mut(&id) {
        node.element = Some(el);
    }
    let changed = leave == Leave::Go && (children != old || layered != old_layered);
    finish_children(rt, id, (old, old_layered), (children, layered), (leave, arranged));
    if !rt.hosted.is_empty() {
        rt.settle_hosted(id, leave != Leave::Go);
    }
    if changed {
        rt.tree.mark_layout(id);
    }
    Some(out)
}

/// Ends a build's asks of its node's keyed cells: one that made its children anew (`free`) frees the cells it did not
/// ask for, as it drops the children it did not reach; one that kept them keeps every cell.
fn sweep_keyed(store: &mut crate::state::Store, keyed: &mut Vec<crate::tree::KeyedCell>, free: bool) {
    keyed.retain_mut(|cell| {
        let keep = std::mem::replace(&mut cell.asked, false) || !free;
        if !keep {
            store.free_slot(cell.at.0, cell.at.1);
        }
        keep
    });
}

/// Stores a build's children on `id` and drops the old ones it did not reach; with `KeepAll`, the old
/// lists stay; with `KeepUnreached`, the old ones stay in their places and the new ones it reached
/// follow them.
fn finish_children(
    rt: &mut Runtime,
    id: NodeId,
    (old, old_layered): (Vec<NodeId>, Vec<NodeId>),
    (new, new_layered): (Vec<NodeId>, Vec<NodeId>),
    (leave, arranged): (Leave, Option<Vec<NodeId>>),
) {
    let (new, new_layered) = match leave {
        Leave::KeepAll => (old, old_layered),
        Leave::KeepUnreached => {
            let marked = |rt: &Runtime, child: &NodeId| {
                rt.tree.nodes.get(child).is_some_and(|node| {
                    node.dirty.has(Dirty::BUILD) || node.dirty.has(Dirty::PATH) || node.dirty.has(Dirty::DELIVER) || node.dirty.has(Dirty::LOOK)
                })
            };
            // A kept child still on the path holds a marked node this build did not reach: the node builds again.
            if old.iter().chain(&old_layered).any(|child| marked(rt, child) && !new.contains(child) && !new_layered.contains(child)) {
                rt.tree.mark_build(id);
            }
            // A child the build dropped ([`BuildCx::drop_keyed_child`]) is no longer in the tree.
            let live = |children: Vec<NodeId>| children.into_iter().filter(|child| rt.tree.nodes.contains_key(child)).collect::<Vec<_>>();
            let (old, old_layered) = (live(old), live(old_layered));
            let merged = merge_reached(old, new);
            let merged = match arranged {
                Some(mut order) => {
                    let live: IdSet = merged.iter().copied().collect();
                    order.retain(|child| live.contains(child));
                    let named: IdSet = order.iter().copied().collect();
                    order.extend(merged.into_iter().filter(|child| !named.contains(child)));
                    order
                }
                None => merged,
            };
            (merged, merge_reached(old_layered, new_layered))
        }
        Leave::Go => {
            for child in gone(old, &new).into_iter().chain(gone(old_layered, &new_layered)) {
                rt.remove_subtree(child);
            }
            (new, new_layered)
        }
    };
    let Some(node) = rt.tree.nodes.get_mut(&id) else { return };
    if !node.keyed.is_empty() {
        sweep_keyed(&mut rt.store, &mut node.keyed, leave == Leave::Go);
    }
    let reordered = node.children != new;
    node.children = new;
    node.layered = new_layered;
    if reordered {
        rt.access_path(id);
    }
}
