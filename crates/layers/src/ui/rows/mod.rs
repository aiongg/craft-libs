//! `BlendRows`: Blend mode, Opacity, Lock and Fill as one block.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{ColumnWidth, EditEvent, EditEvents, IconId};
use craft_theme::ControlSize;
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Entry, Gap, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing, TooltipSpec};
use craft_ui::form::Field;
use craft_ui::layout::ColumnGroup;
use craft_ui::layout_components::{Grid, Row};
use craft_ui::pickers::{Select, SelectLook};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::text::NumberField;
use egui::{Response, Ui};

use super::tree::{LayerProperties, LockKind};

/// An edit of the active layer's properties, which the app applies to every selected layer (the
/// Background left out of a multi-layer change, as PhotoCraft).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum LayerPropertyEdit {
    /// The blend mode, by the app's key. While the list is open the hovered mode is proposed
    /// (`Update`, which the app previews on the canvas) and closing the list without a pick is a
    /// `Cancel`; a pick in the list commits, and an arrow key or a wheel notch over the closed
    /// select is a `Set`.
    Blend(EditEvent<String>),
    /// Opacity, 0 to 100: a scrub or slider drag is a gesture (`Begin`, `Update`, `Commit` or
    /// `Cancel`, Escape restores), typing, an arrow step and a wheel step are `Set`.
    Opacity(EditEvent<f64>),
    /// Fill, 0 to 100, as Opacity.
    Fill(EditEvent<f64>),
    /// A lock button: the lock `kind` asks to be `on`.
    #[non_exhaustive]
    Lock {
        /// The lock.
        kind: LockKind,
        /// The state asked for.
        on: bool,
    },
}

craft_ui::words! {
    /// The words of the blend, opacity, lock and fill rows.
    pub struct BlendRowsWords {
        /// The blend select's name.
        blend_mode: "blendRows.blendMode" = "Blend Mode";
        /// The caption and name of the Opacity field.
        opacity: "blendRows.opacity" = "Opacity";
        /// The caption and name of the Fill field.
        fill: "blendRows.fill" = "Fill";
        /// The caption before the lock buttons.
        lock: "blendRows.lock" = "Lock";
        /// The lock buttons' tooltips and names, in [`LockKind::ALL`] order.
        lock_transparency: "blendRows.lockTransparency" = "Lock transparent pixels";
        lock_pixels: "blendRows.lockPixels" = "Lock image pixels";
        lock_position: "blendRows.lockPosition" = "Lock position";
        lock_artboard: "blendRows.lockArtboard" = "Prevent auto-nesting in and out of Artboards and Frames";
        lock_all: "blendRows.lockAll" = "Lock all";
        /// Why Lock transparent pixels is disabled while Lock image pixels is on.
        transparency_included: "blendRows.lockTransparencyIncluded" = "Included in Lock image pixels";
        /// Why a lock is disabled while Lock all is on.
        all_included: "blendRows.lockAllIncluded" = "Included in Lock all";
        /// Why the controls are disabled with no layer.
        no_layer: "blendRows.noLayer" = "No layer is selected";
        /// Why the blend mode, Opacity and Fill are disabled on the Background.
        background: "blendRows.background" = "The Background layer has no blend mode, opacity or fill";
        /// Why a host has temporarily disabled a control.
        unavailable: "blendRows.unavailable" = "This control is unavailable";
        /// Why the lock buttons are disabled in a document that takes no locks.
        locks_unavailable: "blendRows.locksUnavailable" = "Locks are not available in this color mode";
    }
}

