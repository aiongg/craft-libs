//! The theme editor's panels on egui, for the component gallery's Theme workspace: the panels that explain a theme and
//! its appearance ([`ThemePanels`]), the dialogs of the document commands ([`DocumentDialogs`]) and the registered
//! File-menu commands ([`ThemeFileCommands`]). The sessions, the document commands and their questions are the model,
//! craft-theme-editor, whose public API this crate re-exports. Apps use craft-theme-editor.

#![warn(missing_docs)]

mod app_icon_sheet;
mod app_icons;
pub(crate) mod basics;
mod changes;
mod chip;
pub mod code;
mod commands;
#[cfg(not(target_arch = "wasm32"))]
pub mod control;
mod document_dialogs;
mod file_commands;
mod fix_contrast;
mod icon_sheet;
mod icons;
mod info_dialog;
pub(crate) mod inspector;
pub(crate) mod layer;
mod library;
mod new_theme_dialog;
pub(crate) mod panel_editing;
mod panels;
pub(crate) mod problems;
mod role_menu;
mod roles;
mod selection;
mod shape_glyph;
mod status;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod stroke_dialog;
mod subject;
mod theme_select;
mod uses;
#[cfg(not(target_arch = "wasm32"))]
mod window_host;
mod words;

pub use app_icons::{AppIconRefusal, AppIconsAction, AppIconsHost};
pub use basics::{Basics, BasicsOutput};
pub use changes::{Changes, ChangesOutput, CompanionRow, Since};
pub use commands::WorkspaceCommands;
#[cfg(not(target_arch = "wasm32"))]
pub use control::AgentControl;
pub use craft_theme_editor::{
    Companion, CompanionEdit, CompanionFile, CompanionSource, Compound, ConflictChoice, ConflictDialog, DEFAULT_STROKE_WIDTH, DocumentCx,
    DocumentDialog, DocumentsOutput, Drafts, EditRefused, Held, InfoAnswer, InfoDialog, ListedTheme, NameAnswer, NameDialog, NewTheme,
    NewThemeDialog, Place, ReadOnly, Refusal, SavesInFlight, SessionEdit, SessionKey, SessionStatus, Sessions, StrokeAnswer, StrokeDialog, Synced,
    THEME_EXTENSION, THEME_EXTENSIONS, ThemeCommands, ThemeDocuments, ThemeLibrary, ThemeList, ThemeOrigin, ThemeSession, ThemeSource, UnsavedDialog,
    drafts,
};
pub use document_dialogs::DocumentDialogs;
pub use file_commands::ThemeFileCommands;
pub use icons::{IconRefusal, IconsAction, IconsHost};
pub use info_dialog::info_answer;
pub use inspector::{Before, Editing, IconsContext, Inspector, InspectorOutput, Resolved, Step, blocked_sources, resolve, roles_of};
pub use layer::{AppLayerEditor, parse_sizes};
pub use library::{DeleteAnswer, DeleteDialog, DialogOutcome, LibraryAction, LibraryHost, LibraryLevel, LibraryState, Unsaved};
pub use new_theme_dialog::ThemeCard;
pub use panels::{PanelsOutput, ThemePanel, ThemePanels};
pub use problems::{Problems, ProblemsOutput};
pub use role_menu::{RoleFacts, RoleMenu, copy as copy_role, role_rows, role_rows_with, show_menu};
pub use roles::RolesPanel;
pub use selection::{ContrastPair, IconSlot, Outlined, PickedPart, Selected, Selection, ShapeKey};
pub use status::{StatusSummary, ThemeStatus};
pub use stroke_dialog::stroke_answer;
pub use subject::{DraftLibrary, ModeExplained, SuiteApp, ThemeSubject, ThemeWorkspace, draft_library, explained, mode_views, mode_views_of};
pub use theme_select::ThemeSelect;
pub use uses::{PlaceCounts, RoleUses, ShowUses, Use, UseGroup, UsedBy, UsesSummary, highlighted_roles, traces_for};
#[cfg(not(target_arch = "wasm32"))]
pub use window_host::{Wake, WindowCx};

/// The stories this crate registers for the integration binary.
#[cfg(feature = "screen-testing")]
pub mod testing {

    #[cfg(feature = "suite")]
    craft_ui::registry!();
}
