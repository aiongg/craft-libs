//! The renderer-neutral display list. Coordinates are logical points in the node's own space; the
//! frame tree supplies each node's offset, clip and opacity.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use craft_theme::Rgba;
use emath::{Pos2, Rect, Vec2};
use kurbo::{BezPath, Shape};

use crate::geom::{CornerRadii, RectU, SizeU};
use crate::text::TextHandle;

/// Where a stroke sits relative to the shape's edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StrokeAlign {
    #[default]
    Inside,
    Middle,
    Outside,
}

/// A dash pattern along a stroke, in logical points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dash {
    pub on: f32,
    pub off: f32,
    /// How far into the pattern the stroke starts.
    pub offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Rgba,
    pub align: StrokeAlign,
    /// Solid when `None`.
    pub dash: Option<Dash>,
}

impl Stroke {
    pub const fn new(width: f32, color: Rgba) -> Stroke {
        Stroke { width, color, align: StrokeAlign::Inside, dash: None }
    }

    pub const fn aligned(mut self, align: StrokeAlign) -> Stroke {
        self.align = align;
        self
    }

    pub const fn dashed(mut self, dash: Dash) -> Stroke {
        self.dash = Some(dash);
        self
    }

    /// How far the stroke reaches outside the shape's edge.
    fn outset(&self) -> f32 {
        match self.align {
            StrokeAlign::Inside => 0.0,
            StrokeAlign::Middle => self.width / 2.0,
            StrokeAlign::Outside => self.width,
        }
    }
}

/// How a path's inside is decided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// A path fill. `convex` promises the path is one convex contour, which lets a backend whose
/// tessellator fills only convex shapes (epaint) take its fast path; a concave or multi-contour
/// path must leave it false.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub color: Rgba,
    pub rule: FillRule,
    pub convex: bool,
}

impl Fill {
    /// Any shape, filled by the non-zero rule.
    pub const fn new(color: Rgba) -> Fill {
        Fill { color, rule: FillRule::NonZero, convex: false }
    }

    pub const fn convex(color: Rgba) -> Fill {
        Fill { color, rule: FillRule::NonZero, convex: true }
    }
}

/// An image the app registered in the [`ImageStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageKey(pub u64);

/// A surface the app draws itself (a document canvas): the renderer asks the producer registered
/// for the key to draw it inside the item's rect. Registration is the renderer's API, since what a
/// producer gets (a wgpu pass, CPU tiles) depends on the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceKey(pub u64);

/// One vertex of a [`Mesh`]: position in the node's space, texture coordinate (normalised; any
/// value when the mesh has no texture) and a straight-alpha sRGB colour that multiplies the
/// texture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub pos: Pos2,
    pub uv: Pos2,
    pub color: Rgba,
}

/// Triangles with vertex colours: colour wheels, ramps, anything the other items can't say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    /// Three per triangle.
    pub indices: Vec<u32>,
    pub texture: Option<ImageKey>,
}

impl Mesh {
    /// An empty mesh sampling `texture`.
    pub fn with_texture(texture: ImageKey) -> Mesh {
        Mesh { texture: Some(texture), ..Mesh::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty() || self.vertices.is_empty()
    }

    /// Adds an untextured vertex of `color`.
    pub fn colored_vertex(&mut self, pos: Pos2, color: Rgba) {
        self.vertices.push(Vertex { pos, uv: Pos2::ZERO, color });
    }

    pub fn add_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend([a, b, c]);
    }

    /// Adds `rect` filled with `color` as two triangles.
    pub fn add_colored_rect(&mut self, rect: Rect, color: Rgba) {
        let base = self.vertices.len() as u32;
        for p in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()] {
            self.colored_vertex(p, color);
        }
        self.add_triangle(base, base + 1, base + 2);
        self.add_triangle(base, base + 2, base + 3);
    }

    /// Adds `other`'s triangles (its texture must be this mesh's).
    pub fn append(&mut self, other: Mesh) {
        let base = self.vertices.len() as u32;
        self.vertices.extend(other.vertices);
        self.indices.extend(other.indices.into_iter().map(|i| base + i));
    }

    pub fn bounds(&self) -> Option<Rect> {
        let mut it = self.vertices.iter();
        let first = it.next()?;
        Some(it.fold(Rect::from_min_max(first.pos, first.pos), |r, v| r.union(Rect::from_min_max(v.pos, v.pos))))
    }
}

