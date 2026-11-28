//! `StateSet`: what a style resolves against.

use craft_theme::{Flags, Mix, PointerDependence, Resolve, State, StateMix, Stateful};
use craft_ui_rt::Look;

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
    /// The value flags follow the node's flag facts (contract-rt 8): a recorded value keeps its value in each
    /// combination of the facts it depends on. Only the component's own state set and the part state sets built from
    /// it follow them.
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
    /// the focus facts and of the flag facts by the look being recorded (contract-rt 8, 15.6 rule 4): a branch on them
    /// is no value the paint keeps, so a focus move or a fact's flip reruns the node. [`StateSet::has`] reads one flag;
    /// a part shown under a flag fact is [`crate::contract::PaintUi::while_flag`]'s.
    pub fn flags(&self) -> Flags {
        note_focus_read();
        if self.follows {
            note_fact_read(FlagFacts::now().bits_of(Flags::all()));
        }
        self.flags
    }

    /// Whether every flag in `flag` is set. Only a read of `FOCUSED` or `FOCUS_VISIBLE` notes the focus read, and only
    /// a read of a flag that stands for a paint fact notes that fact's read (the node reruns when it flips).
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

    /// The paint facts (a bit per fact) that stand for the value flags in `flag`, while a look is recorded for a node
    /// whose flags this set follows; 0 otherwise.
    pub(crate) fn fact_bits(&self, flag: Flags) -> u8 {
        if self.follows && recording_look() { FlagFacts::now().bits_of(flag) } else { 0 }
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
    /// follows them resolves a look that depends on some of them in each combination of those facts as well: a theme
    /// colour keeps every combination's values, which the node's paint resolves from the facts, so a flip repaints the
    /// node and runs nothing; any other value is the one the facts give now, and the node reruns when one flips
    /// (contract-rt 8).
    pub fn resolve<T: Mix>(&self, look: &Stateful<T>) -> T {
        if look.flag_dependence(self.state, Flags::FOCUSED | Flags::FOCUS_VISIBLE) {
            note_focus_read();
        }
        let recording = recording_look();
        let facts = if recording && self.follows { FlagFacts::now() } else { FlagFacts::default() };
        let on = look.on.is_some() && self.state != State::Disabled;
        let depends = facts.bits_where(|flag| look.flag_dependence(self.state, flag) || (on && flag.intersects(Flags::ON)));
        let reads = (0..1usize << depends.count_ones()).fold(PointerDependence::default(), |reads, combo| {
            let read = look.pointer_dependence(self.state, facts.flags_at(self.flags, depends, combo));
            PointerDependence { hover: reads.hover || read.hover, press: reads.press || read.press }
        });
        if recording && (reads.hover || reads.press || depends != 0) {
            // One value per look: each combination of the facts the look depends on, in each pointer look. A type the
            // paint keeps per look (a theme colour) is resolved by the node's paint from its interaction state and its
            // facts; any other value is the one shown now, and the node reruns when a fact it varies by flips.
            let mut looks: smallvec::SmallVec<[T; 12]> = smallvec::SmallVec::new();
            for combo in 0..1usize << depends.count_ones() {
                let flags = facts.flags_at(self.flags, depends, combo);
                let ons = flags.intersects(Flags::ON);
                for (state, t) in self.looks {
                    let t = if depends != 0 { StateMix::new(t.hover, t.press, f32::from(u8::from(ons))) } else { t };
                    looks.push(look.resolve(state, flags, t));
                }
            }
            let now = 3 * craft_ui_rt::pack_facts(facts.now, depends) + self.now as usize;
            let (value, kept) = T::by_look(&looks, depends, now, self.part);
            if !kept {
                match self.part {
                    None => note_pointer_read(reads.hover, reads.press),
                    Some(_) if reads.hover || reads.press => note_part_read(),
                    Some(_) => {}
                }
                note_fact_read(depends);
            }
            return value;
        }
        look.resolve(self.state, self.flags, self.t)
    }
}

/// The most paint facts one node's values are keyed by. A list row reads its four flag facts and the mark of the active
/// item (`PaintUi::while_fact`).
pub(crate) const MAX_FACTS: usize = 5;

