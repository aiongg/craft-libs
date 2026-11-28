//! The cursor service (docs/contract-rt.md section 10, "Cursor"). A component names the cursor over
//! its own shape in `Component::cursor` and over its parts in `PartBuilder::cursor`; the node keeps
//! them and records them with its hit shapes. ui-rt picks the window's cursor from the hovered (or
//! pressed) shape and sends it to the platform only when it differs from the last one, so hovering
//! a node with another cursor runs no hook and no per-frame cursor pass.
//!
//! A part may name cursors for held modifiers (`PartBuilder::cursor_with`) and take hits only under
//! some (`PartBuilder::only_with`): ui-rt resolves both with the modifiers held at hover and hit
//! time and picks the cursor again when they change, so a modifier change runs no node.
//!
//! A painted cursor (`PaintedCursor`) is drawn by the window at the pointer (ui-rt
//! `PaintedPointer`): the run records each painted cursor the node names once, with its env, and
//! paint hands the drawing to ui-rt with the shape. A brush tip is a mark on its canvas: it shows
//! clipped to the naming node, under every layer above it.

use std::cell::RefCell;
use std::sync::Arc;

use craft_i18n::Direction;

use craft_behavior::{Cursor, CursorIcon, ModClaims, PaintedCursor};
use craft_ui_rt::{HitShape, PaintCx, PaintedPointer, Pos2, Rect, Sense};

use super::node::{Kept, KeptPart};
use crate::primitives::Canvas;
use crate::primitives::Services;
use crate::primitives::pointer_art::{Art, pointer_art};
use crate::runtime::env::Env;
use crate::style::UiTokens;

/// Records the node's own hit shape: its sense and, when the component names one, its cursor. A node
/// that only names a cursor senses hover, so the pointer over it finds the shape.
pub(crate) fn record_own_shape(kept: &Kept, cx: &mut PaintCx<'_>) {
    let bounds = cx.bounds();
    match &kept.cursor {
        Some(cursor) => record(kept, cx, HitShape::Rect(bounds), kept.sense | Sense::HOVER, 0, cursor),
        None if !kept.sense.is_empty() => cx.hit(HitShape::Rect(bounds), kept.sense, 0),
        None => {}
    }
}

/// Records a declared part's hit shape with its cursors and the modifiers it takes hits under. A part
/// that senses nothing and names no cursor only names a rect the run's `finish` reads back
/// (`Pointer::part`). A part with a live cursor reads it here, so a change repaints the node: while it
/// gives none, the part records no hit shape.
pub(crate) fn record_part(kept: &Kept, cx: &mut PaintCx<'_>, part: &KeptPart) {
    let live = match &part.live {
        Some(live) => match live.read(cx) {
            Some(cursor) => Some(cursor),
            None => return,
        },
        None => None,
    };
    match live.as_ref().or(part.cursor.as_ref()) {
        Some(cursor) => record(kept, cx, part.shape, part.sense, part.id, cursor),
        None if part.sense.is_empty() => return,
        None => cx.hit(part.shape, part.sense, part.id),
    }
    if part.only != ModClaims::ANY {
        cx.only_with(part.only);
    }
    for (mods, cursor) in &part.held_cursors {
        match cursor {
            Cursor::Painted(painted) => match kept.pointers.iter().find(|(c, _)| c == painted) {
                Some((_, pointer)) => cx.painted_with(*mods, pointer.clone()),
                None => cx.cursor_with(*mods, base(painted)),
            },
            cursor => cx.cursor_with(*mods, platform(cursor)),
        }
    }
}

/// Records a hit shape with the cursor the pointer shows over it: a system cursor as the platform's,
/// a painted one as the drawing its run recorded.
pub(crate) fn record(kept: &Kept, cx: &mut PaintCx<'_>, shape: HitShape, sense: Sense, part: u64, cursor: &Cursor) {
    match cursor {
        Cursor::Painted(painted) => match kept.pointers.iter().find(|(c, _)| c == painted) {
            Some((_, pointer)) => cx.hit_painted(shape, sense, part, pointer.clone()),
            None => match live_pointer(kept, cx, painted) {
                Some(pointer) => cx.hit_painted(shape, sense, part, pointer),
                None => cx.hit_cursor(shape, sense, part, base(painted)),
            },
        },
        cursor => cx.hit_cursor(shape, sense, part, platform(cursor)),
    }
}

