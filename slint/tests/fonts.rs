// SPDX-License-Identifier: MPL-2.0
//! A presentation in a font this computer does not have opens with a line that
//! names the font, in both languages, until it is dismissed.
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use shara2e7_slint::{EditorWindow, open_deck};
use slint::{ComponentHandle, LogicalSize, Model};
use std::{
    io::{Cursor, Read, Write},
    time::{Duration, Instant},
};

const NAME: &str = "Harbour Nonesuch";

/// The sample with another font for the first Latin letters.
fn deck() -> Vec<u8> {
    let file = include_bytes!("../../docs/Tideline.pptx");
    let mut from = zip::ZipArchive::new(Cursor::new(file)).unwrap();
    let mut to = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..from.len() {
        let mut part = from.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if name == "ppt/slides/slide1.xml" {
            let xml = String::from_utf8(data).unwrap();
            let old = r#"<a:latin typeface="Alexandria""#;
            assert!(xml.contains(old));
            data = xml
                .replace(old, &format!(r#"<a:latin typeface="{NAME}""#))
                .into_bytes();
        }
        to.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        to.write_all(&data).unwrap();
    }
    to.finish().unwrap().into_inner()
}

fn labelled(ui: &EditorWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).any(|e| e.size().width > 0.)
}

#[test]
fn a_missing_font_is_named() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    shara2e7_slint::document_fonts().unwrap();
    shara2e7_core::use_installed_fonts();
    let ui = open_deck(shara2e7_core::open(&deck()).unwrap(), None).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while ui.get_read_only()
        || ui.get_frame().size().width == 0
        || ui.get_missing_fonts().row_count() == 0
    {
        assert!(Instant::now() < end, "the presentation did not open");
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    let names: Vec<_> = ui.get_missing_fonts().iter().collect();
    assert_eq!(names, [NAME]);
    let en = format!(
        "Fonts not on this computer: \u{2068}{NAME}\u{2069}. Similar ones are shown, and the file keeps the names."
    );
    let ar = format!(
        "خطوط غير موجودة على هذا الجهاز: \u{2068}{NAME}\u{2069}. تظهر مكانها خطوط قريبة منها، وتبقى أسماؤها في الملف."
    );
    assert!(labelled(&ui, &en));
    ui.set_ui_rtl(true);
    assert!(labelled(&ui, &ar));
    ui.set_ui_rtl(false);
    let close = ElementHandle::find_by_accessible_label(&ui, "Dismiss")
        .next()
        .unwrap();
    assert_eq!(close.accessible_role(), Some(AccessibleRole::Button));
    close.invoke_accessible_default_action();
    assert!(!labelled(&ui, &en) && ui.get_missing_fonts().row_count() == 0);
    ui.hide().unwrap();
}
