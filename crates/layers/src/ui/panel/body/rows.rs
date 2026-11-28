//! The display order over the layer tree, reveal plan and toggle sweeps.

use craft_behavior::{ColumnKey, DisplayOrder, ItemSource};
use craft_keymap::Mods;
use craft_ui::contract::{OpenChange, SweepApply};
use craft_ui::list::{ListRowKind, ThumbSize, ThumbTarget, tree_steps};
use std::borrow::Cow;

use super::super::events::LayerColumn;
use super::super::row::{EYE, LOCK};
use super::super::{Groups, LayerRowLook};
use crate::ui::filter::LayerFilter;
use crate::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerRowKey, LayerTree, SubRowGroup};

/// One row of the display order, with what the list reads of it besides its key (its name for type-ahead and rename):
/// taken in the walk, so the order holds no tree and is compared by value. Toggle states are not in it: the list reads
/// them per row through `toggled`, so an eye or lock write runs only that row.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui::panel) struct DisplayRow<Id> {
    pub(in crate::ui::panel) key: LayerRowKey<Id>,
    depth: usize,
    paint_depth: usize,
    sub_steps: Option<usize>,
    pub(in crate::ui::panel) has_children: bool,
    pub(in crate::ui::panel) open: bool,
    thumbnail: bool,
    text: Option<String>,
    /// The next row is this layer's next sibling in its parent's stack: the line between them clips this layer to it.
    /// Not across an open group's contents or sub-rows, under a group's last layer, or across a sibling the filter left
    /// out.
    pub(in crate::ui::panel) stacked: bool,
}

/// The display order over the tree under a filter and the reveal's opens: the list's `keys`, compared by value, so a
/// tree edit that moves no row or name runs nothing of the list.
#[derive(Debug, PartialEq)]
pub(in crate::ui::panel) struct RowsModel<Id> {
    pub(in crate::ui::panel) rows: Vec<DisplayRow<Id>>,
    keys: Vec<LayerRowKey<Id>>,
    pub(in crate::ui::panel) filtered: bool,
    thumbs: ThumbSize,
}

impl<Id: Clone + PartialEq> RowsModel<Id> {
    pub(in crate::ui::panel) fn walk<T: LayerTree<Id = Id>>(tree: &T, filter: &LayerFilter, opened: &[Id], thumbs: ThumbSize) -> Self {
        let active = filter.active();
        let mut walk =
            Walk { tree, filter, active, open_all: active && filter.lists_closed_contents(), holds: filter.keeps_holders(), opened, left_out: false };
        let mut rows = Vec::new();
        push_level(&mut walk, tree.children(None), Level { shown: 0, true_depth: 0 }, &mut rows);
        for row in rows.iter_mut().filter(|row| row.text.is_none()) {
            row.text = row_text(tree, &row.key);
        }
        let keys = rows.iter().map(|row| row.key.clone()).collect();
        RowsModel { rows, keys, filtered: walk.left_out, thumbs }
    }

    pub(in crate::ui::panel) fn keys(&self) -> &[LayerRowKey<Id>] {
        &self.keys
    }
}

impl<Id: Clone + PartialEq> DisplayOrder<LayerRowKey<Id>> for RowsModel<Id> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, at: usize) -> LayerRowKey<Id> {
        self.rows[at].key.clone()
    }

    fn depth(&self, at: usize) -> usize {
        self.rows[at].depth
    }

    fn paint_depth(&self, at: usize) -> usize {
        self.rows[at].paint_depth
    }

    fn has_children(&self, at: usize) -> bool {
        self.rows[at].has_children
    }

    fn open(&self, at: usize) -> bool {
        self.rows[at].open
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.rows[at].text.as_deref().map(Cow::Borrowed)
    }
}

impl<Id: Clone + PartialEq> ItemSource<LayerRowKey<Id>> for RowsModel<Id> {
    fn sub_row(&self, at: usize) -> Option<usize> {
        self.rows[at].sub_steps
    }

