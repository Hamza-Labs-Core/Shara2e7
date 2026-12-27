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
fn notes_format_keyboard_preview_and_undo() {
    use slint::{
        Model,
        platform::{Key, WindowEvent},
    };
    let ui = window();
    ui.set_ui_rtl(false);
    ui.invoke_notes_changed("One two\nثلاثة".into());
    ui.invoke_focus_notes();
    ui.invoke_mark_notes(4, 7);
    for text in [Key::Control.into(), "b".into()] {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in ["b".into(), Key::Control.into()] {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    let row = |i| ui.get_note_rows().row_data(i).unwrap();
    assert!(row(0).description.contains("bold two"));
    ui.set_ui_rtl(true);
    ui.invoke_format_notes("l".into(), 8, 8);
    assert!(!row(1).right);
    assert!(row(1).description.contains("من اليسار"));
    ui.invoke_action(Command::Undo);
    assert!(row(1).right);
    assert_eq!(ui.get_notes(), "One two\nثلاثة");
}

#[test]
fn arabic_background_controls_and_history() {
    let ui = window();
    ui.invoke_action(Command::Duplicate);
    ui.set_ui_rtl(true);
    let edit = |key: &str| {
        ui.invoke_edit_background(
            key.into(),
            0,
            "#123456".into(),
            "#FFFFFF".into(),
            "٩٠".into(),
        )
    };
    edit("gradient");
    assert_eq!(ui.get_paper(), color([18, 52, 86, 255]));
    edit("all");
    assert!(ui.get_error().contains("كل الشرائح"));
    ui.invoke_navigate(0);
    assert_eq!(ui.get_paper(), color([18, 52, 86, 255]));
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_paper(), color([255; 4]));
    ui.set_ui_rtl(false);
    edit("master");
    assert!(ui.get_master_hidden());
    assert_eq!(ui.get_error(), "Background graphics hidden");
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_master_hidden());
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
    assert!(ui.get_ui_rtl() && ui.get_rail_open() && !ui.get_inspector_open());
    ui.invoke_toggle_rail();
    ui.invoke_toggle_inspector();
    ui.invoke_toggle_theme();
    ui.invoke_toggle_language();
    assert!(!ui.get_rail_open() && ui.get_inspector_open());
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
    ui.invoke_action(Command::Alexandria);
    ui.invoke_action(Command::Bold);
    assert_eq!(ui.get_selection().latin_font, "Alexandria");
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
    let copy = path.with_extension("export.pptx");
    assert!(ui.invoke_save_to(copy.to_string_lossy().as_ref().into(), true));
    let exported = shara2e7_core::open(&std::fs::read(&copy).unwrap()).unwrap();
    assert_eq!(exported.slide(0).unwrap().notes, "Second");
    std::fs::remove_file(copy).unwrap();
    assert!(ui.get_dirty());
    // Even an unchanged previous output is never eligible for replacement.
    let original = std::fs::read(&path).unwrap();
    assert!(!ui.invoke_save_to(target.clone(), false));
    assert!(ui.get_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let fresh = path.with_extension("second.pptx");
    let second: SharedString = fresh.to_string_lossy().as_ref().into();
    assert!(ui.invoke_save_to(second.clone(), false));
    assert!(!ui.get_dirty());
    let bytes = std::fs::read(&fresh).unwrap();
    let deck = shara2e7_core::open(&bytes).unwrap();
    assert_eq!(deck.slide(0).unwrap().notes, "Second");
    let (session, flattened) = import_deck(&deck).unwrap();
    assert!(!flattened && !session.can_undo());
    let elements = &session.slides()[0].elements;
    assert!(
        matches!(&elements[0].kind,ElementKind::Shape {shape:ShapeKind::Diamond,fill:Some([38,134,235,255]),stroke:Some(_),paragraphs} if paragraphs[0].plain_text()=="عرض" && paragraphs[0].runs[0].font.shown("عرض", true) == Some("Alexandria") && paragraphs[0].runs[0].bold)
    );
    assert!(
        matches!(&elements[1].kind,ElementKind::Table {rows,..} if rows[0].cells[0].paragraphs[0].plain_text()=="Cell")
    );
    let legacy = editor(session, Some(path.clone())).unwrap();
    assert!(!legacy.get_can_replace());
    let reopened = open_editor(path.clone(), std::fs::read(&path).unwrap()).unwrap();
    assert!(!reopened.invoke_save_to(target.clone(), false));
    std::fs::write(&fresh, b"external edit").unwrap();
    ui.invoke_notes_changed("Third".into());
    assert!(!ui.invoke_save_to(second, false));
    assert!(ui.get_dirty());
    assert_eq!(std::fs::read(&fresh).unwrap(), b"external edit");
    ui.invoke_quick_save(false);
    assert!(!ui.get_save_warning().is_empty());
    assert_eq!(std::fs::read(&fresh).unwrap(), b"external edit");
    ui.invoke_quick_save(true);
    assert!(!ui.get_dirty());
    assert_eq!(
        shara2e7_core::open(&std::fs::read(&fresh).unwrap())
            .unwrap()
            .slide(0)
            .unwrap()
            .notes,
        "Third"
    );
    ui.invoke_action(Command::Undo);
    assert!(ui.get_dirty());
    ui.invoke_action(Command::Redo);
    assert!(!ui.get_dirty());
    // The app wrote this file, so writing it again loses nothing.
    reopened.invoke_notes_changed("Changed notes".into());
    reopened.invoke_quick_save(false);
    assert_eq!(reopened.get_save_warning(), "");
    assert!(!reopened.get_dirty());
    std::fs::remove_file(fresh).unwrap();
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
    let mut preview = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    for (name, rtl, dark) in [
        ("light", true, false),
        ("dark", true, true),
        ("ltr", false, false),
        ("rotated", true, false),
    ] {
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        if name == "rotated" {
            let id = preview.slides()[0].elements[0].id;
            preview
                .resize_element(0, id, Box2::new(320., 190., 320., 160.))
                .unwrap();
            preview.rotate_element(0, id, 90.).unwrap();
            ui.invoke_bounds(320., 190., 320., 160.);
            ui.invoke_angle(90.);
        }
        ui.set_frame(image(&preview.to_deck().unwrap().slide(0).unwrap(), 1600).unwrap());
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
        // The tool rail is a panel and the stage is the canvas surface.
        let x = if rtl { w - 4 } else { 4 };
        assert_eq!(
            pix.pixel(x, 400).unwrap().red(),
            if dark { 0x1c } else { 0xff }
        );
        assert_eq!(
            pix.pixel(w / 2, 110).unwrap().red(),
            if dark { 0x19 } else { 0xed }
        );
        // The 40px title bar has its cloth, on a card surface.
        let bar = |bytes: &[u8]| bytes[4 * (4 * w + w / 4) as usize..][..3].to_vec();
        ui.global::<crate::Tokens>().set_bar_graphics(false);
        let card = bar(ui.window().take_snapshot().unwrap().as_bytes());
        ui.global::<crate::Tokens>().set_bar_graphics(true);
        assert_eq!(card[0], if dark { 0x1b } else { 0xff });
        assert_ne!(bar(shot.as_bytes()), card);
    }
    // At 1360 × 840 the RTL canvas is centered at (568, 419) with
    // 886/960 scale. The 320 × 160 box turns into a 148 × 296 outline.
    let shot = ui.window().take_snapshot().unwrap();
    let accent = |x: usize, y: usize| {
        let offset = 4 * (y * 1360 + x);
        let c = &shot.as_bytes()[offset..offset + 3];
        c[0] > 200 && c[1] > 80 && c[1] < 170 && c[2] < 90
    };
    assert!((636..649).any(|x| accent(x, 271)), "rotated corner handle");
    assert!((639..645).any(|x| accent(x, 388)), "rotated edge");
    assert!(
        !(415..426).any(|x| accent(x, 345)),
        "stale unrotated handle"
    );
}

#[test]
fn pointer_drag_and_corner_resize_each_make_one_undo_step() {
    use slint::{
        LogicalPosition, PhysicalSize,
        platform::{PointerEventButton, WindowEvent},
    };
    let ui = window();
    // 1440 - 224 - 256 = 960. The slide is at 1:1 scale, below
    // the 40px title bar and the 46px toolbar.
    ui.window().set_size(PhysicalSize::new(1440, 840));
    ui.invoke_action(Command::Rectangle);
    ui.invoke_bounds(100., 100., 200., 120.);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    let drag = |x: f32, y: f32, dx: f32, dy: f32| {
        let start = LogicalPosition::new(128. + x, 149. + y);
        let end = LogicalPosition::new(start.x + dx, start.y + dy);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: start });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: start,
            button,
        });
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: end });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: end,
            button,
        });
    };
    drag(150., 160., 45., 20.);
    let moved = ui.get_selection();
    assert_eq!((moved.left, moved.top), (145., 120.));
    drag(345., 240., 30., 15.);
    let resized = ui.get_selection();
    assert_eq!((resized.w, resized.h), (230., 135.));
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().w, 200.);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().left, 100.);
}

