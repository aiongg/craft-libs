//! Display items in window coordinates: what the painters build and [`Canvas`](super::Canvas) records, moved into the
//! node's coordinates. Each constructor paints what the egui shape of the same name painted, so a list rendered by
//! craft-ui-render-epaint matches the egui build pixel for pixel.

use craft_theme::Rgba;
use craft_ui_rt::{CornerRadii, Dash, Fill};
/// The display-list types painters build, for crates that paint through the contract.
pub use craft_ui_rt::{Item, Mesh, Stroke, StrokeAlign, Vertex};
use craft_ui_rt::{Pos2, Rect, Vec2};
use egui::{Color32, CornerRadius};
use std::sync::Arc;

/// A colour from the style as a display-list colour (straight alpha).
pub fn rgba(color: Color32) -> Rgba {
    Rgba(color.to_srgba_unmultiplied())
}

/// The style's whole-point corner radii as display-list radii.
pub fn radii(r: CornerRadius) -> CornerRadii {
    CornerRadii { top_left: f32::from(r.nw), top_right: f32::from(r.ne), bottom_right: f32::from(r.se), bottom_left: f32::from(r.sw) }
}

/// A stroke of `width` points in `color`, at `align` against a closed shape's edge; `None` when it paints nothing.
pub fn stroke(width: f32, color: Color32, align: StrokeAlign) -> Option<Stroke> {
    (width > 0.0 && color != Color32::TRANSPARENT).then(|| Stroke::new(width, rgba(color)).aligned(align))
}

/// A stroke of `width` points in the theme colour `color` (shown now), at `align`: present in every look when the colour
/// differs between looks, so one item holds its colour per look (`colored`); `None` when it paints nothing.
pub(crate) fn theme_stroke(width: f32, color: crate::style::StyleColor, align: StrokeAlign) -> Option<Stroke> {
    match color.looks_of() {
        Some(_) => (width > 0.0).then(|| Stroke::new(width, rgba(color.at_now())).aligned(align)),
        None => stroke(width, color.at_now(), align),
    }
}

/// A rect with `fill` and `stroke`.
pub fn rect(rect: Rect, radius: CornerRadius, fill: Color32, stroke: Option<Stroke>) -> Item {
    Item::Rect { rect, radii: radii(radius), fill: rgba(fill), stroke }
}

/// A filled rect.
pub fn rect_filled(r: Rect, radius: CornerRadius, fill: Color32) -> Item {
    rect(r, radius, fill, None)
}

/// A rect's outline `width` wide at `align`.
pub fn rect_stroke(r: Rect, radius: CornerRadius, width: f32, color: Color32, align: StrokeAlign) -> Item {
    rect(r, radius, Color32::TRANSPARENT, stroke(width, color, align))
}

/// A filled circle.
pub fn circle_filled(center: Pos2, radius: f32, fill: Color32) -> Item {
    Item::Circle { center, radius, fill: rgba(fill), stroke: None }
}

/// A circle's outline `width` wide, outside the radius as egui strokes a circle.
pub fn circle_stroke(center: Pos2, radius: f32, width: f32, color: Color32) -> Item {
    Item::Circle { center, radius, fill: Rgba([0, 0, 0, 0]), stroke: stroke(width, color, StrokeAlign::Outside) }
}

/// A line segment, snapped to the pixel grid by the renderer.
pub fn segment(from: Pos2, to: Pos2, width: f32, color: Color32) -> Option<Item> {
    Some(Item::Line { from, to, stroke: stroke(width, color, StrokeAlign::Middle)? })
}

/// The path through `points` as kurbo has it.
fn bez(points: &[Pos2], closed: bool) -> craft_behavior::kurbo::BezPath {
    let at = |q: Pos2| craft_behavior::kurbo::Point::new(f64::from(q.x), f64::from(q.y));
    let mut path = craft_behavior::kurbo::BezPath::new();
    path.move_to(at(points[0]));
    for &q in &points[1..] {
        path.line_to(at(q));
    }
    if closed {
        path.close_path();
    }
    path
}

/// The open or closed line through `points`, stroked centred on it; `None` for fewer than two points.
pub fn polyline(points: &[Pos2], closed: bool, line: Option<Stroke>) -> Option<Item> {
    let line = line?;
    (points.len() >= 2).then(|| Item::Path { path: Arc::new(bez(points, closed)), fill: None, stroke: Some(line) })
}

/// The convex polygon through `points`, filled and stroked; `None` when it paints nothing.
pub fn convex_polygon(points: &[Pos2], fill: Color32, line: Option<Stroke>) -> Option<Item> {
    let fill = (fill != Color32::TRANSPARENT).then(|| Fill::convex(rgba(fill)));
    (points.len() >= 2 && (fill.is_some() || line.is_some())).then(|| Item::Path { path: Arc::new(bez(points, true)), fill, stroke: line })
}

