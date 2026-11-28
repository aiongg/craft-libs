//! A row's thumbnails: their size settings, targets, painters and the RowThumb component.

#[cfg(doc)]
use super::ListRow;
use crate::contract::{Common, Component, Cx, CxCore, DisabledLook, PaintUi, Role, Show as _, Ui, Versioned, View};
use crate::list::words::ListWords;
use crate::primitives::ContentPainterCx;
use crate::primitives::textures::{TextureState, ThumbRequest};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{Metrics, Sense};
use craft_ui::Response;
use craft_ui::geom::Rect;
use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

/// The width of a thumbnail as a multiple of its height.
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps, crate::contract::PlainData)]
pub struct ThumbAspect(f32);

impl ThumbAspect {
    /// As wide as high.
    pub const SQUARE: Self = Self(1.0);

    /// `wide` parts of width to `high` parts of height; a zero part counts as a vanishing one.
    pub fn new(wide: u16, high: u16) -> Self {
        Self((f32::from(wide) / f32::from(high.max(1))).max(f32::EPSILON))
    }

    pub(crate) fn high(self, width: f32) -> f32 {
        width / self.0
    }

    pub(crate) fn of(self, height: f32) -> f32 {
        self.0 * height
    }
}

/// The thumbnail setting of a list, which the host stores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ThumbSize {
    /// No thumbnail: rows are one control high.
    #[default]
    None,
    /// `size.thumb.sm`.
    Small,
    /// `size.thumb.md`.
    Medium,
    /// `size.thumb.lg`.
    Large,
}

impl ThumbSize {
    /// Every setting a user picks from.
    pub const ALL: [ThumbSize; 4] = [ThumbSize::None, ThumbSize::Small, ThumbSize::Medium, ThumbSize::Large];

    /// The side the setting takes from the small, medium and large sides; 0 for `None`.
    pub(crate) const fn pick(self, sides: [f32; 3]) -> f32 {
        match self {
            ThumbSize::None => 0.0,
            ThumbSize::Small => sides[0],
            ThumbSize::Medium => sides[1],
            ThumbSize::Large => sides[2],
        }
    }

    /// The setting's name in the language of `words`.
    pub fn label(self, words: &ListWords) -> Label {
        match self {
            ThumbSize::None => words.thumb_none.clone(),
            ThumbSize::Small => words.thumb_small.clone(),
            ThumbSize::Medium => words.thumb_medium.clone(),
            ThumbSize::Large => words.thumb_large.clone(),
        }
    }
}

/// One of a row's thumbnails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ThumbTarget {
    /// The first thumbnail ([`ListRow::thumb`]).
    First,
    /// A thumbnail after the first ([`ListRow::extra_thumb`]), counted from 0 in the order added.
    Extra(usize),
}

impl ThumbTarget {
    /// The thumbnail a part of a row names, as a collection reports the part under the pointer
    /// (`ContextMenuRequest::part`); `None` for any other part.
    pub fn of_part(part: craft_behavior::PartRef) -> Option<ThumbTarget> {
        let at = part.index.filter(|_| part.key == super::show::THUMB)?;
        usize::try_from(at).ok().map(target_at)
    }

    /// The row part this thumbnail is, the inverse of [`ThumbTarget::of_part`]: a thumbnail is a pointer-only part
    /// with no access node, so a test finds its place by this part.
    pub fn part(self) -> craft_behavior::PartRef {
        let at = match self {
            ThumbTarget::First => 0,
            ThumbTarget::Extra(i) => i + 1,
        };
        super::show::THUMB.at(at as u64)
    }
}

/// The thumbnails a row's editing is aimed at, framed with corner brackets: usually one, several when the edit goes to
/// them together (a frame and its content), where one set of brackets frames each run of adjacent targets. Built from
/// one [`ThumbTarget`] or an array of them.
#[derive(Clone, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
pub struct ThumbTargets(Vec<ThumbTarget>);

impl ThumbTargets {
    /// Whether `target` is one of them.
    pub fn contains(&self, target: ThumbTarget) -> bool {
        self.0.contains(&target)
    }
}