/// A clip: a rect with optional rounded corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub rect: Rect,
    pub radii: CornerRadii,
}

impl From<Rect> for Clip {
    fn from(rect: Rect) -> Clip {
        Clip { rect, radii: CornerRadii::ZERO }
    }
}

#[derive(Clone, Debug)]
pub enum Item {
    /// A rectangle with optional rounded corners; a fully transparent fill draws no fill.
    Rect {
        rect: Rect,
        radii: CornerRadii,
        fill: Rgba,
        stroke: Option<Stroke>,
    },
    Circle {
        center: Pos2,
        radius: f32,
        fill: Rgba,
        stroke: Option<Stroke>,
    },
    Line {
        from: Pos2,
        to: Pos2,
        stroke: Stroke,
    },
    /// kurbo's path, in the node's space (f64, as kurbo has it).
    Path {
        path: Arc<BezPath>,
        fill: Option<Fill>,
        stroke: Option<Stroke>,
    },
    Mesh(Arc<Mesh>),
    /// A soft shadow of a rounded rect: `rect` moved by `offset`, grown by `spread`, blurred over
    /// `blur` (the Gaussian's extent, as CSS box-shadow's blur radius).
    Shadow {
        rect: Rect,
        radii: CornerRadii,
        offset: Vec2,
        blur: f32,
        spread: f32,
        color: Rgba,
    },
    /// `uv` is the normalised source rect; `tint` multiplies the image.
    Image {
        key: ImageKey,
        rect: Rect,
        uv: Rect,
        tint: Rgba,
    },
    /// `color` painted through the image's alpha (an icon mask in any colour).
    ImageMask {
        key: ImageKey,
        rect: Rect,
        uv: Rect,
        color: Rgba,
    },
    /// A vertical linear gradient over `rect`, from `top` at its top edge to `bottom` at its
    /// bottom edge, interpolated in premultiplied sRGB.
    VGradient {
        rect: Rect,
        top: Rgba,
        bottom: Rgba,
    },
    /// A laid-out text at `origin` (the layout's top left), `size` its layout size. `color`
    /// replaces the layout's colour; `highlight` fills a range of it behind its glyphs. `angle`
    /// turns the text about `origin`, in radians, clockwise on screen (0 for level text).
    Text {
        layout: TextHandle,
        origin: Pos2,
        size: Vec2,
        color: Option<Rgba>,
        highlight: Option<TextHighlight>,
        angle: f32,
    },
    /// The app-drawn surface `key` inside `rect`.
    Surface {
        key: SurfaceKey,
        rect: Rect,
    },
    /// A place in the list for items filled later by code with no painter ([`crate::BuildCx::fill_slot`]): the
    /// node keeps slot `key`'s items beside its display lists and paints them here. ui-rt puts them in place
    /// before a list reaches a renderer, so renderers never see a slot.
    Slot(u64),
    /// One item in each look of the node or of one of its parts (`of`): each combination of the node's paint facts
    /// `facts` (a bit per fact) times each pointer look ([`Look`]: rest, hover, press, in that order), the same item
    /// with the colours of that look. The item for combination `c` (bit j of `c` is the j-th fact of `facts`) and
    /// pointer look `l` is `looks[3 * c + l]`. The node's paint resolves it from its interaction cells and its paint
    /// facts ([`DisplayList::at`], [`crate::PaintCx::extend_at`]), so a hover, a press or a fact's flip repaints the
    /// node and runs nothing. Renderers never see one.
    Looks {
        of: LookOf,
        facts: u8,
        looks: Arc<[Item]>,
    },
    /// One item whose colours differ between the looks of the node or of one of its parts (`of`) and whose geometry
    /// does not: the item once, with its fill and stroke colours per look, indexed as [`Item::Looks`]' entries over the
    /// paint facts `facts`. The node's paint resolves it as it resolves [`Item::Looks`]. Renderers never see one.
    Colored {
        of: LookOf,
        facts: u8,
        colored: Arc<Colored>,
    },
    /// Items shown only in the looks of the node or of one of its parts (`of`) that `shown` marks, a bit per look
    /// indexed as [`Item::Looks`]' entries over the paint facts `facts`: a part that exists in one interaction state (a
    /// trailing button shown while its row is hovered) or under one fact (the mark on the active layer's row). The
    /// node's paint resolves it as it resolves [`Item::Looks`], so the part appears and goes with no run. Renderers
    /// never see one.
    Shown {
        of: LookOf,
        facts: u8,
        shown: u128,
        items: Arc<[Item]>,
    },
    PushClip(Clip),
    PopClip,
    /// Items up to the matching [`Item::PopOpacity`] composite as one group at `opacity`. Nothing
    /// in the group paints outside `bounds`, so a backend may composite it through a layer of
    /// that size.
    PushOpacity {
        opacity: f32,
        bounds: Rect,
    },
    PopOpacity,
}

