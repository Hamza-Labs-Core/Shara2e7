// SPDX-License-Identifier: MPL-2.0
//! Ctrl+S on a file opened as a double-click opens it: it is written in place,
//! asks before anything is lost, and offers what an interrupted save left.
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use maktab_kit::store;
use shara2e7_core::edit::{
    Crop, DeckSession, ElementKind, SlideAspect, SlideLayoutKind,
    media::{Captions, Clip},
};
use shara2e7_core::write::{write_odp_bytes, write_pptx_bytes};
use shara2e7_slint::{Command, EditorWindow, Geometry, import_deck, open_file};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalSize, SharedString};
use std::{
    cell::RefCell,
    io::{Cursor, Read, Write},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

const DECK: &[u8] = include_bytes!("../../docs/Tideline.pptx");

fn open(path: &Path) -> EditorWindow {
    let ui = open_file(path.to_owned(), std::fs::read(path).unwrap()).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1200., 760.));
    ui.show().unwrap();
    ui
}

fn settled(ui: &EditorWindow) {
    let end = Instant::now() + Duration::from_secs(60);
    while ui.get_read_only() {
        assert!(Instant::now() < end, "timed out waiting for the import");
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn pump() {
    slint::quit_event_loop().unwrap();
    slint::run_event_loop().unwrap();
}

fn press(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn ctrl_s(ui: &EditorWindow) {
    ctrl(ui, "s");
}

fn ctrl(ui: &EditorWindow, letter: &str) {
    let control = SharedString::from(Key::Control);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    press(ui, letter);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
}

fn files(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

/// The same presentation with a name in it that PowerPoint does not use. The
/// editor can't put such a file together again.
fn unusual() -> Vec<u8> {
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    modified(&write_pptx_bytes(&blank).unwrap(), false)
}

fn modified(input: &[u8], macros: bool) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(input)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..zip.len() {
        let mut part = zip.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if macros && name == "[Content_Types].xml" {
            data = String::from_utf8(data).unwrap()
                .replace("application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml", "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml")
                .replace("</Types>", r#"<Override PartName="/ppt/vbaProject.bin" ContentType="application/vnd.ms-office.vbaProject"/></Types>"#).into_bytes();
        } else if macros && name == "ppt/_rels/presentation.xml.rels" {
            data = String::from_utf8(data).unwrap().replace("</Relationships>", r#"<Relationship Id="rVba" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/></Relationships>"#).into_bytes();
        } else if !macros && name == "ppt/slides/slide1.xml" && input == DECK {
            // The alternate presentation prefix below forces object import.
            // Its fallback cannot represent a dashed outline on the first rectangle.
            let xml = String::from_utf8(data).unwrap();
            let dashed = xml.replacen(
                "<a:ln><a:noFill/></a:ln>",
                r#"<a:ln w="19050"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:prstDash val="dash"/></a:ln>"#,
                1,
            );
            assert_ne!(xml, dashed, "expected an unoutlined shape in Tideline");
            data = dashed.into_bytes();
        } else if !macros && name == "ppt/theme/theme1.xml" {
            data = String::from_utf8(data)
                .unwrap()
                .replace("2563EB", "AA3366")
                .into_bytes();
        } else if !macros && name == "ppt/presentation.xml" {
            let xml = String::from_utf8(data).unwrap();
            let new = xml
                .replace("<p:", "<deck:")
                .replace("</p:", "</deck:")
                .replace("xmlns:p=", "xmlns:deck=");
            assert_ne!(xml, new);
            data = new.into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    if macros {
        out.start_file(
            "ppt/vbaProject.bin",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        out.write_all(b"VBA").unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn a_preview_never_replaces_the_original_even_on_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preview.pptx");
    let original = modified(DECK, false);
    std::fs::write(&path, &original).unwrap();
    let ui = open(&path);
    settled(&ui);
    assert!(ui.get_flattened());
    ui.invoke_notes_changed("updated".into());
    ctrl_s(&ui);
    assert!(ui.get_copy_only() && ui.get_save_warning().contains("pictures"));
    press(&ui, Key::Escape);
    ui.set_ui_rtl(true);
    ui.invoke_quick_save(true);
    assert!(ui.get_copy_only() && ui.get_save_warning().contains("صور"));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    ui.hide().unwrap();
}

fn show_and_template_open_modes() {
    use shara2e7_core::write::{PowerPointFormat, write_powerpoint_bytes};
    let dir = tempfile::tempdir().unwrap();
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let path = dir.path().join("slides.PPSX");
    std::fs::write(
        &path,
        write_powerpoint_bytes(&deck, PowerPointFormat::Show).unwrap(),
    )
    .unwrap();
    let ui = open(&path);
    pump();
    assert!(ui.get_presenting());
    press(&ui, Key::Escape);
    assert!(!ui.get_presenting());
    settled(&ui);
    ui.invoke_notes_changed("edited".into());
    ctrl_s(&ui);
    assert!(!ui.get_dirty());
    let saved = std::fs::read(&path).unwrap();
    assert_eq!(
        shara2e7_core::open(&saved).unwrap().slide(0).unwrap().notes,
        "edited"
    );
    let mut zip = zip::ZipArchive::new(Cursor::new(saved)).unwrap();
    let mut types = String::new();
    zip.by_name("[Content_Types].xml")
        .unwrap()
        .read_to_string(&mut types)
        .unwrap();
    assert!(types.contains("presentationml.slideshow.main+xml"));
    ui.hide().unwrap();
    let path = dir.path().join("slides.POTX");
    let bytes = write_powerpoint_bytes(&deck, PowerPointFormat::Template).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let ui = open(&path);
    settled(&ui);
    assert!(ui.get_document_name().is_empty() && ui.get_document_path().is_empty());
    assert!(!ui.get_presenting());
    ui.invoke_notes_changed("from template".into());
    ctrl_s(&ui);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    press(&ui, Key::Escape);
    for (ext, kind) in [
        ("ppsx", "slideshow"),
        ("potx", "template"),
        ("pptx", "presentation"),
    ] {
        let copy = dir.path().join(format!("copy.{ext}"));
        assert!(ui.invoke_save_to(copy.to_str().unwrap().into(), false));
        let saved = std::fs::read(copy).unwrap();
        assert_eq!(
            shara2e7_core::open(&saved).unwrap().slide(0).unwrap().notes,
            "from template"
        );
        let mut zip = zip::ZipArchive::new(Cursor::new(saved)).unwrap();
        let mut types = String::new();
        zip.by_name("[Content_Types].xml")
            .unwrap()
            .read_to_string(&mut types)
            .unwrap();
        assert!(types.contains(&format!("presentationml.{kind}.main+xml")));
    }
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    ui.hide().unwrap();
    let path = dir.path().join("slides.OTP");
    std::fs::write(&path, include_bytes!("../../docs/english.odp")).unwrap();
    let ui = open(&path);
    settled(&ui);
    assert!(ui.get_document_name().is_empty() && ui.get_document_path().is_empty());
    ui.hide().unwrap();
}

fn ctrl_s_keeps_macros_and_save_as_names_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Company.PPTM");
    std::fs::write(&path, modified(DECK, true)).unwrap();
    let ui = open(&path);
    settled(&ui);
    ui.invoke_notes_changed("edited".into());
    ctrl_s(&ui);
    assert!(!ui.get_dirty() && ui.get_save_warning().is_empty());
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        shara2e7_core::open(&bytes).unwrap().slide(0).unwrap().notes,
        "edited"
    );
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut vba = vec![];
    zip.by_name("ppt/vbaProject.bin")
        .unwrap()
        .read_to_end(&mut vba)
        .unwrap();
    assert_eq!(vba, b"VBA");
    for (rtl, name) in [(false, "Macros"), (true, "وحدات الماكرو")] {
        ui.set_ui_rtl(rtl);
        press(&ui, Key::F12);
        assert!(ui.invoke_odp_losses("copy.odp".into(), rtl).contains(name));
        assert!(ui.get_losing().contains(name));
        press(&ui, Key::Escape);
    }
    ui.hide().unwrap();
}

/// Every part is the original byte for byte. Only the first slide says, once,
/// whether the show skips it.
fn only_visibility_differs(original: &[u8], saved: &[u8], show: &str) {
    let parts = |bytes: &[u8]| {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut part = zip.by_index(i).unwrap();
                let name = part.name().unwrap().into_owned();
                let mut data = Vec::new();
                part.read_to_end(&mut data).unwrap();
                (name, data)
            })
            .collect::<Vec<_>>()
    };
    let (before, after) = (parts(original), parts(saved));
    assert_eq!(before.len(), after.len());
    let attribute = format!(r#" show="{show}""#);
    for ((name, old), (saved_name, new)) in before.iter().zip(&after) {
        assert_eq!(name, saved_name);
        if name == "ppt/slides/slide1.xml" {
            let new = std::str::from_utf8(new).unwrap();
            assert_eq!(new.matches(&attribute).count(), 1);
            assert!(new.replacen(&attribute, "", 1).as_bytes() == old, "{name}");
        } else {
            assert!(old == new, "{name}");
        }
    }
}

fn an_edit_the_file_can_keep_is_saved_without_a_question() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    std::fs::write(&path, DECK).unwrap();
    let ui = open(&path);
    // The window is still loading: nothing is written, and it says why.
    // The same key on an Arabic keyboard.
    ctrl(&ui, "س");
    assert!(ui.get_read_only_notice() && !ui.get_writing());
    settled(&ui);
    // Nothing changed: the file stays as it is, byte for byte.
    ctrl_s(&ui);
    assert!(ui.get_save_warning().is_empty() && ui.get_error().is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), DECK);
    ui.invoke_action(Command::Visibility);
    assert!(ui.get_dirty());
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    assert_eq!(ui.get_error(), "");
    assert!(!ui.get_dirty());
    let saved = std::fs::read(&path).unwrap();
    assert!(shara2e7_core::open(&saved).unwrap().is_hidden(0));
    only_visibility_differs(DECK, &saved, "0");
    // The same window saves again over its own file.
    ui.invoke_action(Command::Visibility);
    ctrl_s(&ui);
    assert!(!ui.get_dirty(), "{}", ui.get_save_warning());
    let saved = std::fs::read(&path).unwrap();
    assert!(!shara2e7_core::open(&saved).unwrap().is_hidden(0));
    only_visibility_differs(DECK, &saved, "1");
    assert_eq!(files(dir.path()), 1, "nothing is left beside the file");
    ui.hide().unwrap();
}

fn a_file_changed_elsewhere_is_never_overwritten_silently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    std::fs::write(&path, DECK).unwrap();
    let ui = open(&path);
    settled(&ui);
    ui.invoke_action(Command::Visibility);
    std::fs::write(&path, b"another program").unwrap();
    ctrl_s(&ui);
    assert!(ui.get_save_warning().contains("changed on disk"));
    // The question keeps the keyboard: an edit key does nothing.
    let count = ui.get_count();
    press(&ui, Key::Delete);
    press(&ui, "n");
    assert_eq!((ui.get_count(), ui.get_current()), (count, 0));
    press(&ui, Key::Escape);
    assert!(ui.get_save_warning().is_empty() && ui.get_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), b"another program");
    // The first answer keeps both.
    ctrl_s(&ui);
    press(&ui, Key::Return);
    assert!(ui.get_writing() && ui.get_save_warning().is_empty());
    press(&ui, Key::Escape);
    assert_eq!(std::fs::read(&path).unwrap(), b"another program");
    // Closing takes the place of the question.
    ctrl_s(&ui);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.get_confirm_close() && ui.get_save_warning().is_empty());
    press(&ui, Key::Escape);
    assert!(!ui.get_confirm_close());
    // The second one replaces the file.
    ctrl_s(&ui);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert!(!ui.get_dirty(), "{}", ui.get_save_warning());
    let saved = std::fs::read(&path).unwrap();
    assert!(shara2e7_core::open(&saved).unwrap().is_hidden(0));
    ui.hide().unwrap();
}

fn save_before_closing_closes_only_after_the_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    std::fs::write(&path, DECK).unwrap();
    let ui = open(&path);
    settled(&ui);
    let close = || {
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        assert!(ui.get_confirm_close() && ui.window().is_visible());
        pump();
    };
    ui.invoke_action(Command::Visibility);
    std::fs::write(&path, b"another program").unwrap();
    // A key that is held down answers nothing, and Escape keeps editing.
    close();
    let text = Key::Return.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressRepeated { text });
    assert!(ui.get_confirm_close());
    // Ctrl+S belongs to the presentation behind the question.
    ctrl_s(&ui);
    assert!(ui.get_unsaved_open() && ui.get_confirm_close() && ui.get_dirty());
    assert!(ui.get_save_warning().is_empty() && !ui.get_closing());
    assert_eq!(std::fs::read(&path).unwrap(), b"another program");
    press(&ui, Key::Escape);
    assert!(!ui.get_confirm_close() && ui.get_dirty());

    // The question of the save comes, and leaving it goes back to the presentation.
    close();
    press(&ui, Key::Return);
    assert!(!ui.get_confirm_close() && ui.get_closing());
    assert!(ui.get_save_warning().contains("changed on disk"));
    press(&ui, Key::Escape);
    assert!(ui.window().is_visible() && ui.get_dirty() && !ui.get_closing());
    assert_eq!(std::fs::read(&path).unwrap(), b"another program");
    // So does leaving the name of a copy.
    close();
    press(&ui, Key::Return);
    press(&ui, Key::Return);
    assert!(ui.get_writing() && ui.get_closing());
    press(&ui, Key::Escape);
    assert!(ui.window().is_visible() && ui.get_dirty() && !ui.get_closing());

    // Replace anyway saves, and only then the window closes.
    close();
    press(&ui, Key::Return);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert!(!ui.window().is_visible(), "{}", ui.get_save_warning());
    let saved = std::fs::read(&path).unwrap();
    assert!(shara2e7_core::open(&saved).unwrap().is_hidden(0));
}

