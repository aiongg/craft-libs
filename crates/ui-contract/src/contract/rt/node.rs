//! The retained half of contract content: `ComponentNode` and `ScopeNode`, the ui-rt elements that
//! keep what the last run produced (docs/contract-rt.md sections 2 and 5).

use std::any::Any;

use craft_behavior::{EditorInput, Intent, PartRef, PressStart, Proposal};
use craft_keymap::Chord;
use craft_ui_rt::{
    AccessCx, Constraints, DisplayList, DragData, DragOutcome, DropPhase, Element, Event, EventCx, Gesture, Handled, HitShape, ImePurpose,
    InteractFact, LayoutCx, Mods, NodeId, PaintCx, PointerButton, PointerInput, Pos2, Rect, Sense, State, Vec2,
};

use crate::contract::Id;
use crate::runtime::access::text as text_access;

use super::drag::{DragSource, DropRule};
use super::focus::FocusKept;
use super::keys::Taken;
use super::overlay::PopupStates;
use super::sweep::Sweep;
use super::tip::TipKept;

/// A node's pointer look: rest, hover or press (section 8). A run records one paint, whose state-keyed values hold a
/// value per look (`Item::Looks`); the node's paint resolves them for its interaction state.
pub type Pointer = craft_ui_rt::Look;

/// An input a node's retained half queued for its next run (section 4): step 8 senses from it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum NodeInput {
    /// A press phase. A `Down` is queued without marking the node (the press look is paint-only)
    /// unless the part it went down on sets its value on press; the phases after it mark the node.
    Pointer {
        /// The phase.
        gesture: Gesture,
        /// Where the pointer is, in the node's coordinates.
        pos: Pos2,
        /// The button that pressed.
        button: PointerButton,
        /// The modifiers held.
        mods: Mods,
        /// The part of the node the press went down on: the ui-rt part id of its kept shape, 0 for
        /// the node's own shape.
        part: u64,
        /// The press, with its origin in the node's coordinates.
        start: PressStart,
    },
    /// A secondary click no shape sensing `CONTEXT_CLICK` took, over the node (ui-rt `Event::ContextClick`): its
    /// context request, with no press phases.
    ContextClick {
        /// Where the button came up, in the node's coordinates.
        pos: Pos2,
        /// The modifiers held.
        mods: Mods,
        /// The part under the pointer: the ui-rt part id of its kept shape, 0 for the node's own shape or a node
        /// under it.
        part: u64,
    },
    /// An assistive technology's action on the node or one of its sub-nodes.
    Access(super::access::AccessAction),
    /// The drag the node started ended.
    DragEnd(DragOutcome),
    /// A payload the node takes (its drop rule, or a type its run asked for with `Pointer::drop_target`) was
    /// dropped on it: the pointer in window coordinates (`None` for an OS drop with no position) and the keys held.
    Drop {
        /// The drag's payload.
        data: DragData,
        /// Where it was dropped, in window coordinates.
        pos: Option<Pos2>,
        /// The keys held, which pick the drop operation.
        mods: Mods,
    },
    /// A drag whose payload the node's run asked for (`Pointer::drop_target`) moved over the node: the pointer in
    /// window coordinates and the keys held. Every move runs the node, so its marks follow the pointer.
    DragOver {
        /// The drag's payload.
        data: DragData,
        /// The pointer, in window coordinates.
        pos: Pos2,
        /// The keys held.
        mods: Mods,
    },
    /// An intent the key stage took for the focused node (`super::keys`): from a key press, or typed
    /// or pasted text. The run reads the queued intents through `Cx::intents`.
    Intent {
        /// The intent.
        intent: Intent,
        /// A horizontal arrow sent it: the run reads its move in the node's direction.
        horizontal: bool,
        /// Shift was held at the press.
        shift: bool,
    },
    /// A press a recorder (`OwnerClass::Recorder`) or a claim (`KeyUse::claims`) took, as a chord.
    Chord(Chord),
    /// Text the clipboard delivered to the focused text part (an editor's Paste).
    Paste(std::sync::Arc<str>),
    /// An arrow press as a nudge of the node's content (`KeyUse::nudge`): its unit direction.
    Nudge {
        /// The unit direction.
        direction: Vec2,
        /// The modifiers held.
        mods: Mods,
    },
    /// Input method input for the node's editor ([`super::ime`]): a preedit, or a commit, whose text
    /// follows as an `Intent::Text`.
    Ime(EditorInput),
    /// The node is its window's close guard and the window was asked to close.
    Close(craft_ui_rt::CloseReason),
    /// The node gained or lost key focus, and why: the next run's `Response::gained_focus` and
    /// `lost_focus`, and a text part's `left_by_tab`. Queued without marking the node.
    Focus {
        /// Gained (`true`) or lost.
        gained: bool,
        /// What moved the focus.
        cause: craft_ui_rt::FocusCause,
    },
    /// A wheel step the node's wheel shape took, in points by its `wheel_notch`.
    Wheel(craft_behavior::Wheel),
    /// A menu key the window root routed to its menu bar node (F10, a lone Alt, an Alt mnemonic).
    Menu(crate::runtime::keys::MenuKey),
    /// A lone Alt the window root routed to this node, the first that claims it ([`LoneAltClaims`]).
    LoneAlt,
    /// A primary press outside this focused node left it the focus and held its draft: the press went down on a part
    /// declared `holds_drafts` or in a popup above the node (ui-rt `Event::PressKept` with `holds`).
    HeldPress,
    /// A primary press outside this focused text stop would have taken its focus, but a node above that keeps the
    /// focus on such presses kept it (a trapping scope): the draft commits and the focus stays (ui-rt
    /// `Event::PressKept` with `commits`).
    KeptPress,
    /// A reveal a child of a container that owns its body's scroll asked for, in window coordinates (`Focus::take_reveal`).
    Reveal(craft_ui_rt::Rect),
    /// A press phase a node under a collection took (a band row's node, or a part one of its children declares),
    /// queued on the collection through its [`DescendantWatch`]. Every phase but the moves of a drag.
    DescendantPress {
        /// The node that took the press.
        owner: Id,
        /// The part of `owner` the press went down on; `None` for its own shape.
        part: Option<PartRef>,
        /// The phase.
        gesture: Gesture,
        /// Where the pointer is, in the collection's coordinates.
        pos: Pos2,
        /// The sense of the pressed part (or of `owner`'s own shape).
        sense: Sense,
        /// The modifier sets the pressed part claims (all modified for `owner`'s own shape).
        claims: craft_behavior::ModClaims,
        /// The keys held at the phase.
        mods: craft_keymap::Mods,
    },
    /// Two or more fingers tapped together on the node (ui-rt's touch tracker), around a window point:
    /// `Pointer::take_multi_tap`.
    MultiTap(craft_behavior::MultiTap),
    /// A context request a node under this one made (a secondary click, the Menu key, an item's menu request),
    /// queued through its [`DescendantWatch`] for `Cx::context_requests`. A collection also queues a request its
    /// item content made after its own context step under its own id, so its next run makes it its own request.
    ContextRequest {
        /// The node that asked.
        id: Id,
        /// Where its menu opens, in window coordinates.
        rect: Rect,
    },
}

/// The window's menu bar, as the window root provides it to every node of the window: the node that registered as
/// the bar (`Focus::register_menu_bar`), the menu keys routed to it since its last run, and the stop F10 took the
/// focus from, which Escape on the bar gives it back to and whose text part keeps its selection meanwhile.
#[derive(Clone, Default)]
pub(crate) struct MenuBar(std::rc::Rc<std::cell::RefCell<MenuBarState>>);

#[derive(Default)]
struct MenuBarState {
    /// The bar's node, and whether it registered by claim (no mnemonic letters of its own).
    bar: Option<(NodeId, bool)>,
    keys: Vec<crate::runtime::keys::MenuKey>,
    returns_to: Option<NodeId>,
}

impl MenuBar {
    /// The menu keys routed to the node since its last run, when it is the bar: they join the run's input.
    pub(crate) fn take(cx: &craft_ui_rt::BuildCx<'_>) -> Vec<NodeInput> {
        let Some(bar) = cx.provided::<MenuBar>() else { return Vec::new() };
        let mut state = bar.0.borrow_mut();
        if state.bar.is_none_or(|(own, _)| own != cx.node()) {
            return Vec::new();
        }
        state.keys.drain(..).map(NodeInput::Menu).collect()
    }

    /// After a run: registers the node as the bar (`claims`: by claim) or, when the run registered nothing, forgets it
    /// if it was the bar.
    pub(crate) fn register(registered: Option<bool>, cx: &craft_ui_rt::BuildCx<'_>) {
        let Some(bar) = cx.provided::<MenuBar>() else { return };
        let node = cx.node();
        let mut state = bar.0.borrow_mut();
        match registered {
            Some(claims) => state.bar = Some((node, claims)),
            None if state.bar.is_some_and(|(own, _)| own == node) => state.bar = None,
            None => {}
        }
    }

    /// The stop the bar took the focus from, while the focus is on the bar or in what it opened (`within`).
    pub(crate) fn returns_to(&self, within: impl Fn(NodeId) -> bool) -> Option<NodeId> {
        let state = self.0.borrow();
        state.bar.filter(|(bar, _)| within(*bar)).and(state.returns_to)
    }

    /// Where a menu pick returns the focus: the stop the bar took it from when the pick's walk out of the menus ends
    /// on the bar (`to`), else `to`.
    pub(crate) fn past_bar(cx: &craft_ui_rt::BuildCx<'_>, to: NodeId) -> NodeId {
        let Some(menu) = cx.provided::<MenuBar>() else { return to };
        let mut state = menu.0.borrow_mut();
        match state.bar {
            Some((bar, _)) if bar == to => state.returns_to.take().filter(|back| cx.runtime().window_rect(*back).is_some()).unwrap_or(to),
            _ => to,
        }
    }

