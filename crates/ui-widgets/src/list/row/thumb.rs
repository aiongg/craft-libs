//! A row's thumbnails: their size settings, targets, pictures and the RowThumb component.

#[cfg(doc)]
use super::ListRow;
use crate::contract::{Common, Component, Cx, DisabledLook, PaintUi, Role, Versioned};
use crate::list::words::ListWords;
use crate::primitives::ContentPainterCx;
use crate::primitives::textures::{TextureState, ThumbRequest};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{Metrics, Sense};
use craft_ui::Response;
use craft_ui::geom::Rect;
use craft_ui_rt::BuildCx;
use std::any::Any;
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
/// A picture read from a texture ([`ThumbPicture::texture`]) is a paint slot of the node that paints it (the row):
/// the slot's reader reads the texture with the app the host lends and paints it, so when the picture lands the
/// reader runs alone and fills the slot, the row repaints, and no node runs (contract-rt 8, paint slots).
pub struct ThumbPicture<'a> {
    kind: Picture<'a>,
}

enum Picture<'a> {
    /// Paints with no texture.
    Painter(Box<dyn Fn(&ContentPainterCx, Rect) + 'a>),
    /// Reserves the slot at the picture's rect in the paint of the node that shows it, with its reader.
    Texture(Box<dyn Fn(&PaintUi<'_>, Rect) + 'a>),
}

impl<'a> ThumbPicture<'a> {
    /// A picture that `paint` draws without a texture.
    pub fn painter(paint: impl Fn(&ContentPainterCx, Rect) + 'a) -> Self {
        ThumbPicture { kind: Picture::Painter(Box::new(paint)) }
    }

    /// A picture read from a texture: `thumb` reads it with the app the host lends and paints it, in a paint slot
    /// of the node that paints the picture. The slot is filled again when what `thumb` read changes (the picture
    /// lands); the node runs only when its own inputs change.
    pub fn texture<T: TextureThumb>(thumb: T) -> Self {
        ThumbPicture { kind: Picture::Texture(Box::new(move |ui: &PaintUi<'_>, rect: Rect| texture_slot(ui, rect, thumb.clone()))) }
    }

    /// Paints `paint` at `rect` in `ui`'s paint: a texture picture as a slot of that paint, any other as a RowThumb.
    pub(crate) fn paint_into(paint: &'a ThumbPaint<'a>, ui: &mut PaintUi<'_>, key: (&'static str, usize), rect: Rect) {
        match &paint.value.kind {
            Picture::Texture(slot) => slot(ui, rect),
            Picture::Painter(_) => {
                let _ = ui.child(key, rect, RowThumb::new(paint));
            }
        }
    }
}

/// The slot of a texture picture at `rect`: its reader asks `thumb` for the texture state at the cell's request and
/// paints what it gave.
fn texture_slot<T: TextureThumb>(ui: &PaintUi<'_>, rect: Rect, thumb: T) {
    let painter = thumb.clone();
    let read = move |app: &T::App, cx: &mut BuildCx<'_>, rect: Rect| {
        let request = ThumbRequest::for_cell(rect.width().max(rect.height()), cx.scale());
        thumb.read(app, cx, &request)
    };
    let paint = move |content: &ContentPainterCx<'_>, rect: Rect, state: &TextureState| painter.paint(content, rect, state);
    ui.read_slot::<T::App, TextureState>(rect, read, paint);
}

/// A thumbnail read from a texture ([`ThumbPicture::texture`]): what its slot's reader holds. It borrows nothing, so
/// the reader outlives the run that made it.
pub trait TextureThumb: Clone + 'static {
    /// The app the reader is lent.
    type App: 'static;

    /// The texture state at `request`, read in the slot's reader: the slot is filled again when it changes.
    fn read(&self, app: &Self::App, cx: &mut BuildCx<'_>, request: &ThumbRequest) -> TextureState;

    /// Paints `state` into `rect`.
    fn paint(&self, painter: &ContentPainterCx, rect: Rect, state: &TextureState);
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

/// A thumbnail's picture in a node of its own, painted by the host through the content painter, which is clipped to
/// the thumbnail's rect: a picture shown where no row paints it (a tile, a picker face, a row's lead picture).
#[derive(crate::contract::Component)]
#[component(content_painter, sample = RowThumb::sample)]
pub(crate) struct RowThumb<'a> {
    #[common]
    common: Common,
    /// The picture, borrowed: the row's paint shows it again in each of its looks.
    paint: Option<&'a ThumbPaint<'a>>,
}

impl RowThumb<'static> {
    fn sample() -> Self {
        RowThumb { common: Common::new(), paint: None }
    }
}

impl<'a> RowThumb<'a> {
    pub(crate) fn new(paint: &'a ThumbPaint<'a>) -> Self {
        RowThumb { common: Common::new(), paint: Some(paint) }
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

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        match self.paint.map(|paint| &paint.value.kind) {
            Some(Picture::Painter(paint)) => paint(&ui.content_painter(cx), cx.rect),
            Some(Picture::Texture(slot)) => slot(ui, cx.rect),
            None => {}
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
