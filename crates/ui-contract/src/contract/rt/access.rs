//! What a component says to assistive technology, on craft-ui-rt (docs/contract-rt.md sections 5, 7
//! and 10).
//!
//! A component's `access` hook fills an [`Access`] in its run. The run turns it into one AccessKit
//! node and its sub-nodes and keeps them with the node's other outputs; ui-rt sends a node only
//! when it differs from what it sent, and builds none while the window's access tree is off. A
//! node out of view (outside a clip above it) is not in the tree; ui-rt applies that rule when it
//! walks. Actions arrive as queued input ([`AccessAction`]) on the node or sub-node they name.

use accesskit::{Action, ActionData, Node, Role as NodeRole};
use craft_behavior::PartRef;
use craft_theme::Flags;

use super::node::part_id;
pub use crate::runtime::access::{Access, GridPlace, Name, Numeric, Politeness, PopupKind, Role, SetPosition, SubNode};

/// What the run knows about a node beside its `Access`: the label a `Name::FromLabel` names it by,
/// the state flags (the only source of AccessKit states), and the actions its sense and popups give.
pub(crate) struct NodeFacts<'a> {
    pub(crate) label: &'a str,
    pub(crate) flags: Flags,
    /// The component's own selected prop, when it sets one.
    pub(crate) selected: Option<bool>,
    pub(crate) enabled: bool,
    pub(crate) clickable: bool,
    pub(crate) focusable: bool,
    /// The parts whose sense takes a press: their sub-nodes offer Click.
    pub(crate) pressable: &'a [PartRef],
    /// The node's declared parts in its own coordinates: a sub-node that sets no bounds takes its part's.
    pub(crate) parts: &'a [super::node::KeptPart],
    /// A context-menu opener ran: the node offers `ShowContextMenu`.
    pub(crate) context_menu: bool,
}

/// The node and sub-nodes a run keeps: `None` for no node (`Role::None`, or `Role::Merged` with
/// nothing of its own).
pub(crate) fn finish(mut access: Access, default: NodeRole, facts: &NodeFacts<'_>) -> Option<Built> {
    let role = match access.role {
        Some(Role::Node(role)) => role,
        Some(Role::None | Role::Merged) => return None,
        None => default,
    };
    let mut subs = Vec::with_capacity(access.nodes.len());
    let mut claimed = std::mem::take(&mut access.claims);
    for sub in std::mem::take(&mut access.nodes) {
        // A sub-node declared `Role::None` claims its part for no node: another node reports it, and the requests on
        // it still reach this node's run on that part.
        if sub.run.is_none() && sub.role == Role::None {
            claimed.push(sub.part);
            continue;
        }
        let role = match (&sub.run, sub.role) {
            (Some(_), _) => NodeRole::TextRun,
            (None, Role::Node(role)) => role,
            (None, _) => NodeRole::GenericContainer,
        };
        let mut node = Node::new(role);
        name(&mut node, &sub.name, facts.label);
        if let Some(run) = &sub.run {
            text_run(&mut node, run);
        }
        if let Some(text) = &sub.description {
            node.set_description(text.as_str());
        }
        numeric(&mut node, sub.numeric.as_ref(), sub.steps);
        if let Some(text) = &sub.value {
            node.set_value(text.as_str());
        }
        if let Some(on) = sub.expanded {
            node.set_expanded(on);
        }
        if let Some(kind) = sub.has_popup {
            node.set_has_popup(has_popup(kind));
        }
        if let Some(p) = &sub.position {
            position(&mut node, p);
        }
        grid(&mut node, &sub.grid);
        if let Some(level) = sub.level {
            node.set_level(level);
        }
        if let Some(text) = &sub.shortcut {
            node.set_keyboard_shortcut(text.as_str());
        }
        if let Some(key) = sub.access_key {
            node.set_access_key(key.to_string());
        }
        if let Some(url) = &sub.url {
            node.set_url(url.as_str());
        }
        if sub.current {
            node.set_aria_current(accesskit::AriaCurrent::True);
        }
        states(&mut node, sub.flags, None);
        actions(&mut node, &sub.custom_actions);
        let bounds = sub.bounds.or_else(|| facts.parts.iter().find(|p| p.part == sub.part).map(|p| p.shape.bounds()));
        if let Some(b) = bounds {
            node.set_bounds(accesskit::Rect::new(f64::from(b.min.x), f64::from(b.min.y), f64::from(b.max.x), f64::from(b.max.y)));
        }
        if !facts.enabled || sub.disabled {
            node.set_disabled();
        } else if facts.pressable.contains(&sub.part) || sub.forward.is_some() {
            node.add_action(Action::Click);
        }
        let forward = sub.forward.map(|(owner, part)| (owner, part_id(part)));
        subs.push(BuiltSub { key: part_id(sub.part), part: sub.part, parent: sub.under.map(part_id), node, forward });
    }
    let node = write(&access, role, facts);
    Some(Built { node, subs, claimed, described_while: access.described_while.clone() })
}

