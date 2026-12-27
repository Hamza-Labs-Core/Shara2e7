// SPDX-License-Identifier: MPL-2.0
//! New, Open, Save as and the recent files, from the keyboard, the File menu
//! and the quick commands. `tests/windows.rs` starts the windows for real.
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use maktab_kit::{
    files::{self, Answer},
    recent::Store,
};
use shara2e7_core::{
    Deck,
    edit::{DeckSession, SlideAspect},
};
use shara2e7_slint::{Command, EditorWindow, RecentFiles, editor, launch, open_deck, open_file};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

fn init_backend() {
    thread_local!(static READY: std::sync::Once = const { std::sync::Once::new() });
    READY.with(|once| once.call_once(i_slint_backend_testing::init_no_event_loop));
}

fn press(ui: &EditorWindow, held: &[Key], text: impl Into<SharedString>) {
    let text = text.into();
    let window = ui.window();
    for key in held {
        let text = (*key).into();
        window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    for key in held {
        let text = (*key).into();
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
}

fn button(ui: &EditorWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .unwrap_or_else(|| panic!("no button {label:?}"))
}

/// An entry of the open File menu. A toolbar button can have the same name,
/// but is an icon.
fn entry(ui: &EditorWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button) && e.size().width > 300.)
        .unwrap_or_else(|| panic!("no entry {label:?}"))
}

fn click(ui: &EditorWindow, label: &str) {
    click_from(ui, LogicalPosition::default(), button(ui, label));
}

/// Press an entry of the open File menu. What is in the menu reports its
/// place inside the menu, which hangs from the edge of its button.
fn choose(ui: &EditorWindow, label: &str) {
    let rtl = ui.get_ui_rtl();
    let file = button(ui, if rtl { "ملف" } else { "File" });
    let (at, size) = (file.absolute_position(), file.size());
    let left = if rtl { at.x + size.width - 340. } else { at.x };
    click_from(ui, LogicalPosition::new(left, at.y + 30.), entry(ui, label));
}

fn click_from(ui: &EditorWindow, from: LogicalPosition, button: ElementHandle) {
    use slint::platform::PointerEventButton::Left;
    let (at, size) = (button.absolute_position(), button.size());
    let position = LogicalPosition::new(
        from.x + at.x + size.width / 2.,
        from.y + at.y + size.height / 2.,
    );
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed {
            position,
            button: Left,
        },
        WindowEvent::PointerReleased {
            position,
            button: Left,
        },
    ] {
        ui.window().dispatch_event(event);
    }
}

fn shown(ui: EditorWindow, answer: bool) -> (EditorWindow, Rc<Cell<usize>>) {
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    let count = Rc::new(Cell::new(0));
    let started = count.clone();
    ui.on_new_presentation(move || {
        started.set(started.get() + 1);
        answer
    });
    (ui, count)
}

/// The files of a test are temporary ones, which the list leaves out.
fn forget_temporary(dir: &tempfile::TempDir) {
    maktab_kit::recent::stand_in_temporary(dir.path().join("none"));
}

