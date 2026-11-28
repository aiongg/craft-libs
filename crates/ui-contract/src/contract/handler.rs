//! Handlers on nodes (api-redesign 2.1-2.3): what a component's typed setters (`Props::on_click`,
//! `TextField::on_commit`) store. A component carries them in its `Common`; every show that reaches its node moves
//! them into the node, so the node holds what the last show that reached it captured. An instance calls one at event
//! time ([`HandleCx::call`](super::HandleCx::call)); a run or delivery visit calls one after its build pass
//! ([`CxCore::call`](super::CxCore::call)). Either way the handler runs with the app the host lends, as `&mut`.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::rc::Rc;

use craft_ui_rt::{NodeId, Runtime};

use super::Act;
use super::Activation;

/// The event of [`Props::on_click`](super::Props::on_click): the component was activated (a click, Enter or Space,
/// an AccessKit click).
#[derive(Clone, Copy, Debug)]
pub struct Click {
    pub activation: Activation,
}

/// The event of a value component's commit handler (`TextField::on_commit`): the value an edit ended with.
#[derive(Clone, Debug)]
pub struct Commit<T>(pub T);

/// The event of a text component's change handler (`TextField::on_change`): its text after an edit, at each keystroke.
#[derive(Clone, Debug)]
pub struct TextChange(pub String);

/// A stored handler for events of type `E`, over the app behind `dyn Any`.
type Erased<E> = Rc<RefCell<dyn FnMut(&mut Act<'_, dyn Any>, E)>>;

struct Slot {
    event: TypeId,
    app: TypeId,
    app_name: &'static str,
    /// An `Erased<E>` for the slot's event type.
    handler: Rc<dyn Any>,
}

/// The handlers a component carries, one per event type.
#[derive(Clone, Default)]
pub struct Handlers(Vec<Rc<Slot>>);

impl std::fmt::Debug for Handlers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter().map(|slot| slot.app_name)).finish()
    }
}

impl Handlers {
    /// Sets the handler for `E` over the app `A`, replacing an earlier one for `E`.
    pub fn set<A: 'static, E: 'static>(&mut self, mut handler: impl FnMut(&mut Act<'_, A>, E) + 'static) {
        let erased: Erased<E> = Rc::new(RefCell::new(move |act: &mut Act<'_, dyn Any>, event: E| handler(&mut act.typed::<A>(), event)));
        let event = TypeId::of::<E>();
        self.0.retain(|slot| slot.event != event);
        self.0.push(Rc::new(Slot { event, app: TypeId::of::<A>(), app_name: std::any::type_name::<A>(), handler: Rc::new(erased) }));
    }

    /// Sets the handler for `F` to call `from`'s handler for `E` with `map(event)`: a component that reports its
    /// members' events through one handler of its own (a footer's pick) hands each member its share. Nothing is set
    /// when `from` has no handler for `E`.
    pub fn forward<E: 'static, F: 'static>(&mut self, from: &Handlers, map: impl Fn(F) -> E + 'static) {
        let Some(slot) = from.0.iter().find(|slot| slot.event == TypeId::of::<E>()) else { return };
        let Some(inner) = from.get::<E>() else { return };
        let erased: Erased<F> = Rc::new(RefCell::new(move |act: &mut Act<'_, dyn Any>, event: F| (inner.borrow_mut())(act, map(event))));
        let event = TypeId::of::<F>();
        let forwarded = Slot { event, app: slot.app, app_name: slot.app_name, handler: Rc::new(erased) };
        self.0.retain(|slot| slot.event != event);
        self.0.push(Rc::new(forwarded));
    }

    pub(crate) const fn new() -> Handlers {
        Handlers(Vec::new())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a handler for `E` is set.
    pub(crate) fn has<E: 'static>(&self) -> bool {
        self.0.iter().any(|slot| slot.event == TypeId::of::<E>())
    }

    fn get<E: 'static>(&self) -> Option<Erased<E>> {
        let slot = self.0.iter().find(|slot| slot.event == TypeId::of::<E>())?;
        slot.handler.downcast_ref::<Erased<E>>().cloned()
    }

    /// Checks every handler's app type against the app the host lends: a handler written for another app type is a
    /// panic when its component is first built, not when it is first called.
    pub(crate) fn check(&self, rt: &Runtime) {
        let lent = rt.lent_type();
        if let Some(slot) = self.0.iter().find(|slot| slot.app != lent) {
            panic!("a handler takes the app as {}, but the host lends another app type", slot.app_name);
        }
    }

    /// Runs the handler for `E` with `event` and `act`'s app now: a handler that maps its own event onto another's (a
    /// pattern's list maps its `CollectionEvent` to the pattern's event at event time). False when there is none.
    pub fn run<A: 'static, E: 'static>(&self, act: &mut Act<'_, A>, event: E) -> bool {
        let Some(handler) = self.get::<E>() else { return false };
        (handler.borrow_mut())(&mut act.erased(), event);
        true
    }

    /// The call of the handler for `E` with `event`, from `node`; `None` when there is none.
    pub(crate) fn call<E: 'static>(&self, event: E, node: NodeId) -> Option<craft_ui_rt::Call> {
        let handler = self.get::<E>()?;
        Some(Box::new(move |app: &mut dyn Any, rt: &mut Runtime| {
            let mut act = Act::new(app, rt, (None, Some(node)));
            (handler.borrow_mut())(&mut act, event);
        }))
    }
}
