//! `Adjust`: an app changes a component's style from the shared one, in the whole app, in a scope or on one instance.

use craft_host::target::ShellInfo;
use craft_ui::InstallSpec;
use craft_ui::buttons::{Button, ButtonStyle};
use craft_ui::contract::{Looks, Props as _, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::menu::{MenuItem, MenuItemStyle};
use craft_ui::runtime::env::with_env;
use craft_ui::style::{Adjust, LetterCase, TokenAdjust};
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Wider by 40 points at the start edge.
static WIDE: Adjust<ButtonStyle> = Adjust::new("test.wide", |style, _| style.metrics.padding.start += 40.0);
/// Twice as wide a start edge as whatever ran before it left.
static DOUBLE: Adjust<ButtonStyle> = Adjust::new("test.double", |style, _| style.metrics.padding.start *= 2.0);

/// The widths of the buttons `show` puts in a column, in order.
fn widths(show: impl Fn(&mut egui::Ui, &mut Vec<f32>) + 'static) -> Vec<f32> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut widths = Vec::new();
        Stack::new().show(ui, |ui, _| show(ui, &mut widths));
        *seen.borrow_mut() = widths;
    });
    fixture.room(egui::vec2(600.0, 400.0)).settle();
    out.borrow().clone()
}

fn button(ui: &mut egui::Ui, out: &mut Vec<f32>) {
    out.push(Button::new("Apply").show(ui).rect.width());
}

#[trial]
fn an_adjustment_changes_one_instance_or_everything_in_its_scope() {
    let widths = widths(|ui, out| {
        button(ui, out);
        out.push(Button::new("Apply").adjust(&WIDE).show(ui).rect.width());
        with_env(
            ui,
            |o| {
                o.adjust(&WIDE);
            },
            |ui| {
                button(ui, out);
                button(ui, out);
            },
        );
        button(ui, out);
    });
    let [plain, one, first, second, after] = widths[..] else { panic!("{widths:?}") };
    assert!(one > plain, "the adjusted instance is wider");
    assert_eq!((first, second), (one, one), "every button of the scope");
    assert_eq!(after, plain, "a button after the scope keeps the shared look");
}

#[trial]
fn adjustments_run_from_the_outer_scope_to_the_instance() {
    let widths = widths(|ui, out| {
        button(ui, out);
        with_env(
            ui,
            |o| {
                o.adjust(&WIDE);
            },
            |ui| {
                with_env(
                    ui,
                    |o| {
                        o.adjust(&DOUBLE);
                    },
                    |ui| button(ui, out),
                );
                out.push(Button::new("Apply").adjust(&DOUBLE).show(ui).rect.width());
            },
        );
        with_env(
            ui,
            |o| {
                o.adjust(&DOUBLE).adjust(&WIDE);
            },
            |ui| button(ui, out),
        );
    });
    let [plain, nested, instance, reversed] = widths[..] else { panic!("{widths:?}") };
    assert_eq!(nested, instance, "a scope and an instance inside a scope both run last");
    assert!(nested > reversed && reversed > plain, "added then doubled is wider than doubled then added");
}

/// Every push button twice as high.
static TALL: TokenAdjust = TokenAdjust::new("test.tall", |tokens| {
    tokens.size.button *= 2.0;
});

#[trial]
fn a_token_change_reaches_everything_in_its_scope_and_nothing_outside() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut heights = Vec::new();
        Stack::new().show(ui, |ui, _| {
            heights.push(Button::new("Apply").show(ui).rect.height());
            with_env(
                ui,
                |o| {
                    o.adjust_tokens(&TALL);
                },
                |ui| heights.push(Button::new("Apply").show(ui).rect.height()),
            );
            heights.push(Button::new("Apply").show(ui).rect.height());
        });
        *seen.borrow_mut() = heights;
    });
    fixture.room(egui::vec2(600.0, 400.0)).settle();
    let [plain, tall, after] = out.borrow()[..] else { panic!("{:?}", out.borrow()) };
    assert!(tall > plain * 1.5, "{tall} against {plain}");
    assert_eq!(after, plain);
}

#[trial]
fn an_app_wide_adjustment_reaches_every_instance_and_a_scope_adds_to_it() {
    let show = |ui: &mut egui::Ui, out: &mut Vec<f32>| {
        button(ui, out);
        with_env(
            ui,
            |o| {
                o.adjust(&DOUBLE);
            },
            |ui| button(ui, out),
        );
    };
    let run = |looks: Looks| {
        let ctx = egui::Context::default();
        craft_ui::install(&ctx, InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::default())).looks(looks)).unwrap();
        let mut out = Vec::new();
        for _ in 0..3 {
            out.clear();
            let mut output = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))), ..Default::default() },
                |ui| show(ui, &mut out),
            );
            output.textures_delta.clear();
        }
        out
    };
    let mut looks = Looks::new();
    looks.adjust(&WIDE);
    let (shared, adjusted) = (run(Looks::new()), run(looks));
    assert!(adjusted[0] > shared[0], "every button of the app");
    assert!(adjusted[1] - adjusted[0] > shared[1] - shared[0], "the scope doubles the app's wider edge");
}

/// Menu headings in small capitals.
static CAPITALS: Adjust<MenuItemStyle> = Adjust::new("test.capitals", |style, _| style.heading.case = Some(LetterCase::Upper));

#[trial]
fn an_app_sets_menu_headings_in_capitals_and_keeps_their_name() {
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |scope| drop(scope.adjust(&CAPITALS)),
            |ui| {
                Stack::new().show(ui, |ui, _| {
                    MenuItem::heading("Add effect").show(ui);
                    MenuItem::new("Blur").show(ui);
                });
            },
        );
    });
    fixture.room(egui::vec2(300.0, 200.0)).settle();
    let painted: Vec<&str> = fixture.texts().iter().map(|text| text.text.as_str()).collect();
    assert!(painted.contains(&"ADD EFFECT") && painted.contains(&"Blur"), "only the heading is in capitals: {painted:?}");
    assert!(fixture.by_label("Add effect").is_some(), "its name stays as written");
}
