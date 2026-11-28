//! What a handler gets (api-redesign 2.1): the app the host lends, with `&mut`, and the runtime services an input
//! may use. A handler or a command runs at event time (after the dispatch of the event that asked for it) or, asked
//! from a build, before the next build round; a body never writes the app.

use std::any::Any;

use craft_ui_rt::{Access, FocusCause, NodeId, Reads, Runtime, Store, WindowCommand, WindowId, Writes};

use crate::runtime::commands::{CommandBoard, CommandRef, FirePhase, FireSource, Fired};

/// A handler's access to the app and to the runtime.
pub struct Act<'a, A: ?Sized> {
    /// The app the host lent for the input or frame.
    pub app: &'a mut A,
    rt: &'a mut Runtime,
    window: Option<WindowId>,
    node: Option<NodeId>,
    board: Option<CommandBoard>,
}

impl<'a> Act<'a, dyn Any> {
    /// An `Act` over the lent `app` for a call from `node` (`None`: from outside the tree) in `window` (`None`:
    /// `node`'s), firing through the command board `node`'s window provides.
    pub(crate) fn new(app: &'a mut dyn Any, rt: &'a mut Runtime, (window, node): (Option<WindowId>, Option<NodeId>)) -> Act<'a, dyn Any> {
        let window = window.or_else(|| node.and_then(|node| rt.window_of(node)));
        let board = node.and_then(|node| rt.provided_at::<CommandBoard>(node));
        Act { app, rt, window, node, board }
    }

    /// The `Act` with `board` to fire through (a fire from outside the tree).
    pub(crate) fn with_board(mut self, board: CommandBoard) -> Self {
        self.board = Some(board);
        self
    }

    /// This `Act` with the app as `A`. Panics when the lent app is not an `A`; the typed setters check the type when
    /// their component is first built, so a handler never gets here with another type.
    pub fn typed<A: 'static>(&mut self) -> Act<'_, A> {
        let name = std::any::type_name::<A>();
        let app = self.app.downcast_mut::<A>().unwrap_or_else(|| panic!("the host lends an app that is not {name}"));
        Act { app, rt: &mut *self.rt, window: self.window, node: self.node, board: self.board.clone() }
    }
}

impl<A: 'static> Act<'_, A> {
    /// This `Act` with the app behind `dyn Any`: a handler that hands its event on to another handler
    /// ([`Handlers::run`](super::Handlers::run)).
    pub(crate) fn erased(&mut self) -> Act<'_, dyn Any> {
        let app: &mut dyn Any = &mut *self.app;
        Act { app, rt: &mut *self.rt, window: self.window, node: self.node, board: self.board.clone() }
    }
}

impl<A: ?Sized> Act<'_, A> {
    /// The runtime's cells.
    pub fn store(&mut self) -> &mut Store {
        self.rt.store_mut()
    }

    /// The app and the cells together, for a handler that writes both.
    pub fn parts(&mut self) -> (&mut A, &mut Store) {
        (&mut *self.app, self.rt.store_mut())
    }

    /// Asks every window to close.
    pub fn quit(&mut self) {
        self.rt.quit();
    }

    /// Asks the platform to change the handler's window.
    pub fn window_command(&mut self, command: WindowCommand) {
        if let Some(window) = self.window {
            self.rt.window_command(window, command);
        }
    }

    /// Puts `text` on the clipboard.
    pub fn set_clipboard(&mut self, text: impl Into<String>) {
        if let Some(window) = self.window {
            self.rt.set_clipboard(window, text.into());
        }
    }

    pub(crate) fn runtime(&mut self) -> &mut Runtime {
        self.rt
    }

    pub(crate) fn window(&self) -> Option<WindowId> {
        self.window
    }

    /// Moves focus to the next pane of the handler's window (`forward`, else the previous one).
    pub(crate) fn step_pane(&mut self, forward: bool) {
        let Some(window) = self.window else { return };
        let focused = self.rt.focused(window);
        if let super::rt::focus::PaneMove::To(node) = super::rt::focus::pane_target(self.rt, window, None, focused, forward) {
            self.rt.set_focus(window, Some(node), FocusCause::Program);
        }
    }
}

impl Act<'_, dyn Any> {
    /// Fires `command` from the handler's node now, with this app: the handler of the nearest node on its path that
    /// registered one, else the board's, else the app scope's. True when a handler ran.
    pub fn fire(&mut self, command: impl Into<CommandRef>, source: FireSource) -> bool {
        let Some(board) = self.board.clone() else { return false };
        let fired = Fired::new(command.into(), source, FirePhase::Press, self.rt.input_time());
        let path = board.path(self.rt, self.node);
        board.run(self, &path, &fired, super::rt::commands::ModalAt::Free, super::rt::commands::FocusedEdits::NONE)
    }
}

impl<A: ?Sized> Reads for Act<'_, A> {
    fn access(&mut self) -> Access<'_> {
        self.rt.access()
    }
}

impl<A: ?Sized> Writes for Act<'_, A> {
    fn store_mut(&mut self) -> &mut Store {
        self.rt.store_mut()
    }
}
