//! Legacy entry scopes (docs/contract-rt.md section 2.6): a body of today's form, `fn(&mut App, &mut Ui)`, shown as a
//! restart root. It is a view's node (`rt/view.rs`) whose body takes the lent app mutably: a mark or a delivery under
//! it stops there, and the build pass restarts it alone, so an output reaches the body that showed the component
//! without a run of anything above it. It reruns when a value its last run read changed, never on a version.

use std::any::{Any, TypeId};

use super::ui::Ui;
use super::view::ErasedView;

/// A legacy body, the props of its scope.
type Body<A> = fn(&mut A, &mut Ui<'_, '_>);

/// A legacy scope's kept props: its body.
struct LegacyBody<A: 'static> {
    body: Body<A>,
}

impl<A: 'static> ErasedView for LegacyBody<A> {
    fn same(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Body<A>>().is_some_and(|other| std::ptr::fn_addr_eq(*other, self.body))
    }

    fn body(&self, app: &mut dyn Any, ui: &mut Ui<'_, '_>) {
        let app = app.downcast_mut::<A>().expect("the build pass restarts a legacy scope only with its app's type lent");
        (self.body)(app, ui);
    }
}

impl Ui<'_, '_> {
    /// Shows `body` as a legacy entry scope: a scope that restarts alone with the app the host lends, as a view does,
    /// for a body that still writes the app while it builds. It runs when it is new, `body` is another function, the
    /// env or room it is shown in moved, a value its last run read through `Tracked` (or a store cell) changed, or a
    /// node under it is marked or delivers an output (then it runs to reach that node, and that component's `show()`
    /// returns the output). Plain fields it reads do not rerun it.
    ///
    /// # Panics
    /// At the scope's first build, when `A` is not the lent app's type.
    pub fn legacy<A: 'static>(&mut self, app: &mut A, body: Body<A>) {
        let erase = |body: Body<A>| -> Box<dyn ErasedView> { Box::new(LegacyBody { body }) };
        let wants = (TypeId::of::<A>(), std::any::type_name::<A>());
        self.enter(wants, super::key::type_key::<LegacyBody<A>>(), body, erase, &mut |body, ui| body(&mut *app, ui));
    }
}
