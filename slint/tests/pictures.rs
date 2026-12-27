// SPDX-License-Identifier: MPL-2.0
//! Pictures in the window, with the pointer, the keyboard and a clipboard
//! that belongs to the test.
use i_slint_backend_testing::ElementHandle;
use shara2e7_core::edit::{Copied, DeckSession, SlideAspect};
use shara2e7_slint::{
    Command, EditorWindow, Geometry,
    clipboard::{Clipboard, Pasted},
    editor_with_clipboard,
};
use slint::{
    ComponentHandle, LogicalPosition, PhysicalSize, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

#[derive(Clone, Default)]
struct Memory(Rc<RefCell<Pasted>>);
impl Clipboard for Memory {
    fn read(&mut self) -> anyhow::Result<Pasted> {
        Ok(self.0.borrow().clone())
    }
    fn write(&mut self, copied: &Copied) -> anyhow::Result<()> {
        *self.0.borrow_mut() = Pasted::Objects(copied.html.clone());
        Ok(())
    }
}

/// A folder for this test alone, removed at its end.
struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("shara2e7-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn picture(&self, name: &str, w: u32, h: u32) -> PathBuf {
        let path = self.0.join(name);
        image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 90]))
            .save(&path)
            .unwrap();
        path
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(path: &std::path::Path) -> SharedString {
    path.to_string_lossy().as_ref().into()
}

fn window(clipboard: Memory) -> EditorWindow {
    i_slint_backend_testing::init_no_event_loop();
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor_with_clipboard(deck, None, Box::new(clipboard)).unwrap();
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(1440, 840));
    ui.invoke_focus_canvas();
    ui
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

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.6, "{a} is not {b}");
}

#[test]
fn a_file_goes_on_the_slide_selected_and_one_undo_takes_it_off() {
    let dir = Folder::new("insert");
    let ui = window(Memory::default());
    assert!(ui.invoke_use_picture(text(&dir.picture("ميناء 1.png", 200, 100)), false));
    let s = ui.get_selection();
    assert!(s.active && s.picture && s.locked && !s.shape);
    assert_eq!((s.left, s.top, s.w, s.h), (380., 220., 200., 100.));
    assert!(ui.get_inspector_open(), "its controls are in the inspector");
    ui.invoke_describe("The harbour".into());
    ui.invoke_hit(2., 2.);
    assert!(ui.get_description().is_empty());
    ui.invoke_hit(480., 270.);
    assert_eq!(ui.get_description(), "The harbour");
    ui.invoke_action(Command::Undo);
    ui.invoke_action(Command::Undo);
    ui.invoke_hit(480., 270.);
    assert!(!ui.get_selection().active);
}

#[test]
fn a_file_that_is_no_picture_says_so_and_changes_nothing() {
    let dir = Folder::new("refused");
    let ui = window(Memory::default());
    let other = dir.0.join("notes.txt");
    std::fs::write(&other, "not a picture").unwrap();
    assert!(!ui.invoke_use_picture(text(&other), false));
    assert!(ui.get_error().contains("not a supported picture"));
    assert!(!ui.invoke_use_picture(text(&dir.0.join("missing.png")), false));
    assert!(ui.get_error().contains("Could not read the file"));
    ui.set_ui_rtl(true);
    assert!(!ui.invoke_use_picture(text(&other), false));
    assert!(ui.get_error().contains("ليس صورة مدعومة"));
    assert!(!ui.get_dirty() && !ui.get_can_undo());
}

#[test]
fn paste_takes_pixels_and_copied_files() {
    let dir = Folder::new("paste");
    let clipboard = Memory::default();
    let ui = window(clipboard.clone());
    press(&ui, &[Key::Control.into(), "v".into()]);
    assert!(ui.get_error().contains("nothing to paste"));
    *clipboard.0.borrow_mut() = Pasted::Picture {
        width: 60,
        height: 40,
        rgba: [10, 20, 30, 255].repeat(60 * 40),
    };
    press(&ui, &[Key::Control.into(), "v".into()]);
    let s = ui.get_selection();
    assert!(s.picture, "{}", ui.get_error());
    assert_eq!((s.w, s.h), (60., 40.));
    let other = dir.0.join("notes.txt");
    std::fs::write(&other, "not a picture").unwrap();
    *clipboard.0.borrow_mut() = Pasted::Files(vec![
        dir.picture("a.png", 30, 30),
        other,
        dir.picture("b.bmp", 50, 20),
    ]);
    press(&ui, &[Key::Control.into(), "v".into()]);
    assert_eq!(ui.get_selection().w, 50., "both pictures went in");
    assert!(ui.get_error().contains("not a supported picture"));
}