/// The open line through `points` as dashes of `pattern` (`on`, `off`, starting `offset` into it).
pub fn dashed(points: &[Pos2], dash: Dash, width: f32, color: Color32) -> Option<Item> {
    polyline(points, false, stroke(width, color, StrokeAlign::Middle).map(|line| line.dashed(dash)))
}

/// A rect shading from `from` at the edge `direction` starts at to `to` at the other, as egui's gradient rect (the
/// same vertices and triangles).
pub fn gradient_rect(rect: Rect, direction: egui::Direction, [from, to]: [Color32; 2]) -> Item {
    let (from, to) = (rgba(from), rgba(to));
    let (left_top, right_top, left_bottom, right_bottom) = match direction {
        egui::Direction::TopDown => (from, from, to, to),
        egui::Direction::BottomUp => (to, to, from, from),
        egui::Direction::LeftToRight => (from, to, from, to),
        egui::Direction::RightToLeft => (to, from, to, from),
    };
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), left_top);
    mesh.colored_vertex(rect.right_top(), right_top);
    mesh.colored_vertex(rect.left_bottom(), left_bottom);
    mesh.colored_vertex(rect.right_bottom(), right_bottom);
    mesh.indices = vec![0, 1, 2, 2, 1, 3];
    Item::Mesh(Arc::new(mesh))
}

/// `mesh` as an item; `None` when it has no triangles.
pub fn mesh(mesh: Mesh) -> Option<Item> {
    (!mesh.is_empty()).then(|| Item::Mesh(Arc::new(mesh)))
}

/// `item` moved by `by`.
pub fn translate(item: &mut Item, by: Vec2) {
    if by == Vec2::ZERO {
        return;
    }
    match item {
        Item::Rect { rect, .. } | Item::Shadow { rect, .. } | Item::Image { rect, .. } | Item::ImageMask { rect, .. } => *rect = rect.translate(by),
        Item::VGradient { rect, .. } | Item::Surface { rect, .. } => *rect = rect.translate(by),
        Item::Circle { center, .. } => *center += by,
        Item::Line { from, to, .. } => {
            *from += by;
            *to += by;
        }
        Item::Path { path, .. } => {
            Arc::make_mut(path).apply_affine(craft_behavior::kurbo::Affine::translate((f64::from(by.x), f64::from(by.y))));
        }
        Item::Mesh(mesh) => Arc::make_mut(mesh).vertices.iter_mut().for_each(|v| v.pos += by),
        Item::Text { origin, .. } => *origin += by,
        Item::PushClip(clip) => clip.rect = clip.rect.translate(by),
        Item::PushOpacity { bounds, .. } => *bounds = bounds.translate(by),
        Item::Looks { looks, .. } => Arc::make_mut(looks).iter_mut().for_each(|item| translate(item, by)),
        Item::Colored { colored, .. } => translate(&mut Arc::make_mut(colored).item, by),
        Item::Shown { items, .. } => Arc::make_mut(items).iter_mut().for_each(|item| translate(item, by)),
        Item::Slot(_) | Item::PopClip | Item::PopOpacity => {}
    }
}

/// Every colour `item` paints passed through `map`; a text without a colour of its own keeps the layout's.
pub(crate) fn map_colors(item: &mut Item, map: impl Fn(Rgba) -> Rgba) {
    map_each(item, &map);
}

fn map_each(item: &mut Item, map: &dyn Fn(Rgba) -> Rgba) {
    let line = |s: &mut Option<Stroke>| {
        if let Some(s) = s {
            s.color = map(s.color);
        }
    };
    match item {
        Item::Rect { fill, stroke, .. } | Item::Circle { fill, stroke, .. } => {
            *fill = map(*fill);
            line(stroke);
        }
        Item::Line { stroke, .. } => stroke.color = map(stroke.color),
        Item::Path { fill, stroke, .. } => {
            if let Some(fill) = fill {
                fill.color = map(fill.color);
            }
            line(stroke);
        }
        Item::Mesh(mesh) => Arc::make_mut(mesh).vertices.iter_mut().for_each(|v| v.color = map(v.color)),
        Item::Shadow { color, .. } | Item::ImageMask { color, .. } => *color = map(*color),
        Item::Image { tint, .. } => *tint = map(*tint),
        Item::VGradient { top, bottom, .. } => {
            *top = map(*top);
            *bottom = map(*bottom);
        }
        Item::Text { color, highlight, .. } => {
            if let Some(color) = color {
                *color = map(*color);
            }
            if let Some(highlight) = highlight {
                highlight.fill = map(highlight.fill);
            }
        }
        Item::Looks { looks, .. } => Arc::make_mut(looks).iter_mut().for_each(|item| map_each(item, map)),
        Item::Colored { colored, .. } => {
            let colored = Arc::make_mut(colored);
            map_each(&mut colored.item, map);
            colored.values.iter_mut().for_each(|value| *value = map(*value));
        }
        Item::Shown { items, .. } => Arc::make_mut(items).iter_mut().for_each(|item| map_each(item, map)),
        Item::Surface { .. } | Item::Slot(_) | Item::PushClip(_) | Item::PopClip | Item::PushOpacity { .. } | Item::PopOpacity => {}
    }
}

