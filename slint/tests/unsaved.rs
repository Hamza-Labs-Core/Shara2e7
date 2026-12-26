// SPDX-License-Identifier: MPL-2.0
//! The question about unsaved changes as the user meets it: with a pointer that is too
//! fast, long names, another language while it is open, and a save that fails.
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use i_slint_core::input::{InternalKeyEvent, KeyEventType};
use maktab_kit::{
    files::{self, Answer},
    session::Unsaved,
};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{
    Command, EditorWindow, Geometry, PrintState, TextFormat, editor,
    leaving::{is_closing, unsaved},
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::Duration,
};

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}

fn text(path: &Path) -> SharedString {
    path.to_string_lossy().as_ref().into()
}

/// A window on a file of this name, with a change that is not saved.
fn changed(name: &str) -> (tempfile::TempDir, EditorWindow) {
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let dir = tempfile::tempdir().unwrap();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    assert!(ui.invoke_save_to(text(&dir.path().join(name)), false));
    assert_eq!(ui.get_document_name(), name);
    ui.invoke_action(Command::TextBox);
    ui.invoke_focus_canvas();
    wait(1);
    assert!(ui.get_dirty());
    (dir, ui)
}

fn close(ui: &EditorWindow) {
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(ui.get_unsaved_open() && ui.window().is_visible());
}

fn press(ui: &EditorWindow, key: Key) {
    let text = SharedString::from(key);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    wait(1);
}

/// The middle of an answer. The toolbar has a Save too, which is an icon.
fn answer(ui: &EditorWindow, label: &str) -> LogicalPosition {
    let button = ElementHandle::find_by_accessible_label(ui, label)
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .last()
        .unwrap_or_else(|| panic!("no answer {label:?}"));
    let (at, size) = (button.absolute_position(), button.size());
    LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.)
}

fn click(ui: &EditorWindow, position: LogicalPosition) {
    let button = PointerEventButton::Left;
    ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    wait(1);
}

/// The box with this title, if it shows.
fn question(ui: &EditorWindow, title: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, title)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Groupbox))
}

#[test]
fn a_double_click_on_close_answers_nothing() {
    let (_dir, ui) = changed("plan.pptx");
    for place in ["Save", "Keep editing", "Discard changes", ""] {
        close(&ui);
        // The second click lands on whatever came up under the pointer.
        let place = if place.is_empty() {
            LogicalPosition::new(4., 820.)
        } else {
            answer(&ui, place)
        };
        click(&ui, place);
        assert!(ui.get_unsaved_open() && ui.window().is_visible());
        press(&ui, Key::Escape);
        assert!(!ui.get_unsaved_open() && ui.get_dirty());
        assert!(ui.get_canvas_has_focus());
    }
    close(&ui);
    wait(600);
    click(&ui, answer(&ui, "Discard changes"));
    assert!(!ui.window().is_visible());
}

/// Asked to close once more, the window does not take that for an answer.
#[test]
fn closing_again_answers_nothing() {
    let (_dir, ui) = changed("plan.pptx");
    for _ in 0..3 {
        close(&ui);
        wait(1500);
        assert!(ui.get_unsaved_open() && ui.get_dirty() && !ui.get_closing());
    }
    press(&ui, Key::Escape);
    assert!(!ui.get_unsaved_open() && ui.get_dirty() && ui.window().is_visible());

    // The same for the question about a print job.
    let state = ui.global::<PrintState>();
    let stops = Rc::new(Cell::new(0));
    let seen = stops.clone();
    state.on_stop(move || seen.set(seen.get() + 1));
    state.set_open(true);
    state.set_printing(true);
    for _ in 0..3 {
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        wait(1500);
        assert!(state.get_asking() && state.get_printing() && state.get_open());
        assert!(ui.window().is_visible() && !ui.get_unsaved_open());
    }
    assert_eq!(stops.get(), 0);
}