#[test]
fn editable_odp_preserves_notes_shapes_and_text() {
    let deck = shara2e7_core::open(include_bytes!("../../../docs/english.odp")).unwrap();
    let (session, flattened) = import_deck(&deck).unwrap();
    assert!(!flattened && !session.is_dirty() && !session.can_undo());
    assert_eq!(session.slide_count(), deck.len());
    let titles = ["Cities on water", "Venice", "Alexandria"];
    assert_eq!(session.slide_count(), titles.len());
    for (i, slide) in session.slides().iter().enumerate() {
        assert_eq!(slide.notes, deck.slide(i).unwrap().notes);
        assert_eq!(slide.background, [249, 244, 233, 255]);
        assert_eq!(slide.elements.len(), 5);
        let artwork = [
            (ShapeKind::Ellipse, [231, 120, 68, 255]),
            (ShapeKind::Rect, [65, 166, 162, 255]),
            (ShapeKind::Ellipse, [7, 92, 103, 255]),
        ];
        for (element, (expected, color)) in slide.elements.iter().zip(artwork) {
            assert!(
                matches!(&element.kind, ElementKind::Shape { shape, fill: Some(fill), .. }
                if *shape == expected && *fill == color)
            );
        }
        for (element, text) in slide.elements[3..]
            .iter()
            .zip([titles[i], "A journey along the Mediterranean"])
        {
            let ElementKind::Shape {
                shape: ShapeKind::TextBox,
                paragraphs,
                ..
            } = &element.kind
            else {
                panic!("expected editable text on slide {i}");
            };
            assert_eq!(paragraphs[0].plain_text(), text);
        }
    }
}

#[test]
fn shortcuts_and_close_guard() {
    use slint::platform::{Key, WindowEvent};
    let ui = window();
    let press = |text| ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    let release = |text| {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text })
    };
    ui.invoke_action(Command::Columns);
    press(Key::Control.into());
    press("z".into());
    assert_eq!(ui.get_count(), 1);
    assert!(!ui.get_dirty());
    press(Key::Shift.into());
    press("Z".into());
    release(Key::Shift.into());
    assert_eq!(ui.get_count(), 2);
    press("z".into());
    press("y".into());
    release(Key::Control.into());
    assert_eq!(ui.get_count(), 2);
    ui.invoke_navigate(1);
    ui.invoke_action(Command::Visibility);
    ui.invoke_navigate(0);
    ui.invoke_action(Command::Visibility);
    press(Key::F5.into());
    assert!(!ui.get_error().is_empty());
    ui.invoke_action(Command::Visibility);
    press(Key::F5.into());
    assert!(ui.get_error().is_empty());
    ui.invoke_end_show();
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.get_confirm_close());
}

#[test]
fn arabic_checker_navigates_and_adds_a_title() {
    let ui = window();
    ui.set_ui_rtl(true);
    ui.invoke_action(Command::Blank);
    ui.invoke_palette_run(206);
    assert_eq!(ui.get_current(), 0);
    assert!(ui.get_review_status().contains("العنوان"));
    ui.invoke_review("select".into(), 1, "".into());
    assert_eq!(ui.get_current(), 1);
    ui.invoke_review("fix".into(), 1, "ملخص".into());
    assert_eq!(ui.get_review_count(), 1);
    assert_eq!(ui.get_current(), 0);
    ui.invoke_review("undo".into(), 0, "".into());
    assert_eq!(ui.get_review_count(), 2);
}

#[test]
fn reading_order_keyboard_history() {
    use slint::{
        Model,
        platform::{Key, WindowEvent},
    };
    let ui = window();
    ui.set_ui_rtl(false);
    ui.invoke_action(Command::Rectangle);
    ui.invoke_text_changed("First".into());
    ui.invoke_action(Command::Ellipse);
    ui.invoke_text_changed("Second".into());
    ui.invoke_palette_run(207);
    let first = || ui.get_review_rows().row_data(0).unwrap();
    assert!(first().contains("First"));
    for key in [Key::Control, Key::UpArrow] {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    }
    for key in [Key::UpArrow, Key::Control] {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    }
    assert!(first().contains("Second"));
    ui.invoke_review("undo".into(), 0, "".into());
    assert!(first().contains("First"));
    ui.invoke_review("redo".into(), 0, "".into());
    assert!(first().contains("Second"));
}

#[test]
fn shape_presets_stacking_and_invalid_edits() {
    let ui = window();
    let blue = Color::from_rgb_u8(38, 134, 235);
    ui.invoke_paint(Paint::Background, blue);
    assert_eq!(ui.get_paper(), blue);
    for cmd in [
        Command::Rectangle,
        Command::Rounded,
        Command::Ellipse,
        Command::Diamond,
        Command::Arrow,
    ] {
        ui.invoke_action(cmd);
        assert!(ui.get_selection().shape);
        ui.invoke_bounds(10., 10., 260., 130.);
    }
    ui.invoke_text_changed("Arrow".into());
    ui.invoke_action(Command::Back);
    ui.invoke_hit(100., 60.);
    assert!(ui.get_body().is_empty());
    ui.invoke_action(Command::RemoveElement);
    ui.invoke_hit(100., 60.);
    ui.invoke_action(Command::Front);
    ui.invoke_bounds(10., 10., 0., -5.);
    assert!(!ui.get_error().is_empty());
    assert_eq!(ui.get_selection().w, 260.);
    ui.invoke_notes_changed(
        "x".repeat(shara2e7_core::edit::MAX_SLIDE_NOTES_BYTES + 1)
            .into(),
    );
    assert!(ui.get_notes().is_empty());
    assert!(!ui.get_error().is_empty());
}

