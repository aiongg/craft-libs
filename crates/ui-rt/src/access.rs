//! Incremental AccessKit. Every node is an access node with id `NodeId as u64`; an element
//! without its own node is a generic container. A node's transform is its offset and its bounds
//! are its own rect, so scrolling moves one transform and no row's node changes.
//!
//! An access node is rebuilt only when its node built or resized, came into view, or asked for it
//! ([`crate::EventCx::request_access`]). A move patches the kept node's transform, and an owner's
//! patch request ([`crate::BuildCx::patch_access_of`]: a collection item's place in its set) lets
//! the element patch the kept node ([`crate::Element::patch_access`]); neither asks the element for
//! a new node. A frame's `TreeUpdate` holds the rebuilt and patched nodes that differ from what was
//! sent, nodes that came into view, parents whose child list changed, and the focus. Nodes outside
//! every clip above them are absent, so rows out of view are not in the tree.
//!
//! An update visits only the paths to nodes with work: each node with work marks itself and the
//! nodes above it (`below`), and a node whose offset, size or clip changed has its whole subtree
//! visited, since what is in view under it may change. Every other node sends what it sent.

use std::collections::HashMap;

use accesskit::{Affine, Node, Role, TreeId, TreeInfo, TreeUpdate};
use emath::{Pos2, Rect, Vec2};
use smallvec::SmallVec;

use crate::id::{IdMap, IdSet, NodeId, WindowId, hash_key};
use crate::runtime::Runtime;
use crate::state::{Access, Phase, Reader, Reads, Store};
use crate::tree::Role as NodeRole;

/// What a node last produced and sent.
#[derive(Default)]
pub(crate) struct AccessData {
    /// The node without its children.
    node: Option<Node>,
    subs: Vec<SubNode>,
    /// The node was in the last sent tree.
    included: bool,
    children: Vec<accesskit::NodeId>,
    /// It or a node under it has work for the next update, which visits it.
    below: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct SubNode {
    key: u64,
    parent: Option<u64>,
    node: Node,
}

pub(crate) struct AccessState {
    /// Off until the platform reports an assistive technology ([`crate::WindowEvent::AccessActivated`]).
    pub(crate) enabled: bool,
    /// The next update sends the whole tree.
    pub(crate) full: bool,
    /// Nodes whose element builds its access node again.
    pub(crate) dirty: IdSet,
    /// Nodes whose element patches its kept access node ([`crate::Element::patch_access`]).
    pub(crate) patch: IdSet,
    /// Nodes whose offset, size or clip changed: their bounds and transform are patched and their subtree visited.
    pub(crate) deep: IdSet,
    /// Sub-node id -> (owner node, key), for routing actions.
    pub(crate) subs: HashMap<u64, (NodeId, u64)>,
    /// Focus stop -> the item it reports as focused while it has focus.
    active: IdMap<NodeId>,
    /// Owner -> the control folded into its node ([`AccessCx::stand_for`]).
    pub(crate) stands: IdMap<NodeId>,
    last_focus: Option<accesskit::NodeId>,
    pub(crate) announcer: Announcer,
}

impl AccessState {
    /// Drops what `id` routed while it lived: its sub-nodes, the item it reported for a stop (and
    /// the item a stop it was reported), the control it stood for (and the owner standing for it).
    pub(crate) fn forget(&mut self, id: NodeId) {
        self.subs.retain(|_, (owner, _)| *owner != id);
        self.active.retain(|stop, item| *stop != id && *item != id);
        self.stands.retain(|owner, control| *owner != id && *control != id);
        self.dirty.remove(&id);
        self.patch.remove(&id);
        self.deep.remove(&id);
    }
}

/// How an announcement is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Politeness {
    /// After the current speech.
    Polite,
    /// At once.
    Assertive,
}

/// Ends the text of a status that repeats the previous frame's: some platform adapters raise a live-region event
/// only when the live node's text changes. Alternates, so three equal frames in a row still differ pairwise.
const REPEAT_MARK: char = '\u{200b}';

