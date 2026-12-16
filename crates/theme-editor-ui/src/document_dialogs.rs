//! The dialogs of the document steps on egui: [`DocumentDialogs`] opens each question [`ThemeDocuments`] asks
//! ([`DocumentDialog`]) on the shell's dialog host and takes the answers back to it.

use crate::info_dialog::{self, INFO_KEY, info_answer};
use crate::new_theme_dialog::{self, NewThemeSettings};
use crate::stroke_dialog::{self, STROKE_KEY, stroke_answer};
use craft_theme::ThemeId;
use craft_theme_editor::{
    ConflictChoice, ConflictDialog, DocumentCx, DocumentDialog, DocumentsOutput, NameAnswer, NameDialog, Place, ThemeDocuments,
};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Show as _, ShowContainer as _};
use craft_ui::dialog::{
    CloseScope, DialogHost, DialogId, DialogResult, DialogStack, HostedUnsavedChangesDialog, Prompt, StackDialog, UnsavedChangesDialog, dialog_id,
};
use craft_ui::form::{Field, Help};
use craft_ui::patterns::form_dialogs::{FormDialog, HostedNewDocument, HostedPropertiesDialog};
use craft_ui::patterns::preferences::appearance::ThemeThumbnails;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::text::TextField;
use egui::Ui;

/// The name dialog: a form dialog with a name field and the place. OK is refused while the name gives no id.
struct NamePrompt {
    id: DialogId,
    title: &'static str,
    offers_place: bool,
    value: NameAnswer,
    open: bool,
}

impl NamePrompt {
    fn new(dialog: &NameDialog) -> Self {
        NamePrompt {
            id: dialog_id("theme.name"),
            title: dialog.title(),
            offers_place: dialog.offers_place(),
            value: NameAnswer::new(dialog.name(), Place::Library),
            open: true,
        }
    }
}

