//! The state set a style resolves against: flags, the blend of hover, press and on, and `Stateful`, the one
//! per-state type a style field holds. Egui-free; colours blend through `ecolor`.

use crate::parts::{State, States};
use bitflags::bitflags;
use smallvec::SmallVec;

bitflags! {
    /// Value flags of a component or part. `StateSet.flags` is the only source of AccessKit states.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
    pub struct Flags: u32 {
        /// A selected item.
        const SELECTED = 1 << 0;
        /// A checked control.
        const CHECKED = 1 << 1;
        /// A mixed (indeterminate) control.
        const MIXED = 1 << 2;
        /// The component's own content is open (a disclosure).
        const EXPANDED = 1 << 3;
        /// One of the component's own popups is open.
        const OPEN = 1 << 4;
        /// The bound value fails its check.
        const INVALID = 1 << 5;
        /// The bound value passes with a warning.
        const WARN = 1 << 6;
        /// Work is in progress.
        const BUSY = 1 << 7;
        /// The value cannot be edited.
        const READ_ONLY = 1 << 8;
        /// Holds keyboard focus.
        const FOCUSED = 1 << 9;
        /// Holds keyboard focus and shows its ring.
        const FOCUS_VISIBLE = 1 << 10;
        /// Is being dragged.
        const DRAGGING = 1 << 11;
        /// Is the target of a drag.
        const DROP_TARGET = 1 << 12;
        /// Is drawn with extra weight.
        const EMPHASIZED = 1 << 13;
        /// The lead item of a selection.
        const LEAD = 1 << 14;
        /// The current item of a set: the page on screen, which is neither the lead nor selected.
        const CURRENT = 1 << 15;
        /// A tinted row of a striped list: every second row.
        const STRIPED = 1 << 16;
        /// A row with no divider under it, where a row of the layer form has one: its collection's last row, since
        /// dividers fall between rows, or a row the sub-row under it continues.
        const UNDIVIDED = 1 << 17;
    }
}

impl Flags {
    /// Selected, checked or mixed: the flags the `on` axis follows.
    pub const ON: Flags = Flags::SELECTED.union(Flags::CHECKED).union(Flags::MIXED);
}

/// The flags a `Stateful` look needs, all of them set at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlagMask(pub Flags);

impl FlagMask {
    /// A mask of `flags`.
    pub const fn new(flags: Flags) -> Self {
        FlagMask(flags)
    }
}

impl From<Flags> for FlagMask {
    fn from(flags: Flags) -> Self {
        FlagMask(flags)
    }
}

/// Animated 0..1 values. `on` covers selected, checked and mixed.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct StateMix {
    /// Pointer over the part.
    pub hover: f32,
    /// Pointer pressed on the part.
    pub press: f32,
    /// Selected, checked or mixed.
    pub on: f32,
}

impl StateMix {
    /// A mix with every value at rest.
    pub const REST: StateMix = StateMix { hover: 0.0, press: 0.0, on: 0.0 };

    /// A mix of `hover`, `press` and `on`.
    pub const fn new(hover: f32, press: f32, on: f32) -> Self {
        StateMix { hover, press, on }
    }
}

/// The only per-state type a style field may hold.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Stateful<T> {
    /// The looks while off.
    pub off: States<T>,
    /// The looks while on, blended in by `StateMix::on`.
    pub on: Option<States<T>>,
    /// Flag looks in priority order; the first whose flags are all set wins.
    pub when: SmallVec<[(FlagMask, T); 2]>,
    /// The looks while off under flags, in priority order: the first whose flags are all set takes the place of `off`
    /// (a striped row's rest tint, which its hover and press looks lie over).
    pub off_when: SmallVec<[(FlagMask, States<T>); 1]>,
}

impl<T: Copy> Stateful<T> {
    /// Every state is `base`.
    pub fn new(base: T) -> Self {
        Stateful { off: States::new(base, base, base, base), on: None, when: SmallVec::new(), off_when: SmallVec::new() }
    }

    /// The off looks per state.
    pub fn off(mut self, states: States<T>) -> Self {
        self.off = states;
        self
    }

    /// The on looks per state.
    pub fn on(mut self, states: States<T>) -> Self {
        self.on = Some(states);
        self
    }

    /// Appends a flag look; earlier entries win.
    pub fn when(mut self, mask: impl Into<FlagMask>, value: T) -> Self {
        self.when.push((mask.into(), value));
        self
    }

    /// Appends the off looks per state while every flag of `mask` is set; earlier entries win.
    pub fn off_when(mut self, mask: impl Into<FlagMask>, states: States<T>) -> Self {
        self.off_when.push((mask.into(), states));
        self
    }

    /// The off looks under `flags`: the first `off_when` entry whose flags are all set, else `off`.
    fn off_under(&self, flags: Flags) -> &States<T> {
        self.off_when.iter().find(|(mask, _)| !mask.0.is_empty() && flags.contains(mask.0)).map_or(&self.off, |(_, states)| states)
    }
}

