//! The edge press of a collection on the model (`ListModel::edge_press`): with its modifiers held, the line between
//! two adjacent rows is a target of its own (Photoshop's Alt-click between two layers clips the upper one).
//!
//! The line's band is a part of the lower row: the line at its top, as far from it as a line's hit reaches
//! (`LINE_REACH`), declared over the row's children (`PartBuilder::over`) and taking hits only while the rule's
//! modifiers are held (`PartBuilder::only_with`). The lower row is shown after the upper one, so the band's half over
//! the upper row lies above it too. Every band row holds a cursor memo, a keyed memo of the rows' content node whose
//! deps are the key of the row above the row's top line when that line is an edge line (`EdgeRule::line`, read from
//! the order only), `None` at the top or where the line is none: the memo gives the rule's cursor for that row
//! (`EdgeRule::cursor`, read from the app), `None` where there is no band. The row declares its band part in every
//! run with the memo as its live cursor (`PartBuilder::live_cursor`), and its paint records the band's hit shape and
//! cursor from the memo's value. So the row's props hold the same memo whatever lies above it: an add, a delete or a
//! reorder changes the deps of the rows whose line changed and repaints those whose band changed, a write the cursor
//! reads repaints the rows whose cursor changed, a modifier change runs nothing (ui-rt resolves the parts and the
//! cursor with the modifiers it holds), and no row runs for its band. A press on a band is a press a part of the row
//! claimed: it reaches the collection's instance at the `Down`, which reports `CollectionEvent::EdgePressed` for the
//! line under it and picks no row.

use std::any::Any;
use std::rc::Rc;

use craft_behavior::hit::LINE_REACH;
use craft_behavior::{Cursor, ItemLayout as _, PartKey};
use craft_keymap::Mods;
use craft_ui_rt::{Rangef, Rect};

use super::ItemsHooks;
use super::model::RowOrder;
use crate::contract::{Collection, LiveCursor};

/// The part of a band row that is the band of the line at its top: a row on a collection with an edge press declares
/// it from its facts (`ItemFacts::edge`), and a press on it goes to the collection as an edge press.
pub const EDGE_BAND: PartKey = PartKey::new("items_edge");

/// The edge band a band row declares at its top (`ItemFacts::edge`): the cursor over it, read at paint time, and the
/// modifiers it takes hits under.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeBand {
    /// The cursor over the band while `mods` are held: the row's cursor memo, `None` while no edge line lies above the
    /// row (the band then takes no hits).
    pub cursor: LiveCursor,
    /// The modifiers the band takes hits under (`EdgeRule::mods`).
    pub mods: Mods,
}

impl EdgeBand {
    /// The band's rects for a row at `row` whose cells in `cut` (its toggle cells, which keep their press) the band
    /// leaves out: across the row's top, `LINE_REACH` to each side of it.
    pub fn rects(row: Rect, cut: impl IntoIterator<Item = Rangef>) -> Vec<Rect> {
        let across = Rangef::new(row.top() - LINE_REACH, row.top() + LINE_REACH);
        outside(row.x_range(), cut.into_iter().collect()).into_iter().map(|along| Rect::from_x_y_ranges(along, across)).collect()
    }
}

/// Whether the line under row `above` of an order is an edge line; read in the collection's placement.
pub(crate) type EdgeLine<K> = Rc<dyn Fn(&dyn RowOrder<K>, usize) -> bool>;
/// The cursor of the edge line under the row `above`, read with the app in that line's lower row's cursor memo.
pub(crate) type EdgeCursor<K> = Rc<dyn Fn(&dyn Any, &K) -> Option<Cursor>>;

/// A collection's edge press (`ListModel::edge_press`).
pub(crate) struct EdgeRule<K> {
    pub(crate) mods: Mods,
    pub(crate) line: EdgeLine<K>,
    pub(crate) cursor: EdgeCursor<K>,
}

impl<K> Clone for EdgeRule<K> {
    fn clone(&self) -> Self {
        EdgeRule { mods: self.mods, line: Rc::clone(&self.line), cursor: Rc::clone(&self.cursor) }
    }
}

impl<'s, C: Collection> ItemsHooks<'s, '_, C> {
    /// The deps of the cursor memo of the band row `at` of `layout`: the key of the row above when the line between
    /// them is an edge line (both rows enabled, shown and not section stops, and the rule's `line` holds), `None` at the
    /// top or where the line is none. `None` outside, without an edge press or off the model: the row holds no cursor
    /// memo. Reads only the order.
    pub(super) fn edge_above(&self, layout: &C::ItemLayout, at: usize) -> Option<Option<C::Key>> {
        let model = self.model.as_ref()?;
        let line = Rc::clone(&model.shared.as_ref()?.fns.borrow().edge.as_ref()?.line);
        let usable = |at: usize| self.source.enabled(at) && layout.shown(at) && !self.source.section_stop(at);
        Some(at.checked_sub(1).filter(|&above| usable(above) && usable(at) && line(&*model.order, above)).map(|above| self.source.key(above)))
    }
}

/// The parts of `span` outside every range of `cut`, in order.
fn outside(span: Rangef, mut cut: Vec<Rangef>) -> Vec<Rangef> {
    cut.sort_by(|a, b| a.min.total_cmp(&b.min));
    let mut out = Vec::new();
    let mut from = span.min;
    for range in cut {
        if range.min > from {
            out.push(Rangef::new(from, range.min.min(span.max)));
        }
        from = from.max(range.max);
    }
    if from < span.max {
        out.push(Rangef::new(from, span.max));
    }
    out.retain(|range| range.max > range.min);
    out
}
