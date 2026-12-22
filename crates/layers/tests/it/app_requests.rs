//! Past requests about the Layers panel, written as an app writes them: with the row hook (`LayersPanel::row`) or with
//! the public pieces under `craft_layers::ui::experimental`, over a tree of the app's own. Each names its request.

use craft_behavior::{EditEvent, IconId, Mixed, SelectionChange};
use craft_keymap::Mods;
use craft_layers::ui::experimental::{EYE_COLUMN, LayerControl, LayerListMemory, LayerParts, LayerRows};
use craft_layers::ui::filter::{FilterBy, LayerFilter, LayerFilterBar};
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::{LayerColumn, LayerDrop, LayerMove, LayerPosition, LayerToggle, LayersEvent, LayersPanel};
use craft_layers::ui::rows::LayerPropertyEdit;
use craft_layers::ui::tree::{
    LayerInfo, LayerKind, LayerPart, LayerProperties, LayerRowKey, LayerSelection, LayerTree, MaskInfo, SubRow, SubRowGroup, SubRows,
};
use craft_theme::LabelColor;
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{
    Bind, Entry, MemoProps, MemoView, PlainData, Politeness, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Tracked, announce,
};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbSize;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::{ContentPainterCx, IconSpec};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::env::with_env;
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use craft_ui::text::TextField;
use egui::{Color32, Key, Modifiers, Rect, Shape, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const PANEL: Vec2 = Vec2::new(420.0, 560.0);
const NO_MATCHES: &str = "No layers match";
/// The app's own sub-row group: the effects of a layer's mask.
const MASK_STACK: u16 = 1;
/// The colours the app's own painters use, which nothing else in the panel paints.
const FILM: Color32 = Color32::from_rgb(1, 2, 3);
const PICTURE: Color32 = Color32::from_rgb(3, 2, 1);

#[derive(Clone, Debug, PlainData)]
struct DocLayer {
    id: u32,
    parent: Option<u32>,
    info: LayerInfo,
    open: bool,
}

/// The app's own layers.
#[derive(Clone, Debug, Default, PlainData)]
struct Doc {
    layers: Vec<DocLayer>,
    selection: LayerSelection<u32>,
    /// The effects on the mask of a layer.
    mask_stack: Vec<(u32, String)>,
}

impl Doc {
    fn layer(&self, id: u32) -> Option<&DocLayer> {
        self.layers.iter().find(|layer| layer.id == id)
    }

    fn add(&mut self, id: u32, parent: Option<u32>, info: LayerInfo) {
        let open = info.kind == LayerKind::Group;
        self.layers.push(DocLayer { id, parent, info, open });
    }

    /// Group (1) holding Clip (2, a video) and Paint (3, masked), then Frame (4), Base (5) and Background (6).
    fn sample() -> Doc {
        let mut doc = Doc::default();
        doc.add(1, None, LayerInfo::new("Group", LayerKind::Group));
        doc.add(2, Some(1), LayerInfo::new("Clip", LayerKind::Pixel));
        let mut paint = LayerInfo::new("Paint", LayerKind::Pixel);
        paint.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
        doc.add(3, Some(1), paint);
        doc.add(4, None, LayerInfo::new("Frame", LayerKind::Frame));
        doc.add(5, None, LayerInfo::new("Base", LayerKind::Pixel));
        doc.add(6, None, LayerInfo::new("Backdrop", LayerKind::Pixel));
        doc.selection = LayerSelection::new(vec![5], Some(5), LayerPart::Pixels);
        doc
    }
}

impl LayerTree for Doc {
    type Id = u32;

    fn children(&self, parent: Option<&u32>) -> Vec<u32> {
        self.layers.iter().filter(|layer| layer.parent.as_ref() == parent).map(|layer| layer.id).collect()
    }

    fn parent(&self, id: &u32) -> Option<u32> {
        self.layer(*id).and_then(|layer| layer.parent)
    }

    fn is_open(&self, id: &u32) -> bool {
        self.layer(*id).is_some_and(|layer| layer.open)
    }

    fn sub_rows_open(&self, _: &u32, group: SubRowGroup) -> bool {
        group == SubRowGroup::App(MASK_STACK)
    }

    fn info(&self, id: &u32) -> LayerInfo {
        self.layer(*id).map_or_else(|| LayerInfo::new("", LayerKind::Pixel), |layer| layer.info.clone())
    }

    fn selection(&self) -> LayerSelection<u32> {
        self.selection.clone()
    }

    /// craft-libs#7965: a mask-effects group. The app names it with a number of its own.
    fn app_groups(&self, id: &u32) -> Vec<u16> {
        if self.mask_stack.iter().any(|(layer, _)| layer == id) { vec![MASK_STACK] } else { Vec::new() }
    }

    fn sub_rows(&self, id: &u32, group: SubRowGroup) -> Option<SubRows> {
        let names = self.mask_stack.iter().filter(|(layer, _)| layer == id);
        (group == SubRowGroup::App(MASK_STACK)).then(|| SubRows::headless(names.map(|(_, name)| SubRow::new(name.clone())).collect()))
    }

    fn properties(&self) -> Option<LayerProperties> {
        let active = self.layer(self.selection.active?)?;
        let mut properties = LayerProperties::new(active.info.blend_key.clone());
        properties.opacity = 80.0;
        properties.fill = 65.0;
        properties.locks = active.info.locks;
        Some(properties)
    }

    fn blend_modes(&self, _: bool, _: &str) -> Vec<Entry<String>> {
        vec![Entry::new(String::from("normal"), "Normal"), Entry::new(String::from("multiply"), "Multiply")]
    }
}

type Shared<T> = Rc<RefCell<T>>;

fn target(fixture: &Fixture, name: &str) -> Target {
    fixture.by_label(name).unwrap_or_else(|| panic!("nothing named {name:?}"))
}

fn disabled(fixture: &Fixture, name: &str) -> bool {
    fixture.tree().is_disabled_key(target(fixture, name).node)
}

/// The rects filled with `color` in the next frame.
fn filled(fixture: &mut Fixture, color: Color32) -> Vec<Rect> {
    fixture.frame_shapes().iter().filter_map(|shape| if let Shape::Rect(r) = shape { (r.fill == color).then_some(r.rect) } else { None }).collect()
}

/// What the text starting with `text` is painted with in the next frame: its colours and opacity.
fn ink(fixture: &mut Fixture, text: &str) -> (Option<Color32>, Color32, Option<Color32>, f32) {
    fn find(shape: &Shape, text: &str) -> Option<(Option<Color32>, Color32, Option<Color32>, f32)> {
        match shape {
            Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
            Shape::Text(run) if run.galley.text().starts_with(text) => {
                let section = run.galley.job.sections.first().map(|section| section.format.color);
                Some((run.override_text_color, run.fallback_color, section, run.opacity_factor))
            }
            _ => None,
        }
    }
    fixture.frame_shapes().iter().find_map(|shape| find(shape, text)).unwrap_or_else(|| panic!("no text {text:?}"))
}

// --- The header, from single controls -------------------------------------------------------------------------------

/// craft-libs#8722: Fill off by itself. craft-libs#4980: the locks off, with their values shown. craft-libs#8728: the
/// Lock caption greys with its buttons, by an env scope round the piece.
fn own_header(ui: &mut Ui, properties: Option<&LayerProperties>, modes: &[Entry<String>], fill: bool, locks: bool) -> Vec<LayerPropertyEdit> {
    let mut edits = LayerControl::blend_mode(properties, modes).show(ui).events;
    edits.extend(LayerControl::opacity(properties).show(ui).events);
    edits.extend(LayerControl::fill(properties).enabled(fill).show(ui).events);
    let shown = with_env(ui, |set| set.enabled = (!locks).then_some(false), |ui| LayerControl::locks(properties).show(ui));
    edits.extend(shown.events);
    edits
}

#[trial]
fn an_app_header_turns_off_fill_or_the_locks_alone() {
    let mut captions = Vec::new();
    for (fill, locks) in [(true, true), (false, true), (true, false)] {
        let doc = Doc::sample();
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(PANEL.x);
            let _ = own_header(ui, doc.properties().as_ref(), &doc.blend_modes(false, "normal"), fill, locks);
        });
        fixture.room(PANEL).settle();
        assert_eq!(disabled(&fixture, "Fill"), !fill);
        assert_eq!(disabled(&fixture, "Lock all"), !locks);
        assert!(!disabled(&fixture, "Opacity") && !disabled(&fixture, "Blend Mode"));
        assert!(fixture.texts().iter().any(|run| run.text.starts_with("65")), "Fill keeps its value");
        captions.push(ink(&mut fixture, "Lock"));
    }
    assert_eq!(captions[0], captions[1], "the Lock caption keeps its ink while only Fill is off");
    assert_ne!(captions[0], captions[2], "and greys with its buttons");
}