/// One window's announcements: the texts made since the last update become the text of one live status node, empty
/// again in the update after.
#[derive(Default)]
pub(crate) struct Announcer {
    pending: Vec<(String, Politeness)>,
    previous: String,
    previous_marked: bool,
    /// The text and urgency the status node last sent carried.
    sent: Option<(String, bool)>,
    /// The status node as last sent.
    node: Option<Node>,
}

impl Announcer {
    pub(crate) fn announce(&mut self, text: String, politeness: Politeness) {
        if !self.pending.iter().any(|(t, p)| *t == text && *p == politeness) {
            self.pending.push((text, politeness));
        }
    }

    /// Something to say, or a text to clear.
    fn pending(&self) -> bool {
        !self.pending.is_empty() || self.sent.as_ref().is_some_and(|(text, _)| !text.is_empty())
    }

    /// The status node for this update, when it differs from the one sent (always on a full update).
    fn flush(&mut self, full: bool) -> Option<Node> {
        let texts = std::mem::take(&mut self.pending);
        let assertive = texts.iter().any(|(_, p)| *p == Politeness::Assertive);
        let plain = texts.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join(". ");
        let marked = !plain.is_empty() && plain == self.previous && !self.previous_marked;
        let mut text = plain.clone();
        if marked {
            text.push(REPEAT_MARK);
        }
        self.previous = plain;
        self.previous_marked = marked;
        let key = (text, assertive);
        if !full && self.sent.as_ref() == Some(&key) {
            return None;
        }
        let mut node = Node::new(Role::Status);
        node.set_live(if assertive { accesskit::Live::Assertive } else { accesskit::Live::Polite });
        node.set_live_atomic();
        if !key.0.is_empty() {
            node.set_label(key.0.as_str());
        }
        self.sent = Some(key);
        self.node = Some(node.clone());
        Some(node)
    }
}

fn status_id(window: WindowId) -> accesskit::NodeId {
    accesskit::NodeId(hash_key(&(window.root().0, "status")))
}

impl Default for AccessState {
    fn default() -> Self {
        AccessState {
            enabled: false,
            full: true,
            dirty: IdSet::default(),
            patch: IdSet::default(),
            deep: IdSet::default(),
            subs: HashMap::new(),
            active: IdMap::default(),
            stands: IdMap::default(),
            last_focus: None,
            announcer: Announcer::default(),
        }
    }
}

impl AccessState {
    /// Work for the next frame: something to rebuild, or a full tree owed.
    pub(crate) fn pending(&self) -> bool {
        self.enabled && (self.full || self.has_work() || self.announcer.pending())
    }

    fn has_work(&self) -> bool {
        !(self.dirty.is_empty() && self.patch.is_empty() && self.deep.is_empty())
    }
}

/// The context an element writes its access node in. Reads are recorded as access reads, so a
/// cell the access node shows rebuilds only the access node when it changes.
pub struct AccessCx<'a> {
    store: &'a mut Store,
    node: NodeId,
    size: Vec2,
    subs: Vec<SubNode>,
    active: bool,
    stands_for: Option<NodeId>,
}

impl Reads for AccessCx<'_> {
    fn access(&mut self) -> Access<'_> {
        Access { store: self.store, reader: Some(Reader::Node(self.node, Phase::Access)) }
    }
}

impl AccessCx<'_> {
    pub fn node(&self) -> NodeId {
        self.node
    }

    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// An access node of its own for a part of this node (a switch inside a cell). `parent` is
    /// another sub-node's key, or `None` for this node; sub-nodes come before the node's
    /// children, in the order added. Bounds are in this node's coordinates.
    pub fn sub(&mut self, key: u64, parent: Option<u64>, node: Node) -> accesskit::NodeId {
        self.subs.push(SubNode { key, parent, node });
        sub_id(self.node, key)
    }

    pub fn sub_id(&self, key: u64) -> accesskit::NodeId {
        sub_id(self.node, key)
    }

    /// This node is the active item of its nearest focusable ancestor (a list's lead row):
    /// while that ancestor has focus, the accessibility focus is here.
    pub fn set_active(&mut self) {
        self.active = true;
    }

    /// This node's access node stands for `control`, a node folded into it that reports no node
    /// of its own (an owner's inner picker): while `control` has focus the accessibility focus is
    /// here, and a request aimed at this node goes to `control` first, then to this node when
    /// `control` does not handle it.
    pub fn stand_for(&mut self, control: NodeId) {
        self.stands_for = Some(control);
    }
}

