//! The text part of the pipeline (18.2): `PartsCx::text` registers the part with its typing run, and step 8b runs the
//! text adapter, then the typing run over what the adapter recorded, and applies the run's events through `Cx`.
//!
//! Selection parts are read-only text with no typing run, any number per component: `PartsCx::selectable_text`
//! declares one, `PaintUi::selectable_text` shows it in the state's colours with its selection and records its shape,
//! and step 8b selects in it by the pointer and gives the focused one Select All and Copy.

use super::cx::{Cx, CxCore, PartsCx, RecordedText, gesture_key};
use super::{Component, Edit as _, Focus as _, Overlays as _, ValueOf};
use crate::contract::rt::node::{KeptPart, NodeInput};
use crate::primitives::Id;
use crate::primitives::text_adapter::{self as adapter, End, TextState};
use crate::primitives::{TextKey, TextOptions, TextOutcome, TextRun, Wrap};
use crate::runtime::access::text as text_access;
use crate::runtime::focus::FocusTarget;
use crate::runtime::focus::{EditSet, KeepKeys, KeyUse};
use crate::runtime::memory::sub;
use craft_behavior::PointerButton;
use craft_behavior::Sense;
use craft_behavior::{
    CancelReason, Caret, Codec, EditCommand, EditRun, Ended, EscapeRule, Escaped, Gesture, NotAValue, PartKey, PartRef, Typed, TypingRun,
};
use craft_keymap::Mods;
use craft_ui_rt::text_edit::{EditConfig, TextEdit};
use craft_ui_rt::{Gesture as PointerGesture, Pos2, Rect};
use std::any::Any;
use std::cell::RefCell;
use std::sync::Arc;

/// The popup name of a text part's edit menu: step 8b registers it for every text part, and the text control opens
/// and shows it from its `overlay` hook.
pub const EDIT_MENU: &str = "edit";

/// What `PartsCx::text` leaves for step 8b.
#[derive(Default)]
pub(crate) struct TextStep {
    pub decl: Option<TextDecl>,
    pub editor: Option<super::editor::EditorDecl>,
    pub selections: Vec<SelectDecl>,
}

/// A selection part as `PartsCx::selectable_text` declared it.
pub(crate) struct SelectDecl {
    pub part: PartRef,
    pub text: String,
    /// The text wraps: the arrows move the caret between lines.
    pub multiline: bool,
}

impl SelectDecl {
    /// The keys a focused selection part keeps: a read-only text's, with Select All, Copy and Cut its only edit
    /// commands. Cut copies, as in a label's selection: the text removes nothing, and the app's Cut never runs on what
    /// lies behind it.
    pub(crate) fn keys(&self) -> KeyUse {
        let edits = EditSet::NONE.with(EditCommand::SelectAll).with(EditCommand::Copy).with(EditCommand::Cut);
        let keys = KeyUse { edits, ..KeyUse::of(crate::contract::Input::Text) };
        if self.multiline { keys.with_keep(KeepKeys::BlockArrows) } else { keys }
    }
}

/// The engine state of the selection part `part` of component `id`, in its node memory.
fn selection_id(id: Id, part: PartRef) -> Id {
    sub(id, ("selection", part.key, part.index))
}

/// A selection part as its run left it, for `PaintUi::selectable_text`: the selected bytes, which show while the part
/// holds focus.
#[derive(Clone, Debug)]
pub(crate) struct SelectionShown {
    pub part: PartRef,
    pub range: std::ops::Range<usize>,
    pub focused: bool,
}

/// What a selection part keeps between runs: the engine (caret, anchor, the selecting press) over the text it
/// selects in, and where the last paint placed that text, which the pointer is read against.
#[derive(Clone, Default)]
struct Selection {
    edit: TextEdit,
    text: String,
    placed: Option<adapter::Placed>,
}

/// Step 8b for selection parts: a press on one focuses it and places its caret by the click count (a character, a
/// word, a line), a drag extends the selection, and the focused one takes this run's Select All, Copy and Cut. Leaves
/// each part's selection for the paint, and returns the focused part's keys. The pointer is read against the layout
/// the last paint placed, so a run lays no selection text out.
fn run_selections(core: &mut CxCore<'_>, selections: &[SelectDecl]) -> Option<KeyUse> {
    core.selections.clear();
    if selections.is_empty() {
        return None;
    }
    let origin = core.rect.min.to_vec2();
    let os = core.context().os();
    let queue: Vec<NodeInput> = core.input().to_vec();
    let node_focused = core.read_focused();
    let mut focused = core.focus.part.filter(|_| node_focused).filter(|part| selections.iter().any(|decl| decl.part == *part));
    let mut shown = Vec::with_capacity(selections.len());
    for decl in selections {
        let key = selection_id(core.id, decl.part);
        let mut state = std::mem::take(core.memory.shown::<Selection>(key));
        if state.text != decl.text {
            // Other text: the bytes the engine held name other characters.
            state.edit = TextEdit::default();
            state.text = decl.text.clone();
        }
        let config = EditConfig { multiline: decl.multiline, mask: false, limit: None, read_only: true, os };
        let id = crate::contract::rt::node::part_id(decl.part);
        for input in &queue {
            let NodeInput::Pointer { gesture, pos, button, mods, part, .. } = input else { continue };
            let (Some(placed), true) = (state.placed.as_ref(), *part == id) else { continue };
            let at = *pos + origin;
            let geometry = placed.geometry(&state.edit);
            match gesture {
                PointerGesture::Down { clicks } => {
                    let selection = state.edit.selection();
                    let hit = placed.layout.to_text(geometry.hit(at));
                    // A secondary press inside the selection keeps it for the menu it opens.
                    let inside = !selection.is_empty() && (selection.start..=selection.end).contains(&hit);
                    if *button == PointerButton::Primary || !inside {
                        state.edit.press(&decl.text, &geometry, at, *clicks, mods.shift && *button == PointerButton::Primary);
                    }
                    if *button == PointerButton::Primary && focused != Some(decl.part) {
                        core.request_focus(FocusTarget::Part(core.id, decl.part));
                        focused = Some(decl.part);
                    }
                }
                PointerGesture::DragStart { .. } | PointerGesture::Drag { .. } => {
                    state.edit.drag(&decl.text, &geometry, at, &config);
                }
                PointerGesture::Up { .. } | PointerGesture::Cancel(_) => state.edit.release(),
                PointerGesture::LongPress => {}
            }
        }
        if focused == Some(decl.part) {
            while let Some(command) = core.intents.take_edit() {
                adapter::select_or_copy(core, &mut state.edit, &decl.text, command);
            }
        }
        shown.push(SelectionShown { part: decl.part, range: state.edit.selection(), focused: focused == Some(decl.part) });
        *core.memory.shown::<Selection>(key) = state;
    }
    core.selections = shown;
    selections.iter().find(|decl| Some(decl.part) == focused).map(SelectDecl::keys)
}

