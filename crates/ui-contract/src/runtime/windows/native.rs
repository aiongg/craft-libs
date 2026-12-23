//! The OS window of a viewport: finding it, sending it window commands, routing its hit test and the OS move hand-off.

use super::hit::{HitSink, ResizeEdge, hit_sink_installed};
use super::host::scale_of;
#[cfg(doc)]
use super::logic;
use super::shell::{base_shell, os_of, window_info};
use super::spec::{Standing, WindowLevel};
use super::{HandOff, Record, SEARCH_EVERY, shared, stacking};
use crate::runtime::egui::{pass, root, viewports};
use crate::runtime::frame::PerViewport;
use craft_host::target::{Caps, DoubleClick, Os, WindowState};
use craft_window::native::NativeWindow;
use craft_window::policy::Frame;
use egui::{Context, Pos2, Rect, Vec2, ViewportId};
use std::sync::Arc;

fn set_fullscreen(ctx: &Context, viewport: ViewportId, on: bool) {
    if viewport == ViewportId::ROOT && !crate::runtime::egui::root::windowless(ctx) && !crate::runtime::measure::active(ctx) {
        super::placement::note_root_fullscreen_action(ctx, on);
    }
    viewports::command(ctx, viewport, egui::ViewportCommand::Fullscreen(on));
}

/// A window command `act` sends.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WindowAction {
    /// Closes the window; the root window's close goes through the close guard.
    Close,
    /// Minimizes.
    Minimize,
    /// Maximizes, or restores a maximized window.
    ToggleMaximize,
    /// Enters or leaves full screen.
    ToggleFullscreen,
    /// Enters full screen (`true`) or leaves it. Unlike [`WindowAction::ToggleMaximize`] it is not refused while the
    /// window is in full screen, so a sequence of actions can be sent in one pass.
    SetFullscreen(bool),
    /// Maximizes (`true`) or restores the window, whatever state it reports.
    SetMaximized(bool),
    /// Raises the window and gives it OS focus.
    Focus,
    /// Brings the window in front of the app's other windows without giving it focus, as the window holding an
    /// app-modal layer comes in front of the palettes the modal lowered. A window that stands above every window comes in
    /// front of the others that do on macOS, and stays where it is among them elsewhere.
    Raise,
    /// The OS starts moving the window with the pointer.
    StartMove,
    /// The OS starts resizing the window from `edge`.
    StartResize(ResizeEdge),
    /// Moves the window's outer top-left corner to a desktop position in points.
    SetOuterPosition(Pos2),
    /// Sizes the window's inner area in points; its outer top-left corner stays where it is known to be.
    SetInnerSize(Vec2),
    /// Restores a minimized window.
    Restore,
    /// Sets the smallest inner size the window can be given, in points.
    SetMinInnerSize(Vec2),
    /// Changes the window's level.
    SetLevel(WindowLevel),
    /// Changes the window's title.
    SetTitle(String),
    /// Sets the window's opacity, 1 being opaque (a dock window fades while its drag highlights a drop target).
    /// The platform applies it where it can: a layered window on Windows, `NSWindow.alphaValue` on macOS. The
    /// action returns whether the platform applied it.
    SetOpacity(f32),
}

/// What a double click on a window's free move band (its title bar, or the strip a modal leaves over it) asks of the
/// window in `frame`: an integrated or macOS inset frame follows the system setting `setting` (zoom, the default,
/// maximizes or restores; GNOME's setting comes from `craft_window::desktop::double_click`); a native frame is the
/// OS's.
pub fn double_click_action(frame: &Frame, setting: DoubleClick, maximized: bool) -> Option<WindowAction> {
    match (frame, setting) {
        (Frame::Native, _) => None,
        (Frame::Integrated(_) | Frame::Inset(_), DoubleClick::Zoom) => Some(WindowAction::SetMaximized(!maximized)),
        (Frame::Integrated(_) | Frame::Inset(_), DoubleClick::Minimize) => Some(WindowAction::Minimize),
        _ => None,
    }
}