/// An edit is saved into the open file, and the rest of the file stays.
fn an_edited_file_keeps_its_design_without_a_question() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    std::fs::write(&path, DECK).unwrap();
    let ui = open(&path);
    settled(&ui);
    let theme = |bytes: Vec<u8>| {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut data = vec![];
        let mut part = zip.by_name("ppt/theme/theme1.xml").unwrap();
        part.read_to_end(&mut data).unwrap();
        data
    };
    for notes in ["new", "newer"] {
        ui.invoke_notes_changed(notes.into());
        ctrl_s(&ui);
        assert_eq!(ui.get_save_warning(), "");
        assert!(!ui.get_dirty(), "{}", ui.get_error());
        let saved = std::fs::read(&path).unwrap();
        let deck = shara2e7_core::open(&saved).unwrap();
        assert_eq!(deck.slide(0).unwrap().notes, notes);
        assert!(theme(saved) == theme(DECK.to_vec()));
    }
    ui.hide().unwrap();
}

/// The question names what goes, once. A save that keeps the file as it was
/// asks nothing, and does not count as an answer.
fn what_a_save_loses_is_named_before_it_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    let original = unusual();
    std::fs::write(&path, &original).unwrap();
    let ui = open(&path);
    settled(&ui);
    let save_as = |ui: &EditorWindow| press(ui, Key::F12);
    ui.invoke_action(Command::Visibility);
    save_as(&ui);
    assert!(ui.get_writing() && ui.get_losing().is_empty());
    let kept = dir.path().join("kept.pptx");
    assert!(ui.invoke_save_to(kept.to_str().unwrap().into(), false));
    only_visibility_differs(&original, &std::fs::read(&kept).unwrap(), "0");
    press(&ui, Key::Escape);

    ui.invoke_notes_changed("new".into());
    let before = std::fs::read(&kept).unwrap();
    ctrl_s(&ui);
    let question = ui.get_save_warning();
    assert!(question.starts_with("Replacing the file"), "{question}");
    assert!(question.contains("Theme, slide masters"), "{question}");
    assert_eq!(std::fs::read(&kept).unwrap(), before);
    // The first answer goes straight to the name.
    press(&ui, Key::Return);
    assert!(ui.get_writing() && ui.get_losing().is_empty());
    press(&ui, Key::Escape);
    // Save as asks by itself.
    save_as(&ui);
    assert!(!ui.get_writing() && ui.get_losing().contains("Theme, slide masters"));
    press(&ui, Key::Escape);
    assert!(ui.get_dirty());
    ctrl_s(&ui);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert!(!ui.get_dirty() && ui.get_save_warning().is_empty());
    let saved = shara2e7_core::open(&std::fs::read(&kept).unwrap()).unwrap();
    assert_eq!(saved.slide(0).unwrap().notes, "new");
    // Nothing is left to lose.
    ui.invoke_notes_changed("newer".into());
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty());
    ui.hide().unwrap();
}