/// After the paint: the selection parts it showed become the run's part shapes (node coordinates, `origin` the
/// node's), with the text cursor, and each part keeps where its text lies for the next run's pointer reads. A part
/// paints once per recorded look; the first record stands. Each part's rect joins the run's part results, so the
/// focus ring goes round a focused part's text.
pub(crate) fn selection_parts(core: &mut CxCore<'_>, origin: Pos2) -> Vec<KeptPart> {
    let placed = std::mem::take(&mut core.paint.borrow_mut().selections);
    let mut parts: Vec<KeptPart> = Vec::with_capacity(placed.len());
    let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SETS_ON_PRESS;
    for (part, placed, hit) in placed {
        if parts.iter().any(|kept| kept.part == part) {
            continue;
        }
        core.memory.shown::<Selection>(selection_id(core.id, part)).placed = Some(placed);
        core.results.insert((part.key, part.index), crate::primitives::PartResult { rect: hit, sense, ..crate::primitives::PartResult::IDLE });
        parts.push(KeptPart {
            part,
            id: crate::contract::rt::node::part_id(part),
            shape: craft_ui_rt::HitShape::Rect(hit.translate(Pos2::ZERO - origin)),
            sense,
            cursor: Some(craft_behavior::Cursor::System(craft_behavior::CursorIcon::Text)),
            exclusive: None,
            holds: false,
            inactive: false,
            claims: craft_behavior::ModClaims::default(),
            only: craft_behavior::ModClaims::ANY,
            held_cursors: Vec::new(),
            live: None,
        });
    }
    parts
}

/// After the text step: a scrubbing field's text takes the pointer only once it is in edit (`CxCore::text_takes_pointer`),
/// so until then its part shape takes no press and the root's shape gets the press that scrubs or enters the text.
pub(crate) fn yield_pointer(core: &CxCore<'_>, parts: &mut [KeptPart]) {
    let Some((key, _)) = core.texts.as_ref().filter(|_| !core.text_takes_pointer) else { return };
    for part in parts.iter_mut().filter(|part| part.part.key == *key) {
        part.sense.remove(Sense::CLICK | Sense::DRAG | Sense::SETS_ON_PRESS);
        part.cursor = None;
    }
}

pub(crate) struct TextDecl {
    pub part: TextPart,
    /// A `Resolve<V>` for the component's value type, which the text step takes and invokes after the adapter records
    /// the pass; the part stays declared, so the stops read its keys as the pass's edits left them.
    resolve: Option<Box<dyn Any>>,
    values: ValueOps,
}

pub(crate) struct TextPart {
    pub key: PartKey,
    rect: Rect,
    pub shown: String,
    pub options: TextOptions,
    caret: Caret,
}

/// The shown copy of a component's value, type-erased.
pub(crate) type Shown = Arc<dyn Any + Send + Sync>;

/// What the typing run does with the component's value, written once for its type: the run keeps the value it last
/// showed, and a different one at the next pass was set outside the run.
#[derive(Clone, Copy)]
pub(crate) struct ValueOps {
    /// Ends the run when the value is not the one the run last showed.
    resync: fn(&mut TextState, Option<&Shown>),
}

impl ValueOps {
    fn of<V: Clone + PartialEq + Send + Sync + 'static>() -> ValueOps {
        ValueOps {
            resync: |state, shown| {
                let (Some(seen), Some(shown)) = (state.seen.as_ref(), shown) else { return };
                if Arc::ptr_eq(seen, shown) {
                    return;
                }
                if let (Some(seen), Some(shown)) = (seen.downcast_ref::<V>(), shown.downcast_ref::<V>())
                    && seen != shown
                {
                    state.draft = None;
                    state.start = None;
                    state.normalised = None;
                    state.dirty = false;
                    state.invalid = false;
                }
            },
        }
    }
}

enum TextEvent<V> {
    Propose(V),
    Commit(V),
    Cancel(CancelReason),
}

/// What the typing run decided this pass.
struct Resolved<V> {
    events: Vec<TextEvent<V>>,
    outcome: TextOutcome<V>,
    submitted: bool,
    /// The modifiers of the submitting Enter; none unless `submitted`.
    submit_mods: Mods,
    escaped: bool,
    /// The draft became the codec's normal form of its value: `run` selects the whole text.
    rewritten: bool,
    /// The pass refused input (a character the codec's filter dropped, a rewriting Tab): `run` calls
    /// `frame::refuse`, since the resolver has no context.
    refused: bool,
}

/// The typing run over the state the adapter recorded this pass, the component's value (`None` while mixed) and
/// whether a commit is due.
type Resolve<V> = Box<dyn FnOnce(&mut TextState, Option<&V>, bool, bool) -> Resolved<V>>;