    fn row_kind(&self, at: usize) -> u32 {
        let row = &self.rows[at];
        let thumb = if row.thumbnail { self.thumbs } else { ThumbSize::None };
        ListRowKind { thumb, sub_row: row.sub_steps.is_some(), ..ListRowKind::default() }.kind()
    }
}

/// The display order a panel run or an event at event time needs (a drop's target, a drag's judgement), walked from the
/// tree at its first use and not at all when nothing asks.
pub(in crate::ui::panel) struct LazyRows<'a, T: LayerTree> {
    pub(in crate::ui::panel) tree: &'a dyn super::super::context::TreeRead<T>,
    pub(in crate::ui::panel) filter: &'a LayerFilter,
    pub(in crate::ui::panel) opened: &'a [T::Id],
    pub(in crate::ui::panel) thumbs: ThumbSize,
    pub(in crate::ui::panel) model: std::cell::OnceCell<RowsModel<T::Id>>,
}

impl<T: LayerTree> LazyRows<'_, T> {
    pub(in crate::ui::panel) fn get(&self) -> &RowsModel<T::Id> {
        self.model.get_or_init(|| RowsModel::walk(self.tree.get(), self.filter, self.opened, self.thumbs))
    }
}

fn row_text<T: LayerTree>(tree: &T, key: &LayerRowKey<T::Id>) -> Option<String> {
    match key {
        LayerRowKey::Layer(id) | LayerRowKey::Mask(id, _) => Some(tree.info(id).name),
        LayerRowKey::Effects(id, index) => sub_label(tree, id, SubRowGroup::Effects, *index),
        LayerRowKey::Filters(id, index) => sub_label(tree, id, SubRowGroup::SmartFilters, *index),
    }
}

/// Whether the row `key`'s cell in the eye or lock column is on: the list's `toggled`.
pub(in crate::ui::panel) fn toggled<T: LayerTree>(tree: &T, key: &LayerRowKey<T::Id>, column: &ColumnKey) -> bool {
    match key {
        LayerRowKey::Layer(id) if *column == EYE => tree.info(id).visible,
        LayerRowKey::Layer(id) if *column == LOCK => tree.info(id).locks.any(),
        LayerRowKey::Effects(id, index) if *column == EYE => sub_on(tree, id, SubRowGroup::Effects, *index),
        LayerRowKey::Filters(id, index) if *column == EYE => sub_on(tree, id, SubRowGroup::SmartFilters, *index),
        _ => false,
    }
}

fn sub_label<T: LayerTree>(tree: &T, id: &T::Id, group: SubRowGroup, index: Option<usize>) -> Option<String> {
    let rows = tree.sub_rows(id, group)?;
    let row = match index {
        None => rows.header,
        Some(at) => rows.items.into_iter().nth(at)?,
    };
    Some(row.label)
}

fn sub_on<T: LayerTree>(tree: &T, id: &T::Id, group: SubRowGroup, index: Option<usize>) -> bool {
    let Some(rows) = tree.sub_rows(id, group) else { return false };
    match index {
        None => rows.header.on,
        Some(at) => rows.items.get(at).is_some_and(|row| row.on),
    }
}

#[derive(Clone, Copy)]
struct Level {
    shown: usize,
    true_depth: usize,
}

fn leaf<Id>(key: LayerRowKey<Id>, level: Level) -> DisplayRow<Id> {
    DisplayRow {
        key,
        depth: level.shown,
        paint_depth: level.true_depth,
        sub_steps: None,
        has_children: false,
        open: false,
        thumbnail: false,
        text: None,
        stacked: false,
    }
}

/// A walk of the tree for the display order.
struct Walk<'a, T: LayerTree> {
    tree: &'a T,
    filter: &'a LayerFilter,
    /// The filter is on: each layer is asked whether it is listed.
    active: bool,
    /// The filter lists the contents of closed groups.
    open_all: bool,
    /// A row that holds a listed row stays listed at its own depth ([`LayerFilter::keeps_holders`]).
    holds: bool,
    opened: &'a [T::Id],
    /// A layer was not listed.
    left_out: bool,
}