fn blank() -> DeckSession {
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

#[test]
fn every_way_to_a_new_presentation_works_in_both_languages() {
    init_backend();
    let (ui, count) = shown(editor(blank(), None).unwrap(), true);
    for (rtl, file, new) in [
        (false, "File", "New presentation"),
        (true, "ملف", "عرض تقديمي جديد"),
    ] {
        ui.set_ui_rtl(rtl);
        count.set(0);
        ui.invoke_focus_canvas();
        for letter in ["n", "ى"] {
            press(&ui, &[Key::Control], letter);
        }
        assert_eq!(count.get(), 2, "Ctrl+N, rtl={rtl}");
        // Without Ctrl it is the next slide, and with more keys another one.
        press(&ui, &[], "n");
        press(&ui, &[Key::Control, Key::Shift], "n");
        press(&ui, &[Key::Control, Key::Alt], "n");
        assert_eq!(count.get(), 2, "other keys, rtl={rtl}");
        click(&ui, file);
        choose(&ui, new);
        assert_eq!(count.get(), 3, "File menu by pointer, rtl={rtl}");
        click(&ui, file);
        press(&ui, &[], Key::Return);
        assert_eq!(count.get(), 4, "File menu by keyboard, rtl={rtl}");
        button(&ui, file).invoke_accessible_default_action();
        let entry = entry(&ui, new);
        assert_eq!(entry.accessible_description().unwrap(), "Ctrl+N");
        entry.invoke_accessible_default_action();
        assert_eq!(count.get(), 5, "File menu by screen reader, rtl={rtl}");
        let palette = ui.get_palette();
        let exact = palette.iter().find(|item| item.id == 212).unwrap();
        assert_eq!(
            if rtl { exact.ar } else { exact.en },
            if rtl {
                "تباعد الأحرف بالنقاط"
            } else {
                "Exact letter spacing"
            }
        );
        let first = palette.row_data(0).unwrap();
        assert_eq!(if rtl { first.ar } else { first.en }, new);
    }
    assert!(ui.get_error().is_empty() && !ui.get_dirty());
    assert_eq!(ui.get_count(), 1);
}

#[test]
fn template_commands_follow_the_window_language() {
    init_backend();
    let (ui, _) = shown(editor(blank(), None).unwrap(), true);
    let picked = Rc::new(Cell::new(None));
    let next = picked.clone();
    ui.on_new_template(move |index, rtl| {
        next.set(Some((index, rtl)));
        true
    });
    for (rtl, file, gallery, query) in [
        (false, "File", "Templates and themes", "Project roadmap"),
        (true, "ملف", "القوالب والنُسق", "خارطة المشروع"),
    ] {
        ui.set_ui_rtl(rtl);
        click(&ui, file);
        assert_eq!(entry(&ui, gallery).accessible_enabled(), Some(true));
        press(&ui, &[], Key::Escape);
        ui.invoke_open_palette();
        press(&ui, &[], query);
        press(&ui, &[], Key::Return);
        assert_eq!(picked.take(), Some((2, rtl)));
        assert!(!ui.get_dirty());
    }
}

#[test]
fn a_presentation_open_for_reading_does_not_stop_a_new_one() {
    init_backend();
    let deck: Deck = blank().to_deck().unwrap();
    let (ui, count) = shown(open_deck(deck, None).unwrap(), true);
    ui.set_ui_rtl(false);
    assert!(ui.get_read_only());
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Control], "n");
    click(&ui, "File");
    for (label, on) in [
        ("Open…", true),
        ("Save", false),
        ("Save as", false),
        ("Export a .pptx copy", false),
    ] {
        let entry = entry(&ui, label);
        assert_eq!(entry.accessible_enabled(), Some(on), "{label}");
    }
    choose(&ui, "New presentation");
    assert_eq!(count.get(), 2);
    assert!(!ui.get_read_only_notice());
}

#[test]
fn a_window_that_does_not_start_is_reported_and_a_question_comes_first() {
    init_backend();
    let (ui, count) = shown(editor(blank(), None).unwrap(), false);
    ui.set_ui_rtl(false);
    ui.set_confirm_close(true);
    press(&ui, &[Key::Control], "n");
    assert_eq!(count.get(), 0);
    ui.set_confirm_close(false);
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Control], "n");
    assert_eq!(count.get(), 1);
    assert!(ui.get_error().contains("Could not open another window"));
}

/// The list in this folder, a pinned file marked with a star.
fn kept(folder: &Path) -> Vec<String> {
    let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
    let mark = |pinned| if pinned { "*" } else { "" };
    let list = Store::at(folder).read().files.into_iter();
    list.map(|e| mark(e.pinned).to_owned() + &name(&e.path))
        .collect()
}