/// The AccessKit node of the component's own facts.
fn write(a: &Access, role: NodeRole, facts: &NodeFacts<'_>) -> Node {
    let mut node = Node::new(role);
    name(&mut node, &a.name, facts.label);
    let r = &a.relations;
    for id in &r.labelled_by {
        node.push_labelled_by(accesskit::NodeId(id.value()));
    }
    for id in &r.described_by {
        node.push_described_by(accesskit::NodeId(id.value()));
    }
    for id in &r.controls {
        node.push_controlled(accesskit::NodeId(id.value()));
    }
    for id in &r.flow_to {
        node.push_flow_to(accesskit::NodeId(id.value()));
    }
    if let Some(text) = &a.description {
        node.set_description(text.as_str());
    }
    if let Some(text) = &a.placeholder {
        node.set_placeholder(text.as_str());
    }
    match (&a.value, &a.unit) {
        (Some(value), Some(unit)) => node.set_value(format!("{value} {unit}")),
        (Some(value), None) => node.set_value(value.as_str()),
        _ => {}
    }
    numeric(&mut node, a.numeric.as_ref(), true);
    if let Some(on) = a.expanded {
        node.set_expanded(on);
    }
    if let Some(kind) = a.has_popup {
        node.set_has_popup(has_popup(kind));
    }
    if let Some(level) = a.level {
        node.set_level(level);
    }
    if let Some(p) = &a.position {
        position(&mut node, p);
    }
    grid(&mut node, &a.grid);
    if a.required {
        node.set_required();
    }
    if let Some(url) = &a.url {
        node.set_url(url.as_str());
    }
    if let Some(text) = a.shortcut.as_ref().filter(|_| !a.no_shortcut) {
        node.set_keyboard_shortcut(text.as_str());
    }
    if let Some(key) = a.access_key {
        node.set_access_key(key.to_string());
    }
    if let Some(color) = a.color {
        let [red, green, blue, alpha] = color.to_rgba().0;
        node.set_color_value(accesskit::Color { red, green, blue, alpha });
    }
    if let Some(politeness) = a.live {
        node.set_live(match politeness {
            Politeness::Polite => accesskit::Live::Polite,
            Politeness::Assertive => accesskit::Live::Assertive,
        });
    }
    if a.busy {
        node.set_busy();
    }
    states(&mut node, facts.flags, facts.selected);
    if !facts.enabled {
        node.set_disabled();
        return node;
    }
    if facts.clickable {
        node.add_action(Action::Click);
    }
    if facts.focusable {
        node.add_action(Action::Focus);
    }
    if facts.context_menu {
        node.add_action(Action::ShowContextMenu);
    }
    let (vertical, horizontal) = a.pans;
    if vertical {
        node.add_action(Action::ScrollUp);
        node.add_action(Action::ScrollDown);
    }
    if horizontal {
        node.add_action(Action::ScrollLeft);
        node.add_action(Action::ScrollRight);
    }
    actions(&mut node, &a.custom_actions);
    node
}

fn name(node: &mut Node, name: &Name, label: &str) {
    match name {
        Name::FromLabel if !label.is_empty() => node.set_label(label),
        Name::FromLabel => {}
        Name::Text(text) => node.set_label(text.as_str()),
        Name::Joined(texts) => node.set_label(texts.join(", ")),
        Name::LabelledBy(id) => node.push_labelled_by(accesskit::NodeId(id.value())),
        Name::Decorative => node.set_hidden(),
    }
}

