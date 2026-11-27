//! Drags on craft-ui-rt (docs/contract-rt.md section 10): the contract's drag sources and drop
//! targets on ui-rt's payload sessions (A2).
//!
//! A component names its payload and preview from its run ([`Component::drag_source`]); its node
//! keeps them, and when a press on it moves past slop the node starts ui-rt's session with them.
//! The preview is recorded once as a display list when the drag starts; ui-rt keeps it on the drag
//! layer and moves it with the pointer by translating it, so a move runs nothing. The source hears
//! the end in its next run ([`NodeInput::DragEnd`]); a target that takes the payload's type
//! ([`Component::drop_target`]) accepts it in ui-rt's routing and gets the payload in its next run
//! ([`NodeInput::Drop`]).
//!
//! [`Component::drag_source`]: super::Component::drag_source
//! [`Component::drop_target`]: super::Component::drop_target
//! [`NodeInput::DragEnd`]: super::NodeInput::DragEnd
//! [`NodeInput::Drop`]: super::NodeInput::Drop

use std::any::{Any, TypeId};
use std::sync::Arc;

use craft_theme::Tokens;
use craft_ui_rt::{DisplayList, DragData, DragGhost, DragStart, DropOperation, Item, Pos2, Rect, Stroke, Vec2};

use crate::runtime::drag::DragPreview;

/// A payload the contract drags: the value, and the extra values a drag carries beside it
/// (`Pointer::start_drag_also`). Shared so a target gets the payload as `Arc<P>`.
pub(crate) struct Payload {
    value: Arc<dyn Any + Send + Sync>,
    also: Vec<Arc<dyn Any + Send + Sync>>,
    preview: DragPreview,
}

/// The preview the source of the drag `data` named: a target's region mark shows a `Named` preview's name.
pub(crate) fn preview_of(data: &DragData) -> DragPreview {
    data.get::<Payload>().map(|carried| carried.preview.clone()).unwrap_or_default()
}

/// The value of type `payload` the drag `data` carries: its payload or one of the values beside it.
/// Drags from the OS carry no contract payload and answer `None`.
pub(crate) fn payload_of(data: &DragData, payload: TypeId) -> Option<Arc<dyn Any + Send + Sync>> {
    if payload == TypeId::of::<craft_ui_rt::OsFiles>() {
        // An OS drag carries its files as the session's own data, not as a contract payload.
        return data.files().map(|files| Arc::new(files.clone()) as Arc<dyn Any + Send + Sync>);
    }
    let carried = data.get::<Payload>()?;
    std::iter::once(&carried.value).chain(&carried.also).find(|value| (***value).type_id() == payload).cloned()
}

/// Whether the drag `data` carries a contract payload of type `payload`.
pub(crate) fn carries(data: &DragData, payload: TypeId) -> bool {
    payload_of(data, payload).is_some()
}

/// What a component drags: its payload and what shows beside the pointer.
#[derive(Clone)]
pub struct DragSource {
    /// What a target gets on the drop.
    pub payload: DragData,
    /// What shows beside the pointer.
    pub preview: DragPreview,
}

impl DragSource {
    /// Drags `payload` with `preview` beside the pointer.
    pub fn new<P: Send + Sync + 'static>(payload: P, preview: DragPreview) -> DragSource {
        DragSource::with_also(payload, Vec::new(), preview)
    }

    /// Drags `payload` and the values `also` beside it, which targets of their types take as well.
    pub fn with_also<P: Send + Sync + 'static>(payload: P, also: Vec<Arc<dyn Any + Send + Sync>>, preview: DragPreview) -> DragSource {
        DragSource { payload: DragData::new(Payload { value: Arc::new(payload), also, preview: preview.clone() }), preview }
    }

    /// The session ui-rt starts, with the preview recorded once against `tokens`.
    pub(crate) fn start(&self, tokens: &Tokens) -> DragStart {
        let start = DragStart { payload: self.payload.clone(), ghost: None, moving: None };
        match ghost(&self.preview, tokens) {
            Some(ghost) => start.ghost(ghost),
            None => start,
        }
    }
}

/// What a component takes as a drop: payloads of one type, with an operation.
#[derive(Clone, Copy, Debug)]
pub struct DropRule {
    accepts: fn(&DragData) -> bool,
    /// The operation the target offers.
    pub op: DropOperation,
}

fn is_type<P: 'static>(data: &DragData) -> bool {
    carries(data, TypeId::of::<P>()) || data.is::<P>()
}

impl DropRule {
    /// Takes payloads of type `P` with `op`.
    pub fn of<P: 'static>(op: DropOperation) -> DropRule {
        DropRule { accepts: is_type::<P>, op }
    }

    pub(crate) fn accepts(&self, data: &DragData) -> bool {
        (self.accepts)(data)
    }
}

/// The ghost of `preview`: its display list recorded once, replayed at each paint of the ghost
/// node (which ui-rt repaints only when it is new; moves translate it). `None` for previews that
/// show nothing beside the pointer.
pub(crate) fn ghost(preview: &DragPreview, tokens: &Tokens) -> Option<DragGhost> {
    let radius = tokens.size.button / 4.0;
    let (size, list) = match preview {
        DragPreview::Badge(label) => {
            let size =
                Vec2::new(label.as_str().chars().count() as f32 * tokens.size.icon.md * 0.55 + 2.0 * tokens.space.pad.control, tokens.size.button);
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            (size, vec![Item::Rect { rect, radii: radius.into(), fill: tokens.color.surface.raised, stroke: None }])
        }
        DragPreview::Frame { size, .. } => {
            let rect = Rect::from_min_size(Pos2::ZERO, *size);
            let stroke = Stroke::new(1.0, tokens.color.accent.solid);
            (*size, vec![Item::Rect { rect, radii: radius.into(), fill: craft_ui_rt::Rgba::TRANSPARENT, stroke: Some(stroke) }])
        }
        _ => return None,
    };
    let list = DisplayList { items: list };
    let offset = match preview {
        DragPreview::Frame { .. } => -size / 2.0,
        _ => Vec2::splat(tokens.size.icon.md),
    };
    Some(DragGhost::new(size, offset, move |cx| cx.extend(&list)))
}

