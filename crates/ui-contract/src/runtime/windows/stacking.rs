//! The order the app's windows lie in on the desktop ([`Shared::stacking`](super::Shared::stacking)): what moves a window
//! in it, and which of two windows the desktop shows above the other.

use super::native::native_in_order;
use super::shell::os_of;
use super::viewport::os_owners;
use super::{Record, shared};
use crate::runtime::drag;
use crate::runtime::egui::pass;
use crate::runtime::frame::PerViewport;
use craft_host::target::Os;
use egui::{Context, ViewportId, WindowLevel};

/// Follows the root frame that ends, for `windows`, the app's windows, of which `focused` report the focus. The windows that
/// came in front in it do so in the order the desktop learns of them: what the user did to a window came before the
/// frame, a press and then the focus it got; what the app did goes out after it, a window that opened, was shown again,
/// took a level or was raised. Those of one step keep their order: the window system tells nothing of theirs.
pub(super) fn follow(ctx: &Context, windows: &[ViewportId], focused: &[ViewportId]) {
    let frame = pass::root_frame_nr(ctx);
    let (mut order, pressed) = shared(ctx, |shared| {
        let pressed: Vec<ViewportId> = shared.presses.iter().filter(|(_, _, (at, _))| *at == frame).map(|(window, ..)| *window).collect();
        (shared.stacking.clone(), pressed)
    });
    order.retain(|window| windows.contains(window));
    let opened: Vec<ViewportId> = windows.iter().copied().filter(|window| !order.contains(window)).collect();
    order.extend(&opened);
    let came: Vec<(ViewportId, [bool; 3])> = order
        .iter()
        .map(|window| {
            let (got_focus, by_app) = PerViewport::<Record>::with(ctx, *window, |record| {
                record.focused_since = focused.contains(window).then(|| record.focused_since.unwrap_or(frame));
                if opened.contains(window) {
                    record.opened_or_raised = Some(frame);
                }
                (record.focused_since == Some(frame), [record.in_front_since, record.opened_or_raised].contains(&Some(frame)))
            });
            (*window, [pressed.contains(window), got_focus, by_app])
        })
        .collect();
    for step in 0..3 {
        let came = |window: &ViewportId| came.iter().any(|(known, steps)| known == window && steps[step]);
        let forward: Vec<ViewportId> = order.iter().copied().filter(came).collect();
        order = brought_forward(ctx, order, &forward);
    }
    shared(ctx, |shared| shared.stacking = order);
}

/// `window` was put in front of the others without the focus.
pub(super) fn raised(ctx: &Context, window: ViewportId) {
    let order = shared(ctx, |shared| shared.stacking.clone());
    if order.contains(&window) {
        PerViewport::<Record>::with(ctx, window, |record| record.opened_or_raised = Some(pass::root_frame_nr(ctx)));
        let order = brought_forward(ctx, order, &[window]);
        shared(ctx, |shared| shared.stacking = order);
    }
}

/// `order` with `forward`, windows of it, in front of the others.
fn brought_forward(ctx: &Context, mut order: Vec<ViewportId>, forward: &[ViewportId]) -> Vec<ViewportId> {
    if forward.is_empty() {
        return order;
    }
    order.retain(|window| !forward.contains(window));
    order.extend(forward);
    with_owners(ctx, &order)
}

/// `order` with every window behind the ones kept above it ([`kept_above`]). They come forward together, so they take the
/// place of the last of them.
fn with_owners(ctx: &Context, order: &[ViewportId]) -> Vec<ViewportId> {
    let owned: Vec<(ViewportId, Vec<ViewportId>)> = order.iter().map(|window| (*window, kept_above(ctx, *window))).collect();
    let last_of = |window: ViewportId| owned.iter().rposition(|(stacked, owners)| *stacked == window || owners.contains(&window));
    let mut placed: Vec<(Vec<Option<usize>>, ViewportId)> =
        owned.iter().map(|(window, owners)| (owners.iter().rev().chain([window]).map(|at| last_of(*at)).collect(), *window)).collect();
    placed.sort_by(|(a, _), (b, _)| a.cmp(b));
    placed.into_iter().map(|(_, window)| window).collect()
}