    /// A lone Alt off a Mac (spec 9.7) focuses the bar as F10 does. ui-rt routes it as it routes a key, so a focused
    /// field that holds drafts takes it first.
    pub(crate) fn lone_alt(cx: &mut EventCx<'_>) -> Handled {
        let Some(menu) = cx.provided::<MenuBar>() else { return Handled::No };
        let Some((bar, _)) = menu.0.borrow().bar else { return Handled::No };
        let mac = cx.provided::<crate::contract::context::Context>().is_some_and(|ctx| ctx.os().is_mac());
        if mac || cx.window_rect(bar).is_none() {
            return Handled::No;
        }
        Self::focus_bar(&menu, cx, bar);
        Handled::Yes
    }

    /// Moves the focus to the bar, remembering the stop it left, and routes `MenuKey::Focus` to it.
    fn focus_bar(menu: &MenuBar, cx: &mut EventCx<'_>, bar: NodeId) {
        let focused = cx.focused();
        if focused != Some(bar) {
            menu.0.borrow_mut().returns_to = focused;
            cx.focus_node(bar);
        }
        menu.0.borrow_mut().keys.push(crate::runtime::keys::MenuKey::Focus);
        cx.request_build_of(bar);
    }

    /// The window root's menu keys, off the focused node's path (spec 9.7): F10 on every OS, and Alt with a letter off
    /// a Mac for a bar with mnemonics of its own, reach the bar as `NodeInput::Menu`. F10 moves the focus to the bar
    /// and remembers the stop it left; Escape with the focus on the bar itself gives it back. A lone Alt reaches the
    /// bar through [`MenuBar::lone_alt`].
    pub(crate) fn key(cx: &mut EventCx<'_>, k: &craft_ui_rt::KeyInput) -> Handled {
        let Some(menu) = cx.provided::<MenuBar>() else { return Handled::No };
        let Some((bar, claims)) = menu.0.borrow().bar else { return Handled::No };
        if !k.down || cx.window_rect(bar).is_none() {
            return Handled::No;
        }
        let plain = !(k.mods.cmd || k.mods.ctrl || k.mods.alt || k.mods.shift);
        let mac = cx.provided::<crate::contract::context::Context>().is_some_and(|ctx| ctx.os().is_mac());
        let focused = cx.focused();
        let routed = match k.key {
            craft_keymap::Key::F10 if plain => {
                Self::focus_bar(&menu, cx, bar);
                return Handled::Yes;
            }
            craft_keymap::Key::Escape if plain && focused == Some(bar) => {
                let back = menu.0.borrow_mut().returns_to.take();
                match back.filter(|to| cx.window_rect(*to).is_some()) {
                    Some(to) => cx.focus_node(to),
                    None => cx.blur(),
                }
                return Handled::Yes;
            }
            key if key.is_letter() && k.mods.alt && !(k.mods.cmd || k.mods.ctrl) && !mac && !claims => match key.name().chars().next() {
                Some(letter) => crate::runtime::keys::MenuKey::Letter(letter.to_ascii_lowercase()),
                None => return Handled::No,
            },
            _ => return Handled::No,
        };
        menu.0.borrow_mut().keys.push(routed);
        cx.request_build_of(bar);
        Handled::Yes
    }
}

/// The nodes that claim the window's lone Alt (`Focus::claim_lone_alt`: a canvas tool that acts on an Alt tap), as the
/// window root provides it to every node of the window, and the taps routed to them since their last run. A claim
/// takes the lone Alt on every OS before the menu bar does; a focused field that holds drafts takes it before both.
#[derive(Clone, Default)]
pub(crate) struct LoneAltClaims(std::rc::Rc<std::cell::RefCell<AltClaimsState>>);

#[derive(Default)]
struct AltClaimsState {
    /// The claimers, in the order they first claimed.
    claims: Vec<NodeId>,
    /// The claimer a lone Alt was routed to and that has not run since.
    tapped: Option<NodeId>,
}

impl LoneAltClaims {
    /// The lone Alt routed to the node since its last run: it joins the run's input.
    pub(crate) fn take(cx: &craft_ui_rt::BuildCx<'_>) -> Option<NodeInput> {
        let claims = cx.provided::<LoneAltClaims>()?;
        let mut state = claims.0.borrow_mut();
        (state.tapped == Some(cx.node())).then(|| state.tapped = None).map(|()| NodeInput::LoneAlt)
    }

    /// After a run: the node claims the lone Alt when the run claimed it, and gives up its claim when it did not.
    pub(crate) fn register(claims: bool, cx: &craft_ui_rt::BuildCx<'_>) {
        let Some(list) = cx.provided::<LoneAltClaims>() else { return };
        let node = cx.node();
        let mut state = list.0.borrow_mut();
        let at = state.claims.iter().position(|claimer| *claimer == node);
        match (claims, at) {
            (true, None) => state.claims.push(node),
            (false, Some(at)) => {
                state.claims.remove(at);
            }
            _ => {}
        }
    }

    /// The window root's lone Alt: routed to the first claimer still shown, which builds for it.
    pub(crate) fn lone_alt(cx: &mut EventCx<'_>) -> Handled {
        let Some(list) = cx.provided::<LoneAltClaims>() else { return Handled::No };
        let claimer = {
            let mut state = list.0.borrow_mut();
            state.claims.retain(|node| cx.window_rect(*node).is_some());
            state.claims.first().copied()
        };
        let Some(claimer) = claimer else { return Handled::No };
        list.0.borrow_mut().tapped = Some(claimer);
        cx.request_build_of(claimer);
        Handled::Yes
    }
}

/// What the nodes under a node do that it watches, for its next run: the presses its rows and their parts take (a
/// collection, [`NodeInput::DescendantPress`]) and the context requests they make (a node whose run reads
/// `Cx::context_requests`, [`NodeInput::ContextRequest`]). The node provides it to what it shows; a node under it
/// queues what the watch takes and marks it, so a press a row's part wins still moves the collection's lead, and a
/// secondary click on a control reaches the region around it.
#[derive(Clone)]
pub(crate) struct DescendantWatch {
    node: NodeId,
    shared: std::rc::Rc<WatchShared>,
}

/// Which presses of the nodes under it a node watches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PressWatch {
    None,
    /// Queued for the node's next run (a collection shown with an item fn).
    Run,
    /// Handed to the node at event time, for its instance (a collection on the model).
    Now,
}

#[derive(Default)]
struct WatchShared {
    /// The watch takes presses (a collection).
    presses: std::cell::Cell<bool>,
    /// The watch takes presses at event time (`PressWatch::Now`).
    now: std::cell::Cell<bool>,
    /// The press a part under the collection claimed, handed to it with the event (`DescendantWatch::hand_on`): the
    /// node that took it, its part, and the part's sense and claims.
    claim: std::cell::Cell<Option<(Id, Option<PartRef>, Sense, craft_behavior::ModClaims)>>,
    /// The watch takes context requests (the last run read `Cx::context_requests`).
    context: std::cell::Cell<bool>,
    queue: std::cell::RefCell<Vec<NodeInput>>,
}

impl DescendantWatch {
    /// Provides the node's watch to what it shows in this build, when it watches anything: `presses` for a collection,
    /// context requests when its last run read them (`Kept::context_watch`). A container provides it before its body
    /// builds, a collection before its item content.
    pub(crate) fn provide(kept: &mut Kept, cx: &mut craft_ui_rt::BuildCx<'_>, watch: PressWatch) {
        let (presses, now) = (watch != PressWatch::None, watch == PressWatch::Now);
        let context = kept.context_watch;
        if let Some(watch) = &kept.watch {
            // A provided watch that takes nothing any more is passed over by the nodes under it.
            watch.shared.presses.set(presses);
            watch.shared.now.set(now);
            watch.shared.context.set(context);
        }
        if !(presses || context) {
            return;
        }
        let node = cx.node();
        let watch = kept.watch.get_or_insert_with(|| DescendantWatch { node, shared: Default::default() });
        watch.shared.presses.set(presses);
        watch.shared.now.set(now);
        watch.shared.context.set(context);
        let watch = watch.clone();
        cx.provide(watch);
    }

    /// The collection whose watch takes presses around the node being built: a band row hands its own presses to it.
    pub(crate) fn press_owner(cx: &craft_ui_rt::BuildCx<'_>) -> Option<NodeId> {
        cx.provided_above::<DescendantWatch>(cx.node()).filter(|watch| watch.shared.presses.get()).map(|watch| watch.node)
    }

    /// What was queued since the node's last run, oldest first.
    pub(crate) fn take(kept: &Kept) -> Vec<NodeInput> {
        kept.watch.as_ref().map(|watch| std::mem::take(&mut *watch.shared.queue.borrow_mut())).unwrap_or_default()
    }

    /// After a build of the watching node that left something queued (a request a node in its body or item content
    /// made while it built, which marking would not have built again): the node builds again in this frame and takes
    /// it as input. Nothing is queued in a frame without requests.
    pub(crate) fn after_build(kept: &Kept, cx: &mut craft_ui_rt::BuildCx<'_>) {
        if Self::queued(kept) {
            cx.rebuild();
        }
    }

    /// Whether a node under the watching node queued a request since its last run.
    pub(crate) fn queued(kept: &Kept) -> bool {
        kept.watch.as_ref().is_some_and(|watch| !watch.shared.queue.borrow().is_empty())
    }