/// Linear blend of two values; `t` is 0..1.
pub trait Mix: Copy {
    /// `self` at `t == 0`, `to` at `t == 1`.
    fn mix(self, to: Self, t: f32) -> Self;
    /// Whether `self` and `other` are the same look: a blend between them changes nothing.
    fn same(self, other: Self) -> bool;
    /// The look's value given its value in each look a paint can show and the look shown now, an index of `looks`:
    /// for each combination of the paint facts `facts` (a bit per fact; bit j of a combination is the j-th fact of
    /// `facts`), its value in each pointer look (rest, hover, press), so `looks[3 * c + l]` is combination `c` in
    /// pointer look `l`. The pointer looks are those of the part with ui-rt part id `part`, or of the component itself
    /// with `None`. A type a paint records per look keeps them all and answers `true`; any other answers the value
    /// shown now and `false`.
    fn by_look(looks: &[Self], facts: u8, now: usize, part: Option<u64>) -> (Self, bool) {
        let _ = (facts, part);
        (looks[now], false)
    }
}

impl Mix for f32 {
    fn mix(self, to: f32, t: f32) -> f32 {
        self + (to - self) * t
    }

    fn same(self, other: f32) -> bool {
        self == other
    }
}

impl Mix for ecolor::Color32 {
    fn mix(self, to: ecolor::Color32, t: f32) -> ecolor::Color32 {
        self.lerp_to_gamma(to, t)
    }

    fn same(self, other: ecolor::Color32) -> bool {
        self == other
    }
}

/// `None` is "no value of its own" (for ink, the ambient one): a blend with a value switches at the halfway point.
impl<T: Mix> Mix for Option<T> {
    fn mix(self, to: Option<T>, t: f32) -> Option<T> {
        match (self, to) {
            (Some(a), Some(b)) => Some(a.mix(b, t)),
            (a, b) => {
                if t < 0.5 {
                    a
                } else {
                    b
                }
            }
        }
    }

    fn same(self, other: Option<T>) -> bool {
        match (self, other) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// Which pointer facts a look's value depends on in its current state: what a reader of the hover and press facts
/// must record, and no more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerDependence {
    /// The hover look differs from the rest look.
    pub hover: bool,
    /// The pressed look differs from the rest or the hover look.
    pub press: bool,
}

impl<T: Mix> Stateful<T> {
    /// Whether the value in `state` depends on one of the flags in `of`: an `off_when` look names one, or, unless
    /// disabled, a `when` look.
    pub fn flag_dependence(&self, state: State, of: Flags) -> bool {
        self.off_when.iter().any(|(mask, _)| mask.0.intersects(of))
            || (state != State::Disabled && self.when.iter().any(|(mask, _)| mask.0.intersects(of)))
    }

    /// The pointer facts the value in `state` with `flags` depends on: none when disabled or when a flag look wins,
    /// else hover when a hover look differs from its rest look, and press when a pressed look differs from its rest or
    /// hover look (on and off alike).
    pub fn pointer_dependence(&self, state: State, flags: Flags) -> PointerDependence {
        if state == State::Disabled || self.when.iter().any(|(mask, _)| !mask.0.is_empty() && flags.contains(mask.0)) {
            return PointerDependence::default();
        }
        let of = |s: &States<T>| PointerDependence { hover: !s.hover.same(s.rest), press: !s.pressed.same(s.rest) || !s.pressed.same(s.hover) };
        let off = of(self.off_under(flags));
        match &self.on {
            Some(on) => {
                let on = of(on);
                PointerDependence { hover: off.hover || on.hover, press: off.press || on.press }
            }
            None => off,
        }
    }
}

/// Picks the value for a state.
pub trait Resolve<T> {
    /// The value for `state` and `flags`, blended by `t`.
    fn resolve(&self, state: State, flags: Flags, t: StateMix) -> T;
}

impl<T: Mix> Resolve<T> for Stateful<T> {
    /// Priority: disabled, then the `when` list in order, then the on axis blended with rest, hover and pressed.
    fn resolve(&self, state: State, flags: Flags, t: StateMix) -> T {
        let off = self.off_under(flags);
        if state == State::Disabled {
            return match &self.on {
                Some(on) => off.disabled.mix(on.disabled, t.on),
                None => off.disabled,
            };
        }
        if let Some((_, value)) = self.when.iter().find(|(mask, _)| !mask.0.is_empty() && flags.contains(mask.0)) {
            return *value;
        }
        let pick = |s: &States<T>| s.rest.mix(s.hover, t.hover).mix(s.pressed, t.press);
        let off = pick(off);
        match &self.on {
            Some(on) => off.mix(pick(on), t.on),
            None => off,
        }
    }
}
