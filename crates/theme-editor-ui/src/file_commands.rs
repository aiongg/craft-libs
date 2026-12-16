//! The document commands as registered commands: the ids, labels and default shortcuts the File menu, the keymap and
//! automation know them by.

use craft_theme_editor::SessionKey;
use craft_theme_editor::ThemeCommands;
use craft_ui::contract::CommandSet;
use craft_ui::runtime::commands::CommandRef;

/// The document commands of the theme editor as registered commands: the File menu. A fired one becomes the
/// [`ThemeCommands`] it names (`From`), which the host routes to [`ThemeDocuments::run`](crate::ThemeDocuments::run).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "theme")]
#[non_exhaustive]
pub enum ThemeFileCommands {
    /// [`ThemeCommands::New`].
    #[command(label = "New Theme…", default = "Cmd+N")]
    New,
    /// [`ThemeCommands::Open`].
    #[command(label = "Open…", default = "Cmd+O")]
    Open,
    /// [`ThemeCommands::Close`]; one fired with a document in its parameters ([`ThemeFileCommands::close`]) closes that
    /// document ([`ThemeDocuments::close`](crate::ThemeDocuments::close)).
    #[command(label = "Close", default = "Cmd+W")]
    Close,
    /// [`ThemeCommands::Save`].
    #[command(label = "Save", default = "Cmd+S")]
    Save,
    /// [`ThemeCommands::SaveAs`].
    #[command(label = "Save As…", default = "Cmd+Shift+S")]
    SaveAs,
    /// [`ThemeCommands::SaveCopy`].
    #[command(label = "Save a Copy…", default = "Cmd+Alt+S")]
    SaveCopy,
    /// [`ThemeCommands::RevertToSaved`].
    #[command(label = "Revert to Saved")]
    RevertToSaved,
    /// [`ThemeCommands::AddToLibrary`].
    #[command(label = "Add to Library")]
    AddToLibrary,
    /// [`ThemeCommands::ExportTheme`].
    #[command(label = "Theme File…", default = "Cmd+E")]
    ExportTheme,
    /// [`ThemeCommands::ExportIconSet`].
    #[command(label = "Icon Set…")]
    ExportIconSet,
    /// [`ThemeCommands::ExportAppIcons`].
    #[command(label = "App-Icon Set…")]
    ExportAppIcons,
    /// [`ThemeCommands::ThemeInfo`].
    #[command(label = "Theme Info…", default = "Cmd+I")]
    ThemeInfo,
    /// [`ThemeCommands::StrokeWidth`].
    #[command(label = "Stroke Width…")]
    StrokeWidth,
}

impl ThemeFileCommands {
    /// Every document command, in menu order.
    pub const ALL: [ThemeFileCommands; 13] = [
        ThemeFileCommands::New,
        ThemeFileCommands::Open,
        ThemeFileCommands::Close,
        ThemeFileCommands::Save,
        ThemeFileCommands::SaveAs,
        ThemeFileCommands::SaveCopy,
        ThemeFileCommands::RevertToSaved,
        ThemeFileCommands::AddToLibrary,
        ThemeFileCommands::ExportTheme,
        ThemeFileCommands::ExportIconSet,
        ThemeFileCommands::ExportAppIcons,
        ThemeFileCommands::ThemeInfo,
        ThemeFileCommands::StrokeWidth,
    ];

    /// Close of the document `key`, shown or not: a document tab's close button fires it.
    pub fn close(key: &SessionKey) -> CommandRef {
        CommandRef::with_params(ThemeFileCommands::Close.id(), key.params())
    }

    /// The document a fired command names in its parameters; `None` for a command on the shown document.
    pub fn document(command: &CommandRef) -> Option<SessionKey> {
        SessionKey::from_params(&command.params)
    }
}

impl From<ThemeFileCommands> for ThemeCommands {
    fn from(command: ThemeFileCommands) -> Self {
        match command {
            ThemeFileCommands::New => ThemeCommands::New,
            ThemeFileCommands::Open => ThemeCommands::Open,
            ThemeFileCommands::Close => ThemeCommands::Close,
            ThemeFileCommands::Save => ThemeCommands::Save,
            ThemeFileCommands::SaveAs => ThemeCommands::SaveAs,
            ThemeFileCommands::SaveCopy => ThemeCommands::SaveCopy,
            ThemeFileCommands::RevertToSaved => ThemeCommands::RevertToSaved,
            ThemeFileCommands::AddToLibrary => ThemeCommands::AddToLibrary,
            ThemeFileCommands::ExportTheme => ThemeCommands::ExportTheme,
            ThemeFileCommands::ExportIconSet => ThemeCommands::ExportIconSet,
            ThemeFileCommands::ExportAppIcons => ThemeCommands::ExportAppIcons,
            ThemeFileCommands::ThemeInfo => ThemeCommands::ThemeInfo,
            ThemeFileCommands::StrokeWidth => ThemeCommands::StrokeWidth,
        }
    }
}
