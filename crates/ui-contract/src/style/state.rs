//! `StateSet`: what a style resolves against.

use craft_theme::{Flags, Mix, Resolve, State, StateMix, Stateful};
use craft_ui_rt::Look;

/// The state of a component or one of its parts at step 12: the interaction state, the value flags and the
/// animated blend. `StateSet.flags` is the only source of AccessKit states.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct StateSet {
    /// Disabled, pressed, hover or rest; `Flags::OPEN` counts as pressed.
    pub state: State,
    /// The merged value flags, read through [`StateSet::flags`] or [`StateSet::has`] so that a look branching on
    /// `FOCUSED` or `FOCUS_VISIBLE` notes the focus read.
    flags: Flags,
    /// The animated hover, press and on values.
    pub t: StateMix,
    /// The state and blend in each pointer look the node's paint can show (rest, hover, press), and the look shown
    /// now: a paint records a look's value per pointer look from them (contract-rt 8).
    looks: [(State, StateMix); 3],
    now: Look,
    /// The ui-rt id of the part whose pointer looks `looks` are, `None` for the component's own.
    part: Option<u64>,
}

impl StateSet {
    /// A state set, the same in every pointer look.
    pub const fn new(state: State, flags: Flags, t: StateMix) -> Self {
        StateSet { state, flags, t, looks: [(state, t); 3], now: Look::Rest, part: None }
    }

    /// The state set with the state and blend of each pointer look (rest, hover, press) and the look shown now.
    pub(crate) const fn with_looks(mut self, looks: [(State, StateMix); 3], now: Look) -> Self {
        self.looks = looks;
        self.now = now;
        self
    }

    /// The state set with its pointer looks those of the part with ui-rt part id `part` (`Item::Looks` of
    /// `LookOf::Part`): the node's paint resolves them from its hovered-part and pressed-part cells.
    pub(crate) const fn of_part(mut self, part: Option<u64>) -> Self {
        self.part = part;
        self
    }

    /// The state set with `flags` in place of its value flags, its `on` blend following them in every look: a part's
    /// look read with its component's flags.
    pub fn with_flags(mut self, flags: Flags) -> Self {
        let on = f32::from(u8::from(flags.intersects(Flags::ON)));
        self.flags = flags;
        self.t = StateMix::new(self.t.hover, self.t.press, on);
        self.looks = self.looks.map(|(state, t)| (state, StateMix::new(t.hover, t.press, on)));
        self
    }

    /// The merged value flags. Any of them may be a focus flag, so the read notes a read of the focus facts by the
    /// look being recorded (contract-rt 15.6 rule 4): a focus move reruns the node. [`StateSet::has`] reads one flag.
    pub fn flags(&self) -> Flags {
        note_focus_read();
        self.flags
    }

    /// Whether every flag in `flag` is set. Only a read of `FOCUSED` or `FOCUS_VISIBLE` notes the focus read.
    pub fn has(&self, flag: Flags) -> bool {
        if flag.intersects(Flags::FOCUSED | Flags::FOCUS_VISIBLE) {
            note_focus_read();
        }
        self.flags.contains(flag)
    }

    /// The flags without a read, for the framework code that builds a state set from another or reads no focus flag.
    pub(crate) fn flags_unread(&self) -> Flags {
        self.flags
    }

    /// The component is disabled.
    pub fn is_disabled(&self) -> bool {
        self.state == State::Disabled
    }

    /// The value of `look` in this state. While a paint look is recorded, resolving reads the
    /// pointer facts the look varies by in this state (contract-rt 15.6 rule 1): hover only when its
    /// hover look differs from its rest look, press only when its pressed look differs, none when it
    /// is disabled or a flag look wins. The run then records the hover look, and the press look for a
    /// node that takes presses, only for a look that changes with them.
    pub fn resolve<T: Mix>(&self, look: &Stateful<T>) -> T {
        if look.flag_dependence(self.state, Flags::FOCUSED | Flags::FOCUS_VISIBLE) {
            note_focus_read();
        }
        let reads = look.pointer_dependence(self.state, self.flags);
        if (reads.hover || reads.press) && recording_look() {
            // One value per pointer look: a type the paint keeps per look (a theme colour) is resolved by the node's
            // paint from its interaction state; any other value is the one shown now, and the node reruns when a
            // pointer fact it varies by flips.
            let looks = self.looks.map(|(state, t)| look.resolve(state, self.flags, t));
            let (value, kept) = T::by_look(looks, self.now as usize, self.part);
            if !kept {
                match self.part {
                    None => note_pointer_read(reads.hover, reads.press),
                    Some(_) => note_part_read(),
                }
            }
            return value;
        }
        look.resolve(self.state, self.flags, self.t)
    }
}