// --- The default row, changed ----------------------------------------------------------------------------------------

/// The app's film strip, over the bottom of a picture.
fn paint_film_strip(painter: &ContentPainterCx<'_>, rect: Rect) {
    painter.painter.rect_filled(Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - rect.height() / 4.0), rect.max), 0.0, FILM);
}

/// craft-libs#5370: a badge on the picture of a video, also on a frame's second picture, and a glyph in its place with
/// No Thumbnails. Needs `ListRow::thumb_over`.
fn show_video_badges(ui: &mut Ui, doc: &Tracked<Doc>, settings: &LayersSettings, videos: &[u32]) {
    let glyph = settings.options.thumbnail_size == ThumbSize::None;
    let _ = LayersPanel::new(doc)
        .settings(settings)
        .row(|layer, row| {
            if !layer.key.is_layer() || !videos.contains(layer.key.layer()) {
                return row;
            }
            let picture = if layer.info.kind == LayerKind::Frame { LayerPart::FrameContent } else { LayerPart::Pixels };
            match layer.info.thumb(picture) {
                _ if glyph => row.icon(IconSpec::svg(IconId::new("video"))),
                Some(at) => row.thumb_over(at, paint_film_strip),
                None => row,
            }
        })
        .show(ui);
}

#[trial]
fn an_app_paints_its_badge_on_the_pictures_of_its_videos() {
    let doc = Tracked::new(Doc::sample());
    let mut fixture = Fixture::new(move |ui| show_video_badges(ui, &doc, &LayersSettings::default(), &[2, 4]));
    fixture.room(PANEL).settle();
    let strips = filled(&mut fixture, FILM);
    assert_eq!(strips.len(), 2, "one on the video, one on the frame: {strips:?}");
    for name in ["Clip", "Frame"] {
        let row = target(&fixture, name).rect;
        assert!(strips.iter().any(|strip| row.y_range().contains(strip.center().y)), "{name} carries a strip");
    }
}

