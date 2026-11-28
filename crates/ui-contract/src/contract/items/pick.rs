//! The pick rules of a collection's rows: what a press or a key on a row changes in the selection, over the display
//! order and a test of which rows are selected. A collection shown with an item fn (its selection in a binding or in
//! session memory) and a collection on the model (`selected` over the lent app) pick with the same rules.

use craft_behavior::{ItemSource, SelectionChange};

use crate::contract::collection::SelectMode;

/// The rows from `from` to `to` that a range takes, in the direction of the range: enabled rows, and section rows only
/// where sections are selectable.
pub(super) fn range<K>(order: &dyn ItemSource<K>, from: usize, to: usize) -> Vec<K> {
    let keys = (from.min(to)..=from.max(to))
        .filter(|&at| order.enabled(at) && (!order.is_section(at) || order.selectable_section(at)))
        .map(|at| order.key(at));
    if from <= to { keys.collect() } else { keys.rev().collect() }
}

/// The pick rules over one collection's order and selection.
pub(super) struct Picker<'p, K> {
    pub(super) order: &'p dyn ItemSource<K>,
    /// Whether the row at a position is selected.
    pub(super) selected: &'p dyn Fn(usize) -> bool,
    /// The lead's position.
    pub(super) lead: Option<usize>,
    /// The anchor's position: where a Shift range starts.
    pub(super) anchor: Option<usize>,
    /// The collection's current item when nothing is picked (`CollectionProps::current`): a modified click adds to it.
    pub(super) seed: Option<usize>,
    pub(super) mode: SelectMode,
    /// `CollectionProps::picks_beside_current`: a plain click clears the pick.
    pub(super) beside_current: bool,
}

impl<K: Clone + PartialEq> Picker<'_, K> {
    /// Whether a pick of the row at `at` selects anything: a section row that only stops the keys does not.
    pub(super) fn takes(&self, at: usize) -> bool {
        !(self.order.section_stop(at) && !self.order.selectable_section(at))
    }

    /// Whether a later click of a multi-click (`clicks` above one) on the row at `at` leaves the selection as the
    /// earlier click left it: it does when the selection holds the row. What the multi-click activates acts on that
    /// selection.
    pub(super) fn keeps(&self, at: usize, clicks: u32) -> bool {
        clicks > 1 && (self.selected)(at)
    }

    /// What a pick of row `at` with Shift (`extend`) or Cmd/Ctrl (`toggle`) asks of the selection; `None` when the row
    /// takes no pick or the collection selects nothing.
    pub(super) fn change(&self, at: usize, extend: bool, toggle: bool) -> Option<SelectionChange<K>> {
        if !self.takes(at) {
            return None;
        }
        let key = self.order.key(at);
        Some(match self.mode {
            SelectMode::None => return None,
            SelectMode::Single => SelectionChange::Set(vec![key]),
            SelectMode::Multi | SelectMode::Cells if extend && toggle => self.add_range(at),
            SelectMode::Multi | SelectMode::Cells if extend => {
                let anchor = self.anchor.or(self.seed).or(self.lead).unwrap_or(at);
                SelectionChange::Set(range(self.order, anchor, at))
            }
            // With nothing picked, the current item counts as picked: a modified click adds to it, as a file manager's
            // or a page grid's does.
            SelectMode::Multi | SelectMode::Cells if toggle => match self.seed.filter(|&current| current != at) {
                Some(current) => SelectionChange::Set(vec![self.order.key(current), key]),
                None => SelectionChange::Toggle(key),
            },
            SelectMode::Multi | SelectMode::Cells if self.beside_current => SelectionChange::Clear,
            SelectMode::Multi | SelectMode::Cells => SelectionChange::Set(vec![key]),
        })
    }

    /// Whether `change`, a plain click's on row `at`, leaves the selection as it was: the row is the sole selected
    /// one. The collection reports such a click as `CollectionEvent::Picked`.
    pub(super) fn leaves_as_is(&self, at: usize, change: &SelectionChange<K>) -> bool {
        matches!(change, SelectionChange::Set(keys) if keys.len() == 1 && keys[0] == self.order.key(at))
            && (self.selected)(at)
            && !(0..self.order.len()).any(|other| other != at && (self.selected)(other))
    }

    /// Shift+Cmd: the rows from the anchor to `at` join the selection. `Set` takes its first key as the anchor and its
    /// last as the lead, so the anchor's key goes first and the key of `at` last. It filters the whole order through
    /// the selected test: O(N) per such click, not per frame.
    fn add_range(&self, at: usize) -> SelectionChange<K> {
        let anchor = self.anchor.or(self.lead).unwrap_or(at);
        let anchor_key = self.order.key(anchor);
        let mut keys: Vec<K> = (0..self.order.len()).filter(|&row| (self.selected)(row)).map(|row| self.order.key(row)).collect();
        if let Some(held) = keys.iter().position(|key| *key == anchor_key) {
            keys[..=held].rotate_right(1);
        }
        let added: Vec<K> = range(self.order, anchor, at).into_iter().filter(|key| !keys.contains(key)).collect();
        keys.extend(added);
        let end = self.order.key(at);
        if let Some(held) = keys.iter().position(|key| *key == end) {
            keys[held..].rotate_left(1);
        }
        SelectionChange::Set(keys)
    }
}
