// SPDX-License-Identifier: MPL-2.0
//! Unsaved work is there again after the app or the computer stopped, once, and only until
//! it is saved or discarded.
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{
    Command, EditorWindow, Geometry, PrintState, RecoveredAnswer, editor, keep_last_copy,
    keep_unsaved_work_in, open_editor,
};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalSize, SharedString};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const DECK: &[u8] = include_bytes!("../../docs/Tideline.pptx");
const NOTE: &str = include_str!("fixtures/unsaved-format-1.txt");

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}

/// A window that keeps its copies in `folder`.
fn window(folder: &Path, file: Option<&Path>) -> EditorWindow {
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    keep_unsaved_work_in(Some(folder.to_owned()));
    let ui = match file {
        Some(file) => open_editor(file.to_owned(), std::fs::read(file).unwrap()),
        None => {
            let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
            editor(deck, None)
        }
    }
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();
    wait(1);
    ui
}

fn change(ui: &EditorWindow) {
    ui.invoke_notes_changed("Not saved yet".into());
    assert!(ui.get_dirty(), "{}", ui.get_error());
}

fn press(ui: &EditorWindow, key: Key) {
    let text = SharedString::from(key);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    wait(1);
}

/// A folder for copies. The Kit takes only one with this name.
struct Folder(tempfile::TempDir);

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("recovery")).unwrap();
        Self(dir)
    }
    fn path(&self) -> PathBuf {
        self.0.path().join("recovery")
    }
}

/// The copies in a folder.
fn copies(folder: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = files.map(|file| file.path());
    files
        .filter(|path| path.extension().is_some_and(|e| e == "pptx"))
        .collect()
}

/// Let the window look at its work until it has a copy. Another thread writes it.
fn until_copied(folder: &Path) {
    let end = Instant::now() + Duration::from_secs(60);
    while copies(folder).is_empty() {
        assert!(Instant::now() < end, "no copy was written");
        wait(2_000);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What is on the disk when the app is gone all of a sudden: its files, held by nobody.
fn after_crash(folder: &Path) -> Folder {
    let left = Folder::new();
    for file in std::fs::read_dir(folder).unwrap().flatten() {
        if file.path().extension().is_some_and(|e| e != "lock") {
            std::fs::copy(file.path(), left.path().join(file.file_name())).unwrap();
        }
    }
    left
}

/// A file, a window on its second slide with a change, and the folder after a crash.
fn crashed() -> (tempfile::TempDir, PathBuf, Folder) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plan.pptx");
    std::fs::write(&file, DECK).unwrap();
    let folder = Folder::new();
    let ui = window(&folder.path(), Some(&file));
    ui.invoke_navigate(1);
    change(&ui);
    assert!(ui.invoke_keep_now(60_000));
    assert_eq!(copies(&folder.path()).len(), 1);
    let left = after_crash(&folder.path());
    ui.invoke_discard();
    (dir, file, left)
}

/// Put a copy with this note there, as another version left it.
fn leave(folder: &Path, note: &str) -> PathBuf {
    std::fs::write(folder.join("1a-1-0.txt"), note).unwrap();
    let copy = folder.join("1a-1-0.pptx");
    std::fs::write(&copy, DECK).unwrap();
    copy
}

/// A copy that can be read, and a newer one that cannot. The newer one is offered first.
fn leave_two(folder: &Path) {
    let good = leave(folder, NOTE);
    std::fs::write(folder.join("1a-1-1.txt"), NOTE).unwrap();
    std::fs::write(folder.join("1a-1-1.pptx"), b"not a document").unwrap();
    let good = std::fs::File::options().write(true).open(good).unwrap();
    let earlier = std::time::SystemTime::now() - Duration::from_secs(3600);
    good.set_modified(earlier).unwrap();
}

#[test]
fn a_copy_is_made_after_a_pause_and_goes_with_a_save_or_a_discard() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plan.pptx");
    std::fs::write(&file, DECK).unwrap();
    let folder = Folder::new();
    let ui = window(&folder.path(), Some(&file));
    wait(20_000);
    assert!(copies(&folder.path()).is_empty(), "nothing has changed");

    change(&ui);
    until_copied(&folder.path());
    ui.invoke_quick_save(false);
    assert_eq!(
        (ui.get_save_warning().as_str(), ui.get_dirty()),
        ("", false)
    );
    assert!(copies(&folder.path()).is_empty(), "it is saved");

    ui.invoke_action(Command::TextBox);
    assert!(ui.invoke_keep_now(60_000));
    assert_eq!(copies(&folder.path()).len(), 1);
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_dirty() && copies(&folder.path()).is_empty());

    // A number that is typed and not entered yet counts too.
    ui.invoke_action(Command::TextBox);
    let ticket = ui.invoke_draft(Geometry::Left, "123".into());
    assert!(ticket != 0 && ui.get_pending_edit());
    assert!(ui.invoke_keep_now(60_000));
    assert!(!ui.get_pending_edit());
    assert_eq!(ui.get_selection().left, 123.);
    assert_eq!(copies(&folder.path()).len(), 1);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.window().is_visible(), "it asks first");
    assert_eq!(copies(&folder.path()).len(), 1);
    ui.invoke_discard();
    assert!(!ui.window().is_visible() && copies(&folder.path()).is_empty());
}