/// `color` at `share` of its opacity, rounded as egui's painter fades a colour (premultiplied, per channel).
pub(crate) fn fade(color: Rgba, share: f32) -> Rgba {
    let [r, g, b, a] = color.0;
    rgba(Color32::from_rgba_unmultiplied(r, g, b, a).gamma_multiply(share))
}

/// `item` with its fill in `fill` and its stroke in `stroke` (contract-rt 8): one `Item::Colored` that the node's paint
/// resolves for the look shown when one of them differs between looks, its values from the recording's value table;
/// `item` itself otherwise. `item` carries the colours shown now (`StyleColor::at_now`), and its geometry is the same
/// in every look. Colours of two owners record the look shown now and become build reads, as `shared_looks` notes.
pub(crate) fn colored(item: Item, fill: Option<crate::style::StyleColor>, stroke: Option<crate::style::StyleColor>) -> Item {
    let Some(of) = crate::style::shared_looks([fill, stroke].into_iter().flatten()) else {
        return item;
    };
    let mut values = smallvec::SmallVec::new();
    for i in 0..of.count() {
        let at = Some(of.at(i));
        values.extend(fill.map(|color| rgba(color.in_look(at))));
        values.extend(stroke.map(|color| rgba(color.in_look(at))));
    }
    let colored = craft_ui_rt::Colored { item, fill: fill.is_some(), stroke: stroke.is_some(), values };
    Item::Colored { of: of.of, facts: of.facts, colored: Arc::new(colored) }
}

/// The items `emit` gives in each look of `of` (each combination of its paint facts in each pointer look: rest,
/// hover, press), joined item by item into `Item::Looks` of `of` (contract-rt 8), when given (a colour it draws with
/// differs between looks); once, with `None`, otherwise. `same(a, b)` says looks `a` and `b` draw in the same colours:
/// a look the same as an earlier one gives that one's items and `emit` does not run for it. When the looks give items
/// of other kinds or numbers, the items it gives with `None`, which reads the look shown now through
/// `StyleColor::egui`, so the node reruns when what the colours vary by flips.
pub(crate) fn by_look(
    of: Option<crate::style::LooksOf>,
    same: impl Fn(crate::style::LookAt, crate::style::LookAt) -> bool,
    mut emit: impl FnMut(Option<crate::style::LookAt>, &mut Vec<Item>),
) -> Vec<Item> {
    let mut out = Vec::new();
    let Some(of) = of else {
        emit(None, &mut out);
        return out;
    };
    // Every look's items lie in one buffer, look `l` at `ranges[l]`.
    let mut flat = Vec::new();
    let mut ranges: smallvec::SmallVec<[(usize, usize); 48]> = smallvec::SmallVec::new();
    for i in 0..of.count() {
        let at = of.at(i);
        match (0..i).find(|&j| same(of.at(j), at)) {
            Some(j) => ranges.push(ranges[j]),
            None => {
                let start = flat.len();
                emit(Some(at), &mut flat);
                ranges.push((start, flat.len()));
            }
        }
    }
    match join_looks(of, &flat, &ranges) {
        Some(joined) => joined,
        None => {
            emit(None, &mut out);
            out
        }
    }
}

/// The looks' items (look `l`'s at `ranges[l]` in `flat`) joined item by item into `Item::Looks` of `of` where their
/// colours differ, each keyed by only the facts its items differ by; `None` when the looks hold items of other kinds or
/// numbers.
fn join_looks(of: crate::style::LooksOf, flat: &[Item], ranges: &[(usize, usize)]) -> Option<Vec<Item>> {
    let kind = std::mem::discriminant::<Item>;
    let (start, end) = ranges[0];
    let first = &flat[start..end];
    let matched = ranges.iter().all(|&(s, e)| e - s == first.len() && flat[s..e].iter().zip(first).all(|(a, b)| kind(a) == kind(b)));
    if !matched {
        return None;
    }
    let item = |look: usize, j: usize| &flat[ranges[look].0 + j];
    let joined = (0..first.len())
        .map(|j| {
            if (1..ranges.len()).all(|l| ranges[l] == ranges[0] || item(l, j).same_colors(&first[j])) {
                return first[j].clone();
            }
            let facts = varied_facts(of, |a, b| ranges[a] == ranges[b] || item(a, j).same_colors(item(b, j)));
            let kept = crate::style::LooksOf { of: of.of, facts };
            let looks: Arc<[Item]> = (0..kept.count()).map(|i| item(of.index_of(kept.at(i)), j).clone()).collect();
            Item::Looks { of: of.of, facts, looks }
        })
        .collect();
    Some(joined)
}