/// The key covers what a component reads: the state, the flags and the blend. The pointer looks are the paint's.
impl crate::contract::MemoProps for StateSet {
    fn key(&self, key: &mut crate::contract::MemoKey) {
        self.state.key(key);
        self.flags.key(key);
        self.t.key(key);
    }
}

impl Default for StateSet {
    fn default() -> Self {
        StateSet::new(State::Rest, Flags::empty(), StateMix::REST)
    }
}

/// The interaction facts a paint look's recording read: `Hovered`, `Pressed`, and the focus facts a look with a
/// focus entry varies by (`Focused`, `FocusVisible`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PointerReads {
    pub hover: bool,
    pub press: bool,
    pub focus: bool,
    /// The hovered and pressed parts of the node, read by a part's look that a value could not hold.
    pub part: bool,
}

thread_local! {
    /// The reads of the look being recorded on this thread; `None` outside a recording.
    static POINTER_READS: std::cell::Cell<Option<PointerReads>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` (one look's state and paint) and returns the pointer facts it read.
pub(crate) fn pointer_reads<R>(f: impl FnOnce() -> R) -> (R, PointerReads) {
    let outer = POINTER_READS.with(|reads| reads.replace(Some(PointerReads::default())));
    let out = f();
    let read = POINTER_READS.with(|reads| reads.replace(outer)).unwrap_or_default();
    (out, read)
}

/// Whether a paint look is being recorded on this thread (`pointer_reads`).
pub(crate) fn recording_look() -> bool {
    POINTER_READS.with(|reads| reads.get().is_some())
}

/// Notes a read of the hover and press facts by the look being recorded (`Styled::state`, a face's
/// part state). Outside a recording it does nothing.
pub(crate) fn note_pointer_read(hover: bool, press: bool) {
    POINTER_READS.with(|reads| {
        if let Some(mut read) = reads.get() {
            read.hover |= hover;
            read.press |= press;
            reads.set(Some(read));
        }
    });
}

/// Notes a read of the node's hovered and pressed parts by the look being recorded (a part's look a value could not
/// hold). Outside a recording it does nothing.
pub(crate) fn note_part_read() {
    POINTER_READS.with(|reads| {
        if let Some(mut read) = reads.get() {
            read.part = true;
            reads.set(Some(read));
        }
    });
}

/// Notes the read of the facts a look of `of` varies by: the node's hover and press, or its parts'.
pub(crate) fn note_look_read(of: craft_ui_rt::LookOf, hover: bool, press: bool) {
    match of {
        craft_ui_rt::LookOf::Node => note_pointer_read(hover, press),
        craft_ui_rt::LookOf::Part(_) => note_part_read(),
    }
}

/// Notes a read of the focus facts by the look being recorded. Outside a recording it does nothing.
fn note_focus_read() {
    POINTER_READS.with(|reads| {
        if let Some(mut read) = reads.get() {
            read.focus = true;
            reads.set(Some(read));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_theme::States;

    /// A look with no hover or press entry records no pointer read, so its node records no hover or
    /// press variant; a look with a hover entry records the hover read alone.
    #[test]
    fn resolve_reads_only_the_pointer_facts_the_look_varies_by() {
        let set = StateSet::new(State::Rest, Flags::empty(), StateMix::REST);
        let flat = Stateful::new(1.0_f32);
        let (_, read) = pointer_reads(|| set.resolve(&flat));
        assert_eq!(read, PointerReads::default());

        let hover = Stateful::new(1.0_f32).off(States::new(1.0, 0.5, 0.5, 0.2));
        let (_, read) = pointer_reads(|| set.resolve(&hover));
        assert!(read.hover);

        let disabled = StateSet::new(State::Disabled, Flags::empty(), StateMix::REST);
        let (_, read) = pointer_reads(|| disabled.resolve(&hover));
        assert_eq!(read, PointerReads::default());
    }
}