fn sub_id(node: NodeId, key: u64) -> accesskit::NodeId {
    accesskit::NodeId(hash_key(&(node.0, key, "sub")))
}

/// The AccessKit id of `node`'s sub-node `key` ([`AccessCx::sub`]), for a node that names its
/// sub-nodes outside its access hook (a text selection over its run nodes, a request mapped back).
pub fn access_sub_id(node: NodeId, key: u64) -> accesskit::NodeId {
    sub_id(node, key)
}

fn to_ak(r: Rect) -> accesskit::Rect {
    accesskit::Rect::new(f64::from(r.min.x), f64::from(r.min.y), f64::from(r.max.x), f64::from(r.max.y))
}

fn from_ak(r: accesskit::Rect) -> Rect {
    Rect::from_min_max(Pos2::new(r.x0 as f32, r.y0 as f32), Pos2::new(r.x1 as f32, r.y1 as f32))
}

/// One node of [`Runtime::access_snapshot`].
#[derive(Clone, Debug)]
pub struct AccessEntry<'a> {
    pub id: accesskit::NodeId,
    pub node: &'a Node,
    /// Window coordinates, logical points.
    pub bounds: Rect,
    pub owner: NodeId,
    pub sub: Option<u64>,
}

impl Runtime {
    /// Turns `window`'s access tree on or off. Turning it on sends the whole tree with the next
    /// frame.
    pub fn set_access_enabled(&mut self, window: WindowId, on: bool) {
        let Some(w) = self.windows.get_mut(&window) else { return };
        let turned_on = on && !w.access.enabled;
        w.access.enabled = on;
        w.access.full = true;
        w.access.last_focus = None;
        w.access.announcer = Announcer::default();
        if turned_on {
            // Nodes that ran while access was off kept no access node: every node builds once more.
            let ids: Vec<NodeId> = self.tree.nodes.iter().filter(|(_, n)| n.window == window).map(|(id, _)| *id).collect();
            for id in ids {
                self.tree.mark_build(id);
            }
        }
    }

    /// The text of `window`'s status node as last sent (empty when nothing is announced); `None`
    /// before the first update.
    pub fn access_status(&self, window: WindowId) -> Option<String> {
        self.windows.get(&window)?.access.announcer.sent.as_ref().map(|(text, _)| text.trim_end_matches(REPEAT_MARK).to_owned())
    }

    /// Whether `window`'s access tree is on: nodes build their access node only then.
    pub fn access_enabled(&self, window: WindowId) -> bool {
        self.windows.get(&window).is_some_and(|w| w.access.enabled)
    }

    /// The node assistive technologies see as focused in `window`: the focused node's active item
    /// when it is in the tree, else the owner that stands for it ([`AccessCx::stand_for`]), else
    /// the focused node when it is in the tree, else the window.
    pub fn access_focus(&self, window: WindowId) -> accesskit::NodeId {
        let root = window.root().access_id();
        let included = |id: &NodeId| self.tree.nodes.get(id).is_some_and(|n| n.access.included);
        let Some(w) = self.windows.get(&window) else { return root };
        let Some(focused) = w.input.focused else {
            return root;
        };
        if let Some(item) = w.access.active.get(&focused).filter(|i| included(i)) {
            return item.access_id();
        }
        if let Some((owner, _)) = w.access.stands.iter().find(|(owner, control)| **control == focused && included(owner)) {
            return owner.access_id();
        }
        if included(&focused) { focused.access_id() } else { root }
    }

