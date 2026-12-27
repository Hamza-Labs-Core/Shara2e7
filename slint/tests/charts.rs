// SPDX-License-Identifier: MPL-2.0
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, EditorWindow, editor};
use slint::{
    ComponentHandle, LogicalSize, SharedString,
    platform::{Key, WindowEvent},
};

fn press(ui: &EditorWindow, keys: &[SharedString]) {
    for text in keys {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() })
    }
    for text in keys.iter().rev() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.clone() })
    }
    mock_elapsed_time(std::time::Duration::from_millis(1));
}
fn visible(ui: &EditorWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).any(|e| e.size().width > 0.)
}
#[test]
fn keyboard_chart_grid_is_bilingual_and_cancel_keeps_history() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Chart title")
            .next()
            .is_none()
    );
    ui.invoke_palette_run(240);
    press(&ui, &[Key::Tab.into()]);
    assert!(ui.get_chart_open() && ui.get_chart_valid());
    for label in ["Chart title", "Chart type", "Series name 1", "Category 1"] {
        assert!(visible(&ui, label), "{label}")
    }
    ui.invoke_chart_change(1, 1, "oops".into());
    assert!(!ui.get_chart_valid());
    ui.invoke_chart_change(1, 1, "٣٫٥".into());
    assert!(ui.get_chart_valid());
    press(&ui, &[Key::Control.into(), Key::Return.into()]);
    assert!(!ui.get_chart_open() && ui.get_selection().chart);
    ui.set_ui_rtl(true);
    ui.invoke_palette_run(241);
    press(&ui, &[Key::Tab.into()]);
    assert!(visible(&ui, "عنوان المخطط"));
    assert!(ui.get_chart_status().contains("مخطط"));
    ui.invoke_chart_change(0, 1, "الإيرادات".into());
    assert!(ui.get_chart_status().contains("الإيرادات"));
    press(&ui, &[Key::Escape.into()]);
    assert!(!ui.get_chart_open());
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "عنوان المخطط")
            .next()
            .is_none()
    );
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_can_undo());
    ui.invoke_action(Command::Redo);
    ui.invoke_select_all();
    ui.invoke_palette_run(241);
    assert!(ui.get_chart_open());
    assert!(!ui.get_chart_status().contains("الإيرادات"));
}