/// The print window rests on the work, and the computer may shut down behind it.
#[test]
fn the_end_of_the_session_does_not_wait_for_the_print_window() {
    let folder = Folder::new();
    let ui = window(&folder.path(), None);
    change(&ui);
    ui.global::<PrintState>().set_open(true);
    wait(1);
    assert!(ui.invoke_keep_now(60_000));
    assert_eq!(copies(&folder.path()).len(), 1);
    assert!(ui.global::<PrintState>().get_open());
    ui.invoke_discard();
    assert!(copies(&folder.path()).is_empty());
}

#[test]
fn restored_work_is_unsaved_work_of_its_file() {
    let (_dir, file, left) = crashed();
    let ui = window(&left.path(), None);
    assert!(ui.get_offer_open());
    assert_eq!(ui.get_offer_name(), "plan.pptx");
    assert_eq!(ui.get_offer_note(), "");
    press(&ui, Key::Return);
    assert!(!ui.get_offer_open() && ui.get_canvas_has_focus());
    assert!(ui.get_dirty() && ui.get_can_replace() && !ui.get_flattened());
    assert_eq!(ui.get_document_name(), "plan.pptx");
    assert_eq!((ui.get_current(), ui.get_count()), (1, slides()));
    assert_eq!(ui.get_notes(), "Not saved yet");
    assert_eq!(Path::new(ui.get_document_path().as_str()), file);
    assert_eq!(std::fs::read(&file).unwrap(), DECK);
    assert_eq!(copies(&left.path()).len(), 1, "until it is saved");

    ui.invoke_quick_save(false);
    assert_eq!(
        (ui.get_save_warning().as_str(), ui.get_dirty()),
        ("", false)
    );
    assert_ne!(std::fs::read(&file).unwrap(), DECK);
    assert!(copies(&left.path()).is_empty());
    let again = window(&left.path(), Some(&file));
    assert!(!again.get_offer_open());
    again.invoke_navigate(1);
    assert_eq!(again.get_notes(), "Not saved yet");
}

fn slides() -> i32 {
    shara2e7_core::open(DECK).unwrap().len() as i32
}

/// Nothing is changed after the restoring: the save must still write the work, and not the
/// file as it was.
#[test]
fn a_hidden_slide_comes_back_hidden_and_is_saved_so() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plan.pptx");
    std::fs::write(&file, DECK).unwrap();
    let folder = Folder::new();
    let ui = window(&folder.path(), Some(&file));
    let hidden = !ui.get_slide_hidden();
    ui.invoke_action(Command::Visibility);
    assert!(ui.invoke_keep_now(60_000));
    let left = after_crash(&folder.path());
    let ui = window(&left.path(), Some(&file));
    press(&ui, Key::Return);
    assert_eq!(ui.get_slide_hidden(), hidden);
    ui.invoke_quick_save(false);
    assert!(!ui.get_dirty(), "{}", ui.get_save_warning());
    let saved = shara2e7_core::open(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved.is_hidden(0), hidden);
}

