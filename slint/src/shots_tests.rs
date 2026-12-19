// SPDX-License-Identifier: MPL-2.0
//! Screenshots of the editor and the viewer, drawn by the software renderer
//! without opening a window. Run alone:
//! `SHARA2E7_SHOTS=<folder> cargo test -p shara2e7-slint shots -- --ignored`
//!
//! Arabic and English, dark and light, and a tooltip on a toolbar button.
use crate::{editor, image, viewer};
use i_slint_backend_testing::{ElementHandle, ElementQuery};
use shara2e7_core::edit::{DeckSession, SlideAspect, SlideLayoutKind};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, PhysicalSize};
use std::{path::Path, time::Duration};

fn save(ui: &impl ComponentHandle, path: &Path) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    let shot = ui.window().take_snapshot().unwrap();
    let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
    pix.data_mut().copy_from_slice(shot.as_bytes());
    std::fs::write(path, pix.encode_png().unwrap()).unwrap();
    println!("{}", path.display());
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
    let deck = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    let frame = image(&deck.to_deck().unwrap().slide(0).unwrap(), 1600).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_document_name("عرض_الربع_الثالث.pptx".into());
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
        save(&ui, &dir.join(format!("editor-{name}.png")));
    }
    if hover(&ui, &["Undo (Ctrl+Z)"]) {
        save(&ui, &dir.join("editor-en-light-tooltip.png"));
    }
    ui.window().dispatch_event(WindowEvent::PointerExited);
    ui.set_ui_rtl(true);
    if hover(&ui, &["شبكة"]) {
        save(&ui, &dir.join("editor-ar-light-tooltip.png"));
    }
    ui.window().dispatch_event(WindowEvent::PointerExited);
    ui.hide().unwrap();

    let deck = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
    let ui = viewer(deck).unwrap();
    ui.window().set_size(PhysicalSize::new(1440, 900));
    ui.show().unwrap();
    for (name, dark) in [("ar-dark", true), ("ar-light", false)] {
        ui.set_dark(dark);
        save(&ui, &dir.join(format!("viewer-{name}.png")));
    }
    if hover(&ui, &["تكبير العرض"]) {
        save(&ui, &dir.join("viewer-ar-light-tooltip.png"));
    }
    ui.hide().unwrap();
}