#[test]
fn a_corner_keeps_the_proportions_and_a_side_does_not() {
    let dir = Folder::new("resize");
    let ui = window(Memory::default());
    assert!(ui.invoke_use_picture(text(&dir.picture("a.png", 200, 100)), false));
    ui.set_inspector_open(false);
    ui.invoke_bounds(100., 100., 200., 100.);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    // The slide is at 1:1 scale, beside the slides pane.
    let drag = |x: f32, y: f32, dx: f32, dy: f32| {
        let start = LogicalPosition::new(352. + x, 149. + y);
        let end = LogicalPosition::new(start.x + dx, start.y + dy);
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position: start },
            WindowEvent::PointerPressed {
                position: start,
                button,
            },
            WindowEvent::PointerMoved { position: end },
            WindowEvent::PointerReleased {
                position: end,
                button,
            },
        ] {
            ui.window().dispatch_event(event);
        }
    };
    drag(300., 200., 100., 10.);
    let s = ui.get_selection();
    near(s.w, 300.);
    near(s.h, 150.);
    drag(400., 175., 50., 0.);
    let s = ui.get_selection();
    near(s.w, 350.);
    near(s.h, 150.);
    ui.invoke_action(Command::LockRatio);
    drag(450., 250., 0., 50.);
    let s = ui.get_selection();
    near(s.w, 350.);
    near(s.h, 200.);

    // The same corner cuts while cropping, and stops at the picture's edge.
    ui.set_cropping(true);
    drag(450., 300., -70., -50.);
    let s = ui.get_selection();
    near(s.w, 280.);
    near(s.h, 150.);
    near(s.crop_right * 100., 20.);
    near(s.crop_bottom * 100., 25.);
    drag(380., 250., 500., 300.);
    let s = ui.get_selection();
    near(s.w, 350.);
    near(s.h, 200.);
    assert!(ui.get_cropping());
    // A click beside the picture ends the crop.
    drag(700., 400., 0., 0.);
    assert!(!ui.get_cropping());
}

#[test]
fn everything_works_from_the_keyboard() {
    let dir = Folder::new("keys");
    let ui = window(Memory::default());
    assert!(ui.invoke_use_picture(text(&dir.picture("a.png", 200, 100)), false));
    assert!(ui.invoke_use_picture(text(&dir.picture("b.png", 80, 80)), false));
    ui.invoke_hit(1., 1.);
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Tab.into()]);
    assert_eq!(ui.get_selection().w, 200.);
    press(&ui, &[Key::Tab.into()]);
    assert_eq!(ui.get_selection().w, 80.);
    press(&ui, &[Key::Shift.into(), Key::Backtab.into()]);
    let before = ui.get_selection();
    assert_eq!(before.w, 200.);
    press(&ui, &[Key::RightArrow.into()]);
    press(&ui, &[Key::Control.into(), Key::DownArrow.into()]);
    let s = ui.get_selection();
    assert_eq!((s.left, s.top), (before.left + 8., before.top + 1.));
    // Cut a tenth from the left, then move the picture behind its frame.
    let ticket = ui.invoke_draft(Geometry::CropLeft, "10".into());
    ui.invoke_finish(ticket);
    let s = ui.get_selection();
    near(s.w, 180.);
    near(s.crop_left * 100., 10.);
    ui.set_cropping(true);
    press(&ui, &[Key::RightArrow.into()]);
    let s = ui.get_selection();
    near(s.crop_left * 100., 6.);
    near(s.crop_right * 100., 4.);
    press(&ui, &[Key::Return.into()]);
    assert!(!ui.get_cropping());
    // A width typed for a locked picture sets the height too.
    let ticket = ui.invoke_draft(Geometry::Width, "90".into());
    ui.invoke_finish(ticket);
    let s = ui.get_selection();
    near(s.w, 90.);
    near(s.h, 50.);
    ui.invoke_action(Command::ResetCrop);
    near(ui.get_selection().w, 100.);
}

#[test]
fn replacing_keeps_the_place() {
    let dir = Folder::new("replace");
    let ui = window(Memory::default());
    assert!(ui.invoke_use_picture(text(&dir.picture("a.png", 200, 100)), false));
    ui.invoke_angle(15.);
    assert!(ui.invoke_use_picture(text(&dir.picture("b.png", 300, 300)), true));
    let s = ui.get_selection();
    assert_eq!((s.w, s.h, s.angle), (100., 100., 15.));
    near(s.left + s.w / 2., 480.);
}