    /// Queues a press phase the node `cx` handles on every collection above it, nearest first, so a press inside a
    /// nested collection (on its own shape or on one of its rows) still moves each outer collection's lead. A
    /// collection also queues the presses on its own parts (a section row's part) on its own watch, as it sees the
    /// presses on its rows' parts. A collection on the model takes the press at once instead (`hand_on`), and notes it
    /// on the collections above itself.
    fn note(kept: &mut Kept, cx: &mut EventCx<'_>, p: &PointerInput, part: u64) {
        if matches!(p.gesture, Gesture::Drag { .. }) {
            return;
        }
        let pressed = kept.parts.iter().find(|kp| part != 0 && kp.id == part).map(|kp| kp.part);
        let (sense, claims) = (kept.sense_of(part), kept.claims_of(part));
        if pressed.is_some()
            && let Some(own) = kept.watch.as_ref().filter(|own| own.shared.presses.get())
        {
            own.queue_press(cx, kept.id, pressed, p, (sense, claims));
        }
        let mut from = cx.node();
        while let Some(watch) = cx.provided_above::<DescendantWatch>(from) {
            if watch.shared.presses.get() {
                if watch.shared.now.get() {
                    watch.hand_on(kept, cx, p, pressed, (sense, claims));
                    break;
                }
                watch.queue_press(cx, kept.id, pressed, p, (sense, claims));
            }
            from = watch.node;
        }
    }

    /// Hands a press phase the node `kept` took to this watch's collection on the model, at once. The pressed part (or
    /// node) handles the press and keeps it: the collection moves its lead to the row at the press and picks nothing.
    /// A press on a part that picks its item (`Sense::PICKS_ITEM`: a thumbnail) with a modifier set the part does not
    /// claim (`PartBuilder::claims`; a plain press is never claimed) is the row's too: its press and its end go on to
    /// the collection as a press on the row, whose instance picks it by its rules.
    fn hand_on(
        &self,
        kept: &mut Kept,
        cx: &mut EventCx<'_>,
        p: &PointerInput,
        part: Option<PartRef>,
        (sense, claims): (Sense, craft_behavior::ModClaims),
    ) {
        match p.gesture {
            Gesture::Down { .. } => {
                let picks = sense.contains(Sense::PICKS_ITEM) && !claims.contains(p.mods);
                kept.press_handed = picks;
                if !picks {
                    self.shared.claim.set(Some((kept.id, part, sense, claims)));
                }
                cx.forward_as(self.node, Event::Pointer(*p));
            }
            Gesture::Up { .. } | Gesture::Cancel(_) if std::mem::take(&mut kept.press_handed) => cx.forward_as(self.node, Event::Pointer(*p)),
            _ => {}
        }
    }

    /// The nearest collection on the model above the node `cx` handles an event for.
    fn model_owner(cx: &mut EventCx<'_>) -> Option<NodeId> {
        let mut from = cx.node();
        while let Some(watch) = cx.provided_above::<DescendantWatch>(from) {
            if watch.shared.presses.get() && watch.shared.now.get() {
                return Some(watch.node);
            }
            from = watch.node;
        }
        None
    }

    /// The press a part under the collection `kept` claimed, handed on with this event (`hand_on`).
    fn take_claim(kept: &Kept, cx: &EventCx<'_>) -> Option<(Id, Option<PartRef>, Sense, craft_behavior::ModClaims)> {
        cx.forwarded_from()?;
        kept.watch.as_ref()?.shared.claim.take()
    }

    /// Queues one press phase `owner` took on this watch's collection and marks it to build.
    fn queue_press(
        &self,
        cx: &mut EventCx<'_>,
        owner: Id,
        part: Option<PartRef>,
        p: &PointerInput,
        (sense, claims): (Sense, craft_behavior::ModClaims),
    ) {
        let Some(origin) = cx.window_rect(self.node).map(|rect| rect.min) else { return };
        let input = NodeInput::DescendantPress { owner, part, gesture: p.gesture, pos: Pos2::ZERO + (p.pos - origin), sense, claims, mods: p.mods };
        self.shared.queue.borrow_mut().push(input);
        cx.request_build_of(self.node);
    }

    /// Queues the context requests the node `cx` builds made in its run on every watch above it that takes them,
    /// nearest first. A watcher whose build is under way (the request came from its body) takes them in that run or,
    /// when the run is past its input, in the build [`Self::after_build`] asks for; any other is marked.
    pub(crate) fn note_context(cx: &mut craft_ui_rt::BuildCx<'_>, requests: &[(Id, Rect)]) {
        if requests.is_empty() {
            return;
        }
        let mut from = cx.node();
        while let Some(watch) = cx.provided_above::<DescendantWatch>(from) {
            if watch.shared.context.get() {
                let mut queue = watch.shared.queue.borrow_mut();
                queue.extend(requests.iter().map(|&(id, rect)| NodeInput::ContextRequest { id, rect }));
                drop(queue);
                if !cx.is_building(watch.node) {
                    cx.request_build_of(watch.node);
                }
            }
            from = watch.node;
        }
    }
}

/// The room a node was shown in. A node shown in other room runs again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Place {
    pub(crate) room: Vec2,
}

/// A child's place in its owner, as the owner's build laid it out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    pub(crate) node: NodeId,
    pub(crate) offset: Vec2,
    pub(crate) size: Vec2,
}

/// One recorded paint of a node: its lists under and over its children, and the pointer facts their state-keyed values
/// vary by, which the node's paint reads.
#[derive(Clone, Debug)]
pub(crate) struct PaintLook {
    pub(crate) content: DisplayList,
    pub(crate) overlay: DisplayList,
    pub(crate) varies: craft_ui_rt::Varies,
}

impl PaintLook {
    /// The paint of `content` and `overlay`; a press look shows only on a node that takes presses (`takes_press`).
    pub(crate) fn new(content: DisplayList, overlay: DisplayList, takes_press: bool) -> PaintLook {
        let mut varies = content.varies().or(overlay.varies());
        varies.press &= takes_press;
        PaintLook { content, overlay, varies }
    }
}

/// The most looks a node keeps: one per combination of the most paint facts it reads.
const MAX_KEPT_LOOKS: usize = 1 << crate::style::MAX_FACTS;

/// A node's recorded paint: one look per combination of the paint facts (`Kept::facts`) it was recorded under
/// (contract-rt 8). Each look keeps the facts its recording read and their values then, and shows while those facts
/// hold those values. A run records the look of the combination now and drops the others; a write that flips a fact
/// to a combination no look covers queues `LOOK` (`ComponentNode::paint_holds`), and the node records that look alone
/// in the frame's build (`run::record_look`).
#[derive(Clone, Debug)]
pub(crate) struct Painted {
    /// `(read, values, look)`: the facts the look's recording read (a bit per fact) and their values then.
    looks: smallvec::SmallVec<[(u8, u8, PaintLook); 2]>,
}

impl Painted {
    /// The paint a run recorded with the facts `values` holding, of which its recording read `read`.
    pub(crate) fn new(read: u8, values: u8, look: PaintLook) -> Painted {
        Painted { looks: smallvec::smallvec![(read, values & read, look)] }
    }

    /// Adds the look recorded with the facts `values` holding, of which its recording read `read`.
    pub(crate) fn add(&mut self, read: u8, values: u8, look: PaintLook) {
        let values = values & read;
        self.looks.retain(|(r, v, _)| (*r, *v) != (read, values));
        if self.looks.len() >= MAX_KEPT_LOOKS {
            // The run's look stays; the oldest recorded after it goes.
            self.looks.remove(1);
        }
        self.looks.push((read, values, look));
    }

    /// The look for the paint facts `now` (a bit per fact), if one is kept.
    pub(crate) fn look(&self, now: u8) -> Option<&PaintLook> {
        self.looks.iter().find(|(read, values, _)| now & read == *values).map(|(_, _, look)| look)
    }

    /// The look for the paint facts `now`, or the run's when none is kept: the facts flipped after the frame's build,
    /// and the next frame records their look.
    pub(crate) fn shown(&self, now: u8) -> &PaintLook {
        self.look(now).unwrap_or(&self.looks[0].2)
    }

    /// The facts any kept look's recording read: the node's paint reads them.
    pub(crate) fn read(&self) -> u8 {
        self.looks.iter().fold(0, |read, (r, _, _)| read | r)
    }

    /// The pointer facts any kept look varies by.
    pub(crate) fn varies(&self) -> craft_ui_rt::Varies {
        self.looks.iter().fold(craft_ui_rt::Varies::default(), |varies, (_, _, look)| varies.or(look.varies))
    }
}

/// The paint facts of `facts` among `read` (a bit per fact) that `holds` says hold.
pub(crate) fn fact_bits(
    facts: &[(crate::contract::PaintFact, Option<crate::style::Flags>)],
    read: u8,
    mut holds: impl FnMut(&crate::contract::PaintFact) -> bool,
) -> u8 {
    let mut bits = 0u8;
    for (at, (fact, _)) in facts.iter().enumerate() {
        if read >> at & 1 == 1 && holds(fact) {
            bits |= 1 << at;
        }
    }
    bits
}

/// The rooms a node's size cache keeps: a measuring run's and the real run's, and one more for a
/// fill whose share moved.
const SIZE_CACHE_ROOMS: usize = 4;

