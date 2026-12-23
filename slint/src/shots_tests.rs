// SPDX-License-Identifier: MPL-2.0
//! Screenshots of the editor, drawn by the software renderer
//! without opening a window. Run alone:
//! `SHARA2E7_SHOTS=<folder> cargo test -p shara2e7-slint shots -- --ignored`
//!
//! Arabic and English, dark and light, and a tooltip on a toolbar button.
use crate::{editor, image};
use i_slint_backend_testing::{ElementHandle, ElementQuery};
use shara2e7_core::edit::{DeckSession, SlideAspect, SlideLayoutKind};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, PhysicalSize};
use std::{path::Path, time::Duration};

fn save(ui: &impl ComponentHandle, path: &Path) -> (u32, u32) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    let shot = ui.window().take_snapshot().unwrap();
    let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
    pix.data_mut().copy_from_slice(shot.as_bytes());
    std::fs::write(path, pix.encode_png().unwrap()).unwrap();
    println!("{}", path.display());
    (shot.width(), shot.height())
}

/// Rest the pointer on the first visible control with one of these accessible
/// labels, for longer than the tooltip delay. False when there is none.
fn hover(ui: &impl ComponentHandle, labels: &[&str]) -> bool {
    let wanted: Vec<String> = labels.iter().map(|l| l.to_string()).collect();
    let Some(element): Option<ElementHandle> = ElementQuery::from_root(ui)
        .match_predicate(move |e| {
            e.accessible_label()
                .is_some_and(|l| wanted.iter().any(|x| *x == l.as_str()))
                && e.size().width > 0.
        })
        .find_first()
    else {
        return false;
    };
    let (at, size) = (element.absolute_position(), element.size());
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(700));
    true
}