/// The line of a connector takes a colour with the same tools as an outline,
/// and keeps its width, its dashes and its arrowhead.
#[test]
fn a_connector_takes_another_colour() {
    use std::io::{Cursor, Read as _, Write as _};
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let blank = shara2e7_core::write::write_pptx_bytes(&blank).unwrap();
    let rest = r#"<a:prstDash val="dash"/><a:tailEnd type="triangle"/></a:ln>"#;
    let connector = format!(
        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="40" name="Connector 40"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="952500" y="952500"/><a:ext cx="1905000" cy="952500"/></a:xfrm><a:prstGeom prst="line"><a:avLst/></a:prstGeom><a:ln w="28575"><a:solidFill><a:srgbClr val="102030"/></a:solidFill>{rest}</p:spPr></p:cxnSp></p:spTree>"#
    );
    let mut from = zip::ZipArchive::new(Cursor::new(blank)).unwrap();
    let mut to = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..from.len() {
        let mut part = from.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if name == "ppt/slides/slide1.xml" {
            let xml = String::from_utf8(data).unwrap();
            data = xml.replace("</p:spTree>", &connector).into_bytes();
        }
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        to.start_file(name.as_str(), stored).unwrap();
        to.write_all(&data).unwrap();
    }
    let bytes = to.finish().unwrap().into_inner();
    let (session, flattened) = import_deck(&shara2e7_core::open(&bytes).unwrap()).unwrap();
    assert!(!flattened);

    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(session, None).unwrap();
    ui.show().unwrap();
    // All along it, on its dashes and between them.
    for i in 0..=20 {
        ui.invoke_hit(900., 600.);
        assert!(ui.get_selection().kept != Kept::Connector);
        ui.invoke_hit(110. + 9. * i as f32, 105. + 4.5 * i as f32);
        assert!(ui.get_selection().kept == Kept::Connector, "{i}");
    }
    ui.invoke_hit(200., 150.);
    let selection = ui.get_selection();
    assert!(selection.line && !selection.shape && selection.kept == Kept::Connector);
    assert_eq!(selection.stroke, Color::from_rgb_u8(0x10, 0x20, 0x30));
    let blue = Color::from_rgb_u8(38, 134, 235);
    // It has no inside.
    ui.invoke_paint(Paint::Fill, blue);
    assert!(!ui.get_error().is_empty() && !ui.get_dirty());
    ui.invoke_paint(Paint::Stroke, blue);
    assert!(ui.get_error().is_empty(), "{}", ui.get_error());
    assert_eq!(ui.get_selection().stroke, blue);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connector.pptx");
    let target = path.to_string_lossy().as_ref().into();
    assert!(ui.invoke_save_to(target, true), "{}", ui.get_error());
    let mut saved = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut xml = String::new();
    let mut slide = saved.by_name("ppt/slides/slide1.xml").unwrap();
    slide.read_to_string(&mut xml).unwrap();
    let line =
        format!(r#"<a:ln w="28575"><a:solidFill><a:srgbClr val="2686EB"/></a:solidFill>{rest}"#);
    assert!(xml.contains(&line), "{xml}");
    ui.invoke_action(Command::Undo);
    assert_eq!(
        ui.get_selection().stroke,
        Color::from_rgb_u8(0x10, 0x20, 0x30)
    );
}

#[test]
fn powerpoint_placeholders_and_tables_are_editable() {
    for (bytes, table) in [
        (
            include_bytes!("../../../docs/pptx-text.pptx").as_slice(),
            false,
        ),
        (
            include_bytes!("../../../docs/pptx-table.pptx").as_slice(),
            true,
        ),
    ] {
        let source = shara2e7_core::open(bytes).unwrap();
        let (session, flattened) = import_deck(&source).unwrap();
        assert!(!flattened);
        let elements = &session.slides()[0].elements;
        assert_eq!(elements.len(), 2);
        assert_eq!(elements[0].bounds.x, 40.);
        let ElementKind::Shape { paragraphs, .. } = &elements[0].kind else {
            panic!("missing title")
        };
        assert!(paragraphs[0].rtl && paragraphs[0].runs[0].bold);
        assert_eq!(paragraphs[0].runs[0].font_size, 33.);
        assert_eq!(paragraphs[0].plain_text(), "مدن على الماء");
        if table {
            assert!(
                matches!(&elements[1].kind,ElementKind::Table{rows,rtl:true,..} if rows[1].cells[0].paragraphs[0].plain_text()=="الإسكندرية")
            );
        } else {
            assert!(
                matches!(&elements[1].kind,ElementKind::Shape{paragraphs,..} if paragraphs[0].rtl && paragraphs[0].plain_text().contains('\n'))
            );
        }
        assert!(!session.to_deck().unwrap().slide(0).unwrap().truncated);
    }
}

#[test]
fn inspector_flushes_before_selection_navigation_and_history() {
    let ui = window();
    ui.invoke_action(Command::TextBox);
    ui.invoke_bounds(10., 20., 180., 90.);
    ui.invoke_text_changed("First".into());
    ui.invoke_action(Command::TextBox);
    ui.invoke_bounds(400., 20., 180., 90.);
    ui.invoke_text_changed("Second".into());
    let stale = ui.invoke_draft(Geometry::Left, "420".into());
    ui.invoke_hit(30., 40.);
    assert_eq!(ui.get_body(), "First");
    ui.invoke_draft(Geometry::Left, "60".into());
    ui.invoke_finish(stale);
    assert_eq!(ui.get_selection().left, 10.);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().left, 10.);
    ui.invoke_action(Command::Redo);
    assert_eq!(ui.get_selection().left, 60.);
    ui.invoke_hit(440., 40.);
    assert_eq!(ui.get_selection().left, 420.);
    assert_eq!(ui.get_body(), "Second");
    ui.invoke_action(Command::Blank);
    ui.invoke_navigate(0);
    ui.invoke_notes_changed("Speaker".into());
    ui.invoke_hit(440., 40.);
    let ticket = ui.invoke_draft(Geometry::Width, "200".into());
    ui.invoke_navigate(1);
    ui.invoke_finish(ticket);
    assert!(ui.get_notes().is_empty());
    ui.invoke_navigate(0);
    ui.invoke_hit(440., 40.);
    assert_eq!(ui.get_notes(), "Speaker");
    assert_eq!(ui.get_selection().w, 200.);
}

#[test]
fn import_and_save_as_shortcuts() {
    use slint::platform::{Key, WindowEvent};
    let ui = window();
    let chord = |keys: &[SharedString]| {
        for text in keys {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        }
        for text in keys.iter().rev() {
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
        }
    };
    for (id, rtl) in [(891, false), (892, true), (893, true)] {
        ui.set_ui_rtl(rtl);
        ui.invoke_palette_run(id);
        assert!(ui.get_writing());
        chord(&[Key::Escape.into()]);
        assert!(!ui.get_modal() && !ui.get_dirty());
    }
    ui.set_ui_rtl(false);
    chord(&[Key::F12.into()]);
    assert!(ui.get_writing());
    chord(&[Key::Escape.into()]);
    assert!(!ui.get_writing());
    chord(&[Key::Control.into(), Key::Shift.into(), "S".into()]);
    assert!(ui.get_writing());
}