/// A part `parts` declared, kept as a hit shape in the node's coordinates. Paint records it with
/// `id` as its ui-rt part id, so the presses that go down on it carry that id.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeptPart {
    pub(crate) part: PartRef,
    pub(crate) id: u64,
    pub(crate) shape: HitShape,
    pub(crate) sense: Sense,
    pub(crate) cursor: Option<craft_behavior::Cursor>,
    /// What the operating system does with a press on the part (a title bar's drag area, a caption
    /// button, a resize edge).
    pub(crate) exclusive: Option<crate::runtime::windows::WindowHit>,
    /// A press on the part holds a focused text draft (`PartBuilder::holds_drafts`): recorded as a ui-rt hold shape.
    pub(crate) holds: bool,
    /// The part was declared inactive (`PartBuilder::inactive`): it paints its data dimmed.
    pub(crate) inactive: bool,
    /// The modifier sets a press on the part claims (`PartBuilder::claims`).
    pub(crate) claims: craft_behavior::ModClaims,
    /// The modifier combinations the part takes hits under (`PartBuilder::only_with`).
    pub(crate) only: craft_behavior::ModClaims,
    /// The cursors while modifiers are held, ahead of `cursor` (`PartBuilder::cursor_with`).
    pub(crate) held_cursors: Vec<(craft_behavior::ModClaims, craft_behavior::Cursor)>,
    /// The cursor the node's paint reads in place of `cursor`; the part takes hits only while it gives one
    /// (`PartBuilder::live_cursor`).
    pub(crate) live: Option<crate::contract::LiveCursor>,
}

/// The ui-rt part id of `part`: never 0, which names the node's own shape.
pub(crate) fn part_id(part: PartRef) -> u64 {
    craft_ui_rt::hash_key(&part) | 1
}

/// The part an access request on sub-node `sub` names: a declared part (`parts`), the part of a sub-node the last run
/// reported (`subs`), or a part it claimed for a sub-node another node reports (`claimed`, `Built::claimed`).
pub(crate) fn request_part(parts: &[KeptPart], subs: &[super::access::BuiltSub], claimed: &[PartRef], sub: u64) -> Option<PartRef> {
    let declared = parts.iter().find(|p| p.id == sub).map(|p| p.part);
    declared.or_else(|| subs.iter().find(|s| s.key == sub).map(|s| s.part)).or_else(|| claimed.iter().copied().find(|part| part_id(*part) == sub))
}

/// What the last run of a node produced; the `Local` of both node elements.
pub(crate) struct Kept {
    /// The craft `Id` services key by.
    pub(crate) id: Id,
    /// The component key after the last run's writes; `None` before the first and for unkeyed types.
    pub(crate) key: Option<u128>,
    pub(crate) place: Place,
    pub(crate) size: Vec2,
    pub(crate) sense: Sense,
    /// The label's rect, in node coordinates, a control that draws only its mark offers as part of its hit target
    /// (`FieldLabel::claim`): it takes the node's own sense and lies outside the node's bounds.
    pub(crate) claim: Option<craft_ui_rt::Rect>,
    /// The recorded paint, a look per combination of the paint facts it was recorded under; `None` until the first
    /// run.
    pub(crate) painted: Option<Painted>,
    /// The paint facts the kept looks are keyed by, in order (bit i is fact i), each with the value flag it stands for:
    /// the node's paint reads those its looks' recordings read, and its access reads the flag facts.
    pub(crate) facts: Vec<(crate::contract::PaintFact, Option<crate::style::Flags>)>,
    /// Text the kept access node's description gains while a paint fact holds (`Access::describe_while`).
    pub(crate) access_described_while: Option<(crate::contract::PaintFact, String)>,
    /// The children the last run's paint showed, in order (15.6 rule 5): kept, or reached through the paint, while
    /// the node's outputs are kept.
    pub(crate) shown: Vec<crate::contract::paint_ui::Shown>,
    /// What the last build drew through `Ui::draw` in this node's flow, in its coordinates: shown after the look's
    /// lists under and over its children, whichever look shows (`Flow::take_drawn`).
    pub(crate) drawn: (DisplayList, DisplayList),
    pub(crate) parts: Vec<KeptPart>,
    pub(crate) access: Option<accesskit::Node>,
    /// The sub-nodes of the access node; empty with it.
    pub(crate) access_subs: Vec<super::access::BuiltSub>,
    /// The parts other nodes report sub-nodes for, whose requests reach this node (`Built::claimed`).
    pub(crate) access_claimed: Vec<PartRef>,
    /// The control folded into the node's access node (`PaintUi::inner`), which the node stands for.
    pub(crate) access_stands: Option<NodeId>,
    /// The node is its collection's lead row: assistive technologies see it as focused while the collection holds
    /// focus (AccessKit has no active descendant).
    pub(crate) access_active: bool,
    pub(crate) queue: Vec<NodeInput>,
    /// The component's retained instance (`CxCore::instance`): it takes input in the event phase.
    pub(crate) instance: Option<crate::contract::instance::InstanceRef>,
    /// The child node that shows the instance's own content (`Instance::paints`).
    pub(crate) instance_node: Option<NodeId>,
    /// What the instance queued for the next `show()`.
    pub(crate) delivery: crate::contract::instance::Delivery,
    /// The handlers of the last show that reached the node (`Common::handlers`).
    pub(crate) handlers: crate::contract::Handlers,
    /// A band row: the node of the collection its own presses go to. The row holds the press, so its press look is
    /// its own interaction, and hands every phase on to the collection.
    pub(crate) press_to: Option<NodeId>,
    /// A band row showed the lead at its last build.
    pub(crate) on_lead: bool,
    /// The facts a band row view gave this row at its last build (`RowFacts::give`): other facts run the row.
    pub(crate) given_facts: Option<std::sync::Arc<crate::runtime::env::ItemFacts>>,
    /// The rows of the collection on the model whose band row this node is: its place in the set is their placement's
    /// (`RowFacts::place_of`), read when its access node is built or patched.
    pub(crate) band_of: Option<super::items::RowFacts>,
    /// A band row showed the lead when its current press began (`CxCore::pressed_on_lead`).
    pub(crate) press_on_lead: bool,
    /// The current press, on a part that does not claim it, goes on to the collection on the model above as a press on
    /// its row (`DescendantWatch::hand_on`).
    pub(crate) press_handed: bool,
    pub(crate) placed: Vec<Placed>,
    /// A collection's content node on the model: its band rows, placed by their index (`RowFacts::place`).
    pub(crate) rows: Option<super::items::RowFacts>,
    /// A scope's returned value; for a shaped component node, what its last pass reported (`ShapeHooks::take_kept`).
    pub(crate) value: Option<Box<dyn Any>>,
    /// A view's props and the place it was entered at, which it restarts from (`rt/view.rs`); `None` for every other
    /// node.
    pub(crate) view: Option<Box<super::view::ViewEntry>>,
    /// A collection shown on the model: its instance and the entry it restarts from (`contract::run::ModelEntry`);
    /// `None` for every other node.
    pub(crate) collection: Option<Box<dyn RestartCollection>>,
    /// The node size cache: the size the node takes for each proposal and room it was measured or
    /// shown in since its last run. It holds while the node keeps its key and carries no mark: a
    /// measuring run asks a kept node for its size here instead of running it. A measure fills it
    /// through a shared borrow (`measure_under` reaches the node only by `peek`).
    pub(crate) sizes: std::cell::RefCell<smallvec::SmallVec<[(Proposal, Vec2, Vec2); SIZE_CACHE_ROOMS]>>,
    /// A container's last measurement of its body, reused while its key, room and content are
    /// unchanged.
    pub(crate) plan: Option<super::container::Plan>,
    /// A container node's body state (open state of a collapsing body).
    pub(crate) body: super::container::BodyKept,
    /// A container node's body memory: the shown and press slots its body keys by the body's id (`BodyCx`), shared
    /// with the real run's settle (`Inner::settle`) until the settle hands it back.
    pub(crate) body_memory: std::rc::Rc<std::cell::RefCell<super::memory::Memory>>,
    /// Whether the last real run of the body under this node met fill children; `None` before it.
    pub(crate) body_fills: Option<bool>,
    /// The node's memory slots (`Remember`, the pipeline's records), freed with the node.
    pub(crate) memory: crate::runtime::memory::MemoryStage,
    /// The window's toggle sweep record: the window root creates it, every run copies it from the
    /// flow it was shown in.
    pub(crate) sweep: Option<State<Sweep>>,
    /// The value a sweeping toggle showed at its last run (`Component::sweep_value`).
    pub(crate) toggle: Option<bool>,
    /// The press the node owns, from its `Down` to its release or cancel.
    pub(crate) press: Option<PressStart>,
    /// A drag of the node's press runs, as of the inputs its runs consumed.
    pub(crate) dragging: bool,
    /// The component's popups and whether each is open.
    pub(crate) popups: PopupStates,
    /// The component's tooltip and where it stands.
    pub(crate) tip: Option<TipKept>,
    /// What a drag from the component carries, from its last run.
    pub(crate) drag: Option<DragSource>,
    /// The payloads the component takes as drops, from its last run.
    pub(crate) drop: Option<DropRule>,
    /// A ui-rt drag session the node started is running: its press moves are the session's, not
    /// input for a run.
    pub(crate) drag_session: bool,
    /// The component answers its window's close requests, from its last run.
    pub(crate) close_guard: bool,
    /// The env cells the node's window root provided (window root only).
    pub(crate) env: Option<super::env::EnvCells>,
    /// The node's entry in its window's `Id -> NodeId` map ([`super::ids`]); it leaves the map with the node.
    pub(crate) ids: Option<super::ids::IdEntry>,
    /// The ui-rt part id of the part the open press went down on, 0 for the node's own shape.
    pub(crate) press_part: u64,
    /// The node is a window root scope: it owns the window's Tab and F6 order.
    pub(crate) window_root: bool,
    /// The command board the host gave the window root (window root only).
    pub(crate) commands: Option<super::commands::CommandBoard>,
    /// The cursor over the node's own shape, from `Component::cursor`.
    pub(crate) cursor: Option<craft_behavior::Cursor>,
    /// The drawings of the painted cursors the node and its parts name, recorded by the last run
    /// (`cursor::painted_pointers`).
    pub(crate) pointers: Vec<(craft_behavior::PaintedCursor, craft_ui_rt::PaintedPointer)>,
    /// What the paint draws a live cursor's painted value with when the last run did not draw it; `None` when no part
    /// has a live cursor (`PartBuilder::live_cursor`).
    pub(crate) live_art: Option<super::cursor::LiveArt>,
    /// The distance of one wheel line over the node (`Component::wheel_notch`).
    pub(crate) notch: craft_behavior::WheelNotch,
    /// The node registered as its window's menu bar (`Focus::register_menu_bar`), `Some(true)` when it claims a
    /// lone Alt: the window root routes F10, Alt and Alt mnemonics to it as `NodeInput::Menu`.
    pub(crate) menu_bar: Option<bool>,
    /// The node claimed its window's lone Alt in its last run (`LoneAltClaims::register`).
    pub(crate) lone_alt: bool,
    /// The window's menu bar record (window root only), provided to the window's nodes.
    pub(crate) menu: Option<MenuBar>,
    /// The window's lone-Alt claims (window root only), provided to the window's nodes.
    pub(crate) alt_claims: Option<LoneAltClaims>,
    /// The window's pending focus part (window root only), provided to the window's nodes.
    pub(crate) focus_part: Option<super::focus::PendingPart>,
    /// The component's type name and bound command, from its last run (`runtime::inspect` records them).
    pub(crate) type_name: &'static str,
    pub(crate) command: Option<craft_keymap::CommandRef>,
    /// Paint-time state: the fade between pointer looks.
    pub(crate) fade: super::motion::FadeCell,
    /// The opacity a run aimed at and its tween, evaluated at paint time.
    pub(crate) level: std::cell::RefCell<Option<super::motion::Level>>,
    /// The node's stop, scope and roving group, and its focus ring.
    pub(crate) focus: FocusKept,
    /// The node's input method state: the composition and the caret rect the platform places its
    /// candidate window at.
    pub(crate) ime: super::ime::ImeKept,
    /// A members collection's rows: one sub-list per row and pointer look (`rt/items.rs`).
    pub(crate) members: Vec<super::items::MemberLooks>,
    /// The column group reports the node's last build or run made, handed to the open groups again while it is kept.
    pub(crate) column_reports: Vec<crate::layout::Report>,
    /// The payload types the node's last run asked for (`Pointer::drop_target`, `window_drop_target`: `true` for a
    /// window-wide target): the node records drop shapes for them and takes their drags in ui-rt's routing.
    pub(crate) drop_types: smallvec::SmallVec<[(std::any::TypeId, bool); 1]>,
    /// A target of the node's last run takes OS file drops under a modal layer (`DropTarget::under_modal`).
    pub(crate) drop_under_modal: bool,
    /// The drag over the node for those types, as the last offer left it: its payload, the pointer in window
    /// coordinates and the keys held. Cleared when it leaves or drops.
    pub(crate) drag_over: Option<(DragData, Pos2, Mods)>,
    /// A collection's drop zones for that drag, as its last run found them: a move that keeps the drop result runs
    /// nothing.
    pub(crate) drop_map: Option<super::drag::SharedDropMap>,
    /// The node's last run took its page and end moves (`Focus::take_scroll_moves`): the page and end keys a focused
    /// descendant leaves bubble to it and queue as moves for its next run.
    pub(crate) scroll_owner: bool,
    /// The node's watch over the presses and context requests of the nodes under it ([`DescendantWatch`]).
    pub(crate) watch: Option<DescendantWatch>,
    /// The node's last run read the context requests of the nodes under it (`Cx::context_requests`): its watch takes
    /// them from its next build on.
    pub(crate) context_watch: bool,
    /// The chords the node captures ahead of the focused node, as its last run asked (`Focus::capture`).
    pub(crate) captures: super::keys::KeyCaptures,
    /// The node's control folds into its owner's access node: its entries leave the window's folds with the node.
    pub(crate) fold: Option<crate::runtime::access::fold::FoldEntry>,
    /// What steps 1, 2 and 4 of a leaf gave at its last kept visit, for the thin keep (`run::keep_thin`); `None` after a
    /// run or any other visit.
    pub(crate) steps: Option<KeptSteps>,
}