/// craft-libs#7965: a mask with no link chain. Needs `ListRow::without_thumb_link`.
#[trial]
fn an_app_leaves_out_the_chain_of_a_mask() {
    for chain in [true, false] {
        let doc = Tracked::new(Doc::sample());
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayersPanel::new(&doc)
                .row(|layer, row| match layer.info.thumb(LayerPart::LayerMask) {
                    Some(mask) if !chain => row.without_thumb_link(mask),
                    _ => row,
                })
                .show(ui);
        });
        fixture.room(PANEL).settle();
        assert_eq!(fixture.by_label("Unlink layer mask of Paint").is_some(), chain);
    }
}

/// craft-libs#7965: the effects of a mask as rows of their own, each with its picture. Needs `LayerTree::app_groups`.
#[trial]
fn an_app_lists_rows_of_its_own_under_a_layer_with_their_pictures() {
    let mut doc = Doc::sample();
    doc.mask_stack = vec![(3, String::from("Edge Wear")), (3, String::from("Grunge"))];
    let doc = Tracked::new(doc);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&doc)
            .row(|layer, row| match layer.key {
                LayerRowKey::App(_, MASK_STACK, Some(_)) => row.thumb(ThumbSize::Small, |painter, rect| {
                    painter.painter.rect_filled(rect, 0.0, PICTURE);
                }),
                _ => row,
            })
            .show(ui);
    });
    fixture.room(PANEL).settle();
    let (paint, wear, grunge) = (target(&fixture, "Paint").rect, target(&fixture, "Edge Wear").rect, target(&fixture, "Grunge").rect);
    assert!(paint.top() < wear.top() && wear.top() < grunge.top(), "the rows stand under their layer, in the app's order");
    assert_eq!(filled(&mut fixture, PICTURE).len(), 2, "each paints its picture");
}