/// Sends `action` to `viewport`. It is the only sender of window commands: it checks the capabilities and the
/// window's state; a root `Close` reaches the app's close decision and the platform quit in [`logic`]. Returns
/// whether a command went out.
pub fn act(ctx: &Context, viewport: ViewportId, action: WindowAction) -> bool {
    // A windowless root has no window: what is asked of it goes to the document that has the focus. A close is the
    // root's own, which ends the app.
    let viewport = if matches!(action, WindowAction::Close) { viewport } else { crate::runtime::egui::root::target(ctx, viewport) };
    if let WindowAction::SetOpacity(opacity) = action {
        return set_opacity(ctx, viewport, opacity);
    }
    let base = base_shell(ctx);
    let commands = base.caps.contains(Caps::WINDOW_COMMANDS);
    let window = window_info(ctx, viewport, &base);
    let resizable = PerViewport::<Record>::with(ctx, viewport, |record| record.resizable != Some(false));
    let allowed = match action {
        WindowAction::Close => true,
        WindowAction::Focus => commands || base.caps.contains(Caps::VIEWPORTS),
        WindowAction::Minimize => commands && window.state != WindowState::Minimized,
        WindowAction::ToggleMaximize => commands && window.state != WindowState::Fullscreen,
        WindowAction::StartResize(_) => commands && resizable,
        WindowAction::ToggleFullscreen
        | WindowAction::SetFullscreen(_)
        | WindowAction::SetMaximized(_)
        | WindowAction::StartMove
        | WindowAction::SetOuterPosition(_)
        | WindowAction::SetInnerSize(_)
        | WindowAction::Restore
        | WindowAction::SetMinInnerSize(_)
        | WindowAction::SetLevel(_)
        | WindowAction::SetTitle(_)
        | WindowAction::Raise => commands,
        WindowAction::SetOpacity(_) => false,
    };
    if !allowed {
        return false;
    }
    match action {
        WindowAction::Close => viewports::close(ctx, viewport),
        WindowAction::Focus => viewports::raise(ctx, viewport),
        WindowAction::Raise => {
            let level = standing(ctx, viewport, level_of(ctx, viewport)).level;
            let (opened, before) = PerViewport::<Record>::with(ctx, viewport, |record| (record.kind.is_some(), record.told_level.replace(level)));
            if os_of(ctx) == Os::Mac {
                order_front(ctx, viewport);
                // A window opened by `show_viewport` gets its level with the build of its viewport.
                if !opened && before.unwrap_or_default() != level {
                    viewports::command(ctx, viewport, egui::ViewportCommand::WindowLevel(level));
                }
            } else {
                viewports::raise_above(ctx, viewport, level);
            }
            // Elsewhere the two commands change nothing at the topmost level, and the lowest one puts the window at the back
            // of it.
            if level == egui::WindowLevel::Normal || os_of(ctx) == Os::Mac {
                stacking::raised(ctx, root::target(ctx, viewport));
            }
        }
        WindowAction::Minimize => viewports::command(ctx, viewport, egui::ViewportCommand::Minimized(true)),
        WindowAction::ToggleMaximize => viewports::command(ctx, viewport, egui::ViewportCommand::Maximized(window.state != WindowState::Maximized)),
        WindowAction::ToggleFullscreen => set_fullscreen(ctx, viewport, window.state != WindowState::Fullscreen),
        WindowAction::SetFullscreen(on) => set_fullscreen(ctx, viewport, on),
        WindowAction::SetMaximized(on) => viewports::command(ctx, viewport, egui::ViewportCommand::Maximized(on)),
        WindowAction::StartMove => {
            viewports::command(ctx, viewport, egui::ViewportCommand::StartDrag);
            hand_off(ctx, viewport);
            if base.caps.contains(Caps::OS_MOVES_TRACKED) {
                shared(ctx, |shared| shared.tracked_move = Some(viewport));
            }
        }
        WindowAction::StartResize(edge) => {
            viewports::command(ctx, viewport, egui::ViewportCommand::BeginResize(viewports::resize_direction(edge)));
            hand_off(ctx, viewport);
        }
        WindowAction::SetOuterPosition(pos) => {
            viewports::command(ctx, viewport, egui::ViewportCommand::OuterPosition(pos));
            PerViewport::<Record>::with(ctx, viewport, |record| {
                record.known = record.known.map(|known| Rect::from_min_size(pos, known.size()));
                record.queued_place.0 = Some(pos);
                record.commanded_outer = Some(pos);
            });
        }
        WindowAction::SetInnerSize(size) => {
            viewports::command(ctx, viewport, egui::ViewportCommand::InnerSize(size));
            let pos = PerViewport::<Record>::with(ctx, viewport, |record| {
                record.known = record.known.map(|known| Rect::from_min_size(known.min, size));
                record.queued_place.1 = Some(size);
                record.queued_place.0.or(record.commanded_outer).or_else(|| record.known.filter(|_| record.seen_outer).map(|known| known.min))
            });
            // AppKit keeps a window's bottom-left corner when its size changes (`setContentSize`), so a new height
            // moves its top edge: the window goes back to the top-left corner its caller knows it at, which a position
            // sent before the size has already set. An inner rect alone cannot tell where to put the outer corner.
            if base.os == Os::Mac
                && let Some(pos) = pos
            {
                viewports::command(ctx, viewport, egui::ViewportCommand::OuterPosition(pos));
                PerViewport::<Record>::with(ctx, viewport, |record| record.queued_place.0 = Some(pos));
            }
        }
        WindowAction::Restore => viewports::command(ctx, viewport, egui::ViewportCommand::Minimized(false)),
        WindowAction::SetMinInnerSize(size) => viewports::command(ctx, viewport, egui::ViewportCommand::MinInnerSize(size)),
        WindowAction::SetLevel(level) => {
            // A window opened by `show_viewport` gets its level with the next build of its viewport; any other (the
            // root) is told now.
            let opened = PerViewport::<Record>::with(ctx, viewport, |record| {
                record.level = Some(level);
                record.kind.is_some()
            });
            if opened {
                ctx.request_repaint_of(viewport);
            } else {
                let level = standing(ctx, viewport, level).level;
                let before = PerViewport::<Record>::with(ctx, viewport, |record| record.told_level.replace(level));
                viewports::command(ctx, viewport, egui::ViewportCommand::WindowLevel(level));
                if before.unwrap_or_default() != level {
                    stacking::raised(ctx, viewport);
                }
            }
        }
        WindowAction::SetTitle(title) => {
            // X11 rejects a title holding a NUL, so the host drops it before the compare: a title that differs only by
            // NULs is the one already sent.
            let title: String = title.chars().filter(|c| *c != '\0').collect();
            let before = PerViewport::<Record>::with(ctx, viewport, |record| record.told_title.replace(title.clone()));
            if before.as_ref() != Some(&title) {
                viewports::command(ctx, viewport, egui::ViewportCommand::Title(title));
            }
        }
        WindowAction::SetOpacity(_) => {}
    }
    true
}