#[test]
fn pending_geometry_is_in_ctrl_s_output_and_close_guard() {
    use slint::platform::{Key, WindowEvent};
    let ui = window();
    ui.invoke_action(Command::Rectangle);
    let ticket = ui.invoke_draft(Geometry::Angle, "28".into());
    for text in [Key::Control.into(), "s".into()] {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    }
    assert_eq!(ui.get_selection().angle, 28.);
    ui.invoke_finish(ticket);
    let path = std::env::temp_dir().join(format!("shara2e7-draft-{}.pptx", std::process::id()));
    assert!(ui.invoke_save_to(path.to_string_lossy().as_ref().into(), false));
    let saved = shara2e7_core::open(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();
    let (session, flat) = import_deck(&saved).unwrap();
    assert!(!flat);
    assert_eq!(session.slides()[0].elements[0].rotation_deg, 28.);
    assert!(!ui.get_dirty());
    ui.invoke_draft(Geometry::Top, "70".into());
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.get_confirm_close());
    assert_eq!(ui.get_selection().top, 70.);
}

#[test]
fn presenter_steps_sync_notes_preview_and_editable_slide() {
    let ui = window();
    ui.invoke_notes_changed("Start".into());
    ui.invoke_action(Command::Blank);
    ui.invoke_action(Command::Visibility);
    ui.invoke_notes_changed("Hidden".into());
    ui.invoke_action(Command::Blank);
    ui.invoke_notes_changed("End".into());
    ui.invoke_action(Command::Rectangle);
    let ticket = ui.invoke_draft(Geometry::Angle, "35".into());
    ui.invoke_present(false);
    assert!(ui.get_presenting(), "{}", ui.get_error());
    assert_eq!(ui.get_completed(), ticket);
    assert_eq!(ui.get_current(), 0);
    assert_eq!(ui.get_notes(), "Start");
    assert_eq!(ui.get_following(), 2);
    assert!(ui.get_preview().size().width > 0);
    ui.invoke_show_step(1, false);
    assert_eq!(ui.get_current(), 2);
    assert_eq!(ui.get_notes(), "End");
    assert_eq!(ui.get_following(), -1);
    assert_eq!(ui.get_preview().size().width, 0);
    ui.invoke_show_step(-1, false);
    assert_eq!(ui.get_current(), 0);
    ui.invoke_show_step(-1, true);
    assert_eq!(ui.get_current(), 2);
    ui.invoke_end_show();
    assert!(!ui.get_presenting());
    ui.invoke_hit(480., 270.);
    assert_eq!(ui.get_selection().angle, 35.);
    ui.invoke_navigate(1);
    ui.invoke_present(true);
    assert_eq!(ui.get_current(), 2);
    ui.invoke_end_show();
}

/// Screenshots of the editor with the kit title bar, from the software
/// renderer. Run alone: `KIT_SCREENSHOTS=dir cargo test -p shara2e7-slint
/// kit_screenshots -- --ignored --exact editor::tests::kit_screenshots`.
#[test]
#[ignore = "writes screenshots; needs its own process for the software renderer"]
fn kit_screenshots() {
    use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
    let Some(dir) = std::env::var_os("KIT_SCREENSHOTS") else {
        return;
    };
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: true,
        threading: false,
    })))
    .unwrap();
    let deck = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    let frame = image(&deck.to_deck().unwrap().slide(0).unwrap(), 1600).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_document_name("عرض_الربع_الثالث.pptx".into());
    ui.show().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    for (name, rtl, dark, width, height) in [
        ("arabic-dark-1440", true, true, 1440, 900),
        ("arabic-light-1440", true, false, 1440, 900),
        ("english-dark-1440", false, true, 1440, 900),
        ("english-light-1440", false, false, 1440, 900),
        ("arabic-dark-1000", true, true, 1000, 700),
    ] {
        ui.window()
            .set_size(slint::PhysicalSize::new(width, height));
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        ui.set_frame(frame.clone());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
        let shot = ui.window().take_snapshot().unwrap();
        let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
        pix.data_mut().copy_from_slice(shot.as_bytes());
        std::fs::write(
            Path::new(&dir).join(format!("{name}.png")),
            pix.encode_png().unwrap(),
        )
        .unwrap();
    }
}

/// The optional directory adds external samples without redistributing them.
#[test]
fn save_corpus_round_trip_or_warning() {
    i_slint_backend_testing::init_no_event_loop();
    let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs")];
    if let Some(dir) = std::env::var_os("MAKTAB_SAVE_SAMPLES") {
        dirs.push(dir.into());
    }
    for dir in dirs {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let src = entry.path();
            let name = src.file_name().unwrap().to_str().unwrap();
            if name.starts_with("out-") || !name.ends_with(".pptx") {
                continue;
            }
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join(name);
            let bytes = std::fs::read(&src).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            let Ok(ui) = open_editor(path.clone(), bytes.clone()) else {
                println!("refused {name}");
                continue;
            };
            ui.set_ui_rtl(false);
            ui.invoke_quick_save(false);
            let warning = ui.get_save_warning();
            let output = std::fs::read(&path).unwrap();
            if warning.is_empty() {
                assert!(ui.get_error().is_empty(), "{name}: {}", ui.get_error());
                assert!(
                    maktab_kit::ooxml::Loss::inspect(&bytes, Some(&output))
                        .warning(false)
                        .is_empty(),
                    "{name}"
                );
                println!("retained {name}");
            } else {
                assert_eq!(output, bytes, "{name}");
                println!("warned {name}: {warning}");
                if name == "animation-sound-embedded.pptx" {
                    assert!(warning.contains("Animations") && warning.contains("Sounds"));
                }
                ui.invoke_quick_save(true);
                assert!(ui.get_error().is_empty(), "{name}: {}", ui.get_error());
                assert!(ui.get_save_warning().is_empty(), "{name}");
                if name == "fade.pptx" {
                    let saved = shara2e7_core::open(&std::fs::read(&path).unwrap()).unwrap();
                    assert!(
                        import_deck(&saved)
                            .unwrap()
                            .0
                            .slides()
                            .iter()
                            .any(|s| s.fade)
                    );
                }
                ui.invoke_quick_save(false);
                assert!(ui.get_save_warning().is_empty(), "{name}");
            }
            // Reopen the writer's output as a new document and make a real edit.
            let second = open_editor(path.clone(), std::fs::read(&path).unwrap()).unwrap();
            let source = std::fs::read(&path).unwrap();
            let (session, _) = import_deck(&shara2e7_core::open(&source).unwrap()).unwrap();
            let native = session.losses().is_empty();
            second.invoke_action(Command::TextBox);
            assert!(second.get_dirty(), "{name}");
            second.invoke_quick_save(false);
            if !native {
                assert!(!second.get_save_warning().is_empty(), "{name}");
                assert_eq!(std::fs::read(&path).unwrap(), source);
                second.invoke_quick_save(true);
            }
            assert!(
                second.get_save_warning().is_empty(),
                "{name}: {}",
                second.get_save_warning()
            );
            assert!(!second.get_dirty(), "{name}");
        }
    }
}

#[test]
fn diagram_commands_select_the_first_node_and_announce_in_both_languages() {
    let ui = window();
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        ui.invoke_action(Command::DiagramProcess);
        let first = ui.get_selection();
        assert!(first.shape && first.writable);
        assert!(
            ui.get_error()
                .contains(if rtl { "الرسم" } else { "Diagram created" })
        );
        assert!(ui.invoke_select_next(true));
        assert_eq!(first.left > ui.get_selection().left, rtl);
        ui.invoke_action(Command::Undo);
        assert!(!ui.get_selection().active);
        assert!(!ui.get_dirty());
    }
}