/// The item of an [`Item::Colored`] and the colours it takes in each look.
#[derive(Clone, Debug)]
pub struct Colored {
    /// The item; the colours that follow the looks are set from `values` for the look shown.
    pub item: Item,
    /// Whether the item's fill follows the looks: a shape's fill, a text's, a mask's or a shadow's colour, an image's
    /// tint.
    pub fill: bool,
    /// Whether the item's stroke follows the looks: a shape's stroke, a line.
    pub stroke: bool,
    /// Per look, the fill's value then the stroke's, for those that follow the looks.
    pub values: smallvec::SmallVec<[Rgba; 12]>,
}

impl Colored {
    fn per_look(&self) -> usize {
        usize::from(self.fill) + usize::from(self.stroke)
    }

    fn values_of(&self, look: usize) -> &[Rgba] {
        let n = self.per_look();
        &self.values[look * n..look * n + n]
    }

    /// The item in look `look`.
    pub fn in_look(&self, look: usize) -> Item {
        let values = self.values_of(look);
        let mut item = self.item.clone();
        item.set_colors(self.fill.then(|| values[0]), self.stroke.then(|| values[values.len() - 1]));
        item
    }
}

/// A filled range of a text (a selection), painted with the text: line by line, each line's full
/// height, where the renderer puts the glyphs, so a renderer that snaps text to pixels snaps the
/// fill with it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextHighlight {
    /// Byte range into the layout's text.
    pub range: Range<usize>,
    pub fill: Rgba,
}

/// Room around every item's geometry for anti-aliasing, in logical points.
const AA_MARGIN: f32 = 1.0;

/// Room around a text's layout box for glyphs that reach past it, as a share of its height.
const GLYPH_OVERHANG: f32 = 0.25;

/// How far a shadow's blur reaches past its grown rect, as a multiple of `blur`; a Gaussian with
/// sigma `blur / 2` is below 1/255 there.
const SHADOW_REACH: f32 = 1.5;

fn kurbo_rect(r: kurbo::Rect) -> Rect {
    Rect::from_min_max(emath::pos2(r.x0 as f32, r.y0 as f32), emath::pos2(r.x1 as f32, r.y1 as f32))
}