/// Turns what the adapter recorded this pass into the typing run's events: a parsed draft applies in the pass it
/// is typed, and a commit proposes and commits in one pass. `fallback` is the value the part shows, the run's start
/// while the component's value is mixed. The closure's last argument says whether the part keeps its text on Escape
/// this pass: the option alone is not enough, since a part that went read-only or disabled mid-run takes Escape as a
/// plain field does.
fn resolver<K: Codec + Clone + 'static>(codec: K, options: &TextOptions, rect: Rect, fallback: K::Value) -> Resolve<K::Value> {
    let (live, limit, clear_on_escape) = (options.live && !options.applies_on_commit, options.limit, options.clear_on_escape);
    let on_commit = options.applies_on_commit;
    Box::new(move |state, value, commit_now, keep_on_escape| {
        let value = value.unwrap_or(&fallback);
        let mut typing = TypingRun::new(codec).live(live);
        if let Some(limit) = limit {
            typing = typing.limit(limit);
        }
        if clear_on_escape {
            typing = typing.escape_rule(EscapeRule::Clear);
        }
        let started = state.start.as_ref().and_then(|start| start.downcast_ref::<K::Value>()).cloned();
        let mut run = EditRun::new(started.unwrap_or_else(|| value.clone()));
        run.draft = state.draft.clone();
        if state.invalid {
            run.error = Some(NotAValue);
        }
        let mut events = Vec::new();
        let (mut rewritten, mut refused) = (false, false);
        if std::mem::take(&mut state.dirty)
            && let Some(draft) = state.draft.clone()
        {
            let start = run.start.clone();
            let (typed, dropped) = typing.edit(&mut run, &start, &draft);
            refused |= dropped;
            if let Typed::Apply(applied) = typed
                && !on_commit
            {
                events.push(TextEvent::Propose(applied));
            }
        }
        let draft_text = run.draft.clone().unwrap_or_default();
        let (mut submitted, mut escaped) = (false, false);
        let mut committed_note = None;
        let submit_mods = std::mem::take(&mut state.submit_mods);
        let end = match state.end.take() {
            None if commit_now && run.is_open() => Some(End::Blur),
            end => end,
        };
        match end {
            Some(End::Revert) => {
                if let Escaped::Restore(_) = typing.escape(&mut run) {
                    events.push(TextEvent::Cancel(CancelReason::Escape));
                }
            }
            Some(End::Escape) if keep_on_escape => {
                // The text stays: an open run commits once, neither submitted nor cancelled.
                escaped = true;
                if let (Ended::Commit(committed), note) = typing.commit_tagged(&mut run) {
                    committed_note = Some(note);
                    state.normalised = Some(typing.codec().normalise(&draft_text, &committed));
                    events.push(TextEvent::Commit(committed));
                }
            }
            Some(End::Escape) => {
                escaped = true;
                if clear_on_escape && !run.is_open() {
                    let start = run.start.clone();
                    typing.open(&mut run, &start);
                }
                match typing.escape(&mut run) {
                    Escaped::Restore(_) => events.push(TextEvent::Cancel(CancelReason::Escape)),
                    Escaped::Cleared(cleared) => {
                        state.normalised = Some(typing.codec().normalise("", &cleared));
                        events.push(TextEvent::Commit(cleared));
                    }
                    _ => {}
                }
            }
            Some(End::Rewrite { refuses }) => {
                rewritten = typing.rewrite(&mut run);
                refused |= refuses;
            }
            Some(end @ (End::Submit | End::Separator)) => match typing.commit_tagged(&mut run) {
                (Ended::Commit(committed), note) => {
                    committed_note = Some(note);
                    state.normalised = Some(typing.codec().normalise(&draft_text, &committed));
                    events.push(TextEvent::Commit(committed));
                    submitted = end == End::Submit;
                }
                (Ended::Rejected, _) => {}
                (Ended::Idle, _) => submitted = end == End::Submit,
                _ => {}
            },
            Some(End::Blur) => match typing.commit_tagged(&mut run) {
                (Ended::Commit(committed), note) => {
                    committed_note = Some(note);
                    state.normalised = Some(typing.codec().normalise(&draft_text, &committed));
                    events.push(TextEvent::Commit(committed));
                }
                (Ended::Rejected, _) => {
                    typing.cancel(&mut run);
                    events.push(TextEvent::Cancel(CancelReason::Blur));
                }
                _ => {}
            },
            None => {}
        }
        state.draft = run.draft.clone();
        state.start = run.is_open().then(|| Arc::new(run.start.clone()) as Arc<dyn Any + Send + Sync>);
        state.invalid = run.error.is_some();
        let mut outcome = TextOutcome::new(rect);
        outcome.draft = run.draft.clone();
        outcome.invalid = state.invalid;
        outcome.committed = committed_note;
        Resolved { events, outcome, submitted, submit_mods: if submitted { submit_mods } else { Mods::NONE }, escaped, rewritten, refused }
    })
}

impl<C: Component> PartsCx<'_, C> {
    /// Declares `run` as a selection part: read-only text that a press focuses, drag and double click select and Copy
    /// copies, and that Tab and F6 pass over. `paint` shows it with `PaintUi::selectable_text` and the same run in
    /// the state's colours. Its text is the component's own: it has no node of its own, so the component's node
    /// names it. An elided run cannot be one, since the selection counts the characters shown.
    pub fn selectable_text(&mut self, part: impl Into<PartRef>, run: &TextRun<'_>) {
        debug_assert!(!(run.wrap.cuts() || matches!(run.wrap, Wrap::Clamp(_))), "a selection part shows its whole text");
        let part = part.into();
        debug_assert!(self.text.selections.iter().all(|decl| decl.part != part), "selection part {part:?} declared twice");
        self.text.selections.push(SelectDecl { part, text: run.full_text(), multiline: run.wrap == Wrap::Wrap });
    }

    /// Registers the component's one text part (`INPUT = Input::Text`).
    pub fn text<K: Codec + Clone + 'static>(&mut self, key: TextKey<K::Value>, rect: Rect, codec: &K, value: &K::Value, options: &TextOptions) {
        debug_assert!(self.text.decl.is_none(), "a component registers one text part");
        let shown = if options.mixed { String::new() } else { codec.format(value) };
        let reads = codec.clone();
        let declared = TextOptions { whole_paste: Some(Arc::new(move |pasted: &str| reads.whole_paste(pasted))), ..options.clone() };
        let resolve = Box::new(resolver(codec.clone(), &declared, rect, value.clone()));
        // The text takes the pointer on its rect: a press places the caret (so the press marks the node), a drag
        // selects, and the pointer shows the text cursor. Several lines scroll by the wheel.
        let wheel = if options.multiline() { Sense::WHEEL_Y } else { Sense::empty() };
        self.part(key.0, rect)
            .sense(Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SETS_ON_PRESS | wheel)
            .cursor(craft_behavior::CursorIcon::Text);
        self.text.decl = Some(TextDecl {
            part: TextPart {
                key: key.0,
                rect,
                caret: if options.select_on_focus { Caret::All } else { codec.caret_on_focus(&shown) },
                shown,
                options: declared,
            },
            resolve: Some(resolve),
            values: ValueOps::of::<K::Value>(),
        });
    }
}

/// Serves the AccessKit requests aimed at the text part: `SetValue` replaces the draft and commits it. A
/// `SetTextSelection` reaches the engine as an editor input in queue order.
fn serve_access(core: &mut CxCore<'_>, state: &mut TextState, read_only: bool) {
    while let Some(request) = core.intents.take_access_where(text_access::is_text_request) {
        if let Some(text) = text_access::requested_value(&request)
            && !read_only
        {
            state.draft = Some(text);
            state.dirty = true;
            state.end = Some(End::Blur);
        }
    }
}

/// What a field says about itself to AccessKit besides its text.
struct FieldFacts {
    masked: bool,
    read_only: bool,
    enabled: bool,
}