/// A run of text on one line: its text as the value, and its characters' offsets, advances and direction.
fn text_run(node: &mut Node, run: &crate::runtime::access::RunFacts) {
    node.set_value(run.text.as_str());
    node.set_character_positions(run.positions.clone());
    node.set_character_widths(run.widths.clone());
    node.set_text_direction(if run.rtl { accesskit::TextDirection::RightToLeft } else { accesskit::TextDirection::LeftToRight });
}

/// A numeric value and, with a step and `steps`, the Increment and Decrement it can take.
fn numeric(node: &mut Node, n: Option<&Numeric>, steps: bool) {
    let Some(n) = n else { return };
    if let Some(value) = n.value {
        node.set_numeric_value(value);
    }
    node.set_min_numeric_value(*n.range.start());
    node.set_max_numeric_value(*n.range.end());
    if let Some(text) = &n.text {
        node.set_value(text.as_str());
    }
    node.add_action(Action::SetValue);
    let Some(step) = n.step.filter(|_| steps) else { return };
    node.set_numeric_value_step(step);
    match n.value {
        Some(value) => {
            if n.wraps || value < *n.range.end() {
                node.add_action(Action::Increment);
            }
            if n.wraps || value > *n.range.start() {
                node.add_action(Action::Decrement);
            }
        }
        None => {
            node.add_action(Action::Increment);
            node.add_action(Action::Decrement);
        }
    }
}

fn has_popup(kind: PopupKind) -> accesskit::HasPopup {
    match kind {
        PopupKind::Menu => accesskit::HasPopup::Menu,
        PopupKind::Listbox => accesskit::HasPopup::Listbox,
        PopupKind::Tree => accesskit::HasPopup::Tree,
        PopupKind::Grid => accesskit::HasPopup::Grid,
        PopupKind::Dialog => accesskit::HasPopup::Dialog,
    }
}

pub(crate) fn position(node: &mut Node, p: &SetPosition) {
    node.set_position_in_set(p.index);
    if let Some(size) = p.size {
        node.set_size_of_set(size);
    }
    if let Some(level) = p.level {
        node.set_level(level);
    }
}

/// Writes `place` into a kept node, clearing what it does not carry; returns whether the node changed.
pub(crate) fn patch_position(node: &mut Node, place: Option<&SetPosition>) -> bool {
    let before = (node.position_in_set(), node.size_of_set(), node.level());
    let after = (place.map(|p| p.index), place.and_then(|p| p.size), place.and_then(|p| p.level));
    if before == after {
        return false;
    }
    match after.0 {
        Some(index) => node.set_position_in_set(index),
        None => node.clear_position_in_set(),
    }
    match after.1 {
        Some(size) => node.set_size_of_set(size),
        None => node.clear_size_of_set(),
    }
    match after.2 {
        Some(level) => node.set_level(level),
        None => node.clear_level(),
    }
    true
}

fn grid(node: &mut Node, g: &GridPlace) {
    if let Some(v) = g.row_index {
        node.set_row_index(v);
    }
    if let Some(v) = g.row_count {
        node.set_row_count(v);
    }
    if let Some(v) = g.column_index {
        node.set_column_index(v);
    }
    if let Some(v) = g.column_count {
        node.set_column_count(v);
    }
}

/// Sets the selected state of `node` to `selected` when the node carries a row's selection: a selectable node other
/// than a check box or toggle (the row itself, its cells).
pub(crate) fn follow_selected(node: &mut Node, selected: bool) {
    if node.is_selected().is_some() && !craft_behavior::is_checkable(node.role()) {
        node.set_selected(selected);
    }
}