impl Item {
    /// What the item can paint, in local coordinates: geometry, stroke and anti-aliasing. Clips
    /// inside the list are not applied, so the bounds may be larger than the pixels drawn.
    pub fn ink(&self) -> Option<Rect> {
        let outset = |s: &Option<Stroke>| s.map_or(0.0, |s| s.outset());
        let r = match self {
            Item::Rect { rect, stroke, .. } => rect.expand(outset(stroke)),
            Item::Circle { center, radius, stroke, .. } => {
                let r = radius + outset(stroke);
                Rect::from_center_size(*center, Vec2::splat(r * 2.0))
            }
            Item::Line { from, to, stroke } => Rect::from_two_pos(*from, *to).expand(stroke.width),
            Item::Path { path, stroke, .. } => kurbo_rect(path.bounding_box()).expand(stroke.map_or(0.0, |s| s.width)),
            Item::Mesh(mesh) => mesh.bounds()?,
            Item::Shadow { rect, offset, blur, spread, .. } => rect.translate(*offset).expand(spread.max(0.0) + blur * SHADOW_REACH),
            Item::Image { rect, .. } | Item::ImageMask { rect, .. } | Item::VGradient { rect, .. } | Item::Surface { rect, .. } => *rect,
            Item::Text { origin, size, angle, .. } => {
                let reach = size.y * GLYPH_OVERHANG;
                if *angle == 0.0 {
                    Rect::from_min_size(*origin, *size).expand(reach)
                } else {
                    // The turned box's corners, about the origin.
                    let rot = emath::Rot2::from_angle(*angle);
                    let corners = [Vec2::ZERO, Vec2::new(size.x, 0.0), *size, Vec2::new(0.0, size.y)].map(|c| *origin + rot * c);
                    Rect::from_points(&corners).expand(reach)
                }
            }
            Item::Looks { looks, .. } => return looks.iter().filter_map(Item::ink).reduce(|a, b| a.union(b)),
            Item::Colored { colored, .. } => return colored.item.ink(),
            Item::Shown { items, .. } => return items.iter().filter_map(Item::ink).reduce(|a, b| a.union(b)),
            Item::Slot(_) | Item::PushClip(_) | Item::PopClip | Item::PushOpacity { .. } | Item::PopOpacity => return None,
        };
        // Rects built from flipped corners are normalised before the margin goes on.
        Some(Rect::from_two_pos(r.min, r.max).expand(AA_MARGIN))
    }

    /// The image or surface the item shows, with its rect: updates to it damage the item.
    pub fn media(&self) -> Option<(Media, Rect)> {
        match self {
            Item::Image { key, rect, .. } | Item::ImageMask { key, rect, .. } => Some((Media::Image(*key), *rect)),
            Item::Mesh(mesh) => Some((Media::Image(mesh.texture?), mesh.bounds()?)),
            Item::Surface { key, rect } => Some((Media::Surface(*key), *rect)),
            Item::Looks { looks, .. } => looks[0].media(),
            Item::Colored { colored, .. } => colored.item.media(),
            _ => None,
        }
    }
}

/// Content a display list names by key, which changes without the list being re-recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Media {
    Image(ImageKey),
    Surface(SurfaceKey),
}

#[derive(Clone, Debug, Default)]
pub struct DisplayList {
    pub items: Vec<Item>,
}

impl DisplayList {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// `self` as a kept list: every empty list is one shared allocation, so a node that paints nothing in a part (most
    /// overlays, a view's content) allocates nothing for it.
    pub fn into_shared(self) -> Arc<DisplayList> {
        thread_local! {
            static EMPTY: Arc<DisplayList> = Arc::new(DisplayList::default());
        }
        if self.items.is_empty() { EMPTY.with(Arc::clone) } else { Arc::new(self) }
    }

    /// The union of the items' [`Item::ink`]; `None` when nothing paints.
    pub fn ink(&self) -> Option<Rect> {
        self.items.iter().filter_map(Item::ink).reduce(|a, b| a.union(b))
    }

    /// The facts the list's [`Item::Looks`] and [`Item::Shown`] vary by: hover when an item's hover look differs from
    /// its rest look in some combination of its paint facts, press when its press look differs from its hover look,
    /// each for the node or for its parts, and the paint facts they are keyed by.
    pub fn varies(&self) -> Varies {
        let mut varies = Varies::default();
        for item in &self.items {
            let (of, facts, (hover, press)) = match item {
                Item::Looks { of, facts, looks } => (of, *facts, look_varies(*facts, |a, b| looks[a].same_colors(&looks[b]))),
                Item::Colored { of, facts, colored } => (of, *facts, look_varies(*facts, |a, b| colored.values_of(a) == colored.values_of(b))),
                Item::Shown { of, facts, shown, .. } => (of, *facts, look_varies(*facts, |a, b| (shown >> a & 1) == (shown >> b & 1))),
                _ => continue,
            };
            varies.facts |= facts;
            match of {
                LookOf::Node => {
                    varies.hover |= hover;
                    varies.press |= press;
                }
                LookOf::Part(_) => {
                    varies.part_hover |= hover;
                    varies.part_press |= press;
                }
            }
        }
        varies
    }