    /// Builds `window`'s `TreeUpdate` for this frame from what changed. Returns the number of
    /// nodes in it.
    pub(crate) fn update_access(&mut self, window: WindowId) -> u32 {
        let Some(w) = self.windows.get_mut(&window) else { return 0 };
        let dirty = std::mem::take(&mut w.access.dirty);
        let patch = std::mem::take(&mut w.access.patch);
        let deep = std::mem::take(&mut w.access.deep);
        if !w.access.enabled || !self.tree.nodes.contains_key(&w.app_root) {
            return 0;
        }
        let full = w.access.full;
        let (root, viewport) = (w.root, w.viewport);
        let mut out = Vec::new();
        if full || !(dirty.is_empty() && patch.is_empty() && deep.is_empty()) {
            let mut walk = Walk {
                window,
                full,
                dirty: &dirty,
                patch: &patch,
                deep: &deep,
                status: status_id(window),
                out: &mut out,
                count: AccessCount::default(),
            };
            let mut kids = AccessIds::new();
            self.walk_access(root, Vec2::ZERO, Rect::from_min_size(Pos2::ZERO, viewport), true, (full, Lift::NONE), &mut walk, &mut kids);
            let count = walk.count;
            self.counters.access_visits += count.visits;
            self.counters.access_rebuilds += count.rebuilds;
            self.counters.access_patches += count.patches;
        }
        let focus = self.access_focus(window);
        let Some(w) = self.windows.get_mut(&window) else { return 0 };
        if let Some(status) = w.access.announcer.flush(full) {
            out.push((status_id(window), status));
        }
        if out.is_empty() && !full && w.access.last_focus == Some(focus) {
            return 0;
        }
        w.access.full = false;
        w.access.last_focus = Some(focus);
        let count = u32::try_from(out.len()).unwrap_or(u32::MAX);
        let update = TreeUpdate {
            nodes: out,
            tree: full.then(|| {
                let mut info = TreeInfo::new(root.access_id());
                info.toolkit_name = Some("craft".into());
                info
            }),
            tree_id: TreeId::ROOT,
            focus,
        };
        w.access_update = Some(match w.access_update.take() {
            None => update,
            Some(mut earlier) => {
                earlier.nodes.retain(|(id, _)| !update.nodes.iter().any(|(n, _)| n == id));
                earlier.nodes.extend(update.nodes);
                earlier.tree = earlier.tree.or(update.tree);
                earlier.focus = update.focus;
                earlier
            }
        });
        count
    }