/// A collection's drop zones, shared by its node (which checks a move of the drag against them) and its rows view
/// (which checks the rows it moves under a still pointer).
pub(crate) type SharedDropMap = std::rc::Rc<std::cell::RefCell<DropMap>>;

/// A collection's drop zones for the drag over it, as its last run found them (docs/contract-rt.md 15.5): each band
/// zone with the drop result there, so a move of the drag that keeps the result runs nothing. The rows view's glide
/// moves the content node in layout, and the mark the run drew on it moves along; the zones follow through the offset
/// layout pays out, and layout marks the collection when the rows it moves change the result under the pointer.
pub(crate) struct DropMap {
    /// The rows view, in window coordinates.
    pub(crate) view: Rect,
    /// The area the band zones cover and the zones, each with its result (a hash of where a release lands and the
    /// mark it shows; 0 where nothing lands), in window coordinates at `offset`.
    pub(crate) covers: Rect,
    pub(crate) zones: Vec<(Rect, u64)>,
    /// The rows view's offset when the run found the zones, and the cell layout writes the offset it pays out into.
    pub(crate) offset: Vec2,
    pub(crate) placed: Option<craft_ui_rt::State<Vec2>>,
    /// The result under the pointer at the run and the keys held then (they pick a copy or a move).
    pub(crate) result: u64,
    pub(crate) mods: craft_ui_rt::Mods,
    /// The mark of `result` and the drag's preview: the collection draws it on the rows' content node (over its member
    /// rows, on its own node) in a run and in a settled pass alike.
    pub(crate) mark: Option<(crate::runtime::drag::DropMark, crate::runtime::drag::DragPreview)>,
    /// The edge scroll (`reorder::edge_step`): the first row's height, zero when the rows do not scroll; whether the
    /// edge band scrolls wherever the pointer is over the rows' columns (the collection's own drag) or only over a
    /// zone that takes the drop; and the rows view's glide rate cell.
    pub(crate) row: f32,
    pub(crate) own: bool,
    pub(crate) glide: Option<craft_ui_rt::State<Vec2>>,
    /// The drag's pointer at its last move (window coordinates).
    pub(crate) pointer: Pos2,
    /// The cell the collection's run reads, written once when the rows view moved the rows under the still pointer
    /// to another result; `reported` after that write.
    pub(crate) stale: Option<craft_ui_rt::State<u32>>,
    pub(crate) reported: bool,
}

impl DropMap {
    /// The result of a drop at `at` (window coordinates) with the rows view at `offset`; `None` where the band zones
    /// do not reach (rows the run did not build came into view).
    fn result_at(&self, at: Pos2, offset: Vec2) -> Option<u64> {
        if !self.view.contains(at) {
            return Some(0);
        }
        let at = at + (offset - self.offset);
        if !self.covers.contains(at) {
            return None;
        }
        Some(self.zones.iter().find(|(zone, _)| zone.contains(at)).map_or(0, |&(_, result)| result))
    }

    /// A move of the drag to `at` with `mods` held: sets the rows view's glide for an edge band and tells whether
    /// the collection must run (the result or the keys changed, or the pointer reached rows it did not build).
    pub(crate) fn moved(&mut self, cx: &mut craft_ui_rt::EventCx<'_>, at: Pos2, mods: craft_ui_rt::Mods) -> bool {
        self.pointer = at;
        let offset = self.placed.map_or(self.offset, |placed| placed.get(cx));
        let result = self.result_at(at, offset);
        if let Some(glide) = self.glide {
            let over = if self.own { self.view.x_range().contains(at.x) } else { result.is_some_and(|result| result != 0) };
            let rate = if over && self.row > 0.0 {
                crate::contract::reorder::edge_step(self.view.height(), self.row, at.y - self.view.min.y, 1.0)
            } else {
                0.0
            };
            glide.set_if_changed(cx, Vec2::new(0.0, rate));
        }
        mods != self.mods || result != Some(self.result)
    }

    /// The rows view placed the rows at `offset`: when that changes the result under the drag's still pointer, the
    /// collection runs (once, until its run finds new zones).
    pub(crate) fn scrolled(&mut self, cx: &mut craft_ui_rt::LayoutCx<'_>, offset: Vec2) {
        if !self.reported
            && self.result_at(self.pointer, offset) != Some(self.result)
            && let Some(stale) = self.stale
        {
            self.reported = true;
            stale.update(cx, |n| *n = n.wrapping_add(1));
        }
    }
}

/// A hash of the drop mark `mark`, for a drop result.
pub(crate) fn mark_hash(mark: &crate::runtime::drag::DropMark, state: &mut impl std::hash::Hasher) {
    use crate::runtime::drag::DropMark;
    let mut point = |p: Pos2| {
        state.write_u32(p.x.to_bits());
        state.write_u32(p.y.to_bits());
    };
    match *mark {
        DropMark::Line { from, to } => {
            point(from);
            point(to);
        }
        DropMark::Into(rect) => {
            point(rect.min);
            point(rect.max);
        }
        DropMark::Region { area, line } => {
            point(area.min);
            point(area.max);
            if let Some([from, to]) = line {
                point(from);
                point(to);
            }
        }
    }
}
