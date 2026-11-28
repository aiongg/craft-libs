//! The `Styled` trait: state sets and resolved looks of a component and its parts.

use super::context::{Cx, CxCore};
use super::pointer::Pointer as _;
use crate::contract::Component;
use crate::primitives::PartResult;
use crate::style::{Ink, Mix, StateSet, Stateful};
use craft_behavior::{PartKey, PartRef};
use craft_theme::Flags;

/// The resolved look (chapter 4); every method reads step 12's output.
pub trait Styled {
    /// The state set.
    fn state(&self) -> &StateSet;
    /// The root's own state: the hover and press of the root without those of its parts, for a control whose parts
    /// each paint their own state (a split button's main part).
    fn root_state(&self) -> StateSet;
    /// The ink the surface reads in.
    fn ink(&self) -> Ink;
    /// The value of `look` for the component's state set.
    fn resolve<T: Mix>(&self, look: &Stateful<T>) -> T;
    /// The value of `look` for the state set of `part`.
    fn resolve_part<T: Mix>(&self, part: impl Into<PartRef>, look: &Stateful<T>) -> T;
}

impl CxCore<'_> {
    /// Whether the component paints its enabled look: it is enabled, or it is `faded` and the fade alone shows that it
    /// is not.
    pub(crate) fn looks_enabled(&self) -> bool {
        self.resolved.enabled || self.faded
    }

    fn assert_stated(&self) {
        debug_assert!(self.stated, "the state set is written at step 12; it is not readable in `update` or `overlay`");
    }

    /// The active part. Focus moves a run asks for apply after it, so the facts read at the run's start hold for
    /// the whole run.
    pub(crate) fn active_now(&self) -> Option<PartRef> {
        self.active
    }

    /// The component's merged value flags from step 12, without the pointer facts [`Styled::state`] reads: a part's
    /// look read with them ([`StateSet::with_flags`]). Reading them notes the focus read, as `StateSet::flags` does.
    pub fn state_flags(&self) -> Flags {
        self.assert_stated();
        self.state.flags()
    }

    /// The state set of `part` with the component's value flags, following the paint facts they follow: a part's look
    /// read over its row's selection and lead. Reads no pointer fact.
    pub fn part_state_with_flags(&self, part: PartRef) -> StateSet {
        self.assert_stated();
        self.part_state(part).with_flags_of(&self.state)
    }

    /// The state set of `part`: its press and hover, its own flags, and the focus flags only when it is the
    /// active part of the focused component.
    pub fn part_state(&self, part: PartRef) -> StateSet {
        self.part_state_lit(part, false)
    }

    /// The state set of the scroll bar `bar` (`PartsCx::scroll`): its thumb's, hovered while the pointer is anywhere
    /// on the bar or the bar's track is pressed, so the bar shows at its full thickness then.
    pub fn scroll_bar_state(&self, bar: PartKey) -> StateSet {
        let on_bar = self.part_if_declared(bar).is_some_and(|track| track.hovered || track.pressed());
        self.part_state_lit(bar.at(super::THUMB), on_bar)
    }

    /// The state set of `part`, hovered as well when `lit`: a part the pointer is not over that a press at the pointer
    /// would act on.
    ///
    /// A part not declared this pass (one added by this pass's click, which `parts` declares next pass) reads idle.
    #[doc(hidden)]
    pub fn part_state_lit(&self, part: PartRef, lit: bool) -> StateSet {
        let result = self.part_if_declared(part).unwrap_or(&PartResult::IDLE);
        let mut flags = result.flags;
        if self.active_now() == Some(part) && self.focus.focused {
            flags |= Flags::FOCUSED;
            if self.focus.visible {
                flags |= Flags::FOCUS_VISIBLE;
            }
        }
        let (looks_enabled, enabled, inactive) = (self.looks_enabled(), self.resolved.enabled, result.inactive);
        crate::contract::steps::part_looks(result, flags, true, lit, |_, pressed, hovered| {
            if !looks_enabled || inactive {
                craft_theme::State::Disabled
            } else if !enabled {
                craft_theme::State::Rest
            } else if pressed {
                craft_theme::State::Pressed
            } else if hovered {
                craft_theme::State::Hover
            } else {
                craft_theme::State::Rest
            }
        })
    }
}

impl Styled for CxCore<'_> {
    /// The whole set: the caller may branch on any of it, so a look being recorded reads both pointer facts.
    fn state(&self) -> &StateSet {
        self.assert_stated();
        crate::style::note_pointer_read(true, true);
        &self.state
    }

    fn root_state(&self) -> StateSet {
        self.assert_stated();
        crate::style::note_pointer_read(true, true);
        let hovered = self.response.hovered() && !self.results.values().any(|result| result.hovered);
        let pressed = self.press.phase.is_press();
        let state = if !self.looks_enabled() {
            craft_theme::State::Disabled
        } else if !self.resolved.enabled {
            craft_theme::State::Rest
        } else if pressed {
            craft_theme::State::Pressed
        } else if hovered {
            craft_theme::State::Hover
        } else {
            craft_theme::State::Rest
        };
        StateSet::new(
            state,
            self.state.flags_unread(),
            craft_theme::StateMix::new(f32::from(u8::from(hovered)), f32::from(u8::from(pressed)), self.state.t.on),
        )
    }

    fn ink(&self) -> Ink {
        self.assert_stated();
        self.ink
    }

    fn resolve<T: Mix>(&self, look: &Stateful<T>) -> T {
        self.assert_stated();
        self.state.resolve(look)
    }

    fn resolve_part<T: Mix>(&self, part: impl Into<PartRef>, look: &Stateful<T>) -> T {
        self.assert_stated();
        self.part_state(part.into()).resolve(look)
    }
}

impl<C: Component> Styled for Cx<'_, C> {
    fn state(&self) -> &StateSet {
        self.core.state()
    }

    fn root_state(&self) -> StateSet {
        self.core.root_state()
    }

    fn ink(&self) -> Ink {
        self.core.ink()
    }

    fn resolve<T: Mix>(&self, look: &Stateful<T>) -> T {
        self.core.resolve(look)
    }

    fn resolve_part<T: Mix>(&self, part: impl Into<PartRef>, look: &Stateful<T>) -> T {
        self.core.resolve_part(part, look)
    }
}
