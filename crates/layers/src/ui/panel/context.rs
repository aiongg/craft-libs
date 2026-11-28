//! What the panel's parts share in one pass: the tree, the settings, the thumbnails and the words.

use craft_ui::contract::CxCore;
use craft_ui::contract::Id;
use craft_ui::contract::{DropAt, DropPlace, Show};
use craft_ui::list::{List, ListRow, ListWords};
use craft_ui::list::{TextureThumb, ThumbPicture};
use craft_ui::primitives::ContentPainterCx;
use craft_ui::primitives::textures::{Priority, Revision as PixelRevision, TextureState, ThumbRequest, ThumbSource, Thumbnails};
use craft_ui_rt::Rect;
use std::rc::Rc;

use super::body::{RowsModel, SourceOf, TreeOf};
use super::drag::host_drop_place;
use super::events::LayerPosition;
use super::row::PictureSpec;
use super::{LayerRowLook, LayersPanelWords};
use crate::ui::options::LayersOptions;
use crate::ui::thumbs::LayerThumb;
use crate::ui::tree::{LayerInfo, LayerPart, LayerRowKey, LayerSelection, LayerTree, SubRow};
use std::marker::PhantomData;

/// The app's source of the rows' pictures (taken with no read, for the pictures' revisions) and the views that show
/// them.
pub(super) struct ThumbHost<'a, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) source: &'a dyn ThumbSource<LayerThumb<Id>>,
    pub(super) pictures: &'a dyn LayerPictures<Id>,
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Clone for ThumbHost<'_, Id> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Copy for ThumbHost<'_, Id> {}

/// Makes a row's pictures over the app the panel is lent, with its type erased so a row holds one.
pub(super) trait LayerPictures<Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    /// The picture `spec` describes, read from the texture in a view of its own at the thumbnail's cell.
    fn picture(&self, spec: PictureSpec<Id>) -> ThumbPicture<'_>;
}

/// The pictures of the rows over the app `A`: the thumbnail cache and the app's source.
pub(super) struct AppPictures<'a, A, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    pub(super) app: &'a A,
    pub(super) thumbnails: Thumbnails<LayerThumb<Id>>,
    pub(super) source: SourceOf<A, Id>,
}

impl<A: 'static, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> LayerPictures<Id> for AppPictures<'_, A, Id> {
    fn picture(&self, spec: PictureSpec<Id>) -> ThumbPicture<'_> {
        ThumbPicture::texture(self.app, LayerPicture { spec, thumbnails: self.thumbnails.clone(), source: Rc::clone(&self.source) })
    }
}

/// A layer thumbnail as its view holds it: what it shows and the cache and source it reads the texture through.
struct LayerPicture<A, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> {
    spec: PictureSpec<Id>,
    thumbnails: Thumbnails<LayerThumb<Id>>,
    source: SourceOf<A, Id>,
}

impl<A, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> Clone for LayerPicture<A, Id> {
    fn clone(&self) -> Self {
        LayerPicture { spec: self.spec.clone(), thumbnails: self.thumbnails.clone(), source: Rc::clone(&self.source) }
    }
}

impl<A, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> PartialEq for LayerPicture<A, Id> {
    // The source is the panel's accessor into the app, made again at each panel run; what it gives is read in the
    // view's run, so it is not compared.
    fn eq(&self, other: &Self) -> bool {
        self.spec == other.spec && self.thumbnails == other.thumbnails
    }
}

impl<A: 'static, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static> TextureThumb for LayerPicture<A, Id> {
    type App = A;

    fn read(&self, app: &A, cx: &mut CxCore<'_>, request: &ThumbRequest) -> TextureState {
        // The source is taken with no read, or every document write would run every thumbnail.
        let source = craft_ui_rt::untracked(|| (self.source)(app));
        self.thumbnails.state(cx, source, &self.spec.thumb, request, Priority::VISIBLE)
    }

    fn paint(&self, painter: &ContentPainterCx<'_>, rect: Rect, state: &TextureState) {
        let painted = self.thumbnails.paint(painter, rect, state, &self.spec.paint);
        self.spec.fallback.paint(painter, rect, painted);
    }
}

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

/// The host's payload type dragged from outside the rows (`LayersPanel::takes_drop`), with its type erased so the panel
/// holds one.
pub(super) trait HostDrops<A, T: LayerTree> {
    /// `list` taking the payload between rows and onto them where the drop's place among the layers (over the tree
    /// `tree` reads from the app and the rows' order) is one the host accepts.
    fn kinds(self: Rc<Self>, list: List<'static, LayerRowKey<T::Id>>, tree: TreeOf<A, T>) -> List<'static, LayerRowKey<T::Id>>;
}

/// A [`HostDrops`] of the payload type `P` and the host's `accepts`.
pub(super) struct HostDrop<P, F> {
    pub(super) accepts: F,
    pub(super) payload: PhantomData<fn() -> P>,
}

impl<A: 'static, T: LayerTree + 'static, P: Send + Sync + 'static, F: Fn(&P, &T::Id, LayerPosition) -> bool + 'static> HostDrops<A, T>
    for HostDrop<P, F>
{
    fn kinds(self: Rc<Self>, list: List<'static, LayerRowKey<T::Id>>, tree: TreeOf<A, T>) -> List<'static, LayerRowKey<T::Id>> {
        let accepting = |drops: Rc<Self>, tree: TreeOf<A, T>| {
            move |app: &A, order: &RowsModel<T::Id>, payload: &P, at: &DropAt<LayerRowKey<T::Id>>| {
                let tree = tree(app);
                let place = host_drop_place(order.keys(), &|id: &T::Id| tree.parent(id), at);
                place.is_some_and(|(target, position)| (drops.accepts)(payload, &target, position))
            }
        };
        let between = accepting(Rc::clone(&self), Rc::clone(&tree));
        list.app_takes_drop(DropPlace::Between, between).app_takes_drop(DropPlace::Onto, accepting(self, tree))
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
    /// The selection's target part (`LayerPart::Pixels` when the layer is not active).
    pub(super) target: LayerPart,
    pub(super) hovered: bool,
    pub(super) effects_open: bool,
    /// The revisions of the row's pictures, as the thumbnail source reports them.
    pub(super) pictures: [Option<PixelRevision>; 4],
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
    pub(super) look: LayerRowLook,
    pub(super) facts: &'a RowFacts,
    /// The row's layer is the active layer: a fact the row's paint reads, so a change of the active layer repaints the
    /// rows it leaves and enters and runs none.
    pub(super) active: craft_ui::contract::PaintFact,
}
