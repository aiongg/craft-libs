//! File › Theme Info: the suite's properties dialog over a theme's own facts, and the answer it gives
//! ([`InfoAnswer`]).

use craft_theme::code::base_code;
use craft_theme::{ContrastIntent, ThemeDef, Variants};
use craft_theme_editor::InfoAnswer;
use craft_ui::patterns::form_dialogs::{DialogFields, HostedPropertiesDialog, Param, ParamKind, PropertiesDialog, PropertiesTab, PropertyRow};

/// The dialog's key, which automation and the dialog host know it by.
pub(crate) const INFO_KEY: &str = "theme.info";

const NAME: &str = "name";
const AUTHOR: &str = "author";
const DESCRIPTION: &str = "description";
const VARIANTS: &str = "variants";
const INTENT: &str = "contrast_intent";

const VARIANT_IDS: [(Variants, &str, &str); 3] =
    [(Variants::Both, "both", "Light and Dark"), (Variants::LightOnly, "light", "Light Only"), (Variants::DarkOnly, "dark", "Dark Only")];
const INTENT_IDS: [(ContrastIntent, &str, &str); 2] = [(ContrastIntent::Standard, "standard", "Standard"), (ContrastIntent::Low, "low", "Low")];

/// The values the dialog opens with: `theme`'s.
fn fields_of(theme: &ThemeDef) -> DialogFields {
    let variants = VARIANT_IDS.iter().find(|(v, ..)| *v == theme.variants).map_or("both", |(_, id, _)| id);
    let intent = INTENT_IDS.iter().find(|(v, ..)| *v == theme.contrast_intent).map_or("standard", |(_, id, _)| id);
    DialogFields::from_pairs([
        (NAME, theme.name.clone()),
        (AUTHOR, theme.author.clone().unwrap_or_default()),
        (DESCRIPTION, theme.description.clone().unwrap_or_default()),
        (VARIANTS, (*variants).to_owned()),
        (INTENT, (*intent).to_owned()),
    ])
}

/// The options of a choice row over `table`.
fn choices<T>(table: &[(T, &'static str, &'static str)]) -> Vec<(String, craft_ui::runtime::env::Label)> {
    table.iter().map(|(_, id, label)| ((*id).to_owned(), (*label).into())).collect()
}

/// The rows of the dialog for `theme`; all read only when `read_only`.
fn tabs_of(theme: &ThemeDef, read_only: bool) -> Vec<PropertiesTab> {
    let mut rows = vec![
        PropertyRow::field(Param::new(NAME, "Name", ParamKind::text(theme.name.clone()))),
        PropertyRow::field(Param::new(AUTHOR, "Author", ParamKind::text(""))),
        PropertyRow::field(Param::new(DESCRIPTION, "Description", ParamKind::text(""))),
        PropertyRow::field(Param::new(VARIANTS, "Variants", ParamKind::choice(choices(&VARIANT_IDS), Some("both".to_owned())))),
        PropertyRow::field(Param::new(INTENT, "Contrast", ParamKind::choice(choices(&INTENT_IDS), Some("standard".to_owned())))),
        PropertyRow::space(),
        PropertyRow::value("Id", theme.id.as_str().to_owned()),
        PropertyRow::value("Version", theme.version.to_string()),
    ];
    if let Some(base) = &theme.based_on {
        rows.push(PropertyRow::value("Base", format!("{} v{}", base_code(base.id.as_str()), base.version)));
    }
    let tab = PropertiesTab::new("Theme", rows).key("theme");
    vec![if read_only { tab.read_only(Some("Built-in themes are read only".into())) } else { tab }]
}

/// The Theme Info dialog for `theme` on the host's dialog stack; every row read only when `read_only`.
pub(crate) fn dialog(theme: &ThemeDef, read_only: bool) -> HostedPropertiesDialog {
    let tabs = tabs_of(theme, read_only);
    HostedPropertiesDialog::new(INFO_KEY, fields_of(theme), move |values| PropertiesDialog::new(INFO_KEY, "Theme Info", tabs.clone(), values))
}

/// The answer the dialog's `fields` give: the text of each row, and the variants and intent a choice names.
pub fn info_answer(fields: &DialogFields) -> InfoAnswer {
    let text = |key| fields.text(key).unwrap_or_default();
    let variants = VARIANT_IDS.iter().find(|(_, id, _)| fields.text(VARIANTS) == Some(*id)).map(|(variants, ..)| *variants);
    let intent = INTENT_IDS.iter().find(|(_, id, _)| fields.text(INTENT) == Some(*id)).map(|(intent, ..)| *intent);
    InfoAnswer::new(text(NAME), text(AUTHOR), text(DESCRIPTION), variants, intent)
}
