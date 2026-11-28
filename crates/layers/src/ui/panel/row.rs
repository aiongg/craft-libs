//! One layer row: `LayerInfo` to `ListRow` (eye, thumbnails, kind icon, masks, brackets, trailing
//! parts, sub-rows).

use craft_behavior::{ColumnKey, Cursor, CursorBadge, CursorIcon, IconId, ModClaims, PaintedCursor};
use craft_keymap::Mods;
use craft_theme::{LabelColor, Rgba, Srgba};
use craft_ui::contract::Props as _;
use craft_ui::contract::Versioned;
use craft_ui::list::{
    ListRow, RowDragSpot, RowInk, ThumbPicture, ThumbSize, ThumbTarget, ToggleCell, ToggleFace, ToggleState, TrailingFace, TrailingPart,
};
use craft_ui::primitives::textures::{Revision as PixelRevision, ThumbPaint as PicturePaint};
use craft_ui::primitives::{Color32, ContentPainterCx, IconSpec, StrokeWidth};
use craft_ui::runtime::env::Label;
use craft_ui::style::{Corners, DataColor, SurfaceKind};
use craft_ui_rt::{Rect, pos2, vec2};
use egui::StrokeKind;
use egui::emath::GuiRounding as _;

use super::body::thumb_click_replaces_select;
use super::context::{RowCx, ThumbHost};
use super::drag::LayersDrag;
use super::{LayerRowLook, LayersPanelWords};
use crate::ui::thumbs::LayerThumb;
use crate::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerView, MaskInfo, SubRowGroup, ThumbBadge};

/// The eye column.
pub(super) const EYE: ColumnKey = ColumnKey::new("eye");
/// The lock column.
pub(super) const LOCK: ColumnKey = ColumnKey::new("lock");
/// The column that holds the thumbnails, the name and the indicators: the rest of the row after the toggle columns.
pub(super) const NAME: ColumnKey = ColumnKey::new("name");

/// The trailing lock indicator.
pub(super) const LOCK_PART: u16 = 0;
/// The trailing effects disclosure.
pub(super) const FX_PART: u16 = 1;
/// A Smart Filter's trailing Blending Options button.
pub(super) const OPTIONS_PART: u16 = 2;
/// The trailing `fx` badge: a drag handle that carries the layer's effects.
pub(crate) const FX_BADGE: u16 = 3;

/// The cross over a disabled mask is a fixed data colour, like the label colours.
const DISABLED_MASK: LabelColor = LabelColor::Red;
const CROSS_INSET_SHARE: f32 = 0.12;
const MARK_WIDTH_SHARE: f32 = 0.06;
const BADGE_GLYPH_SHARE: f32 = 0.28;
/// The side of a shape badge's anchor point, as a share of the badge.
const ANCHOR_SHARE: f32 = 0.25;
/// The kind glyph's share of the tile's shorter side.
const KIND_GLYPH_SHARE: f32 = 0.64;
/// A type layer's tile is ink on paper, the same in every theme, as the checkerboard is.
const TYPE_PAPER: Color32 = Color32::from_rgb(0xfa, 0xfa, 0xfa);
const TYPE_INK: Color32 = Color32::from_rgb(0x28, 0x28, 0x28);

/// A data colour as the painter takes it.
pub(super) fn paint_color(color: Rgba) -> Color32 {
    Color32::from(Srgba::from(color))
}

/// The cursor over a thumbnail a Cmd/Ctrl click with `mods` loads as a selection: the pointing hand, with the mark of
/// the operation Shift and Alt pick (add, subtract, intersect).
fn load_cursor(mods: Mods) -> Cursor {
    let badge = match (mods.shift, mods.alt) {
        (true, true) => CursorBadge::Intersect,
        (true, false) => CursorBadge::Add,
        (false, true) => CursorBadge::Subtract,
        (false, false) => return Cursor::System(CursorIcon::PointingHand),
    };
    Cursor::Painted(PaintedCursor::badged(CursorIcon::PointingHand, badge))
}

/// The modifier sets a click on a thumbnail showing `part` claims: the ones that act on their own
/// (`thumb_click_replaces_select`). Any other modified click selects the row by the list's rules.
fn thumb_claims(part: LayerPart, info: &LayerInfo) -> ModClaims {
    let mut claims = ModClaims::NONE;
    for bits in 1u8..8 {
        let mods = Mods { shift: bits & 1 != 0, cmd: bits & 2 != 0, alt: bits & 4 != 0, ctrl: false };
        if thumb_click_replaces_select(part, mods, info) {
            claims = claims.with(mods);
        }
    }
    claims
}

