// SPDX-License-Identifier: MPL-2.0
//! Click every title-bar control of the editor and the viewer with pointer and
//! key events through the window event API (never the system cursor), in
//! Arabic and English.
use crate::{EditorWindow, KitText, Tokens, ViewerWindow, chrome::APP};
use i_slint_backend_testing::{ElementHandle, ElementRoot};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{CloseRequestResponse, ComponentHandle, LogicalPosition, LogicalSize, SharedString};
use std::{cell::RefCell, rc::Rc, time::Duration};

const WIDTH: f32 = 1440.;
const HEIGHT: f32 = 900.;

type Log = Rc<RefCell<Vec<String>>>;

/// Record every window action, then run it through the kit as the app does,
/// and never start another app or a browser from a test.
macro_rules! record {
    ($ui:expr, $log:expr) => {{
        let (log, weak) = ($log.clone(), $ui.as_weak());
        $ui.on_chrome(move |action| {
            log.borrow_mut().push(action.to_string());
            maktab_kit::window::act(&weak.unwrap(), &action);
        });
        let log = $log.clone();
        $ui.on_launch(move |i| log.borrow_mut().push(format!("launch{i}")));
    }};
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

fn send(ui: &impl ComponentHandle, event: WindowEvent) {
    ui.window().dispatch_event(event);
}

fn tap(ui: &impl ComponentHandle, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    send(ui, WindowEvent::PointerMoved { position });
    for pressed in [true, false] {
        let button = PointerEventButton::Left;
        send(
            ui,
            if pressed {
                WindowEvent::PointerPressed { position, button }
            } else {
                WindowEvent::PointerReleased { position, button }
            },
        );
    }
}

fn key(ui: &impl ComponentHandle, text: impl Into<SharedString>) {
    let text = text.into();
    send(ui, WindowEvent::KeyPressed { text: text.clone() });
    send(ui, WindowEvent::KeyReleased { text });
}

fn type_text(ui: &impl ComponentHandle, text: &str) {
    for c in text.chars() {
        key(ui, c);
    }
}

fn present(ui: &impl ElementRoot, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label)
        .next()
        .is_some()
}

/// (left, top, right, bottom) of the one element with this label.
fn rect(ui: &impl ElementRoot, label: &str) -> (f32, f32, f32, f32) {
    let found: Vec<_> = ElementHandle::find_by_accessible_label(ui, label).collect();
    assert_eq!(found.len(), 1, "one element labelled {label:?}");
    let (p, s) = (found[0].absolute_position(), found[0].size());
    (p.x, p.y, p.x + s.width, p.y + s.height)
}

fn click<C: ComponentHandle>(ui: &C, label: &str) {
    let (l, t, r, b) = rect(ui, label);
    tap(ui, (l + r) / 2., (t + b) / 2.);
}

/// The controls both windows share: window buttons, theme pill, command
/// field, suite switcher and empty bar space.
fn shared_controls<C: ComponentHandle>(ui: &C, log: &Log, rtl: bool)
where
    for<'a> KitText<'a>: slint::Global<'a, C>,
    for<'a> Tokens<'a>: slint::Global<'a, C>,
{
    let t = ui.global::<KitText>();
    let tokens = ui.global::<Tokens>();
    take(log);

    // Window buttons, in order from the window edge: close, maximize,
    // minimize. Mirrored by direction.
    let close = rect(ui, &t.get_close());
    let maximize = rect(ui, &t.get_maximize());
    let minimize = rect(ui, &t.get_minimize());
    for (l, top, r, b) in [close, maximize, minimize] {
        assert_eq!((r - l, b - top), (32., 28.), "window button, rtl={rtl}");
    }
    if rtl {
        assert!(close.0 <= 8. && close.2 <= maximize.0 && maximize.2 <= minimize.0);
    } else {
        assert!(close.2 >= WIDTH - 8. && close.0 >= maximize.2 && maximize.0 >= minimize.2);
    }
    click(ui, &t.get_minimize());
    assert_eq!(take(log), ["minimize"], "rtl={rtl}");
    click(ui, &t.get_maximize());
    assert_eq!(take(log), ["maximize"], "rtl={rtl}");
    assert!(ui.window().is_maximized(), "maximize, rtl={rtl}");
    assert!(!present(ui, &t.get_maximize()), "the button now restores");
    click(ui, &t.get_restore());
    assert_eq!(take(log), ["maximize"], "rtl={rtl}");
    assert!(!ui.window().is_maximized(), "restore, rtl={rtl}");
    // The snap rectangle is the laid-out maximize button.
    let (l, top, r, b) = rect(ui, &t.get_maximize());
    assert_eq!((l, top, r - l, b - top), (maximize.0, maximize.1, 32., 28.));
    // Close goes through the window's close request, after the handler.
    click(ui, &t.get_close());
    assert_eq!(take(log), ["close"], "rtl={rtl}");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    assert_eq!(take(log), ["close-requested"], "rtl={rtl}");

    // Theme pill.
    let dark = tokens.get_dark();
    click(ui, &t.get_theme_hint());
    assert_eq!(tokens.get_dark(), !dark, "theme pill, rtl={rtl}");

    // The command field opens the palette; typing filters; Return runs.
    click(ui, &t.get_command_field_label());
    assert!(present(ui, &t.get_type_command()), "palette, rtl={rtl}");
    type_text(
        ui,
        if rtl {
            "المظهر الداكن"
        } else {
            "dark and light"
        },
    );
    key(ui, Key::Return);
    assert_eq!(tokens.get_dark(), dark, "palette command, rtl={rtl}");
    assert!(!present(ui, &t.get_type_command()), "palette closed");

    // The app button opens the switcher; a pick goes to the launch callback.
    let app = format!(
        "{} · {}",
        if rtl { APP.arabic() } else { APP.title() },
        t.get_switch_apps()
    );
    let button = rect(ui, &app);
    if rtl {
        assert!(
            button.2 >= WIDTH - 16.,
            "app button at the right: {button:?}"
        );
    } else {
        assert!(button.0 <= 16., "app button at the left: {button:?}");
    }
    click(ui, &app);
    assert!(present(ui, &t.get_switcher_title()), "switcher, rtl={rtl}");
    let nosos = if rtl { "نصوص" } else { "Nosos" };
    let row = ui
        .root_element()
        .query_descendants()
        .match_predicate(move |e| e.accessible_label().is_some_and(|l| l.starts_with(nosos)))
        .find_first()
        .expect("Nosos row in the switcher");
    // Popup rows report positions inside the popup, which hangs 38px down
    // from the bar, 236px wide, flush with the start zone's edge.
    let (p, s) = (row.absolute_position(), row.size());
    let left = if rtl { WIDTH - 10. - 236. } else { 10. };
    tap(ui, left + p.x + s.width / 2., 38. + p.y + s.height / 2.);
    assert_eq!(take(log), ["launch1"], "switcher pick, rtl={rtl}");

    // Empty bar space, between the start zone and the command field,
    // reports plain clicks for double-click pairing.
    let (l, _, r, _) = rect(ui, &t.get_command_field_label());
    tap(ui, if rtl { r + 14. } else { l - 14. }, 20.);
    assert_eq!(take(log), ["click"], "empty bar, rtl={rtl}");
    std::thread::sleep(maktab_kit::window::DOUBLE_CLICK);
}

