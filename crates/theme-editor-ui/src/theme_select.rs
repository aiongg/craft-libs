//! The entries of the Theme select: the listed themes and the theme files open in the sessions, each marked when its
//! session holds unsaved changes.

use craft_theme_editor::{SessionKey, Sessions, ThemeSession};
use craft_theme_editor::{ThemeList, ThemeOrigin};
use craft_ui::contract::Entry;

/// The Theme select over a theme list.
pub trait ThemeSelect {
    /// The entries of the Theme select: the built-ins, then the library's and the theme files open in `sessions`, each
    /// under a heading of their own.
    fn select_entries(&self, sessions: &Sessions) -> Vec<Entry<SessionKey>>;
}

impl ThemeSelect for ThemeList {
    fn select_entries(&self, sessions: &Sessions) -> Vec<Entry<SessionKey>> {
        let mut entries = Vec::with_capacity(self.iter().count() + 1);
        let mut library = false;
        for listed in self.iter() {
            if !library && matches!(listed.origin, ThemeOrigin::Library(_)) {
                library = true;
                entries.push(Entry::heading("Library"));
            }
            let key = SessionKey::Theme(listed.id.clone());
            let name = edited_name(sessions.get(&key), &listed.name);
            entries.push(Entry::new(key, name));
        }
        let mut files = sessions.iter().filter_map(|session| Some((session.path()?, session))).peekable();
        if files.peek().is_some() {
            entries.push(Entry::heading("Files"));
        }
        for (path, session) in files {
            let file = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
            entries.push(Entry::new(session.key(), edited_name(Some(session), &format!("{} ({file})", session.draft().name))));
        }
        entries
    }
}

/// `name`, marked as edited when its open `session` holds changes not saved.
fn edited_name(session: Option<&ThemeSession>, name: &str) -> String {
    match session {
        Some(session) if session.is_dirty() => format!("{name} (edited)"),
        _ => name.to_owned(),
    }
}