/// The most of them that stand for value flags (a band row's `SELECTED`, `LEAD`, `UNDIVIDED` and `STRIPED`).
pub(crate) const MAX_FLAG_FACTS: usize = 4;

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

    /// `flags` with the facts of `depends` set as combination `combo` gives them (bit j of `combo` is the j-th fact of
    /// `depends`) and the others as `flags` has them.
    fn flags_at(&self, mut flags: Flags, depends: u8, combo: usize) -> Flags {
        let mut at = 0;
        for (bit, flag) in self.flags.iter().take(usize::from(self.count)).enumerate() {
            if depends >> bit & 1 == 1 {
                flags.set(*flag, combo >> at & 1 == 1);
                at += 1;
            }
        }
        flags
    }

    /// `flags` with the flag facts set as they are now.
    fn flags_now(&self, flags: Flags) -> Flags {
        let mut flags = flags - self.mask;
        for (at, flag) in self.flags.iter().take(usize::from(self.count)).enumerate() {
            if self.now >> at & 1 == 1 {
                flags |= *flag;
            }
        }
        flags
    }

    /// The fact bits of the flags in `of`.
    fn bits_of(&self, of: Flags) -> u8 {
        self.bits_where(|flag| of.intersects(flag))
    }

    /// The fact bits of the flag facts whose flag `f` holds for.
    fn bits_where(&self, f: impl Fn(Flags) -> bool) -> u8 {
        let mut bits = 0;
        for (at, flag) in self.flags.iter().take(usize::from(self.count)).enumerate() {
            if f(*flag) {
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

/// Runs `f` (a node's paint recording) with `facts` as the node's paint facts (the flag facts first, `flag` set), and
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
    FlagFacts::now().flags_now(flags)
}

/// Notes that the paint being recorded read the paint facts `bits` in a way no value keeps (a branch on a flag, a
/// value of another type than a theme colour): the node reruns when one of them flips. Outside a recording it does
/// nothing.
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
    /// The node's paint facts (a bit per fact) the paint read in a way no value keeps: build reads.
    pub facts: u8,
}

thread_local! {
    /// The reads of the look being recorded on this thread; `None` outside a recording.
    static POINTER_READS: std::cell::Cell<Option<PointerReads>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` (one look's state and paint) and returns the pointer facts it read. The values of the recording's
/// state-keyed colours live in the recording's value table ([`push_look_values`]) until the next outermost recording.
pub(crate) fn pointer_reads<R>(f: impl FnOnce() -> R) -> (R, PointerReads) {
    let outer = POINTER_READS.with(|reads| reads.replace(Some(PointerReads::default())));
    if outer.is_none() {
        LOOK_VALUES.with(|table| {
            let mut table = table.borrow_mut();
            table.recording = table.recording.wrapping_add(1);
            table.values.clear();
        });
    }
    let out = f();
    let read = POINTER_READS.with(|reads| reads.replace(outer)).unwrap_or_default();
    (out, read)
}

/// The values of the state-keyed colours of the recording on this thread: a colour that varies by look keeps the
/// place of its values here ([`super::look::StyleColor`]), so a colour stays one small copyable value.
#[derive(Default)]
struct LookValues {
    /// Counts the outermost recordings: a place from another one reads nothing.
    recording: u32,
    values: Vec<egui::Color32>,
}

thread_local! {
    static LOOK_VALUES: std::cell::RefCell<LookValues> = std::cell::RefCell::new(LookValues::default());
}

/// Keeps `values` for the recording on this thread and returns their place: where they start and the recording.
pub(crate) fn push_look_values(values: impl IntoIterator<Item = egui::Color32>) -> (u32, u32) {
    LOOK_VALUES.with(|table| {
        let mut table = table.borrow_mut();
        let at = table.values.len() as u32;
        table.values.extend(values);
        (at, table.recording)
    })
}

/// The value at `at + i` kept by the recording `recording`; `None` once another recording began.
pub(crate) fn look_value(at: u32, recording: u32, i: usize) -> Option<egui::Color32> {
    LOOK_VALUES.with(|table| {
        let table = table.borrow();
        (table.recording == recording).then(|| table.values.get(at as usize + i).copied()).flatten()
    })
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