/// Office opens a downloaded file in Protected View. The work is still from the internet
/// when it comes back, whatever became of the file.
#[cfg(windows)]
#[test]
fn restored_work_keeps_the_download_mark() {
    const MARK: &[u8] = b"[ZoneTransfer]\r\nZoneId=3\r\n";
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("plan.pptx");
    std::fs::write(&file, DECK).unwrap();
    let stream = dir.path().join("plan.pptx:Zone.Identifier");
    std::fs::write(&stream, MARK).unwrap();
    let folder = Folder::new();
    let ui = window(&folder.path(), Some(&file));
    change(&ui);
    assert!(ui.invoke_keep_now(60_000));
    let left = after_crash(&folder.path());
    ui.invoke_discard();
    std::fs::remove_file(&stream).unwrap();

    let ui = window(&left.path(), None);
    press(&ui, Key::Return);
    ui.invoke_quick_save(false);
    assert!(!ui.get_dirty(), "{}", ui.get_save_warning());
    assert_ne!(std::fs::read(&file).unwrap(), DECK);
    assert_eq!(std::fs::read(&stream).unwrap(), MARK);

    // The user takes it away. Neither a save nor another crash brings it back.
    std::fs::remove_file(&stream).unwrap();
    ui.invoke_notes_changed("Second".into());
    ui.invoke_quick_save(false);
    assert!(!ui.get_dirty(), "{}", ui.get_save_warning());
    assert!(std::fs::read(&stream).is_err());
    ui.invoke_notes_changed("Third".into());
    assert!(ui.invoke_keep_now(60_000));
    let left = after_crash(&left.path());
    ui.invoke_discard();
    let ui = window(&left.path(), None);
    press(&ui, Key::Return);
    assert!(ui.get_dirty());
    ui.invoke_quick_save(false);
    assert!(!ui.get_dirty(), "{}", ui.get_save_warning());
    assert!(std::fs::read(&stream).is_err());
}

/// The work is all there is then, and a save says so before it writes anything.
#[test]
fn work_comes_back_when_its_file_is_gone() {
    for moved in [true, false] {
        let (dir, file, left) = crashed();
        let other = dir.path().join("moved.pptx");
        if moved {
            std::fs::rename(&file, &other).unwrap();
        } else {
            std::fs::remove_file(&file).unwrap();
        }
        let ui = window(&left.path(), None);
        assert_eq!(ui.get_offer_name(), "plan.pptx");
        press(&ui, Key::Return);
        assert_eq!(ui.get_notes(), "Not saved yet");
        ui.invoke_quick_save(false);
        let told = ui.get_save_warning();
        assert!(told.contains("moved or deleted"), "{told}");
        assert!(ui.get_dirty() && !file.exists());
        assert_eq!(copies(&left.path()).len(), 1);
        assert!(!moved || std::fs::read(&other).unwrap() == DECK);

        let new = dir.path().join("new.pptx");
        let name = new.to_string_lossy().as_ref().into();
        assert!(ui.invoke_save_over(name, false), "{}", ui.get_error());
        assert!(!ui.get_dirty() && new.is_file());
        assert!(copies(&left.path()).is_empty());
    }
}

/// Two files can have the same name.
#[test]
fn the_offer_names_the_folder_of_the_file() {
    let (dir, _file, left) = crashed();
    let ui = window(&left.path(), None);
    let place = dir.path().to_string_lossy().into_owned();
    let told = ui.get_offer_when();
    assert!(told.contains("Folder: ") && told.contains(&place), "{told}");
    ui.set_ui_rtl(true);
    wait(1);
    let told = ui.get_offer_when();
    assert!(told.contains("المجلد: ") && told.contains(&place), "{told}");
}