/// The AccessKit states of the state flags. A node whose role is checked or not, or selected or not, always carries
/// that state. `selected` is the component's own selected prop: on a node that is neither checked nor selected by its
/// role and shows no checked value, it reports as pressed (a tool's button is down while it is the tool).
fn states(node: &mut Node, flags: Flags, selected: Option<bool>) {
    let role = node.role();
    let (checkable, selectable) = (craft_behavior::is_checkable(role), craft_behavior::is_selectable(role));
    let pressed = selected.filter(|_| !checkable && !selectable && !flags.intersects(Flags::CHECKED | Flags::MIXED));
    if pressed.is_none() && (flags.contains(Flags::SELECTED) || selectable) {
        node.set_selected(flags.contains(Flags::SELECTED));
    }
    let toggled = |on: bool| if on { accesskit::Toggled::True } else { accesskit::Toggled::False };
    if flags.contains(Flags::MIXED) {
        node.set_toggled(accesskit::Toggled::Mixed);
    } else if flags.contains(Flags::CHECKED) || checkable {
        node.set_toggled(toggled(flags.contains(Flags::CHECKED)));
    } else if let Some(on) = pressed {
        node.set_toggled(toggled(on));
    }
    if flags.contains(Flags::EXPANDED) || flags.contains(Flags::OPEN) {
        node.set_expanded(true);
    }
    if flags.contains(Flags::INVALID) {
        node.set_invalid(accesskit::Invalid::True);
    }
    if flags.contains(Flags::BUSY) {
        node.set_busy();
    }
    if flags.contains(Flags::READ_ONLY) {
        node.set_read_only();
    }
}

fn actions(node: &mut Node, custom: &[(i32, crate::runtime::env::Label)]) {
    if custom.is_empty() {
        return;
    }
    node.add_action(Action::CustomAction);
    for (id, label) in custom {
        node.push_custom_action(accesskit::CustomAction { id: *id, description: label.as_str().into() });
    }
}

/// A sub-node as a run keeps it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BuiltSub {
    pub(crate) key: u64,
    /// The part the sub-node is for: an action on it reaches the run as a request on that part.
    pub(crate) part: PartRef,
    pub(crate) parent: Option<u64>,
    pub(crate) node: Node,
    /// The component that serves the sub-node's requests and its sub-node key there (`SubNode::served_by`).
    pub(crate) forward: Option<(crate::primitives::Id, u64)>,
}

/// What a run keeps of its access facts.
pub(crate) struct Built {
    pub(crate) node: Node,
    pub(crate) subs: Vec<BuiltSub>,
    /// The parts of the `Role::None` sub-nodes: other nodes report them, and their requests arrive here.
    pub(crate) claimed: Vec<PartRef>,
    /// Text the node's description gains while a paint fact holds.
    pub(crate) described_while: Option<(crate::contract::PaintFact, String)>,
}

/// Adds `text` to `node`'s description.
pub(crate) fn describe(node: &mut Node, text: &str) {
    let described = match node.description() {
        Some(own) if !own.is_empty() => format!("{own}, {text}"),
        _ => text.to_owned(),
    };
    node.set_description(described);
}

/// An assistive technology's action on a node, as a component sees it in [`crate::contract::rt::Cx::input`].
/// Click arrives the same way (`Cx::clicked`); Focus is served by the runtime and never queued.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessAction {
    /// The action.
    pub action: Action,
    /// Its payload: the value of SetValue, the id of a custom action, the unit of a scroll.
    pub data: Option<ActionData>,
    /// The sub-node it names (the key's hash), `None` for the component's own node.
    pub sub: Option<u64>,
}

impl AccessAction {
    /// The numeric value of a SetValue, whether the platform sent a number or a text.
    pub fn numeric_value(&self) -> Option<f64> {
        match (&self.action, &self.data) {
            (Action::SetValue, Some(ActionData::NumericValue(v))) => Some(*v),
            (Action::SetValue, Some(ActionData::Value(text))) => text.trim().parse().ok(),
            _ => None,
        }
    }
}

impl super::Ui<'_, '_> {
    /// Announces `text` to assistive technology in this window: the texts of one frame become one
    /// live status node. The same text made twice in a frame is read once; nothing is kept while
    /// the window's access tree is off.
    pub fn announce(&mut self, text: impl Into<String>, politeness: Politeness) {
        self.cx.announce(
            text,
            match politeness {
                Politeness::Polite => craft_ui_rt::AnnouncePoliteness::Polite,
                Politeness::Assertive => craft_ui_rt::AnnouncePoliteness::Assertive,
            },
        );
    }
}