#[test]
fn open_asks_the_system_or_takes_a_typed_path() {
    init_backend();
    let dir = tempfile::tempdir().unwrap();
    forget_temporary(&dir);
    let opened = dir.path().join("عرض.pptx");
    std::fs::write(&opened, "x").unwrap();
    let ui = editor(blank(), None).unwrap();
    ui.show().unwrap();
    launch::remember_files(&ui, Some(&opened), Some(dir.path().join("data")));
    let asked = Rc::new(RefCell::new(vec![]));
    let (sink, answer) = (asked.clone(), Rc::new(RefCell::new(Answer::Cancelled)));
    let next = answer.clone();
    files::stand_in(move |ask| {
        sink.borrow_mut().push(ask.clone());
        next.borrow().clone()
    });
    for (rtl, title, letter) in [
        (false, "Open a presentation", "o"),
        (true, "فتح عرض تقديمي", "خ"),
    ] {
        ui.set_ui_rtl(rtl);
        ui.invoke_focus_canvas();
        press(&ui, &[Key::Control], letter);
        let ask = asked.borrow_mut().pop().expect("asked");
        assert_eq!(ask.title, title);
        assert_eq!(
            ask.kinds[0].1,
            ["pptx", "ppt", "pptm", "ppsx", "potx", "odp", "otp"]
        );
        assert_eq!(ask.folder.as_deref(), Some(dir.path()));
        assert!(ask.many && !ui.get_writing() && ui.get_error().is_empty());
    }
    // No such window here: the path is typed, and a wrong one is named.
    ui.set_ui_rtl(false);
    *answer.borrow_mut() = Answer::Unavailable;
    press(&ui, &[Key::Control], "o");
    assert!(ui.get_writing());
    press(&ui, &[], "nowhere.pptx");
    press(&ui, &[], Key::Return);
    assert!(ui.get_writing() && ui.get_error().contains("no file at this path"));
    press(&ui, &[], Key::Escape);
    assert!(!ui.get_writing());
    // Save as is asked for as before.
    press(&ui, &[], Key::F12);
    assert!(ui.get_writing());
}

#[test]
fn save_as_asks_the_system_and_remembers_the_new_name() {
    init_backend();
    let dir = tempfile::tempdir().unwrap();
    forget_temporary(&dir);
    let data = dir.path().join("data");
    let ui = editor(blank(), None).unwrap();
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    launch::remember_files(&ui, None, Some(data.clone()));
    let asked = Rc::new(RefCell::new(vec![]));
    let sink = asked.clone();
    let answer = Rc::new(RefCell::new(Answer::Cancelled));
    let next = answer.clone();
    files::stand_in_save(move |save| {
        sink.borrow_mut().push(save.name.clone());
        next.borrow().clone()
    });
    let to = |path: &Path| *answer.borrow_mut() = Answer::Files(vec![path.to_owned()]);
    ui.invoke_action(shara2e7_slint::Command::Rectangle);
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Control], "s");
    assert!(ui.get_dirty() && !ui.get_writing() && kept(&data).is_empty());
    // The system asked before replacing the file that is there.
    let first = dir.path().join("first.pptx");
    std::fs::write(&first, "old").unwrap();
    to(&first);
    press(&ui, &[Key::Control], "s");
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    assert_eq!(ui.get_document_name(), "first.pptx");
    assert_eq!(kept(&data), ["first.pptx"]);
    // A copy keeps the name of the open file and is no recent file.
    let copy = dir.path().join("copy.pptx");
    to(&copy);
    click(&ui, "File");
    choose(&ui, "Export a .pptx copy");
    assert!(copy.is_file());
    assert_eq!(ui.get_document_name(), "first.pptx");
    // Save as over the open file is an ordinary save.
    ui.invoke_action(shara2e7_slint::Command::Ellipse);
    to(&first);
    press(&ui, &[], Key::F12);
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    let deck = shara2e7_core::open(&std::fs::read(&first).unwrap()).unwrap();
    let (saved, _) = shara2e7_slint::import_deck(&deck).unwrap();
    assert_eq!(saved.slides()[0].elements.len(), 2);
    assert_eq!(kept(&data), ["first.pptx"]);
    assert_eq!(
        *asked.borrow(),
        [
            "Presentation.pptx",
            "Presentation.pptx",
            "first.pptx",
            "first.pptx"
        ]
    );
}

