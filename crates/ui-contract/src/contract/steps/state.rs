//! Step 12, state: the flags and interaction state a look resolves against.

use super::paint::surface_ink;
use crate::contract::{Component, Cx, Hover, Validity};
use crate::style::{Flags, StateSet, StyleView};
use craft_behavior::Input;
use craft_theme::{State, StateMix};

/// Step 12: a control with a reset value tells the label that names it whether its value differs from it, and the reset
/// value as it words it (10.2); a control with none tells it it has none.
pub(crate) fn register_reset<C: Component>(comp: &mut C, cx: &mut Cx<'_, C>) {
    use crate::runtime::access::scope::{ResetFact, note_reset};
    let reset = comp.bind().and_then(|bind| bind.reset_value().cloned()).filter(|_| !matches!(C::INPUT, Input::Editor));
    let fact = reset.map(|reset| ResetFact {
        control: cx.core.id,
        differs: cx.mixed || cx.shown.as_deref() != Some(&reset),
        default: comp.word_value(&reset, cx),
    });
    note_reset(cx.core, fact);
}

/// The component's shown value when it is a `bool`: a two-state value, on or off.
pub(crate) fn shown_bool<C: Component>(cx: &Cx<'_, C>) -> Option<bool> {
    cx.shown.as_deref().and_then(|value| (value as &dyn std::any::Any).downcast_ref::<bool>()).copied()
}

/// The flags of step 12 that the component's own inputs give, for a run, a face and a collection member alike: its
/// own `flags`, READ_ONLY and SELECTED from its props, CHECKED from a shown `bool`, MIXED from a mixed binding and the
/// binding's validity.
pub(crate) fn value_flags<C: Component>(comp: &C, cx: &Cx<'_, C>) -> Flags {
    let mut flags = comp.flags();
    if cx.core.resolved.read_only {
        flags |= Flags::READ_ONLY;
    }
    if cx.core.resolved.selected == Some(true) {
        flags |= Flags::SELECTED;
    }
    if shown_bool(cx) == Some(true) {
        flags |= Flags::CHECKED;
    }
    if cx.mixed {
        flags |= Flags::MIXED;
    }
    match &cx.validity {
        Validity::Refuse(_) | Validity::Error(_) => flags |= Flags::INVALID,
        Validity::Warn(_) => flags |= Flags::WARN,
        _ => {}
    }
    flags
}

/// Step 12, state, for one recorded look: flags first (`value_flags`, OPEN from a popup shown this
/// run, CHECKED from a command's checked state), then the interaction state of the look
/// (`hovered`, `pressed`); the ink of the surface, else `inherited`. A look is discrete: ui-rt fades
/// between the kept looks at paint time, so no tween runs here.
pub(crate) fn state<C: Component>(comp: &C, cx: &mut Cx<'_, C>, open: bool, now: craft_ui_rt::Look, takes_press: bool, inherited: crate::style::Ink) {
    let (hovered, pressed) = (now != craft_ui_rt::Look::Rest, now == craft_ui_rt::Look::Press);
    let mut flags = value_flags(comp, cx);
    let core = &mut *cx.core;
    if open {
        flags |= Flags::OPEN;
    }
    if core.command.as_deref().and_then(|command| command.checked) == Some(true) {
        flags |= Flags::CHECKED;
    }
    if let Some(row) = &core.row {
        // The flags the row's paint reads as facts, as they are now: its looks keep a value under each of them.
        flags |= crate::style::with_fact_flags(row.flags);
    }
    if core.text_invalid {
        flags |= Flags::INVALID;
    }
    // A faded component shows no hover or press: its rest look is its disabled look.
    let pointer = |hovered: bool, pressed: bool| if core.faded { (false, false) } else { (hovered, pressed || core.press.phase.is_press()) };
    let (hovered, pressed) = pointer(hovered, pressed);
    if core.focus.focused {
        flags |= Flags::FOCUSED;
    }
    if core.focus.visible {
        flags |= Flags::FOCUS_VISIBLE;
    }
    let state_of = |hovered: bool, pressed: bool| {
        if !core.looks_enabled() {
            State::Disabled
        } else if !core.resolved.enabled {
            State::Rest
        } else if pressed || flags.contains(Flags::OPEN) {
            State::Pressed
        } else if hovered {
            State::Hover
        } else {
            State::Rest
        }
    };
    let state = state_of(hovered, pressed);
    let on = flags.intersects(Flags::ON);
    let mix = |hovered: bool, pressed: bool| StateMix::new(f32::from(u8::from(hovered)), f32::from(u8::from(pressed)), f32::from(u8::from(on)));
    let t = mix(hovered, pressed);
    // Each pointer look the node's paint can show: rest, hover, and press for a node that takes presses.
    let looks = [(false, false), (true, false), (true, takes_press)].map(|(h, p)| {
        let (h, p) = pointer(h, p);
        (state_of(h, p), mix(h, p))
    });
    if !core.face_mode {
        let report = Hover { over: hovered, entered: false, left: false, clicked: hovered && core.response.clicked() };
        *core.memory.shown::<Hover>(super::ShownState::hover_slot(core.id)) = report;
    }
    core.state = StateSet::new(state, flags, t).with_looks(looks, now).following();
    core.ink = surface_ink(cx.style.surface(), &core.state, inherited);
    core.stated = true;
}
