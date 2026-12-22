//! `Adjust` and `TokenAdjust`: an app's changes to a component's style and to the tokens of a scope, starting from the
//! shared ones.

use super::cx::StyleCx;
use super::look::ComponentStyle;
use crate::contract::{MemoKey, MemoProps};
use crate::runtime::env::{EnvValue, StyleValue};
use std::any::{Any, TypeId};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A named change to the style `S` of a component. It runs after the component's own style function, so whatever it
/// leaves alone keeps following the theme, the density and later changes to the shared look. Take values from the
/// tokens in `StyleCx` where one fits, so the change holds in every theme.
///
/// An app declares it once, as a `static`, and applies it where it needs it:
///
/// - `Looks::adjust(&TIGHT)`: every component with that style, in the whole app.
/// - `Overrides::adjust(&TIGHT)` in `with_env`: everything shown inside, the parts of composites included.
/// - `Props::adjust(&TIGHT)`: one instance.
///
/// They run in that order, each on what the one before it made.
///
/// ```ignore
/// static TIGHT: Adjust<ButtonStyle> = Adjust::new("myapp.tight-button", |style, _| {
///     style.metrics.gap = 2.0;
/// });
/// ```
pub struct Adjust<S: 'static> {
    id: &'static str,
    apply: fn(&mut S, &StyleCx<'_>),
}

impl<S: ComponentStyle> Adjust<S> {
    /// The change `apply`, named `id`: `"app.name"`, unique in the app. Styles are cached by the id, so `apply` reads
    /// nothing but the style and the `StyleCx`.
    pub const fn new(id: &'static str, apply: fn(&mut S, &StyleCx<'_>)) -> Self {
        Adjust { id, apply }
    }
}

impl<S> std::fmt::Debug for Adjust<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Adjust({})", self.id)
    }
}

/// A named change to the resolved tokens of a scope: everything shown in it, the layers opened from it and the styles
/// whose fields are closed read the changed tokens. It runs after the theme, the density and the contrast pass, so
/// take one token's value for another rather than a literal where one fits.
///
/// ```ignore
/// static QUIET: TokenAdjust = TokenAdjust::new("myapp.quiet", |tokens| tokens.color.text.normal = tokens.color.text.muted);
/// with_env(ui, |o| { o.adjust_tokens(&QUIET); }, |ui| status.show(ui));
/// ```
pub struct TokenAdjust {
    id: &'static str,
    apply: fn(&mut craft_theme::Tokens),
}

impl TokenAdjust {
    /// The change `apply`, named `id`: `"app.name"`, unique in the app. Tokens are cached by the id, so `apply` reads
    /// nothing but the tokens.
    pub const fn new(id: &'static str, apply: fn(&mut craft_theme::Tokens)) -> Self {
        TokenAdjust { id, apply }
    }

    /// Runs the change on `tokens`.
    pub(crate) fn run(&self, tokens: &mut craft_theme::Tokens) {
        (self.apply)(tokens);
    }
}

impl PartialEq for TokenAdjust {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for TokenAdjust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TokenAdjust({})", self.id)
    }
}

mod sealed {
    pub trait Sealed {}
    impl<S: super::ComponentStyle> Sealed for super::Adjust<S> {}
}

/// An `Adjust` of any style, which the scopes and the pipeline hold. Only `Adjust` implements it.
pub trait AnyAdjust: sealed::Sealed + std::fmt::Debug + Send + Sync + 'static {
    /// The id.
    fn id(&self) -> &'static str;
    /// The style type it changes.
    #[doc(hidden)]
    fn style_type(&self) -> TypeId;
    #[doc(hidden)]
    fn apply_to(&self, style: &mut dyn Any, cx: &StyleCx<'_>);
}

impl<S: ComponentStyle> AnyAdjust for Adjust<S> {
    fn id(&self) -> &'static str {
        self.id
    }

    fn style_type(&self) -> TypeId {
        TypeId::of::<S>()
    }

    fn apply_to(&self, style: &mut dyn Any, cx: &StyleCx<'_>) {
        if let Some(style) = style.downcast_mut::<S>() {
            (self.apply)(style, cx);
        }
    }
}

/// The hash an instance's adjustment folds into the style key.
pub(crate) fn key_of(adjust: &dyn AnyAdjust) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (adjust.id(), adjust.style_type()).hash(&mut hasher);
    hasher.finish()
}

/// The adjustments the scopes around a component set, outermost first.
#[derive(Clone, Default)]
pub(crate) struct Adjustments(Arc<Vec<&'static dyn AnyAdjust>>);

impl Adjustments {
    /// These adjustments with `added` after them.
    pub(crate) fn with(&self, added: &[&'static dyn AnyAdjust]) -> Self {
        Adjustments(Arc::new(self.0.iter().chain(added).copied().collect()))
    }

    /// Runs those for `S` on `style`.
    pub(crate) fn run<S: ComponentStyle>(&self, style: &mut S, cx: &StyleCx<'_>) {
        run(&self.0, style, cx);
    }
}

/// Runs the members of `list` for `S` on `style`, in order.
pub(crate) fn run<S: ComponentStyle>(list: &[&'static dyn AnyAdjust], style: &mut S, cx: &StyleCx<'_>) {
    for adjust in list.iter().filter(|adjust| adjust.style_type() == TypeId::of::<S>()) {
        adjust.apply_to(style, cx);
    }
}

impl PartialEq for Adjustments {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (self.0.len() == other.0.len() && self.0.iter().zip(&*other.0).all(|(a, b)| key_of(*a) == key_of(*b)))
    }
}

impl Hash for Adjustments {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.len().hash(state);
        for adjust in &*self.0 {
            key_of(*adjust).hash(state);
        }
    }
}

impl MemoProps for Adjustments {
    fn key(&self, key: &mut MemoKey) {
        for adjust in &*self.0 {
            key.feed_hash(&key_of(*adjust));
        }
    }
}

impl EnvValue for Adjustments {
    const AFFECTS_STYLE: bool = true;

    fn root() -> Self {
        Adjustments::default()
    }

    fn style_hash(&self) -> Option<u64> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        Some(hasher.finish())
    }
}

impl StyleValue for Adjustments {}