#[test]
fn connectors_by_keyboard_and_canvas() {
    let ui = window();
    ui.invoke_action(Command::Rectangle);
    ui.invoke_bounds(20., 20., 100., 80.);
    ui.invoke_action(Command::Rectangle);
    ui.invoke_bounds(420., 120., 100., 80.);
    ui.invoke_action(Command::StartConnector);
    assert!(ui.invoke_select_next(false));
    ui.invoke_action(Command::ElbowConnector);
    assert!(ui.get_selection().kept == Kept::Connector);
    ui.invoke_action(Command::CurvedConnector);
    ui.invoke_action(Command::Undo);
    assert!(ui.get_selection().kept == Kept::Connector);
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_selection().active);
    ui.invoke_hit(50., 50.);
    ui.invoke_hit_also(450., 150.);
    ui.invoke_action(Command::StraightConnector);
    assert!(ui.get_selection().kept == Kept::Connector);
}

#[test]
fn rehearsal_cancel_save_and_undo() {
    let ui = window();
    ui.invoke_action(Command::Blank);
    ui.set_rehearsing(true);
    ui.invoke_present(false);
    ui.invoke_rehearsal(0);
    assert!(ui.get_paused());
    ui.invoke_rehearsal(1);
    assert_eq!(ui.get_slide_time(), "00:00");
    ui.invoke_end_show();
    ui.invoke_load_show();
    assert!(ui.get_options().seconds.is_empty());
    assert!(!ui.get_paused());
    ui.set_rehearsing(true);
    ui.invoke_present(false);
    ui.invoke_show_step(1, false);
    ui.invoke_rehearsal(2);
    assert!(!ui.get_presenting());
    for i in 0..2 {
        ui.invoke_navigate(i);
        ui.invoke_load_show();
        assert!(!ui.get_options().seconds.is_empty());
    }
    ui.invoke_action(Command::Undo);
    ui.invoke_load_show();
    assert!(ui.get_options().seconds.is_empty());
    ui.invoke_action(Command::Redo);
    ui.invoke_load_show();
    assert!(!ui.get_options().seconds.is_empty());
}

#[test]
fn kiosk_uses_timer_steps_and_wraps_within_range() {
    let ui = window();
    ui.invoke_action(Command::Blank);
    ui.invoke_action(Command::Blank);
    ui.invoke_load_show();
    let mut o = ui.get_options();
    o.slides = "2-3".into();
    o.kiosk = true;
    o.looping = true;
    o.seconds = "3.75".into();
    ui.set_options(o);
    assert!(ui.invoke_apply_show());
    ui.invoke_present(false);
    assert_eq!(ui.get_current(), 1);
    ui.invoke_show_step(1, false);
    assert_eq!(ui.get_current(), 1);
    ui.invoke_show_step(0, false);
    assert_eq!(ui.get_current(), 2);
    assert_eq!(ui.get_following(), 1);
    ui.invoke_show_step(0, false);
    assert_eq!(ui.get_current(), 1);
    ui.invoke_end_show();
}

#[test]
fn read_only_contents_are_listed_in_both_directions() {
    let ui = window();
    ui.set_ui_rtl(false);
    ui.set_preserved_en(
        preserved_notice(&[KeptKind::Chart, KeptKind::Diagram, KeptKind::Ole], false).into(),
    );
    ui.set_preserved_ar(
        preserved_notice(&[KeptKind::Chart, KeptKind::Diagram, KeptKind::Ole], true).into(),
    );
    assert_eq!(
        ui.get_preserved_notice().as_str(),
        "Read-only content: Chart, SmartArt, OLE object"
    );
    ui.set_ui_rtl(true);
    assert_eq!(
        ui.get_preserved_notice().as_str(),
        "محتوى للقراءة فقط: مخطط بياني، SmartArt، كائن OLE"
    );
    use slint::platform::{Key, WindowEvent};
    let press = |key: Key| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() })
    };
    press(Key::F6);
    assert!(ui.get_preserved_focused());
    press(Key::Escape);
    assert!(!ui.get_preserved_focused());
    assert!(preserved_notice(&[], true).is_empty());
}

#[test]
fn slide_effect_label_follows_navigation_and_language() {
    i_slint_backend_testing::init_no_event_loop();
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck.set_show(deck.show_settings().clone(), &[(0, Some(3000))])
        .unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    assert_eq!(
        ui.invoke_effect_label(0).as_str(),
        "Transition or animation"
    );
    ui.set_ui_rtl(true);
    assert_eq!(ui.invoke_effect_label(0).as_str(), "انتقال أو حركة");
    ui.invoke_action(Command::Title);
    assert!(ui.invoke_effect_label(1).is_empty());
    ui.invoke_navigate(0);
    assert!(!ui.invoke_effect_label(ui.get_current()).is_empty());
}

#[test]
fn custom_show_arabic_input_and_presenter_order() {
    let ui = window();
    ui.invoke_action(Command::Blank);
    ui.invoke_action(Command::Blank);
    ui.invoke_load_custom(-1);
    ui.set_custom_name("مختصر".into());
    ui.set_custom_pages("٣، ١، ٣".into());
    assert!(ui.invoke_edit_custom("play".into()));
    ui.invoke_present(false);
    assert!(ui.get_presenting(), "{}", ui.get_error());
    assert_eq!(ui.get_current(), 2);
    assert_eq!(ui.get_following(), 0);
    ui.invoke_show_step(1, false);
    assert_eq!(ui.get_current(), 0);
    assert_eq!(ui.get_following(), 2);
    ui.invoke_end_show();
    ui.invoke_load_custom(0);
    assert_eq!(ui.get_custom_name(), "مختصر");
    assert!(ui.invoke_edit_custom("delete".into()));
    assert_eq!(ui.get_custom_count(), 0);
    ui.invoke_action(Command::Undo);
    ui.invoke_load_custom(0);
    assert_eq!(ui.get_custom_pages(), "3, 1, 3");
}

#[test]
fn section_rows_follow_history_and_folding() {
    use slint::Model;
    let ui = window();
    ui.set_ui_rtl(true);
    ui.invoke_action(Command::Blank);
    ui.invoke_section_action(crate::SectionAction::Add, -1, "البحر".into());
    assert_eq!(ui.get_film_rows().row_count(), 4);
    ui.invoke_section_action(crate::SectionAction::Fold, 1, "".into());
    assert_eq!(ui.get_film_rows().row_count(), 3);
    ui.invoke_section_action(crate::SectionAction::Earlier, 1, "".into());
    assert_eq!(ui.get_current(), 0);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_current(), 1);
    ui.invoke_action(Command::Redo);
    assert_eq!(ui.get_current(), 0);
}

#[test]
fn applying_a_layout_announces_the_change_without_adding_a_slide() {
    let ui = window();
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        ui.invoke_apply_layout(false, 3);
        assert_eq!(ui.get_count(), 1);
        assert_eq!(
            ui.get_error().as_str(),
            if rtl {
                "طُبّق التخطيط على الشريحة."
            } else {
                "Layout applied to the slide."
            }
        );
        assert!(ui.get_can_undo());
        ui.invoke_action(Command::Undo);
        assert!(ui.get_can_redo());
    }
}