/// Blend mode, Opacity, Lock and Fill as one block: the two rows above the Layers panel's list,
/// usable alone (a Properties panel).
///
/// - **Row 1**: the blend [`Select`] with `blend_modes` and their separators, then Opacity as a
///   percent field with its pop-up slider. A wheel notch over the closed select steps one mode;
///   hovering a mode in the open list proposes it (`LayerPropertyEdit::Blend` with an `Update`).
/// - **Row 2** (with [`locks`](Self::locks)): five small toggle buttons that touch, in [`LockKind::ALL`] order beside
///   their "Lock" caption, then Fill as Opacity's field. Lock image pixels disables Lock transparent pixels. Lock
///   all shows the other four on and disabled.
/// - **Caption**: a drag on the "Opacity" or "Fill" caption scrubs its field.
/// - **States**: with no properties the rows show Normal, 100 %, unlocked, all disabled with a
///   reason. With `editable` false (the Background) the select, Opacity and Fill are disabled with
///   a reason; the locks stay. With `locks_enabled` false the five lock buttons are disabled with a reason.
///   The host can disable Fill alone with [`Self::fill_enabled`], or the Lock caption and buttons with [`Self::lock_buttons_enabled`].
/// - **Values**: the app passes its value back each pass; a field shows the value it is given.
/// - **Keyboard**: each control is a Tab stop; the fields take arrows (with Shift by 10) and
///   typing; Escape during a scrub cancels it. Tab or Shift+Tab in Opacity or Fill commits the typed value and moves to
///   the other field with its text selected, so the two fields form a cycle of their own. This holds while both fields
///   are editable and shown and the layer is not a group and has no lock on; otherwise Tab keeps the panel's order.
/// - **Typing**: a typed value applies only when the field commits (Tab, Enter, leaving it); Escape drops it.
/// - **Pointer**: a click in a field's value puts the caret at the click; a double-click or a click on the caption
///   selects the whole value.
#[must_use = "show the rows with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct BlendRows<'a> {
    properties: Option<&'a LayerProperties>,
    blend_modes: &'a [Entry<String>],
    /// Whether the Lock and Fill row shows; the default is true.
    #[prop]
    locks: bool,
    /// Keeps disabled percent fields out of the keyboard path for a lone Background layer.
    #[prop(vis = "pub(super)")]
    background_percent_hover_only: bool,
    /// Whether the controls can be edited while their values remain visible. Defaults to true.
    #[prop]
    enabled: bool,
    /// Whether the lock buttons accept edits independently of blend mode, opacity and fill. Defaults to true.
    #[prop]
    lock_buttons_enabled: bool,
    /// Whether Fill accepts edits independently of blend mode and Opacity. Defaults to true.
    #[prop]
    fill_enabled: bool,
}

/// What [`BlendRows::show`] returns.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edits"]
pub struct BlendRowsOutput {
    /// The block.
    pub response: Response,
    /// The edits of this pass, in order.
    pub events: Vec<LayerPropertyEdit>,
}

impl Outcome for BlendRowsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<'a> BlendRows<'a> {
    /// The rows for the active layer's `properties` (`None`: no active layer), offering
    /// `blend_modes`.
    pub fn new(properties: Option<&'a LayerProperties>, blend_modes: &'a [Entry<String>]) -> Self {
        Self {
            properties,
            blend_modes,
            locks: true,
            background_percent_hover_only: false,
            enabled: true,
            lock_buttons_enabled: true,
            fill_enabled: true,
        }
    }

    /// Draws the rows over the available width.
    pub fn show(self, ui: &mut Ui) -> BlendRowsOutput {
        let Self { properties, blend_modes, locks, background_percent_hover_only, enabled, lock_buttons_enabled, fill_enabled } = self;
        let editable = properties.is_some_and(|held| held.editable);
        // A host that turns the whole block off explains every control with that.
        let off = (properties.is_some() && !enabled).then(|| Env::of(ui).words::<BlendRowsWords>().unavailable.clone());
        let part = |control: LayerControl<'a>| match &off {
            Some(reason) => control.reason(reason.clone()),
            None => control,
        };
        let percent = |control: LayerControl<'a>| part(control).percent_hover_only(background_percent_hover_only);