/// `row` with the modifier sets the thumbnail `target` showing `part` claims, and a load cursor for each Cmd/Ctrl set
/// under which a click there loads a selection.
fn with_thumb_input<'r>(row: ListRow<'r>, target: ThumbTarget, part: LayerPart, info: &LayerInfo) -> ListRow<'r> {
    let row = row.thumb_claims(target, thumb_claims(part, info));
    let loads = (0u8..4).map(|bits| Mods { shift: bits & 1 != 0, alt: bits & 2 != 0, ..Mods::CMD });
    loads
        .filter(|mods| thumb_click_replaces_select(part, *mods, info))
        .fold(row, |row, mods| row.thumb_cursor(target, ModClaims::NONE.with(mods), load_cursor(mods)))
}

/// `pattern` with `{row}` replaced by `row`.
pub(super) fn named(pattern: &Label, row: &str) -> Label {
    Label::from(craft_i18n::fmt(pattern.as_str(), &[("row", row)]))
}

pub(super) fn build_row<'r, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(cx: &'r RowCx<'r, Id>, key: &LayerRowKey<Id>) -> ListRow<'r> {
    match key {
        LayerRowKey::Layer(id) => layer_row(cx, id),
        LayerRowKey::Effects(id, index) => sub_row(cx, id, SubRowGroup::Effects, *index),
        LayerRowKey::Filters(id, index) => sub_row(cx, id, SubRowGroup::SmartFilters, *index),
        LayerRowKey::Mask(..) => ListRow::new(cx.facts.info.name.clone()).layer(true),
    }
}

fn kind_icon(kind: LayerKind) -> Option<IconId> {
    Some(IconId::new(match kind {
        LayerKind::Group | LayerKind::Layer => "folder",
        LayerKind::Adjustment => "adjustment_layer",
        LayerKind::Fill => "paint_bucket",
        LayerKind::Text => "text",
        LayerKind::Shape => "rectangle",
        LayerKind::SmartObject => "image",
        LayerKind::Artboard => "artboard",
        LayerKind::Path => "spline",
        LayerKind::Image => "image",
        LayerKind::Object => "square",
        LayerKind::Frame => "frame_placeholder",
        LayerKind::Guide => "ruler",
        LayerKind::Spine => "spline",
        LayerKind::Pixel => return None,
    }))
}

/// The row's description for assistive technology: its kind, its flags and its target.
pub(super) fn row_description(words: &LayersPanelWords, info: &LayerInfo, target: Option<LayerPart>) -> String {
    let kind = match info.kind {
        LayerKind::Pixel => &words.kind_pixel,
        LayerKind::Group => &words.kind_group,
        LayerKind::Adjustment => &words.kind_adjustment,
        LayerKind::Fill => &words.kind_fill,
        LayerKind::Text => &words.kind_text,
        LayerKind::Shape => &words.kind_shape,
        LayerKind::SmartObject => &words.kind_smart_object,
        LayerKind::Artboard => &words.kind_artboard,
        LayerKind::Path => &words.kind_path,
        LayerKind::Image => &words.kind_image,
        LayerKind::Object => &words.kind_object,
        LayerKind::Frame => &words.kind_frame,
        LayerKind::Layer => &words.kind_layer,
        LayerKind::Guide => &words.kind_guide,
        LayerKind::Spine => &words.kind_spine,
    };
    let has = |part: LayerPart| info.masks.iter().any(|mask| mask.part == part);
    let flags = [
        (info.clipped, &words.clipped),
        (info.locks.any(), &words.locked),
        (info.linked, &words.linked),
        (has(LayerPart::LayerMask), &words.layer_mask),
        (has(LayerPart::VectorMask), &words.vector_mask),
        (info.masks.iter().any(|mask| !mask.enabled), &words.disabled_mask),
        (info.has_effects, &words.has_effects),
        (info.has_smart_filters, &words.has_smart_filters),
        (!info.visible, &words.hidden),
    ];
    let target = target.map(|part| target_word(words, part));
    let mut parts: Vec<&str> = std::iter::once(kind.as_str()).chain(flags.iter().filter(|(on, _)| *on).map(|(_, word)| word.as_str())).collect();
    parts.extend(target.map(Label::as_str));
    parts.extend(info.description.as_deref());
    parts.extend(info.warning.as_deref());
    parts.join(", ")
}