fn an_interrupted_save_is_offered_once() {
    let deck = |notes: &str| {
        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        session.set_slide_notes(0, notes.into()).unwrap();
        write_pptx_bytes(&session).unwrap()
    };
    let (now, before) = (deck("now"), deck("before"));
    for (tabs, opens, stays) in [(0, true, true), (1, false, false), (2, false, true)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deck.pptx");
        store::simulate_interrupted(&path, &now, &before).unwrap();
        let ui = open(&path);
        let opened = Rc::new(RefCell::new(Vec::<String>::new()));
        let log = opened.clone();
        ui.on_open_file(move |path| {
            log.borrow_mut().push(path.into());
            true
        });
        settled(&ui);
        // The app puts the keyboard on the slide last. The question keeps it.
        ui.invoke_focus_canvas();
        assert!(!ui.get_save_warning().is_empty());
        let other = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|file| *file != path)
            .unwrap();
        assert_eq!(std::fs::read(&other).unwrap(), before);
        for _ in 0..tabs {
            press(&ui, Key::Tab);
        }
        press(&ui, Key::Return);
        assert!(ui.get_save_warning().is_empty() && ui.get_error().is_empty());
        assert_eq!(opened.borrow().len(), usize::from(opens));
        assert_eq!(other.exists(), stays);
        ui.hide().unwrap();
        let again = open(&path);
        assert!(again.get_save_warning().is_empty(), "offered once");
        settled(&again);
        // It does not stand in the way of a save.
        again.invoke_notes_changed("next".into());
        again.invoke_quick_save(false);
        assert_eq!(again.get_save_warning(), "");
        assert!(!again.get_dirty());
        again.hide().unwrap();
    }
}