#[test]
fn every_editor_title_bar_control_answers_the_pointer() {
    i_slint_backend_testing::init_no_event_loop();
    let ui: EditorWindow = crate::editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    let log: Log = Default::default();
    record!(ui, log);
    let l = log.clone();
    ui.window().on_close_requested(move || {
        l.borrow_mut().push("close-requested".into());
        CloseRequestResponse::KeepWindowShown
    });
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(WIDTH, HEIGHT));
    assert_eq!(ui.global::<Tokens>().get_accent(), APP.accent());
    for rtl in [true, false] {
        ui.set_ui_rtl(rtl);
        shared_controls(&ui, &log, rtl);
        let t = ui.global::<KitText>();

        // Language pill.
        click(&ui, &t.get_language_hint());
        assert_eq!(ui.get_ui_rtl(), !rtl, "language pill, rtl={rtl}");
        ui.set_ui_rtl(rtl);

        // Quick save opens the editor's own Save As dialog with a safe absolute
        // default path ending in Presentation.pptx; Escape closes it.
        let target = |ui: &EditorWindow| {
            ui.root_element()
                .query_descendants()
                .match_predicate(|e| {
                    e.accessible_value().is_some_and(|v| {
                        let p = std::path::Path::new(v.as_str());
                        p.is_absolute()
                            && p.file_name().and_then(|n| n.to_str()) == Some("Presentation.pptx")
                    })
                })
                .find_first()
                .is_some()
        };
        assert!(!target(&ui));
        click(&ui, &t.get_save_hint());
        assert!(target(&ui), "quick save opens Save As, rtl={rtl}");
        key(&ui, Key::Escape);
    }
}

#[test]
fn every_viewer_title_bar_control_answers_the_pointer() {
    i_slint_backend_testing::init_no_event_loop();
    let deck = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
    let ui: ViewerWindow = crate::viewer(deck).unwrap();
    let log: Log = Default::default();
    record!(ui, log);
    let l = log.clone();
    ui.window().on_close_requested(move || {
        l.borrow_mut().push("close-requested".into());
        CloseRequestResponse::KeepWindowShown
    });
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(WIDTH, HEIGHT));
    let t = ui.global::<KitText>();
    for rtl in [true, false] {
        ui.global::<Tokens>().set_rtl(rtl);
        shared_controls(&ui, &log, rtl);
        // The viewer neither saves nor switches language.
        assert!(!present(&ui, &t.get_save_hint()));
        assert!(!present(&ui, &t.get_language_hint()));
    }
    // Ctrl+K opens the command field, except during a show.
    ui.global::<Tokens>().set_rtl(true);
    let ctrl_k = |ui: &ViewerWindow| {
        send(
            ui,
            WindowEvent::KeyPressed {
                text: Key::Control.into(),
            },
        );
        key(ui, "k");
        send(
            ui,
            WindowEvent::KeyReleased {
                text: Key::Control.into(),
            },
        );
    };
    ctrl_k(&ui);
    assert!(present(&ui, &t.get_type_command()));
    key(&ui, Key::Escape);
    assert!(!present(&ui, &t.get_type_command()));
}