/// A saved presentation with its text box selected.
fn saved() -> (tempfile::TempDir, EditorWindow) {
    let (dir, ui) = changed("plan.pptx");
    ui.invoke_text_changed("Plan".into());
    ui.invoke_quick_save(false);
    wait(1);
    assert_eq!(ui.get_save_warning(), "");
    ui.invoke_focus_canvas();
    wait(1);
    assert!(!ui.get_dirty());
    (dir, ui)
}

/// Whether the question says that it counts what was not applied yet.
fn says_applied(ui: &EditorWindow) -> bool {
    let words = "This includes what you entered or chose but had not applied yet.";
    ElementHandle::find_by_accessible_label(ui, words).any(|e| e.size().height > 0.)
}

/// Click a field and write in it, over what is there.
fn write(ui: &EditorWindow, field: &str, value: &str) {
    let field = ElementHandle::find_by_accessible_label(ui, field)
        .find(|e| e.size().width > 0.)
        .unwrap_or_else(|| panic!("no field {field:?}"));
    let (at, size) = (field.absolute_position(), field.size());
    click(
        ui,
        LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.),
    );
    if !value.is_empty() {
        let control = SharedString::from(Key::Control);
        let window = ui.window();
        window.dispatch_event(WindowEvent::KeyPressed {
            text: control.clone(),
        });
        for all in [true, false] {
            let text = "a".into();
            window.dispatch_event(match all {
                true => WindowEvent::KeyPressed { text },
                false => WindowEvent::KeyReleased { text },
            });
        }
        window.dispatch_event(WindowEvent::KeyReleased { text: control });
    }
    for letter in value.chars() {
        let text = SharedString::from(letter);
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    wait(1);
}

#[test]
fn a_colour_that_waits_for_its_button_is_asked_about() {
    // Only open.
    let (_dir, ui) = saved();
    ui.invoke_palette_run(79);
    wait(1);
    assert_eq!(ui.get_colouring(), "fill");
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(!ui.get_unsaved_open() && !ui.window().is_visible());

    let (_dir, ui) = saved();
    ui.invoke_palette_run(79);
    wait(1);
    let theme: Vec<_> = ui.global::<TextFormat>().get_theme().iter().collect();
    for _ in 0..6 {
        press(&ui, Key::RightArrow);
    }
    assert!(!ui.get_dirty() && ui.get_selection().fill != theme[5]);
    close(&ui);
    assert!(ui.get_dirty() && ui.get_colouring().is_empty());
    assert_eq!(ui.get_selection().fill, theme[5]);
    assert!(says_applied(&ui));
    // Asked once more, it still says so. Later it is no news any more.
    close(&ui);
    assert!(says_applied(&ui));
    press(&ui, Key::Escape);
    close(&ui);
    assert!(!says_applied(&ui));
    press(&ui, Key::Escape);
    assert!(ui.window().is_visible() && ui.get_canvas_has_focus());

    // One that cannot be used keeps the window, and its dialog says why.
    let (_dir, ui) = saved();
    ui.invoke_palette_run(79);
    wait(1);
    write(&ui, "Color code", "blue");
    for _ in 0..2 {
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        wait(1);
        assert!(!ui.get_unsaved_open() && ui.window().is_visible());
        assert_eq!(ui.get_colouring(), "fill");
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Type a color such as #1D4ED8.")
                .next()
                .is_some()
        );
    }
    press(&ui, Key::Escape);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(!ui.window().is_visible());
}

#[test]
fn a_font_size_that_waits_for_enter_is_asked_about() {
    // The field is in the second row of the toolbar, which More opens.
    let more = |ui: &EditorWindow| {
        ui.set_more_open(true);
        wait(1);
    };
    let (_dir, ui) = saved();
    more(&ui);
    let before = ui.get_selection().size;
    write(&ui, "Font size", "37");
    assert!(!ui.get_dirty() && ui.get_selection().size == before);
    close(&ui);
    assert!(ui.get_dirty() && ui.get_selection().size == 37.);
    assert!(says_applied(&ui));

    // Nothing typed, and one that cannot be used.
    let (_dir, ui) = saved();
    more(&ui);
    write(&ui, "Font size", "900");
    for _ in 0..2 {
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        wait(1);
        assert!(!ui.get_unsaved_open() && ui.window().is_visible());
        assert_eq!(ui.get_error(), "Type a size from 4 to 400.");
    }
    // Leaving the field gives the typed number up, as before.
    ui.invoke_focus_canvas();
    wait(1);
    write(&ui, "Font size", "");
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(!ui.get_unsaved_open() && !ui.window().is_visible());
}

