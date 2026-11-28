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

/// What the collection's instance needs to find the open toggle cell under a press: the layout, the toggle columns,
/// and for each band row with an open cell its position in the source, its sub-row depth and which toggle columns are
/// open in it (bit i for the i-th toggle column). A cell the source locks or a section row's cell is not open, so a
/// press on it delivers nothing. The press builds the cells of the one row it lands in; the refresh with the band
/// builds none.
#[derive(Clone, Default)]
pub(crate) struct ToggleCells {
    layout: Option<std::sync::Arc<dyn craft_behavior::ItemLayout + Send + Sync>>,
    columns: Vec<(ColumnKey, ToggleColumn)>,
    indent_step: f32,
    rows: Vec<(usize, Option<usize>, u64)>,
}

impl std::fmt::Debug for ToggleCells {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToggleCells").field("columns", &self.columns).field("rows", &self.rows).finish_non_exhaustive()
    }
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
    /// none off every open cell.
    pub(crate) fn press(&self, point: Pos2, mods: craft_keymap::Mods) -> Option<TogglePress> {
        let layout = self.layout.as_deref()?;
        let at = layout.hit(point, ScrollPos::default())?;
        let &(_, sub_row, open) = self.rows.iter().find(|(row, ..)| *row == at)?;
        #[cfg(feature = "testing")]
        ROWS_BUILT.with(|built| built.set(built.get() + 1));
        let is_toggle = |key: &ColumnKey| self.columns.iter().any(|(column, _)| column == key);
        let cells = super::drag::row_cells(layout, at, ScrollPos::default(), &|| sub_row, &is_toggle, self.indent_step);
        cells.into_iter().find_map(|(key, rect)| {
            let i = self.columns.iter().position(|(column, _)| *column == key)?;
            (open >> i & 1 == 1 && rect.contains(point)).then(|| TogglePress { at, cell: (key, self.columns[i].1, rect), mods })
        })
    }

    /// No row in view has an open toggle cell: the instance skips the lookup.
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

#[cfg(feature = "testing")]
thread_local! {
    /// How many rows' toggle cells were built on this thread, for count trials.
    static ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many rows' toggle cells were built on this thread since the last call: one per primary press on a row with an
/// open cell, none for a run.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn take_toggle_rows_built() -> usize {
    ROWS_BUILT.with(|built| built.replace(0))
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Refreshes `cells`, the instance's, for the rows `band` (the rows in view) of `layout`: which toggle columns are
    /// open in each row. No cell is built.
    pub(super) fn toggle_cells(
        &self,
        props: &CollectionProps,
        layout: &std::sync::Arc<C::ItemLayout>,
        band: impl IntoIterator<Item = usize>,
        cells: &mut ToggleCells,
    ) {
        cells.rows.clear();
        cells.columns.clear();
        cells.layout = None;
        let toggles = self.header.toggle_columns().filter_map(|(key, _)| {
            props.columns.iter().find(|spec| spec.key == key).and_then(|spec| match spec.kind {
                crate::contract::collection::ColumnKind::Toggle(toggle) => Some((key, toggle)),
                _ => None,
            })
        });
        // A row keeps its open columns as bits: at most 64 toggle columns take presses.
        cells.columns.extend(toggles.take(64));
        if cells.columns.is_empty() {
            return;
        }
        cells.layout = Some(std::sync::Arc::clone(layout) as std::sync::Arc<dyn craft_behavior::ItemLayout + Send + Sync>);
        cells.indent_step = self.indent_step;
        for at in band {
            if !self.source.enabled(at) || self.source.is_section(at) {
                continue;
            }
            let open = cells.columns.iter().enumerate().fold(0u64, |open, (i, (key, _))| open | u64::from(self.toggle_shown_open(at, key)) << i);
            if open != 0 {
                cells.rows.push((at, self.source.sub_row(at), open));
            }
        }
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