/// The question before an update saves to the open file, and lets the window
/// go only when that is done.
fn saving_for_an_update_writes_the_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    std::fs::write(&path, DECK).unwrap();
    let ui = open(&path);
    settled(&ui);
    let answers = Rc::new(RefCell::new(vec![]));
    let given = answers.clone();
    ui.on_update_answer(move |go| given.borrow_mut().push(go));
    // The question comes with the next turn of the event loop. Before that, the
    // last Save is the icon in the title bar, which rests while the update asks.
    let save = || {
        pump();
        ui.window().dispatch_event(WindowEvent::PointerExited);
        assert!(ui.get_unsaved_open());
        ElementHandle::find_by_accessible_label(&ui, "Save")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .last()
            .unwrap()
            .invoke_accessible_default_action();
        pump();
        assert!(!ui.get_unsaved_open());
    };
    ui.invoke_action(Command::Visibility);
    ui.set_update_asking(true);
    save();
    assert_eq!(*answers.borrow(), [true]);
    assert!(!ui.get_dirty() && !ui.get_writing());
    let saved = std::fs::read(&path).unwrap();
    assert!(shara2e7_core::open(&saved).unwrap().is_hidden(0));
    assert_eq!(files(dir.path()), 1);
    ui.set_update_asking(false);
    pump();

    // Another program changed the file: that question comes first.
    ui.invoke_action(Command::Visibility);
    std::fs::write(&path, b"another program").unwrap();
    ui.set_update_asking(true);
    save();
    assert!(ui.get_save_warning().contains("changed on disk"));
    press(&ui, Key::Escape);
    assert!(ui.get_save_warning().is_empty() && ui.get_update_asking() && ui.get_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), b"another program");
    assert_eq!(*answers.borrow(), [true], "nothing is answered yet");
    // Replacing it anyway lets the update go on.
    save();
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(*answers.borrow(), [true, true]);
    assert!(!ui.get_dirty());
    assert!(shara2e7_core::open(&std::fs::read(&path).unwrap()).is_ok());
    ui.hide().unwrap();
}

/// Save as over the open file leaves nothing behind that hides the question.
fn an_update_asks_after_save_as_over_the_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    std::fs::write(&path, DECK).unwrap();
    let ui = open(&path);
    settled(&ui);
    shara2e7_slint::launch::remember_files(&ui, Some(&path), None);
    let chosen = path.clone();
    maktab_kit::files::stand_in_save(move |_| {
        maktab_kit::files::Answer::Files(vec![chosen.clone()])
    });
    ui.invoke_action(Command::Visibility);
    ui.invoke_focus_canvas();
    press(&ui, Key::F12);
    if !ui.get_losing().is_empty() {
        press(&ui, Key::Return);
    }
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    ui.invoke_action(Command::Visibility);
    assert!(ui.get_dirty());
    ui.set_update_asking(true);
    pump();
    assert!(ui.get_unsaved_open());
    ui.hide().unwrap();
}

/// The bytes, crop and description of the top picture of the first slide.
fn top_picture(file: &Path) -> (Vec<u8>, Crop, String) {
    let deck = shara2e7_core::open(&std::fs::read(file).unwrap()).unwrap();
    let (session, _) = import_deck(&deck).unwrap();
    match &session.slides()[0].elements.last().unwrap().kind {
        ElementKind::Image {
            bytes, crop, alt, ..
        } => (bytes.to_vec(), *crop, alt.clone()),
        other => panic!("no picture on top: {other:?}"),
    }
}