/// What a kept leaf's last kept visit resolved and what that resolution read: while the leaf holds its key with no mark
/// and its steps read the same inputs, a visit takes these instead of running steps 1, 2 and 4 (the thin keep,
/// contract-rt 3.3). A kept visit writes nothing, so its shown value is the one the binding still gives under the held
/// key.
pub(crate) struct KeptSteps {
    pub(crate) inputs: crate::contract::steps::StepInputs,
    pub(crate) step1: crate::contract::steps::EnvStep,
    /// The `Arc<C::Style>` step 2 gave.
    pub(crate) style: std::sync::Arc<dyn Any + Send + Sync>,
    /// The `Arc` of the value step 4 showed, and whether the binding was mixed.
    pub(crate) shown: (Option<std::sync::Arc<dyn Any + Send + Sync>>, bool),
    /// The sweep tag and text input purpose of the node's element, which a thin keep leaves as they are.
    pub(crate) element: (u64, Option<ImePurpose>),
}

impl Kept {
    /// The node is a stop whose keys, as its last run left them, hold drafts (`KeyUse::holds_drafts`).
    pub(crate) fn holds_drafts(&self) -> bool {
        self.focus.stop.is_some_and(|keys| keys.holds_drafts)
    }

    pub(crate) fn new() -> Kept {
        Kept {
            id: Id::NULL,
            ids: None,
            press_part: 0,
            key: None,
            view: None,
            collection: None,
            place: Place::default(),
            size: Vec2::ZERO,
            sense: Sense::empty(),
            claim: None,
            painted: None,
            facts: Vec::new(),
            access_described_while: None,
            shown: Vec::new(),
            drawn: (DisplayList::default(), DisplayList::default()),
            parts: Vec::new(),
            access: None,
            access_subs: Vec::new(),
            access_claimed: Vec::new(),
            access_stands: None,
            access_active: false,
            type_name: "",
            command: None,
            queue: Vec::new(),
            placed: Vec::new(),
            rows: None,
            value: None,
            sizes: Default::default(),
            plan: None,
            body: super::container::BodyKept::default(),
            body_memory: Default::default(),
            body_fills: None,
            memory: Default::default(),
            sweep: None,
            toggle: None,
            press: None,
            popups: PopupStates::new(),
            tip: None,
            drag: None,
            drop: None,
            drag_session: false,
            close_guard: false,
            dragging: false,
            env: None,
            window_root: false,
            commands: None,
            cursor: None,
            pointers: Vec::new(),
            live_art: None,
            notch: craft_behavior::WheelNotch::DEFAULT,
            menu_bar: None,
            lone_alt: false,
            menu: None,
            alt_claims: None,
            focus_part: None,
            fade: Default::default(),
            level: Default::default(),
            focus: FocusKept::default(),
            ime: Default::default(),
            members: Vec::new(),
            column_reports: Vec::new(),
            watch: None,
            context_watch: false,
            captures: Default::default(),
            fold: None,
            steps: None,
            scroll_owner: false,
            drop_types: smallvec::SmallVec::new(),
            drop_under_modal: false,
            drag_over: None,
            drop_map: None,
            instance: None,
            instance_node: None,
            delivery: Default::default(),
            handlers: Default::default(),
            press_to: None,
            on_lead: false,
            given_facts: None,
            band_of: None,
            press_on_lead: false,
            press_handed: false,
        }
    }

    /// The node's instance when it has type `I`.
    pub(crate) fn instance_ref<I: crate::contract::Instance>(&self) -> Option<std::cell::Ref<'_, I>> {
        let cell = self.instance.as_ref()?;
        std::cell::Ref::filter_map(cell.borrow(), |boxed| boxed.as_any().downcast_ref::<I>()).ok()
    }

    /// An input for the node: its instance takes it, or the next run does, from the queue. `marks` says whether the
    /// queued input marks the node to build (a press's `Down` and a focus change are queued without marking).
    pub(crate) fn take_input(&mut self, cx: &mut EventCx<'_>, input: NodeInput, marks: bool) {
        if crate::contract::instance::offer(
            self.instance.as_ref(),
            &input,
            cx,
            (&mut self.delivery, &self.handlers, &mut self.focus.holds_escape),
            self.instance_node,
        )
        .is_some()
        {
            return;
        }
        self.queue.push(input);
        if marks {
            cx.request_build();
        }
    }

    /// The size cached for `proposal` in `room`.
    pub(crate) fn cached(&self, proposal: Proposal, room: Vec2) -> Option<Vec2> {
        self.sizes.borrow().iter().find(|(p, r, _)| *p == proposal && *r == room).map(|(_, _, size)| *size)
    }

    /// Caches `size` for `proposal` in `room`, keeping the newest few.
    pub(crate) fn cache(&self, proposal: Proposal, room: Vec2, size: Vec2) {
        let mut sizes = self.sizes.borrow_mut();
        if let Some(entry) = sizes.iter_mut().find(|(p, r, _)| *p == proposal && *r == room) {
            entry.2 = size;
            return;
        }
        if sizes.len() == SIZE_CACHE_ROOMS {
            sizes.remove(0);
        }
        sizes.push((proposal, room, size));
    }

    /// Places the children where the last build laid them out, moved by `shift` (a scroll body's
    /// offset); a child keeps its size.
    pub(crate) fn place_children(&self, cx: &mut LayoutCx<'_>, shift: Vec2) {
        for p in &self.placed {
            cx.layout_child(p.node, Constraints::tight(p.size));
            cx.place_child(p.node, p.offset - shift);
        }
        if let Some(rows) = &self.rows {
            rows.place(cx, shift);
        }
    }

    /// The sense of the node's own shape (`part` 0) or of the kept part `part`.
    fn sense_of(&self, part: u64) -> Sense {
        if part == 0 { self.sense } else { self.parts.iter().find(|p| p.id == part).map_or(Sense::empty(), |p| p.sense) }
    }

    /// The modifier sets the press on the node's own shape (`part` 0) or on the kept part `part` claims.
    fn claims_of(&self, part: u64) -> craft_behavior::ModClaims {
        if part == 0 {
            craft_behavior::ModClaims::default()
        } else {
            self.parts.iter().find(|p| p.id == part).map_or_else(Default::default, |p| p.claims)
        }
    }

    fn takes_press(&self) -> bool {
        self.sense.takes_press() || self.parts.iter().any(|p| p.sense.takes_press())
    }

    /// The node or one of its parts takes a wheel axis.
    fn takes_wheel(&self) -> bool {
        let wheel = Sense::WHEEL | Sense::WHEEL_X | Sense::WHEEL_Y | Sense::WHEEL_ZOOM;
        !self.sense.intersection(wheel).is_empty() || self.parts.iter().any(|p| !p.sense.intersection(wheel).is_empty())
    }
}