    /// The list for the pointer facts `at`: each [`Item::Looks`] replaced by its item for the look it follows, each
    /// [`Item::Shown`] by its items where that look shows them.
    pub fn at(&self, at: Pointed) -> DisplayList {
        let mut items = Vec::with_capacity(self.items.len());
        for item in &self.items {
            item.resolve_into(at, &mut items);
        }
        DisplayList { items }
    }
}

impl Item {
    /// Appends what the item shows for the pointer facts `at` to `out`: an [`Item::Looks`]'s item for the look it
    /// follows, an [`Item::Shown`]'s items where that look shows them, any other item itself.
    pub fn resolve_into(&self, at: Pointed, out: &mut Vec<Item>) {
        match self {
            Item::Looks { of, facts, looks } => looks[at.index(*of, *facts)].resolve_into(at, out),
            Item::Colored { of, facts, colored } => out.push(colored.in_look(at.index(*of, *facts))),
            Item::Shown { of, facts, shown, items } => {
                if shown >> at.index(*of, *facts) & 1 == 1 {
                    items.iter().for_each(|item| item.resolve_into(at, out));
                }
            }
            item => out.push(item.clone()),
        }
    }

    /// Whether the two items paint with the same colours, in order (the looks of an [`Item::Looks`] differ only there).
    pub fn same_colors(&self, other: &Item) -> bool {
        let mut a: smallvec::SmallVec<[Rgba; 4]> = smallvec::SmallVec::new();
        self.each_color(&mut |c| a.push(c));
        let mut at = 0;
        let mut same = true;
        other.each_color(&mut |c| {
            same &= a.get(at) == Some(&c);
            at += 1;
        });
        same && at == a.len()
    }

    fn each_color(&self, f: &mut impl FnMut(Rgba)) {
        let line = |s: &Option<Stroke>, f: &mut dyn FnMut(Rgba)| {
            if let Some(s) = s {
                f(s.color);
            }
        };
        match self {
            Item::Rect { fill, stroke, .. } | Item::Circle { fill, stroke, .. } => {
                f(*fill);
                line(stroke, f);
            }
            Item::Line { stroke, .. } => f(stroke.color),
            Item::Path { fill, stroke, .. } => {
                if let Some(fill) = fill {
                    f(fill.color);
                }
                line(stroke, f);
            }
            Item::Mesh(mesh) => mesh.vertices.iter().for_each(|v| f(v.color)),
            Item::Shadow { color, .. } | Item::ImageMask { color, .. } => f(*color),
            Item::Image { tint, .. } => f(*tint),
            Item::VGradient { top, bottom, .. } => {
                f(*top);
                f(*bottom);
            }
            Item::Text { color, highlight, .. } => {
                if let Some(color) = color {
                    f(*color);
                }
                if let Some(highlight) = highlight {
                    f(highlight.fill);
                }
            }
            Item::Looks { looks, .. } => looks.iter().for_each(|item| item.each_color(f)),
            Item::Colored { colored, .. } => {
                colored.item.each_color(f);
                colored.values.iter().for_each(|c| f(*c));
            }
            Item::Shown { items, .. } => items.iter().for_each(|item| item.each_color(f)),
            Item::Surface { .. } | Item::Slot(_) | Item::PushClip(_) | Item::PopClip | Item::PushOpacity { .. } | Item::PopOpacity => {}
        }
    }
}