impl StackDialog for NamePrompt {
    type Result = NameAnswer;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<NameAnswer>> {
        let offers_place = self.offers_place;
        let places = [Entry::new(Place::Library, "In the library"), Entry::new(Place::Elsewhere, "Another folder…")];
        let shown = FormDialog::new(self.title, Bind::bound(&mut self.value)).opened(Bind::bound(&mut self.open)).show(ui, |ui, _, value| {
            let id = ThemeId::slug(&value.name);
            let help = match &id {
                Some(id) => Help::Text(format!("Id: {}", id.as_str()).into()),
                None => Help::Text("The name needs a letter or a digit".into()),
            };
            Field::new("Name").help(help).show(ui, |ui, _| {
                TextField::new("Name", Bind::bound(&mut value.name)).show(ui);
            });
            if offers_place {
                Field::new("Place").show(ui, |ui, _| {
                    Segmented::new("Place", Bind::bound(&mut value.place), &places).show(ui);
                });
            }
            id.is_some()
        });
        match (shown.accepted, shown.closed) {
            (Some(value), _) => Some(DialogResult::Ok(value)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("theme.name")
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<NameAnswer> {
        ThemeId::slug(&self.value.name).is_some().then(|| self.value.clone())
    }

    fn json_fields(&self) -> Option<serde_json::Value> {
        let place = match self.value.place {
            Place::Elsewhere => "elsewhere",
            _ => "library",
        };
        Some(serde_json::json!({ "name": self.value.name, "place": place }))
    }

    fn set_json_field(&mut self, _: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        use craft_ui::dialog::FieldRefusal;
        match (field, value.as_str()) {
            ("name", Some(name)) => self.value.name = name.to_owned(),
            ("place", Some("library")) if self.offers_place => self.value.place = Place::Library,
            ("place", Some("elsewhere")) if self.offers_place => self.value.place = Place::Elsewhere,
            ("name" | "place", _) => return Err(FieldRefusal::Rejects(&value).message(field)),
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        Ok(())
    }
}

/// The conflict dialog, in the platform's order of answers.
struct ConflictPrompt {
    id: DialogId,
    asked: ConflictDialog,
    open: bool,
}

/// An answer of the conflict dialog: the choice (none for Cancel), its label and its role.
type ConflictAnswer = (Option<ConflictChoice>, &'static str, DialogRole);

/// The answers to a theme's conflict, in the order given to the prompt.
const CONFLICT_ANSWERS: [ConflictAnswer; 4] = [
    (Some(ConflictChoice::Reload), "Reload", DialogRole::Alternate),
    (Some(ConflictChoice::Overwrite), "Overwrite", DialogRole::Destructive),
    (None, "Cancel", DialogRole::Cancel),
    (Some(ConflictChoice::SaveAs), "Save As…", DialogRole::Alternative),
];

/// The answers to a companion's conflict, in the order given to the prompt.
const COMPANION_CONFLICT_ANSWERS: [ConflictAnswer; 2] =
    [(Some(ConflictChoice::Overwrite), "Overwrite", DialogRole::Destructive), (None, "Cancel", DialogRole::Cancel)];

impl StackDialog for ConflictPrompt {
    type Result = ConflictChoice;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<ConflictChoice>> {
        let message = format!("Another app changed “{}” since it was opened or saved.", self.asked.name());
        let (table, title, paragraph): (&[ConflictAnswer], _, _) = match self.asked.companion() {
            Some(companion) => (
                &COMPANION_CONFLICT_ANSWERS,
                format!("The {} changed on disk", companion.noun()),
                "Overwrite replaces it with your version. Cancel leaves both as they are.",
            ),
            None => (
                &CONFLICT_ANSWERS,
                "The theme changed on disk".to_owned(),
                "Reload shows the file as it is now and drops your changes. Overwrite replaces it with your version. Save As keeps both.",
            ),
        };
        let answers: Vec<FooterButton> = table.iter().map(|(_, label, role)| FooterButton::new(*label, *role)).collect();
        let shown = Prompt::new(title, message).paragraph(paragraph).answers(answers).opened(Bind::bound(&mut self.open)).show(ui);
        match (shown.picked.and_then(|at| table.get(at)).map(|(choice, ..)| *choice), shown.closed) {
            (Some(Some(choice)), _) => Some(DialogResult::Ok(choice)),
            (Some(None), _) | (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("theme.conflict")
    }
}

/// The dialogs of one [`ThemeDocuments`] on the host's dialog stack. It keeps the thumbnails New Theme showed last, for
/// the themes that did not change since.
#[derive(Default)]
pub struct DocumentDialogs {
    specimens: ThemeThumbnails,
}

impl DocumentDialogs {
    /// Nothing opened.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens `dialog` on `host`; `ctx` gives New Theme the root's words.
    pub fn open(&mut self, dialog: DocumentDialog, host: &mut DialogHost, ctx: &egui::Context) {
        match dialog {
            DocumentDialog::Name(dialog) => {
                host.open(NamePrompt::new(&dialog));
            }
            DocumentDialog::Conflict(asked) => {
                host.open(ConflictPrompt { id: dialog_id("theme.conflict"), asked, open: true });
            }
            DocumentDialog::NewTheme(dialog) => {
                self.specimens = ThemeThumbnails::of(dialog.list().iter().map(|listed| &*listed.theme), &self.specimens);
                host.open(new_theme_dialog::dialog(ctx, dialog.list(), self.specimens.clone(), dialog.base()));
            }
            DocumentDialog::Info(dialog) => {
                host.open(info_dialog::dialog(dialog.theme(), dialog.is_read_only()));
            }
            DocumentDialog::Stroke(dialog) => {
                host.open(stroke_dialog::dialog(dialog.pack()));
            }
            DocumentDialog::Unsaved(dialog) => {
                host.open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, dialog.name())));
            }
            // The model's dialog kinds are non-exhaustive; a kind this crate does not know has no prompt to open.
            _ => {}
        }
    }

    /// Opens the dialogs `documents` asked for on `host` and takes their answers back to it; `ctx` gives New Theme the
    /// root's words.
    pub fn on_dialog_host(
        &mut self,
        documents: &mut ThemeDocuments,
        host: &mut DialogHost,
        ctx: &egui::Context,
        mut cx: DocumentCx<'_>,
    ) -> DocumentsOutput {
        for dialog in documents.take_dialogs() {
            self.open(dialog, host, ctx);
        }
        let mut out = DocumentsOutput::default();
        if let Some(result) = host.take::<NamePrompt>() {
            out.merge(documents.named(result.ok(), cx.reborrow()));
        }
        if let Some(result) = host.take::<ConflictPrompt>() {
            out.merge(documents.resolved(result.ok(), cx.reborrow()));
        }
        if let Some(result) = host.take::<HostedNewDocument<NewThemeSettings>>() {
            out.merge(documents.created(result.ok().map(|result| result.options.into()), cx.reborrow()));
        }
        if documents.asks_info()
            && let Some(result) = host.take_by_id::<HostedPropertiesDialog>(dialog_id(INFO_KEY))
        {
            out.merge(documents.info_answered(result.ok().map(|fields| info_answer(&fields)), cx.reborrow()));
        }
        if documents.asks_stroke()
            && let Some(result) = host.take_by_id::<HostedPropertiesDialog>(dialog_id(STROKE_KEY))
        {
            out.merge(documents.stroke_answered(result.ok().map(|fields| stroke_answer(&fields)), cx.reborrow()));
        }
        if let Some(result) = host.take::<HostedUnsavedChangesDialog>() {
            out.merge(documents.close_answered(result.ok().map(|answer| answer.answer), cx));
        }
        out
    }
}
