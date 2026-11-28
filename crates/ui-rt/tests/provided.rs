//! Trials for provided values ([`BuildCx::provide`], [`BuildCx::provided`]): a lookup follows each node's link to the
//! nearest provider above it, and the links follow providers that come and go.

use std::cell::RefCell;
use std::rc::Rc;

use craft_ui_rt::record::RecordingRenderer;
use craft_ui_rt::{BuildCx, Driver, Element, Runtime, State, Vec2};

use super::common::{MAIN, TestPlatform, tokens};

#[derive(Clone)]
struct Marker(u32);

/// One level of a chain of nodes: it provides a `Marker` of its depth while `provide_at` names it, and the level at
/// depth 0 reads the nearest marker in its build. The level at depth 2 is keyed by `generation`, so a new generation
/// makes it and the levels under it anew.
struct Level {
    depth: u32,
    provide_at: State<Option<u32>>,
    generation: State<u32>,
    seen: Rc<RefCell<Vec<Option<u32>>>>,
}

impl Element for Level {
    type Output = ();
    type Local = ();

    fn props_key(&self) -> u64 {
        u64::from(self.depth)
    }

    fn init(&self, _: &mut BuildCx<'_>) {}

    fn build(&self, _: &mut (), cx: &mut BuildCx<'_>) {
        if self.provide_at.get(cx) == Some(self.depth) {
            cx.provide(Marker(self.depth));
        }
        let generation = self.generation.get(cx);
        if self.depth == 0 {
            self.seen.borrow_mut().push(cx.provided::<Marker>().map(|marker| marker.0));
            return;
        }
        let child = Level { depth: self.depth - 1, provide_at: self.provide_at, generation: self.generation, seen: Rc::clone(&self.seen) };
        match self.depth - 1 {
            2 => cx.keyed(generation, |cx| cx.child(child)),
            _ => cx.child(child),
        }
    }
}

#[test]
fn a_lookup_finds_the_nearest_provider_as_providers_start_and_go() {
    let mut rt = Runtime::new(tokens());
    let provide_at = rt.store_mut().create(None);
    let generation = rt.store_mut().create(0u32);
    let seen = Rc::new(RefCell::new(Vec::new()));
    rt.set_root(MAIN, Level { depth: 8, provide_at, generation, seen: Rc::clone(&seen) });
    let mut driver = Driver::new(rt, TestPlatform::new(Vec2::new(200.0, 200.0), 1.0), RecordingRenderer::default());
    driver.step(0.0);
    let last = |seen: &Rc<RefCell<Vec<Option<u32>>>>| seen.borrow().last().copied().flatten();
    assert_eq!(last(&seen), None, "no level provides a marker");
    provide_at.set(&mut driver.runtime, Some(6));
    driver.step(1.0);
    assert_eq!(last(&seen), Some(6), "the leaf finds the marker a level far above it starts to provide");
    provide_at.set(&mut driver.runtime, Some(2));
    driver.step(2.0);
    assert_eq!(last(&seen), Some(2), "a nearer level that starts providing takes over from the one the leaf found before");
    provide_at.set(&mut driver.runtime, None);
    generation.set(&mut driver.runtime, 1);
    driver.step(3.0);
    assert_eq!(last(&seen), Some(6), "when the nearer provider goes, the leaf finds the one above it again");
}