impl Item {
    /// Sets the item's fill colour (a shape's fill, a text's, a mask's or a shadow's colour, an image's tint) to `fill`
    /// and its stroke colour (a shape's stroke, a line) to `stroke`, where given and where the item has one.
    pub fn set_colors(&mut self, fill: Option<Rgba>, stroke: Option<Rgba>) {
        let line = |s: &mut Option<Stroke>| {
            if let (Some(s), Some(color)) = (s, stroke) {
                s.color = color;
            }
        };
        match self {
            Item::Rect { fill: f, stroke: s, .. } | Item::Circle { fill: f, stroke: s, .. } => {
                if let Some(fill) = fill {
                    *f = fill;
                }
                line(s);
            }
            Item::Line { stroke: s, .. } => {
                if let Some(color) = stroke {
                    s.color = color;
                }
            }
            Item::Path { fill: f, stroke: s, .. } => {
                if let (Some(f), Some(fill)) = (f, fill) {
                    f.color = fill;
                }
                line(s);
            }
            Item::Text { color, .. } => {
                if fill.is_some() {
                    *color = fill;
                }
            }
            Item::Shadow { color, .. } | Item::ImageMask { color, .. } => {
                if let Some(fill) = fill {
                    *color = fill;
                }
            }
            Item::Image { tint, .. } => {
                if let Some(fill) = fill {
                    *tint = fill;
                }
            }
            _ => {}
        }
    }
}

/// A node's pointer look: the index of an [`Item::Looks`] entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Look {
    #[default]
    Rest = 0,
    Hover = 1,
    Press = 2,
}

/// Whose pointer look an [`Item::Looks`] or [`Item::Shown`] follows: the node's own (its interaction cell's hover
/// and press), or the part of the node with this ui-rt part id (its hovered-part and pressed-part cells).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LookOf {
    Node,
    Part(u64),
}

/// Whether the pointer looks differ by hover and by press in some combination of the paint facts `facts`, with
/// `same(a, b)` whether looks `a` and `b` (indexed as [`Item::Looks`]' entries) show the same.
fn look_varies(facts: u8, same: impl Fn(usize, usize) -> bool) -> (bool, bool) {
    (0..1usize << facts.count_ones())
        .fold((false, false), |(hover, press), c| (hover || !same(3 * c, 3 * c + 1), press || !same(3 * c + 1, 3 * c + 2)))
}

/// The bits of `bits` at the set bits of `mask`, packed from bit 0: the combination of `mask`'s facts `bits` holds.
pub fn pack_facts(bits: u8, mask: u8) -> usize {
    let mut packed = 0;
    let mut at = 0;
    for bit in 0..8 {
        if mask >> bit & 1 == 1 {
            packed |= usize::from(bits >> bit & 1) << at;
            at += 1;
        }
    }
    packed
}

/// What a node's paint resolves its state-keyed items with ([`DisplayList::at`]): the node's own pointer look, the
/// part the pointer hovers, the part that holds the press, and the node's paint facts (bit i set while fact i holds),
/// which pick the list it shows. A fact the paint did not read is `None` or clear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pointed {
    pub node: Look,
    pub hovered: Option<u64>,
    pub pressed: Option<u64>,
    pub facts: u8,
}

impl Pointed {
    /// The node's look `node` with no part facts and no paint facts.
    pub fn node(node: Look) -> Self {
        Pointed { node, hovered: None, pressed: None, facts: 0 }
    }

    /// The entry of an [`Item::Looks`] of `of` over the paint facts `facts` that these facts show.
    pub fn index(&self, of: LookOf, facts: u8) -> usize {
        3 * pack_facts(self.facts, facts) + self.look_of(of) as usize
    }

    /// The look `of` follows: the node's, or the part's (press while it holds the press, hover while hovered).
    pub fn look_of(&self, of: LookOf) -> Look {
        match of {
            LookOf::Node => self.node,
            LookOf::Part(part) if self.pressed == Some(part) => Look::Press,
            LookOf::Part(part) if self.hovered == Some(part) => Look::Hover,
            LookOf::Part(_) => Look::Rest,
        }
    }
}

/// The pointer facts a display list's looks vary by ([`DisplayList::varies`]): the node's and its parts'.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Varies {
    pub hover: bool,
    pub press: bool,
    pub part_hover: bool,
    pub part_press: bool,
    /// The paint facts the looks are keyed by, a bit per fact.
    pub facts: u8,
}

impl Varies {
    /// Either list varies by the fact.
    pub fn or(self, other: Varies) -> Varies {
        Varies {
            hover: self.hover || other.hover,
            press: self.press || other.press,
            part_hover: self.part_hover || other.part_hover,
            part_press: self.part_press || other.part_press,
            facts: self.facts | other.facts,
        }
    }