fn push_level<T: LayerTree>(walk: &mut Walk<'_, T>, children: Vec<T::Id>, level: Level, out: &mut Vec<DisplayRow<T::Id>>) {
    let tree = walk.tree;
    // The previous sibling's row while it is the last row pushed: a row of this sibling right after it is stacked on it.
    let mut last: Option<usize> = None;
    for id in children {
        let start = out.len();
        let after = last.take();
        let stack_on = |out: &mut Vec<DisplayRow<T::Id>>| {
            if let Some(prev) = after {
                out[prev].stacked = true;
            }
        };
        let below = tree.children(Some(&id));
        let shown = !walk.active || tree.listed(&id, walk.filter);
        walk.left_out |= !shown;
        let open = walk.open_all || (!below.is_empty() && (tree.is_open(&id) || walk.opened.contains(&id)));
        if !shown && walk.holds {
            // The holder comes before what it holds, so what it holds is walked into its own buffer first.
            let mut held = Vec::new();
            if open {
                push_level(walk, below, Level { shown: level.shown + 1, true_depth: level.true_depth + 1 }, &mut held);
            }
            if !held.is_empty() {
                let mut row = leaf(LayerRowKey::Layer(id), level);
                row.has_children = true;
                row.open = true;
                stack_on(out);
                out.push(row);
                out.append(&mut held);
            }
            continue;
        }
        let at = out.len();
        if shown {
            let mut row = leaf(LayerRowKey::Layer(id.clone()), level);
            let info = tree.info(&id);
            row.thumbnail = !(info.kind == LayerKind::Artboard && info.masks.is_empty());
            row.text = Some(info.name);
            row.has_children = !below.is_empty();
            let row_has_children = row.has_children;
            row.open = row.has_children && open;
            stack_on(out);
            out.push(row);
            let steps = tree_steps(level.true_depth, row_has_children);
            push_sub_rows(tree, &id, Level { shown: level.shown + 1, true_depth: level.true_depth + 1 }, steps, out);
        }
        let after_sub_rows = out.len();
        if open {
            let inner = Level { shown: level.shown + usize::from(shown), true_depth: level.true_depth + 1 };
            push_level(walk, below, inner, out);
        }
        if shown && walk.open_all {
            // A group with no match inside has nothing to open.
            out[at].has_children = out.len() > after_sub_rows;
            out[at].open = out[at].has_children;
        }
        if shown && out.len() == start + 1 {
            last = Some(start);
        }
    }
}

fn push_sub_rows<T: LayerTree>(tree: &T, id: &T::Id, level: Level, steps: usize, out: &mut Vec<DisplayRow<T::Id>>) {
    if !tree.effects_open(id) {
        return;
    }
    let header = |key| DisplayRow { sub_steps: Some(steps + 1), ..leaf(key, level) };
    let item = |key| DisplayRow { sub_steps: Some(steps + 2), ..leaf(key, level) };
    if let Some(sub) = tree.sub_rows(id, SubRowGroup::SmartFilters) {
        out.push(DisplayRow { thumbnail: sub.header.mask, ..header(LayerRowKey::Filters(id.clone(), None)) });
        (0..sub.items.len()).for_each(|i| out.push(item(LayerRowKey::Filters(id.clone(), Some(i)))));
    }
    if let Some(sub) = tree.sub_rows(id, SubRowGroup::Effects) {
        out.push(header(LayerRowKey::Effects(id.clone(), None)));
        (0..sub.items.len()).for_each(|i| out.push(item(LayerRowKey::Effects(id.clone(), Some(i)))));
    }
}