/// The text facts the access writer reads this run, built only while the access tree is on. A masked field reports
/// its shown dots, never its text.
fn facts(core: &CxCore<'_>, state: &mut TextState, out: &adapter::AdapterOut, field: FieldFacts, access: bool) {
    let FieldFacts { masked, read_only, enabled } = field;
    if !access {
        state.rows = None;
        return;
    }
    let origin = out.paint.origin;
    let rows = adapter::Rows::of(&out.layout, out.layout.full(), origin);
    let text = out.layout.full().to_owned();
    let selection = (!masked).then(|| (rows.pos(state.edit.anchor()), rows.pos(state.edit.caret())));
    *core.text_access.borrow_mut() = Some(text_access::TextFacts {
        widget: core.id,
        text,
        masked,
        editable: !read_only,
        disabled: !enabled,
        lines: rows.lines.clone(),
        selection,
        unit: None,
        value_override: None,
    });
    state.rows = Some(rows);
}

/// The component's shown copy of its value, shared.
fn shown_copy<C: Component>(cx: &Cx<'_, C>) -> Option<Shown> {
    cx.shown.clone().map(|shown| shown as Shown)
}

/// Opens the completion list's popup while the adapter holds candidates and closes it otherwise. A popup the host
/// closed (Escape, a press outside) hides the list until the draft changes.
fn drive_completions<C: Component>(cx: &mut Cx<'_, C>, state: &mut TextState) {
    let list = cx.popup("completions");
    let shown = list.is_open(cx);
    if state.completions.sync(shown) {
        list.open(cx);
    } else {
        list.close(cx);
    }
}

/// Applies the typing run's events to the component's value: a parsed draft reaches the binding in the run it is
/// typed, and a commit proposes and commits in one run. Returns whether a commit changed the value.
fn apply_events<C: Component>(cx: &mut Cx<'_, C>, events: Vec<TextEvent<ValueOf<C>>>, on_commit: bool) -> bool {
    let id = cx.core.id;
    let mut committed = false;
    for event in events {
        let running = cx.core.memory.recall::<Gesture<ValueOf<C>>>(gesture_key(id)).is_running();
        match event {
            TextEvent::Propose(value) => cx.propose(value),
            TextEvent::Commit(value) => {
                committed |= cx.value() != Some(&value);
                // A part that applies on commit proposed nothing while typing: its commit is the whole gesture, so the
                // host sees one edit that begins and commits.
                if running || (on_commit && cx.value() != Some(&value)) {
                    cx.propose(value);
                    cx.commit();
                } else if cx.value() != Some(&value) {
                    cx.set(value);
                }
            }
            TextEvent::Cancel(reason) if running => cx.cancel(reason),
            TextEvent::Cancel(_) => {}
        }
    }
    committed
}

/// Whether a scrubbing field was in edit before the press that is now down: a press that becomes a drag scrubs and
/// leaves edit as it found it, and only a click without travel enters it.
#[derive(Clone, Default)]
struct InEditBeforePress(bool);

/// What the driver hands the text step besides the component's run.
pub(crate) struct TextIn<'a> {
    pub services: &'a dyn crate::primitives::Services,
    pub keys: KeyUse,
    pub rtl: bool,
    /// The component senses a drag on its root: it scrubs its value by it.
    pub scrubs: bool,
    /// The enclosing focus scope's Escape rules (`adapter::ScopeEscape`, provided by a dialog or palette).
    pub scope: adapter::ScopeEscape,
    /// The window's access tree is on: the run reports its text facts.
    pub access: bool,
    /// The focus is on the window's menu bar, or in what it opened, and F10 took it from this node.
    pub bar_returns_here: bool,
}

struct PreparedText {
    out: adapter::AdapterOut,
    read_only: bool,
    list_open: bool,
    commit_now: bool,
    was_focused: bool,
    /// The window lost focus in this run while the text part had it.
    window_blur: bool,
    /// The part's edit menu is open and holds its editing focus.
    menu_open: bool,
    /// Focus moved from the text part to another part of its component in this run.
    left_for_part: bool,
    /// What the editor instance keeps of this run for its event-time edits and its paint.
    editor: EditorFacts,
}