#[test]
fn recent_files_are_in_the_menu_and_the_quick_commands() {
    init_backend();
    for rtl in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        forget_temporary(&dir);
        let data = dir.path().join("data");
        let bytes = shara2e7_core::write::write_pptx_bytes(&blank()).unwrap();
        let path = |name: &str| -> PathBuf { dir.path().join(name) };
        for name in ["قديم.pptx", "old.pptx"] {
            std::fs::write(path(name), &bytes).unwrap();
            Store::at(&data).opened(&path(name)).unwrap();
        }
        let now = path("now.pptx");
        std::fs::write(&now, &bytes).unwrap();
        let ui = open_file(now.clone(), bytes).unwrap();
        ui.set_ui_rtl(rtl);
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.show().unwrap();
        launch::remember_files(&ui, Some(&now), Some(data.clone()));
        assert_eq!(kept(&data), ["now.pptx", "old.pptx", "قديم.pptx"]);

        let file = if rtl { "ملف" } else { "File" };
        let down = |times| (0..times).for_each(|_| press(&ui, &[], Key::DownArrow));
        click(&ui, file);
        assert_eq!(ui.get_file_command_count(), 27);
        let menu: Vec<_> = (0..ui.get_file_command_count())
            .map(|i| ui.invoke_file_command_id(i))
            .collect();
        assert_eq!(
            menu,
            [
                102, 930, 103, 891, 892, 893, 0, 101, 1, 200, 201, 880, 881, 882, 883, 884, 885,
                916, 213, 214, 917, 918, 950, 951, 970, 9200, 9201
            ]
        );
        // All file actions except Settings and Help are shared with the palette.
        let palette = ui.get_palette();
        assert_eq!(palette.row_count(), 261);
        let unique: std::collections::BTreeSet<_> = palette.iter().map(|item| item.id).collect();
        assert_eq!(unique.len(), palette.row_count(), "duplicate quick command");
        assert!((213..=216).all(|id| unique.contains(&id)));
        for id in menu {
            assert_eq!(
                unique.contains(&id),
                !matches!(id, 9200 | 9201),
                "command {id}"
            );
        }
        let views: Vec<_> = palette
            .iter()
            .filter(|item| (921..=927).contains(&item.id))
            .map(|item| (item.id, item.keys.to_string()))
            .collect();
        assert_eq!(
            views,
            (1..=7)
                .map(|n| (920 + n, format!("Ctrl+Alt+{n}")))
                .collect::<Vec<_>>()
        );
        down(ui.get_file_command_count() + 1); // The second recent file, old.pptx.
        press(&ui, &[], if rtl { Key::LeftArrow } else { Key::RightArrow });
        press(&ui, &[], Key::Return);
        assert_eq!(kept(&data), ["*old.pptx", "now.pptx", "قديم.pptx"]);
        press(&ui, &[], Key::Escape);

        // Another window added a file; the command field finds it. It is
        // gone, so the window asks about it.
        Store::at(&data).opened(&path("خطة.pptx")).unwrap();
        ui.invoke_open_palette();
        press(&ui, &[], "خطة");
        press(&ui, &[], Key::Return);
        let recent = ui.global::<RecentFiles>();
        for _ in 0..100 {
            if !recent.get_missing().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(60));
        }
        assert_eq!(recent.get_missing(), "خطة.pptx");
        // The question keeps the keyboard, and other commands wait.
        press(&ui, &[Key::Control], "s");
        press(&ui, &[], Key::Escape);
        assert_eq!(recent.get_missing(), "");
        assert_eq!(kept(&data).len(), 4);

        click(&ui, file);
        press(&ui, &[], Key::End);
        press(&ui, &[], Key::Return);
        // The pinned one stays.
        assert_eq!(kept(&data), ["*old.pptx"]);
        press(&ui, &[], Key::Escape);
        assert!(!ui.get_dirty() && ui.get_error().is_empty());
        ui.hide().unwrap();
    }
}