/// Cmd+Q on macOS ends in `ask-to-quit`, from the app menu.
#[test]
fn quitting_asks_like_the_close_button() {
    let (_dir, ui) = changed("plan.pptx");
    ui.invoke_ask_to_quit();
    wait(1);
    assert!(ui.get_unsaved_open() && ui.window().is_visible());
    press(&ui, Key::Escape);
    assert!(ui.window().is_visible() && ui.get_dirty());
    ui.invoke_ask_to_quit();
    wait(1);
    for key in [Key::Tab, Key::Tab, Key::Return] {
        press(&ui, key);
    }
    assert!(!ui.window().is_visible());
}

/// A saved presentation, with a button for the menu of its text box.
fn with_menu() -> (tempfile::TempDir, EditorWindow) {
    let (dir, ui) = changed("plan.pptx");
    // The button of the menu is the last of the text in the inspector. In a
    // lower window it is scrolled out of sight, where the test cannot find it.
    ui.window().set_size(LogicalSize::new(1360., 900.));
    ui.set_inspector_open(true);
    ui.invoke_quick_save(false);
    wait(1);
    assert_eq!(ui.get_save_warning(), "");
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    assert!(ui.get_selection().boxed);
    (dir, ui)
}

/// Whether that menu is open.
fn menu(ui: &EditorWindow) -> bool {
    ElementHandle::find_by_accessible_label(ui, "Top margin (cm)").any(|e| e.size().width > 0.)
}