/// Runs the text adapter and adjusts focus before the component's typed resolver handles its value.
fn prepare(core: &mut CxCore<'_>, decl: &TextPart, state: &mut TextState, text_in: &TextIn<'_>, commit_now: bool) -> PreparedText {
    let id = core.id;
    let node_focused = core.read_focused();
    let mut focused = node_focused;
    let was_focused = state.focused;
    let enabled = core.resolved.enabled && decl.options.enabled;
    // A component that senses a drag on its root scrubs its value by it: the field takes the pointer only once it is
    // in edit, a press that begins in edit stays the text's (a drag selects), and a click that enters it selects as
    // focus does (`decl.caret`).
    let mut in_edit_before = false;
    if text_in.scrubs {
        let before = core.memory.shown::<InEditBeforePress>(sub(id, "in_edit_before_press")).0;
        if core.press.phase.is_drag() {
            // The root press focused the field; a press that travelled is a scrub, so the field gives the focus back.
            if !before {
                core.surrender_focus();
                focused = false;
            }
        } else if !core.press.phase.button_down() {
            core.memory.shown::<InEditBeforePress>(sub(id, "in_edit_before_press")).0 = focused;
        }
        in_edit_before = core.memory.shown::<InEditBeforePress>(sub(id, "in_edit_before_press")).0;
    }
    let pointer = !text_in.scrubs || in_edit_before || (focused && !core.press.phase.is_drag());
    core.text_takes_pointer = pointer;
    let read_only = core.resolved.read_only || !enabled;
    let env = core.env.to_env();
    let ink = match decl.options.ink {
        _ if !enabled => crate::style::rgba_color(env.tokens.color.text.disabled),
        Some(own) => crate::style::ink_color(&env.tokens, own),
        None => crate::style::rgba_color(env.tokens.color.text.normal),
    };
    let held = core.popup(EDIT_MENU).is_open_in(core);
    let current = decl.options.resting.as_deref().filter(|_| !focused && !held && state.draft.is_none()).unwrap_or(&decl.shown);
    // The bound caret is compared with the engine's before anything else this run moves it: last run reported the
    // engine's caret, so only an app write differs here. A composition keeps its caret.
    let caret_placed =
        state.edit.preedit().is_none() && adapter::place_caret(state, &state.draft.clone().unwrap_or_else(|| decl.shown.clone()), decl.options.caret);
    serve_access(core, state, read_only);
    let select_all = (std::mem::take(&mut state.select_all) || decl.options.select_all) && state.edit.preedit().is_none();
    if select_all {
        let text = state.draft.clone().unwrap_or_else(|| current.to_owned());
        state.edit.select_all(&text);
    }
    let menu_held = state.held_selection.is_some();
    // A menu bar the keyboard goes back to the part from has the focus: its menus' Cut and Copy act on the selection
    // the part keeps for them. Only a part that had the focus last run, or keeps a selection already, is gone back to.
    let bar_held = text_in.bar_returns_here && (was_focused || menu_held);
    // Focus that arrived since the last run places the caret before this run's input is applied, so the first text
    // typed replaces a selection. Focus back from the edit menu is no arrival.
    let arrived = focused && !was_focused && !held && !menu_held && core.active_part().is_none();
    // Focus that arrives with a press on the part came with the pointer.
    let by_pointer = core.press.phase.button_down();
    if arrived {
        arrive(core, decl, state, by_pointer, select_all);
    }
    let editor = EditorFacts {
        part_id: crate::contract::rt::node::part_id(PartRef::from(decl.key)),
        rect: decl.rect,
        origin: core.rect.min,
        shown: decl.shown.clone(),
        options: decl.options.clone(),
        config: craft_ui_rt::text_edit::EditConfig {
            multiline: decl.options.multiline(),
            mask: decl.options.mask,
            limit: decl.options.limit,
            read_only,
            os: core.context().os(),
        },
        editable: !read_only && pointer && decl.options.caret.is_none() && decl.options.complete.is_none(),
        holds_typing: decl.options.applies_on_commit,
        draft_read: false,
        env: env.clone(),
        rtl: text_in.rtl,
        ink,
        enabled,
        underline: env.tokens.stroke.thin,
        blinks: crate::runtime::motion::blinks(&core.env.motion()),
        scale: text_in.services.scale(),
        fonts: text_in.services.fonts(),
        ctx: core.context().clone(),
    };
    let out = adapter::run(
        core,
        state,
        adapter::AdapterIn {
            services: text_in.services,
            key: decl.key,
            part_id: crate::contract::rt::node::part_id(PartRef::from(decl.key)),
            rect: decl.rect,
            shown: &decl.shown,
            options: &decl.options,
            keys: text_in.keys,
            read_only,
            enabled,
            pointer,
            rtl: text_in.rtl,
            focused: focused && core.active_part().is_none(),
            held,
            keeps_selection: held || bar_held,
            ink,
            list_open: core.popups.any_open(),
            placeholder: decl.options.placeholder.as_ref().map(|label| label.as_str()),
            underline: env.tokens.stroke.thin,
            caret_placed,
            scope: text_in.scope,
        },
    );
    // Focus that moved to another part of the component leaves the text part like a focus loss: the draft commits.
    let left_for_part = focused && core.active_part().is_some();
    if left_for_part {
        state.focused = false;
    }
    // A window deactivation is no edit's end: the draft stays for the next Enter or a press elsewhere.
    let window_blur = was_focused && !core.context().window_focused();
    let commit_now = (commit_now || (was_focused && left_for_part)) && !window_blur;
    // A caller can ask for focus after showing the field: the selection is asked for again next run, so focus gain
    // cannot replace it with the default caret.
    if decl.options.select_all && select_all && !out.focused {
        state.select_all = true;
    }
    if state.select_on_click {
        if out.clicked && out.focused {
            state.edit.select_all(&decl.shown);
            state.select_on_click = false;
        } else if !out.focused || !core.press.phase.button_down() {
            // A drag, or a press that ended elsewhere: the pointer's caret or range stays.
            state.select_on_click = false;
        }
    }
    let list_open = core.popups.any_open();
    PreparedText { out, read_only, list_open, commit_now, was_focused, window_blur, menu_open: held, left_for_part, editor }
}

/// Places the caret as focus arrives on the text part: where the codec puts it, or over the whole text for
/// `select_on_focus`, or when a select was asked for (`select_all`). `select_on_focus` is for focus by key or request:
/// focus a pointer press brings (`by_pointer`) keeps the caret or range the pointer makes, and a plain click selects
/// the whole text once it is released (`TextState::select_on_click`).
fn arrive(core: &CxCore<'_>, decl: &TextPart, state: &mut TextState, by_pointer: bool, select_all: bool) {
    // A dialog that opens on this field selects its whole text whatever the codec's caret, so typing replaces it
    // (photocraft#15540).
    let opened = !decl.options.keep_caret_on_open && core.focus.arrived_origin == Some(crate::runtime::focus::FocusOrigin::Open);
    if by_pointer && decl.options.select_on_focus && !opened && !select_all {
        state.select_on_click = true;
        return;
    }
    let text = state.draft.clone().unwrap_or_else(|| decl.shown.clone());
    match if opened || select_all { Caret::All } else { decl.caret } {
        Caret::All => state.edit.select_all(&text),
        // A bound caret is where the app put it: focus arriving keeps it.
        _ if decl.options.caret.is_some() => {}
        _ => state.edit.select(&text, text.len(), text.len()),
    }
}

/// Step 8b: runs the text adapter at the part's rect, then the typing run over what it recorded, and applies the
/// run's events: a typed value reaches the binding in the run it is typed. Returns the keys the part's stop registers.
pub(crate) fn run<C: Component>(cx: &mut Cx<'_, C>, step: &mut TextStep, text_in: TextIn<'_>) -> Option<KeyUse> {
    let keys = run_part(cx, step, text_in);
    run_selections(cx.core, &step.selections).or(keys)
}