/// The words that say `part` of the active layer is targeted.
fn target_word(words: &LayersPanelWords, part: LayerPart) -> &Label {
    match part {
        LayerPart::Pixels => &words.pixels_targeted,
        LayerPart::LayerMask => &words.layer_mask_targeted,
        LayerPart::VectorMask => &words.vector_mask_targeted,
        LayerPart::FilterMask => &words.filter_mask_targeted,
        LayerPart::FrameShape => &words.frame_shape_targeted,
        LayerPart::FrameContent => &words.frame_content_targeted,
    }
}

fn sub_row_description(words: &LayersPanelWords, group: SubRowGroup, layer_name: &str) -> String {
    let pattern = match group {
        SubRowGroup::Effects => &words.effect_of,
        SubRowGroup::SmartFilters => &words.smart_filter_of,
    };
    craft_i18n::fmt(pattern.as_str(), &[("layer", layer_name)])
}

/// What a layer thumbnail shows, as its view compares it: the picture, how it is fitted, the revision of its pixels
/// and what paints over or instead of it.
#[derive(Clone, PartialEq)]
pub(super) struct PictureSpec<Id> {
    pub(super) thumb: LayerThumb<Id>,
    pub(super) paint: PicturePaint,
    pub(super) pixels: PixelRevision,
    pub(super) fallback: Fallback,
}

/// What paints over a layer thumbnail's picture, or instead of it when none painted.
#[derive(Clone, Debug, PartialEq, Hash)]
pub(super) enum Fallback {
    None,
    /// A layer's kind tile while no picture paints, and its badge.
    Kind {
        kind: LayerKind,
        glyph: Option<IconId>,
        badge: Option<ThumbBadge>,
    },
    /// A mask's disabled cross and the badge that names its kind.
    Mask {
        mask: MaskInfo,
        badges: bool,
    },
}

impl Fallback {
    /// Paints into `rect`, told whether a picture was painted.
    pub(super) fn paint(&self, painter: &ContentPainterCx<'_>, rect: Rect, painted: bool) {
        match self {
            Fallback::None => {}
            Fallback::Kind { kind, glyph, badge } => {
                if !painted {
                    paint_kind_tile(painter, rect, *kind, glyph.clone());
                }
                if let Some(mark) = badge {
                    paint_thumb_badge(painter, rect, *mark);
                }
            }
            Fallback::Mask { mask, badges } => paint_mask_marks(painter, rect, mask, *badges),
        }
    }
}

/// A thumbnail showing `thumb`'s picture: read from the texture in a paint slot of the row at the thumbnail's cell
/// (the slot is filled again when the picture lands, and no node runs), then painted with `paint`, with `fallback` over
/// or instead of it. The version covers what the picture shows besides the texture, so a row that did not change stays
/// kept; a new pixel revision runs the row, which reserves the slot with the new reader.
fn picture<'a, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(
    host: Option<ThumbHost<'a, Id>>,
    thumb: LayerThumb<Id>,
    paint: PicturePaint,
    fallback: Fallback,
) -> Versioned<ThumbPicture<'a>> {
    let pixels = host.map(|host| host.source.key_revision(&thumb));
    let version = craft_ui_rt::hash_key(&(&thumb, &fallback, pixels));
    let picture = match (host, pixels) {
        (Some(host), Some(pixels)) => host.pictures.picture(PictureSpec { thumb, paint, pixels, fallback }),
        _ => ThumbPicture::painter(move |painter, rect| fallback.paint(painter, rect, false)),
    };
    Versioned::versioned(version, picture)
}

/// The tile of a layer whose thumbnail has no picture: the sunken placeholder with `glyph` (a pixel layer has none),
/// or for a type layer its glyph in ink on paper.
fn paint_kind_tile(painter: &ContentPainterCx<'_>, rect: Rect, kind: LayerKind, glyph: Option<IconId>) {
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    let side = rect.width().min(rect.height()) * KIND_GLYPH_SHARE;
    let at = Rect::from_center_size(rect.center(), vec2(side, side));
    let icon = glyph.map(IconSpec::svg);
    if kind == LayerKind::Text {
        painter.painter.rect_filled(rect, 0.0, TYPE_PAPER);
        if let Some(icon) = icon {
            painter.icon(at, &icon.data_color(DataColor::new(TYPE_INK)));
        }
        return;
    }
    painter.surface(rect, SurfaceKind::Sunken, Corners::None);
    if let Some(icon) = icon {
        painter.icon(at, &icon.ink(SurfaceKind::Sunken.ink()));
    }
}

