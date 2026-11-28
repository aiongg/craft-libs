//! The style layer: the state set and its resolver, style parts and `ComponentStyle`, tokens (`UiTokens`,
//! `StyleCx`), the token-group cache and the style cache.

pub(crate) mod cache;
pub(crate) mod cx;
mod key;
mod look;
mod paint;
mod replacements;
mod span;
mod state;
mod surface;
mod surround;
pub(crate) mod text_measure;
mod tokens;

pub use cache::{Accepted, StyleCaches, accepted_variant};
pub use craft_behavior::{ControlMetrics, Insets, Metrics};
#[doc(hidden)]
pub use craft_theme::GroupValues;
pub use craft_theme::LetterCase;
pub use craft_theme::{FlagMask, Flags, Mix, Resolve, State, StateMix, Stateful, States, TokenGroup, Tokens, TypeRole, Variant};
pub use craft_ui_macros::{ComponentStyle, TokenGroup};
pub use cx::{GlyphRole, StyleCx, VariantParts};
pub(crate) use cx::{MeasuringHost, control_metrics};
pub use key::{EnvKey, Ink, StyleKey};
pub use look::{
    ComponentStyle, Corners, DataColor, FieldLook, FocusLook, IconLook, StyleColor, SurfaceKind, SurfaceLook, TextLook, TrackFill, TrackLook,
};
pub(crate) use look::{LookAt, LooksOf, StyleView, shared_looks};
pub use paint::{
    AutoScrollMarkLook, HandleLook, MarkerLook, ResetMarkLook, ResizeLineLook, RuleKind, RuleLook, RuleWidth, ScrollBarKind, ScrollBarLook,
    resize_line_look,
};
pub(crate) use paint::{auto_scroll_mark_look, min_thumb, scroll_bar_look};
pub use replacements::{DuplicateStyle, StyleReplacements};
pub use span::Span;
pub use state::StateSet;
pub(crate) use state::{
    MAX_FLAG_FACTS, NodeFact, PointerReads, add_fact, look_value, note_fact_read, note_part_read, note_pointer_read, pointer_reads, push_look_values,
    recording_look, with_fact_flags, with_facts,
};
pub use surface::{BandFill, SurfaceEdge, SurfaceStyle};
pub use surround::SurroundLook;
pub use tokens::UiTokens;
pub(crate) use tokens::log_once;

#[doc(hidden)]
pub use cache::resolve_style;
#[doc(hidden)]
pub use paint::color as rgba_color;
#[doc(hidden)]
pub use paint::ink_color;
pub(crate) use paint::{rule_look, scrim_color, state_layer_look};
pub(crate) use surface::{band_color, surface_style};
