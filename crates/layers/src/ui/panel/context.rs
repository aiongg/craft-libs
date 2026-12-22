//! What the host hands `LayersPanel` for its rows, with the types erased: its trailing component, its change of a row and
//! its drop payload.

use craft_ui::contract::{DropAt, DropKind, DropPlace, Show};
use craft_ui::list::{LabelLeast, List, ListRow};

use super::TrailingFit;
use super::events::LayerPosition;
use crate::ui::tree::{LayerInfo, LayerRowKey};
use std::cell::RefCell;
use std::marker::PhantomData;

/// The host's component at the trailing end of each layer row and sub-row (`LayersPanel::trailing`), with its output
/// handed back.
pub(super) trait TrailingCell<Id> {
    /// Adds the cell of the row `key`, whose layer shows `info`, to its row, kept or dropped first for the name as
    /// `fit` says; a row the host builds no cell for is left as it is.
    fn add<'r>(&'r self, row: ListRow<'r>, key: &LayerRowKey<Id>, info: &LayerInfo, fit: TrailingFit) -> ListRow<'r>;
}

/// A [`TrailingCell`] of the host's `build` and `output`.
pub(super) struct HostCell<C, B, O> {
    pub(super) build: B,
    pub(super) output: RefCell<O>,
    pub(super) component: PhantomData<fn() -> C>,
}

impl<Id: Clone + 'static, C: Show, B: Fn(&LayerRowKey<Id>, &LayerInfo) -> Option<C>, O: FnMut(&LayerRowKey<Id>, C::Output)> TrailingCell<Id>
    for HostCell<C, B, O>
{
    fn add<'r>(&'r self, row: ListRow<'r>, key: &LayerRowKey<Id>, info: &LayerInfo, fit: TrailingFit) -> ListRow<'r> {
        let Some(cell) = (self.build)(key, info) else { return row };
        // An item of a sub-row group (an effect) is there for its cell (an effect's inline blend mode and opacity): the
        // cell stays whole and the name elides first.
        let row = if key.sub_row().is_some_and(|(_, index)| index.is_some()) { row.label_least(LabelLeast::Short) } else { row };
        let key = key.clone();
        let output = move |shown: C::Output| (self.output.borrow_mut())(&key, shown);
        match fit {
            TrailingFit::Kept => row.trailing_field(cell, output),
            TrailingFit::DropsFirst => row.optional_field(cell, output),
        }
    }
}

/// The row a [`LayersPanel::row`](super::LayersPanel::row) closure gets to change.
///
/// `'r` is the row's lifetime and `'a` the panel's: what the app lends the panel (`'a`) may go into the row.
#[non_exhaustive]
pub struct LayerRowAt<'k, 'r, 'a, Id> {
    /// The row: a layer's, or a sub-row of it.
    pub key: &'k LayerRowKey<Id>,
    /// What the layer's row shows, as the tree gave it; for a sub-row its layer's.
    pub info: &'k LayerInfo,
    /// Makes `'a: 'r` part of the type, so a closure may put `'a` data into an `'r` row.
    lends: PhantomData<&'r &'a ()>,
}

/// The app's change of the default row (`LayersPanel::row`), with its type erased. A trait of our own keeps the panel
/// covariant in its lifetime, which a boxed `Fn` naming that lifetime would not.
pub(super) trait RowChange<Id> {
    /// `row`, the default row of `key` whose layer shows `info`, as the app wants it.
    fn change<'r>(&'r self, key: &LayerRowKey<Id>, info: &LayerInfo, row: ListRow<'r>) -> ListRow<'r>;
}

/// A [`RowChange`] of the app's closure.
pub(super) struct RowHook<'a, F> {
    pub(super) change: F,
    pub(super) lends: PhantomData<&'a ()>,
}

impl<'a, Id, F> RowChange<Id> for RowHook<'a, F>
where
    F: for<'k, 'r> Fn(LayerRowAt<'k, 'r, 'a, Id>, ListRow<'r>) -> ListRow<'r> + 'a,
{
    fn change<'r>(&'r self, key: &LayerRowKey<Id>, info: &LayerInfo, row: ListRow<'r>) -> ListRow<'r> {
        (self.change)(LayerRowAt { key, info, lends: PhantomData }, row)
    }
}

/// Where a drop at a row or gap lands among the layers, when it lands on a place the host may take.
pub(super) type HostPlace<'l, Id> = dyn Fn(&DropAt<LayerRowKey<Id>>) -> Option<(Id, LayerPosition)> + 'l;

/// The host's payload type dragged from outside the rows (`LayersPanel::takes_drop`), with its type erased so the panel
/// holds one.
pub(super) trait HostDrops<Id> {
    /// `list` taking the payload between rows and onto them where `place` names a layer place the host accepts.
    fn kinds<'l>(&'l self, list: List<'l, LayerRowKey<Id>>, place: &'l HostPlace<'l, Id>) -> List<'l, LayerRowKey<Id>>
    where
        Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static;
}

/// A [`HostDrops`] of the payload type `P` and the host's `accepts`.
pub(super) struct HostDrop<P, A> {
    pub(super) accepts: A,
    pub(super) payload: PhantomData<fn() -> P>,
}

impl<Id, P: Send + Sync + 'static, A: Fn(&P, &Id, LayerPosition) -> bool> HostDrops<Id> for HostDrop<P, A> {
    fn kinds<'l>(&'l self, list: List<'l, LayerRowKey<Id>>, place: &'l HostPlace<'l, Id>) -> List<'l, LayerRowKey<Id>>
    where
        Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static,
    {
        let accepting =
            move |payload: &P, at: &DropAt<LayerRowKey<Id>>| place(at).is_some_and(|(target, position)| (self.accepts)(payload, &target, position));
        list.takes_drop(DropKind::new(DropPlace::Between, accepting)).takes_drop(DropKind::new(DropPlace::Onto, accepting))
    }
}
