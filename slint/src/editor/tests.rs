// SPDX-License-Identifier: MPL-2.0
use super::*;
use shara2e7_core::edit::SlideAspect;
use std::time::Duration;

fn window() -> EditorWindow {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.show().unwrap();
    ui
}

#[test]
fn organize_and_restore() {
    let ui = window();
    assert!(!ui.get_dirty());
    ui.invoke_action(Command::Title);
    ui.invoke_notes_changed("ملاحظات".into());
    ui.invoke_action(Command::Duplicate);
    assert_eq!(ui.get_count(), 3);
    ui.invoke_notes_changed("Copy".into());
    ui.invoke_action(Command::Earlier);
    assert_eq!(ui.get_current(), 1);
    ui.invoke_action(Command::Visibility);
    assert!(ui.invoke_hidden(1));
    ui.invoke_navigate(2);
    assert_eq!(ui.get_notes(), "ملاحظات");
    ui.invoke_action(Command::RemoveSlide);
    assert_eq!(ui.get_notes(), "Copy");
    assert!(ui.get_can_undo());
    ui.invoke_action(Command::Undo);
    assert!(ui.get_can_redo());
    assert_eq!(ui.get_count(), 3);
    ui.invoke_action(Command::Redo);
    assert_eq!(ui.get_count(), 2);
    assert!(ui.get_dirty());
}

#[test]
fn canvas_and_inspector_share_selection_and_history() {
    let ui = window();
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed("الفصل الأول\nTitle".into());
    ui.invoke_action(Command::Bold);
    ui.invoke_action(Command::Rtl);
    ui.invoke_bounds(10., 20., 300., 90.);
    ui.invoke_bounds(50., 60., 300., 90.);
    ui.invoke_hit(2., 2.);
    assert!(!ui.get_selection().active);
    ui.invoke_hit(100., 70.);
    let s = ui.get_selection();
    assert!(s.active && s.bold && s.rtl);
    assert_eq!(ui.get_body(), "الفصل الأول\nTitle");
    assert_eq!((s.left, s.top, s.w, s.h), (50., 60., 300., 90.));
    ui.invoke_angle(45.);
    assert_eq!(ui.get_selection().angle, 45.);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().angle, 0.);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().left, 10.);
    ui.invoke_action(Command::Redo);
    assert_eq!(ui.get_selection().left, 50.);
    ui.invoke_action(Command::RemoveElement);
    assert!(!ui.get_selection().active);
    assert!(ui.get_error().is_empty());
}

#[test]
fn chrome_is_independent_of_slide_history() {
    let ui = window();
    assert!(ui.get_ui_rtl() && ui.get_rail_open() && ui.get_inspector_open());
    ui.invoke_toggle_rail();
    ui.invoke_toggle_inspector();
    ui.invoke_toggle_theme();
    ui.invoke_toggle_language();
    assert!(!ui.get_rail_open() && !ui.get_inspector_open());
    assert!(ui.get_dark() && !ui.get_ui_rtl());
    assert!(!ui.get_dirty());
}

#[test]
fn save_export_and_reopen_editable_objects() {
    let ui = window();
    let path = std::env::temp_dir().join(format!("shara2e7-editor-{}.pptx", std::process::id()));
    let target: slint::SharedString = path.to_string_lossy().as_ref().into();
    ui.invoke_action(Command::Diamond);
    let blue = slint::Color::from_rgb_u8(38, 134, 235);
    ui.invoke_paint(Paint::Fill, blue);
    ui.invoke_paint(Paint::Stroke, blue);
    ui.invoke_text_changed("عرض".into());
    ui.invoke_action(Command::Table);
    ui.invoke_text_changed("Cell".into());
    ui.invoke_notes_changed("First".into());
    assert!(
        ui.invoke_save_to(target.clone(), false),
        "{}",
        ui.get_error()
    );
    assert!(!ui.get_dirty());
    ui.invoke_notes_changed("Second".into());
    assert!(!ui.invoke_save_to(target.clone(), true));
    assert!(ui.get_dirty());
    assert!(ui.invoke_save_to(target.clone(), false));
    let bytes = std::fs::read(&path).unwrap();
    let deck = shara2e7_core::open(&bytes).unwrap();
    assert_eq!(deck.slide(0).unwrap().notes, "Second");
    let (session, flattened) = import_deck(&deck).unwrap();
    assert!(!flattened && !session.can_undo());
    let elements = &session.slides()[0].elements;
    assert!(
        matches!(&elements[0].kind,ElementKind::Shape {shape:ShapeKind::Diamond,fill:Some([38,134,235,255]),stroke:Some(_),paragraphs} if paragraphs[0].plain_text()=="عرض")
    );
    assert!(
        matches!(&elements[1].kind,ElementKind::Table {rows,..} if rows[0].cells[0].paragraphs[0].plain_text()=="Cell")
    );
    let reopened = editor(session, Some(path.clone())).unwrap();
    assert!(!reopened.invoke_save_to(target.clone(), false));
    std::fs::write(&path, b"external edit").unwrap();
    ui.invoke_notes_changed("Third".into());
    assert!(!ui.invoke_save_to(target, false));
    assert!(ui.get_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), b"external edit");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn render_mirrored_workspace() {
    use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: true,
        threading: false,
    })))
    .unwrap();
    let deck =
        DeckSession::new_with_layout(SlideAspect::Widescreen16x9, SlideLayoutKind::Title, true)
            .unwrap();
    let ui = editor(deck, None).unwrap();
    ui.show().unwrap();
    ui.window().set_size(slint::PhysicalSize::new(1360, 840));
    ui.invoke_action(Command::TitleContent);
    ui.invoke_hit(120., 70.);
    ui.set_frame(ui.invoke_thumbnail(1));
    for (name, rtl, dark) in [
        ("light", true, false),
        ("dark", true, true),
        ("ltr", false, false),
    ] {
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
        let shot = ui.window().take_snapshot().unwrap();
        let (w, h) = (shot.width(), shot.height());
        assert_eq!((w, h), (1360, 840));
        let mut pix = shara2e7_render::Pixmap::new(w, h).unwrap();
        pix.data_mut().copy_from_slice(shot.as_bytes());
        if let Some(dir) = std::env::var_os("EDITOR_SNAPSHOTS") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                Path::new(&dir).join(format!("{name}.png")),
                pix.encode_png().unwrap(),
            )
            .unwrap();
        }
        let x = if rtl { w - 4 } else { 4 };
        assert_eq!(pix.pixel(x, 400).unwrap().red(), 0);
        assert_eq!(
            pix.pixel(w / 2, 110).unwrap().red(),
            if dark { 13 } else { 245 }
        );
    }
}
