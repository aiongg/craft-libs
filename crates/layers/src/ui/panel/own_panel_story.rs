//! A small Layers panel put together as an app does it, from `ui::experimental` and other public paths only, with two
//! parts of the app's own: a row of quick filters and a star on every layer.

use craft_behavior::IconId;
use craft_theme::ControlSize;
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Tracked};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{TrailingFace, TrailingPart};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::{FooterAction, FooterBar};
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;
use std::cell::RefCell;

use crate::ui::experimental::{FIRST_APP_PART, LayerControl, LayerListMemory, LayerParts, LayerRows};
use crate::ui::filter::{FilterKind, LayerFilter};
use crate::ui::mock::FakeLayers;
use crate::ui::panel::{LayersEvent, LayersPanel};
use crate::ui::tree::LayerTree as _;

const STAR: TrailingPart = TrailingPart::new(FIRST_APP_PART);

/// The app's own row above the layers: one toggle for each kind it filters by.
fn quick_filters(ui: &mut Ui, filter: &mut LayerFilter) {
    let _ = Row::new().gap(Gap::Item).show(ui, |ui, _| {
        for (name, kind) in [("Pixel", FilterKind::Pixel), ("Text", FilterKind::Type), ("Adjustments", FilterKind::Adjustment)] {
            let on = filter.kinds.contains(&kind);
            let shown = ToggleButton::new(name, Bind::given(on)).size(ControlSize::Sm).show(ui);
            match shown.value() {
                Some(true) => filter.kinds.push(kind),
                Some(false) => filter.kinds.retain(|held| *held != kind),
                None => {}
            }
        }
    });
}

/// A panel an app assembles: its quick filters, the blend mode and Opacity on one line, the shared rows each with the
/// app's star, and a footer of two buttons.
#[story(LayersPanel<'static, FakeLayers>, covers = [], drive = Drive::Never)]
fn layers_panel_put_together_by_an_app(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let tree = Tracked::new(FakeLayers::sample());
    let properties = tree.properties();
    let modes = tree.blend_modes(false, "normal");
    let mut starred = data.note("starred", vec![3_u32, 7]).clone();
    let filter = RefCell::new(data.note("filter", LayerFilter::default()).clone());
    let events = RefCell::new(Vec::new());

    let shown = Stack::new()
        .fill()
        .header(|ui, _| {
            quick_filters(ui, &mut filter.borrow_mut());
            let edits = Row::new().gap(Gap::Item).show(ui, |ui, _| {
                let mut edits = LayerControl::blend_mode(properties.as_ref(), &modes).show(ui).events;
                edits.extend(LayerControl::opacity(properties.as_ref()).show(ui).events);
                edits
            });
            events.borrow_mut().extend(edits.inner.into_iter().flatten().map(LayersEvent::Properties));
        })
        .footer(|ui, _| {
            let icon = |name| IconSpec::svg(IconId::new(name));
            let actions = [FooterAction::new(icon("trash"), "Delete"), FooterAction::new(icon("new_layer"), "New Layer")];
            let _ = FooterBar::actions(actions).show_footer(ui);
        })
        .show(ui, |ui, stack| {
            let rows = LayerRows::new(stack, &tree, &filter.borrow());
            let memory = stack.memory::<LayerListMemory<u32>>();
            let parts = LayerParts::new(ui, &tree);
            let mut selection = parts.start(ui, memory);
            let shown = parts.list(ui, &rows, &mut selection).show_items(ui, &rows, &mut |key, item| {
                let row = parts.row(&rows, item, memory);
                if !key.is_layer() {
                    return row;
                }
                let star = |name| IconSpec::svg(IconId::new(name));
                let face = TrailingFace::toggle_icons(star("star"), star("star_filled"), starred.contains(key.layer()));
                row.trailing_part(STAR, face, "Star")
            });
            let out = parts.finish(ui, &rows, memory, &selection, shown);
            events.borrow_mut().extend(out.events);
        });

    for event in events.take() {
        if let LayersEvent::RowPart { row, part: STAR, .. } = &event {
            match starred.iter().position(|id| id == row.layer()) {
                Some(at) => drop(starred.remove(at)),
                None => starred.push(*row.layer()),
            }
        }
        *data.note("last", None::<String>) = Some(format!("{event:?}"));
    }
    *data.note("starred", Vec::new()) = starred;
    *data.note("filter", LayerFilter::default()) = filter.into_inner();
    let last = data.note("last", None::<String>).clone();
    StoryOutput::from(shown).readout(last.map_or_else(|| "No event yet".to_owned(), |event| format!("Last event: {event}")))
}
