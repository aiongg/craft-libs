//! The Theme select's entries over the library list.

use craft_theme::builtins;
use craft_theme_editor_ui::{Sessions, ThemeList, ThemeSelect};
use craft_ui::contract::Tracked;
use craft_ui::testing::trial;

#[trial]
fn the_list_offers_the_built_ins_first_without_a_heading() {
    let list = Tracked::<ThemeList>::default();
    let sessions = Sessions::default();
    assert_eq!(list.select_entries(&sessions).len(), builtins().len());
    assert!(list.select_entries(&sessions).iter().all(|entry| !entry.is_heading()));
}
