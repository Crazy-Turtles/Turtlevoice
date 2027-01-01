use super::*;
use crate::{
    audio::DeviceInfo,
    config::{AppConfig, DeviceState},
};
use gpui::{
    App, Entity, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point, Window,
};
use std::{cell::RefCell, collections::HashMap};

thread_local! {static POINTS:RefCell<HashMap<String,Point<Pixels>>>=RefCell::new(HashMap::new());}
pub fn record(key: String, point: Point<Pixels>) {
    POINTS.with(|map| map.borrow_mut().insert(key, point));
}

fn advance(view: Entity<AppState>, step: usize, w: &mut Window, cx: &mut App) {
    let actions = [
        "add",
        "Gain",
        "step-1-0-1",
        "1-copy",
        "slide-2-0",
        "2-earlier",
        "1-bypass",
        "2-remove",
        "add",
        "Limiter",
        "add",
        "Gain",
        "add",
        "Gain",
        "DeepFilterNet",
        "Local transcript",
        "Label L/R speakers",
        "Speed",
        "-19 LUFS",
        "Trim to range",
        "Reset range",
    ];
    let stages = view.read(cx).get_filters("Test input").stages();
    println!(
        "step {step}: {:?}",
        stages
            .iter()
            .map(|s| (s.id, s.enabled, s.values[0]))
            .collect::<Vec<_>>()
    );
    match step {
        0 => {}
        1 => assert!(view.read(cx).picker),
        2 => assert_eq!(stages.len(), 1),
        3 => assert_eq!(stages[0].values[0], 0.1),
        4 => assert_eq!(stages.len(), 2),
        5 => {
            assert!(stages[1].values[0] > 2.);
            assert_eq!(stages[0].values[0], 0.1);
        }
        6 => assert_eq!(stages[0].id, 2),
        7 => assert!(!stages[1].enabled),
        8 => assert_eq!(stages.len(), 1),
        9 | 11 | 13 => assert!(view.read(cx).picker),
        10 => assert_eq!(stages[1].kind, crate::rack::Kind::Limiter),
        12 => assert_eq!(stages.len(), 3),
        14 => {
            assert_eq!(stages.len(), 4);
            POINTS.with(|m| {
                let map = m.borrow();
                let first = map["1-bypass"];
                let second = map["2-bypass"];
                let third = map["3-bypass"];
                let fourth = map["4-bypass"];
                println!("Card controls: {first:?}, {second:?}, {third:?}, {fourth:?}");
                assert!(
                    first.x < second.x
                        && second.x < third.x
                        && first.y == third.y
                        && fourth.y > first.y
                );
            });
            assert_eq!(stages[0].id, 1);
            view.update(cx, super::presets::check_target);
            println!("Rack interaction passed");
            view.update(cx, |s, cx| {
                s.project = Some(crate::audio::studio::Project {
                    files: vec!["fixture.wav".into()],
                    wave: vec![0.5; 120],
                    seconds: 120.,
                    target: -16,
                    ..Default::default()
                });
                cx.notify();
            });
            w.on_next_frame(move |w, _| {
                w.on_next_frame(move |w, cx| advance(view, 15, w, cx));
                w.refresh()
            });
            w.refresh();
            return;
        }
        15 => {}
        16 => assert!(view.read(cx).project.as_ref().unwrap().ai),
        17 => assert!(view.read(cx).project.as_ref().unwrap().speech),
        18 => assert!(view.read(cx).project.as_ref().unwrap().stereo),
        19 => assert_eq!(view.read(cx).project.as_ref().unwrap().speed, 1),
        20 => assert_eq!(view.read(cx).project.as_ref().unwrap().target, -19),
        21 => assert!(view.read(cx).project.as_ref().unwrap().trim),
        _ => {
            assert!(!view.read(cx).project.as_ref().unwrap().trim);
            println!("Studio interaction passed");
            cx.quit();
            return;
        }
    }
    let key = actions[if step > 14 { step - 1 } else { step }];
    let position = POINTS
        .with(|m| m.borrow().get(key).copied())
        .unwrap_or_else(|| panic!("Button missing: {key}"));
    println!("click {key}: {position:?}");
    w.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    if key.starts_with("slide") {
        w.dispatch_event(
            PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position: gpui::point(position.x + gpui::px(24.), position.y),
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            cx,
        );
    }
    w.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    w.on_next_frame(move |window, cx| advance(view, step + 1, window, cx));
    w.refresh();
}

#[test]
#[ignore = "requires a Windows desktop"]
fn rack_interaction() {
    application().run(|cx| {
        cx.open_window(
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                    None,
                    gpui::size(gpui::px(1100.), gpui::px(720.)),
                    cx,
                ))),
                ..Default::default()
            },
            |window, cx| {
                let audio = Arc::new(AudioEngine::new(AppConfig::default()));
                audio.shutdown();
                let input = DeviceState {
                    name: "Test input".into(),
                    enabled: false,
                    filters: Filters {
                        stack: Some(Vec::new()),
                        ..Default::default()
                    },
                    mono_channels: None,
                    track_index: 0,
                };
                audio
                    .devices
                    .write()
                    .push(DeviceInfo::test_input(input.clone()));
                audio.config.write().devices.push(input);
                let view = cx.new(|_| {
                    let mut state = AppState::from_audio(audio);
                    state.initialized = true;
                    state.selected_device = Some("Test input".into());
                    state
                });
                let handle = view.clone();
                window.on_next_frame(move |w, _| {
                    w.on_next_frame(move |w, cx| advance(handle, 0, w, cx));
                    w.refresh();
                });
                view
            },
        )
        .detach_and_log_err(cx);
    });
}