/// The level `viewport`'s window was opened with or last set to.
fn level_of(ctx: &Context, viewport: ViewportId) -> WindowLevel {
    PerViewport::<Record>::with(ctx, viewport, |record| record.level.unwrap_or_default())
}

/// How `viewport`'s window at `level` stands given its OS ownership and the app's current state.
fn standing(ctx: &Context, viewport: ViewportId, level: WindowLevel) -> Standing {
    let has_os_owner = PerViewport::<Record>::with(ctx, viewport, |record| record.has_os_owner);
    let app = shared(ctx, |shared| shared.app);
    level.standing(app.modal_lowers(ctx, viewport), app, os_of(ctx), has_os_owner)
}

/// Puts the window of `viewport`, one that stands above every ordinary window, in front of the others that do, without
/// giving it the focus.
pub(super) fn restack(ctx: &Context, viewport: ViewportId) {
    if os_of(ctx) == Os::Mac {
        order_front(ctx, viewport);
    } else {
        viewports::restack(ctx, viewport);
    }
}

/// Puts the window of `viewport` in front of the others at its level on macOS, where a level change moves no window. It acts
/// at once, before the commands of this frame: a window that one of them gives the focus comes in front of it. AppKit finds
/// the window by its title, so one that is not shown or shares its title with another of the app's windows stays where it is.
fn order_front(ctx: &Context, viewport: ViewportId) {
    if !crate::runtime::measure::effect(ctx, "windows::order_front") {
        return;
    }
    let viewport = root::target(ctx, viewport);
    let title = title_now(ctx, viewport);
    #[cfg(feature = "testing")]
    shared(ctx, |shared| shared.fronted.push((viewport, title.clone())));
    if let Some(window) = title.and_then(|title| NativeWindow::titled(&title, None)) {
        window.order_front();
    }
}