/// The badge box in the bottom corner of the thumbnail `rect`, painted as a field well at the small icon size (the
/// least that still reads, within the thumbnail); returns the box and the ink its mark draws in. The kind badges and
/// the mask badges share it.
fn badge_box(painter: &ContentPainterCx<'_>, rect: Rect) -> (Rect, Color32) {
    let badge = painter.style_cx().tokens.size.icon.sm.min(rect.width().min(rect.height()));
    let area = Rect::from_min_size(pos2(rect.right() - badge, rect.bottom() - badge), vec2(badge, badge));
    painter.surface(area, SurfaceKind::Well, Corners::All);
    (area, painter.ink_on(SurfaceKind::Well))
}

/// The app's badge on a layer thumbnail: a window glyph for a smart object, or for a shape layer a path with an
/// anchor point on each corner, painted so the anchors stay solid squares at this size.
fn paint_thumb_badge(painter: &ContentPainterCx<'_>, rect: Rect, mark: ThumbBadge) {
    let (area, ink) = badge_box(painter, rect);
    let badge = area.width();
    match mark {
        ThumbBadge::SmartObject => {
            let side = painter.style_cx().tokens.size.icon.glyph_sm.min(badge);
            let glyph = Rect::from_center_size(area.center(), vec2(side, side));
            painter.icon(glyph, &IconSpec::svg(IconId::new("app_window")).ink(SurfaceKind::Well.ink()));
        }
        ThumbBadge::Shape => {
            let path = area.shrink(badge * CROSS_INSET_SHARE * 2.0);
            painter.painter.rect_stroke(path, 0.0, badge * MARK_WIDTH_SHARE * 2.0, ink, StrokeKind::Middle);
            let anchor = vec2(badge * ANCHOR_SHARE, badge * ANCHOR_SHARE);
            for corner in [path.left_top(), path.right_top(), path.right_bottom(), path.left_bottom()] {
                painter.painter.rect_filled(Rect::from_center_size(corner, anchor), 0.0, ink);
            }
        }
    }
}

/// The cross of a disabled mask and the badge that names a layer or vector mask.
fn paint_mask_marks(painter: &ContentPainterCx<'_>, rect: Rect, mask: &MaskInfo, badges: bool) {
    let side = rect.width().min(rect.height());
    if !mask.enabled {
        let inner = rect.shrink(side * CROSS_INSET_SHARE);
        let (width, color) = (side * MARK_WIDTH_SHARE, paint_color(DISABLED_MASK.fill()));
        painter.painter.line_segment([inner.left_top(), inner.right_bottom()], width, color);
        painter.painter.line_segment([inner.right_top(), inner.left_bottom()], width, color);
    }
    if badges {
        let (area, ink) = badge_box(painter, rect);
        let badge = area.width();
        let width = badge * MARK_WIDTH_SHARE * 2.0;
        if mask.part == LayerPart::VectorMask {
            let inset = area.shrink(badge * CROSS_INSET_SHARE * 2.0);
            painter.painter.line_segment([inset.left_bottom(), inset.right_top()], width, ink);
        } else {
            painter.painter.circle_stroke(area.center(), badge * BADGE_GLYPH_SHARE, width, ink);
        }
    }
}

/// `row` with the layer's eye cell, its icon by the layer's view and filled with its label colour unless the row shows
/// a colour bar (`bar`), then its lock cell when the panel shows the lock column.
fn with_toggles<'r, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(
    cx: &RowCx<'_, Id>,
    info: &LayerInfo,
    row: ListRow<'r>,
    bar: bool,
) -> ListRow<'r> {
    let words = cx.words;
    let on = match info.view {
        LayerView::Preview => "eye",
        LayerView::Outline => "eye_outline",
        LayerView::Template => "layer_template",
    };
    let face = ToggleFace::icons(IconId::new(on), IconId::new("eye_off"));
    // A hidden layer's eye box stays empty, also under the pointer (the reference application, photocraft#16321).
    let mut eye = ToggleCell::new(EYE, face, ToggleState::of(info.visible), named(&words.visibility, &info.name)).empty_off();
    if !bar && let Some(color) = info.label {
        eye = eye.fill(DataColor::new(paint_color(color.fill())));
    }
    let mut row = row.toggle(eye);
    if cx.lock_column {
        row = row.toggle(ToggleCell::lock(LOCK, info.locks.any()).name(named(&words.lock_cell, &info.name)));
    }
    row
}