/// A crash comes without a warning, so the regular copy has to have it.
#[test]
fn a_number_that_is_still_typed_is_in_the_regular_copy() {
    let folder = Folder::new();
    let ui = window(&folder.path(), None);
    ui.invoke_action(Command::TextBox);
    let before = ui.get_selection().left;
    assert_ne!(ui.invoke_draft(Geometry::Left, "123".into()), 0);
    until_copied(&folder.path());
    assert!(ui.get_pending_edit(), "it is still typed");
    assert_eq!(ui.get_selection().left, before);
    let deck = shara2e7_core::open(&std::fs::read(&copies(&folder.path())[0]).unwrap()).unwrap();
    let (kept, _) = shara2e7_slint::import_deck(&deck).unwrap();
    let elements = &kept.slides()[0].elements;
    assert!(elements.iter().any(|e| (e.bounds.x - 123.).abs() < 0.1));

    // This is no number. The rest is kept, and the window has to say it.
    assert_ne!(ui.invoke_draft(Geometry::Left, "12x".into()), 0);
    assert!(!ui.invoke_keep_now(60_000));
    assert_eq!(copies(&folder.path()).len(), 1);
    assert!(ui.get_pending_edit());
    ui.invoke_discard();
    assert!(copies(&folder.path()).is_empty());
}

#[test]
fn a_file_that_changed_since_is_not_replaced_without_a_question() {
    let (_dir, file, left) = crashed();
    std::fs::write(&file, b"another version").unwrap();
    let ui = window(&left.path(), None);
    press(&ui, Key::Return);
    ui.invoke_quick_save(false);
    let question = ui.get_save_warning();
    assert!(question.contains("changed on disk"), "{question}");
    assert_eq!(std::fs::read(&file).unwrap(), b"another version");
    assert!(ui.get_dirty() && copies(&left.path()).len() == 1);
}

#[test]
fn later_keeps_the_copy_and_delete_removes_it() {
    let (_dir, file, left) = crashed();
    let other = file.with_file_name("other.pptx");
    std::fs::write(&other, DECK).unwrap();
    let ui = window(&left.path(), Some(&other));
    assert!(!ui.get_offer_open(), "it belongs to another file");
    drop(ui);
    let ui = window(&left.path(), Some(&file));
    assert!(ui.get_offer_open() && ui.get_modal());
    press(&ui, Key::Escape);
    assert!(!ui.get_offer_open() && ui.get_canvas_has_focus() && !ui.get_dirty());
    assert_eq!(copies(&left.path()).len(), 1);
    wait(10_000);
    assert!(!ui.get_offer_open(), "it asks once");

    let ui = window(&left.path(), None);
    assert!(ui.get_offer_open());
    for key in [Key::Tab, Key::Tab, Key::Return] {
        press(&ui, key);
    }
    assert!(!ui.get_offer_open() && !ui.get_dirty());
    assert!(copies(&left.path()).is_empty());
}

#[test]
fn after_a_copy_that_cannot_be_read_the_next_one_is_offered() {
    let folder = Folder::new();
    leave_two(&folder.path());
    let ui = window(&folder.path(), None);
    let first = ui.get_offer_when();
    press(&ui, Key::Return);
    let text = ui.get_error();
    assert!(text.contains("could not be restored"), "{text}");
    assert!(ui.get_offer_open() && !ui.get_dirty());
    assert_ne!(ui.get_offer_when(), first);
    press(&ui, Key::Return);
    assert!(!ui.get_offer_open() && ui.get_dirty());
    assert_eq!(copies(&folder.path()).len(), 2, "both are still there");
}

#[test]
fn after_later_the_next_copy_is_offered() {
    let folder = Folder::new();
    leave_two(&folder.path());
    let ui = window(&folder.path(), None);
    let first = ui.get_offer_when();
    press(&ui, Key::Escape);
    assert!(ui.get_offer_open() && !ui.get_dirty());
    assert_ne!(ui.get_offer_when(), first);
    press(&ui, Key::Escape);
    assert!(!ui.get_offer_open());
    wait(10_000);
    assert!(!ui.get_offer_open(), "it asks once for each");
    assert_eq!(copies(&folder.path()).len(), 2);
}

#[test]
fn only_one_window_offers_a_copy() {
    let (_dir, _file, left) = crashed();
    let first = window(&left.path(), None);
    let second = window(&left.path(), None);
    assert!(first.get_offer_open() && !second.get_offer_open());
}

