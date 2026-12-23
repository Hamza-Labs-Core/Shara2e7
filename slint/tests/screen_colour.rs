// SPDX-License-Identifier: MPL-2.0
//! The colour that is taken from the screen is the one in the presentation:
//! while the user points at it, nothing in the window is dimmed, and the slide
//! is not on the dark page.
use i_slint_backend_testing::{ElementHandle, TestingBackend, TestingBackendOptions};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{EditorWindow, ScreenPoint, TextFormat, editor};
use slint::{
    Color, ComponentHandle, Global, LogicalSize,
    platform::{Key, WindowEvent},
};
use std::time::{Duration, Instant};

/// Places on the slide that the dialog does not cover.
const EMPTY: [(u32, u32); 3] = [(420, 300), (420, 640), (1250, 480)];
const WHITE: [u8; 3] = [255; 3];

/// The window as it is drawn once `done` is true and nothing changes for a
/// while.
fn drawn(ui: &EditorWindow, done: impl Fn(&[[u8; 3]]) -> bool) -> Vec<[u8; 3]> {
    let end = Instant::now() + Duration::from_secs(60);
    let mut since = Instant::now();
    loop {
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
        let shot = ui.window().take_snapshot().unwrap();
        let at = |(x, y): (u32, u32)| {
            let i = ((y * shot.width() + x) * 4) as usize;
            [0, 1, 2].map(|c| shot.as_bytes()[i + c])
        };
        let seen = EMPTY.map(at).to_vec();
        if !done(&seen) {
            since = Instant::now();
        }
        if since.elapsed() > Duration::from_millis(500) || Instant::now() > end {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn press(ui: &EditorWindow, key: Key) {
    let text: slint::SharedString = key.into();
    let window = ui.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

#[test]
fn an_empty_place_of_a_white_slide_is_white() {
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: false,
        threading: true,
    })))
    .unwrap();
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.set_more_open(true);
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    let format = TextFormat::get(&ui);
    format.on_screen_point(|| ScreenPoint {
        state: 1,
        colour: Color::from_rgb_u8(14, 116, 144),
    });
    format.on_screen_pick(|_| {});
    for dark in [false, true] {
        ui.set_dark(dark);
        for follows in [true, false] {
            format.set_screen_follows(follows);
            let white = |seen: &[[u8; 3]]| seen.iter().all(|c| *c == WHITE);
            let page = drawn(&ui, |seen| white(seen) != dark);
            assert_eq!(white(&page), !dark, "{page:?}");
            // The dialog dims what is behind it.
            ui.invoke_palette_run(81);
            let behind = drawn(&ui, |seen| seen.iter().all(|c| *c != WHITE));
            assert!(behind.iter().all(|c| *c != WHITE), "{behind:?}");
            ElementHandle::find_by_accessible_label(&ui, "Pick a color from the screen")
                .find(|e| e.size().width > 0.)
                .unwrap()
                .invoke_accessible_default_action();
            assert!(format.get_looking());
            assert_eq!(drawn(&ui, white), [WHITE; 3], "dark: {dark}");
            // And back again.
            press(&ui, Key::Escape);
            assert!(!format.get_looking());
            let behind = drawn(&ui, |seen| seen.iter().all(|c| *c != WHITE));
            assert!(behind.iter().all(|c| *c != WHITE), "{behind:?}");
            press(&ui, Key::Escape);
            assert_eq!(ui.get_colouring(), "");
        }
    }
}
