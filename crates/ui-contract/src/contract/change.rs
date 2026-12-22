//! `Change`: an app's options for the components a shared one builds inside.

use super::{Component, Internal, Meta};
use crate::contract::{MemoKey, MemoProps};
use crate::runtime::env::{Env, EnvValue, Label, StyleValue};
use std::any::{Any, TypeId};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A component whose options an app can change from outside. The derive implements it for every component.
pub trait Changeable: Meta {
    /// The function that changes one: it takes the component as its owner built it, and returns it.
    type Change: Copy + Send + Sync + 'static;
}

/// What a change reads besides the component.
#[non_exhaustive]
pub struct ChangeCx<'a> {
    /// The scope the component shows in, for the app's own values.
    pub env: &'a Env,
    /// The component's label, which tells apart several of one type in a dialog.
    pub label: &'a Label,
}

/// Changes the options of every `C` shown in a scope, those a dialog, a panel or another composite builds inside
/// included. It runs on the component as its owner built it, before it is measured and shown, so it calls the setters
/// an app calls on a component of its own.
///
/// ```ignore
/// const EVERY_MODE: Change<Select<String>> = Select::change("myapp.every-mode", |select, _| select.lists_every_option());
/// with_env(ui, |o| { o.change(&EVERY_MODE); }, |ui| BlendPair::new(modes, mode, opacity).show(ui));
/// ```
pub struct Change<C: Changeable> {
    id: &'static str,
    apply: C::Change,
}

impl<C: Changeable> Change<C> {
    /// The change `apply`, named `id`: `"app.name"`, unique in the app. An app calls the component's own `change`,
    /// which takes a closure without types.
    #[doc(hidden)]
    pub const fn new(id: &'static str, apply: C::Change) -> Self {
        Change { id, apply }
    }
}

impl<C: Changeable> std::fmt::Debug for Change<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Change({})", self.id)
    }
}

mod sealed {
    pub trait Sealed {}
    impl<C: super::Changeable> Sealed for super::Change<C> {}
}

/// A `Change` of any component, which the scopes hold. Only `Change` implements it.
pub trait AnyChange: sealed::Sealed + std::fmt::Debug + Send + Sync + 'static {
    #[doc(hidden)]
    fn key(&self) -> u64;
    #[doc(hidden)]
    fn function(&self) -> &dyn Any;
}

impl<C: Changeable + 'static> AnyChange for Change<C> {
    fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (self.id, TypeId::of::<C::Change>()).hash(&mut hasher);
        hasher.finish()
    }

    fn function(&self) -> &dyn Any {
        &self.apply
    }
}

/// The changes the scopes around a component make, outermost first. Its hash is part of the style key, so what was
/// measured without a change is not reused with it.
#[derive(Clone, Default)]
pub(crate) struct Changes(Arc<Vec<&'static dyn AnyChange>>);

impl Changes {
    /// These changes with `added` after them.
    pub(crate) fn with(&self, added: &[&'static dyn AnyChange]) -> Self {
        Changes(Arc::new(self.0.iter().chain(added).copied().collect()))
    }
}

/// `comp` with the changes of `env`. A scope with none costs one read of a flag.
#[inline]
pub(crate) fn changed<C: Component>(comp: C, env: &Env) -> C {
    if env.has_changes { run(comp, env) } else { comp }
}

#[inline(never)]
fn run<C: Component>(mut comp: C, env: &Env) -> C {
    let changes = env.get::<Changes>();
    let label = comp.common(Internal::new()).label.clone();
    for change in &*changes.0 {
        comp = comp.changed(change.function(), &ChangeCx { env, label: &label });
    }
    comp
}

impl PartialEq for Changes {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (self.0.len() == other.0.len() && self.0.iter().zip(&*other.0).all(|(a, b)| a.key() == b.key()))
    }
}

impl Hash for Changes {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.len().hash(state);
        self.0.iter().for_each(|change| change.key().hash(state));
    }
}

impl MemoProps for Changes {
    fn key(&self, key: &mut MemoKey) {
        self.0.iter().for_each(|change| key.feed_hash(&change.key()));
    }
}

impl EnvValue for Changes {
    const AFFECTS_STYLE: bool = true;

    fn root() -> Self {
        Changes::default()
    }

    fn style_hash(&self) -> Option<u64> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        Some(hasher.finish())
    }
}

impl StyleValue for Changes {}