#[test]
fn format_painter_once_locked_and_clear() {
    use slint::platform::{Key, WindowEvent};
    let ui = window();
    let shortcut = |key: SharedString| {
        let keys = [Key::Control.into(), Key::Shift.into(), key];
        for text in keys.iter().cloned() {
            ui.window().dispatch_event(WindowEvent::KeyPressed { text });
        }
        for text in keys.into_iter().rev() {
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
    };
    for (x, text) in [(20., "Source"), (260., "First"), (500., "Second")] {
        ui.invoke_action(Command::TextBox);
        ui.invoke_text_changed(text.into());
        ui.invoke_bounds(x, 30., 180., 80.);
        ui.invoke_action(Command::Ltr);
        if ui.get_selection().bold {
            ui.invoke_action(Command::Bold);
        }
    }
    ui.invoke_hit(60., 60.);
    ui.invoke_action(Command::Bold);
    ui.invoke_action(Command::Rtl);
    ui.invoke_choose_part(0, 3);
    shortcut("C".into());
    assert!(ui.get_has_format() && !ui.get_painting());
    ui.invoke_hit(300., 60.);
    shortcut("V".into());
    assert!(ui.get_selection().bold && !ui.get_selection().rtl);
    assert!(!ui.get_has_format());
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_selection().bold);
    ui.invoke_hit(60., 60.);
    ui.invoke_action(Command::FormatPainter);
    assert!(ui.get_painting());
    ui.invoke_hit(300., 60.);
    assert!(ui.get_selection().rtl && !ui.get_painting());
    ui.invoke_action(Command::Undo);
    ui.invoke_hit(60., 60.);
    ui.invoke_action(Command::LockPainter);
    for x in [300., 540.] {
        ui.invoke_hit(x, 60.);
        assert!(ui.get_selection().bold && ui.get_selection().rtl);
        assert!(ui.get_painter_locked());
    }
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Escape.into(),
        });
    assert!(!ui.get_has_format() && !ui.get_painting());
    ui.invoke_action(Command::ClearFormatting);
    assert!(!ui.get_selection().bold);
    assert_eq!(ui.get_body(), "Second");
    ui.invoke_action(Command::Undo);
    assert!(ui.get_selection().bold);
    ui.invoke_action(Command::Redo);
    assert!(!ui.get_selection().bold);
}

#[test]
fn presenter_remote_grid_and_number_shortcuts() {
    use slint::{
        Model,
        platform::{Key, WindowEvent},
    };
    let ui = window();
    ui.set_ui_rtl(false);
    for _ in 1..10 {
        ui.invoke_action(Command::Blank);
    }
    ui.invoke_navigate(1);
    ui.invoke_action(Command::Visibility);
    let press = |text: SharedString| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    press(Key::F5.into());
    assert!(ui.get_presenting());
    for (key, blank) in [("B", 1), (".", 0), ("w", 2), (",", 0)] {
        press(key.into());
        assert_eq!(ui.get_show_view().blank, blank);
        assert_eq!(ui.get_current(), 0);
    }
    press(Key::PageDown.into());
    assert_eq!(ui.get_current(), 2);
    press(Key::PageUp.into());
    assert_eq!(ui.get_current(), 0);
    press("d".into());
    press(Key::LeftArrow.into());
    assert_eq!(ui.get_current(), 2);
    press(Key::RightArrow.into());
    assert_eq!(ui.get_current(), 0);
    press("2".into());
    press(Key::Return.into());
    assert_eq!(ui.get_current(), 0);
    assert_eq!(ui.get_show_view().status, "Slide unavailable");
    for digit in ["١", "٠"] {
        press(digit.into());
    }
    press(Key::Return.into());
    assert_eq!(ui.get_current(), 9);
    press("G".into());
    assert_eq!(ui.get_show_view().tiles.row_count(), 3);
    press(Key::Home.into());
    let grid = ui.get_show_view();
    assert_eq!(grid.tiles.row_count(), 6);
    assert_eq!(grid.tiles.row_data(1).unwrap().number, 3);
    assert!(grid.tiles.row_data(0).unwrap().frame.size().width > 0);
    press(Key::LeftArrow.into());
    press(Key::Return.into());
    assert_eq!(ui.get_current(), 2);
    press("g".into());
    ui.invoke_show_pick(2);
    assert_eq!(ui.get_current(), 3);
    press("g".into());
    press(Key::Escape.into());
    assert!(ui.get_presenting());
    assert_eq!(ui.get_show_view().tiles.row_count(), 0);
    press(Key::Escape.into());
    assert!(!ui.get_presenting());
    press(Key::F5.into());
    press(Key::F5.into());
    assert!(!ui.get_presenting());
}

#[test]
fn presenter_pointer_pan_erase_and_exit_choice() {
    let ui = window();
    ui.set_ui_rtl(true);
    let key = |k: &str| assert!(ui.invoke_show_key(k.into()));
    let drag = || {
        ui.invoke_show_point(1, 0.2, 0.5);
        ui.invoke_show_point(2, 0.8, 0.5);
        ui.invoke_show_point(3, 0.8, 0.5);
    };
    ui.invoke_present(false);
    key("l");
    ui.invoke_show_point(0, 0.3, 0.7);
    assert!(ui.get_show_view().laser);
    assert_eq!(ui.get_show_view().status, "مؤشر ليزر");
    key("+");
    drag();
    let view = ui.get_show_view();
    assert!(!view.laser);
    assert_eq!((view.zoom, view.dx, view.dy), (2., 0.5, 0.));
    key("-");
    assert_eq!(ui.get_show_view().dx, 0.);
    key("i");
    drag();
    assert!(ui.get_show_view().ink.size().width > 0);
    key("e");
    ui.invoke_show_point(1, 0.5, 0.5);
    ui.invoke_show_point(3, 0.5, 0.5);
    assert_eq!(ui.get_show_view().ink.size().width, 0);
    key("z");
    assert!(ui.get_show_view().ink.size().width > 0);
    key("x");
    ui.invoke_show_point(1, 0.5, 0.3);
    ui.invoke_show_point(3, 0.5, 0.7);
    assert!(ui.get_show_view().ink.size().width > 0);
    key("z");
    key("y");
    key("h");
    drag();
    ui.invoke_end_show();
    assert!(!ui.get_dirty());
    ui.invoke_present(false);
    assert_eq!(ui.get_show_view().ink.size().width, 0);
    key("i");
    key(" ");
    for _ in 0..8 {
        assert!(ui.invoke_show_key(slint::platform::Key::LeftArrow.into()));
    }
    key(" ");
    assert!(ui.get_show_view().cursor && ui.get_show_view().lx < 0.5);
    key("t");
    assert_eq!(ui.get_show_view().status, "تحويل الحبر إلى شكل");
    key("k");
    ui.invoke_end_show();
    assert!(ui.get_dirty(), "{}", ui.get_error());
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_dirty());
}

