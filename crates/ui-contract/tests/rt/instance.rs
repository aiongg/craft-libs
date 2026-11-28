//! Retained instances (docs/contract-rt.md 4): an input the instance takes with no output runs nothing and repaints
//! only what it asks for; an output reaches `show()` in one round without running the node.

use craft_behavior::Metrics;
use craft_ui_contract::contract::*;
use craft_ui_contract::style::{ComponentStyle, FocusLook, StyleCx};
use craft_ui_contract::testing::Harness;
use craft_ui_rt::{Gesture, Sense, Vec2};

/// Counts its clicks: the press is taken with a repaint and no output, the release as a click delivers one tap.
#[derive(Component)]
struct Tapper {
    #[common]
    common: Common,
}

#[derive(Clone, Debug, PartialEq, ComponentStyle)]
struct TapperStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
}

#[derive(Default)]
struct Taps;

/// One click the instance took.
struct Tap;

impl Instance for Taps {
    type Out = Tap;

    fn handle(&mut self, input: &NodeInput, cx: &mut HandleCx<'_, '_, Tap>) -> Took {
        match input {
            NodeInput::Pointer { gesture: Gesture::Down { .. }, .. } => cx.repaint(),
            NodeInput::Pointer { gesture: Gesture::Up { click: true, .. }, .. } => cx.deliver(Tap),
            NodeInput::Pointer { .. } => {}
            _ => return Took::No,
        }
        Took::Yes
    }
}

/// The tapper's output: its response and the taps delivered to this `show()`.
struct Tapped {
    response: Response,
    taps: usize,
}

impl Outcome for Tapped {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for Tapper {
    const ROLE: Role = Role::BUTTON;
    type Style = TapperStyle;
    type Output = Tapped;

    fn style(cx: &StyleCx<'_>, _: TapperStyleKey) -> TapperStyle {
        TapperStyle { metrics: Metrics::new(), focus: cx.focus_look() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(24.0)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER | Sense::CLICK
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let _ = cx.core.instance(Taps::default);
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Tapped {
        let taps = cx.core.delivered::<Taps>().len();
        Tapped { response: cx.response.clone(), taps }
    }
}

#[derive(Default)]
struct Count {
    taps: usize,
}

fn view(ui: &mut Ui<'_, '_>, count: &mut Count) {
    count.taps += Show::show(Tapper { common: Common::new() }.label("Tap".to_owned()), ui).taps;
}

#[test]
fn an_input_the_instance_takes_runs_nothing_and_its_output_reaches_show_without_a_run() {
    let mut h = Harness::new_ui_state(view, Count::default());
    h.settle();
    let tap = h.get_by_label("Tap");
    h.press(&tap);
    let pressed = h.last_report();
    assert_eq!((pressed.frame.rounds, pressed.frame.runs), (0, 0), "a press the instance takes builds nothing: {pressed:?}");
    assert_eq!(pressed.frame.painted, 1, "the press repaints the node alone: {pressed:?}");
    h.release(&tap);
    let released = h.last_report();
    assert_eq!(h.state().taps, 1, "the release's tap reaches `show()`");
    assert_eq!(released.frame.rounds, 1, "the delivery takes one round: {released:?}");
    assert_eq!(released.frame.runs, 0, "the delivery runs no component: {released:?}");
}