#[test]
fn the_picture_controls_have_names_in_both_languages() {
    let dir = Folder::new("names");
    let ui = window(Memory::default());
    ui.set_more_open(true);
    assert!(ui.invoke_use_picture(text(&dir.picture("a.png", 200, 100)), false));
    let check = |rtl: bool, names: &[&str]| {
        ui.set_ui_rtl(rtl);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
        for &name in names {
            assert!(
                ElementHandle::find_by_accessible_label(&ui, name).any(|e| e.size().width > 0.),
                "nothing is named {name:?}"
            );
        }
    };
    for (rtl, names) in [
        (
            false,
            [
                "Picture",
                "Crop",
                "Replace picture",
                "Lock proportions",
                "Remove crop",
                "Bring forward",
                "Send backward",
                "Crop left",
            ],
        ),
        (
            true,
            [
                "صورة",
                "اقتصاص",
                "استبدال الصورة",
                "قفل التناسب",
                "إلغاء الاقتصاص",
                "تقديم خطوة",
                "تأخير خطوة",
                "اقتصاص اليسار",
            ],
        ),
    ] {
        check(rtl, &names);
    }
    // F8 scrolls the accessibility fields into view below the picture controls.
    ui.invoke_focus_canvas();
    press(&ui, &[Key::F8.into()]);
    check(false, &["Object name", "Alt text", "Mark as decorative"]);
    check(true, &["اسم العنصر", "النص البديل", "وضع علامة كزخرفة"]);
}

#[test]
fn picture_fields_and_actions_reset_together_in_both_languages() {
    use shara2e7_slint::PictureAction;
    let dir = Folder::new("adjust");
    let ui = window(Memory::default());
    assert!(ui.invoke_use_picture(text(&dir.picture("a.png", 200, 100)), false));
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        for (field, n) in [
            (Geometry::CropRight, "20"),
            (Geometry::Brightness, "-10"),
            (Geometry::Contrast, "25"),
            (Geometry::Saturation, "30"),
            (Geometry::Transparency, "40"),
            (Geometry::BorderWidth, "3"),
        ] {
            let ticket = ui.invoke_draft(field, n.into());
            ui.invoke_finish(ticket);
        }
        for action in [
            PictureAction::Oval,
            PictureAction::Sepia,
            PictureAction::Background,
        ] {
            ui.invoke_adjust_picture(action);
        }
        let s = ui.get_selection();
        assert!(s.oval && s.sepia && s.clear_background);
        assert_eq!(
            (
                s.brightness,
                s.contrast,
                s.saturation,
                s.transparency,
                s.border_width
            ),
            (-10., 25., 30., 40., 3.)
        );
        near(s.w, 160.);
        ui.invoke_adjust_picture(PictureAction::Reset);
        near(ui.get_selection().w, 200.);
        assert_eq!(ui.get_selection().brightness, 0.);
        ui.invoke_action(Command::Undo);
        assert!(ui.get_selection().oval);
        near(ui.get_selection().w, 160.);
        ui.invoke_action(Command::Redo);
        assert!(!ui.get_selection().oval);
    }
}

#[test]
fn reducing_a_large_file_requires_an_answer_before_the_edit() {
    let dir = Folder::new("reduce");
    let ui = window(Memory::default());
    let path = text(&dir.picture("wide.png", 3000, 20));
    assert!(!ui.invoke_use_picture(path.clone(), false));
    assert!(ui.get_reducing() && ui.get_modal());
    ui.invoke_reduce_answer(false);
    assert!(!ui.get_dirty() && !ui.get_can_undo());
    assert!(!ui.invoke_use_picture(path, false));
    ui.invoke_reduce_answer(true);
    assert!(ui.get_selection().picture && ui.get_dirty());
}

#[test]
fn picture_fill_decodes_files_and_waits_for_reduction_consent() {
    let dir = Folder::new("fill");
    let ui = window(Memory::default());
    ui.invoke_action(Command::Rounded);
    ui.invoke_paint(
        shara2e7_slint::Paint::Fill,
        slint::Color::from_rgb_u8(255, 0, 0),
    );
    let before = ui.get_selection().fill;
    let wide = text(&dir.picture("wide.png", 3000, 20));
    ui.invoke_fill_picture(wide.clone());
    assert!(ui.get_reducing());
    ui.invoke_reduce_answer(false);
    assert_eq!(ui.get_selection().fill, before);
    ui.invoke_fill_picture(wide);
    ui.invoke_reduce_answer(true);
    assert_eq!(ui.get_error(), "");
    assert!(ui.get_selection().shape);
    assert_ne!(ui.get_selection().fill, before);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().fill, before);
    assert!(ui.invoke_fill_picture(text(&dir.picture("small.png", 80, 40))));
    assert!(!ui.get_reducing());
    assert!(ui.get_selection().shape);
}