/// Step 8b for the text part: the adapter, then the typing run over what it recorded, applied through `Cx`.
fn run_part<C: Component>(cx: &mut Cx<'_, C>, step: &mut TextStep, text_in: TextIn<'_>) -> Option<KeyUse> {
    let decl = step.decl.as_mut()?;
    let resolve = decl.resolve.take()?;
    let Ok(resolve) = resolve.downcast::<Resolve<ValueOf<C>>>() else {
        debug_assert!(false, "the text part's codec value is the component's value");
        return None;
    };
    let resolve = *resolve;
    let part = &decl.part;
    let mut state = cx.core.instance(EditorInstance::default).take_state();
    // A part whose node is new (not shown last frame) lost its focus, and its typing run with it: the part starts
    // afresh from its value.
    if crate::runtime::memory::Remember::appeared(cx) {
        state = TextState::default();
    }
    (decl.values.resync)(&mut state, shown_copy(cx).as_ref());
    let keys = text_in.keys;
    let held = cx.core.input().iter().any(|input| matches!(input, crate::contract::rt::node::NodeInput::HeldPress));
    let text = prepare(cx.core, part, &mut state, &text_in, press_left(cx.core.input()));
    let PreparedText { out, read_only, list_open, commit_now, was_focused, window_blur, menu_open, left_for_part, editor } = text;
    for command in out.unhandled.iter().copied().filter_map(crate::runtime::commands::EditCommands::of) {
        use crate::runtime::commands::Commands as _;
        cx.fire(command, crate::runtime::commands::FireSource::Key);
    }
    if part.options.complete.is_some() {
        drive_completions(cx, &mut state);
    }
    if window_blur && state.end == Some(End::Blur) {
        state.end = None;
    }
    if part.options.holds_drafts && held && state.end.is_none() {
        // A press on a part declared `holds_drafts`, or in a popup above the field, kept the focus: the draft shows as
        // its value would.
        state.end = Some(End::Rewrite { refuses: false });
    }
    let keeps_escape = part.options.keep_on_escape && !part.options.clear_on_escape && !read_only && cx.core.resolved.enabled && part.options.enabled;
    let resolved = resolve(&mut state, cx.value(), commit_now, keeps_escape);
    if resolved.escaped && keeps_escape && !state.invalid {
        // The same Escape goes on to the enclosing scope in this run, which still finds this focused stop; the field
        // lets focus go once the frame's builds are done, unless a scope the Escape closed returned it first.
        cx.core.intents.pass_on(craft_behavior::Intent::Cancel);
        cx.core.surrender_focus();
    }
    if resolved.refused {
        cx.core.context().refuse();
    }
    if resolved.rewritten {
        let draft = state.draft.clone().unwrap_or_default();
        state.edit.select_all(&draft);
        cx.core.run.wake.set(true);
    }
    if let Some(baseline) = out.baseline {
        cx.core.paint.borrow_mut().baseline.get_or_insert(baseline);
    }
    let enabled = cx.core.resolved.enabled && part.options.enabled;
    facts(cx.core, &mut state, &out, FieldFacts { masked: part.options.mask, read_only, enabled }, text_in.access);
    if let Some(caret) = out.caret {
        cx.core.ime_cursor(caret);
    }
    cx.core.text_invalid = state.invalid;
    cx.core.text_unparsed = part.options.unparsed.clone().filter(|_| state.invalid);
    cx.core.escape_to_list = state.completions.open || list_open;
    if state.draft.is_some() || (part.options.clear_on_escape && !out.layout.full().is_empty()) || (keeps_escape && out.focused) {
        cx.core.hold_escape();
    }
    let completions = state.completions.items.clone();
    // The caret after every move of this run, which a bound caret is written back from.
    let caret = Some(state.edit.caret());
    let composing = state.edit.preedit().is_some();
    // The keys the part's stop registers, as this run's edits left them.
    let stop_keys = adapter::with_idle(&state, adapter::keys_of(keys, &part.options, state.draft.is_some()));
    let mut outcome = resolved.outcome;
    outcome.layout = Some(out.layout);
    // The caret shows while the part holds focus; its blink is the node's paint.
    outcome.caret_visible = out.focused;
    outcome.composing = composing;
    outcome.completions = completions;
    outcome.clicked = out.clicked;
    // A Tab off the part reports its direction; any other loss (a press, a request, the node going) reports none.
    let left_by_tab = if was_focused && !out.focused { tabbed_off(cx.core.input()) } else { None };
    // The edit menu holds the part's editing focus while it is open: key focus that is with the menu is not lost
    // until the menu is gone and focus is not back.
    let text_lost_focus = was_focused && !menu_open && (!out.focused || left_for_part);
    cx.core.texts =
        Some((part.key, Box::new(RecordedText { outcome, submit_mods: resolved.submit_mods, left_by_tab, tab: out.tab, caret, text_lost_focus })));
    apply_events(cx, resolved.events, part.options.applies_on_commit);
    state.seen = shown_copy(cx);
    let access = cx.core.text_access.borrow().clone();
    cx.core.instance(EditorInstance::default).keep(state, editor, (out.paint, out.caret), access);
    cx.core.submitted |= resolved.submitted;
    // A read-only multi-line part makes no line break, so its Enter goes on to the default button.
    if keys.submits && !(read_only && part.options.multiline()) {
        cx.core.intents.take(craft_behavior::Intent::Submit);
    }
    cx.core.escaped |= resolved.escaped;
    Some(stop_keys)
}

/// The direction of the Tab that moved focus off the node this run, from the last focus loss its queue holds.
/// A pointer press elsewhere took the focus in this run, or would have but a node that keeps the focus kept it: the draft
/// commits now, before the page that press switches can remove the field.
pub(crate) fn press_left(input: &[crate::contract::rt::node::NodeInput]) -> bool {
    use crate::contract::rt::node::NodeInput;
    input.iter().any(|item| matches!(item, NodeInput::Focus { gained: false, cause: craft_ui_rt::FocusCause::Pointer } | NodeInput::KeptPress))
}

fn tabbed_off(input: &[crate::contract::rt::node::NodeInput]) -> Option<bool> {
    use crate::contract::rt::node::NodeInput;
    input.iter().rev().find_map(|item| match item {
        NodeInput::Focus { gained: false, cause } => Some(match cause {
            craft_ui_rt::FocusCause::Tab { forward } => Some(*forward),
            _ => None,
        }),
        _ => None,
    })?
}

impl CxCore<'_> {
    /// Gives up key focus once the frame's builds are done, if the node still holds it then: a scrubbing field after
    /// a scrub, a field whose Escape leaves it or hands it on. The driver asks ui-rt after the run.
    pub(crate) fn surrender_focus(&self) {
        self.run.surrender.set(true);
    }
}

impl<C: Component> Cx<'_, C> {
    /// Changes the text part's draft in the next run: `Some(text)` puts `text` in as a change of the typing run (one
    /// that begins the run when none is under way), the caret at its end; `None` ends the run with the text from
    /// before it, without the run's Escape reaching the host. A combo box's keys in its open list put the active
    /// option's text in, and its list's Escape puts the typed text back.
    pub fn set_draft(&mut self, text: Option<String>) {
        self.core.instance(EditorInstance::default).state.get_mut().change =
            Some(text.map_or(adapter::DraftChange::Revert, adapter::DraftChange::Text));
        self.core.run.wake.set(true);
    }

    /// Selects the whole text of the text part at the start of the next run, as a field that takes focus with
    /// `select_on_focus` does: a font field's click that opens its list selects the name, so typing replaces it.
    pub fn select_all_text(&mut self) {
        self.core.instance(EditorInstance::default).state.get_mut().select_all = true;
        self.core.run.wake.set(true);
    }

    /// Accepts candidate `at` of the text part's completion list in the next run: a click on a row of the list.
    #[doc(hidden)]
    pub fn pick_completion(&mut self, at: usize) {
        self.core.instance(EditorInstance::default).state.get_mut().completions.picked = Some(at);
        self.core.run.wake.set(true);
    }

    /// The key of the text part step 8b ran in this run; `None` for a component that declared none.
    pub fn text_part(&self) -> Option<PartKey> {
        self.core.texts.as_ref().map(|(part, _)| *part)
    }

    /// The result of the text part `key` this run: the draft, the laid-out text and the caret blink. `None` while
    /// the text service has not produced one (a part first registered this run), and for a key `parts` never
    /// registered, which is a debug assertion.
    pub fn text<V: 'static>(&self, key: &TextKey<V>) -> Option<&TextOutcome<V>> {
        self.core.text_read.set(true);
        let outcome =
            self.core.texts.as_ref().filter(|(part, _)| *part == key.key()).and_then(|(_, text)| text.as_any().downcast_ref::<RecordedText<V>>());
        let outcome = outcome.map(|recorded| &recorded.outcome);
        debug_assert!(outcome.is_some() || self.core.texts.is_none(), "the text part {:?} was never registered by `parts`", key.key());
        outcome
    }
}

