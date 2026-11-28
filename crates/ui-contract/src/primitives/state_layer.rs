//! `StateLayer`: the colour the resolver chose, over a shape.

use super::items;
use crate::style::StyleColor;
use craft_ui_rt::Rect;
use craft_ui_rt::{Item, StrokeAlign};
use egui::CornerRadius;

/// How a state layer paints its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum StateLayerKind {
    /// A fill.
    #[default]
    Fill,
    /// An outline inside the rect (thumbnails, tiles).
    Outline,
}

/// The state layer painter.
pub struct StateLayer;

impl StateLayer {
    /// The shape of `color` over `rect`; an outline is `width` wide. A colour that differs between looks is one item
    /// with its colour per look (contract-rt 8).
    pub fn items(kind: StateLayerKind, color: StyleColor, rect: Rect, radius: CornerRadius, width: f32) -> Vec<Item> {
        let item = match kind {
            StateLayerKind::Fill => items::colored(items::rect_filled(rect, radius, color.at_now()), Some(color), None),
            StateLayerKind::Outline => {
                let stroke = items::theme_stroke(width, color, StrokeAlign::Inside);
                items::colored(items::rect(rect, radius, egui::Color32::TRANSPARENT, stroke), None, Some(color))
            }
        };
        vec![item]
    }
}