/// The title the window of `viewport` has at this point of the frame on macOS: the one the system reported at the start of
/// the frame, unless its builder has given it one since. A title sent as a command reaches it after the pass.
fn title_now(ctx: &Context, viewport: ViewportId) -> Option<String> {
    let frame = pass::root_frame_nr(ctx);
    let (built, in_this_frame) = PerViewport::<Record>::with(ctx, viewport, |record| (record.title.clone(), record.built_title_in == Some(frame)));
    if in_this_frame { built } else { viewports::title(ctx, viewport).or(built) }
}

/// Applies `opacity` to the OS window. A faded window is told again in every pass, because the window system's own
/// style changes can drop the layered style; an opaque one only when it was faded. On Windows the system's move loop
/// (`SC_MOVE`, [`Shared::tracked_move`](super::Shared::tracked_move)) drops mouse capture and aborts the move if
/// `WS_EX_LAYERED` changes on the window it moves, so an opacity change waits while the OS moves it. Returns whether
/// the platform applied it now.
fn set_opacity(ctx: &Context, viewport: ViewportId, opacity: f32) -> bool {
    let opacity = opacity.clamp(0.0, 1.0);
    if os_of(ctx) == Os::Windows && shared(ctx, |shared| shared.tracked_move == Some(viewport)) {
        return false;
    }
    let (before, yields) = PerViewport::<Record>::with(ctx, viewport, |record| (record.opacity.replace(opacity), record.opacity_yields_to_popup));
    if before != Some(opacity) {
        #[cfg(feature = "testing")]
        shared(ctx, |shared| shared.sent.push((viewport, WindowAction::SetOpacity(opacity))));
    }
    let faded = yields || opacity < 1.0 || before.is_some_and(|before| before < 1.0);
    let effective_opacity = if yields { 0.0 } else { opacity };
    let applied = faded && native_of(ctx, viewport).is_some_and(|native| native.set_opacity(effective_opacity));
    applied && effective_opacity == opacity
}

/// The OS window of `viewport`, found once its window exists: by its title among the thread's windows, when exactly
/// one starts at the reported client origin. A failed search repeats every `SEARCH_EVERY` passes. The root window's is
/// set by [`route_root`].
pub(super) fn native_of(ctx: &Context, viewport: ViewportId) -> Option<NativeWindow> {
    let pass = pass::pass_nr(ctx, viewport);
    let (known, title, searched, facts) =
        PerViewport::<Record>::with(ctx, viewport, |record| (record.native.clone(), record.title.clone(), record.searched, record.facts));
    if known.is_some() || searched.is_some_and(|last| pass < last + SEARCH_EVERY) {
        return known;
    }
    let (title, inner) = (title?, facts?.inner?);
    let scale = scale_of(ctx, &facts?)?;
    let origin = [(inner.min.x * scale).round() as i32, (inner.min.y * scale).round() as i32];
    let found = NativeWindow::titled(&title, Some(origin));
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.searched = found.is_none().then_some(pass);
        record.native = found.clone();
    });
    found
}