/// A picture that was added, cropped and described is in the open file after
/// Ctrl+S, and stays there when a later save changes the file in place.
fn pictures_survive_a_save_to_the_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Tideline.pptx");
    std::fs::write(&path, DECK).unwrap();
    let source = dir.path().join("photo.png");
    image::RgbImage::from_fn(200, 100, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .save(&source)
        .unwrap();
    let photo = std::fs::read(&source).unwrap();
    let ui = open(&path);
    settled(&ui);
    assert!(ui.invoke_use_picture(source.to_str().unwrap().into(), false));
    ui.invoke_draft(Geometry::CropLeft, "25".into());
    assert!(ui.invoke_flush());
    ui.invoke_describe("The harbour at dawn".into());
    ctrl_s(&ui);
    // The rest of the file stays, so there is nothing to ask.
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    let crop = Crop {
        left: 0.25,
        ..Crop::default()
    };
    let expected = (photo, crop, "The harbour at dawn".to_owned());
    assert_eq!(top_picture(&path), expected);
    // The same window saves the next change of the picture too.
    ui.invoke_describe("The harbour".into());
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    let expected = (expected.0, expected.1, "The harbour".to_owned());
    assert_eq!(top_picture(&path), expected);
    ui.hide().unwrap();

    let ui = open(&path);
    settled(&ui);
    ui.invoke_action(Command::Visibility);
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty());
    let saved = std::fs::read(&path).unwrap();
    assert!(shara2e7_core::open(&saved).unwrap().is_hidden(0));
    assert_eq!(top_picture(&path), expected);
    ui.hide().unwrap();
}

fn odp_save_as_warns_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.pptx");
    std::fs::write(&path, DECK).unwrap();
    let ui = open(&path);
    settled(&ui);
    for rtl in [false, true] {
        let warning = ui.invoke_odp_losses("copy.ODP".into(), rtl);
        assert!(warning.contains(if rtl { "التصميم" } else { "design" }));
        assert!(ui.invoke_odp_losses("copy.pptx".into(), rtl).is_empty());
    }
    let output = dir.path().join("copy.odp");
    ui.invoke_place_chosen(output.to_str().unwrap().into(), false);
    assert!(!ui.get_losing().is_empty() && !output.exists());
    press(&ui, Key::Return);
    assert!(output.exists(), "{}", ui.get_error());
    ui.hide().unwrap();
    let ui = open(&output);
    settled(&ui);
    ui.invoke_notes_changed("Updated notes".into());
    ctrl_s(&ui);
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    let saved = shara2e7_core::open(&std::fs::read(output).unwrap()).unwrap();
    assert_eq!(saved.slide(0).unwrap().notes, "Updated notes");
    ui.hide().unwrap();
}

fn an_animation_alone_requires_consent_before_odp_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.odp");
    let original = include_bytes!("../../docs/english.odp");
    std::fs::write(&path, original).unwrap();
    let ui = open(&path);
    settled(&ui);
    assert!(ui.invoke_odp_losses("copy.odp".into(), false).is_empty());
    assert!(ui.invoke_select_next(false));
    ui.invoke_motion_action("load".into());
    ui.set_effect_kind(1);
    ui.invoke_motion_action("add".into());
    assert_eq!(ui.get_effect_count(), 1);
    for (rtl, label) in [(false, "Object animations"), (true, "حركات الكائنات")] {
        for name in ["copy.odp", "copy.fodp", "copy.otp"] {
            assert!(ui.invoke_odp_losses(name.into(), rtl).contains(label));
        }
        ui.set_ui_rtl(rtl);
        ui.invoke_save_current(false);
        assert!(ui.get_save_warning().contains(label));
        assert_eq!(std::fs::read(&path).unwrap(), original.as_slice());
        assert!(ui.get_dirty());
        ui.set_save_warning(Default::default());
    }
    ui.invoke_action(Command::RemoveElement);
    assert!(!ui.get_selection().active);
    assert!(
        !ui.invoke_odp_losses("copy.odp".into(), false)
            .contains("Object animations")
    );
    ui.invoke_action(Command::Undo);
    assert!(
        ui.invoke_odp_losses("copy.odp".into(), false)
            .contains("Object animations")
    );
    ui.hide().unwrap();
}

/// A flat OpenDocument file with one slide.
fn flat(objects: &str) -> String {
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:vendor="urn:example:vendor" office:mimetype="application/vnd.oasis.opendocument.presentation" office:version="1.3"><office:automatic-styles><style:page-layout style:name="L"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout><style:style style:name="box" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#336699" draw:stroke="none"/></style:style><style:style style:name="tie" style:family="graphic"><style:graphic-properties draw:stroke="solid" svg:stroke-color="#112233" svg:stroke-width="0.1cm"/></style:style></office:automatic-styles><office:master-styles><style:master-page style:name="Default" style:page-layout-name="L"/></office:master-styles><office:body><office:presentation><draw:page draw:name="page1" draw:master-page-name="Default">{objects}</draw:page></office:presentation></office:body></office:document>"##
    )
}

