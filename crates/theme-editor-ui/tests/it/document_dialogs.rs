//! The answers the document dialogs' fields give.

use craft_theme::Variants;
use craft_theme_editor_ui::{InfoAnswer, StrokeAnswer, info_answer, stroke_answer};
use craft_ui::patterns::form_dialogs::DialogFields;
use craft_ui::testing::trial;

/// Theme Info's fields give the typed texts and the variants a choice names.
#[trial]
fn theme_info_fields_give_the_answer() {
    let fields = DialogFields::from_pairs([("name", "Ember"), ("author", "Mira"), ("variants", "both")]);
    assert_eq!(info_answer(&fields), InfoAnswer::new("Ember", "Mira", "", Some(Variants::Both), None));
}

/// Stroke Width's fields give a width only while rescaling is on.
#[trial]
fn stroke_width_fields_give_the_width_when_rescaling() {
    let mut fields = DialogFields::new();
    fields.set("rescale", true);
    fields.set("width", 3.0);
    assert_eq!(stroke_answer(&fields), StrokeAnswer::new(Some(3.0)));
    let mut off = DialogFields::new();
    off.set("rescale", false);
    off.set("width", 3.0);
    assert_eq!(stroke_answer(&off), StrokeAnswer::new(None));
}
