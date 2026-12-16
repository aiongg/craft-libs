//! What every editing panel shares: the scope and modes its edits go to, the edits it sends the session, the help line
//! of a refused edit, and the notice of a session that takes no edits.

use crate::code::{modes_marks, scope_code};
use crate::file_commands::ThemeFileCommands;
use craft_behavior::{EditEvent, EditEvents};
use craft_color_ui::ui::PickedColor;
use craft_theme::edit::{Key, Modes, PinSlot, Scope, Seed, seed_overrides};
use craft_theme::variant::Tone;
use craft_theme::{ColorToken, Rgba, ThemeDef};
use craft_theme_editor::{Compound, SessionEdit};
use craft_theme_editor::{ReadOnly, Refusal};
use craft_ui::contract::{Pattern, Show as _};
use craft_ui::form::Help;
use craft_ui::notices::{Notice, NoticeAction};
use egui::Ui;

/// The help line of a field showing the values `shows` accepts: the first error of `refused` when it is about one of
/// them.
pub(crate) fn refusal_help(refused: Option<&Refusal>, shows: impl Fn(&Key) -> bool) -> Option<Help> {
    refusal_message(refused, shows).map(|message| Help::Status(Tone::Bad, message.into()))
}

/// The first error of `refused` when it refused a value `shows` accepts.
pub(crate) fn refusal_message(refused: Option<&Refusal>, shows: impl Fn(&Key) -> bool) -> Option<String> {
    let refused = refused.filter(|refused| refused.keys.iter().any(&shows))?;
    Some(refused.errors.0.first()?.message())
}

/// The session edits of a control's `events`: a gesture's steps under `label`, each value made an edit by `edit`. A
/// value `edit` makes nothing of (a cleared number) sends nothing. A commit sends its value as the gesture's last
/// proposal first, since the events fold the last update into the commit.
pub(crate) fn session_edits<T, E: Into<Compound>>(events: &EditEvents<T>, label: &str, edit: impl Fn(&T) -> Option<E>) -> Vec<SessionEdit> {
    let mut out = Vec::new();
    for event in events.iter() {
        match event {
            EditEvent::Begin { id, .. } => out.push(SessionEdit::begin(*id, label)),
            EditEvent::Update { id, value, .. } => out.extend(edit(value).map(|edit| SessionEdit::update(*id, edit))),
            EditEvent::Commit { id, after, .. } => {
                out.extend(edit(after).map(|edit| SessionEdit::update(*id, edit)));
                out.push(SessionEdit::commit(*id));
            }
            EditEvent::Cancel { id, reason, .. } => out.push(SessionEdit::cancel(*id, *reason)),
            EditEvent::Set { after, .. } => out.extend(edit(after).map(|edit| SessionEdit::set(edit, label))),
            _ => {}
        }
    }
    out
}

/// The colour a colour popover over a theme colour binds, held in the popover's container memory: the picker's own
/// colour while its 8-bit sRGB is the theme's, so the model values it edits stay with it and a running gesture sees
/// its proposal echoed back (the theme keeps 8 bits a channel), else the theme's colour.
#[derive(Clone, Default)]
pub(crate) struct HeldColor(Option<PickedColor>);

impl HeldColor {
    /// The binding's place for the theme colour `shown`.
    pub(crate) fn of(&mut self, shown: Rgba) -> &mut PickedColor {
        let held = self.0.get_or_insert_with(|| PickedColor::rgb(shown.into()));
        if Rgba::from(held.color) != shown {
            *held = PickedColor::rgb(shown.into());
        }
        held
    }
}

/// The session edits of a colour control's `events`, each colour made an edit by `edit`.
pub(crate) fn color_edits<E: Into<Compound>>(events: &EditEvents<PickedColor>, label: &str, edit: impl Fn(Rgba) -> E) -> Vec<SessionEdit> {
    session_edits(events, label, |picked| Some(edit(Rgba::from(picked.color))))
}

/// The head of an editing panel: where its edits go, as codes (`☀☾ · photocraft ◑ hc`), and, for a session that
/// takes none, why; a built-in theme's notice offers Save a Copy….
#[derive(Pattern)]
pub(crate) struct LayerHeader<'a> {
    scope: &'a Scope,
    modes: Modes,
    read_only: Option<ReadOnly>,
}

impl<'a> LayerHeader<'a> {
    /// The head over `scope` and `modes`, read-only for `read_only`.
    pub(crate) fn new(scope: &'a Scope, modes: Modes, read_only: Option<ReadOnly>) -> Self {
        LayerHeader { scope, modes, read_only }
    }

    /// Shows the scope line and the read-only notice.
    pub(crate) fn show(self, ui: &mut Ui) {
        let LayerHeader { scope, modes, read_only } = self;
        let mut shown = scope_code(scope);
        shown.marks.splice(0..0, modes_marks(modes));
        shown.show(ui);
        read_only_notice(ui, read_only);
    }
}

/// "Let `seed` drive all": the overrides of `seed` ([`seed_overrides`]) reverted as one undo step. `None` when none of
/// `roles` is pinned in `slot` in those modes.
pub(crate) fn drive_all(theme: &ThemeDef, slot: &PinSlot, modes: Modes, seed: Seed, roles: &[ColorToken]) -> Option<SessionEdit> {
    let changes = seed_overrides(theme, slot, modes, roles);
    (!changes.is_empty()).then(|| SessionEdit::revert_changes(changes, crate::words::clear_overrides(seed)))
}

/// Why a session takes no edits, as a notice; a built-in theme's offers Save a Copy…. Nothing for an editable session.
pub(crate) fn read_only_notice(ui: &mut Ui, read_only: Option<ReadOnly>) {
    match read_only {
        Some(ReadOnly::Builtin) => {
            Notice::new(Tone::Info, ReadOnly::Builtin.notice()).action(NoticeAction::command(ThemeFileCommands::SaveCopy)).show(ui);
        }
        Some(read_only) => {
            Notice::new(Tone::Info, read_only.notice()).show(ui);
        }
        None => {}
    }
}