    /// Visits `id`'s subtree and appends the access ids it contributes to its parent's children
    /// to `kids`: its own when it is in the tree, or, for a layer node or a node transparent in the
    /// access tree ([`crate::BuildCx::access_transparent`]), which have no access node, those of its
    /// children. With `deep` (a full update, or a node above whose place, size, clip or inclusion
    /// changed) every node under `id` is visited; otherwise only the nodes on a path to work
    /// (`below`), and each other child adds what it sent. `lift` is the offset of the transparent
    /// nodes between `id` and its access parent, which its access node is placed with.
    #[allow(clippy::too_many_arguments)]
    fn walk_access(
        &mut self,
        id: NodeId,
        parent_origin: Vec2,
        parent_clip: Rect,
        parent_included: bool,
        (deep, lift): (bool, Lift),
        walk: &mut Walk<'_>,
        kids: &mut AccessIds,
    ) {
        let Some(n) = self.tree.nodes.get(&id) else {
            return;
        };
        if !deep && !n.access.below {
            self.sent_ids(id, kids);
            return;
        }
        walk.count.visits += 1;
        let origin = parent_origin + n.frame.offset;
        if let NodeRole::Layer(_) = n.role {
            let deep = deep || walk.deep.contains(&id);
            let children: SmallVec<[NodeId; 16]> = n.children.iter().copied().collect();
            for child in children {
                self.walk_access(child, origin, parent_clip, parent_included, (deep, Lift::NONE), walk, kids);
            }
            if let Some(n) = self.tree.nodes.get_mut(&id) {
                n.access.below = false;
            }
            return;
        }
        let rect = Rect::from_min_size(origin.to_pos2(), n.frame.size);
        let top = n.role == NodeRole::WindowRoot;
        let visible = top || crate::geom::is_empty(rect) || !crate::geom::is_empty(rect.intersect(parent_clip));
        let included = parent_included && visible;
        let was = n.access.included;
        if !included && !was {
            if let Some(n) = self.tree.nodes.get_mut(&id) {
                n.access.below = false;
            }
            return;
        }
        if n.access_transparent {
            // Its children join its access parent's, placed with its offset: a move of it moves their access nodes.
            // Out of view it is left out with them, as a node with its own access node is.
            let placed = lift.moved || walk.deep.contains(&id);
            let lift = Lift { by: lift.by + n.frame.offset, moved: placed };
            let clip = match n.frame.clip {
                Some(c) => parent_clip.intersect(c.rect.translate(origin)),
                None => parent_clip,
            };
            let deep = deep || placed || included != was;
            let children: SmallVec<[NodeId; 16]> = n.children.iter().copied().collect();
            for child in children {
                self.walk_access(child, origin, clip, included, (deep, lift), walk, kids);
            }
            if let Some(n) = self.tree.nodes.get_mut(&id) {
                n.access.below = false;
                n.access.included = included;
            }
            return;
        }
        let clip = match n.frame.clip {
            Some(c) => parent_clip.intersect(c.rect.translate(origin)),
            None => parent_clip,
        };
        let placed = lift.moved || walk.deep.contains(&id);
        // A patch changes the node's own bounds or state, never its sub-nodes, which lie in its space.
        let (mut changed, mut subs_changed) = (false, false);
        if included {
            if walk.full || !was || walk.dirty.contains(&id) || n.access.node.is_none() {
                (changed, subs_changed) = self.rebuild_access(walk.window, id, lift.by);
                walk.count.rebuilds += 1;
            } else if placed || walk.patch.contains(&id) {
                match self.patch_access(id, walk.patch.contains(&id), lift.by) {
                    Some(patched) => {
                        changed = patched;
                        walk.count.patches += u32::from(patched);
                    }
                    None => {
                        (changed, subs_changed) = self.rebuild_access(walk.window, id, lift.by);
                        walk.count.rebuilds += 1;
                    }
                }
            }
        }

        let deep = deep || placed || included != was;
        let children: SmallVec<[NodeId; 16]> = self.tree.nodes.get(&id).map(|n| n.children.iter().copied().collect()).unwrap_or_default();
        let mut own_kids = AccessIds::new();
        for child in children {
            self.walk_access(child, origin, clip, included, (deep, Lift::NONE), walk, &mut own_kids);
        }

        let Some(n) = self.tree.nodes.get_mut(&id) else {
            return;
        };
        let data = &mut n.access;
        data.below = false;
        data.included = included;
        if !included {
            return;
        }
        let mut children: AccessIds = data.subs.iter().filter(|s| s.parent.is_none()).map(|s| sub_id(id, s.key)).collect();
        children.extend(own_kids);
        if top {
            children.push(walk.status);
        }
        if walk.full || !was || changed || children[..] != data.children[..] {
            let mut node = data.node.clone().unwrap_or_else(|| Node::new(Role::GenericContainer));
            node.set_children(children.to_vec());
            walk.out.push((id.access_id(), node));
            // The tree keeps the sub-nodes it was sent: they go again only when they changed.
            let subs = if walk.full || !was || subs_changed { data.subs.as_slice() } else { &[] };
            for s in subs {
                let mut sub = s.node.clone();
                let under: Vec<accesskit::NodeId> = data.subs.iter().filter(|c| c.parent == Some(s.key)).map(|c| sub_id(id, c.key)).collect();
                if !under.is_empty() {
                    sub.set_children(under);
                }
                walk.out.push((sub_id(id, s.key), sub));
            }
        }
        if children[..] != data.children[..] {
            data.children = children.to_vec();
        }
        kids.push(id.access_id());
    }