/// photocraft#20388: a screen reader hears that a layer is the base of a clipping group. Works in any app today.
#[trial]
fn an_app_adds_its_words_to_what_a_row_says() {
    let mut doc = Doc::sample();
    for layer in &mut doc.layers {
        if layer.id == 5 {
            layer.info.description = Some(String::from("clipping base"));
        }
    }
    let doc = Tracked::new(doc);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&doc).show(ui);
    });
    fixture.room(PANEL).settle();
    let said = fixture.tree().description_of(target(&fixture, "Base").node).unwrap_or_default().to_owned();
    assert!(said.contains("pixel layer") && said.contains("clipping base"), "{said:?}");
}

/// An app may return a panel from a function and go on with shorter-lived options: the panel stays covariant.
#[allow(dead_code)]
fn shorter<'short, 'long: 'short>(panel: LayersPanel<'long, Doc>) -> LayersPanel<'short, Doc> {
    panel
}

/// What the app's row hook reads besides the layers.
#[derive(Clone, Debug, Default, PlainData)]
struct Notes(Vec<u32>);

#[derive(MemoProps)]
struct Noted<'a> {
    doc: &'a Tracked<Doc>,
    notes: &'a Tracked<Notes>,
}

/// A line of the app's own under some rows, in a memoized view that names what the hook reads.
fn show_noted(props: &mut Noted<'_>, ui: &mut Ui) {
    let notes = props.notes;
    let _ = LayersPanel::new(props.doc)
        .row(|layer, row| if notes.0.contains(layer.key.layer()) { row.below(Text::new("Approved"), |_| {}) } else { row })
        .show(ui);
}

/// A row the hook makes taller: it shows in the next frame, the rows after it make room, and a scrolled list keeps the
/// first whole row in place.
#[trial]
fn a_row_an_app_makes_taller_moves_no_row_above_it() {
    for scrolled in [false, true] {
        let mut doc = Doc::default();
        for id in 1..=60 {
            doc.add(id, None, LayerInfo::new(format!("Layer {id}"), LayerKind::Pixel));
        }
        let doc = Tracked::new(doc);
        let notes = Rc::new(RefCell::new(Tracked::new(Notes::default())));
        let read = Rc::clone(&notes);
        let mut fixture = Fixture::new(move |ui| {
            MemoView::new("layers", Noted { doc: &doc, notes: &read.borrow() }, show_noted).show(ui);
        });
        fixture.room(PANEL).settle();
        let list_top = target(&fixture, "Layer 1").rect.top();
        if scrolled {
            let over = target(&fixture, "Layer 3").center();
            fixture.frame(vec![pointer::moved(over), pointer::wheel(-600.0)]).settle();
        }
        let shown = |fixture: &Fixture| -> Vec<(u32, Rect)> {
            (1..=60).filter_map(|id| Some((id, fixture.by_label(&format!("Layer {id}"))?.rect))).collect()
        };
        let before = shown(&fixture);
        // Scrolled, the first row is cut by the list's top edge, and its rect with it: the one after it shows whole.
        let (first, held) = before[usize::from(scrolled)];
        assert_eq!(held.top() > list_top + 0.5, scrolled, "{before:?}");
        assert_eq!(first > 1, scrolled, "{before:?}");
        *notes.borrow_mut() = Tracked::new(Notes((1..=60).collect()));
        fixture.settle();
        let now = target(&fixture, &format!("Layer {first}")).rect;
        assert!((now.top() - held.top()).abs() < 1.0, "scrolled {scrolled}: Layer {first} stays in place: {held:?}, then {now:?}");
        assert!(now.height() > held.height() + 4.0, "and is taller: {held:?}, then {now:?}");
        let next = target(&fixture, &format!("Layer {}", first + 1)).rect;
        assert!(next.top() >= now.bottom() - 1.0, "the next row makes room: {now:?}, {next:?}");
    }
}

// --- A rename the app owns ---------------------------------------------------------------------------------------------

struct Renaming {
    layer: u32,
    draft: String,
    focused: bool,
}