/// Open the menu and type the top margin in it.
fn type_in(ui: &EditorWindow, value: &str) {
    ElementHandle::find_by_accessible_label(ui, "Text box settings")
        .find(|e| e.size().width > 0.)
        .expect("the button of the menu")
        .invoke_accessible_default_action();
    wait(1);
    assert!(menu(ui));
    press(ui, Key::Tab);
    for c in value.chars() {
        let text = SharedString::from(c);
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    wait(1);
}

/// The window can close while a menu is open, with Alt+F4 or from the taskbar.
#[test]
fn a_value_typed_in_an_open_menu_counts_before_the_window_closes() {
    let (_dir, ui) = with_menu();
    type_in(&ui, "1");
    assert!(!ui.get_dirty(), "the value still waits in the menu");
    close(&ui);
    assert_eq!(ui.get_selection().margin_top, "1");
    assert!(!menu(&ui), "nothing stays over the question");
    assert!(says_applied(&ui));
    press(&ui, Key::Escape);
    assert!(!ui.get_unsaved_open() && ui.get_dirty());
    // A value that cannot be used holds the window, and says why.
    type_in(&ui, "far");
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(!ui.get_unsaved_open() && ui.window().is_visible());
    assert_eq!(ui.get_error(), "Type centimeters from 0 to 55.88.");
    assert_eq!(ui.get_selection().margin_top, "1");
    // It stays in its menu until the person gives it up.
    assert!(menu(&ui));
    press(&ui, Key::Escape);
    assert!(!menu(&ui));
    close(&ui);
    press(&ui, Key::Escape);
    // An emptied field changes nothing, and holds nothing up.
    type_in(&ui, "2");
    press(&ui, Key::Backspace);
    close(&ui);
    assert_eq!(ui.get_selection().margin_top, "1");
    press(&ui, Key::Escape);
    // The value that is there already, typed once more, is nothing new.
    type_in(&ui, "1");
    close(&ui);
    assert!(!says_applied(&ui));
}

/// A number in the inspector counts without its Enter, and the question says so.
#[test]
fn a_number_typed_in_the_inspector_is_mentioned() {
    let (_dir, ui) = saved();
    let before = ui.get_selection().left;
    ui.invoke_draft(Geometry::Left, "3".into());
    close(&ui);
    assert!(ui.get_dirty() && ui.get_selection().left != before);
    assert!(says_applied(&ui));
    press(&ui, Key::Escape);
    close(&ui);
    assert!(!says_applied(&ui), "it is no news any more");
}

/// What the end of the session hears: whether something is unsaved, and whether the window
/// is on its way to close. The copy comes first, as there.
fn heard(ui: &EditorWindow) -> (Unsaved, bool) {
    ui.invoke_keep_now(3_000);
    (unsaved(ui), is_closing(ui))
}

const CHANGES: Unsaved = Unsaved::of(true, false);
const BOTH: Unsaved = Unsaved::of(true, true);

/// tests/session_end of the app has the messages of the system for some of these.
#[test]
fn the_end_of_the_session_hears_what_is_unsaved() {
    let (_dir, ui) = saved();
    assert_eq!(heard(&ui), (Unsaved::NOTHING, false));
    // A size that cannot be used counts, and one that is taken back does not.
    let format = ui.global::<TextFormat>();
    format.set_waiting_size("900".into());
    assert_eq!(heard(&ui), (CHANGES, false));
    assert!(!ui.get_dirty());
    format.set_waiting_size("".into());
    assert_eq!(heard(&ui), (Unsaved::NOTHING, false));
    // A job on its way to the printer.
    ui.global::<PrintState>().set_open(true);
    ui.global::<PrintState>().set_printing(true);
    assert_eq!(heard(&ui), (Unsaved::of(false, true), true));
    ui.global::<PrintState>().set_printing(false);
    ui.global::<PrintState>().set_open(false);
    // What the copy brought into the presentation is news in the question after it.
    ui.invoke_draft(Geometry::Left, "3".into());
    assert_eq!(heard(&ui), (CHANGES, false));
    close(&ui);
    assert!(says_applied(&ui));
    assert_eq!(heard(&ui), (CHANGES, true));
    press(&ui, Key::Escape);
    assert_eq!(heard(&ui), (CHANGES, false));
    close(&ui);
    assert!(!says_applied(&ui));
    press(&ui, Key::Escape);
    // The question is over once the window agreed to an update.
    ui.set_update_installing(true);
    assert_eq!(heard(&ui), (Unsaved::NOTHING, false));
    ui.set_update_installing(false);
}

/// The copy comes before the request to close, and looks at the open menu too. What it cannot use
/// is still there for the request, with the reason.
#[test]
fn a_menu_value_is_still_there_after_the_copy_for_the_shutdown() {
    let (_dir, ui) = with_menu();
    type_in(&ui, "far");
    for _ in 0..2 {
        assert_eq!(heard(&ui), (CHANGES, false));
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        wait(1);
        assert!(ui.window().is_visible() && !ui.get_unsaved_open());
        assert_eq!(ui.get_error(), "Type centimeters from 0 to 55.88.");
        assert!(menu(&ui) && !ui.get_dirty());
    }
    press(&ui, Key::Escape);
    assert_eq!(heard(&ui), (Unsaved::NOTHING, false));
    // One that can be used is in the question.
    type_in(&ui, "1");
    assert_eq!(heard(&ui), (CHANGES, false));
    close(&ui);
    assert_eq!(ui.get_selection().margin_top, "1");
    assert!(says_applied(&ui) && !menu(&ui));
}

/// The same for a number in the inspector and for a size of text.
#[test]
fn a_refused_number_is_still_there_after_the_copy_for_the_shutdown() {
    let (_dir, ui) = saved();
    let before = ui.get_selection().left;
    ui.invoke_draft(Geometry::Left, "12x".into());
    for _ in 0..3 {
        assert_eq!(heard(&ui), (CHANGES, false));
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        wait(1);
        assert!(ui.window().is_visible() && !ui.get_unsaved_open());
        assert!(!ui.get_error().is_empty() && ui.get_pending_edit());
    }
    // Put right, it is in the question.
    ui.invoke_draft(Geometry::Left, "3".into());
    close(&ui);
    assert!(says_applied(&ui) && ui.get_selection().left != before);
    ui.invoke_discard();

    let (_dir, ui) = saved();
    let format = ui.global::<TextFormat>();
    format.set_waiting_size("900".into());
    for _ in 0..3 {
        assert_eq!(heard(&ui), (CHANGES, false));
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        wait(1);
        assert!(ui.window().is_visible() && !ui.get_unsaved_open());
        assert!(!ui.get_error().is_empty() && format.get_waiting_size() == "900");
    }
}

/// The session goes on, and the person saves. The next question is about later changes only.
#[test]
fn what_was_brought_in_and_saved_is_no_news() {
    let (_dir, ui) = saved();
    ui.invoke_draft(Geometry::Left, "3".into());
    assert_eq!(heard(&ui), (CHANGES, false));
    ui.invoke_quick_save(false);
    wait(1);
    assert!(!ui.get_dirty(), "{}", ui.get_error());
    ui.invoke_action(Command::TextBox);
    close(&ui);
    assert!(!says_applied(&ui));
}

/// The system's window asks where to save, for the answer Save.
#[test]
fn the_end_of_the_session_hears_of_an_open_save_as() {
    let (dir, first) = changed("plan.pptx");
    first.hide().unwrap();
    // One without a file asks for its place.
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    shara2e7_slint::launch::remember_files(&ui, None, Some(dir.path().to_owned()));
    ui.invoke_action(Command::TextBox);
    ui.invoke_focus_canvas();
    wait(1);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (weak, list) = (ui.as_weak(), seen.clone());
    files::stand_in_save(move |_| {
        let heard = heard(&weak.unwrap());
        list.borrow_mut().push(heard);
        Answer::Cancelled
    });
    close(&ui);
    wait(600);
    click(&ui, answer(&ui, "Save"));
    assert_eq!(*seen.borrow(), [(BOTH, true)]);
    // Cancelled, the window stays, with its changes.
    assert!(ui.window().is_visible());
    assert_eq!(heard(&ui), (CHANGES, false));
}

/// The window of the system can answer when the question is open already.
#[test]
fn a_picture_that_comes_late_changes_nothing_behind_the_question() {
    let (dir, ui) = changed("plan.pptx");
    let picture = dir.path().join("late.png");
    image::RgbImage::new(20, 10).save(&picture).unwrap();
    ui.invoke_action(Command::Undo);
    ui.invoke_action(Command::TextBox);
    close(&ui);
    for typed in [false, true] {
        ui.set_error("".into());
        ui.invoke_picture_chosen(text(&picture), false, typed);
        assert!(ui.get_error().contains("picture was not added"));
        assert!(ui.get_unsaved_open() && !ui.get_writing());
    }
    press(&ui, Key::Escape);
    // Only the text box is there to take back.
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_dirty());
    ui.invoke_picture_chosen(text(&picture), false, false);
    assert!(ui.get_dirty(), "{}", ui.get_error());
}