#[test]
fn a_place_that_cannot_be_written_is_explained_in_both_languages() {
    init_backend();
    let dir = tempfile::tempdir().unwrap();
    forget_temporary(&dir);
    let ui = editor(blank(), None).unwrap();
    ui.show().unwrap();
    launch::remember_files(&ui, None, Some(dir.path().join("data")));
    // A folder has the name that was chosen.
    let taken = dir.path().join("taken.pptx");
    std::fs::create_dir(&taken).unwrap();
    let place = Rc::new(RefCell::new(taken));
    let next = place.clone();
    files::stand_in_save(move |_| Answer::Files(vec![next.borrow().clone()]));
    let refused = |rtl: bool, words: &str| {
        ui.set_ui_rtl(rtl);
        ui.set_error("".into());
        ui.invoke_focus_canvas();
        press(&ui, &[], Key::F12);
        assert!(ui.get_error().contains(words), "{}", ui.get_error());
        assert!(ui.get_document_path().is_empty());
    };
    refused(false, "close it first");
    refused(true, "فأغلقه أولًا");
    // A name that is no text is not taken for Cancel.
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let name = std::ffi::OsString::from_vec(b"\xff.pptx".to_vec());
        *place.borrow_mut() = dir.path().join(name);
        refused(false, "Could not save there");
    }
}

#[test]
fn the_system_is_asked_only_after_the_list_of_losses() {
    init_backend();
    let dir = tempfile::tempdir().unwrap();
    forget_temporary(&dir);
    // Conversion to PowerPoint can lose OpenDocument package content.
    let deck = shara2e7_core::open(include_bytes!("../../docs/arabic.odp")).unwrap();
    let (session, _) = shara2e7_slint::import_deck(&deck).unwrap();
    let ui = editor(session, None).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    launch::remember_files(&ui, None, Some(dir.path().join("data")));
    let path = dir.path().join("new.pptx");
    let asked = Rc::new(Cell::new(0));
    let (count, answer) = (asked.clone(), path.clone());
    files::stand_in_save(move |_| {
        count.set(count.get() + 1);
        Answer::Files(vec![answer.clone()])
    });
    for (done, export) in [(0, true), (1, false)] {
        let _ = std::fs::remove_file(&path);
        click(&ui, "File");
        let entry = if export {
            "Export a .pptx copy"
        } else {
            "Save as"
        };
        choose(&ui, entry);
        assert!(ui.get_losing().contains("Other content"), "{entry}");
        assert_eq!(asked.get(), done, "{entry}");
        // Leaving the list writes nothing.
        press(&ui, &[], Key::Escape);
        assert!(ui.get_losing().is_empty() && asked.get() == done && !path.exists());
        // "Save a copy" has the keyboard.
        click(&ui, "File");
        choose(&ui, entry);
        press(&ui, &[], Key::Return);
        assert_eq!(asked.get(), done + 1, "{entry}");
        assert!(ui.get_losing().is_empty() && path.is_file(), "{entry}");
    }
    assert_eq!(ui.get_document_name(), "new.pptx");
}

#[test]
fn a_loss_that_came_while_the_system_asked_is_named() {
    init_backend();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.pptx");
    let ui = editor(blank(), None).unwrap();
    ui.show().unwrap();
    let lost = Rc::new(RefCell::new(""));
    let now = lost.clone();
    ui.on_save_losses(move |_| (*now.borrow()).into());
    ui.on_ask_place(|_| true);
    press(&ui, &[], Key::F12);
    *lost.borrow_mut() = "a video";
    ui.invoke_place_chosen(path.to_string_lossy().as_ref().into(), false);
    assert_eq!(ui.get_losing(), "a video");
    assert!(!path.exists());
    // Agreed to, and the system asks once more.
    press(&ui, &[], Key::Return);
    ui.invoke_place_chosen(path.to_string_lossy().as_ref().into(), false);
    assert!(ui.get_losing().is_empty() && path.is_file());
}

