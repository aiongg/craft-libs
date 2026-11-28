//! Step 8, sense: the state a part's look resolves against.

use crate::style::{Flags, StateSet};
use craft_theme::{State, StateMix};

/// The part states: each part's press and hover from the sensing core (none without `pointer`: the face of a faded
/// host), with its own flags.
pub(crate) fn part_state(result: &crate::primitives::PartResult, enabled: bool, pointer: bool, focus_visible: Option<bool>) -> StateSet {
    let mut flags = result.flags;
    if let Some(visible) = focus_visible {
        flags |= Flags::FOCUSED;
        if visible {
            flags |= Flags::FOCUS_VISIBLE;
        }
    }
    let disabled = !enabled || result.inactive;
    part_looks(result, flags, pointer, false, |_, pressed, hovered| {
        if disabled {
            State::Disabled
        } else if pressed {
            State::Pressed
        } else if hovered {
            State::Hover
        } else {
            State::Rest
        }
    })
}

/// The state set of a part in `flags`, with `state_of(flags, pressed, hovered)`, hovered too when `lit`. While a paint
/// records, a part on a node (`PartResult::on_node`) takes the state of each of its pointer looks and the look it shows
/// now, so the values the paint resolves are kept per look of the part (contract-rt 8); otherwise the state comes from
/// the run's sensing alone.
pub(crate) fn part_looks(
    result: &crate::primitives::PartResult,
    flags: Flags,
    pointer: bool,
    lit: bool,
    state_of: impl Fn(Flags, bool, bool) -> State,
) -> StateSet {
    let on = f32::from(u8::from(flags.intersects(Flags::ON)));
    let held = result.pressed();
    let fact = |hovered: bool, pressed: bool| if pointer { (hovered || lit || result.hovered, pressed || held) } else { (false, false) };
    let set = |(hovered, pressed): (bool, bool)| {
        (state_of(flags, pressed, hovered), StateMix::new(f32::from(u8::from(hovered)), f32::from(u8::from(pressed)), on))
    };
    let on_node = result.on_node.filter(|_| pointer && crate::style::recording_look());
    let Some((id, now)) = on_node else {
        let (state, t) = set(fact(false, false));
        return StateSet::new(state, flags, t);
    };
    let looks = [(false, false), (true, false), (true, true)].map(|(hovered, pressed)| set(fact(hovered, pressed)));
    let (state, t) = looks[now as usize];
    StateSet::new(state, flags, t).with_looks(looks, now).of_part(Some(id))
}