/// craft-libs#7965: the app starts a rename and commits it when it likes, as the draft is the app's own.
fn show_with_own_rename(ui: &mut Ui, doc: &Tracked<Doc>, renaming: &mut Option<Renaming>) -> Option<(u32, String)> {
    let typed = RefCell::new(None);
    let (sink, open) = (&typed, renaming.as_ref());
    let _ = LayersPanel::new(doc)
        .row(move |layer, row| match open {
            Some(open) if *layer.key == LayerRowKey::Layer(open.layer) => {
                let field = TextField::new("Layer name", Bind::given(open.draft.clone())).select_on_focus();
                row.label_field(field, move |out| *sink.borrow_mut() = Some(out))
            }
            _ => row,
        })
        .show(ui);
    let (out, open) = (typed.into_inner()?, renaming.as_mut()?);
    if !open.focused {
        open.focused = focus::request(ui.ctx(), FocusTarget::Id(out.response.id));
    }
    for event in out.events {
        if let Some(text) = event.value() {
            open.draft.clone_from(text);
        }
    }
    if out.escaped {
        *renaming = None;
    } else if out.submitted || out.text_lost_focus {
        return renaming.take().map(|done| (done.layer, done.draft));
    }
    None
}

#[trial]
fn an_app_starts_and_commits_its_own_rename() {
    for end in ["enter", "escape", "the app"] {
        let doc = Tracked::new(Doc::sample());
        let renaming: Shared<Option<Renaming>> = Rc::new(RefCell::new(None));
        let renamed: Shared<Option<(u32, String)>> = Rc::default();
        let (held, sink) = (Rc::clone(&renaming), Rc::clone(&renamed));
        let mut fixture = Fixture::new(move |ui| {
            if let Some(done) = show_with_own_rename(ui, &doc, &mut held.borrow_mut()) {
                *sink.borrow_mut() = Some(done);
            }
        });
        fixture.room(PANEL).settle();
        *renaming.borrow_mut() = Some(Renaming { layer: 5, draft: String::from("Base"), focused: false });
        fixture.settle();
        fixture.type_text("Rock").settle();
        assert_eq!(renaming.borrow().as_ref().map(|open| open.draft.clone()).as_deref(), Some("Rock"), "{end}: typing replaces the name");
        match end {
            "enter" => {
                fixture.key(Key::Enter, Modifiers::NONE).settle();
                assert_eq!(*renamed.borrow(), Some((5, String::from("Rock"))));
            }
            "escape" => {
                fixture.key(Key::Escape, Modifiers::NONE).settle();
                assert_eq!(*renamed.borrow(), None);
            }
            // A command of the app hides the row: it takes the typed name first.
            _ => assert_eq!(renaming.borrow_mut().take().map(|open| open.draft).as_deref(), Some("Rock")),
        }
        assert!(renaming.borrow().is_none(), "{end}: the rename ended");
        fixture.settle();
        assert!(fixture.by_label("Layer name").is_none(), "{end}: the field is gone");
    }
}

// --- A panel of the app's own ------------------------------------------------------------------------------------------

/// What the app keeps for its panel.
struct App {
    doc: Tracked<Doc>,
    filter: LayerFilter,
    filter_on: bool,
    /// The filter bar takes no edits, as during a crop.
    filter_locked: bool,
    events: Vec<LayersEvent<u32>>,
    /// The label colours picked in the app's own menu.
    colored: Vec<(u32, LabelColor)>,
}

/// What the panel's rows keep between passes.
#[derive(Clone, Default)]
struct OwnMemory {
    rows: LayerListMemory<u32>,
    empty: bool,
}

const OWN_COLORS: [LabelColor; 2] = [LabelColor::Violet, LabelColor::Red];

/// The app's own search field and filter switch over the shared filter bar; whether the field has focus.
fn own_filter_row(ui: &mut Ui, filter: &mut LayerFilter, filter_on: &mut bool, locked: bool) -> bool {
    let mut name = filter.name.clone();
    let searching = Row::new().show(ui, |ui, _| {
        // craft-libs#7062: the app's own search field.
        let shown = TextField::search("Find a layer", Bind::bound(&mut name)).show(ui);
        // photocraft#24185: a switch that turns the filter off and keeps its criteria.
        let _ = ToggleButton::new("Filter", Bind::bound(filter_on)).enabled(!locked).show(ui);
        focus::is_focused(ui.ctx(), shown.response.id)
    });
    if name != filter.name {
        (filter.by, filter.name) = (FilterBy::Name, name);
    }
    // craft-libs#6103: the bar greyed in its place, with its criteria.
    let off = locked || !*filter_on;
    with_env(
        ui,
        |set| set.enabled = off.then_some(false),
        |ui| {
            let _ = LayerFilterBar::new(Bind::bound(filter)).show(ui);
        },
    );
    searching.inner.unwrap_or(false)
}

