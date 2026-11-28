//! Style parts: surface, text, icon and focus looks, the two colour types `Draw` accepts, and `ComponentStyle`.

use craft_behavior::Metrics;
use craft_i18n::Direction;
use craft_theme::{Mix, Stateful, TypeRole, Variant};
use craft_ui_rt::LookOf;
use egui::{Color32, CornerRadius, Stroke};

/// A colour a style builder picked from tokens. `Draw` accepts only this or `DataColor`. It has no
/// `From<Color32>`: the one constructor is `StyleCx::color`.
///
/// While a paint records, a colour resolved from a look that varies by pointer state or by the node's paint facts keeps
/// its value in each look (each combination of the facts it depends on, in each pointer look of the component or of
/// the part whose state it was resolved in), and what `Draw` records with it is one item per look (`Item::Looks`),
/// which the node's paint resolves from its interaction cells and its facts (contract-rt 8). The values live in the
/// recording's value table, so a colour stays one small copyable value. Arithmetic through [`StyleColor::egui`] sees
/// only the look shown now, so the node then reruns when what it varies by flips.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleColor {
    color: Color32,
    looks: Option<LookPlace>,
}

/// Where a colour's values per look are: whose pointer looks they follow, the paint facts they are keyed by, and their
/// place in the recording's value table (`3 << facts.count_ones()` values from `at`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct LookPlace {
    of: LookOf,
    facts: u8,
    at: u32,
    recording: u32,
}

/// What the looks of the colours drawn together follow ([`shared_looks`], [`StyleColor::looks_of`]): whose pointer
/// looks, and the paint facts they are keyed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LooksOf {
    pub(crate) of: LookOf,
    pub(crate) facts: u8,
}

impl LooksOf {
    /// How many looks there are: each combination of the facts in each pointer look.
    pub(crate) fn count(self) -> usize {
        3 << self.facts.count_ones()
    }

    /// Look `i` of these looks: its pointer look and the fact bits its combination sets.
    pub(crate) fn at(self, i: usize) -> LookAt {
        let combo = i / 3;
        let (mut facts, mut j) = (0u8, 0);
        for bit in 0..8 {
            if self.facts >> bit & 1 == 1 {
                facts |= u8::from(combo >> j & 1 == 1) << bit;
                j += 1;
            }
        }
        LookAt { look: i % 3, facts }
    }
}

/// One look a paint records an item in: a pointer look (an index of rest, hover, press) and the paint fact bits set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LookAt {
    pub(crate) look: usize,
    pub(crate) facts: u8,
}

impl StyleColor {
    /// A theme colour, the same in every pointer look.
    #[doc(hidden)]
    pub const fn new(color: Color32) -> Self {
        StyleColor { color, looks: None }
    }

    /// The colour as egui paints it: a domain painter wraps it in `DataColor::new` for a document run, so it never holds
    /// a raw channel array. A colour kept per look gives the look shown now, and the paint recording it reruns when
    /// what it varies by flips.
    pub fn egui(self) -> Color32 {
        if let Some(place) = self.looks {
            let of = LooksOf { of: place.of, facts: place.facts };
            let (mut hover, mut press) = (false, false);
            for i in 0..of.count() {
                match i % 3 {
                    1 => hover |= self.value(i) != self.value(i - 1),
                    2 => press |= self.value(i) != self.value(i - 1),
                    _ => {}
                }
            }
            super::state::note_look_read(place.of, hover, press);
            // A colour is keyed only by facts its values differ by ([`StyleColor::kept`]).
            super::state::note_fact_read(place.facts);
        }
        self.color
    }

    /// The colour in the look shown now, without reading the pointer state: for code that hands the looks on.
    pub(crate) fn at_now(self) -> Color32 {
        self.color
    }

    /// Whether the colour paints in some look (has any opacity there), without reading the pointer state.
    pub(crate) fn shows(self) -> bool {
        match self.looks_of() {
            None => self.color.a() > 0,
            Some(of) => (0..of.count()).any(|i| self.value(i).a() > 0),
        }
    }

    /// Whose pointer looks the colour differs between and the paint facts it is keyed by, if it differs.
    pub(crate) fn looks_of(self) -> Option<LooksOf> {
        self.looks.map(|place| LooksOf { of: place.of, facts: place.facts })
    }