    /// The access ids `id` added to its parent's children in the last sent tree, for a node the
    /// update does not visit.
    fn sent_ids(&self, id: NodeId, kids: &mut AccessIds) {
        let Some(n) = self.tree.nodes.get(&id) else { return };
        if matches!(n.role, NodeRole::Layer(_)) || n.access_transparent {
            for &child in &n.children {
                self.sent_ids(child, kids);
            }
        } else if n.access.included {
            kids.push(id.access_id());
        }
    }

    /// Patches `id`'s kept access node in place: its bounds and transform, and, with `element`
    /// (its owner asked, [`crate::BuildCx::patch_access_of`]), what the element patches. Returns
    /// whether the node changed, or `None` when nothing is kept or the element cannot patch it.
    fn patch_access(&mut self, id: NodeId, element: bool, lift: Vec2) -> Option<bool> {
        let n = self.tree.nodes.get_mut(&id)?;
        let mut node = n.access.node.take()?;
        let mut changed = place_access(&mut node, n.frame.size, n.frame.offset + lift);
        if element {
            match n.element.as_ref().and_then(|e| e.patch_access(&mut node)) {
                Some(patched) => changed |= patched,
                None => {
                    n.access.node = Some(node);
                    return None;
                }
            }
        }
        n.access.node = Some(node);
        Some(changed)
    }

    /// Asks the element for its access node; returns whether it or its sub-nodes differ from the last ones, and
    /// whether the sub-nodes do.
    fn rebuild_access(&mut self, window: WindowId, id: NodeId, lift: Vec2) -> (bool, bool) {
        let Runtime { tree, store, windows, .. } = self;
        let Some(access) = windows.get_mut(&window).map(|w| &mut w.access) else { return (false, false) };
        let Some(n) = tree.nodes.get(&id) else {
            return (false, false);
        };
        let reader = Reader::Node(id, Phase::Access);
        let since = store.begin_run();
        let tracking = crate::track::observe(Some(reader), &std::rc::Rc::clone(store.log()));
        let mut cx = AccessCx { store, node: id, size: n.frame.size, subs: Vec::new(), active: false, stands_for: None };
        let own = n.element.as_ref().and_then(|e| e.access(&mut cx));
        let (subs, active, stands_for) = (cx.subs, cx.active, cx.stands_for);
        crate::track::restore(tracking);
        store.end_run(reader, since);
        match stands_for {
            Some(control) => {
                access.stands.insert(id, control);
            }
            None => {
                access.stands.remove(&id);
            }
        }
        let role = if n.role == NodeRole::WindowRoot { Role::Window } else { Role::GenericContainer };
        let mut node = own.unwrap_or_else(|| Node::new(role));
        place_access(&mut node, n.frame.size, n.frame.offset + lift);
        for s in &subs {
            access.subs.insert(sub_id(id, s.key).0, (id, s.key));
        }
        let stop = if active { nearest_stop(tree, id) } else { None };
        match stop {
            Some(stop) => {
                access.active.insert(stop, id);
            }
            None => access.active.retain(|_, item| *item != id),
        }
        let Some(n) = tree.nodes.get_mut(&id) else {
            return (false, false);
        };
        let subs_changed = n.access.subs != subs;
        let changed = subs_changed || n.access.node.as_ref() != Some(&node);
        n.access.node = Some(node);
        n.access.subs = subs;
        (changed, subs_changed)
    }