/// What the editor instance keeps of its part's last run: where the part lies, how it edits and how it looks.
pub(crate) struct EditorFacts {
    /// The text part's ui-rt part id, which its presses carry.
    part_id: u64,
    /// The part's rect, window coordinates.
    rect: Rect,
    /// The node's origin, window coordinates: the pointer comes in the node's own.
    origin: craft_ui_rt::Pos2,
    /// The value's text, which an edit with no draft open starts from.
    shown: String,
    options: TextOptions,
    config: craft_ui_rt::text_edit::EditConfig,
    /// The part edits on its own: editable, takes the pointer, and nothing else in its component takes its keys (no
    /// bound caret, no completion list, no list it drives).
    editable: bool,
    /// Typed text stays in the editor until the typing run ends (`TextOptions::applies_on_commit`).
    holds_typing: bool,
    /// The component's run read the part's result (`Cx::text`): every edit goes to the run, which reads the draft.
    draft_read: bool,
    env: crate::runtime::env::Env,
    rtl: bool,
    ink: crate::primitives::Color32,
    enabled: bool,
    underline: f32,
    blinks: bool,
    /// What the instance's paint lays the text out with: the run's scale, font stack facts and context.
    scale: f32,
    fonts: crate::fonts::StackFacts,
    ctx: crate::contract::Context,
}

/// The text part's retained instance (contract-rt 4), which the text step creates for every text part. It owns the
/// editing engine and the typing run's draft (`TextState`), which the run takes and puts back. As they arrive it takes
/// the inputs that change only the editor: a press, drag and release on the focused part, caret moves, deletes and
/// typing that stays in the editor (`holds_typing`), and the input method's preedit. Each repaints the editor's text
/// node and runs nothing. Every other input goes to the run (`Took::No`), which applies it from the same state:
/// Enter, Escape and Tab, focus changes, paste and edit commands, typing that applies as typed, and every key of a
/// part whose component reads its draft.
///
/// The editor's text, caret and selection are its own child node's display list, which `paint` records: the
/// component's paint never draws them. While the access tree is on it also reports them: after an edit it made alone,
/// its paint takes the value, selection and text runs from the text it placed, and the node's access node shows those
/// in place of the run's.
#[derive(Default)]
pub(crate) struct EditorInstance {
    /// A cell: the paint places the text (`paint` takes `&self`) and the next input reads where it lies.
    state: RefCell<TextState>,
    facts: Option<EditorFacts>,
    /// An edit since the text was last placed: the paint places it again.
    stale: std::cell::Cell<bool>,
    /// What the text node shows, in the node's coordinates.
    shown: RefCell<Option<craft_ui_rt::text_edit::EditPaint>>,
    /// The caret in the node's coordinates while focused, for the input method.
    caret: std::cell::Cell<Option<Rect>>,
    /// The text facts the node reports, while the access tree is on: the run's, then the instance's own once its paint
    /// placed an edit it made alone (`own_access`).
    access: RefCell<Option<text_access::TextFacts>>,
    own_access: std::cell::Cell<bool>,
}

impl EditorInstance {
    /// The state for the run, which puts it back with [`EditorInstance::keep`].
    fn take_state(&mut self) -> TextState {
        std::mem::take(self.state.get_mut())
    }

    /// Keeps the run's state, facts, placed paint (window coordinates) and text facts (`None` while the access tree is
    /// off).
    fn keep(
        &mut self,
        state: TextState,
        facts: EditorFacts,
        (paint, caret): (craft_ui_rt::text_edit::EditPaint, Option<Rect>),
        access: Option<text_access::TextFacts>,
    ) {
        let origin = facts.origin.to_vec2();
        let mut paint = paint;
        paint.origin -= origin;
        paint.clip = paint.clip.translate(-origin);
        *self.state.get_mut() = state;
        *self.shown.get_mut() = Some(paint);
        self.caret.set(caret.map(|caret| caret.translate(-origin)));
        self.facts = Some(facts);
        self.stale.set(false);
        *self.access.get_mut() = access;
        self.own_access.set(false);
    }

    /// The caret in the node's coordinates, for `ime_cursor`.
    pub(crate) fn ime_caret(&self) -> Option<Rect> {
        self.caret.get()
    }

    /// The input as an edit the editor makes alone; `None` for one the run must see.
    fn local(facts: &EditorFacts, state: &TextState, input: &NodeInput) -> Option<LocalEdit> {
        use craft_behavior::{EditorInput, Intent, NavMove, PointerButton};
        if !facts.editable || facts.draft_read {
            return None;
        }
        let typing = state.focused && facts.holds_typing && state.edit.preedit().is_none();
        match input {
            NodeInput::Pointer { button: PointerButton::Primary, part, pos, gesture, mods, .. } if *part == facts.part_id && state.focused => {
                Some(LocalEdit::Pointer(*gesture, *mods, *pos + facts.origin.to_vec2()))
            }
            NodeInput::Ime(editor) if state.focused && facts.holds_typing => Some(LocalEdit::Editor(editor.clone())),
            NodeInput::Intent { intent, .. } if state.focused => match intent {
                Intent::Text(text) if typing && !text.chars().next().is_some_and(|c| facts.options.commit_on.contains(&c)) => {
                    Some(LocalEdit::Editor(EditorInput::Text(text.clone())))
                }
                Intent::Delete { forward, by, shift, .. } if typing => Some(LocalEdit::Editor(EditorInput::delete_with_shift(*forward, *by, *shift))),
                // Up, Down and the page keys step a value or leave a single line; the run decides them.
                Intent::Move(mv @ (NavMove::Back | NavMove::Forward), mods) if !facts.options.arrows_from_end => {
                    Some(LocalEdit::Editor(EditorInput::Move(*mv, *mods)))
                }
                _ => None,
            },
            _ => None,
        }
    }
}