    /// The colour in look `at` (any facts besides its own are passed over), or with `None` as [`StyleColor::egui`] gives
    /// it: the code recording items per look ([`crate::primitives::items::by_look`]) passes each look.
    pub(crate) fn in_look(self, at: Option<LookAt>) -> Color32 {
        match (at, self.looks) {
            (None, _) => self.egui(),
            (Some(_), None) => self.color,
            (Some(at), Some(place)) => self.value(LooksOf { of: place.of, facts: place.facts }.index_of(at)),
        }
    }

    /// The colour with `f` applied in each look.
    pub(crate) fn map(self, f: impl Fn(Color32) -> Color32) -> Self {
        let Some(place) = self.looks else { return StyleColor { color: f(self.color), looks: None } };
        let count = LooksOf { of: place.of, facts: place.facts }.count();
        let (at, recording) = super::state::push_look_values((0..count).map(|i| f(self.value(i))).collect::<Vec<_>>());
        StyleColor { color: f(self.color), looks: Some(LookPlace { at, recording, ..place }) }
    }

    /// The colour's value in look `i` of its looks; the colour shown now when it keeps none (or its recording ended).
    fn value(self, i: usize) -> Color32 {
        self.looks.and_then(|place| super::state::look_value(place.at, place.recording, i)).unwrap_or(self.color)
    }

    /// The colour `values` give (one per look of `of`, the look shown now at `now`), keyed by only the facts its values
    /// differ by; one plain colour when they are all the same.
    fn kept(values: &[Color32], of: LooksOf, now: usize) -> StyleColor {
        let color = values[now];
        if values.iter().all(|value| *value == color) {
            return StyleColor { color, looks: None };
        }
        // A fact no value differs by is left out of the keys.
        let mut facts = of.facts;
        for bit in 0..8 {
            let flip = 1u8 << bit;
            if of.facts & flip == 0 {
                continue;
            }
            let same = (0..of.count()).all(|i| {
                let at = of.at(i);
                at.facts & flip != 0 || values[i] == values[of.index_of(LookAt { facts: at.facts | flip, ..at })]
            });
            if same {
                facts &= !flip;
            }
        }
        let kept = LooksOf { of: of.of, facts };
        let (at, recording) = super::state::push_look_values((0..kept.count()).map(|i| values[of.index_of(kept.at(i))]).collect::<Vec<_>>());
        StyleColor { color, looks: Some(LookPlace { of: of.of, facts, at, recording }) }
    }
}

impl LooksOf {
    /// The index among these looks of look `at`; fact bits of `at` these looks are not keyed by are passed over.
    pub(crate) fn index_of(self, at: LookAt) -> usize {
        3 * craft_ui_rt::pack_facts(at.facts, self.facts) + at.look
    }
}

/// What the looks of several colours drawn together follow: `None` when none differs between looks, the one owner
/// they share with every fact any of them is keyed by, and otherwise `None` after noting the reads, so the items record
/// in the look shown now and the node reruns when what the colours vary by flips.
pub(crate) fn shared_looks(colors: impl IntoIterator<Item = StyleColor>) -> Option<LooksOf> {
    let looks: smallvec::SmallVec<[StyleColor; 4]> = colors.into_iter().filter(|color| color.looks.is_some()).collect();
    let of = looks.first()?.looks_of()?.of;
    if looks.iter().all(|color| color.looks_of().is_some_and(|looks| looks.of == of)) {
        let facts = looks.iter().filter_map(|color| color.looks_of()).fold(0, |facts, looks| facts | looks.facts);
        return Some(LooksOf { of, facts });
    }
    looks.iter().for_each(|color| {
        color.egui();
    });
    None
}

impl Mix for StyleColor {
    fn mix(self, to: StyleColor, t: f32) -> StyleColor {
        let color = self.color.mix(to.color, t);
        let of = match (self.looks_of(), to.looks_of()) {
            (None, None) => return StyleColor { color, looks: None },
            (Some(a), Some(b)) if a.of != b.of => {
                // Looks of two owners cannot be one value per look: the blend is the look shown now.
                self.egui();
                to.egui();
                return StyleColor { color, looks: None };
            }
            (Some(a), Some(b)) => LooksOf { of: a.of, facts: a.facts | b.facts },
            (Some(of), None) | (None, Some(of)) => of,
        };
        let values: Vec<Color32> = (0..of.count()).map(|i| self.in_look(Some(of.at(i))).mix(to.in_look(Some(of.at(i))), t)).collect();
        let (at, recording) = super::state::push_look_values(values);
        StyleColor { color, looks: Some(LookPlace { of: of.of, facts: of.facts, at, recording }) }
    }

