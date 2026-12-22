//! `Change`: an app's options for the components a shared one builds inside.

use super::{Component, Internal, Meta};
use crate::runtime::env::changes::{AnyChange, Changes, ScopedChange, sealed};
use crate::runtime::env::{Env, Label};
use std::any::{Any, TypeId};
use std::hash::{Hash, Hasher};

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
/// included. It runs once on the component as its owner built it, before it is measured and shown, so it calls the
/// setters an app calls on a component of its own. What its owner sets after measuring it wins over the change.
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

impl<C: Changeable> sealed::Sealed for Change<C> {}

impl<C: Changeable + 'static> AnyChange for Change<C> {
    fn key(&self) -> u64 {
        key_of(self.id, TypeId::of::<C::Change>())
    }

    fn function(&self) -> &dyn Any {
        &self.apply
    }
}

fn key_of(id: &'static str, of: TypeId) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (id, of).hash(&mut hasher);
    hasher.finish()
}

/// A change that alters nothing and counts for every component: in its scope a debug build stops at any component
/// measured before its changes ran, whichever types an app changes. The suite shows each story in one.
#[cfg(feature = "testing")]
#[derive(Debug)]
pub(crate) struct Probe;

/// The [`Probe`] the suite shows stories under.
#[cfg(feature = "testing")]
pub(crate) const PROBE: Probe = Probe;

#[cfg(feature = "testing")]
impl sealed::Sealed for Probe {}

#[cfg(feature = "testing")]
impl AnyChange for Probe {
    fn key(&self) -> u64 {
        key_of("craft.probe", TypeId::of::<Probe>())
    }

    fn function(&self) -> &dyn Any {
        self
    }

    fn probes(&self) -> bool {
        true
    }
}

/// What a component has taken of the changes around it, in its `Common`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Taken {
    /// How many of the scope's changes ran on it.
    ran: usize,
    /// It was measured, so a change that runs on it now would show it at a size it was not measured at. Kept in debug
    /// builds.
    measured: bool,
}

impl Taken {
    pub(crate) const NONE: Taken = Taken { ran: 0, measured: false };
}

/// `comp` with the changes of `env`, each run on it once: a component that was measured with them is shown as it is.
/// Every show and every measure of a component goes through it. A scope with no change costs one read of a flag.
#[inline]
pub(crate) fn changed<C: Component>(comp: C, env: &Env) -> C {
    if env.has_changes { run(comp, env) } else { comp }
}

/// [`changed`] for a component its owner keeps in a slot, to measure it and show it later.
#[inline]
pub(crate) fn change_kept<C: Component>(slot: &mut Option<C>, env: &Env) {
    if env.has_changes {
        *slot = slot.take().map(|comp| run(comp, env));
    }
}

#[inline(never)]
fn run<C: Component>(mut comp: C, env: &Env) -> C {
    let changes = env.get::<Changes>();
    let taken = comp.common(Internal::new()).taken;
    let left = changes.after(taken.ran);
    if left.is_empty() {
        return comp;
    }
    debug_assert!(!taken.measured || !left.iter().any(|scoped| concerns::<C>(scoped)), "{}", unchanged::<C>());
    if left.iter().any(|scoped| C::takes_change(scoped.change.function())) {
        let label = comp.common(Internal::new()).label.clone();
        for scoped in left {
            comp = comp.changed(scoped.change.function(), &ChangeCx { env, label: &label });
        }
    }
    comp.common_mut(Internal::new()).taken = Taken { ran: changes.len(), ..taken };
    comp
}

fn concerns<C: Component>(scoped: &ScopedChange) -> bool {
    scoped.change.probes() || C::takes_change(scoped.change.function())
}

fn unchanged<C>() -> String {
    format!(
        "{} is measured without a `Change` it is shown with: `MeasureCx` takes a component built for the measure by value, and one that is kept takes its changes from `Props::with_changes` before it is measured",
        std::any::type_name::<C>()
    )
}

/// Notes that `comp` is measured in `env`, and stops a debug build when a change of `env` for its type has not run on
/// it: it would be measured without what it is shown with.
pub(crate) fn note_measured<C: Component>(comp: &mut C, env: &Env) {
    if !cfg!(debug_assertions) {
        return;
    }
    let taken = &mut comp.common_mut(Internal::new()).taken;
    taken.measured = true;
    let ran = taken.ran;
    debug_assert!(!env.has_changes || !env.get::<Changes>().after(ran).iter().any(concerns::<C>), "{}", unchanged::<C>());
}

/// How a component reaches a measure: see [`Measured`].
#[derive(Debug)]
pub struct Built;

/// How a component reaches a measure: see [`Measured`].
#[derive(Debug)]
pub struct Lent;

/// How a component reaches a measure: see [`Measured`].
#[derive(Debug)]
pub struct Kept;

/// A component to measure, as [`MeasureCx::child`](super::MeasureCx::child) and [`measure_item`](super::measure_item)
/// take it:
///
/// - by value, one built for the measure. It is measured with the changes the app makes to it (`Change`), as the one
///   built for the show is shown.
/// - as `&mut Option`, one its owner keeps in a slot until it shows it. It takes its changes in the slot, once; an empty
///   slot measures zero.
/// - as `&mut`, one its owner keeps otherwise. It takes its changes from
///   [`Props::with_changes`](super::Props::with_changes) first, so they run once. In a scope that changes its type, a
///   debug build stops at one that did not.
pub trait Measured<C, How> {
    #[doc(hidden)]
    fn measured<R: Default>(self, env: &Env, measure: impl FnOnce(&mut C) -> R) -> R;
}

impl<C: Component> Measured<C, Built> for C {
    fn measured<R: Default>(self, env: &Env, measure: impl FnOnce(&mut C) -> R) -> R {
        measure(&mut changed(self, env))
    }
}

impl<C: Component> Measured<C, Kept> for &mut Option<C> {
    fn measured<R: Default>(self, env: &Env, measure: impl FnOnce(&mut C) -> R) -> R {
        change_kept(self, env);
        self.as_mut().map(measure).unwrap_or_default()
    }
}

impl<C: Component> Measured<C, Lent> for &mut C {
    fn measured<R: Default>(self, _env: &Env, measure: impl FnOnce(&mut C) -> R) -> R {
        measure(self)
    }
}