/// A shown component (leaf or container). Its hooks run in its owner's build; this element replays
/// their outputs in ui-rt's phases.
pub(crate) struct ComponentNode {
    pub(crate) key: u64,
    /// The toggle sweep group of a sweeping toggle (its flow's id), 0 otherwise.
    pub(crate) tag: u64,
    /// The component takes text input while focused (`Component::text_input`): ui-rt runs a
    /// platform IME session for it.
    pub(crate) text: Option<ImePurpose>,
}

impl Element for ComponentNode {
    type Output = ();
    type Local = Kept;

    fn props_key(&self) -> u64 {
        self.key
    }

    fn init(&self, _: &mut craft_ui_rt::BuildCx<'_>) -> Kept {
        Kept::new()
    }

    /// A collection shown on the model restarts alone on its kept instance (`RestartCollection`).
    fn restart(&self, kept: &mut Kept, app: &mut dyn Any, cx: &mut craft_ui_rt::BuildCx<'_>, state: craft_ui_rt::InlineState) {
        match kept.collection.take() {
            Some(entry) => entry.restart(kept, app, cx, state),
            None => cx.keep_children(),
        }
    }

    /// A kept look covers the paint facts now, peeked: a flip to a combination none covers records that look in the
    /// frame's build (`run::record_look`).
    fn paint_holds(&self, kept: &Kept, store: &craft_ui_rt::Store) -> bool {
        let Some(painted) = &kept.painted else { return true };
        let read = painted.read();
        read == 0 || painted.look(fact_bits(&kept.facts, read, |fact| fact.peek(store))).is_some()
    }

    fn layout(&self, kept: &mut Kept, cx: &mut LayoutCx<'_>, _: Constraints) -> Vec2 {
        kept.place_children(cx, Vec2::ZERO);
        kept.size
    }

    /// Its size is decided in the build.
    fn relayout_boundary(&self) -> bool {
        true
    }

    fn tag(&self) -> u64 {
        self.tag
    }

    /// The node is a stop as its last run left it (`FocusKept::stop`): its own Tab stop, or a press-only stop while it
    /// shows selection parts. ui-rt focuses it on a press and falls back to it when focus inside it goes.
    fn focusable(&self, kept: &Kept) -> bool {
        kept.focus.stop.is_some()
    }

    /// The stop's keys as its last run left them hold drafts (`KeyUse::holds_drafts`): ui-rt keeps its focus on a
    /// press that holds drafts, whatever shape takes the press.
    fn holds_drafts(&self, kept: &Kept) -> bool {
        kept.holds_drafts()
    }

    fn releases_focus(&self, kept: &Kept) -> bool {
        kept.focus.releases_focus()
    }

    /// A band row's own shape hands its presses on to its collection (`Kept::press_to`), which a press focuses. A press
    /// on one of the row's parts focuses the collection too, as a press on the row does, unless the part takes the focus
    /// itself or keeps it where it is.
    fn press_focus(&self, kept: &Kept, part: u64) -> Option<craft_ui_rt::NodeId> {
        kept.press_to.filter(|_| part == 0 || !kept.sense_of(part).intersects(Sense::TAKE_FOCUS | Sense::KEEP_FOCUS))
    }

    fn text_input(&self) -> Option<ImePurpose> {
        self.text
    }

    /// The caret rect in the node's coordinates: where the editor instance last placed it (an edit it took at event
    /// time moves it), else the one the last run reported (`Cx::ime_cursor`).
    fn ime_cursor(&self, kept: &Kept) -> Option<Rect> {
        kept.instance_ref::<crate::contract::text::EditorInstance>().and_then(|editor| editor.ime_caret()).or_else(|| kept.ime.caret())
    }

    fn ime_surrounding(&self, kept: &Kept, since: Option<u64>) -> Option<craft_ui_rt::ImeSurrounding> {
        kept.ime.surrounding_since(since)
    }

    /// Shows the kept looks for the node's pointer state (reading it only when the variants differ),
    /// fades between them and tweens the node's opacity at the frame's time ([`super::motion`]), and
    /// re-records the kept hit shapes: the node's own, then its parts above it.
    fn paint(&self, kept: &Kept, cx: &mut PaintCx<'_>) {
        // Each fact is read only when the paint's values vary by it, so a press does not repaint a node
        // whose values have no press look, and a paint with no state-keyed value reads nothing.
        let varies = kept.painted.as_ref().map(Painted::varies).unwrap_or_default();
        let node = if varies.press && cx.interaction_fact(InteractFact::Pressed) {
            Pointer::Press
        } else if (varies.hover || varies.press) && cx.interaction_fact(InteractFact::Hovered) {
            Pointer::Hover
        } else {
            Pointer::Rest
        };
        // A part's look reads the node's hovered part and the part that holds the press, each only when a value or a
        // shown part follows it.
        let hovered = if varies.part_hover || varies.part_press { cx.hovered_part() } else { None };
        let pressed = if varies.part_press { cx.pressed_part() } else { None };
        // The paint facts are read as the pointer facts are: each only when a kept look's recording read it, so a
        // write that flips it repaints the node and runs nothing (a look not kept yet was recorded in the frame's build,
        // `paint_holds`).
        let read = kept.painted.as_ref().map_or(0, Painted::read);
        let facts = fact_bits(&kept.facts, read, |fact| fact.read(cx));
        super::motion::paint_level(kept, cx);
        super::motion::paint_looks(kept, cx, craft_ui_rt::Pointed { node, hovered, pressed, facts });
        paint_drawn(kept, cx);
        if !kept.members.is_empty() {
            // Member rows: each row's sub-list for the pointer's place; the read flips only when the
            // hovered row or part changes, and the press is read only while a row is hovered.
            let hovered = cx.hovered_part();
            let pressed = hovered.is_some() && cx.interaction_fact(InteractFact::Pressed);
            let pressed_part = if pressed && kept.members.iter().any(|row| row.varies.part_press) { cx.pressed_part() } else { None };
            for (list, at) in super::items::member_lists(&kept.members, hovered, pressed, pressed_part) {
                cx.extend_at(list, at);
            }
        }
        super::cursor::record_own_shape(kept, cx);
        if let Some(claim) = kept.claim.filter(|_| !kept.sense.is_empty()) {
            cx.hit(HitShape::Rect(claim), kept.sense, 0);
        }
        if kept.close_guard {
            cx.close_guard();
        }
        for p in kept.parts.iter().chain(kept.members.iter().flat_map(|row| &row.parts)) {
            if let Some(hit) = p.exclusive {
                cx.window_zone(p.shape, super::windows::zone_tag(hit));
            }
            if p.holds {
                cx.holds_drafts(p.shape);
            }
            super::cursor::record_part(kept, cx, p);
        }
        if kept.drop.is_some() || kept.drop_types.iter().any(|(_, window)| !window) {
            let shape = HitShape::Rect(cx.bounds());
            match kept.drop_under_modal {
                true => cx.drop_target_under_modal(shape, 0),
                false => cx.drop_target(shape, 0),
            }
        }
        if kept.drop_types.iter().any(|(_, window)| *window) {
            match kept.drop_under_modal {
                true => cx.window_drop_target_under_modal(),
                false => cx.window_drop_target(),
            }
        }
        // The ring reads only the focus-visible fact: a focus move repaints the node, a hover does not.
        if let Some(ring) = kept.focus.ring
            && cx.interaction_fact(InteractFact::FocusVisible)
        {
            let bounds = cx.bounds();
            kept.focus.ring_shape.draw(cx, ring, bounds);
        }
    }

