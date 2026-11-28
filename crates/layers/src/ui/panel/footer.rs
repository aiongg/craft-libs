//! The footer: `LayersFooterButton`, `LayersFooterAction`, the press menus and the footer drops.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::IconId;
use craft_ui::contract::{Act, Handlers, Id, Reader, Ui, View};
use craft_ui::contract::{PopupKind, Trigger};
use craft_ui::menu::Menu;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::sections::{FooterAction, FooterBar, Pick};

use super::LayersPanelWords;
use super::body::TreeOf;
use super::drag::LayersDrag;
use super::events::LayersEvent;
use crate::ui::tree::LayersFooterState;
use crate::ui::tree::{LayerRowKey, LayerSelection, LayerTree};

/// The footer buttons that take dropped rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LayersFooterButton {
    /// The trash.
    Delete,
    /// New Layer.
    NewLayer,
    /// New Group.
    NewGroup,
}

/// A press on a footer button, with the modifiers held as Photoshop reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LayersFooterAction {
    /// Link the selected layers.
    Link,
    /// New Layer: `ask` (Alt) opens the New Layer dialog, `below` (Cmd/Ctrl) adds below the active layer.
    #[non_exhaustive]
    NewLayer {
        /// Ask for the options first.
        ask: bool,
        /// Add below the active layer.
        below: bool,
    },
    /// New Group: `from_selection` while several layers are selected or Shift is held.
    #[non_exhaustive]
    NewGroup {
        /// Group the selected layers.
        from_selection: bool,
        /// Ask for the options first.
        ask: bool,
        /// Add below the active layer.
        below: bool,
    },
    /// Delete the selected layers; `confirm` unless Alt is held.
    #[non_exhaustive]
    Delete {
        /// Ask before deleting.
        confirm: bool,
    },
    /// Add a mask to the active layer; `invert` (Alt) hides everything.
    #[non_exhaustive]
    AddMask {
        /// The mask starts black.
        invert: bool,
    },
    /// A pick in the adjustment menu.
    Adjustment(String),
    /// A pick in the layer style menu.
    Style(String),
}

impl LayersFooterAction {
    /// A press on Delete; `confirm` asks first (Alt not held).
    pub fn delete(confirm: bool) -> Self {
        Self::Delete { confirm }
    }
}

// The footer's buttons from the end edge, as Photoshop's.
const DELETE: usize = 0;
const LAYER: usize = 1;
const GROUP: usize = 2;
const ADJUSTMENT: usize = 3;
const MASK: usize = 4;
const STYLE: usize = 5;
const LINK: usize = 6;

fn button_at(at: usize) -> Option<LayersFooterButton> {
    match at {
        GROUP => Some(LayersFooterButton::NewGroup),
        LAYER => Some(LayersFooterButton::NewLayer),
        DELETE => Some(LayersFooterButton::Delete),
        _ => None,
    }
}

/// Which drags a button takes: Delete takes any row of the panel's list or a mask thumbnail; New
/// Layer and New Group take layer rows.
pub(super) fn accepts_footer_drop<K>(button: LayersFooterButton, drag: &LayersDrag<K>, list: craft_ui::contract::Id) -> bool {
    if drag.list != list || drag.keys.is_empty() {
        return false;
    }
    match button {
        LayersFooterButton::Delete => true,
        LayersFooterButton::NewLayer | LayersFooterButton::NewGroup => drag.keys.iter().all(LayerRowKey::is_layer),
    }
}

/// What the footer's view and its pick handler take from the panel's last run: the tree accessor and the panel's
/// handlers. One cell of the panel's node, refreshed by each panel run and read when the view runs or a pick arrives, so
/// the view keeps equal props across panel runs.
pub(super) struct FooterFns<A, T: LayerTree> {
    pub(super) tree_of: TreeOf<A, T>,
    pub(super) handlers: Handlers,
}

/// The footer as its own view: it reads the footer's facts through a memo, so a change of them (a first selection, a
/// mask added) runs the footer alone. Its clicks reach the panel's handlers at event time through
/// [`FooterBar::on_pick`]; its drops and the style and adjustment menus come out of its own run.
pub(super) struct FooterView<A, T: LayerTree> {
    pub(super) list: Id,
    pub(super) fns: Rc<RefCell<FooterFns<A, T>>>,
}

impl<A, T: LayerTree> PartialEq for FooterView<A, T> {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list && Rc::ptr_eq(&self.fns, &other.fns)
    }
}