    fn same(self, other: StyleColor) -> bool {
        self.color.same(other.color) && self.looks == other.looks
    }

    fn by_look(looks: &[StyleColor], facts: u8, now: usize, part: Option<u64>) -> (StyleColor, bool) {
        let values: Vec<Color32> = looks.iter().map(|look| look.color).collect();
        let of = LooksOf { of: part.map_or(LookOf::Node, LookOf::Part), facts };
        (StyleColor::kept(&values, of, now), true)
    }
}

impl crate::contract::MemoProps for StyleColor {
    fn key(&self, key: &mut crate::contract::MemoKey) {
        self.color.key(key);
        if let Some(place) = self.looks {
            place.facts.key(key);
            (0..LooksOf { of: place.of, facts: place.facts }.count()).for_each(|i| self.value(i).key(key));
            if let LookOf::Part(part) = place.of {
                part.key(key);
            }
        }
    }
}

/// A colour from data (a swatch, a layer label dot).
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps, crate::contract::PlainData)]
pub struct DataColor(
    #[doc(hidden)]
    #[plain_data(assume = "a colour is four bytes")]
    pub Color32,
);

impl DataColor {
    /// A data colour.
    pub const fn new(color: Color32) -> Self {
        DataColor(color)
    }
}

impl From<Color32> for DataColor {
    fn from(color: Color32) -> Self {
        DataColor(color)
    }
}

/// How a text field looks where it sits: one value picks its fill, its edge and its placeholder together, so they
/// cannot come apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum FieldLook {
    /// The field's own fill and edge, and the faint placeholder.
    #[default]
    Normal,
    /// A field in a bar (a title bar's search box): [`StyleCx::quiet_field`](crate::style::StyleCx::quiet_field)'s
    /// fill and edge, and the muted placeholder, which reads on the window background (`surface.background`) where
    /// the faint one does not.
    Quiet,
}

/// The surface a container or part sits on, which picks fill, edge, shadow and ink.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum SurfaceKind {
    /// The window behind everything.
    Background,
    /// A canvas pasteboard.
    Canvas,
    /// Bars, title bars and rails.
    Chrome,
    /// Docked panels.
    Panel,
    /// Raised controls and cards.
    Raised,
    /// A raised surface while pressed.
    Pressed,
    /// Sunken areas.
    Sunken,
    /// Text and value fields.
    Well,
    /// A knob that rides on a track.
    Knob,
    /// Popups and menus.
    Popup,
    /// Dialogs.
    Dialog,
    /// Floating windows and panels.
    Floating,
    /// The scrim behind a modal layer.
    Scrim,
    /// An outlined box without fill.
    Frame,
    /// The app's colour as a surface: the strong accent, square corners, no edge.
    Brand,
}

impl SurfaceKind {
    /// Every kind, in the order the gallery shows them.
    pub const ALL: [SurfaceKind; 15] = [
        SurfaceKind::Background,
        SurfaceKind::Canvas,
        SurfaceKind::Chrome,
        SurfaceKind::Panel,
        SurfaceKind::Raised,
        SurfaceKind::Pressed,
        SurfaceKind::Sunken,
        SurfaceKind::Well,
        SurfaceKind::Knob,
        SurfaceKind::Popup,
        SurfaceKind::Dialog,
        SurfaceKind::Floating,
        SurfaceKind::Scrim,
        SurfaceKind::Frame,
        SurfaceKind::Brand,
    ];

    /// The ink text and icons read on this surface.
    pub const fn ink(self) -> super::Ink {
        match self {
            SurfaceKind::Scrim | SurfaceKind::Brand => super::Ink::OnDark,
            _ => super::Ink::OnPanel,
        }
    }

    /// The surface content inside a box of kind `own` sits on: `own`, unless it paints no fill of its own (none, a
    /// frame, a scrim), where the content sits on `outer`.
    pub(crate) const fn under(own: Option<SurfaceKind>, outer: SurfaceKind) -> SurfaceKind {
        match own {
            None | Some(SurfaceKind::Frame | SurfaceKind::Scrim) => outer,
            Some(kind) => kind,
        }
    }
}

/// Which corners of a surface are rounded. `Start` and `End` mirror under right-to-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Corners {
    /// All four.
    #[default]
    All,
    /// The top two.
    Top,
    /// The two on the reading start side.
    Start,
    /// The two on the reading end side.
    End,
    /// None.
    None,
}