#[test]
fn audience_forwards_tools_before_advancing_and_respects_remote_keys() {
    use slint::platform::{Key, WindowEvent};
    let ui = window();
    ui.invoke_action(Command::Blank);
    ui.invoke_present(false);
    let audience = Audience::new().unwrap();
    let host = ui.as_weak();
    audience.on_show_key(move |key| host.unwrap().invoke_show_key(key));
    let host = ui.as_weak();
    audience.on_step(move |delta| host.unwrap().invoke_show_step(delta, false));
    let host = ui.as_weak();
    audience.on_finish(move || host.unwrap().invoke_end_show());
    audience.show().unwrap();
    let press = |text: SharedString| {
        audience
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        audience
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    press(".".into());
    assert_eq!(ui.get_show_view().blank, 1);
    press("b".into());
    press(Key::PageDown.into());
    assert_eq!(ui.get_current(), 1);
    press(Key::PageUp.into());
    assert_eq!(ui.get_current(), 0);
    press("1".into());
    press(Key::Return.into());
    assert_eq!(ui.get_current(), 0);
    press(Key::F5.into());
    assert!(!ui.get_presenting());
    audience.hide().unwrap();
}

#[test]
fn edit_points_keyboard_and_bilingual_live_message() {
    use slint::{
        Model,
        platform::{Key, WindowEvent},
    };
    let ui = window();
    let g = ui.global::<crate::ReadyShapes>();
    let key = |text: SharedString| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        g.invoke_path_action("curve".into(), 0., 0.);
        for (x, y) in [(60., 50.), (80., 120.), (140., 90.)] {
            g.invoke_path_action("down".into(), x, y);
        }
        assert!(g.get_draft().contains('C'));
        assert!(
            g.get_message()
                .contains(if rtl { "النقطة" } else { "Point" })
        );
        key(Key::Tab.into());
        assert_eq!(g.get_point(), 0);
        key(Key::RightArrow.into());
        assert_eq!(g.get_points().row_data(0).unwrap().x, 61.);
        key("h".into());
        assert!(
            g.get_message()
                .contains(if rtl { "مقبض" } else { "Handle" })
        );
        let before = g.get_draft();
        key(Key::DownArrow.into());
        assert_ne!(g.get_draft(), before);
        key("+".into());
        assert_eq!(g.get_points().row_count(), 4);
        key(Key::Delete.into());
        assert_eq!(g.get_points().row_count(), 3);
        key("o".into());
        assert!(g.get_draft().ends_with('Z'));
        key(Key::Return.into());
        assert!(g.get_mode().is_empty());
        g.invoke_path_action("edit".into(), 0., 0.);
        assert_eq!(g.get_mode(), "edit");
        key(Key::Escape.into());
        assert!(g.get_mode().is_empty());
        ui.invoke_action(Command::Undo);
    }
}

#[test]
fn motion_editor_and_reduced_motion_step_order() {
    let ui = window();
    ui.set_ui_rtl(true);
    ui.set_reduce_motion(true);
    ui.invoke_action(Command::Rectangle);
    let action = |cmd: &str| ui.invoke_motion_action(cmd.into());
    action("load");
    assert_eq!(ui.get_transition_direction(), 1);
    ui.set_transition_kind(2);
    action("apply");
    ui.set_effect_kind(1);
    action("add");
    ui.set_effect_phase(2);
    action("add");
    assert_eq!(ui.get_effect_count(), 2);
    action("up");
    assert_eq!(ui.get_effect_index(), 0);
    action("down");
    ui.set_effect_kind(4);
    action("edit");
    action("prev");
    assert_eq!(ui.get_effect_phase(), 0);
    action("next");
    assert_eq!(ui.get_effect_kind(), 4);
    action("remove");
    assert_eq!(ui.get_effect_count(), 1);
    ui.invoke_action(Command::Undo);
    action("load");
    assert_eq!(ui.get_effect_count(), 2);
    ui.invoke_action(Command::Blank);
    ui.invoke_present(false);
    assert!(ui.get_presenting(), "{}", ui.get_error());
    for (step, index) in [(1, 0), (-1, 0), (1, 0), (1, 0), (1, 1)] {
        ui.invoke_show_step(step, false);
        assert_eq!(ui.get_current(), index);
    }
    ui.invoke_end_show();
}

#[test]
fn insert_symbol_and_edit_an_arabic_equation_from_the_palette() {
    let ui = window();
    ui.set_ui_rtl(true);
    ui.invoke_palette_run(971);
    assert_eq!(ui.get_special_mode(), 971);
    ui.invoke_search_symbols("جذر".into(), 3);
    assert!(ui.invoke_apply_special());
    ui.set_special_mode(0);
    assert_eq!(ui.get_body(), "√");
    ui.invoke_palette_run(971);
    ui.invoke_search_symbols("".into(), 7);
    assert!(ui.invoke_apply_special());
    ui.set_special_mode(0);
    assert_eq!(ui.get_body(), "√√");
    ui.invoke_palette_run(972);
    assert!(ui.get_math_rtl());
    ui.set_special_text(r"\frac{س}{٢}".into());
    ui.invoke_math_preview(ui.get_special_text(), true);
    assert!(ui.get_math_description().contains("كسر"));
    assert!(ui.invoke_apply_special());
    ui.set_special_mode(0);
    ui.invoke_palette_run(972);
    assert_eq!(ui.get_special_text(), r"\frac{س}{٢}");
    ui.set_special_text("س^٢".into());
    assert!(ui.invoke_apply_special());
    ui.set_special_mode(0);
    assert_eq!(ui.get_body(), "√√س^٢");
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_body(), r"√√\frac{س}{٢}");
}

#[test]
fn editor_draw_convert_and_erase_in_both_directions() {
    let ui = window();
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        ui.invoke_palette_run(973);
        assert_eq!(ui.get_ink_tool(), 973);
        let (a, b) = if rtl { (210., 10.) } else { (10., 210.) };
        ui.invoke_ink_event(1, a, 50.);
        ui.invoke_ink_event(2, 115., 50.);
        ui.invoke_ink_event(3, b, 50.);
        assert!(ui.get_selection().kept == Kept::Ink);
        ui.invoke_palette_run(977);
        assert!(ui.get_selection().shape);
        ui.invoke_action(Command::Undo);
        ui.invoke_palette_run(975);
        ui.invoke_ink_event(1, 100., 10.);
        ui.invoke_ink_event(3, 100., 100.);
        ui.invoke_palette_run(975);
        assert_eq!(ui.get_ink_tool(), 0);
        assert!(ui.get_error().is_empty());
    }
}

