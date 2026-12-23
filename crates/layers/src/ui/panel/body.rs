//! The panel's rows: the `LayerParts` an app gets too, with the panel's own options set on the list and the row they
//! give, and the no-matches message.

mod map;
mod rows;

pub(in crate::ui::panel) use map::{commit_typed_rename, map_events, start_rename};
pub use rows::LayerRows;
pub(in crate::ui::panel) use rows::{Claims, RevealPlan, ToggleSweeps, list_selection, reveal_plan, thumb_click_replaces_select};

use craft_ui::contract::{Politeness, Props as _, RowAlign, Show as _, ShowCollection as _, ShowContainer as _, announce};
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::list::{HoverTint, SelectedTint, TreeLeaves};
use craft_ui::runtime::env::{Env, Label, with_env};
use craft_ui::style::DataColor;
use egui::Ui;

use super::context::{HostDrops, RowChange, TrailingCell};
use super::drag::host_drop_place;
use super::events::LayersEvent;
use super::parts::{LayerListOutput, LayerParts};
use super::{Session, TrailingFit};
use crate::ui::tree::{LayerRowKey, LayerTree};

/// The options of `LayersPanel` that are settings of its list or changes of its rows, which an app that assembles the
/// rows sets there itself.
pub(super) struct BodyOptions<'a, Id> {
    /// Delete and Backspace in the rows are reported.
    pub(super) deletable: bool,
    /// The rows take keyboard focus from a pointer press.
    pub(super) focus_rows_on_press: bool,
    /// Typed letters move the lead to the row whose name they start.
    pub(super) type_ahead: bool,
    /// Cmd/Ctrl+A with the rows focused selects every shown row.
    pub(super) select_all: bool,
    /// How a top-level layer without rows under it lines up with the ones that have some.
    pub(super) tree_leaves: TreeLeaves,
    /// The host's tint of the hovered and highlighted row; `None` keeps the theme's hover fill.
    pub(super) hover_tint: Option<DataColor>,
    /// The host's tint over the selected rows' fill; `None` keeps the theme's selection fill.
    pub(super) selected_tint: Option<DataColor>,
    /// The host's payload type the rows take from outside.
    pub(super) drops: Option<&'a (dyn HostDrops<Id> + 'a)>,
    /// The host's component at the trailing end of each row.
    pub(super) trailing: Option<&'a (dyn TrailingCell<Id> + 'a)>,
    /// Whether the host's component drops before the name gets narrower than its least width.
    pub(super) trailing_fit: TrailingFit,
    /// The host's change of each row, after everything else is on it.
    pub(super) row: Option<&'a (dyn RowChange<Id> + 'a)>,
}

/// Shows the list over `rows` and maps what it reports.
pub(super) fn show_body<T: LayerTree>(
    ui: &mut Ui,
    parts: &LayerParts<'_, T>,
    options: &BodyOptions<'_, T::Id>,
    rows: &LayerRows<'_, T>,
    session: &mut Session<T::Id>,
    reveal: &RevealPlan<T::Id>,
    no_matches_message: Option<(&Label, bool)>,
) -> LayerListOutput<T::Id> {
    let tree = parts.tree;
    let filtered = rows.filtered();
    let order = rows.keys();
    let memory = &mut session.list;
    let mut selection = parts.start(ui, memory);
    // The reveal moves the lead, so a layer revealed with a sub-row of its own selected reveals that row.
    let reveal_key =
        reveal.target.clone().filter(|id| order.iter().any(|key| matches!(key, LayerRowKey::Layer(k) if k == id))).map(|id| {
            match &parts.selection.sub_row {
                Some(row) if *row.layer() == id && order.contains(row) => row.clone(),
                _ => LayerRowKey::Layer(id),
            }
        });

    let parent_of = |id: &T::Id| tree.parent(id);
    let host_place = |at: &_| host_drop_place(order, &parent_of, filtered, at);
    let mut list = parts
        .list(ui, rows, &mut selection)
        .deletable(options.deletable)
        .focus_on_press(options.focus_rows_on_press)
        .type_ahead(options.type_ahead)
        .select_all(options.select_all)
        .tree_leaves(options.tree_leaves);
    if let Some(drops) = options.drops {
        list = drops.kinds(list, &host_place);
    }
    if let Some(key) = reveal_key {
        list = list.reveal(key);
    }
    let show_rows = |ui: &mut Ui| {
        list.show_items(ui, rows, &mut |key, item| {
            let (mut row, info) = parts.row_with_info(rows, item, memory);
            if let Some(info) = &info {
                if let Some(cell) = options.trailing {
                    row = cell.add(row, key, info, options.trailing_fit);
                }
                if let Some(hook) = options.row {
                    row = hook.change(key, info, row);
                }
            }
            row
        })
    };
    // A host's tints (LayersPanel::hover_tint, LayersPanel::selected_tint) stand on the rows' scope alone: other lists in
    // the app keep the theme's fills. Without a tint the rows draw exactly as before.
    let shown = match (options.hover_tint, options.selected_tint) {
        (None, None) => show_rows(ui),
        (hover, selected) => with_env(
            ui,
            |overrides| {
                if let Some(color) = hover {
                    overrides.values.set(HoverTint::new(color));
                }
                if let Some(color) = selected {
                    overrides.values.set(SelectedTint::new(color));
                }
            },
            show_rows,
        ),
    };

    // The memoized order is the only filtering truth. Keep the list present even with no
    // rows: it owns selection, keys, drops, focus and the empty-area menu. This nonallocating,
    // display-only layer uses its exact body rect, never the panel/header/footer bounds.
    let no_matches = rows.no_matches();
    let became_empty = no_matches && !session.no_matches;
    session.no_matches = no_matches;
    if no_matches && let Some((message, filter_focused)) = no_matches_message {
        if became_empty && filter_focused {
            announce(ui.ctx(), message.resolved(&Env::of(ui).words).as_str().to_owned(), Politeness::Polite);
        }
        let clip = ui.clip_rect();
        let room = shown.response.rect.intersect(clip);
        if room.is_positive() {
            ui.set_clip_rect(room);
            let _ = Row::new().id_salt(("no-matches-message", parts.list)).fill().align(RowAlign::Center).show_at(ui, room, |ui, _| {
                let _ = Text::new(message.clone()).show(ui);
            });
            ui.set_clip_rect(clip);
        }
    }

    let mut out = parts.finish(ui, rows, &mut session.list, &selection, shown);
    out.events.splice(0..0, reveal.opens.iter().cloned().map(LayersEvent::Open));
    out
}