    /// The nodes of `window`'s last sent tree in tree order (a node, its sub-nodes, then its
    /// children), then the window's status node, with window bounds. The harness reads the access tree this way.
    pub fn access_snapshot(&self, window: WindowId) -> Vec<AccessEntry<'_>> {
        let mut out = Vec::new();
        if let Some(w) = self.windows.get(&window) {
            self.snapshot(w.root, Vec2::ZERO, &mut out);
            // The status node is the top node's last child, as the tree sends it; it takes no room.
            if let Some(node) = &w.access.announcer.node {
                out.push(AccessEntry { id: status_id(window), node, bounds: Rect::from_min_size(Pos2::ZERO, Vec2::ZERO), owner: w.root, sub: None });
            }
        }
        out
    }

    fn snapshot<'a>(&'a self, id: NodeId, parent_origin: Vec2, out: &mut Vec<AccessEntry<'a>>) {
        let Some(n) = self.tree.nodes.get(&id) else {
            return;
        };
        let origin = parent_origin + n.frame.offset;
        if matches!(n.role, NodeRole::Layer(_)) || n.access_transparent {
            for &child in &n.children {
                self.snapshot(child, origin, out);
            }
            return;
        }
        if !n.access.included {
            return;
        }
        let Some(node) = n.access.node.as_ref() else {
            return;
        };
        out.push(AccessEntry { id: id.access_id(), node, bounds: Rect::from_min_size(origin.to_pos2(), n.frame.size), owner: id, sub: None });
        fn subs<'a>(id: NodeId, all: &'a [SubNode], parent: Option<u64>, origin: Vec2, out: &mut Vec<AccessEntry<'a>>) {
            for s in all.iter().filter(|s| s.parent == parent) {
                let b = s.node.bounds().map_or(Rect::NOTHING, from_ak);
                out.push(AccessEntry { id: sub_id(id, s.key), node: &s.node, bounds: b.translate(origin), owner: id, sub: Some(s.key) });
                subs(id, all, Some(s.key), origin, out);
            }
        }
        subs(id, &n.access.subs, None, origin, out);
        for &child in &n.children {
            self.snapshot(child, origin, out);
        }
    }
}

/// The access ids of one node's children, inline up to a typical row's worth.
type AccessIds = SmallVec<[accesskit::NodeId; 16]>;

struct Walk<'a> {
    window: WindowId,
    full: bool,
    dirty: &'a IdSet,
    patch: &'a IdSet,
    deep: &'a IdSet,
    status: accesskit::NodeId,
    out: &'a mut Vec<(accesskit::NodeId, Node)>,
    count: AccessCount,
}

/// What one update did, for the frame's report.
#[derive(Clone, Copy, Default)]
struct AccessCount {
    visits: u32,
    rebuilds: u32,
    patches: u32,
}

/// The transparent nodes between a node and its access parent: their summed offset, and whether one of them moved, so
/// the node's access node moves although its own place held.
#[derive(Clone, Copy)]
struct Lift {
    by: Vec2,
    moved: bool,
}

impl Lift {
    const NONE: Lift = Lift { by: Vec2::ZERO, moved: false };
}

/// Writes a node's bounds (its own rect) and transform (its offset) into `node`; returns whether
/// either changed.
fn place_access(node: &mut Node, size: Vec2, offset: Vec2) -> bool {
    let bounds = to_ak(Rect::from_min_size(Pos2::ZERO, size));
    let transform = (offset != Vec2::ZERO).then(|| Affine::translate((f64::from(offset.x), f64::from(offset.y))));
    let moved = node.transform() != transform.as_ref();
    let changed = moved || node.bounds() != Some(bounds);
    node.set_bounds(bounds);
    // A transform is held boxed: setting one allocates, so an unchanged one stays.
    if moved {
        match transform {
            Some(t) => node.set_transform(t),
            None => node.clear_transform(),
        }
    }
    changed
}

/// Marks `id` and the nodes above it for the next access update. Stops at a node already marked:
/// the nodes above it are marked too.
pub(crate) fn mark_path(tree: &mut crate::tree::Tree, id: NodeId) {
    let mut cur = Some(id);
    while let Some(id) = cur {
        let Some(n) = tree.nodes.get_mut(&id) else { return };
        if n.access.below {
            return;
        }
        n.access.below = true;
        cur = n.parent;
    }
}

fn nearest_stop(tree: &crate::tree::Tree, id: NodeId) -> Option<NodeId> {
    let mut cur = tree.nodes.get(&id)?.parent;
    while let Some(c) = cur {
        let n = tree.nodes.get(&c)?;
        if n.element.as_ref().is_some_and(|e| e.focusable()) {
            return Some(c);
        }
        cur = n.parent;
    }
    None
}