#[test]
fn long_names_and_names_from_right_to_left_fit() {
    let long = "a very long name of a presentation ".repeat(3);
    for name in [
        format!("{long}2026.pptx"),
        format!("{}.pptx", "خطة المبيعات والفروع ".repeat(4).trim()),
        "خطة 2026 (final).pptx".into(),
    ] {
        let (_dir, ui) = changed(&name);
        let short = maktab_kit::names::short(&name);
        assert!(short.ends_with(".pptx"));
        close(&ui);
        let title = format!("Save changes to “\u{2068}{short}\u{2069}” before closing?");
        let shown = question(&ui, &title).unwrap_or_else(|| panic!("no question {title:?}"));
        let (at, size) = (shown.absolute_position(), shown.size());
        assert!(at.x >= 0. && at.x + size.width <= 1360.);
        press(&ui, Key::Escape);
        assert!(ui.get_dirty() && !ui.get_unsaved_open());
    }
}

#[test]
fn the_language_can_change_while_the_question_is_open() {
    let (_dir, ui) = changed("plan.pptx");
    close(&ui);
    ui.set_ui_rtl(true);
    wait(1);
    let title = "أتريد حفظ التغييرات في «\u{2068}plan.pptx\u{2069}» قبل الإغلاق؟";
    assert!(question(&ui, title).is_some());
    // The keyboard is still in the question.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert!(!ui.get_unsaved_open() && ui.get_dirty());
    assert!(ui.window().is_visible() && ui.get_canvas_has_focus());
}