impl Corners {
    /// `radius` with the corners this value leaves square zeroed.
    pub fn apply(self, radius: CornerRadius, direction: Direction) -> CornerRadius {
        let left = (direction == Direction::Ltr) == (self == Corners::Start);
        match self {
            Corners::All => radius,
            Corners::None => CornerRadius::ZERO,
            Corners::Top => CornerRadius { sw: 0, se: 0, ..radius },
            Corners::Start | Corners::End if left => CornerRadius { ne: 0, se: 0, ..radius },
            Corners::Start | Corners::End => CornerRadius { nw: 0, sw: 0, ..radius },
        }
    }
}

/// A component's or part's surface.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SurfaceLook {
    /// The surface kind; `None` draws no surface (ghost buttons, list rows).
    pub kind: Option<SurfaceKind>,
    /// The kind while pressed; `None` keeps `kind`.
    pub kind_down: Option<SurfaceKind>,
    /// The kind while on (selected or checked, not mixed) and not pressed; `None` keeps `kind`.
    pub kind_on: Option<SurfaceKind>,
    /// The state fill, which replaces the kind's fill.
    pub fill: Stateful<StyleColor>,
    /// The state border.
    pub border: Option<Stateful<StyleColor>>,
    /// The border width.
    pub border_width: f32,
    /// A line of the border's width just inside the border, which a state can show beside the border's own colour.
    pub inner: Option<Stateful<StyleColor>>,
    /// The corner radius.
    pub radius: CornerRadius,
    /// Which corners are rounded.
    pub corners: Corners,
    /// The border replaces the kind's flat edge instead of drawing over it, so a state whose border is transparent
    /// shows no frame. A bevel stays.
    pub border_replaces_edge: bool,
}

impl SurfaceLook {
    /// A look with `fill` and no kind, border or radius.
    pub fn new(fill: Stateful<StyleColor>) -> Self {
        SurfaceLook {
            kind: None,
            kind_down: None,
            kind_on: None,
            fill,
            border: None,
            border_width: 0.0,
            inner: None,
            radius: CornerRadius::ZERO,
            corners: Corners::All,
            border_replaces_edge: false,
        }
    }

    /// The surface kind in `state`: `kind_down` while pressed, `kind_on` while on, else `kind`.
    pub fn kind_in(&self, state: &super::StateSet) -> Option<SurfaceKind> {
        use craft_theme::Flags;
        // Only a look with an on kind reads the on flags, so a row's selection fact stays a paint fact.
        let on = self.kind_on.is_some() && (state.has(Flags::SELECTED) || state.has(Flags::CHECKED)) && !state.has(Flags::MIXED);
        let kind = if on { self.kind_on.or(self.kind) } else { self.kind };
        if state.state == craft_theme::State::Pressed { self.kind_down.or(kind) } else { kind }
    }

    /// Sets the surface kind.
    pub fn kind(mut self, kind: SurfaceKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Sets the kind used while pressed.
    pub fn kind_down(mut self, kind: SurfaceKind) -> Self {
        self.kind_down = Some(kind);
        self
    }

    /// Sets the kind used while on.
    pub fn kind_on(mut self, kind: SurfaceKind) -> Self {
        self.kind_on = Some(kind);
        self
    }

    /// Sets the corner radius.
    pub fn radius(mut self, radius: CornerRadius) -> Self {
        self.radius = radius;
        self
    }

    /// Sets which corners are rounded.
    pub fn corners(mut self, corners: Corners) -> Self {
        self.corners = corners;
        self
    }

    /// The border replaces the kind's flat edge.
    pub fn border_replaces_edge(mut self) -> Self {
        self.border_replaces_edge = true;
        self
    }

    /// Sets the border colours and width.
    pub fn border(mut self, border: Stateful<StyleColor>, width: f32) -> Self {
        self.border = Some(border);
        self.border_width = width;
        self
    }
}

/// A component's text.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextLook {
    /// The type role.
    pub role: TypeRole,
    /// The text colour per state.
    pub color: Stateful<StyleColor>,
    /// The fill the text is painted on when that is not the component's surface fill.
    pub ground: Option<Stateful<StyleColor>>,
}

impl TextLook {
    /// A text look.
    pub fn new(role: TypeRole, color: Stateful<StyleColor>) -> Self {
        TextLook { role, color, ground: None }
    }

    /// Declares the fill the text is painted on, for a text that sits on a part's own fill.
    pub fn on(mut self, ground: Stateful<StyleColor>) -> Self {
        self.ground = Some(ground);
        self
    }
}

