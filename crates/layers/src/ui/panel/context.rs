//! What the panel's parts share in one pass: the tree, the settings, the thumbnails and the words.

use craft_ui::contract::Id;
use craft_ui::contract::{DropAt, DropKind, DropPlace, Show};
use craft_ui::list::{List, ListRow, ListWords};
use craft_ui::primitives::textures::{Revision as PixelRevision, ThumbSource, Thumbnails};

use super::events::LayerPosition;
use super::{LayerRowLook, LayersPanelWords};
use crate::ui::options::LayersOptions;
use crate::ui::thumbs::LayerThumb;
use crate::ui::tree::{LayerInfo, LayerPart, LayerRowKey, LayerSelection, LayerTree, SubRow};
use std::marker::PhantomData;

/// The thumbnail cache and the app's source of the rows' pictures.
pub(super) struct ThumbHost<'a, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) thumbnails: &'a Thumbnails<LayerThumb<Id>>,
    pub(super) source: &'a dyn ThumbSource<LayerThumb<Id>>,
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Clone for ThumbHost<'_, Id> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Copy for ThumbHost<'_, Id> {}

/// A host's trailing cell on layer rows (`LayersPanel::trailing`): its component, built from the app and the row's
/// layer. The component reports through its own handlers.
pub(super) trait TrailingCell<Id> {
    fn add<'r>(&self, app: &dyn std::any::Any, row: ListRow<'r>, id: &Id, info: &LayerInfo) -> ListRow<'r>;
}

pub(super) struct HostCell<A, C, B> {
    pub(super) build: B,
    pub(super) component: PhantomData<fn(&A) -> C>,
}

impl<Id: Clone + 'static, A: 'static, C: Show + 'static, B: Fn(&A, &Id, &LayerInfo) -> C> TrailingCell<Id> for HostCell<A, C, B> {
    fn add<'r>(&self, app: &dyn std::any::Any, row: ListRow<'r>, id: &Id, info: &LayerInfo) -> ListRow<'r> {
        let Some(app) = app.downcast_ref::<A>() else { return row };
        row.trailing_field((self.build)(app, id, info), |_| {})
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

/// The app's tree through the panel's accessor, read when asked.
pub(super) trait TreeRead<T> {
    fn get(&self) -> &T;
}

/// The tree of the app the host lent.
pub(super) struct LentTree<'p, A, T> {
    pub(super) app: &'p A,
    pub(super) tree: &'p dyn Fn(&A) -> &T,
}

impl<A, T> TreeRead<T> for LentTree<'_, A, T> {
    fn get(&self) -> &T {
        (self.tree)(self.app)
    }
}

/// What the panel's parts share in one run. The tree is read through `tree()` only where a part needs it (an event it
/// maps, a drag it judges, an open menu): each read makes the running node a reader of the app's tree, so the run reads
/// none for a select, an add or a rename, which the rows and the list's memos take.
pub(super) struct PanelContext<'a, T: LayerTree> {
    pub(super) list: Id,
    pub(super) document: Option<u64>,
    pub(super) tree: &'a dyn TreeRead<T>,
    pub(super) options: &'a LayersOptions,
    pub(super) words: &'a LayersPanelWords,
    pub(super) list_words: &'a ListWords,
    pub(super) lock_column: bool,
    pub(super) visibility_key: Option<craft_keymap::Chord>,
    pub(super) look: LayerRowLook,
    pub(super) deletable: bool,
    pub(super) drops: Option<&'a (dyn HostDrops<T::Id> + 'a)>,
}

impl<'a, T: LayerTree> PanelContext<'a, T> {
    pub(super) fn tree(&self) -> &'a T {
        self.tree.get()
    }

    pub(super) fn selection(&self) -> LayerSelection<T::Id> {
        self.tree().selection()
    }
}

/// What a band row reads of the tree, in one memo of the row (`Ui::memo`): the row runs again only when this moves
/// (or its selected or lead fact flips, or the row input changes).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RowFacts {
    /// The row's layer.
    pub(super) info: LayerInfo,
    /// A sub-row's own item (an effect, a Smart Filter or their header).
    pub(super) sub: Option<SubRow>,
    /// The row's layer is the active layer.
    pub(super) active: bool,
    /// The selection's target part (`LayerPart::Pixels` when the layer is not active).
    pub(super) target: LayerPart,
    pub(super) hovered: bool,
    pub(super) effects_open: bool,
    /// The revisions of the row's pictures, as the thumbnail source reports them.
    pub(super) pictures: [Option<PixelRevision>; 4],
    /// The row's depth in the tree, which its indent shows (a filter may list it shallower).
    pub(super) paint_depth: usize,
    /// The row's layer has layers inside it.
    pub(super) children: bool,
}

/// What a band row is built from: the panel's row input, the row's facts and the app's thumbnail source.
pub(super) struct RowCx<'a, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) list: craft_ui::contract::Id,
    pub(super) document: Option<u64>,
    pub(super) options: &'a LayersOptions,
    pub(super) thumbs: Option<ThumbHost<'a, Id>>,
    pub(super) words: &'a LayersPanelWords,
    pub(super) lock_column: bool,
    pub(super) trailing: Option<(&'a dyn std::any::Any, &'a dyn TrailingCell<Id>)>,
    pub(super) held: craft_keymap::Mods,
    pub(super) look: LayerRowLook,
    pub(super) facts: &'a RowFacts,
}
