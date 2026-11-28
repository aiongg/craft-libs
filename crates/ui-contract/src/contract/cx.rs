//! The context types (1.5): `CxCore`, `Cx`, `BodyCx`, `ItemCx`, `MeasureCx`, `PartsCx` and `PartBuilder`, and the
//! chapter traits implemented on them.

mod access;
mod body;
mod commands;
mod context;
mod drives;
mod edit;
mod focus;
mod item;
mod measure;
mod parts;
mod pointer;
mod scroll;
mod styled;
mod words;

pub use access::Accessible;
pub(crate) use access::apply_field_label;
pub use body::BodyCx;
pub(crate) use body::{BodyOwner, RegionShare};
pub(crate) use context::new_gesture_id;
pub use context::{Activation, ActivationRule, ButtonInstance, Cx, CxCore};
pub(crate) use context::{RecordedText, RunIo, Under, UpdateText, child_env};
pub use edit::Edit;
pub(crate) use edit::gesture_key;
pub use focus::Focus;
pub use item::{ItemCx, ItemOpener};
pub use measure::MeasureCx;
pub(crate) use parts::{Decls, PartExtras, PartKeys, Toggle};
pub use parts::{PartBuilder, PartsCx};
pub use pointer::Pointer;
pub(crate) use pointer::run_cursor;
#[doc(hidden)]
pub use scroll::THUMB;
pub(crate) use scroll::{ScrollDecl, scroll_moves};
pub use styled::Styled;
pub use words::WordSetCx;