#[test]
fn extracting_an_embedded_file_requires_consent_and_a_new_destination() -> Result<()> {
    use std::io::{Cursor, Read as _, Write as _};
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    let bytes = shara2e7_core::write::write_pptx_bytes(&deck)?;
    let mut parts = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut package = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let frame = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="Embedded file"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="952500" y="952500"/><a:ext cx="1905000" cy="952500"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/presentationml/2006/ole"><p:oleObj r:id="rId77" progId="Package"><p:embed/></p:oleObj></a:graphicData></a:graphic></p:graphicFrame></p:spTree>"#;
    let rel = r#"<Relationship Id="rId77" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="../embeddings/oleObject1.bin"/></Relationships>"#;
    for i in 0..parts.len() {
        let mut part = parts.by_index(i)?;
        let name = part.name().unwrap().into_owned();
        package.start_file(name.as_str(), stored)?;
        if let Some((end, insert)) = match name.as_str() {
            "ppt/slides/slide1.xml" => Some(("</p:spTree>", frame)),
            "ppt/slides/_rels/slide1.xml.rels" => Some(("</Relationships>", rel)),
            "[Content_Types].xml" => Some((
                "</Types>",
                r#"<Override PartName="/ppt/embeddings/oleObject1.bin" ContentType="application/vnd.openxmlformats-officedocument.oleObject"/></Types>"#,
            )),
            _ => None,
        } {
            let mut xml = String::new();
            part.read_to_string(&mut xml)?;
            package.write_all(xml.replace(end, insert).as_bytes())?;
        } else {
            std::io::copy(&mut part, &mut package)?;
        }
    }
    package.start_file("ppt/embeddings/oleObject1.bin", stored)?;
    package.write_all(b"embedded bytes")?;
    let bytes = package.finish()?.into_inner();
    let (session, flat) = import_deck(&shara2e7_core::open(&bytes)?)?;
    assert!(!flat);
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(session, None)?;
    ui.show().unwrap();
    ui.invoke_hit(150., 150.);
    assert!(ui.get_selection().kept == Kept::Ole);
    ui.invoke_palette_run(970);
    assert_eq!(ui.get_special_mode(), 970);
    assert!(!ui.get_trust_file());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("saved.bin");
    ui.set_special_text(path.to_string_lossy().as_ref().into());
    assert!(!ui.invoke_apply_special() && !path.exists());
    ui.set_trust_file(true);
    assert!(ui.invoke_apply_special());
    assert_eq!(std::fs::read(&path)?, b"embedded bytes");
    assert!(!ui.invoke_apply_special());
    assert!(!ui.get_dirty());
    Ok(())
}

#[test]
fn offline_animation_editor_and_show_share_controls_and_arabic_captions() -> Result<()> {
    use ::image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
    use std::io::Write;
    let ui = window();
    ui.set_ui_rtl(true);
    let mut file = tempfile::Builder::new().suffix(".gif").tempfile()?;
    {
        let mut encoder = GifEncoder::new(&mut file);
        for tone in [10, 220] {
            let frame = RgbaImage::from_pixel(4, 4, Rgba([tone, 10, 60, 255]));
            encoder.encode_frame(Frame::from_parts(
                frame,
                0,
                0,
                Delay::from_numer_denom_ms(1000, 1),
            ))?;
        }
    }
    file.flush()?;
    let mut track = tempfile::Builder::new().suffix(".srt").tempfile()?;
    writeln!(track, "1\n00:00:00,500 --> 00:00:01,700\nأهلاً")?;
    ui.invoke_palette_run(242);
    assert!(ui.get_media_open() && ui.get_modal());
    ui.set_media_path(file.path().to_string_lossy().as_ref().into());
    ui.set_track_path(track.path().to_string_lossy().as_ref().into());
    let mut form = ui.get_media_form();
    form.start = "٢٥٠".into();
    form.end = "١٧٥٠".into();
    form.bookmarks = "1000=هنا".into();
    form.automatic = true;
    assert!(ui.invoke_apply_media(form));
    ui.set_media_open(false);
    assert!(ui.get_clip_selected());
    ui.invoke_palette_run(244);
    assert!(ui.get_clip_view().playing);
    assert!(ui.invoke_media_event("v".into(), 0., 0.));
    assert!(!ui.get_clip_view().playing);
    assert!(ui.invoke_media_event("seek".into(), 0.5, 0.));
    assert!(ui.get_clip_view().caption.starts_with('\u{200f}'));
    assert!(ui.get_clip_view().frame.size().width > 0);
    ui.invoke_palette_run(243);
    assert_eq!(ui.get_media_form().end, "1750");
    ui.set_media_open(false);
    ui.invoke_present(false);
    assert!(ui.get_presenting() && ui.get_clip_view().playing);
    // T converts ink while a pen is in hand, and picks a clip otherwise.
    ui.invoke_show_key("i".into());
    let before = ui.get_clip_view().status;
    assert!(ui.invoke_show_key("t".into()));
    assert_eq!(ui.get_show_view().status, "ارسم شكلاً أولاً");
    assert_eq!(ui.get_clip_view().status, before);
    ui.invoke_show_key("i".into());
    assert!(ui.invoke_show_key("ة".into()));
    assert!(ui.get_clip_view().muted);
    assert!(ui.invoke_show_key("v".into()));
    assert!(!ui.get_clip_view().playing);
    assert!(ui.invoke_show_key("f".into()));
    assert!(ui.get_clip_view().caption.contains("أهلاً"));
    assert!(ui.invoke_show_key("c".into()));
    assert!(ui.get_clip_view().caption.is_empty());
    ui.invoke_end_show();
    assert!(!ui.get_clip_view().active);
    Ok(())
}

#[test]
fn timing_pane_drag_keyboard_painter_and_trigger_navigation() {
    use slint::platform::{Key, WindowEvent};
    let ui = window();
    ui.set_ui_rtl(true);
    ui.set_reduce_motion(true);
    ui.invoke_action(Command::Rectangle);
    ui.invoke_action(Command::Rectangle);
    let action = |cmd: &str| ui.invoke_motion_action(cmd.into());
    action("load");
    ui.set_effect_kind(9);
    ui.invoke_path_point(0.75, 0.7);
    assert!(ui.get_effect_path().contains("L "));
    ui.set_effect_trigger(1);
    ui.set_effect_delay("١٢٥".into());
    ui.set_effect_length("٧٥٠".into());
    action("add");
    assert_eq!(ui.get_effect_delay(), "125");
    assert_eq!(ui.get_effect_length(), "750");
    ui.set_effect_kind(1);
    ui.set_effect_phase(2);
    ui.set_effect_start(2);
    action("add");
    ui.set_effect_drop(0);
    action("drop");
    assert_eq!(ui.get_effect_index(), 0);
    ui.set_motion_open(true);
    for key in [Key::Alt, Key::DownArrow] {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    }
    for key in [Key::DownArrow, Key::Alt] {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    }
    assert_eq!(ui.get_effect_index(), 1);
    ui.set_motion_open(false);
    ui.set_paint_target(0);
    action("paint");
    assert_eq!(ui.get_effect_count(), 4);
    ui.invoke_action(Command::Undo);
    ui.invoke_action(Command::Blank);
    ui.invoke_present(false);
    assert!(ui.invoke_show_action(1, 0., 0.));
    assert!(ui.get_action_label().contains("تشغيل"));
    assert!(ui.invoke_show_action(0, 0., 0.));
    assert_eq!(ui.get_current(), 0);
    ui.invoke_show_step(1, false);
    assert_eq!(ui.get_current(), 1);
    ui.invoke_end_show();
}

#[test]
fn slide_zoom_returns_after_the_destination_in_reduced_motion() {
    let ui = window();
    ui.set_reduce_motion(true);
    ui.invoke_action(Command::Blank);
    ui.invoke_navigate(0);
    ui.invoke_motion_action("load".into());
    ui.set_zoom_slide(1);
    ui.set_zoom_return(true);
    ui.invoke_motion_action("zoom-add".into());
    assert!(ui.get_has_zoom(), "{}", ui.get_error());
    ui.invoke_present(false);
    assert!(ui.invoke_show_action(1, 0., 0.));
    assert!(ui.invoke_show_action(0, 0., 0.));
    assert_eq!(ui.get_current(), 1);
    ui.invoke_show_step(1, false);
    assert_eq!(ui.get_current(), 0);
    ui.invoke_end_show();
}