        let mut events = Vec::new();
        let (mut opacity, mut fill) = (None, None);
        // Keep the percentages in one column when there is room. A narrow dock stacks the cells
        // at their measured minimum widths, so neither label nor editor is pushed past its edge. The
        // blend select is fitted, with no field-length floor, so the first column's least is the
        // lock strip and the grid stacks only where that and the percentage column do not fit.
        const COLUMNS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::Content];
        let block = Grid::new(COLUMNS).fill_width().gap(Gap::Item).enabled(enabled).show(ui, |ui, _| {
            events.extend(part(LayerControl::blend_mode(properties, blend_modes)).show(ui).events);
            let shown = percent(LayerControl::opacity(properties)).show(ui);
            events.extend(shown.events);
            opacity = Some((shown.response.id, shown.left_by_tab));
            if !locks {
                return;
            }
            events.extend(part(LayerControl::locks(properties)).enabled(lock_buttons_enabled).show(ui).events);
            let shown = percent(LayerControl::fill(properties)).enabled(fill_enabled).show(ui);
            events.extend(shown.events);
            fill = Some((shown.response.id, shown.left_by_tab));
        });
        // Tab and Shift+Tab off one of the two fields go to the other, not to the next stop in the panel. A group or a
        // layer with a lock on keeps the panel's Tab order.
        let cycles = editable && fill_enabled && properties.is_some_and(|held| !held.group && !held.locks.any());
        if let (true, Some((opacity, off_opacity)), Some((fill, off_fill))) = (cycles, opacity, fill) {
            if off_opacity {
                focus::request(ui.ctx(), FocusTarget::Id(fill));
            } else if off_fill {
                focus::request(ui.ctx(), FocusTarget::Id(opacity));
            }
        }
        BlendRowsOutput { response: block.output, events }
    }
}

/// Which control a [`LayerControl`] is.
#[derive(Clone, Copy)]
enum Control<'a> {
    BlendMode(&'a [Entry<String>]),
    Opacity,
    Locks,
    Fill,
}

/// One control of the active layer's blend rows by itself: the blend mode, Opacity, the locks or Fill, for an app that
/// arranges them its own way. [`BlendRows`] is the four of them in a grid, with Tab going between Opacity and Fill.
///
/// ```ignore
/// Row::new().show(ui, |ui, _| {
///     let opacity = LayerControl::opacity(properties).show(ui);
///     let fill = LayerControl::fill(properties).enabled(!quick_mask).show(ui);
///     app.apply(opacity.events.into_iter().chain(fill.events));
/// });
/// ```
///
/// With no `properties`, or on a Background layer for all but the locks, a control shows its value, takes no edit and
/// says why in its tooltip.
///
/// Experimental: it may change in any release.
#[must_use = "show the control with `show`"]
pub struct LayerControl<'a> {
    control: Control<'a>,
    properties: Option<&'a LayerProperties>,
    enabled: bool,
    reason: Option<Label>,
    percent_hover_only: bool,
}

/// What [`LayerControl::show`] returns.
///
/// Experimental: it may change in any release.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edits"]
pub struct LayerControlOutput {
    /// The control: the select, the field's editor or the row of lock buttons.
    pub response: Response,
    /// The edits of this pass, in order.
    pub events: Vec<LayerPropertyEdit>,
    /// Tab or Shift+Tab moved the focus off an Opacity or Fill field in this pass.
    pub left_by_tab: bool,
}

impl<'a> LayerControl<'a> {
    fn new(control: Control<'a>, properties: Option<&'a LayerProperties>) -> Self {
        LayerControl { control, properties, enabled: true, reason: None, percent_hover_only: false }
    }

    /// The blend mode select, offering `blend_modes`.
    pub fn blend_mode(properties: Option<&'a LayerProperties>, blend_modes: &'a [Entry<String>]) -> Self {
        Self::new(Control::BlendMode(blend_modes), properties)
    }

    /// The Opacity caption, which scrubs, and its percent field with the pop-up slider.
    pub fn opacity(properties: Option<&'a LayerProperties>) -> Self {
        Self::new(Control::Opacity, properties)
    }

    /// The Lock caption and the five lock buttons.
    pub fn locks(properties: Option<&'a LayerProperties>) -> Self {
        Self::new(Control::Locks, properties)
    }

    /// The Fill caption, which scrubs, and its percent field with the pop-up slider.
    pub fn fill(properties: Option<&'a LayerProperties>) -> Self {
        Self::new(Control::Fill, properties)
    }