#[test]
fn save_before_closing_waits_for_the_place_and_the_file() {
    init_backend();
    let dir = tempfile::tempdir().unwrap();
    let place = |name: &str| SharedString::from(dir.path().join(name).to_string_lossy().as_ref());
    let window = || {
        let ui = editor(blank(), None).unwrap();
        ui.show().unwrap();
        ui.invoke_action(Command::TextBox);
        ui
    };
    let close = |ui: &EditorWindow| {
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        assert!(ui.get_confirm_close());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
        press(ui, &[], Key::Return);
    };
    let ui = window();
    ui.on_ask_place(|_| true);
    // No place, and a place that does not work: the window stays, with everything in it.
    for name in ["".into(), place("no folder/new.pptx")] {
        close(&ui);
        assert!(ui.get_closing() && ui.window().is_visible());
        ui.invoke_place_chosen(name, false);
        assert!(ui.window().is_visible() && ui.get_dirty() && !ui.get_closing());
    }
    assert!(!ui.get_error().is_empty(), "it says what went wrong");
    // Saving later closes nothing.
    press(&ui, &[], Key::F12);
    ui.invoke_place_chosen(place("later.pptx"), false);
    assert!(ui.window().is_visible() && !ui.get_dirty());

    let ui = window();
    ui.on_ask_place(|_| true);
    close(&ui);
    ui.invoke_place_chosen(place("new.pptx"), false);
    assert!(!ui.window().is_visible() && !ui.get_dirty());
    assert!(dir.path().join("new.pptx").is_file());

    // What the file loses is named first. Without a window of the system the path is typed.
    let ui = window();
    ui.on_ask_place(|_| false);
    ui.on_save_losses(|_| "a video".into());
    close(&ui);
    assert_eq!(ui.get_losing(), "a video");
    press(&ui, &[], Key::Escape);
    assert!(ui.window().is_visible() && ui.get_dirty() && !ui.get_closing());
    close(&ui);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    press(&ui, &[], Key::Return);
    assert!(ui.get_writing() && ui.get_closing());
    let text = Key::Return.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressRepeated { text });
    assert!(ui.get_writing(), "a key that is held down accepts no path");
    for letter in place("typed.pptx").chars() {
        press(&ui, &[], letter.to_string());
    }
    press(&ui, &[], Key::Return);
    assert!(!ui.window().is_visible(), "{}", ui.get_error());
    assert!(dir.path().join("typed.pptx").is_file());
}

#[test]
fn turn_presentation_by_keyboard_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    for ar in [false, true] {
        let (ui, _) = shown(editor(blank(), None).unwrap(), true);
        ui.set_ui_rtl(ar);
        let label = if ar {
            "تحويل العرض من اليمين إلى اليسار"
        } else {
            "Turn presentation right to left (RTL)"
        };
        click(&ui, if ar { "ملف" } else { "File" });
        let _ = entry(&ui, label);
        press(&ui, &[], Key::Escape);
        ui.invoke_focus_canvas();
        press(&ui, &[Key::Control], "k");
        press(&ui, &[], label);
        press(&ui, &[], Key::Return);
        let notice = if ar {
            "عدد الشرائح التي حُوّلت من اليمين إلى اليسار: 1"
        } else {
            "Slides turned right to left: 1"
        };
        assert_eq!(ui.get_direction_notice(), notice);
        assert!(
            ElementHandle::find_by_accessible_label(&ui, notice)
                .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
        );
        assert!(ui.get_dirty());
        ui.invoke_action(Command::Undo);
        assert!(!ui.get_dirty());
        ui.invoke_action(Command::Redo);
        assert!(ui.get_dirty());
        ui.invoke_palette_run(216);
        assert!(ui.get_direction_notice().contains(if ar {
            "من اليسار إلى اليمين"
        } else {
            "left to right"
        }));
        ui.hide().unwrap();
    }
}