fn layer_row<'r, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(cx: &'r RowCx<'r, Id>, id: &Id) -> ListRow<'r> {
    let info = cx.facts.info.clone();
    let words = cx.words;
    let size = cx.options.thumbnail_size;
    let contents = cx.options.thumbnail_contents;

    let bar = cx.look == LayerRowLook::ColorBar;
    // A spine is a blend's guide line, not a layer of its own: it has no eye or lock and starts no drag.
    let spine = info.kind == LayerKind::Spine;

    // The row's marks of the active layer (its target brackets, its corner mark, its targeted part in the description)
    // follow the active fact, which the row's paint and access read.
    let mut row = ListRow::new(info.name.clone()).layer(true).active(cx.active.clone());
    if !spine {
        row = with_toggles(cx, &info, row, bar);
    }
    row = row.clipped(info.clipped).highlight(cx.facts.hovered).italic(info.italic).underline(info.underline);
    if bar {
        if let Some(color) = info.color {
            row = row.stripe(color, if info.kind == LayerKind::Layer { StrokeWidth::Heavy } else { StrokeWidth::Thick });
        }
        row = row.corner_mark(true);
    }
    if info.dimmed {
        row = row.ink(RowInk::Dimmed);
    }
    // An artboard without masks heads its layers: a strong row drawn as at thumbnail size None, never taller than a
    // layer row. With a mask it keeps its thumbnail, which the mask's target and clicks go back to.
    let compact = info.kind == LayerKind::Artboard && info.masks.is_empty();
    if compact {
        row = row.heading();
    }

    let glyph = info.icon.clone().or_else(|| kind_icon(info.kind));
    let tiled = size != ThumbSize::None && !compact;
    // A guide or a spine shows its glyph where a thumbnail would be, like a row that asks for no thumbnail.
    let glyph_only = !info.thumbnail || matches!(info.kind, LayerKind::Guide | LayerKind::Spine);
    if tiled && !glyph_only {
        let host = cx.thumbs;
        let fallback = Fallback::Kind { kind: info.kind, glyph: glyph.clone(), badge: info.thumb_badge };
        row = row.thumb_picture(size, picture(host, LayerThumb::pixels(id.clone(), contents), PicturePaint::default(), fallback));
        let frame = info.kind == LayerKind::Frame;
        let first = if frame { LayerPart::FrameShape } else { LayerPart::Pixels };
        row = with_thumb_input(row, ThumbTarget::First, first, &info);
        if frame {
            let layer = id.clone();
            let fallback = Fallback::Kind { kind: LayerKind::Frame, glyph: kind_icon(LayerKind::Frame), badge: None };
            row = row.extra_thumb_picture(picture(host, LayerThumb::frame_content(layer, contents), PicturePaint::default(), fallback));
            row = with_thumb_input(row, ThumbTarget::Extra(0), LayerPart::FrameContent, &info);
        }
        let masks_from = usize::from(frame);
        for (at, mask) in info.masks.iter().enumerate() {
            let (layer, mask, badges, part) = (id.clone(), *mask, cx.options.show_layer_mask_badges, mask.part);
            let fallback = Fallback::Mask { mask, badges };
            row =
                row.extra_thumb_picture(picture(host, LayerThumb::of_part(layer, part, contents), PicturePaint::default().checker(false), fallback));
            let word = if part == LayerPart::VectorMask { &words.vector_mask } else { &words.layer_mask };
            let pattern = if mask.linked { &words.unlink_mask } else { &words.link_mask };
            row = row.thumb_link(mask.linked, craft_i18n::fmt(pattern.as_str(), &[("mask", word.as_str()), ("layer", info.name.as_str())]));
            let target = ThumbTarget::Extra(masks_from + at);
            row = row.part_drag(RowDragSpot::Thumb(target), LayersDrag::new(cx.list, cx.document, vec![LayerRowKey::Mask(id.clone(), part)]));
            row = with_thumb_input(row, target, part, &info);
        }
        // The target's brackets show while the row's layer is the active one; `target` is the selection's only on
        // that row, so another row frames its pixels.
        if !bar {
            match cx.facts.target {
                LayerPart::FilterMask => {}
                // A frame as a whole: its shape and its content.
                LayerPart::Pixels if frame => row = row.thumb_target([ThumbTarget::First, ThumbTarget::Extra(0)]),
                LayerPart::Pixels | LayerPart::FrameShape => row = row.thumb_target(ThumbTarget::First),
                part => row = row.thumb_target(info.thumb(part).unwrap_or(ThumbTarget::First)),
            }
        }
    } else {
        if tiled {
            row = row.thumb_height(size);
        }
        if let Some(icon) = glyph {
            row = row.icon(IconSpec::svg(icon));
        }
    }

    // The first trailing item is the outermost: the lock closes the row, the effects disclosure sits inside it, and the
    // blend label is the first to drop out when the panel is narrow.
    if info.locks.any() {
        let name = named(&words.unlock, &info.name);
        row = row.trailing_part(TrailingPart::new(LOCK_PART), TrailingFace::Icon(IconSpec::svg(IconId::new("lock"))), name);
    }
    if info.has_effects || info.has_smart_filters {
        let open = cx.facts.effects_open;
        let pattern = if open { &words.collapse_effects } else { &words.expand_effects };
        let name = craft_i18n::fmt(pattern.as_str(), &[("layer", info.name.as_str())]);
        row = row.trailing_part(TrailingPart::new(FX_PART), TrailingFace::disclosure(open), name);
    }
    if info.has_smart_filters {
        row = row.trailing_icon(IconSpec::svg(IconId::new("smart_filters")), words.smart_filters.clone());
    }
    if info.has_effects {
        // The badge drags every effect of the layer (Photoshop); a click on it is a click on the row.
        let badge = TrailingPart::new(FX_BADGE);
        row = row.trailing_part(badge, TrailingFace::Icon(IconSpec::svg(IconId::new("fx"))), words.has_effects.clone());
        if !spine {
            row = row.part_drag(RowDragSpot::Trailing(badge), LayersDrag::new(cx.list, cx.document, vec![LayerRowKey::Effects(id.clone(), None)]));
        }
    }
    if info.linked {
        row = row.trailing_icon(IconSpec::svg(IconId::new("link_layers")), words.linked.clone());
    }
    if let Some(label) = info.blend_label.clone() {
        row = row.optional(label);
    }
    if let Some(warning) = info.warning.clone() {
        row = row.trailing_icon(IconSpec::svg(IconId::new("warning")), warning);
    }
    if let Some((app, cell)) = cx.trailing {
        row = cell.add(app, row, id, &info);
    }
    // The targeted part is described while the row's layer is the active one, as its brackets show.
    row.description(row_description(words, &info, None)).active_description(target_word(words, cx.facts.target).clone())
}

