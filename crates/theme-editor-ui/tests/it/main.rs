//! The integration binary of craft-theme-editor-ui: the panels' stories and every trial of the panels and dialogs.

pub(crate) mod app_icons;
pub(crate) mod basics;
pub(crate) mod changes;
pub(crate) mod commands;
pub(crate) mod control;
pub(crate) mod core;
pub(crate) mod document_dialogs;
pub(crate) mod fixtures;
pub(crate) mod icons;
pub(crate) mod inspector;
pub(crate) mod library;
pub(crate) mod listing_entries;
pub(crate) mod panels;
pub(crate) mod roles;
pub(crate) mod status;
pub(crate) mod uses;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(
        module_path!(),
        env!("CARGO_PKG_NAME"),
        &craft_ui::testing::Registry::of(&[register, craft_theme_editor_ui::testing::register]),
    );
}