/// craft-libs#7062: an empty result is announced once, for the app's own field.
fn announce_empty(ui: &Ui, was_empty: &mut bool, empty: bool, searching: bool) {
    if empty && !*was_empty && searching {
        announce(ui.ctx(), NO_MATCHES, Politeness::Polite);
    }
    *was_empty = empty;
}

/// The same requests with less of the panel the app's: a header of its own over the ready-made panel, whose own filter
/// bar and blend rows are off.
fn panel_under_own_header(ui: &mut Ui, app: &mut App) {
    let App { doc, filter, filter_on, filter_locked, events, .. } = app;
    let doc: &Tracked<Doc> = doc;
    let searching = own_filter_row(ui, filter, filter_on, *filter_locked);
    let edits = own_header(ui, doc.properties().as_ref(), &doc.blend_modes(false, "normal"), false, true);
    events.extend(edits.into_iter().map(LayersEvent::Properties));
    let listed = if *filter_on { filter.clone() } else { LayerFilter::default() };
    let body = Stack::new().fill().show(ui, |ui, stack| {
        let empty = LayerRows::new(stack, doc, &listed).no_matches();
        announce_empty(ui, &mut stack.memory::<OwnMemory>().empty, empty, searching);
        LayersPanel::new(doc).filter_bar(false).blend_rows(false).filter(Bind::given(listed.clone())).show(ui).events
    });
    events.extend(body.inner.unwrap_or_default());
}

/// The app's Layers panel, put together from public pieces.
fn own_panel(ui: &mut Ui, app: &mut App) {
    let App { doc, filter, filter_on, filter_locked, events, colored } = app;
    let doc: &Tracked<Doc> = doc;

    let searching = own_filter_row(ui, filter, filter_on, *filter_locked);
    let properties = doc.properties();
    let edits = Row::new().show(ui, |ui, _| LayerControl::opacity(properties.as_ref()).show(ui).events);
    events.extend(edits.inner.unwrap_or_default().into_iter().map(LayersEvent::Properties));

    let mut recolored = None;
    let listed = if *filter_on { filter.clone() } else { LayerFilter::default() };
    let body = Stack::new().fill().show(ui, |ui, stack| {
        let rows = LayerRows::new(stack, doc, &listed);
        let memory = stack.memory::<OwnMemory>();
        // craft-libs#7965: Alt on an eye is the app's.
        let parts = LayerParts::new(ui, doc).claims(LayerColumn::Visibility, Mods::ALT);
        let mut selection = parts.start(ui, &mut memory.rows);
        let shown = parts
            .list(ui, &rows, &mut selection)
            // craft-libs#7965: a double click anywhere in the name column renames.
            .rename_on_name_only(false)
            .show_items(ui, &rows, &mut |_, item| parts.row(&rows, item, &mut memory.rows).detail("own"));
        let request = shown.menu.clone().filter(|request| request.column == Some(EYE_COLUMN));
        let out = parts.finish(ui, &rows, &mut memory.rows, &selection, shown);
        let mut events = out.events;

        announce_empty(ui, &mut memory.empty, rows.no_matches(), searching);

        // craft-libs#5370: Hide or Show in the eye's menu. craft-libs#7965: the app's own colours, in its order.
        if let Some(request) = request {
            let id = *request.key.layer();
            let info = doc.info(&id);
            let shown = Menu::context("Layer", &out.response).show(ui, |ui, _| {
                let mut picked = None;
                if MenuItem::new(if info.visible { "Hide" } else { "Show" }).show(ui).ran {
                    let edit = EditEvent::set(Mixed::Same(info.visible), !info.visible, Arc::from("Visibility"), None);
                    picked = Some(LayersEvent::Toggle(LayerToggle::new(vec![LayerRowKey::Layer(id)], LayerColumn::Visibility, edit)));
                }
                let _ = Menu::submenu_row(ui, "Colour of the stripe", |ui, _| {
                    for color in OWN_COLORS {
                        if MenuItem::new(format!("{color:?}")).check(info.label == Some(color)).show(ui).ran {
                            recolored = Some((id, color));
                        }
                    }
                });
                picked
            });
            events.extend(shown.inner.flatten());
        }
        events
    });
    events.extend(body.inner.unwrap_or_default());
    colored.extend(recolored);
}