impl From<ThumbTarget> for ThumbTargets {
    fn from(target: ThumbTarget) -> Self {
        ThumbTargets(vec![target])
    }
}

impl<const N: usize> From<[ThumbTarget; N]> for ThumbTargets {
    fn from(targets: [ThumbTarget; N]) -> Self {
        ThumbTargets(targets.to_vec())
    }
}

/// A thumbnail's picture: painted through the content painter, which is clipped to the thumbnail's rect.
///
/// A picture read from a texture ([`ThumbPicture::texture`]) is a keyed view of its own, which the band row's run
/// shows after the row at the picture's rect (`ListRowUi::show_list_row`); the row's paint draws only its frame. The
/// texture is read in that view, so when the picture lands the view restarts alone and the row runs nothing.
pub struct ThumbPicture<'a> {
    kind: Picture<'a>,
}

enum Picture<'a> {
    /// Paints with no texture.
    Painter(Box<dyn Fn(&ContentPainterCx, Rect) + 'a>),
    /// Shows the thumbnail's view at the picture's rect with a key among the row's run's children.
    View(Rc<ThumbView<'a>>),
    /// Inside a texture thumbnail's view: `read` asks for the texture state at the cell's request in RowThumb's update,
    /// and `paint` paints what it gave.
    Read { read: ThumbRead<'a>, paint: ThumbFill<'a> },
}

/// Shows a texture thumbnail's view in a run: at a rect, with a key.
pub(in crate::list) type ThumbView<'a> = dyn Fn(&mut Ui<'_, '_>, u64, Rect) + 'a;

type ThumbRead<'a> = Box<dyn Fn(&mut CxCore<'_>, &ThumbRequest) -> TextureState + 'a>;
type ThumbFill<'a> = Box<dyn Fn(&ContentPainterCx, Rect, &TextureState) + 'a>;

impl<'a> ThumbPicture<'a> {
    /// A picture that `paint` draws without a texture.
    pub fn painter(paint: impl Fn(&ContentPainterCx, Rect) + 'a) -> Self {
        ThumbPicture { kind: Picture::Painter(Box::new(paint)) }
    }

    /// A picture read from a texture: `thumb` reads it with the app `app` and paints it, in a view of its own that
    /// the band row's run shows at the picture's rect (`ListRowUi::show_list_row`; a row shown any other way leaves
    /// the picture out). The view runs when `thumb` differs from the one it last ran with, or when what it read
    /// changes (the picture lands).
    pub fn texture<T: TextureThumb>(app: &'a T::App, thumb: T) -> Self {
        let show = move |ui: &mut Ui<'_, '_>, key: u64, rect: Rect| ui.view_at(rect, key, app, TextureView(thumb.clone()));
        ThumbPicture { kind: Picture::View(Rc::new(show)) }
    }

    /// The view of a texture picture, which the row's run shows; `None` for a picture the row's paint shows.
    pub(in crate::list) fn view(&self) -> Option<Rc<ThumbView<'a>>> {
        match &self.kind {
            Picture::View(show) => Some(Rc::clone(show)),
            Picture::Painter(_) | Picture::Read { .. } => None,
        }
    }

    /// Shows a picture the row's paint shows at `rect`, as a RowThumb; a texture picture is the row's run's to show.
    pub(crate) fn paint_into(paint: &'a ThumbPaint<'a>, ui: &mut PaintUi<'_>, key: (&'static str, usize), rect: Rect) {
        if paint.value.view().is_none() {
            let _ = ui.child(key, rect, RowThumb::new(paint));
        }
    }
}

/// A thumbnail read from a texture ([`ThumbPicture::texture`]): what its view holds, compared by value, so a row run
/// that shows the same thumbnail keeps the view.
pub trait TextureThumb: Clone + PartialEq + 'static {
    /// The app the view is lent.
    type App: 'static;

    /// The texture state at `request`, read in the thumbnail's own run: the view runs again when it changes.
    fn read(&self, app: &Self::App, cx: &mut CxCore<'_>, request: &ThumbRequest) -> TextureState;

    /// Paints `state` into `rect`.
    fn paint(&self, painter: &ContentPainterCx, rect: Rect, state: &TextureState);
}