/// Objects that are written back as they were are no loss, and need no answer.
fn odf_objects_that_stay_are_not_named_as_losses() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("objects.fodp");
    let line = r#"<draw:connector draw:name="Tie" draw:style-name="tie" svg:x1="6cm" svg:y1="3cm" svg:x2="12cm" svg:y2="3cm" draw:start-shape="a"/>"#;
    let ink = r#"<draw:g draw:name="Ink"><vendor:ink vendor:id="7"/></draw:g>"#;
    let shape = |name: &str, x: i32| {
        format!(
            r#"<draw:rect draw:name="{name}" draw:style-name="box" svg:x="{x}cm" svg:y="2cm" svg:width="4cm" svg:height="2cm"><text:p>{name}</text:p></draw:rect>"#
        )
    };
    let (alpha, beta) = (shape("Alpha", 1), shape("Beta", 13));
    let original = flat(&[&alpha[..], line, ink, &beta].concat());
    std::fs::write(&path, &original).unwrap();
    let ui = open(&path);
    settled(&ui);
    assert!(ui.invoke_odp_losses("copy.odp".into(), false).is_empty());
    // Another order changes no object.
    assert!(ui.invoke_select_next(true));
    ui.invoke_action(Command::Front);
    assert!(ui.get_dirty());
    for rtl in [false, true] {
        for name in ["copy.odp", "copy.otp", "copy.fodp"] {
            assert_eq!(ui.invoke_odp_losses(name.into(), rtl), "", "{name}");
        }
    }
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    let saved = std::fs::read_to_string(&path).unwrap();
    let at = |piece: &str| {
        assert_eq!(saved.matches(piece).count(), 1, "{piece} in {saved}");
        saved.find(piece).unwrap()
    };
    let places = [line, ink, &beta, &alpha].map(at);
    assert!(places.is_sorted(), "{places:?} in {saved}");
    // An object that is written anew can lose some of its look.
    ui.invoke_draft(Geometry::Left, "40".into());
    assert!(ui.invoke_flush());
    let warning = ui.invoke_odp_losses("copy.odp".into(), false);
    assert!(warning.contains("shape and table"), "{warning}");
    assert!(!warning.contains("connectors"), "{warning}");
    ui.hide().unwrap();
}

/// The place is chosen after the list of what a PowerPoint file loses. That list does not
/// count for a place where an OpenDocument file goes.
fn an_odf_copy_that_loses_nothing_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("whole.fodp");
    let shape = r#"<draw:rect draw:name="Alpha" draw:style-name="box" svg:x="1cm" svg:y="2cm" svg:width="4cm" svg:height="2cm"><text:p>Alpha</text:p></draw:rect>"#;
    std::fs::write(&path, flat(shape)).unwrap();
    let ui = open(&path);
    settled(&ui);
    for name in ["copy.odp", "copy.otp", "copy.fodp"] {
        let copy = dir.path().join(name);
        ui.invoke_place_chosen(copy.to_str().unwrap().into(), false);
        assert_eq!(ui.get_losing(), "", "{name}");
        assert!(copy.is_file(), "{name}: {}", ui.get_error());
    }
    let other = dir.path().join("copy.pptx");
    ui.invoke_place_chosen(other.to_str().unwrap().into(), false);
    assert!(ui.get_losing().contains("Other content") && !other.exists());
    ui.hide().unwrap();
}

/// Steps that leave the objects in their old order can still move them past something that
/// only the file has. That is a change to save, and no loss.
fn steps_past_a_drawing_are_saved_and_not_named_as_losses() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("steps.fodp");
    let shape = |name: &str, x: i32| {
        format!(
            r#"<draw:rect draw:name="{name}" draw:style-name="box" svg:x="{x}cm" svg:y="2cm" svg:width="4cm" svg:height="2cm"><text:p>{name}</text:p></draw:rect>"#
        )
    };
    let ink = r#"<draw:g draw:name="Ink"><vendor:ink vendor:id="7"/></draw:g>"#;
    let [alpha, beta, gamma] = [("Alpha", 1), ("Beta", 7), ("Gamma", 13)].map(|(s, x)| shape(s, x));
    std::fs::write(&path, flat(&[&alpha[..], ink, &beta, &gamma].concat())).unwrap();
    let ui = open(&path);
    settled(&ui);
    assert!(ui.invoke_select_next(true) && ui.invoke_select_next(true));
    ui.invoke_action(Command::Back);
    ui.invoke_action(Command::Forward);
    assert!(ui.get_dirty());
    for rtl in [false, true] {
        for name in ["copy.odp", "copy.otp", "copy.fodp"] {
            assert_eq!(ui.invoke_odp_losses(name.into(), rtl), "", "{name}");
        }
    }
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    let saved = std::fs::read_to_string(&path).unwrap();
    let places = [&alpha[..], &beta, ink, &gamma].map(|piece| {
        assert_eq!(saved.matches(piece).count(), 1, "{piece} in {saved}");
        saved.find(piece).unwrap()
    });
    assert!(places.is_sorted(), "{places:?} in {saved}");
    ui.hide().unwrap();
}

/// The editor has only a picture of a drawing that it has no tools for. The file has the
/// drawing itself until somebody changes it, and the save says so before that.
fn a_drawing_shown_as_a_picture_is_named_before_it_becomes_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ring.fodp");
    let part = |tag: &str, x: i32| {
        format!(
            r#"<draw:{tag} draw:style-name="box" svg:x="{x}cm" svg:y="2cm" svg:width="4cm" svg:height="2cm"/>"#
        )
    };
    let original = flat(&format!(
        r#"<draw:g draw:name="Ring">{}{}</draw:g>"#,
        part("rect", 2),
        part("ellipse", 8)
    ));
    std::fs::write(&path, &original).unwrap();
    let ui = open(&path);
    settled(&ui);
    let labels = [(false, "shows only as pictures"), (true, "إلا كصور")];
    let named = || {
        labels.map(|(rtl, label)| {
            ["copy.odp", "copy.otp", "copy.fodp"]
                .map(|name| ui.invoke_odp_losses(name.into(), rtl).contains(label))
        })
    };
    assert_eq!(named(), [[false; 3]; 2]);
    assert!(ui.invoke_select_next(false));
    ui.invoke_draft(Geometry::Left, "40".into());
    assert!(ui.invoke_flush());
    assert_eq!(named(), [[true; 3]; 2]);
    for (rtl, label) in labels {
        ui.set_ui_rtl(rtl);
        ui.invoke_save_current(false);
        assert!(ui.get_save_warning().contains(label));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(ui.get_dirty());
        ui.set_save_warning(Default::default());
    }
    ui.set_ui_rtl(false);
    ui.invoke_action(Command::Undo);
    assert_eq!(named(), [[false; 3]; 2]);
    ui.invoke_action(Command::RemoveElement);
    assert_eq!(named(), [[true; 3]; 2]);
    ui.hide().unwrap();
}