fn own() -> (Fixture, Shared<App>) {
    showing(own_panel)
}

fn showing(show: fn(&mut Ui, &mut App)) -> (Fixture, Shared<App>) {
    let app = App {
        doc: Tracked::new(Doc::sample()),
        filter: LayerFilter::default(),
        filter_on: true,
        filter_locked: false,
        events: Vec::new(),
        colored: Vec::new(),
    };
    let app = Rc::new(RefCell::new(app));
    let held = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let app = &mut *held.borrow_mut();
        let seen = app.events.len();
        show(ui, app);
        for event in &app.events[seen..] {
            let LayersEvent::Select(select) = event else { continue };
            let mut layers = app.doc.selection.layers.clone();
            match &select.change {
                SelectionChange::Set(to) => layers.clone_from(to),
                SelectionChange::Toggle(id) if layers.contains(id) => layers.retain(|held| held != id),
                SelectionChange::Toggle(id) => layers.push(*id),
                _ => layers.clear(),
            }
            let active = layers.last().copied();
            app.doc.selection = LayerSelection::new(layers, active, select.part.unwrap_or(LayerPart::Pixels));
        }
    });
    fixture.room(PANEL).settle();
    (fixture, app)
}

/// The events since the last call.
fn take(app: &Shared<App>) -> Vec<LayersEvent<u32>> {
    std::mem::take(&mut app.borrow_mut().events)
}

#[trial]
fn an_own_search_field_announces_an_empty_result_once() {
    for show in [own_panel, panel_under_own_header] {
        let (mut fixture, _app) = showing(show);
        let search = target(&fixture, "Find a layer");
        fixture.click(&search);
        let said = |fixture: &Fixture| craft_ui::runtime::frame::take_output(fixture.ctx()).announcements;
        let _ = said(&fixture);
        fixture.frame(vec![egui::Event::Text(String::from("zz"))]);
        let mut heard = said(&fixture);
        for _ in 0..3 {
            fixture.frame(Vec::new());
            heard.extend(said(&fixture));
        }
        assert_eq!(heard, [NO_MATCHES]);
        assert!(fixture.by_label("Base").is_none());
    }
}

#[trial]
fn an_own_filter_row_switches_the_filter_off_and_greys_in_place() {
    for show in [own_panel, panel_under_own_header] {
        let (mut fixture, app) = showing(show);
        (app.borrow_mut().filter.by, app.borrow_mut().filter.name) = (FilterBy::Name, String::from("Base"));
        fixture.settle();
        assert!(fixture.by_label("Backdrop").is_none(), "the filter leaves it out");
        let switch = target(&fixture, "Filter");
        fixture.click(&switch).settle();
        assert!(!app.borrow().filter_on);
        let row = target(&fixture, "Backdrop").rect;
        app.borrow_mut().filter_locked = true;
        fixture.settle();
        assert_eq!(target(&fixture, "Backdrop").rect, row, "the rows stay where they are");
        assert!(disabled(&fixture, "Filter") && disabled(&fixture, "Name filter type"), "the shared bar greys too");
        assert_eq!((app.borrow().filter.by, app.borrow().filter.name.as_str()), (FilterBy::Name, "Base"), "the criteria stay");
    }
}

#[trial]
fn an_own_panel_shows_its_own_eye_menu() {
    let (mut fixture, app) = own();
    let eye = target(&fixture, "Visibility Base").center();
    fixture.frame(vec![pointer::moved(eye)]);
    fixture.frame(vec![pointer::secondary(eye, true)]);
    fixture.frame(vec![pointer::secondary(eye, false)]);
    fixture.idle(3);
    assert!(fixture.by_label("Colour of the stripe").is_some(), "the submenu has the app's title");
    let hide = target(&fixture, "Hide");
    app.borrow_mut().events.clear();
    fixture.click(&hide).idle(2);
    let events = take(&app);
    assert!(events.iter().any(|event| matches!(event, LayersEvent::Toggle(toggle) if toggle.rows == [LayerRowKey::Layer(5)])), "{events:?}");
}