    /// The list varies by any pointer fact.
    pub fn any(self) -> bool {
        self.hover || self.press || self.part_hover || self.part_press
    }
}

/// An sRGB image with straight alpha, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub size: SizeU,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    pub fn new(size: SizeU) -> RgbaImage {
        RgbaImage { size, pixels: vec![0; size.width as usize * size.height as usize * 4] }
    }

    /// Copies `src` (tightly packed rows of `rect`'s size) into `rect`. Returns false, changing
    /// nothing, when the rect is outside the image or the pixel count does not match.
    pub fn write(&mut self, rect: RectU, src: &[u8]) -> bool {
        let row = rect.width() as usize * 4;
        if rect.is_empty() || !rect.within(RectU::of_size(self.size)) || src.len() != row * rect.height() as usize {
            return false;
        }
        let stride = self.size.width as usize * 4;
        for (i, y) in (rect.y0..rect.y1).enumerate() {
            let at = y as usize * stride + rect.x0 as usize * 4;
            self.pixels[at..at + row].copy_from_slice(&src[i * row..(i + 1) * row]);
        }
        true
    }
}

/// How a renderer samples an image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Filter {
    #[default]
    Linear,
    /// Pixel art and zoomed-in document pixels.
    Nearest,
}

/// What a renderer samples outside the image's normalised `0..1` coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// The edge pixels.
    #[default]
    Clamp,
    /// The image again, tiled: a pattern (the transparency checkerboard) painted as one image.
    Repeat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ImageOptions {
    /// When the image is drawn larger than its pixels.
    pub magnify: Filter,
    /// When it is drawn smaller.
    pub minify: Filter,
    /// Build mipmaps (thumbnails drawn far below their size).
    pub mipmaps: bool,
    /// Outside the image's coordinates.
    pub wrap: Wrap,
}

/// One change to the [`ImageStore`] since the renderers last synced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageChange {
    /// New or replaced: upload the whole image with its options.
    Set(ImageKey),
    /// Pixels inside the rect changed: upload that part.
    Pixels(ImageKey, RectU),
    Removed(ImageKey),
}

#[derive(Clone)]
struct StoredImage {
    image: Arc<RgbaImage>,
    options: ImageOptions,
}

/// Images by key, shared by every window. Renderers apply [`ImageStore::changes`] once per frame
/// (`Renderer::sync_images`) and then draw the frame's windows.
///
/// A frame uploads at most [`ImageStore::upload_budget`] bytes of new images: an insert past it
/// waits, invisible to [`ImageStore::contains`], and enters the store in a later frame (the
/// runtime asks for that frame itself), so a burst of thumbnails never spikes one frame.
pub struct ImageStore {
    images: HashMap<ImageKey, StoredImage>,
    changes: Vec<ImageChange>,
    /// Keys whose pixels changed without a re-recorded display list: the runtime damages their
    /// draws.
    pub(crate) touched: Vec<ImageKey>,
    budget: usize,
    /// Bytes of whole images set since the renderers last synced.
    sent: usize,
    /// Inserts past this frame's budget, oldest first.
    waiting: Vec<(ImageKey, StoredImage)>,
}

/// The bytes of new images one frame uploads by default.
pub const UPLOAD_BUDGET: usize = 16 * 1024 * 1024;

impl Default for ImageStore {
    fn default() -> Self {
        ImageStore { images: HashMap::new(), changes: Vec::new(), touched: Vec::new(), budget: UPLOAD_BUDGET, sent: 0, waiting: Vec::new() }
    }
}

impl ImageStore {
    pub fn insert(&mut self, key: ImageKey, image: Arc<RgbaImage>) {
        self.insert_with(key, image, ImageOptions::default());
    }

    /// Stores `image` under `key` for the renderers to upload, in this frame when the frame's
    /// upload budget has room (the first image of a frame always does), else in the first frame
    /// that has room; a replaced image shows until then.
    pub fn insert_with(&mut self, key: ImageKey, image: Arc<RgbaImage>, options: ImageOptions) {
        let stored = StoredImage { image, options };
        if let Some(at) = self.waiting.iter().position(|(k, _)| *k == key) {
            self.waiting[at].1 = stored;
        } else if self.waiting.is_empty() && self.fits(stored.image.pixels.len()) {
            self.set(key, stored);
        } else {
            self.waiting.push((key, stored));
        }
    }