/// A flat file has no parts for sound and video, and the save says so.
fn clips_are_named_before_a_flat_file_leaves_them_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sound.odp");
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut clip = Clip::new("wav", b"a short sound".to_vec().into()).unwrap();
    let track = b"WEBVTT\n\n00:00.000 --> 00:01.000\nTide";
    clip.captions = Some(Captions::parse(track).unwrap());
    let poster = clip.icon().unwrap();
    deck.insert_clip(0, clip, poster, "Sound".into()).unwrap();
    std::fs::write(&path, write_odp_bytes(&deck, None).unwrap()).unwrap();
    let ui = open(&path);
    settled(&ui);
    let labels = [
        (false, "Embedded audio and video clips"),
        (true, "مقاطع الصوت والفيديو المضمّنة"),
    ];
    for (rtl, label) in labels {
        let warning = |name: &str| ui.invoke_odp_losses(name.into(), rtl);
        assert!(warning("copy.fodp").contains(label));
        assert_eq!(warning("copy.odp"), "");
        assert_eq!(warning("copy.otp"), "");
    }
    // The editor still has the clip after a save as a flat file, and so has the next package.
    let flat = dir.path().join("flat.fodp");
    ui.invoke_place_chosen(flat.to_str().unwrap().into(), false);
    assert!(ui.get_losing().contains(labels[0].1) && !flat.exists());
    press(&ui, Key::Return);
    let xml = std::fs::read_to_string(&flat).unwrap();
    assert!(!xml.contains("draw:plugin"));
    let restored = dir.path().join("restored.odp");
    ui.invoke_place_chosen(restored.to_str().unwrap().into(), false);
    assert_eq!((ui.get_losing(), ui.get_error()), ("".into(), "".into()));
    let deck = shara2e7_core::open(&std::fs::read(&restored).unwrap()).unwrap();
    let (deck, _) = import_deck(&deck).unwrap();
    let clips: Vec<_> = deck.slides()[0]
        .elements
        .iter()
        .filter_map(|el| el.clip())
        .collect();
    assert_eq!(clips.len(), 1);
    assert!(clips[0].captions.is_some());
    // Without the clip there is nothing to say about it.
    assert!(ui.invoke_select_next(false));
    ui.invoke_action(Command::RemoveElement);
    for (rtl, label) in labels {
        let warning = ui.invoke_odp_losses("copy.fodp".into(), rtl);
        assert!(!warning.contains(label), "{warning}");
    }
    ui.hide().unwrap();
}

const DIAGRAM: &str = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="77" name="Team"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="952500" y="952500"/><a:ext cx="1905000" cy="952500"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram"><a:relIds/></a:graphicData></a:graphic></p:graphicFrame>"#;

/// Slides with SmartArt on each.
fn diagrams(slides: usize) -> Vec<u8> {
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    for _ in 1..slides {
        deck.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(write_pptx_bytes(&deck).unwrap())).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut found = 0;
    for i in 0..zip.len() {
        let mut part = zip.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if name.starts_with("ppt/slides/slide") {
            let xml = String::from_utf8(data).unwrap();
            let new = xml.replacen("</p:spTree>", &format!("{DIAGRAM}</p:spTree>"), 1);
            assert_ne!(xml, new);
            data = new.into_bytes();
            found += 1;
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    assert_eq!(found, slides);
    out.finish().unwrap().into_inner()
}

/// A copy of one diagram does not make up for another one that is gone.
fn a_copied_diagram_does_not_hide_a_deleted_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagrams.pptx");
    std::fs::write(&path, diagrams(2)).unwrap();
    let ui = open(&path);
    settled(&ui);
    let named = || [false, true].map(|rtl| ui.invoke_save_losses(rtl).contains("SmartArt"));
    assert_eq!(named(), [false; 2]);
    assert!(ui.invoke_select_next(false));
    ui.invoke_action(Command::RemoveElement);
    assert_eq!(named(), [true; 2]);
    ui.invoke_navigate(1);
    ui.invoke_action(Command::Duplicate);
    assert_eq!(ui.get_count(), 3);
    assert_eq!(named(), [true; 2]);
    ui.invoke_save_current(false);
    assert!(ui.get_save_warning().contains("SmartArt"));
    ui.set_save_warning(Default::default());
    ui.invoke_action(Command::Undo);
    assert_eq!(named(), [true; 2]);
    ui.invoke_action(Command::Undo);
    assert_eq!(named(), [false; 2]);
    ui.invoke_action(Command::Redo);
    assert_eq!(named(), [true; 2]);
    ui.hide().unwrap();
}

/// SmartArt nobody touched is kept without a word. Without it, the file has
/// lost something no undo brings back after closing, so the save says so.
fn a_deleted_diagram_is_named_and_a_kept_one_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("diagram.pptx");
    let slide = "ppt/slides/slide1.xml";
    std::fs::write(&path, diagrams(1)).unwrap();
    let has_diagram = || {
        let bytes = std::fs::read(&path).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut xml = String::new();
        zip.by_name(slide)
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        xml.contains(DIAGRAM)
    };
    let ui = open(&path);
    settled(&ui);
    ui.invoke_notes_changed("Beside it".into());
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty() && has_diagram());

    assert!(ui.invoke_select_next(false));
    ui.invoke_action(Command::RemoveElement);
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        ui.invoke_save_current(false);
        let warning = ui.get_save_warning();
        assert!(warning.contains("SmartArt"), "{warning}");
        assert!(ui.invoke_save_losses(rtl).contains("SmartArt"));
        assert!(ui.get_dirty() && has_diagram());
        ui.set_save_warning(Default::default());
    }
    ui.set_ui_rtl(false);
    // Undo takes the warning back too.
    ui.invoke_action(Command::Undo);
    assert!(!ui.invoke_save_losses(false).contains("SmartArt"));
    ui.invoke_action(Command::Redo);
    ctrl_s(&ui);
    assert!(ui.get_save_warning().contains("SmartArt"));
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    assert!(!has_diagram());
    // It is gone now, and said once.
    ui.invoke_notes_changed("Later".into());
    ctrl_s(&ui);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty());
    ui.hide().unwrap();
}