impl EditorInstance {
    /// How `input` ends the edit of a field that holds its typing until it ends (a rename editor): Enter without Shift,
    /// Escape, or a focus loss that Tab did not make. `None` for any other input, and while a composition is open.
    fn ends(facts: &EditorFacts, state: &TextState, input: &NodeInput) -> Option<crate::contract::items::rename::RenameEndBy> {
        use crate::contract::items::rename::RenameEndBy;
        use craft_behavior::Intent;
        if !(facts.editable && facts.holds_typing && state.focused) || state.edit.preedit().is_some() {
            return None;
        }
        match input {
            NodeInput::Intent { intent: Intent::Submit, shift: false, .. } => Some(RenameEndBy::Enter),
            NodeInput::Intent { intent: Intent::Cancel, .. } => Some(RenameEndBy::Escape),
            NodeInput::Focus { gained: false, cause } if !matches!(cause, craft_ui_rt::FocusCause::Tab { .. }) => Some(RenameEndBy::Blur),
            _ => None,
        }
    }
}

/// An input the editor applies alone.
enum LocalEdit {
    /// A primary press phase on the part, at a window point.
    Pointer(craft_ui_rt::Gesture, craft_keymap::Mods, craft_ui_rt::Pos2),
    Editor(craft_behavior::EditorInput),
}

impl crate::contract::Instance for EditorInstance {
    type Out = ();

    fn handle(&mut self, input: &NodeInput, cx: &mut crate::contract::HandleCx<'_, '_, ()>) -> crate::contract::Took {
        let Some(facts) = &self.facts else { return crate::contract::Took::No };
        let state = self.state.get_mut();
        // A rename editor under a collection on the model ends its edit at event time: the collection reports the end
        // (`RenameWatch`) and its next run takes the editor away, so the editor keeps no draft for a run of its own.
        if let Some(by) = EditorInstance::ends(facts, state, input) {
            let typed = state.draft.as_ref().is_some_and(|draft| *draft != facts.shown);
            let text = state.draft.clone().unwrap_or_else(|| facts.shown.clone());
            let end = crate::contract::items::rename::RenameEnd { by, text, typed };
            if crate::contract::items::rename::RenameWatch::end(cx.event(), &end) {
                state.draft = None;
                state.dirty = true;
                self.stale.set(true);
                cx.repaint();
                return crate::contract::Took::Yes;
            }
        }
        let Some(edit) = EditorInstance::local(facts, state, input) else { return crate::contract::Took::No };
        let mut text = state.draft.clone().unwrap_or_else(|| facts.shown.clone());
        let edited = match edit {
            LocalEdit::Pointer(gesture, mods, at) => {
                adapter::pointer_at(state, &mut text, &facts.config, (gesture, craft_behavior::PointerButton::Primary, mods, at));
                false
            }
            LocalEdit::Editor(editor) => {
                let geometry = state.placed.clone();
                let applied = state.edit.apply(&mut text, &editor, &facts.config, geometry.as_ref().map(|p| p.geometry(&state.edit)).as_ref());
                applied.text_changed
            }
        };
        if edited {
            cx.call(crate::contract::TextChange(text.clone()));
            state.draft = Some(text);
            state.dirty = true;
            // An open draft holds the next Escape, which reverts it, as the run holds it for a draft (`hold_escape`).
            cx.hold_escape();
        }
        self.stale.set(true);
        cx.repaint();
        if self.access.get_mut().is_some() {
            cx.request_access();
        }
        crate::contract::Took::Yes
    }

    /// The editor's text, caret and selection are its child node's.
    fn paints(&self) -> bool {
        true
    }

    /// Places the text again after an edit the instance made, then shows it.
    fn paint(&self, cx: &mut crate::contract::InstancePaint<'_, '_>) {
        let Some(facts) = &self.facts else { return };
        if self.stale.replace(false) {
            let mut state = self.state.borrow_mut();
            let base = state.draft.clone().unwrap_or_else(|| facts.shown.clone());
            let now = cx.time();
            let placed = cx.services((facts.scale, facts.fonts, &facts.ctx), |services| {
                let place_in = adapter::PlaceIn {
                    services,
                    env: &facts.env,
                    rect: facts.rect,
                    options: &facts.options,
                    rtl: facts.rtl,
                    ink: facts.ink,
                    placeholder: facts.options.placeholder.as_ref().map(|label| label.as_str()),
                    enabled: facts.enabled,
                    focused: state.focused,
                    underline: facts.underline,
                    blinks: facts.blinks,
                    reveal: true,
                    edited: state.dirty,
                    now,
                };
                adapter::place(&mut state, &base, &facts.config, &place_in)
            });
            let origin = facts.origin.to_vec2();
            if let Some(access) = self.access.borrow_mut().as_mut() {
                let rows = adapter::Rows::of(&placed.layout, placed.layout.full(), placed.paint.origin);
                access.text = placed.layout.full().to_owned();
                access.selection = (!access.masked).then(|| (rows.pos(state.edit.anchor()), rows.pos(state.edit.caret())));
                access.lines.clone_from(&rows.lines);
                state.rows = Some(rows);
                self.own_access.set(true);
            }
            let mut paint = placed.paint;
            paint.origin -= origin;
            paint.clip = paint.clip.translate(-origin);
            *self.shown.borrow_mut() = Some(paint);
            self.caret.set(placed.caret.map(|caret| caret.translate(-origin)));
        }
        if let Some(edit) = self.shown.borrow().as_ref() {
            edit.paint(cx.canvas());
        }
    }

    /// The text facts the paint took from an edit the instance made alone; the run's report stands until then.
    fn access(&self, cx: &mut crate::contract::InstanceAccess<'_>) {
        if let (true, Some(access), Some(facts)) = (self.own_access.get(), self.access.borrow().as_ref(), &self.facts) {
            cx.text(access.clone(), facts.origin);
        }
    }
}

impl CxCore<'_> {
    /// Step 17's note of what the run did with its text part after step 8b: it read the part's result (`Cx::text`),
    /// or its field drives a list (`drive_list`), either of which sends every edit of the next frame to the run.
    pub(crate) fn keep_text_reads(&mut self) {
        if self.texts.is_none() {
            return;
        }
        let read = self.text_read.get() || self.run.drives.get().is_some();
        if let Some(facts) = self.instance(EditorInstance::default).facts.as_mut() {
            facts.draft_read = read;
        }
    }
}
