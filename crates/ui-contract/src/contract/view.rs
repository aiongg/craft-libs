//! `View`: a scope the framework restarts on its own, from owned props and the app the host lends for the frame.

use super::Ui;

/// A restartable scope: owned props (the value itself) and a body that reads the app. Shown with [`Ui::view`].
///
/// The framework keeps the props and the place the view was entered at: where it starts, its room, the env and the
/// scroll view around it. The body runs when the view is new, when its props differ from the kept ones (`PartialEq`),
/// when the env or the room it is shown in moved, or when a value its last run read changed (a `Tracked` field of the
/// app, a state cell, an env cell). A view restarted by such a write runs alone: no body above it runs and no node
/// outside it is reached. When its content then takes another size, the node that placed it runs, and with it the
/// view around it; a restart that keeps its size restarts nothing above it.
///
/// A body gets `&A` and cannot write the app: input reaches the app through handlers. `A` is the app the host lends
/// (`Driver::frame`); a view over `()` reads no app and restarts under whatever app is lent, which is what a library
/// composite uses.
///
/// ```
/// # extern crate craft_ui_contract as craft_ui;
/// use craft_ui::contract::{Ui, View};
/// struct App { title: String }
/// #[derive(PartialEq)]
/// struct Title;
/// impl View<App> for Title {
///     fn body(&self, app: &App, ui: &mut Ui) {
///         let _ = app.title.len();
///         let _ = ui;
///     }
/// }
/// fn root(ui: &mut Ui, app: &App) {
///     ui.view(app, Title);
/// }
/// ```
pub trait View<A>: PartialEq + 'static {
    /// The view's content, from its props and the app.
    fn body(&self, app: &A, ui: &mut Ui<'_, '_>);
}
