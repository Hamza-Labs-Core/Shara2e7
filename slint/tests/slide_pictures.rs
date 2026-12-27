// SPDX-License-Identifier: MPL-2.0
use anyhow::Result;
use i_slint_backend_testing::ElementHandle;
use shara2e7_core::{
    edit::{Copied, DeckSession, SlideAspect, SlideLayoutKind, TextParagraph},
    usvg,
};
use shara2e7_slint::{
    Command, EditorWindow,
    clipboard::{Clipboard, Pasted},
    editor_with_clipboard,
};
use slint::{
    ComponentHandle, LogicalSize, SharedString,
    platform::{Key, WindowEvent},
};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
struct Capture(Rc<RefCell<Pasted>>);
impl Clipboard for Capture {
    fn read(&mut self) -> Result<Pasted> {
        Ok(self.0.borrow().clone())
    }
    fn write(&mut self, _: &Copied) -> Result<()> {
        panic!("expected image data")
    }
    fn write_picture(&mut self, image: arboard::ImageData<'_>) -> Result<()> {
        *self.0.borrow_mut() = Pasted::Picture {
            width: image.width,
            height: image.height,
            rgba: image.bytes.into_owned(),
        };
        Ok(())
    }
}

fn window() -> (EditorWindow, Capture, DeckSession) {
    i_slint_backend_testing::init_no_event_loop();
    shara2e7_slint::document_fonts().unwrap();
    let mut deck = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    let id = deck.slides()[0].elements[0].id;
    deck.set_shape_paragraphs(0, id, vec![TextParagraph::plain("خطة الموسم", 32., true)])
        .unwrap();
    deck.duplicate_slide(0).unwrap();
    deck.duplicate_slide(1).unwrap();
    let capture = Capture::default();
    let ui = editor_with_clipboard(deck.clone(), None, Box::new(capture.clone())).unwrap();
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();
    (ui, capture, deck)
}

#[test]
fn every_format_and_scope_preserves_size_and_titles() {
    let (ui, _, deck) = window();
    let slide = deck
        .single_slide(0)
        .unwrap()
        .to_deck()
        .unwrap()
        .slide(0)
        .unwrap();
    let reference = shara2e7_render::render(&slide, 320)
        .unwrap()
        .encode_png()
        .unwrap();
    ui.set_picture_pages("١، ٣".into());
    for (kind, ext) in [(0, "png"), (1, "jpg"), (2, "svg")] {
        for (scope, expected) in [(0, vec![1]), (1, vec![1, 3]), (2, vec![1, 2, 3])] {
            let folder = tempfile::tempdir().unwrap();
            ui.set_picture_folder(folder.path().to_str().unwrap().into());
            assert!(
                ui.invoke_save_pictures(scope, kind, "٣٢٠".into(), true),
                "{}",
                ui.get_picture_error()
            );
            assert_eq!(folder.path().read_dir().unwrap().count(), expected.len());
            for i in expected {
                let bytes = std::fs::read(folder.path().join(format!("{i:03} - خطة الموسم.{ext}")))
                    .unwrap();
                if ext == "svg" {
                    let svg = usvg::Tree::from_data(&bytes, &usvg::Options::default()).unwrap();
                    assert_eq!((svg.size().width(), svg.size().height()), (320., 180.));
                    assert!(std::str::from_utf8(&bytes).unwrap().contains("<path"));
                } else {
                    let image = image::load_from_memory(&bytes).unwrap();
                    assert_eq!((image.width(), image.height()), (320, 180));
                    if ext == "png" && i == 1 {
                        assert_eq!(bytes, reference);
                    }
                    if ext == "jpg" {
                        assert_eq!(
                            image::guess_format(&bytes).unwrap(),
                            image::ImageFormat::Jpeg
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn bad_input_and_late_conflict_leave_folder_untouched() {
    let (ui, _, _) = window();
    let folder = tempfile::tempdir().unwrap();
    ui.set_picture_folder(folder.path().to_str().unwrap().into());
    ui.set_picture_pages("3-1".into());
    assert!(!ui.invoke_save_pictures(1, 0, "128".into(), false));
    assert!(!ui.invoke_save_pictures(0, 0, "4097".into(), false));
    assert!(!ui.get_picture_error().is_empty());
    let path = folder.path().join("003.png");
    std::fs::write(&path, b"keep").unwrap();
    assert!(!ui.invoke_save_pictures(2, 0, "128".into(), false));
    assert_eq!(std::fs::read(path).unwrap(), b"keep");
    assert_eq!(folder.path().read_dir().unwrap().count(), 1);
}

fn press(ui: &EditorWindow, keys: &[SharedString]) {
    for text in keys {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    }
    for text in keys.iter().rev() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
    }
}

#[test]
fn bilingual_dialog_escape_and_clipboard_shortcuts() {
    let (ui, capture, _) = window();
    for (rtl, labels, notice) in [
        (
            false,
            ["Save pictures", "Folder path", "Long edge in pixels"],
            "Slide copied as a picture",
        ),
        (
            true,
            ["حفظ الصور", "مسار المجلد", "الضلع الأطول بالبكسل"],
            "نُسخت الشريحة كصورة",
        ),
    ] {
        ui.set_ui_rtl(rtl);
        press(&ui, &[Key::Control.into(), Key::Shift.into(), "E".into()]);
        assert!(ui.get_pictures_open() && ui.get_modal());
        for label in labels {
            assert!(
                ElementHandle::find_by_accessible_label(&ui, label).any(|e| e.size().width > 0.),
                "{label}"
            );
        }
        press(&ui, &[Key::Escape.into()]);
        assert!(!ui.get_modal());
        // The same shortcut samples formatting when one object is selected.
        ui.invoke_action(Command::TextBox);
        press(&ui, &[Key::Control.into(), Key::Shift.into(), "C".into()]);
        assert!(ui.get_has_format());
        press(&ui, &[Key::Escape.into()]);
        assert!(!ui.get_has_format());
        ui.invoke_action(Command::Undo);
        ui.invoke_hit(0., 0.);
        press(&ui, &[Key::Control.into(), Key::Shift.into(), "C".into()]);
        assert_eq!(ui.get_told().as_str(), notice);
        let Pasted::Picture {
            width,
            height,
            rgba,
        } = &*capture.0.borrow()
        else {
            panic!("no picture")
        };
        assert_eq!((*width, *height), (1920, 1080));
        assert_eq!(rgba.len(), 1920 * 1080 * 4);
        assert!(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] < 200 && p[3] > 0)
        );
    }
}