/// A component's icon.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct IconLook {
    /// The side of the icon box.
    pub side: f32,
    /// The icon colour per state.
    pub color: Stateful<StyleColor>,
    /// The fill the icon is painted on when that is not the component's surface fill.
    pub ground: Option<Stateful<StyleColor>>,
}

impl IconLook {
    /// An icon look.
    pub fn new(side: f32, color: Stateful<StyleColor>) -> Self {
        IconLook { side, color, ground: None }
    }

    /// Declares the fill the icon is painted on, for an icon that sits on a part's own fill.
    pub fn on(mut self, ground: Stateful<StyleColor>) -> Self {
        self.ground = Some(ground);
        self
    }
}

/// How a value track (`StyleCx::track`) colours its groove and the part a value fills: a slider's and a range
/// slider's. An app sets it once at its root (`RootEnv::values`); the default is the muted fill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TrackFill {
    /// `text.muted` on a `line.control_edge` groove.
    #[default]
    Muted,
    /// `accent.solid` on a `line.outline` groove: VectorCraft's.
    Accent,
}

/// A value track: a groove with the part a value fills over it, and the marks and ticks along it. A slider, a
/// range slider, a thumb row and a progress bar paint the same track.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackLook {
    /// The groove: the part the value does not fill.
    pub unfilled: Stateful<StyleColor>,
    /// The part of the groove the value fills.
    pub filled: Stateful<StyleColor>,
    /// The edge around the groove, for a track drawn as a bar.
    pub edge: Stateful<StyleColor>,
    /// The width of the edge.
    pub edge_width: f32,
    /// The thickness of the groove.
    pub thickness: f32,
    /// The thickness of the groove when a gradient ramp is its face.
    pub ramp: f32,
    /// The corner radius of the groove and its fill.
    pub radius: CornerRadius,
    /// The length of a mark or tick below the groove.
    pub mark_length: f32,
    /// The thickness of a mark or tick.
    pub mark_width: f32,
    /// The colour of marks and ticks.
    pub mark_color: Stateful<StyleColor>,
    /// How near a mark, along the track, a drag snaps to it.
    pub snap: f32,
}

impl TrackLook {
    /// The groove across the middle of `rect`.
    pub fn groove(&self, rect: craft_ui_rt::Rect) -> craft_ui_rt::Rect {
        craft_ui_rt::Rect::from_center_size(rect.center(), craft_ui_rt::Vec2::new(rect.width(), self.thickness))
    }
}

/// A component's focus ring.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct FocusLook {
    /// The ring stroke.
    pub stroke: Stroke,
    /// How far the ring sits outside the shape.
    pub offset: f32,
}

impl FocusLook {
    /// A focus look.
    pub const fn new(stroke: Stroke, offset: f32) -> Self {
        FocusLook { stroke, offset }
    }
}

/// What `#[derive(ComponentStyle)]` writes for a component's `Style` type.
pub trait ComponentStyle: Clone + PartialEq + Send + Sync + 'static {
    /// The variants the component accepts; the first is the default.
    const VARIANTS: &'static [Variant] = &[];

    /// The component's surface, if it has one.
    fn surface(&self) -> Option<&SurfaceLook> {
        None
    }

    /// The component's focus ring, if it shows one.
    fn focus(&self) -> Option<&FocusLook> {
        None
    }

    /// The component's text looks, in field order.
    fn texts(&self) -> Vec<&TextLook> {
        Vec::new()
    }

    /// The component's icon looks, in field order.
    fn icons(&self) -> Vec<&IconLook> {
        Vec::new()
    }

    /// The component's layout metrics.
    fn metrics(&self) -> Metrics;
}

/// The part of a `ComponentStyle` the pipeline reads, as a trait object: the pipeline is compiled once for every
/// component type, so it holds the style behind this view.
pub(crate) trait StyleView: Send + Sync {
    fn surface(&self) -> Option<&SurfaceLook>;
    fn focus(&self) -> Option<&FocusLook>;
    fn texts(&self) -> Vec<&TextLook>;
    fn metrics(&self) -> Metrics;
    fn as_any(&self) -> &dyn std::any::Any;
}

impl<S: ComponentStyle> StyleView for S {
    fn surface(&self) -> Option<&SurfaceLook> {
        ComponentStyle::surface(self)
    }

    fn focus(&self) -> Option<&FocusLook> {
        ComponentStyle::focus(self)
    }

    fn texts(&self) -> Vec<&TextLook> {
        ComponentStyle::texts(self)
    }

    fn metrics(&self) -> Metrics {
        ComponentStyle::metrics(self)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
