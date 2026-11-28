//! A press on a toggle cell, resolved as it arrives (contract-rt 4): the row hands its primary press on to the
//! collection's instance, which finds the open toggle cell under it in the cells it keeps and delivers the press. The
//! collection's `show()` that takes the delivery flips the cell and starts its sweep before its step 9; the sweep's
//! moves reach the run as before. A press on a cell leaves no row fact: the row node holds the press.

use super::{ItemsHooks, Placement};
use crate::contract::collection::{CollectionProps, ToggleColumn};
use crate::contract::{Collection, Cx};
use craft_behavior::{ColumnKey, ScrollPos};
use craft_ui_rt::{Pos2, Rect};

/// One open toggle cell of a band row: its column, how it toggles and its rect in the layout's logical coordinates
/// at scroll offset zero.
type OpenCell = (ColumnKey, ToggleColumn, Rect);

/// The open toggle cells of the band rows, kept by the collection's instance. A cell the source locks or a section
/// row's cell is not kept, so a press on it delivers nothing. Refreshed with the band.
#[derive(Clone, Debug, Default)]
pub(crate) struct ToggleCells {
    rows: Vec<(usize, Vec<OpenCell>)>,
}

/// A primary press on an open toggle cell, delivered to the collection's `show()`.
#[derive(Clone, Debug)]
pub(crate) struct TogglePress {
    /// The row's position in the source.
    pub(crate) at: usize,
    pub(crate) cell: OpenCell,
    /// The keys held at the press.
    pub(crate) mods: craft_keymap::Mods,
}

impl ToggleCells {
    /// The press on the open toggle cell under `point`, in the layout's logical coordinates at scroll offset zero;
    /// none off every open cell. Cells of different rows do not overlap.
    pub(crate) fn press(&self, point: Pos2, mods: craft_keymap::Mods) -> Option<TogglePress> {
        self.rows.iter().find_map(|(at, cells)| {
            let cell = cells.iter().find(|(_, _, rect)| rect.contains(point))?;
            Some(TogglePress { at: *at, cell: cell.clone(), mods })
        })
    }

    /// No row in view has an open toggle cell: the instance skips the lookup.
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The open toggle cells of the rows `band` (the rows in view), for the instance.
    pub(super) fn toggle_cells(&self, props: &CollectionProps, layout: &C::ItemLayout, band: impl IntoIterator<Item = usize>) -> ToggleCells {
        if self.header.toggle_columns().next().is_none() {
            return ToggleCells::default();
        }
        let rows = band
            .into_iter()
            .filter(|&at| self.source.enabled(at) && !self.source.is_section(at))
            .map(|at| {
                let cells = self
                    .row_cells(layout, at, ScrollPos::default())
                    .into_iter()
                    .filter_map(|(key, rect)| {
                        let toggle = props.columns.iter().find(|spec| spec.key == key).and_then(|spec| match spec.kind {
                            crate::contract::collection::ColumnKind::Toggle(toggle) => Some(toggle),
                            _ => None,
                        })?;
                        self.toggle_shown_open(at, &key).then_some((key, toggle, rect))
                    })
                    .collect();
                (at, cells)
            })
            .filter(|(_, cells): &(usize, Vec<OpenCell>)| !cells.is_empty())
            .collect();
        ToggleCells { rows }
    }

    /// Applies a delivered toggle press: flips the cell (and, on an exclusive column, turns the others off) and starts
    /// the sweep of a sweepable column.
    pub(super) fn deliver_toggle(&mut self, cx: &mut Cx<'_, C>, press: TogglePress) {
        // A second press, slow or not, ends the wait of the first.
        self.drags.slow = None;
        self.begin_toggle(cx, press.at, press.cell, press.mods);
    }
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Step 9's presses in arrival order: the toggle presses the collection's instance delivered and the inputs
    /// around them. Each run of inputs between two toggle presses is sensed on its own, so an earlier press's release
    /// is handled before a later toggle press, and the toggle's own release after it.
    pub(super) fn presses_in_order(&mut self, comp: &C, cx: &mut Cx<'_, C>, props: &CollectionProps, layout: &C::ItemLayout, at: Placement) {
        let toggles = cx.core.delivered_in_order::<super::press::ItemsInstance>();
        if toggles.iter().all(|(after, _)| *after == 0) {
            for (_, press) in toggles {
                self.deliver_toggle(cx, press);
            }
            self.press_step(comp, cx, props, layout, at);
            return;
        }
        let (input, press, origin) = (cx.core.run.input, cx.core.press, cx.core.rect.min);
        let mut from = 0;
        for next in toggles.into_iter().map(Some).chain([None]) {
            let until = next.as_ref().map_or(input.len(), |(after, _)| *after);
            if until > from {
                cx.core.run.input = &input[from..until];
                cx.core.press = crate::contract::rt::run::press_of(&input[from..until], 0, origin);
                self.press_step(comp, cx, props, layout, at);
                from = until;
            }
            if let Some((_, toggle)) = next {
                self.deliver_toggle(cx, toggle);
            }
        }
        cx.core.run.input = input;
        cx.core.press = press;
    }
}
