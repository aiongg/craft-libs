//! Step 17, finish: the response's click facts and the bound command's fire.

use crate::contract::cx::CxCore;
use crate::runtime::commands::{CommandBoard, FirePhase, FireSource, Fired};
use craft_ui_rt::BuildCx;

/// Step 17, finish, before `C::finish`: the response reports a key or part activation as a click, the click handler
/// is called, and the bound command of an activation fires once on the board's handler (contract-rt 15.8), with the
/// source `Cx::activate` injected, else as a component activation. Both run with the lent app after the build pass.
pub(crate) fn before_finish(
    core: &mut CxCore<'_>,
    activated: bool,
    injected: Option<FireSource>,
    board: Option<&CommandBoard>,
    cx: &mut BuildCx<'_>,
) {
    let by_key = activated && core.activation.is_some_and(|activation| activation.by_key);
    core.response.note_activation(by_key || core.part_clicked);
    if activated {
        // The click handler of a component whose run resolved its activation runs after this build pass.
        let activation = core.activation.unwrap_or(crate::contract::Activation { by_key: true, mods: craft_keymap::Mods::NONE });
        core.call(crate::contract::Click { activation });
    }
    let (Some(command), Some(board)) = (core.command.as_deref().filter(|_| activated), board) else { return };
    let source = injected.unwrap_or_else(|| crate::contract::rt::run::activation_source(core.activation));
    let mods = core.activation.map_or(craft_keymap::Mods::NONE, |activation| activation.mods);
    let fired = Fired::new(crate::runtime::commands::CommandRef::clone(&command.command), source, FirePhase::Press, cx.now()).mods(mods);
    board.run_from(cx, &fired);
}