/// The OS window of `viewport` that the system finds in its window order
/// ([`WindowSystem::window_order`](craft_window::system::WindowSystem::window_order)). On X11 the
/// root is found by its id ([`keep_root_for_order`]). The others there, and every window on macOS, are found by the title they
/// have now, which an app may change after the window opened. AppKit reports it; on X11 it is the one last given to the
/// window. Call it on Linux only where the app's windows are X11 windows.
pub(super) fn native_in_order(ctx: &Context, viewport: ViewportId) -> Option<NativeWindow> {
    if let Some(given) = PerViewport::<Record>::with(ctx, viewport, |record| record.in_order.clone()) {
        return Some(given);
    }
    match os_of(ctx) {
        Os::Mac => NativeWindow::titled(&viewports::title(ctx, viewport)?, None),
        Os::Linux => NativeWindow::on_x11(&PerViewport::<Record>::with(ctx, viewport, |record| record.told_title.clone())?),
        _ => native_of(ctx, viewport),
    }
}

/// Routes the Windows hit test of `viewport`'s window to its hit sink, once, when the OS window exists and the app
/// draws its frame. A platform without the routing leaves the sink uninstalled, so the app moves and resizes the
/// window itself.
pub(super) fn route_hit_test(ctx: &Context, viewport: ViewportId) {
    if hit_sink_installed(ctx, viewport) || PerViewport::<Record>::with(ctx, viewport, |record| record.moved_by_app) {
        return;
    }
    #[cfg(feature = "testing")]
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.first_route_while_hidden.get_or_insert(record.awaiting_first_paint);
    });
    let Some(native) = native_of(ctx, viewport) else { return };
    let sink = HitSink::linked(ctx, viewport, PerViewport::<Record>::with(ctx, viewport, |record| record.lifted));
    if native.route_hits(Arc::new(sink.clone())) {
        PerViewport::<Record>::with(ctx, viewport, |record| record.sink = Some(sink));
    }
}

/// Keeps `viewport`'s undecorated window borderless ([`NativeWindow::keep_borderless`]) once its OS window is found.
/// Runs in each of the window's own passes while the app draws its frame: winit gives the window its caption styles
/// back whenever it changes the window's flags.
pub(super) fn keep_borderless(ctx: &Context, viewport: ViewportId) {
    if let Some(native) = native_of(ctx, viewport) {
        native.keep_borderless(viewports::current(ctx).fullscreen);
    }
}

/// Gives the root window its OS window (`handle` finds it from eframe's window handle; it runs until the window is
/// known), and while the app draws the frame routes its hit test and keeps it borderless. Runs each pass: a frame that
/// becomes integrated later is routed then.
#[cfg(windows)]
#[doc(hidden)]
pub fn route_root(ctx: &Context, handle: impl FnOnce() -> Option<NativeWindow>) {
    if PerViewport::<Record>::with(ctx, ViewportId::ROOT, |record| record.native.is_none()) {
        let Some(native) = handle() else { return };
        PerViewport::<Record>::with(ctx, ViewportId::ROOT, |record| record.native = Some(native));
    }
    if matches!(shared(ctx, |shared| shared.root_frame.clone()), Some(Frame::Integrated(_))) {
        route_hit_test(ctx, ViewportId::ROOT);
        keep_borderless(ctx, ViewportId::ROOT);
    }
}

/// Keeps the root's X11 window for the window order alone ([`native_in_order`]). `handle` finds it from eframe's window
/// handle and runs until it is known.
#[doc(hidden)]
pub fn keep_root_for_order(ctx: &Context, handle: impl FnOnce() -> Option<NativeWindow>) {
    if PerViewport::<Record>::with(ctx, ViewportId::ROOT, |record| record.in_order.is_none()) {
        let root = handle();
        PerViewport::<Record>::with(ctx, ViewportId::ROOT, |record| record.in_order = root);
    }
}

/// The OS took the press that started a move or resize of `viewport`'s window: [`input_hook`] ends it once the system
/// tells the button is up, or on the next input where it does not tell.
fn hand_off(ctx: &Context, viewport: ViewportId) {
    let pass = pass::pass_nr(ctx, viewport);
    PerViewport::<Record>::with(ctx, viewport, |record| record.handoff = Some(HandOff { pass, released: None }));
}