/// The facts of `of` that some look differs by, with `same(a, b)` whether looks `a` and `b` of `of` show the same.
pub(crate) fn varied_facts(of: crate::style::LooksOf, same: impl Fn(usize, usize) -> bool) -> u8 {
    let mut facts = 0;
    for bit in 0..8 {
        let flip = 1u8 << bit;
        if of.facts & flip == 0 {
            continue;
        }
        let differs = (0..of.count()).any(|i| {
            let at = of.at(i);
            at.facts & flip == 0 && !same(i, of.index_of(crate::style::LookAt { facts: at.facts | flip, ..at }))
        });
        if differs {
            facts |= flip;
        }
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A draw whose colour varies only by pointer look, kept over two paint facts (12 looks): each pointer look is
    /// recorded once, and the item that varies is one `Item::Looks` keyed by no fact; the item that does not, one item.
    #[test]
    fn a_look_the_same_as_an_earlier_one_records_nothing_again() {
        let of = crate::style::LooksOf { of: craft_ui_rt::LookOf::Node, facts: 0b101 };
        let colors = [Color32::RED, Color32::GREEN, Color32::BLUE];
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::splat(8.0));
        let mut emits = 0;
        let joined = by_look(
            Some(of),
            |a, b| a.look == b.look,
            |at, out| {
                emits += 1;
                let look = at.map_or(0, |at| at.look);
                out.push(rect_filled(area, CornerRadius::ZERO, colors[look]));
                out.push(rect_filled(area, CornerRadius::ZERO, Color32::WHITE));
            },
        );
        assert_eq!(emits, 3, "one recording per pointer look, none per fact combination");
        assert_eq!(joined.len(), 2);
        match &joined[0] {
            Item::Looks { facts, looks, .. } => assert_eq!((*facts, looks.len()), (0, 3), "keyed by no fact: {looks:?}"),
            other => panic!("the varying item is one Looks: {other:?}"),
        }
        assert!(matches!(joined[1], Item::Rect { .. }), "the item the looks share is recorded once: {:?}", joined[1]);
    }

    /// A colour that differs by `k` paint facts and by pointer look records one item whatever `k`: one geometry with its
    /// colour per look (`Item::Colored`), no `Item::Looks`, and each look resolves to its own value.
    #[test]
    fn a_colour_keyed_by_facts_records_one_geometry_whatever_the_facts() {
        use crate::primitives::{StateLayer, StateLayerKind};
        use crate::style::StyleColor;
        use craft_theme::Mix as _;
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::splat(8.0));
        for k in 1..=3u8 {
            let facts = (1u8 << k) - 1;
            let of = crate::style::LooksOf { of: craft_ui_rt::LookOf::Node, facts };
            let value = |i: usize| Color32::from_rgb(10 + i as u8 * 7, 0, 0);
            {
                let looks: Vec<StyleColor> = (0..of.count()).map(|i| StyleColor::new(value(i))).collect();
                let (color, _) = StyleColor::by_look(&looks, facts, 0, None);
                for kind in [StateLayerKind::Fill, StateLayerKind::Outline] {
                    let items = StateLayer::items(kind, color, area, CornerRadius::ZERO, 1.0);
                    assert_eq!(items.len(), 1, "k={k}: one item");
                    let Item::Colored { facts: keyed, colored, .. } = &items[0] else { panic!("k={k}: one Colored item: {items:?}") };
                    assert_eq!((*keyed, colored.values.len()), (facts, of.count()), "k={k}: one value per look, one geometry");
                    let list = craft_ui_rt::DisplayList { items };
                    for i in 0..of.count() {
                        let at = of.at(i);
                        let look = [craft_ui_rt::Look::Rest, craft_ui_rt::Look::Hover, craft_ui_rt::Look::Press][at.look];
                        let shown = list.at(craft_ui_rt::Pointed { facts: at.facts, ..craft_ui_rt::Pointed::node(look) });
                        let painted = match &shown.items[..] {
                            [Item::Rect { fill, stroke: None, .. }] => *fill,
                            [Item::Rect { stroke: Some(stroke), .. }] => stroke.color,
                            other => panic!("k={k}: a plain rect in look {i}: {other:?}"),
                        };
                        assert_eq!(painted, rgba(value(i)), "k={k}: look {i} paints its own value");
                    }
                }
            }
        }
    }
}