impl<A: 'static, T: LayerTree + 'static> View<A> for FooterView<A, T> {
    fn body(&self, app: &A, ui: &mut Ui<'_, '_>) {
        #[cfg(feature = "screen-testing")]
        super::note_footer_run();
        let (tree_of, handlers) = {
            let fns = self.fns.borrow();
            (fns.tree_of.clone(), fns.handlers.clone())
        };
        let state = ui.memo(app, (), move |app: &A, _: &(), _: &mut Reader<'_>| tree_of(app).footer());
        let words = Env::of(ui).words::<LayersPanelWords>();
        let fns = Rc::clone(&self.fns);
        let on_pick = move |act: &mut Act<'_, A>, pick: Pick| {
            let (tree_of, handlers) = {
                let fns = fns.borrow();
                (fns.tree_of.clone(), fns.handlers.clone())
            };
            let selection = tree_of(&*act.app).selection();
            if let Some(action) = footer_action(pick, &selection) {
                handlers.run(act, LayersEvent::<T::Id>::Footer(action));
            }
        };
        for event in show_footer::<A, T>(ui, self.list, &words, &state, on_pick) {
            ui.call(&handlers, event);
        }
    }
}

/// The action a click on a footer button makes, from the modifiers held and the selection at the click.
fn footer_action<Id>(pick: Pick, selection: &LayerSelection<Id>) -> Option<LayersFooterAction> {
    let mods = pick.mods;
    match pick.at {
        LINK => Some(LayersFooterAction::Link),
        MASK => Some(LayersFooterAction::AddMask { invert: mods.alt }),
        GROUP => {
            let from_selection = (mods.shift || selection.layers.len() > 1) && selection.active.is_some();
            Some(LayersFooterAction::NewGroup { from_selection, ask: mods.alt, below: mods.cmd })
        }
        LAYER => Some(LayersFooterAction::NewLayer { ask: mods.alt, below: mods.cmd }),
        DELETE => Some(LayersFooterAction::Delete { confirm: !mods.alt }),
        _ => None,
    }
}

/// Shows the footer's buttons and menus; returns the drops and menu picks of this run. Clicks go to `on_pick`.
fn show_footer<A: 'static, T: LayerTree>(
    ui: &mut Ui,
    list: Id,
    words: &LayersPanelWords,
    state: &LayersFooterState,
    on_pick: impl FnMut(&mut Act<'_, A>, Pick) + 'static,
) -> Vec<LayersEvent<T::Id>> {
    let takes = |button: LayersFooterButton| move |drag: &LayersDrag<T::Id>| accepts_footer_drop(button, drag, list);
    let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
    let mask_name = state.mask_label.clone().map_or_else(|| words.add_mask.clone(), craft_ui::runtime::env::Label::from);
    let actions = [
        FooterAction::new(icon("trash"), craft_ui::runtime::env::Label::from(state.delete_label.clone()))
            .enabled(state.delete_enabled)
            .takes_drops_disabled(true)
            .accepts_drops(takes(LayersFooterButton::Delete)),
        FooterAction::new(icon("new_layer"), words.new_layer.clone()).accepts_drops(takes(LayersFooterButton::NewLayer)),
        FooterAction::new(icon("new_folder"), words.new_group.clone()).accepts_drops(takes(LayersFooterButton::NewGroup)),
        FooterAction::new(icon("adjustment_layer"), words.add_adjustment.clone()).popup(PopupKind::Menu),
        FooterAction::new(icon("layer_mask"), mask_name).enabled(state.mask_label.is_some()),
        FooterAction::new(icon("fx"), words.add_style.clone()).popup(PopupKind::Menu),
        FooterAction::new(icon("link_layers"), words.link_layers.clone()).enabled(state.link_enabled),
    ];
    let out = FooterBar::actions(actions).on_pick(on_pick).show_footer(ui);

    let mut events = Vec::new();
    if let Some(dropped) = &out.dropped
        && let (Some(button), Some(drag)) = (button_at(dropped.index), dropped.payload::<LayersDrag<T::Id>>())
    {
        events.push(LayersEvent::FooterDrop { button, rows: drag.keys.clone() });
    }
    if let Some(response) = out.responses.get(STYLE)
        && let Some(chosen) = Menu::new(words.add_style.clone()).opened_by(response, Trigger::Press).pick(ui, &state.style_menu).picked
    {
        events.push(LayersEvent::Footer(LayersFooterAction::Style(chosen)));
    }
    if let Some(response) = out.responses.get(ADJUSTMENT)
        && let Some(chosen) = Menu::new(words.add_adjustment.clone()).opened_by(response, Trigger::Press).pick(ui, &state.adjustment_menu).picked
    {
        events.push(LayersEvent::Footer(LayersFooterAction::Adjustment(chosen)));
    }
    events
}