    fn set(&mut self, key: ImageKey, stored: StoredImage) {
        self.sent = self.sent.saturating_add(stored.image.pixels.len());
        self.images.insert(key, stored);
        self.changes.retain(|c| !matches!(c, ImageChange::Pixels(k, _) if *k == key));
        self.changes.push(ImageChange::Set(key));
        self.touched.push(key);
    }

    /// Whether `bytes` more fit this frame's budget; the first image of a frame always does.
    fn fits(&self, bytes: usize) -> bool {
        self.sent == 0 || self.sent.saturating_add(bytes) <= self.budget
    }

    /// Whether this frame takes more images: nothing waits and the frame has sent less than its
    /// budget. A component that makes pictures on the UI thread makes no more in a frame without
    /// room.
    pub fn has_room(&self) -> bool {
        self.waiting.is_empty() && self.sent < self.budget
    }

    /// The bytes of new images one frame uploads.
    pub fn upload_budget(&self) -> usize {
        self.budget
    }

    /// Sets the bytes of new images one frame uploads.
    pub fn set_upload_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }

    /// How many inserts wait for a later frame.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Writes `pixels` (tightly packed rows) into `rect` of image `key`; renderers upload that
    /// part only. Returns false when there is no such image or the rect does not fit.
    pub fn update(&mut self, key: ImageKey, rect: RectU, pixels: &[u8]) -> bool {
        if let Some((_, stored)) = self.waiting.iter_mut().find(|(k, _)| *k == key) {
            return Arc::make_mut(&mut stored.image).write(rect, pixels);
        }
        let Some(stored) = self.images.get_mut(&key) else {
            return false;
        };
        if !Arc::make_mut(&mut stored.image).write(rect, pixels) {
            return false;
        }
        let set = self.changes.contains(&ImageChange::Set(key));
        if !set {
            self.changes.push(ImageChange::Pixels(key, rect));
        }
        self.touched.push(key);
        true
    }

    pub fn set_options(&mut self, key: ImageKey, options: ImageOptions) {
        if let Some(stored) = self.images.get_mut(&key)
            && stored.options != options
        {
            stored.options = options;
            self.changes.push(ImageChange::Set(key));
            self.touched.push(key);
        }
    }

    pub fn remove(&mut self, key: ImageKey) {
        self.waiting.retain(|(k, _)| *k != key);
        if self.images.remove(&key).is_some() {
            self.changes.retain(|c| !matches!(c, ImageChange::Set(k) | ImageChange::Pixels(k, _) if *k == key));
            self.changes.push(ImageChange::Removed(key));
        }
    }

    pub fn contains(&self, key: ImageKey) -> bool {
        self.images.contains_key(&key)
    }

    pub fn get(&self, key: ImageKey) -> Option<&Arc<RgbaImage>> {
        self.images.get(&key).map(|s| &s.image)
    }

    pub fn options(&self, key: ImageKey) -> ImageOptions {
        self.images.get(&key).map(|s| s.options).unwrap_or_default()
    }

    pub fn iter(&self) -> impl Iterator<Item = (ImageKey, &Arc<RgbaImage>)> {
        self.images.iter().map(|(k, v)| (*k, &v.image))
    }

    /// Changes since the renderers last synced, in order.
    pub fn changes(&self) -> &[ImageChange] {
        &self.changes
    }

    /// Ends the frame's uploads: the next frame's budget starts, and the inserts that waited
    /// enter the store, oldest first, while it has room. Each one entered is touched, so the
    /// runtime runs a frame for it.
    pub(crate) fn clear_changes(&mut self) {
        self.changes.clear();
        self.sent = 0;
        let mut waiting = std::mem::take(&mut self.waiting).into_iter().peekable();
        while let Some((key, stored)) = waiting.next_if(|(_, stored)| self.fits(stored.image.pixels.len())) {
            self.set(key, stored);
        }
        self.waiting.extend(waiting);
    }
}
