//! File › New Theme: the suite's New Document dialog over themes. Every listed theme is a card (built-ins, then the
//! library), with its thumbnail; the details column holds the name and the base. Create makes a copy of the picked
//! theme under the new name, based on it ([`ThemeDocuments`](crate::ThemeDocuments) puts it into the library).

use crate::code::{Coded, Mark};
use craft_theme::ThemeId;
use craft_theme::code::base_code;
use craft_theme_editor::NewTheme;
use craft_theme_editor::{ListedTheme, ThemeList, ThemeOrigin};
use craft_ui::contract::{Bind, ShowContainer as _};
use craft_ui::form::Field;
use craft_ui::patterns::form_dialogs::{
    CardCx, CardSource, DetailsCx, DocumentCard, DocumentSettings, DocumentTabs, HostedNewDocument, NewDocumentDialog, PresetCategory,
};
use craft_ui::patterns::preferences::appearance::ThemeThumbnails;
use egui::Ui;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The settings the New Document dialog edits: the name typed and the id of the theme it copies ([`NewTheme`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct NewThemeSettings {
    pub(crate) name: String,
    pub(crate) base: String,
}

impl From<NewThemeSettings> for NewTheme {
    fn from(settings: NewThemeSettings) -> Self {
        let mut theme = NewTheme::default();
        theme.name = settings.name;
        theme.base = settings.base;
        theme
    }
}

impl NewThemeSettings {
    fn opening_on(base: &ThemeId) -> Self {
        NewThemeSettings { name: String::new(), base: base.as_str().to_owned() }
    }
}

/// A card of the dialog: a listed theme.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeCard {
    id: String,
    name: String,
    /// The code of the theme's own base, the card's second line.
    base: Option<String>,
}

impl ThemeCard {
    fn of(listed: &ListedTheme) -> Self {
        let base = listed.theme.based_on.as_ref().map(|base| base_code(base.id.as_str()));
        ThemeCard { id: listed.id.as_str().to_owned(), name: listed.name.clone(), base }
    }
}

impl DocumentSettings for NewThemeSettings {
    type Preset = ThemeCard;
    type Setup = ();
    type Memory = ();

    fn name(&self) -> &str {
        &self.name
    }

    fn set_name(&mut self, name: String) {
        self.name = name;
    }

    fn page(&self) -> (f64, f64) {
        (1.0, 1.0)
    }

    fn same_document(&self, other: &Self) -> bool {
        self.base == other.base
    }

    fn fits(&self) -> bool {
        ThemeId::slug(&self.name).is_some() && !self.base.is_empty()
    }

    fn open(&mut self, _: &(), _untitled: &str) {}

    fn preset_card(card: &ThemeCard, _: &CardCx<'_, Self>) -> DocumentCard<Self> {
        let settings = NewThemeSettings { name: String::new(), base: card.id.clone() };
        DocumentCard::new(card.name.clone(), card.base.clone().unwrap_or_default(), settings, CardSource::preset(None)).picture(card.id.clone())
    }

    fn shows_card(&self, card: &Self) -> bool {
        self.base == card.base
    }

    fn recent_cards(_: &CardCx<'_, Self>) -> Vec<DocumentCard<Self>> {
        Vec::new()
    }

    fn saved_card(name: &str, saved: &Self, _: &CardCx<'_, Self>) -> DocumentCard<Self> {
        DocumentCard::new(name.to_owned(), String::new(), saved.clone(), CardSource::Recent)
    }

    fn apply_card(&mut self, card: &DocumentCard<Self>, _: &(), _: &mut ()) {
        self.base.clone_from(&card.settings.base);
    }

    fn details(ui: &mut Ui, values: &mut Self, _: &mut DetailsCx<'_, Self>) {
        Field::new("Base").show(ui, |ui, _| {
            Coded::new([Mark::Base], base_code(&values.base)).show(ui);
        });
    }
}

/// The New Theme dialog on the host's dialog stack, opening on `base` (the theme shown) with an empty name. Its cards
/// are the themes of `list`, built-ins first, painted from `specimens`.
pub(crate) fn dialog(ctx: &egui::Context, list: &ThemeList, specimens: ThemeThumbnails, base: &ThemeId) -> HostedNewDocument<NewThemeSettings> {
    let card = |origin: fn(&ThemeOrigin) -> bool| list.iter().filter(|listed| origin(&listed.origin)).map(ThemeCard::of).collect::<Vec<_>>();
    let mut categories = vec![PresetCategory::new("builtin", "Built-in", card(|origin| matches!(origin, ThemeOrigin::Builtin)))];
    let library = card(|origin| matches!(origin, ThemeOrigin::Library(_)));
    if !library.is_empty() {
        categories.push(PresetCategory::new("library", "Library", library));
    }
    let specimens = Arc::new(specimens);
    HostedNewDocument::new(ctx, NewThemeSettings::opening_on(base), move |values| {
        let specimens = Arc::clone(&specimens);
        NewDocumentDialog::over(Bind::bound(values)).title("New Theme").categories(categories.clone()).tabs(DocumentTabs::Presets).pictures(
            move |id, cx, rect| {
                if let Some(specimen) = specimens.get(id) {
                    specimen.paint(cx, rect);
                }
            },
        )
    })
}