    /// Takes edits (default on). Off, the control shows its value greyed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Why the control takes no edits, in its tooltip, in place of the default words.
    pub fn reason(mut self, reason: impl Into<Label>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// Keeps a disabled percent field out of the keyboard path: its reason shows on hover alone.
    fn percent_hover_only(mut self, on: bool) -> Self {
        self.percent_hover_only = on;
        self
    }

    /// Draws the control.
    pub fn show(self, ui: &mut Ui) -> LayerControlOutput {
        let words = Env::of(ui).words::<BlendRowsWords>();
        let fallback = LayerProperties::new("normal");
        let props = self.properties.unwrap_or(&fallback);
        match self.control {
            Control::BlendMode(modes) => {
                let (enabled, reason) = self.edits(&words);
                let name = words.blend_mode.clone();
                let picked = Select::new(name.clone(), Bind::given(props.blend_key.clone()), modes)
                    .preview()
                    .look(SelectLook::Fitted)
                    .sizing(Sizing::FillWidth)
                    .enabled(enabled)
                    .tooltip(TooltipSpec::new(name).disabled_text(reason))
                    .show(ui);
                let events = picked.events.into_iter().map(LayerPropertyEdit::Blend).collect();
                LayerControlOutput { response: picked.response, events, left_by_tab: false }
            }
            Control::Opacity => self.show_percent(ui, &words, &words.opacity, props.opacity, LayerPropertyEdit::Opacity),
            Control::Fill => self.show_percent(ui, &words, &words.fill, props.fill, LayerPropertyEdit::Fill),
            Control::Locks => self.show_locks(ui, &words, props),
        }
    }

    /// Whether the control takes edits, and why it doesn't when it doesn't.
    fn edits(&self, words: &BlendRowsWords) -> (bool, Label) {
        let editable = self.properties.is_some_and(|held| held.editable);
        let reason = match &self.reason {
            Some(reason) => reason,
            None if self.properties.is_none() => &words.no_layer,
            None if editable && !self.enabled => &words.unavailable,
            None => &words.background,
        };
        (editable && self.enabled, reason.clone())
    }

    fn show_percent(
        &self,
        ui: &mut Ui,
        words: &BlendRowsWords,
        caption: &Label,
        value: f64,
        edit: fn(EditEvent<f64>) -> LayerPropertyEdit,
    ) -> LayerControlOutput {
        let (enabled, reason) = self.edits(words);
        let tooltip = if self.percent_hover_only && !self.properties.is_some_and(|held| held.editable) {
            // A disabled-text reason keeps an editor focusable. The Background values only need a hover explanation.
            TooltipSpec::new(reason)
        } else {
            TooltipSpec::new(caption.clone()).disabled_text(reason)
        };
        let field = percent_field(ui, caption, value, enabled, tooltip);
        LayerControlOutput { response: field.response, events: field.edits.into_iter().map(edit).collect(), left_by_tab: field.left_by_tab }
    }

    fn show_locks(&self, ui: &mut Ui, words: &BlendRowsWords, props: &LayerProperties) -> LayerControlOutput {
        let live = self.properties.is_some();
        let otherwise = match &self.reason {
            Some(reason) => reason,
            None if live => &words.unavailable,
            None => &words.no_layer,
        };
        let mut events = Vec::new();
        // Measure the lock strip with its own caption, independently of the Grid's field labels.
        let strip = Row::new().show(ui, |ui, _| {
            ColumnGroup::barrier(ui, |ui| {
                Field::new(words.lock.clone()).sizing(Sizing::Content).enabled(self.enabled).show(ui, |ui, _| {
                    Row::new().gap(Gap::None).show(ui, |ui, _| {
                        let names = [&words.lock_transparency, &words.lock_pixels, &words.lock_position, &words.lock_artboard, &words.lock_all];
                        let icons = ["grid", "brush", "move", "scan", "lock"];
                        for ((kind, name), icon) in LockKind::ALL.into_iter().zip(names).zip(icons) {
                            let held = props.locks;
                            let included = kind != LockKind::All && held.all;
                            let unavailable = live && !props.locks_enabled;
                            let reason = if unavailable {
                                Some(&words.locks_unavailable)
                            } else if included {
                                Some(&words.all_included)
                            } else if kind == LockKind::Transparency && held.pixels {
                                Some(&words.transparency_included)
                            } else {
                                None
                            };
                            let disabled_reason = reason.unwrap_or(otherwise);
                            let name = name.clone();
                            let button = ToggleButton::new(name.clone(), Bind::given(held.get(kind) || included))
                                .icon(IconId::new(icon))
                                .icon_only()
                                .size(ControlSize::Sm)
                                .enabled(live && self.enabled && reason.is_none())
                                .tooltip(TooltipSpec::new(name).disabled_text(disabled_reason.clone()));
                            // Where the document takes no locks a screen reader hears why, not only the tooltip.
                            let button = if unavailable { button.description(words.locks_unavailable.as_str()) } else { button };
                            let button = button.show(ui);
                            if let Some(on) = button.value() {
                                events.push(LayerPropertyEdit::Lock { kind, on: *on });
                            }
                        }
                    });
                });
            });
        });
        LayerControlOutput { response: strip.output, events, left_by_tab: false }
    }
}

/// What [`percent_field`] returns.
struct PercentField {
    /// The field's edits of this pass.
    edits: EditEvents<f64>,
    /// The field's editor, for a focus request.
    response: Response,
    /// Tab or Shift+Tab moved the focus off the field in this pass.
    left_by_tab: bool,
}

/// A 0 to 100 % field with its pop-up slider and a caption that scrubs it. It shows and commits whole percents ("70%"),
/// as the reference application's Opacity and Fill do: a typed fraction rounds to the nearest whole percent, and a
/// double-click, which selects a word, selects the whole value (photocraft#19893).
fn percent_field(ui: &mut Ui, caption: &Label, value: f64, enabled: bool, tooltip: TooltipSpec) -> PercentField {
    let shown = Field::new(caption.clone()).side(SideLabel::new().scrub(true)).sizing(Sizing::Content).show(ui, |ui, _| {
        let field = percent_base(caption, value, enabled, tooltip.clone())
            .commit_decimals(0)
            .commit_typed(true)
            // A typed letter never reaches the text, as in the reference application; typed arithmetic still reads.
            .refuse_letters(true)
            .pointer_caret_on_focus(true)
            .popup_slider(PERCENT)
            .show(ui);
        let (response, left_by_tab) = (field.response.clone(), field.edit.left_by_tab.is_some());
        PercentField { edits: percent_events(field.edit.events, value), response, left_by_tab }
    });
    let (container, inner) = (shown.output, shown.inner);
    inner.unwrap_or_else(|| PercentField { edits: EditEvents::new(), response: container, left_by_tab: false })
}

/// The range of a percent field and of its pop-up slider.
pub(crate) const PERCENT: std::ops::RangeInclusive<f64> = 0.0..=100.0;

/// The 0 to 100 % field `percent_field` shows, without its pop-up slider or its whole-percent commit: a field a drag
/// on it scrubs, named `name`, with `reason`, if any, as its disabled tooltip, for a host that places it itself
/// (`BlendPair`).
pub(crate) fn percent_number(name: &Label, value: f64, enabled: bool, reason: Option<&Label>) -> NumberField<'static> {
    let tip = TooltipSpec::new(name.clone());
    percent_base(
        name,
        value,
        enabled,
        match reason {
            Some(reason) => tip.disabled_text(reason.clone()),
            None => tip,
        },
    )
}

/// The 0 to 100 % field a drag on it scrubs, named `name`, with `tooltip`: what every percent field of the rows shares.
fn percent_base(name: &Label, value: f64, enabled: bool, tooltip: TooltipSpec) -> NumberField<'static> {
    NumberField::new(name.clone(), Bind::given(Some(value)))
        .range(PERCENT)
        .unit_kind(UnitKind::Percent)
        .scrub_by_label()
        .enabled(enabled)
        .tooltip(tooltip)
}

/// The percent field's edits as values: a cleared field keeps `value`.
pub(crate) fn percent_events(events: EditEvents<Option<f64>>, value: f64) -> EditEvents<f64> {
    events.map(|typed| typed.unwrap_or(value))
}