/// The closed ancestors of `id`, outermost first, as the opens that reveal it.
fn closed_ancestor_opens<T: LayerTree>(tree: &T, id: &T::Id) -> Vec<OpenChange<T::Id>> {
    let mut opens = Vec::new();
    let mut current = tree.parent(id);
    while let Some(parent) = current {
        if !tree.is_open(&parent) {
            opens.push(OpenChange::new(parent.clone(), true));
        }
        current = tree.parent(&parent);
    }
    opens.reverse();
    opens
}

/// What the pass reveals: the layer to scroll to and the groups to open on the way.
pub(in crate::ui::panel) struct RevealPlan<Id> {
    pub(in crate::ui::panel) target: Option<Id>,
    pub(in crate::ui::panel) opens: Vec<OpenChange<Id>>,
}

impl<Id: Clone> RevealPlan<Id> {
    pub(in crate::ui::panel) fn opened(&self) -> Vec<Id> {
        self.opens.iter().map(|open| open.key.clone()).collect()
    }
}

/// The reveal the app named: with [`Groups::Open`] the layer, past its closed ancestors opened; with [`Groups::Keep`]
/// its outermost closed ancestor, else the layer.
pub(in crate::ui::panel) fn reveal_plan<T: LayerTree>(tree: &T, named: Option<(T::Id, Groups)>) -> RevealPlan<T::Id> {
    let Some((id, groups)) = named else { return RevealPlan { target: None, opens: Vec::new() } };
    let opens = closed_ancestor_opens(tree, &id);
    match groups {
        Groups::Open => RevealPlan { target: Some(id), opens },
        Groups::Keep => RevealPlan { target: Some(opens.into_iter().next().map_or(id, |open| open.key)), opens: Vec::new() },
    }
}

/// Whether a thumbnail click acts on its own and does not select the row. A frame's thumbnails take the clicks a
/// layer thumbnail takes.
pub(in crate::ui::panel) fn thumb_click_replaces_select(part: LayerPart, mods: Mods, info: &LayerInfo) -> bool {
    let on_mask = matches!(part, LayerPart::LayerMask | LayerPart::VectorMask | LayerPart::FilterMask);
    if mods.cmd {
        return on_mask || info.thumb_loads_selection;
    }
    if on_mask { mods.shift || mods.alt } else { mods.alt && !mods.shift }
}

/// The part the thumbnail `which` of the row `key` shows: a Smart Filters row's is the filter mask.
pub(super) fn thumb_part<Id>(key: &LayerRowKey<Id>, info: &LayerInfo, which: ThumbTarget) -> LayerPart {
    match which {
        ThumbTarget::First if matches!(key, LayerRowKey::Filters(_, None)) => LayerPart::FilterMask,
        which => info.thumb_shows(which).unwrap_or(LayerPart::Pixels),
    }
}

/// The readers of the eye and lock sweeps, kept across passes while the pointer is held.
#[derive(Clone)]
pub(in crate::ui::panel) struct ToggleSweeps {
    eye: SweepApply,
    lock: SweepApply,
}

impl ToggleSweeps {
    /// The readers for `look`. The eye shows only the pressed layer on Alt; the lock column ignores Alt. Under
    /// `ColorBar` the eye claims Cmd and Cmd+Alt and the lock claims Alt, for the host's Outline, Outline Others and
    /// Lock Others.
    pub(in crate::ui::panel) fn for_look(look: LayerRowLook) -> Self {
        match look {
            LayerRowLook::EyeLabel => ToggleSweeps { eye: SweepApply::show_only(), lock: SweepApply::new() },
            LayerRowLook::ColorBar => ToggleSweeps {
                eye: SweepApply::show_only().claims(Mods::CMD).claims(Mods { cmd: true, alt: true, ..Mods::NONE }),
                lock: SweepApply::new().claims(Mods::ALT),
            },
        }
    }

    /// The sweep reader of `column`.
    pub(super) fn of(&mut self, column: LayerColumn) -> &mut SweepApply {
        if column == LayerColumn::Visibility { &mut self.eye } else { &mut self.lock }
    }
}