/// The view of a texture thumbnail: its body shows the RowThumb that reads the texture.
struct TextureView<T>(T);

impl<T: PartialEq> PartialEq for TextureView<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T: TextureThumb> View<T::App> for TextureView<T> {
    fn body(&self, app: &T::App, ui: &mut Ui) {
        let thumb = &self.0;
        let read = move |cx: &mut CxCore<'_>, request: &ThumbRequest| thumb.read(app, cx, request);
        let paint = move |painter: &ContentPainterCx, rect: Rect, state: &TextureState| thumb.paint(painter, rect, state);
        // No version: the RowThumb runs whenever the view does, which is when the thumbnail or what it read changed.
        let picture = Versioned::new(ThumbPicture { kind: Picture::Read { read: Box::new(read), paint: Box::new(paint) } });
        let rect = ui.max_rect();
        let _ = RowThumb::new(&picture).show_at(ui, rect);
    }
}

/// A thumbnail's picture as a row holds it.
///
/// [`Versioned`]: `ThumbPaint::versioned(v, picture)` names the version of the data the picture reads besides the
/// texture, and a picture without one reruns its row at every build.
pub type ThumbPaint<'a> = Versioned<ThumbPicture<'a>>;

/// A thumbnail after the first: its painter and the link glyph before it.
#[derive(crate::contract::MemoProps)]
pub(in crate::list) struct Thumb<'a> {
    pub paint: Option<ThumbPaint<'a>>,
    /// The state of the link glyph before an extra thumbnail and its name, a whole pattern with `{row}`.
    pub link: Option<(bool, Label)>,
}

/// The payload a thumbnail's drag session carries.
pub(super) type ThumbPayload = Arc<dyn Any + Send + Sync>;

/// The thumbnail at position `at` of the row's thumbnails: the first, then the extra ones.
pub(super) fn target_at(at: usize) -> ThumbTarget {
    if at == 0 { ThumbTarget::First } else { ThumbTarget::Extra(at - 1) }
}

/// The style of a thumbnail: it has no look of its own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
pub(crate) struct RowThumbStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The picture of a row's thumbnail, painted by the host through the content painter, which is clipped to the
/// thumbnail's rect.
#[derive(crate::contract::Component)]
#[component(content_painter, sample = RowThumb::sample)]
pub(crate) struct RowThumb<'a> {
    #[common]
    common: Common,
    /// The row's picture, borrowed: the row's paint shows it again in each of its looks.
    paint: Option<&'a ThumbPaint<'a>>,
    /// What `read` gave in this run's update, which `paint` paints: run state, not an input.
    #[key(skip)]
    state: TextureState,
}

impl RowThumb<'static> {
    fn sample() -> Self {
        RowThumb { common: Common::new(), paint: None, state: TextureState::Empty }
    }
}

impl<'a> RowThumb<'a> {
    pub(crate) fn new(paint: &'a ThumbPaint<'a>) -> Self {
        RowThumb { common: Common::new(), paint: Some(paint), state: TextureState::Empty }
    }
}

impl Component for RowThumb<'_> {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = RowThumbStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RowThumbStyleKey) -> RowThumbStyle {
        RowThumbStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(Picture::Read { read, .. }) = self.paint.map(|paint| &paint.value.kind) else { return };
        let request = ThumbRequest::for_cell(cx.rect.width().max(cx.rect.height()), cx.context().pixels_per_point());
        self.state = read(cx.core, &request);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painter = ui.content_painter(cx);
        match self.paint.map(|paint| &paint.value.kind) {
            Some(Picture::Painter(paint)) => paint(&painter, cx.rect),
            Some(Picture::Read { paint, .. }) => paint(&painter, cx.rect, &self.state),
            // A texture picture is its view's, never a RowThumb's.
            Some(Picture::View(_)) | None => {}
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