/// The drawings of the painted cursors a node's live cursors gave after its last run (`PartBuilder::live_cursor`), and
/// what the run's env gives their art: a live cursor changes without a run, so the node's paint draws one its run did
/// not and keeps it until the next run.
pub(crate) struct LiveArt {
    tokens: Arc<UiTokens>,
    direction: Direction,
    drawn: RefCell<Vec<(PaintedCursor, PaintedPointer)>>,
}

impl LiveArt {
    /// The art of a node whose run had `env`.
    pub(crate) fn new(env: &Env) -> Self {
        LiveArt { tokens: Arc::clone(&env.tokens), direction: env.direction, drawn: RefCell::default() }
    }
}

/// The drawing of `painted`, a live cursor's value the node's run did not draw: drawn at the first paint that shows it.
fn live_pointer(kept: &Kept, cx: &mut PaintCx<'_>, painted: &PaintedCursor) -> Option<PaintedPointer> {
    let art = kept.live_art.as_ref()?;
    if let Some((_, pointer)) = art.drawn.borrow().iter().find(|(c, _)| c == painted) {
        return Some(pointer.clone());
    }
    let scale = cx.scale();
    let (text, images) = cx.paint_services();
    let services = crate::primitives::FrameServices::new(Some(text), images, scale, crate::fonts::StackFacts::default());
    let pointer = pointer_of(&services, &art.tokens, art.direction, painted)?;
    art.drawn.borrow_mut().push((painted.clone(), pointer.clone()));
    Some(pointer)
}

/// The platform cursor for a system cursor.
pub(crate) fn platform(cursor: &Cursor) -> craft_ui_rt::Cursor {
    match cursor {
        Cursor::System(icon) => craft_ui_rt::Cursor::Icon(*icon),
        Cursor::Painted(painted) => base(painted),
        _ => craft_ui_rt::Cursor::Icon(CursorIcon::Default),
    }
}

/// The platform cursor under a painted one: the system arrow a badge sits beside, else none.
fn base(painted: &PaintedCursor) -> craft_ui_rt::Cursor {
    match painted {
        PaintedCursor::Badged { base, .. } => craft_ui_rt::Cursor::Icon(*base),
        _ => craft_ui_rt::Cursor::Hidden,
    }
}

/// The drawings of the painted cursors in `cursors`, each recorded once with the run's env: a hand
/// also as the fist it shows while a press runs. `Hidden` has no drawing.
pub(crate) fn painted_pointers<'c>(
    services: &dyn Services,
    env: &Env,
    cursors: impl Iterator<Item = &'c Cursor>,
) -> Vec<(PaintedCursor, PaintedPointer)> {
    let mut out: Vec<(PaintedCursor, PaintedPointer)> = Vec::new();
    for cursor in cursors {
        let Cursor::Painted(painted) = cursor else { continue };
        if out.iter().any(|(c, _)| c == painted) {
            continue;
        }
        if let Some(pointer) = pointer_of(services, &env.tokens, env.direction, painted) {
            out.push((painted.clone(), pointer));
        }
    }
    out
}

/// The drawing of the painted cursor `painted` in the env of `tokens` and `direction`; `None` when it draws nothing.
fn pointer_of(services: &dyn Services, tokens: &UiTokens, direction: Direction, painted: &PaintedCursor) -> Option<PaintedPointer> {
    let open = pointer_art(tokens, direction, painted, false, false);
    let mut bounds = open.bounds()?;
    let closed = matches!(painted, PaintedCursor::Hand).then(|| pointer_art(tokens, direction, painted, true, false));
    if let Some(b) = closed.as_ref().and_then(|art| art.bounds()) {
        bounds = bounds.union(b);
    }
    Some(PaintedPointer {
        base: base(painted),
        art: drawing(services, &open, bounds),
        pressed: closed.map(|art| drawing(services, &art, bounds)),
        offset: bounds.min.to_vec2(),
        size: bounds.size(),
        confined: matches!(painted, PaintedCursor::Circle { .. } | PaintedCursor::Outline { .. }),
    })
}

/// `art` recorded with the top left of `bounds` (around the hotspot) at the origin.
fn drawing(services: &dyn Services, art: &Art, bounds: Rect) -> Arc<craft_ui_rt::DisplayList> {
    let canvas = Canvas::new(services, Pos2::ZERO, Rect::EVERYTHING);
    art.paint(&canvas, Pos2::ZERO - bounds.min.to_vec2());
    Arc::new(canvas.finish().0)
}