/// The update waits, and the question comes back with the reason.
#[test]
fn an_update_asks_again_after_a_save_that_failed_or_was_cancelled() {
    let (dir, ui) = changed("plan.pptx");
    let answers = Rc::new(RefCell::new(vec![]));
    let given = answers.clone();
    ui.on_update_answer(move |agreed| given.borrow_mut().push(agreed));
    // The system's window asks for a place, now or at once.
    ui.set_can_replace(false);
    ui.on_ask_place(|_| true);
    ui.set_update_asking(true);
    wait(1);
    for place in ["", "no folder/new.pptx"] {
        assert!(ui.get_unsaved_open());
        press(&ui, Key::Return);
        assert!(!ui.get_unsaved_open(), "the system asks now");
        let place = if place.is_empty() {
            "".into()
        } else {
            text(&dir.path().join(place))
        };
        ui.invoke_place_chosen(place, false);
        wait(1);
        assert!(answers.borrow().is_empty() && ui.get_dirty());
    }
    assert!(ui.get_unsaved_open() && !ui.get_error().is_empty());
    let weak = ui.as_weak();
    let place = text(&dir.path().join("new.pptx"));
    ui.on_ask_place(move |_| {
        weak.unwrap().invoke_place_chosen("".into(), false);
        true
    });
    press(&ui, Key::Return);
    assert!(ui.get_unsaved_open(), "also when the answer came at once");
    ui.on_ask_place(|_| true);
    press(&ui, Key::Return);
    ui.invoke_place_chosen(place, false);
    assert_eq!(answers.take(), [true]);
    assert!(!ui.get_dirty());
}

/// A word as an input method shows it before it is finished.
fn compose(ui: &EditorWindow, word: &str) {
    let event = InternalKeyEvent {
        event_type: KeyEventType::UpdateComposition,
        preedit_text: word.into(),
        ..Default::default()
    };
    ui.window().dispatch_event(WindowEvent::internal(event));
    wait(1);
}

/// A text box of a saved presentation is open for writing.
fn writing() -> (tempfile::TempDir, EditorWindow) {
    let (dir, ui) = changed("plan.pptx");
    ui.invoke_text_changed("Plan".into());
    ui.invoke_quick_save(false);
    wait(1);
    assert_eq!(ui.get_save_warning(), "");
    ui.invoke_write_here();
    wait(1);
    press(&ui, Key::End);
    assert!(ui.get_inline_open() && !ui.get_dirty());
    (dir, ui)
}

#[test]
fn a_word_that_is_still_composed_is_asked_about() {
    let (dir, ui) = writing();
    compose(&ui, "\u{6f22}");
    assert!(!ui.get_dirty() && ui.get_body() == "Plan");
    close(&ui);
    assert!(ui.get_dirty() && ui.get_body() == "Plan\u{6f22}");
    press(&ui, Key::Escape);
    assert!(ui.window().is_visible() && ui.get_body() == "Plan\u{6f22}");
    close(&ui);
    press(&ui, Key::Return);
    assert!(!ui.window().is_visible());
    let saved = std::fs::read(dir.path().join("plan.pptx")).unwrap();
    let slide = shara2e7_core::open(&saved).unwrap().slide(0).unwrap();
    let mut texts = slide.paragraphs.iter().map(|p| p.text.as_str());
    assert!(texts.any(|text| text == "Plan\u{6f22}"));
}

#[test]
fn a_text_that_is_only_open_is_not_asked_about() {
    let (_dir, ui) = writing();
    // The input method was called off.
    compose(&ui, "\u{6f22}");
    compose(&ui, "");
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(!ui.get_unsaved_open() && !ui.window().is_visible());
}