// The event loop of the testing backend belongs to the process: one test.
#[test]
fn ctrl_s_writes_the_open_file() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    a_preview_never_replaces_the_original_even_on_confirmation();
    ctrl_s_keeps_macros_and_save_as_names_them();
    show_and_template_open_modes();
    an_edit_the_file_can_keep_is_saved_without_a_question();
    a_file_changed_elsewhere_is_never_overwritten_silently();
    save_before_closing_closes_only_after_the_save();
    an_edited_file_keeps_its_design_without_a_question();
    what_a_save_loses_is_named_before_it_is_lost();
    an_interrupted_save_is_offered_once();
    saving_for_an_update_writes_the_open_file();
    an_update_asks_after_save_as_over_the_open_file();
    pictures_survive_a_save_to_the_open_file();
    odp_save_as_warns_before_writing();
    an_animation_alone_requires_consent_before_odp_save();
    odf_objects_that_stay_are_not_named_as_losses();
    an_odf_copy_that_loses_nothing_asks_nothing();
    steps_past_a_drawing_are_saved_and_not_named_as_losses();
    a_drawing_shown_as_a_picture_is_named_before_it_becomes_one();
    clips_are_named_before_a_flat_file_leaves_them_out();
    a_deleted_diagram_is_named_and_a_kept_one_is_not();
    a_copied_diagram_does_not_hide_a_deleted_one();
    legacy_password_and_comparison();
}

fn legacy_password_and_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("original.ppt");
    let binary = include_bytes!("../../core/tests/fixtures/legacy.ppt");
    std::fs::write(&old, binary).unwrap();
    let ui = open(&old);
    settled(&ui);
    assert!(!ui.get_can_replace());
    assert!(!ui.invoke_save_over(old.to_str().unwrap().into(), false));
    let copy = dir.path().join("copy.pptx");
    assert!(
        ui.invoke_save_to(copy.to_str().unwrap().into(), false),
        "{}",
        ui.get_error()
    );
    assert_eq!(std::fs::read(&old).unwrap().as_slice(), binary);
    assert!(std::fs::read(&copy).unwrap().starts_with(b"PK"));
    ui.set_ui_rtl(true);
    ui.invoke_palette_run(950);
    assert_eq!(ui.get_deck_dialog(), 2);
    let credential = SharedString::from(format!("حماية-{}", std::process::id()));
    assert!(ui.invoke_deck_action("protect".into(), credential.clone(), true, false));
    let locked = dir.path().join("locked.pptx");
    assert!(ui.invoke_save_to(locked.to_str().unwrap().into(), false));
    assert!(ui.get_read_only() && ui.get_marked_final());
    ui.hide().unwrap();
    let ui = open(&locked);
    assert_eq!(ui.get_deck_dialog(), 1);
    assert!(ui.invoke_deck_action("open".into(), credential, false, false));
    let end = Instant::now() + Duration::from_secs(60);
    while ui.get_read_only_reason() == 0 {
        assert!(Instant::now() < end);
        pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(ui.get_read_only_reason(), 3);
    ui.invoke_palette_run(950);
    assert!(ui.invoke_deck_action("edit".into(), Default::default(), false, false));
    assert!(!ui.get_read_only());
    ui.invoke_notes_changed("Changed notes".into());
    ui.invoke_palette_run(951);
    assert!(ui.invoke_deck_action("compare".into(), copy.to_str().unwrap().into(), true, false));
    assert!(ui.get_more_changes());
    assert!(ui.invoke_deck_action("reject".into(), Default::default(), false, false));
    assert!(ui.invoke_deck_action("undo".into(), Default::default(), false, false));
    assert!(ui.invoke_deck_action("accept".into(), Default::default(), false, false));
    assert_eq!(ui.get_notes(), "Speaker notes");
    assert!(ui.invoke_deck_action("undo".into(), Default::default(), false, false));
    assert_eq!(ui.get_notes(), "Changed notes");
    assert!(ui.invoke_deck_action("redo".into(), Default::default(), false, false));
    assert_eq!(ui.get_notes(), "Speaker notes");
    ui.hide().unwrap();
}