fn sub_row<'r, Id: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(
    cx: &'r RowCx<'r, Id>,
    id: &Id,
    group: SubRowGroup,
    index: Option<usize>,
) -> ListRow<'r> {
    let Some(sub) = cx.facts.sub.clone() else { return ListRow::new("").layer(true) };
    let words = cx.words;
    let layer_name = cx.facts.info.name.clone();
    let mut row = ListRow::new(sub.label.clone()).layer(true).description(sub_row_description(words, group, &layer_name));
    if !sub.on {
        row = row.ink(RowInk::Dimmed);
    }
    if sub.eye_shown {
        row = row.toggle(ToggleCell::eye(EYE, sub.on).empty_off().name(named(&words.visibility, &sub.label)));
    }
    let size = cx.options.thumbnail_size;
    let header_mask = group == SubRowGroup::SmartFilters && index.is_none() && sub.mask && size != ThumbSize::None;
    if header_mask {
        let (host, layer) = (cx.thumbs, id.clone());
        row = row.thumb_picture(size, picture(host, LayerThumb::filter_mask(layer), PicturePaint::default().checker(false), Fallback::None));
        if cx.facts.target == LayerPart::FilterMask {
            row = row.thumb_target(ThumbTarget::First).active(cx.active.clone());
        }
        row = with_thumb_input(row, ThumbTarget::First, LayerPart::FilterMask, &cx.facts.info);
    } else if let Some(icon) = sub.icon {
        row = row.icon(IconSpec::svg(icon));
    }
    if sub.options {
        let face = TrailingFace::Icon(IconSpec::svg(IconId::new("adjustments")));
        row = row.trailing_part(TrailingPart::new(OPTIONS_PART), face, named(&words.blending_options, &sub.label));
    }
    row
}