#[trial]
fn an_own_eye_menu_colours_the_layer_with_the_apps_own_colours() {
    let (mut fixture, app) = own();
    let eye = target(&fixture, "Visibility Base").center();
    fixture.frame(vec![pointer::moved(eye)]);
    fixture.frame(vec![pointer::secondary(eye, true)]);
    fixture.frame(vec![pointer::secondary(eye, false)]);
    fixture.idle(3);
    let submenu = target(&fixture, "Colour of the stripe");
    fixture.click(&submenu).idle(3);
    let (violet, red) = (target(&fixture, "Violet"), target(&fixture, "Red"));
    assert!(violet.rect.top() < red.rect.top(), "the colours stand in the app's order");
    assert!(fixture.by_label("Orange").is_none(), "and only the app's");
    fixture.click(&red).idle(2);
    assert_eq!(app.borrow().colored, [(5, LabelColor::Red)]);
}

#[trial]
fn a_double_click_beside_the_name_renames_in_an_own_panel() {
    let (mut fixture, app) = own();
    let fields = fixture.by_role(Role::TEXT_INPUT).len();
    let row = target(&fixture, "Base").rect;
    let text = fixture.texts().iter().find(|run| run.text == "Base").map(|run| run.rect).expect("the layer's name is painted");
    let beside = egui::pos2((text.right() + row.right()) / 2.0, text.center().y);
    assert!(beside.x > text.right() + 20.0, "room after the name: {text:?} in {row:?}");
    let _ = take(&app);
    fixture.click_at(beside).settle();
    fixture.click_at(beside).settle();
    assert_eq!(fixture.by_role(Role::TEXT_INPUT).len(), fields + 1, "the rename field opened");
    fixture.type_text("Rock").settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let events = take(&app);
    let named = |event: &LayersEvent<u32>| matches!(event, LayersEvent::Rename { row: LayerRowKey::Layer(5), text, .. } if text == "Rock");
    assert!(events.iter().any(named), "{events:?}");
}

/// The list's own work in a panel the app assembles: a range by Shift, a drag of the range, an eye sweep.
#[trial]
fn an_own_panel_selects_a_range_drags_it_and_sweeps_its_eyes() {
    let (mut fixture, app) = own();
    let (base, backdrop) = (target(&fixture, "Base").center(), target(&fixture, "Backdrop").center());
    fixture.click_at(base).settle();
    fixture.advance(1.0).idle(1);
    fixture.hold(Modifiers::SHIFT).click_at(backdrop).hold(Modifiers::NONE).settle();
    assert_eq!(app.borrow().doc.selection.layers, [5, 6], "Shift picks the range");
    fixture.advance(1.0).idle(1);

    let _ = take(&app);
    let frame = target(&fixture, "Frame").rect;
    let above = egui::pos2(frame.center().x, frame.top() + frame.height() * 0.2);
    fixture.drag_hold_at(base, above - base).release_at(above).idle(2);
    let events = take(&app);
    let moved: Vec<&LayerMove<u32>> = events
        .iter()
        .filter_map(|event| match event {
            LayersEvent::Drop(EditEvent::Set { after: LayerDrop::Layers(moved), .. }) => Some(moved),
            _ => None,
        })
        .collect();
    assert_eq!(moved, [&LayerMove::new(vec![5, 6], 4, LayerPosition::Before, false)], "{events:?}");

    let (from, to) = (target(&fixture, "Visibility Frame").center(), target(&fixture, "Visibility Backdrop").center());
    fixture.drag_hold_at(from, to - from).release_at(to).idle(2);
    let events = take(&app);
    for row in [4, 5, 6] {
        let swept = |event: &LayersEvent<u32>| matches!(event, LayersEvent::Toggle(toggle) if toggle.column == LayerColumn::Visibility && toggle.rows.contains(&LayerRowKey::Layer(row)));
        assert!(events.iter().any(swept), "layer {row}: {events:?}");
    }
}

#[trial]
fn alt_on_an_eye_is_the_apps_in_its_own_panel() {
    let (mut fixture, app) = own();
    let eye = target(&fixture, "Visibility Base");
    app.borrow_mut().events.clear();
    fixture.hold(Modifiers::ALT).click(&eye).hold(Modifiers::NONE).settle();
    let events = take(&app);
    assert!(events.iter().any(|event| matches!(event, LayersEvent::CellClick { .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, LayersEvent::ShowOnly(_) | LayersEvent::Toggle(_))), "{events:?}");
}