    /// Queues what the next run consumes and marks the node, which marks the path to its window
    /// root. A press's `Down` is queued without marking unless the part it went down on sets its
    /// value on press. Keys and focus requests go through the key stage and the focus service.
    fn event(&self, kept: &mut Kept, cx: &mut EventCx<'_>, ev: &Event) -> Handled {
        match ev {
            Event::Focus { gained: on, cause } => {
                if kept.focus.stop.is_some() {
                    kept.take_input(cx, NodeInput::Focus { gained: *on, cause: *cause }, false);
                }
                kept.focus.entered = *on && *cause == craft_ui_rt::FocusCause::Entered;
                if *on {
                    kept.focus.took_focus();
                    // A move from another node that named one of this node's parts.
                    if let Some(part) = super::focus::PendingPart::take(cx) {
                        kept.focus.part = Some(part);
                    }
                } else {
                    super::ime::focus_left(kept, cx);
                }
                // The window's edit commands resolve against the focused stop's edits (#3569). A move
                // clears them on the node that loses focus, then the node that gains it writes its own.
                if let Some(ctx) = cx.provided::<crate::contract::context::Context>() {
                    let edits = if *on { super::commands::FocusedEdits::of(kept.focus.stop) } else { super::commands::FocusedEdits::NONE };
                    super::commands::FocusedEdits::set(&ctx, cx, edits);
                }
                Handled::Yes
            }
            Event::Text(_) | Event::ImePreedit { .. } | Event::ImeCommit(_) | Event::Paste(_) => super::ime::event(self.text.is_some(), kept, cx, ev),
            Event::Key(k) => self.key(kept, cx, k),
            // Only a node that holds drafts acts on a held press: the run shows the draft as its value would.
            // A press a keep-focus node kept: a text stop ends its draft as a focus loss would.
            Event::PressKept { commits: true, .. } if kept.focus.text => {
                kept.take_input(cx, NodeInput::KeptPress, true);
                Handled::Yes
            }
            Event::PressKept { holds: true, .. } if kept.holds_drafts() => {
                kept.take_input(cx, NodeInput::HeldPress, true);
                Handled::Yes
            }
            // A lone Alt in a field that holds drafts would take the focus to the menu bar: the field keeps it and
            // alerts instead.
            Event::LoneAlt if kept.holds_drafts() && cx.target() == cx.node() => {
                if let Some(ctx) = cx.provided::<crate::contract::context::Context>() {
                    ctx.refuse();
                }
                Handled::Yes
            }
            Event::Access(a) if a.target == cx.node() && a.action == accesskit::Action::Focus && a.sub.is_none() => super::focus::request(kept, cx),
            Event::Hover(on) => {
                if let Some(tip) = kept.tip.as_mut() {
                    tip.hover(*on, cx);
                }
                Handled::Yes
            }
            // A secondary click no shape took over a row of a collection on the model is the collection's: its run asks
            // for the row's menu, as it does for a click over its own rows without a model.
            Event::ContextClick { .. }
                if !kept.watch.as_ref().is_some_and(|own| own.shared.now.get())
                    && let Some(collection) = DescendantWatch::model_owner(cx) =>
            {
                cx.forward_as(collection, ev.clone());
                Handled::Yes
            }
            Event::ContextClick { pos, mods, hit } => {
                let part = if hit.node == cx.node() { hit.part } else { 0 };
                let pos = cx.to_local(*pos);
                kept.take_input(cx, NodeInput::ContextClick { pos, mods: *mods, part }, true);
                Handled::Yes
            }
            Event::MultiTap(tap) => {
                kept.take_input(cx, NodeInput::MultiTap(*tap), true);
                Handled::Yes
            }
            Event::HoverPart(part) => {
                if let Some(tip) = kept.tip.as_mut() {
                    tip.hover_part(*part, cx);
                }
                Handled::Yes
            }
            Event::CloseRequested(reason) => {
                kept.take_input(cx, NodeInput::Close(*reason), true);
                Handled::Yes
            }
            Event::DragEnd(outcome) => {
                kept.drag_session = false;
                kept.take_input(cx, NodeInput::DragEnd(*outcome), true);
                Handled::Yes
            }
            Event::Drop(d) => {
                let rule = kept.drop.filter(|rule| rule.accepts(&d.data));
                // A type the run asked for: the run decides from the pointer what the drop does, so every move reaches it.
                let asked = kept.drop_types.iter().any(|(ty, _)| super::drag::carries(&d.data, *ty));
                if rule.is_none() && !asked {
                    return Handled::No;
                }
                match d.phase {
                    DropPhase::Over => {
                        if asked && let Some(pos) = d.pos {
                            kept.drag_over = Some((d.data.clone(), pos, d.mods));
                            // A collection's zones answer a move that keeps the drop result: it repaints nothing
                            // and runs nothing. Any other move runs the node with the pointer.
                            if kept.drop_map.as_ref().is_none_or(|map| map.borrow_mut().moved(cx, pos, d.mods)) {
                                kept.take_input(cx, NodeInput::DragOver { data: d.data.clone(), pos, mods: d.mods }, true);
                            }
                        }
                        let op = rule.map_or_else(|| cx.drop_operation(craft_behavior::CopyKeys::Alt), |rule| rule.op);
                        cx.accept_drop(op)
                    }
                    DropPhase::Leave => {
                        if kept.drag_over.take().is_some() {
                            cx.request_build();
                        }
                        Handled::Yes
                    }
                    DropPhase::Drop => {
                        kept.drag_over = None;
                        kept.take_input(cx, NodeInput::Drop { data: d.data.clone(), pos: d.pos, mods: d.mods }, true);
                        Handled::Yes
                    }
                }
            }
            Event::Wheel(w) if kept.takes_wheel() => {
                let wheel = NodeInput::Wheel(wheel_of(w, kept.notch, kept.size));
                kept.take_input(cx, wheel, true);
                Handled::Yes
            }
            Event::Pointer(p) if kept.takes_press() => {
                self.pointer(kept, cx, p);
                Handled::Yes
            }
            Event::Access(a) if a.target == cx.node() && !matches!(a.action, accesskit::Action::Focus | accesskit::Action::ScrollIntoView) => {
                // A sub-node another component describes and serves (a band row's toggle): the request goes there,
                // naming that component's sub-node.
                if let Some((owner, sub)) = a.sub.and_then(|key| kept.access_subs.iter().find(|s| s.key == key)).and_then(|s| s.forward)
                    && let Some(to) = kept.node_of(owner)
                {
                    cx.forward_as(to, Event::Access(craft_ui_rt::AccessInput { action: a.action, data: a.data.clone(), target: to, sub: Some(sub) }));
                    return Handled::No;
                }
                if a.action == accesskit::Action::Click && !kept.takes_press() && a.sub.is_none() {
                    return Handled::No;
                }
                let action = super::access::AccessAction { action: a.action, data: a.data.clone(), sub: a.sub };
                let input = text_access::selection_input(&kept.ime.text_runs.borrow(), &action);
                kept.take_input(cx, input.unwrap_or(NodeInput::Access(action)), true);
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn access(&self, kept: &Kept, cx: &mut AccessCx<'_>) -> Option<accesskit::Node> {
        if let Some(control) = kept.access_stands {
            cx.stand_for(control);
        }
        let flag_fact = |flag: crate::style::Flags| kept.facts.iter().find(|(_, held)| *held == Some(flag)).map(|(fact, _)| fact);
        // The lead row is the active item of its collection; a row whose lead is a paint fact reads it here (an access
        // read), so a lead move updates the access tree and runs nothing.
        let lead = flag_fact(crate::style::Flags::LEAD).map(|fact| fact.read(cx));
        if kept.access.is_some() && lead.unwrap_or(kept.access_active) {
            cx.set_active();
        }
        let mut node = kept.access.clone()?;
        kept.resolve_relations(&mut node);
        if let Some((fact, text)) = &kept.access_described_while
            && fact.read(cx)
        {
            super::access::describe(&mut node, text);
        }
        // The selection the row's paint reads as a fact: the node and the cells that carry the row's selection take it
        // as it is now (an access read), so a flip builds this node's access from what is kept and runs nothing.
        let selected = flag_fact(crate::style::Flags::SELECTED).map(|fact| fact.read(cx));
        if let Some(selected) = selected {
            super::access::follow_selected(&mut node, selected);
        }
        let mut own_text = None;
        if let Some(instance) = &kept.instance {
            let mut own = crate::contract::InstanceAccess::new(&mut node);
            instance.borrow().access_any(&mut own);
            own_text = own.take_text();
        }
        // Text facts the instance gives (an editor's after an edit it made alone) replace the run's: its text-run
        // sub-nodes, value and selection, and the runs a selection request maps back through.
        let replaced = own_text.is_some();
        for s in kept.access_subs.iter().filter(|s| !(replaced && text_access::is_run(s.part))) {
            let mut sub = s.node.clone();
            kept.resolve_relations(&mut sub);
            if let Some(selected) = selected {
                super::access::follow_selected(&mut sub, selected);
            }
            cx.sub(s.key, s.parent, sub);
        }
        if let Some((facts, origin)) = own_text {
            let mut built = super::access::Built { node, subs: Vec::new(), claimed: Vec::new(), described_while: None };
            *kept.ime.text_runs.borrow_mut() = text_access::rewrite(&mut built, &facts, cx.node(), origin);
            for s in built.subs {
                cx.sub(s.key, s.parent, s.node);
            }
            node = built.node;
        }
        // A collection's item takes its place in the set from the collection, unless its own access step set one.
        if node.position_in_set().is_none()
            && let Some(place) = kept.place()
        {
            super::access::position(&mut node, &place);
        }
        Some(node)
    }

    /// A move in its collection's set (`ids::set_place`): the item's kept node takes the new place, unless its own
    /// access step set one or it has no node of its own.
    fn patch_access(&self, kept: &Kept, node: &mut accesskit::Node) -> Option<bool> {
        if kept.access.as_ref().is_none_or(|own| own.position_in_set().is_some()) {
            return Some(false);
        }
        Some(super::access::patch_position(node, kept.place().as_ref()))
    }
}

impl ComponentNode {
    /// A key on this node's path: taken when the node is focused and its kept `KeyUse` says so,
    /// then by its roving group or its trapping scope.
    fn key(&self, kept: &mut Kept, cx: &mut EventCx<'_>, k: &craft_ui_rt::KeyInput) -> Handled {
        // A list key the text field that drives this collection handed on.
        if cx.forwarded_from().is_some() {
            return match super::keys::take_driven(&kept.focus, k) {
                Taken::Queue(input) => {
                    kept.take_input(cx, input, true);
                    Handled::Yes
                }
                _ => Handled::No,
            };
        }
        // A chord the node captures (ui-rt routes it here ahead of the focused node).
        let captured = kept.captures.take(k);
        if cx.target() == cx.node() || !matches!(captured, Taken::No) {
            // While the input method composes, its keys are the composition's.
            if kept.ime.composing() {
                return Handled::Yes;
            }
            // A text field hands its list keys to the collection it drives; one the collection declines goes on up
            // the field's path (an Enter with no lead row reaches the dialog's default button).
            if matches!(captured, Taken::No)
                && let Some(list) = super::keys::driven_list(&kept.focus, cx, k)
            {
                cx.forward_to(list);
                return Handled::No;
            }
            let taken = match captured {
                Taken::No => super::keys::take(&kept.focus, cx, k),
                captured => captured,
            };
            match taken {
                Taken::Queue(input) => {
                    kept.take_input(cx, input, true);
                    return Handled::Yes;
                }
                Taken::Held => return Handled::Yes,
                Taken::No => {}
            }
            return super::focus::trap_tab(kept, false, cx, k);
        }
        if let Handled::Yes = super::focus::rove(kept, cx, k) {
            return Handled::Yes;
        }
        if kept.scroll_owner
            && let Some(input) = super::keys::scroll_move(cx, k)
        {
            kept.take_input(cx, input, true);
            return Handled::Yes;
        }
        super::focus::trap_tab(kept, false, cx, k)
    }

    /// The press machine's phases on this node. `Down` takes the press; a sweeping toggle's drag
    /// runs the sweep instead of queuing moves.
    fn pointer(&self, kept: &mut Kept, cx: &mut EventCx<'_>, p: &PointerInput) {
        let pos = cx.to_local(p.pos);
        // A press a part under this collection (on the model) claimed: the collection's instance moves its lead to the
        // row, and the press stays the part's.
        if let Some((owner, part, sense, claims)) = DescendantWatch::take_claim(kept, cx) {
            DescendantWatch::note(kept, cx, p, 0);
            kept.take_input(cx, NodeInput::DescendantPress { owner, part, gesture: p.gesture, pos, sense, claims, mods: p.mods }, false);
            return;
        }
        let part = p.hit.filter(|h| h.node == cx.node()).map_or(0, |h| h.part);
        let start = match p.gesture {
            Gesture::Down { clicks } => {
                let start = PressStart::new(pos, p.button, cx.time(), clicks);
                kept.press = Some(start);
                kept.press_part = part;
                kept.press_on_lead = kept.on_lead;
                start
            }
            _ => kept.press.unwrap_or_else(|| PressStart::new(pos, p.button, cx.time(), 1)),
        };
        match p.gesture {
            Gesture::Down { .. } => {
                super::ime::pressed(kept, cx);
                if let Some(tip) = kept.tip.as_mut() {
                    tip.pressed(cx);
                }
            }
            // A band row's own press is its collection's: a drag of it is the collection's reorder or marquee.
            Gesture::DragStart { .. } if kept.drag.is_some() && !(part == 0 && kept.press_to.is_some()) => {
                let tokens = cx.env().tokens;
                let tokens = tokens.get(cx);
                if let Some(source) = &kept.drag {
                    kept.drag_session = cx.start_drag(source.start(&tokens));
                }
            }
            // The session moves the preview; the source does not run per move.
            Gesture::Drag { .. } if kept.drag_session => return,
            _ => {}
        }
        // A band row holds the presses on its own shape and hands every phase on to its collection, whose instance
        // takes them; the row itself does not run for them.
        if part == 0
            && let Some(collection) = kept.press_to
        {
            if matches!(p.gesture, Gesture::Up { .. } | Gesture::Cancel(_)) {
                kept.press = None;
            }
            cx.forward_as(collection, Event::Pointer(*p));
            return;
        }
        DescendantWatch::note(kept, cx, p, part);
        // A part whose phases are its collection's (`Sense::HANDED_ON`): the watch above took them, and this node
        // queues none, so the release marks nothing here.
        if kept.sense_of(part).contains(Sense::HANDED_ON) {
            if matches!(p.gesture, Gesture::Up { .. } | Gesture::Cancel(_)) {
                kept.press = None;
            }
            return;
        }
        if super::sweep::on_pointer(self.tag, kept, cx, p) {
            return;
        }
        let marks = match p.gesture {
            // A collection steps its lead and pick on the press itself, as it does for its rows' presses.
            Gesture::Down { .. } => kept.sense_of(part).contains(Sense::SETS_ON_PRESS) || kept.watch.as_ref().is_some_and(|w| w.shared.presses.get()),
            Gesture::Up { .. } | Gesture::Cancel(_) => {
                kept.press = None;
                true
            }
            Gesture::DragStart { .. } | Gesture::Drag { .. } | Gesture::LongPress => true,
        };
        kept.take_input(cx, NodeInput::Pointer { gesture: p.gesture, pos, button: p.button, mods: p.mods, part, start }, marks);
    }
}

/// A collection's node shown on the model keeps its instance and the entry it was shown at, and restarts alone from
/// them (docs/contract-rt.md 2.5).
pub(crate) trait RestartCollection {
    /// The entry as `Any`: the next show takes it back as its own type, to compare the model's inputs and replace it.
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
    /// Runs the collection alone on its kept instance with the lent `app`, at the node's laid-out place, and puts the
    /// entry back on `kept`.
    fn restart(self: Box<Self>, kept: &mut Kept, app: &mut dyn Any, cx: &mut craft_ui_rt::BuildCx<'_>, state: craft_ui_rt::InlineState);
}

/// A scope: the window root's content, a `MemoView`, a container's region. It keeps its returned value and its
/// children's places; it paints nothing and has no access node of its own. With `clip` it is as large as its parent
/// places it and clips its children to that (a collapsing body shows the moving share of its height).
pub(crate) struct ScopeNode {
    pub(crate) key: u64,
    pub(crate) clip: bool,
}

impl Element for ScopeNode {
    type Output = ();
    type Local = Kept;

    fn props_key(&self) -> u64 {
        self.key ^ u64::from(self.clip).rotate_right(1)
    }

    fn init(&self, _: &mut craft_ui_rt::BuildCx<'_>) -> Kept {
        Kept::new()
    }

    fn layout(&self, kept: &mut Kept, cx: &mut LayoutCx<'_>, constraints: Constraints) -> Vec2 {
        kept.place_children(cx, Vec2::ZERO);
        if self.clip { constraints.constrain(kept.size) } else { kept.size }
    }

    fn relayout_boundary(&self) -> bool {
        true
    }

    /// What the scope's build drew through `Ui::draw`; its children paint themselves.
    fn paint(&self, kept: &Kept, cx: &mut PaintCx<'_>) {
        if self.clip {
            let bounds = cx.bounds();
            cx.clip(bounds);
        }
        paint_drawn(kept, cx);
    }

    /// A view or a legacy entry scope restarts alone: its body on its kept props (`rt/view.rs`).
    fn restart(&self, kept: &mut Kept, app: &mut dyn Any, cx: &mut craft_ui_rt::BuildCx<'_>, state: craft_ui_rt::InlineState) {
        super::view::restart(kept, app, cx, state);
    }

    /// The window root is the last claimant on every key's path: Tab and F6, then the command the
    /// key is bound to.
    fn event(&self, kept: &mut Kept, cx: &mut EventCx<'_>, ev: &Event) -> Handled {
        match ev {
            Event::Key(k) if kept.window_root => match super::focus::window_keys(kept, cx, k) {
                Handled::No => match MenuBar::key(cx, k) {
                    Handled::No => super::commands::window_command(kept, cx, k),
                    handled => handled,
                },
                handled => handled,
            },
            Event::LoneAlt if kept.window_root => match LoneAltClaims::lone_alt(cx) {
                Handled::No => MenuBar::lone_alt(cx),
                handled => handled,
            },
            _ => Handled::No,
        }
    }
}

/// Shows what the node's last build drew through `Ui::draw`, after the lists painted before it: under the children,
/// then over them.
fn paint_drawn(kept: &Kept, cx: &mut PaintCx<'_>) {
    let (under, over) = &kept.drawn;
    if !under.is_empty() {
        cx.extend(under);
    }
    if !over.is_empty() {
        cx.over(|cx| cx.extend(over));
    }
}

/// Keeps in `kept` (a node's [`Kept::drawn`]) what its build drew through `Ui::draw`; the node paints again when it
/// draws now or drew before.
pub(crate) fn set_drawn(kept: &mut (DisplayList, DisplayList), cx: &mut craft_ui_rt::BuildCx<'_>, drawn: (DisplayList, DisplayList)) {
    let empty = |(under, over): &(DisplayList, DisplayList)| under.is_empty() && over.is_empty();
    if !(empty(&drawn) && empty(kept)) {
        cx.mark_changed();
    }
    *kept = drawn;
}

/// A wheel step as the node's run reads it (`Pointer::take_wheel`): line steps in points of the
/// node's notch, a two-finger gesture as touch pan, zoom and rotation.
fn wheel_of(w: &craft_ui_rt::WheelInput, notch: craft_behavior::WheelNotch, extent: Vec2) -> craft_behavior::Wheel {
    let (scroll, lines) = match w.unit {
        craft_behavior::WheelUnit::Line => (Vec2::new(w.delta.x * notch.points(extent.x), w.delta.y * notch.points(extent.y)), w.delta),
        _ => (w.delta, Vec2::ZERO),
    };
    let mut wheel = craft_behavior::Wheel::new(if w.touch { Vec2::ZERO } else { scroll }, w.mods, w.unit, w.phase);
    wheel.lines = lines;
    wheel.source = w.source;
    wheel.at = Some(w.pos);
    if w.touch {
        wheel.touch_pan = w.delta;
        wheel.touch_zoom = w.zoom;
        wheel.touch_rotation = w.rotation;
    } else {
        wheel.zoom = w.zoom;
        wheel.rotation = w.rotation;
    }
    wheel
}