/// The first format. Every later version has to read it.
#[test]
fn copies_of_the_first_format_are_read() {
    let folder = Folder::new();
    leave(&folder.path(), NOTE);
    let ui = window(&folder.path(), None);
    assert!(ui.get_offer_open() && ui.get_offer_name().is_empty());
    let note = ui.get_offer_note();
    assert!(
        note.contains("Macros") && note.contains("pictures"),
        "{note}"
    );
    // The language changes while it is on offer.
    ui.set_ui_rtl(true);
    wait(1);
    let arabic = ui.get_offer_note();
    assert!(arabic.contains("وحدات الماكرو"), "{arabic}");
    ui.set_ui_rtl(false);
    wait(1);
    assert_eq!(ui.get_offer_note(), note);
    press(&ui, Key::Return);
    assert!(ui.get_dirty() && !ui.get_can_replace() && ui.get_flattened());
    assert_eq!((ui.get_current(), ui.get_zoom()), (2, 150));
    assert_eq!(ui.get_count(), slides());
    let losses = ui.invoke_save_losses(false);
    assert!(losses.contains("Macros"), "{losses}");
    ui.invoke_answer_offer(RecoveredAnswer::Restore);
    assert_eq!(ui.get_current(), 2, "there is no other one");
}

#[test]
fn a_copy_from_a_newer_version_stays_as_it_is() {
    let folder = Folder::new();
    let note = NOTE.replace("format 1", "format 99");
    let copy = leave(&folder.path(), &note);
    let ui = window(&folder.path(), None);
    assert!(!ui.get_offer_open());
    wait(2_000);
    let text = ui.get_error();
    assert!(text.contains("newer version of Shara2e7"), "{text}");
    ui.invoke_discard();
    assert_eq!(std::fs::read(&copy).unwrap(), DECK);
    let kept = std::fs::read_to_string(copy.with_extension("txt")).unwrap();
    assert_eq!(kept, note);
}

#[test]
fn a_folder_that_cannot_be_written_is_told_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let ui = window(&file.join("recovery"), None);
    wait(2_000);
    let text = ui.get_error();
    assert!(text.starts_with("No recovery copy can be kept"), "{text}");
    ui.set_error("".into());
    change(&ui);
    wait(20_000);
    assert_eq!(ui.get_error(), "");
}

#[test]
fn work_without_a_place_for_a_copy_is_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let ui = window(&file.join("recovery"), None);
    change(&ui);
    assert!(!ui.invoke_keep_now(60_000));
}

#[test]
fn copies_that_fail_again_are_told_again() {
    let folder = Folder::new();
    let ui = window(&folder.path(), None);
    let mut files = std::fs::read_dir(folder.path()).unwrap().flatten();
    // Something is where the note of the copy goes.
    let taken = files.next().unwrap().path().with_extension("txt");
    for _ in 0..2 {
        std::fs::create_dir(&taken).unwrap();
        ui.invoke_action(Command::TextBox);
        for _ in 0..2 {
            assert!(!ui.invoke_keep_now(60_000));
            wait(2_000);
        }
        let told = ui.get_error();
        assert!(told.starts_with("No recovery copy can be kept"), "{told}");
        ui.set_error("".into());
        wait(2_000);
        assert_eq!(ui.get_error(), "", "once is enough");
        std::fs::remove_dir(&taken).unwrap();
        assert!(ui.invoke_keep_now(60_000));
        wait(2_000);
        std::fs::remove_file(&taken).unwrap();
    }
    ui.invoke_discard();
}

/// A desktop can take the display away, and nobody is asked.
#[test]
fn a_window_that_ends_by_itself_leaves_a_last_copy() {
    let folder = Folder::new();
    let ui = window(&folder.path(), None);
    change(&ui);
    keep_last_copy(&ui);
    assert_eq!(copies(&folder.path()).len(), 1);
    ui.invoke_discard();
    keep_last_copy(&ui);
    assert!(copies(&folder.path()).is_empty(), "it was discarded");
}
