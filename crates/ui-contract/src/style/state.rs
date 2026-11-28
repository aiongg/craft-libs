//! `StateSet`: what a style resolves against.

use craft_theme::{Flags, Mix, Resolve, State, StateMix, Stateful};
use craft_ui_rt::Look;
use smallvec::SmallVec;

use crate::contract::PaintFact;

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
    /// The value flags follow the node's flag facts (contract-rt 8): a recorded look keeps a value per combination of
    /// them. Only the component's own state set and the part state sets built from it follow them.
    follows: bool,
}

impl StateSet {
    /// A state set, the same in every pointer look.
    pub const fn new(state: State, flags: Flags, t: StateMix) -> Self {
        StateSet { state, flags, t, looks: [(state, t); 3], now: Look::Rest, part: None, follows: false }
    }

    /// The state set with its flags following the node's flag facts: the component's own, at step 12.
    pub(crate) const fn following(mut self) -> Self {
        self.follows = true;
        self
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

    /// The state set with `flags` in place of its value flags, its `on` blend following them in every look: a face's
    /// look read with its own inputs. The flags follow no fact.
    pub fn with_flags(mut self, flags: Flags) -> Self {
        let on = f32::from(u8::from(flags.intersects(Flags::ON)));
        self.flags = flags;
        self.follows = false;
        self.t = StateMix::new(self.t.hover, self.t.press, on);
        self.looks = self.looks.map(|(state, t)| (state, StateMix::new(t.hover, t.press, on)));
        self
    }

    /// The state set with the value flags of `state` in place of its own, following the facts they follow: a part's
    /// look read with its component's flags.
    pub fn with_flags_of(self, state: &StateSet) -> Self {
        StateSet { follows: state.follows, ..self.with_flags(state.flags) }
    }

    /// The merged value flags. Any of them may be a focus flag or stand for a paint fact, so the read notes a read of
    /// the focus facts and of the flag facts by the look being recorded (contract-rt 8, 15.6 rule 4): a focus move or
    /// a fact's flip reruns the node. [`StateSet::has`] reads one flag.
    pub fn flags(&self) -> Flags {
        note_focus_read();
        if self.follows {
            note_fact_read(FlagFacts::now().bits_of(Flags::all()));
        }
        self.flags
    }

    /// Whether every flag in `flag` is set. Only a read of `FOCUSED` or `FOCUS_VISIBLE` notes the focus read, and only
    /// a read of a flag that stands for a paint fact notes that fact's read.
    pub fn has(&self, flag: Flags) -> bool {
        if flag.intersects(Flags::FOCUSED | Flags::FOCUS_VISIBLE) {
            note_focus_read();
        }
        if self.follows {
            note_fact_read(FlagFacts::now().bits_of(flag));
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
    ///
    /// While a look is recorded for a node with flag facts (a band row's `SELECTED` and `LEAD`), a state set that
    /// follows them resolves a look that depends on them under each combination of them as well, and the node's paint
    /// resolves the value from the facts it reads; a value its type cannot hold reads the facts it varies by, and the
    /// node reruns when one flips.
    pub fn resolve<T: Mix>(&self, look: &Stateful<T>) -> T {
        if look.flag_dependence(self.state, Flags::FOCUSED | Flags::FOCUS_VISIBLE) {
            note_focus_read();
        }
        let recording = recording_look();
        let facts = if recording && self.follows { FlagFacts::now() } else { FlagFacts::default() };
        let by_fact = facts.count > 0
            && self.state != State::Disabled
            && (look.flag_dependence(self.state, facts.mask) || (look.on.is_some() && facts.mask.intersects(Flags::ON)));
        let reads = look.pointer_dependence(self.state, self.flags);
        if recording && (reads.hover || reads.press || by_fact) {
            // One value per look (pointer look under each combination of the flag facts): a type the paint keeps per
            // look (a theme colour) is resolved by the node's paint from its interaction state and facts; any other
            // value is the one shown now, and the node reruns when a pointer fact or a fact it varies by flips.
            let cases = if by_fact { 1usize << facts.count } else { 1 };
            let mut looks: SmallVec<[T; 12]> = SmallVec::new();
            for case in 0..cases {
                let flags = if by_fact { facts.flags_in(self.flags, case) } else { self.flags };
                let on = f32::from(u8::from(flags.intersects(Flags::ON)));
                looks.extend(self.looks.map(|(state, t)| look.resolve(state, flags, StateMix::new(t.hover, t.press, on))));
            }
            let now = self.now as usize + if by_fact { 3 * usize::from(facts.now) } else { 0 };
            let (value, kept) = T::by_look(&looks, now, self.part);
            if !kept {
                match self.part {
                    None => note_pointer_read(reads.hover, reads.press),
                    Some(_) if reads.hover || reads.press => note_part_read(),
                    Some(_) => {}
                }
                note_fact_read(look_varies(&looks).2);
            }
            return value;
        }
        look.resolve(self.state, self.flags, self.t)
    }
}

/// Which of `looks` (three pointer looks per combination of the flag facts) differ by hover, by press and by each fact.
pub(crate) fn look_varies<T: Mix>(looks: &[T]) -> (bool, bool, u8) {
    let (mut hover, mut press, mut facts) = (false, false, 0u8);
    let cases = looks.len() / 3;
    for case in 0..cases {
        let at = case * 3;
        hover |= !looks[at].same(looks[at + 1]);
        press |= !looks[at + 1].same(looks[at + 2]) || !looks[at].same(looks[at + 2]);
        for bit in 0..cases.trailing_zeros() {
            let with = case | 1 << bit;
            if with != case && (0..3).any(|p| !looks[at + p].same(looks[with * 3 + p])) {
                facts |= 1 << bit;
            }
        }
    }
    (hover, press, facts)
}

/// The most paint facts one node reads: its looks number up to `3 << MAX_FACTS`.
pub(crate) const MAX_FACTS: usize = 3;

/// The most of them that stand for value flags, which a state set resolves its looks under (`StyleColor` keeps up to
/// `3 << MAX_FLAG_FACTS` values).
pub(crate) const MAX_FLAG_FACTS: usize = 2;

/// One paint fact of the node whose look is recorded: the fact, the value flag it stands for (the first ones only), and
/// its value now.
#[derive(Clone, Debug)]
pub(crate) struct NodeFact {
    pub(crate) fact: PaintFact,
    pub(crate) flag: Option<Flags>,
    pub(crate) now: bool,
}

/// The flag facts of the node whose look is recorded: their flags in order (bit i is fact i), and their bits now.
#[derive(Clone, Copy, Debug, Default)]
struct FlagFacts {
    flags: [Flags; MAX_FLAG_FACTS],
    mask: Flags,
    count: u8,
    now: u8,
}

impl FlagFacts {
    fn now() -> FlagFacts {
        LOOK_FACTS.with(|facts| {
            let mut out = FlagFacts::default();
            for (at, fact) in facts.borrow().iter().take(MAX_FLAG_FACTS).enumerate() {
                let Some(flag) = fact.flag else { break };
                out.flags[at] = flag;
                out.mask |= flag;
                out.count += 1;
                out.now |= u8::from(fact.now) << at;
            }
            out
        })
    }

    /// `flags` with the flag facts set as in combination `case`.
    fn flags_in(&self, flags: Flags, case: usize) -> Flags {
        let mut flags = flags - self.mask;
        for (at, flag) in self.flags.iter().take(usize::from(self.count)).enumerate() {
            if case >> at & 1 == 1 {
                flags |= *flag;
            }
        }
        flags
    }

    /// The fact bits of the flags in `of`.
    fn bits_of(&self, of: Flags) -> u8 {
        let mut bits = 0;
        for (at, flag) in self.flags.iter().take(usize::from(self.count)).enumerate() {
            if of.intersects(*flag) {
                bits |= 1 << at;
            }
        }
        bits
    }
}

thread_local! {
    /// The paint facts of the node whose look is recorded on this thread, in order (bit i is fact i).
    static LOOK_FACTS: std::cell::RefCell<Vec<NodeFact>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `f` (a node's look recording) with `facts` as the node's paint facts (the flag facts first, `flag` set), and
/// returns the facts it ends with: the paint may add facts of its own ([`add_fact`]).
pub(crate) fn with_facts<R>(facts: Vec<NodeFact>, f: impl FnOnce() -> R) -> (R, Vec<NodeFact>) {
    let outer = LOOK_FACTS.with(|held| held.replace(facts));
    let out = f();
    let facts = LOOK_FACTS.with(|held| held.replace(outer));
    (out, facts)
}

/// The bit of `fact` among the paint facts of the node whose look is recorded, added with its value `now` when new;
/// `None` outside a recording or when the node reads its most facts already.
pub(crate) fn add_fact(fact: &PaintFact, now: impl FnOnce() -> bool) -> Option<u8> {
    if !recording_look() {
        return None;
    }
    LOOK_FACTS.with(|facts| {
        let mut facts = facts.borrow_mut();
        if let Some(at) = facts.iter().position(|held| held.fact == *fact) {
            return Some(at as u8);
        }
        if facts.len() >= MAX_FACTS {
            return None;
        }
        facts.push(NodeFact { fact: fact.clone(), flag: None, now: now() });
        Some(facts.len() as u8 - 1)
    })
}

/// `flags` with the flag facts of the node whose look is recorded set as they are now.
pub(crate) fn with_fact_flags(flags: Flags) -> Flags {
    let facts = FlagFacts::now();
    facts.flags_in(flags, usize::from(facts.now))
}

/// Notes a read of the paint facts `bits` by the look being recorded that a value could not hold. Outside a recording
/// it does nothing.
pub(crate) fn note_fact_read(bits: u8) {
    if bits == 0 {
        return;
    }
    POINTER_READS.with(|reads| {
        if let Some(mut read) = reads.get() {
            read.facts |= bits;
            reads.set(Some(read));
        }
    });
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
    /// The node's paint facts (a bit per fact) read where a value could not hold them.
    pub facts: u8,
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