#[test]
#[ignore = "writes screenshots; needs its own process for the software renderer"]
fn shots() {
    crate::document_fonts().unwrap();
    use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
    let Some(dir) = std::env::var_os("SHARA2E7_SHOTS") else {
        return;
    };
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).unwrap();
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: true,
        threading: false,
    })))
    .unwrap();
    let mut deck = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    use shara2e7_core::edit::TextParagraph;
    let elements = &deck.slides()[0].elements;
    let (title, body) = (elements[0].id, elements[1].id);
    deck.set_shape_paragraphs(
        0,
        title,
        vec![TextParagraph::plain(
            "مكتبة الواحة   |   Oasis Library",
            32.,
            true,
        )],
    )
    .unwrap();
    let lines = [
        ("حصيلة الربع الأول", true),
        ("First quarter in review", false),
        ("ثماني ورش قراءة شارك فيها ٢٤٠ طالبًا", true),
        ("240 students joined eight reading workshops.", false),
        ("زيادة الإعارة بنسبة ٢٨٪ بين يناير ومارس", true),
        ("Monthly loans grew 28% from January to March.", false),
    ];
    deck.set_shape_paragraphs(
        0,
        body,
        lines
            .into_iter()
            .map(|(text, rtl)| TextParagraph::plain(text, 20., rtl))
            .collect(),
    )
    .unwrap();
    deck.set_slide_notes(
        0,
        "خدمة المكتبة المتنقلة تبدأ في أبريل. Mobile service begins in April.".into(),
    )
    .unwrap();
    let frame = image(&deck.to_deck().unwrap().slide(0).unwrap(), 1600).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_document_name("Oasis-Library.pptx".into());
    ui.window().set_size(PhysicalSize::new(1440, 900));
    ui.show().unwrap();
    for (name, rtl, dark) in [
        ("ar-dark", true, true),
        ("ar-light", true, false),
        ("en-dark", false, true),
        ("en-light", false, false),
    ] {
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        ui.set_frame(frame.clone());
        save(&ui, &dir.join(format!("library-{name}.png")));
        if !dark {
            let tokens = ui.global::<crate::Tokens>();
            // Document windows have readable colours of their own for the app's
            // accent. With the Kit's accent, nothing at all may differ.
            let accent = tokens.get_accent();
            tokens.set_accent(slint::Color::from_rgb_u8(0x6d, 0x8e, 0xf0));
            let actual = ui.window().take_snapshot().unwrap();
            assert_eq!((actual.width(), actual.height()), (1440, 900));
            tokens.set_document_chrome(false);
            let baseline = ui.window().take_snapshot().unwrap();
            assert!(actual.as_bytes() == baseline.as_bytes());
            tokens.set_document_chrome(true);
            tokens.set_accent(accent);
        }
    }
    // Use the actual editor export callbacks on the same open document.
    {
        let extension = "pptx";
        let mut outputs = Vec::new();
        for dark in [true, false] {
            ui.set_dark(dark);
            let path = dir.join(format!("proof-{}-{dark}.{extension}", std::process::id()));
            assert!(ui.invoke_save_to(path.to_string_lossy().as_ref().into(), true));
            outputs.push(std::fs::read(&path).unwrap());
            std::fs::remove_file(path).unwrap();
        }
        assert!(
            outputs[0] == outputs[1],
            "{extension} changed with the theme"
        );
    }
    ui.set_more_open(true);
    if hover(&ui, &["Undo"]) {
        save(&ui, &dir.join("editor-en-light-tooltip.png"));
    }
    ui.window().dispatch_event(WindowEvent::PointerExited);
    ui.set_ui_rtl(true);
    if hover(&ui, &["شبكة"]) {
        save(&ui, &dir.join("editor-ar-light-tooltip.png"));
    }
    ui.window().dispatch_event(WindowEvent::PointerExited);
    ui.hide().unwrap();

    // Each theme opens an authored deck. A slide with its own background keeps it.
    for (lang, theme, filename, bytes) in [
        (
            "ar",
            "dark",
            "مرافئ.pptx",
            include_bytes!("../../docs/مرافئ.pptx").as_slice(),
        ),
        (
            "en",
            "dark",
            "Tideline.pptx",
            include_bytes!("../../docs/Tideline.pptx").as_slice(),
        ),
        (
            "ar",
            "light",
            "مرافئ-light.pptx",
            include_bytes!("../../docs/مرافئ-light.pptx").as_slice(),
        ),
        (
            "en",
            "light",
            "Tideline-light.pptx",
            include_bytes!("../../docs/Tideline-light.pptx").as_slice(),
        ),
    ] {
        let source = shara2e7_core::open(bytes).unwrap();
        let (session, flattened) = crate::import_deck(&source).unwrap();
        assert!(!flattened);
        let slides = session.to_deck().unwrap();
        assert_eq!(slides.len(), 6);
        let cover = slides.slide(0).unwrap();
        let ui = editor(session, None).unwrap();
        ui.set_document_name(filename.into());
        ui.set_ui_rtl(lang == "ar");
        ui.set_inspector_open(false);
        ui.window().set_size(PhysicalSize::new(1440, 900));
        ui.show().unwrap();
        ui.set_dark(theme == "dark");
        for (view, width, height, scale_factor) in [
            ("editor", 1440., 900., 1.),
            ("retina", 1440., 900., 2.),
            ("compact", 1024., 700., 2.),
        ] {
            let size = slint::LogicalSize::new(width, height);
            let physical = size.to_physical(scale_factor);
            ui.window()
                .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
            ui.window().set_size(physical);
            ui.window().dispatch_event(WindowEvent::Resized { size });
            assert_eq!(ui.get_preview_edge(), (1600. * scale_factor) as i32);
            ui.set_frame(image(&cover, ui.get_preview_edge() as u32).unwrap());
            assert_eq!(
                save(&ui, &dir.join(format!("{view}-{lang}-{theme}.png"))),
                (physical.width, physical.height)
            );
        }
        // The two questions of a save, over the deck.
        let size = slint::LogicalSize::new(1200., 760.);
        ui.window().set_size(size.to_physical(2.));
        ui.window().dispatch_event(WindowEvent::Resized { size });
        ui.set_save_warning(
            if lang == "ar" {
                "سيؤدي استبدال الملف إلى فقدان ما يلي منه:\n• تصبح الشريحة 3 صورة، فلا يمكن بعدها تعديل نصها وعناصرها\n• الحركات: الشريحتان 1 و3\n• النسق والشرائح الرئيسية والتخطيطات"
            } else {
                "Replacing the file will remove this from it:\n• Slide 3 becomes a picture, so its text and objects can no longer be edited\n• Animations: slides 1 and 3\n• Theme, slide masters and layouts"
            }
            .into(),
        );
        ui.invoke_focus_canvas();
        save(
            &ui,
            &dir.join(format!("save-replace-{lang}-{theme}-2x.png")),
        );
        ui.set_save_warning("".into());
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(filename);
        maktab_kit::store::simulate_interrupted(&path, b"now", b"before").unwrap();
        let document = maktab_kit::store::Document::from_input(&path, b"now".to_vec());
        let found = document.take_recovery(lang == "ar").unwrap();
        ui.invoke_offer_recovered(found.message(lang == "ar").into());
        save(
            &ui,
            &dir.join(format!("save-recovered-{lang}-{theme}-2x.png")),
        );
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Escape.into(),
        });
        assert!(ui.get_save_warning().is_empty());
        ui.hide().unwrap();
        for i in 0..slides.len() {
            let slide = slides.slide(i).unwrap();
            let rendered = shara2e7_render::render(&slide, 2560).unwrap();
            assert_eq!((rendered.width(), rendered.height()), (2560, 1440));
            let png = rendered.encode_png().unwrap();
            std::fs::write(dir.join(format!("slide-{lang}-{theme}-{}.png", i + 1)), png).unwrap();
        }
    }
}