/// Corrects the stacking order by the one the window system tells ([`WindowSystem::window_order`]), while a drag can cross
/// from one window of the app to another. Runs from `set_input`, outside every egui lock.
///
/// [`WindowSystem::window_order`]: craft_window::system::WindowSystem::window_order
pub(super) fn read_system(ctx: &Context) {
    if !drag::crosses_windows(ctx) {
        return;
    }
    let (order, system) = shared(ctx, |shared| (shared.stacking.clone(), shared.system.clone()));
    let Some(system) = system else { return };
    let (windows, natives): (Vec<ViewportId>, Vec<_>) = order.iter().filter_map(|window| Some((*window, native_in_order(ctx, *window)?))).unzip();
    if windows.len() < 2 {
        return;
    }
    let Some(told) = system.window_order(&natives) else { return };
    let mut front_to_back: Vec<ViewportId> = Vec::new();
    for window in told.into_iter().filter_map(|at| windows.get(at)) {
        if !front_to_back.contains(window) {
            front_to_back.push(*window);
        }
    }
    front_to_back.reverse();
    let corrected = corrected(&order, &front_to_back, |window| kept_above(ctx, window));
    shared(ctx, |shared| shared.stacking = corrected);
}

/// `order` corrected by `told`, those of its windows the system tells of, from the back to the front. They are in the order
/// told, in the places they hold together. Each other window keeps its place among them, or takes the nearest one that is
/// above its `owners`, the windows it is kept above, and below the windows it owns.
pub(crate) fn corrected(order: &[ViewportId], told: &[ViewportId], owners: impl Fn(ViewportId) -> Vec<ViewportId>) -> Vec<ViewportId> {
    let mut next = told.iter();
    let filled: Vec<ViewportId> = order.iter().filter_map(|window| if told.contains(window) { next.next() } else { Some(window) }).copied().collect();
    let mut placed = told.to_vec();
    for (at, window) in filled.iter().enumerate().filter(|(_, window)| !told.contains(window)) {
        let own = owners(*window);
        let behind = placed.iter().filter(|other| filled[..at].contains(other)).count();
        let lowest = placed.iter().rposition(|other| own.contains(other)).map_or(0, |owner| owner + 1);
        let highest = placed.iter().position(|other| owners(*other).contains(window)).unwrap_or(placed.len());
        placed.insert(behind.max(lowest).min(highest), *window);
    }
    placed
}

/// Whether the desktop shows `window` above `other` where both lie: by their levels first ([`level`]), then by their
/// places in the stacking order. Of two windows with a place one stands above the other, so of all of them at a spot one
/// is covered by none, and a drag's mark and its drop go to the same window. A window without a place, as one an app opens
/// through egui itself, is below only its own palettes and those at a higher level.
pub(super) fn stands_above(ctx: &Context, window: ViewportId, other: ViewportId) -> bool {
    let (own, others) = (level(ctx, window), level(ctx, other));
    if own != others {
        return own > others;
    }
    match shared(ctx, |shared| (shared.place_of(window), shared.place_of(other))) {
        (Some(place), Some(others)) => place > others,
        _ => kept_above(ctx, window).contains(&other),
    }
}

/// The OS owners the window system keeps `window` above, at whatever level it stands, and hides it with when they are
/// minimized: Windows does so.
pub(super) fn kept_above(ctx: &Context, window: ViewportId) -> Vec<ViewportId> {
    if os_of(ctx) == Os::Windows { os_owners(ctx, window) } else { Vec::new() }
}

/// The level `window` stands at on the desktop, a higher number above a lower one, whatever
/// [`WindowLevel`](super::WindowLevel) put it there: the one it was last built at, or the one last sent to a window the app
/// does not build (the root), or that of an owner it is kept above ([`kept_above`]) where that is higher.
pub(super) fn level(ctx: &Context, window: ViewportId) -> i8 {
    let own = |window: ViewportId| {
        let stands =
            PerViewport::<Record>::with_existing(ctx, window, |record| record.stood_at.or(record.told_level).filter(|_| !record.is_hidden()));
        match stands.flatten() {
            Some(WindowLevel::AlwaysOnTop) => 1,
            Some(WindowLevel::AlwaysOnBottom) => -1,
            Some(WindowLevel::Normal) | None => 0,
        }
    };
    kept_above(ctx, window).into_iter().map(own).fold(own(window), i8::max)
}
