// SPDX-License-Identifier: MPL-2.0
//! Lists in the window: the menu, the keys while people write, and a
//! clipboard that belongs to the test.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{
    Copied, DeckSession, ElementKind, Mark, SlideAspect, TextParagraph, numbers,
};
use shara2e7_slint::{
    Command, EditorWindow, ListFormat, ParagraphFormat,
    clipboard::{Clipboard, Pasted},
    editor_with_clipboard,
};
use slint::{
    ComponentHandle, LogicalSize, SharedString,
    platform::{Key, WindowEvent},
};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Default)]
struct Memory(Rc<RefCell<Option<Copied>>>);
impl Clipboard for Memory {
    fn read(&mut self) -> anyhow::Result<Pasted> {
        Ok(Pasted::Nothing)
    }
    fn write(&mut self, copied: &Copied) -> anyhow::Result<()> {
        *self.0.borrow_mut() = Some(copied.clone());
        Ok(())
    }
    fn html(&mut self) -> anyhow::Result<Option<String>> {
        Ok(self.0.borrow().as_ref().map(|copied| copied.html.clone()))
    }
    fn text(&mut self) -> anyhow::Result<Option<String>> {
        Ok(self.0.borrow().as_ref().map(|copied| copied.text.clone()))
    }
}

fn settle() {
    mock_elapsed_time(std::time::Duration::from_millis(1));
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
    settle();
}

fn write(ui: &EditorWindow, text: &str) {
    for c in text.chars() {
        let key = if c == '\n' {
            Key::Return.into()
        } else {
            c.into()
        };
        press(ui, &[key]);
    }
}

fn control(ui: &EditorWindow, key: &str) {
    press(ui, &[Key::Control.into(), key.into()]);
}

fn click(ui: &EditorWindow, label: &str) {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.size().width > 0.)
        .unwrap_or_else(|| panic!("no {label}"))
        .invoke_accessible_default_action();
    settle();
}

fn window(clipboard: &Memory, text: &str) -> EditorWindow {
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor_with_clipboard(deck, None, Box::new(clipboard.clone())).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1440., 1400.));
    ui.show().unwrap();
    ui.set_more_open(true);
    ui.set_inspector_open(true);
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed(text.into());
    settle();
    ui
}

/// The lines of the first object as another app would open them.
fn saved(ui: &EditorWindow) -> Vec<TextParagraph> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lists.pptx");
    assert!(ui.invoke_save_to(path.to_str().unwrap().into(), true));
    let deck = shara2e7_core::open(&std::fs::read(&path).unwrap()).unwrap();
    let (deck, _) = DeckSession::import(&deck, |_| panic!("a slide became a picture")).unwrap();
    match &deck.slides()[0].elements.last().unwrap().kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs.clone(),
        other => panic!("{other:?}"),
    }
}

/// Lines as "1.One", with a sign or a number, and a dash for each level.
fn seen(ui: &EditorWindow) -> Vec<String> {
    let lines = saved(ui);
    let numbers = numbers(&lines);
    let line = |(line, number): (&TextParagraph, Option<u32>)| {
        let deep = "-".repeat(usize::from(line.list.level()));
        let mark = match (line.list.mark(), number) {
            (Mark::Number(..), Some(number)) => format!("{number}."),
            (Mark::Number(..), None) => "#".into(),
            (Mark::Sign(c), _) => c.into(),
            (Mark::Other, _) => "?".into(),
            (Mark::None, _) => String::new(),
        };
        format!("{deep}{mark}{}", line.plain_text())
    };
    lines.iter().zip(numbers).map(line).collect()
}

/// Write on the slide, with the caret at the end of the text.
fn at_end(ui: &EditorWindow) {
    ui.invoke_write_here();
    settle();
    press(ui, &[Key::RightArrow.into()]);
    press(ui, &[Key::End.into()]);
}

#[test]
fn the_menu_gives_and_takes_a_list() {
    let ui = window(&Memory::default(), "One\nTwo\nThree");
    click(&ui, "List styles");
    click(&ui, "1. 2. 3.");
    assert_eq!(seen(&ui), ["1.One", "2.Two", "3.Three"]);
    let s = ui.get_selection();
    assert!(s.numbered && !s.bullet && s.list == "number:arabicPeriod");
    // Other kinds, with the same command for all of the text.
    click(&ui, "List styles");
    click(&ui, "Check mark");
    assert_eq!(seen(&ui), ["✓One", "✓Two", "✓Three"]);
    assert!(ui.get_selection().bullet);
    click(&ui, "List styles");
    click(&ui, "No list");
    assert_eq!(seen(&ui), ["One", "Two", "Three"]);
    // The button beside it does what it did.
    click(&ui, "Bulleted list");
    assert_eq!(seen(&ui), ["•One", "•Two", "•Three"]);
    ui.invoke_action(Command::Undo);
    assert_eq!(seen(&ui), ["One", "Two", "Three"]);
    // From the command field too.
    ui.invoke_palette_run(120);
    ui.invoke_palette_run(121);
    settle();
    assert_eq!(seen(&ui), ["-1.One", "-2.Two", "-3.Three"]);
    ui.invoke_palette_run(122);
    assert_eq!(seen(&ui)[0], "1.One");
}

/// Open the menu and type a digit where the list starts. Gives what is there now. A number
/// that the list has already does not wait, so each call takes another digit. Tab selects the
/// number, which the digit replaces. On a Mac Slint does not select it, and the digit is added.
fn type_start(ui: &EditorWindow, digit: &str) -> String {
    let format = ui.global::<ParagraphFormat>();
    click(ui, "List styles");
    for _ in 0..40 {
        press(ui, &[Key::Tab.into()]);
        write(ui, digit);
        if format.get_waiting_kind() == "start" {
            return format.get_waiting().into();
        }
    }
    panic!("the field is not reached");
}

#[test]
fn a_start_that_is_typed_counts_when_the_menu_or_the_window_closes() {
    let ui = window(&Memory::default(), "One\nTwo");
    ui.global::<ListFormat>()
        .invoke_apply("number:arabicPeriod".into());
    settle();
    // Escape leaves the menu without it.
    type_start(&ui, "4");
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(seen(&ui), ["1.One", "2.Two"]);
    // The window closes over the open menu.
    let start: u32 = type_start(&ui, "5").parse().unwrap();
    assert!(start > 1);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    settle();
    assert!(ui.get_unsaved_open() && ui.window().is_visible());
    press(&ui, &[Key::Escape.into()]);
    let one = format!("{start}.One");
    assert_eq!(seen(&ui)[0], one);
    // One that is none holds the window each time, and says why.
    type_start(&ui, "6");
    write(&ui, "x");
    for _ in 0..2 {
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        settle();
        assert!(!ui.get_unsaved_open() && ui.window().is_visible());
        assert_eq!(ui.get_error(), "Type a number from 1 to 32767.");
        assert_eq!(seen(&ui)[0], one);
    }
    // The number that the list has, typed once more, waits for nothing.
    let format = ui.global::<ParagraphFormat>();
    for key in [Key::Backspace, Key::Delete] {
        for _ in 0..8 {
            press(&ui, &[key.into()]);
        }
    }
    write(&ui, &start.to_string());
    assert_eq!(format.get_waiting(), start.to_string());
    assert_eq!(format.get_waiting_kind(), "");
}

#[test]
fn a_list_starts_at_a_number() {
    let ui = window(&Memory::default(), "One\nTwo");
    let lists = ui.global::<ListFormat>();
    lists.invoke_apply("number:arabicPeriod".into());
    assert!(lists.invoke_begin("٧".into()));
    assert_eq!(seen(&ui), ["7.One", "8.Two"]);
    settle();
    assert_eq!(ui.get_selection().list_number, 7);
    for wrong in ["", "0", "-1", "x", "40000", "1.5"] {
        assert!(!lists.invoke_begin(wrong.into()), "{wrong}");
    }
    assert_eq!(seen(&ui), ["7.One", "8.Two"]);
}

#[test]
fn enter_goes_on_and_ends_a_list() {
    let ui = window(&Memory::default(), "One");
    ui.invoke_palette_run(120);
    at_end(&ui);
    write(&ui, "\nTwo\n");
    assert_eq!(seen(&ui), ["1.One", "2.Two", "#"]);
    // Enter without text, and the caret stays for what comes next.
    write(&ui, "\n");
    assert_eq!(seen(&ui), ["1.One", "2.Two", ""]);
    write(&ui, "After");
    assert_eq!(seen(&ui), ["1.One", "2.Two", "After"]);
    assert!(ui.get_inline_open());
}

#[test]
fn the_caret_stays_when_numbers_grow() {
    let lines: Vec<String> = (1..=9).map(|n| format!("Item {n}")).collect();
    let ui = window(&Memory::default(), &lines.join("\n"));
    ui.invoke_palette_run(120);
    at_end(&ui);
    // The tenth number is longer, and with one item less it is short again.
    write(&ui, "\nTen");
    assert_eq!(seen(&ui)[9], "10.Ten");
    press(&ui, &[Key::LeftArrow.into()]);
    write(&ui, "x");
    assert_eq!(seen(&ui)[9], "10.Texn");
    for _ in 0..3 {
        press(&ui, &[Key::Backspace.into()]);
    }
    assert_eq!(seen(&ui)[9], "10.n");
    // Two lines become one, and what is typed goes between them.
    press(&ui, &[Key::Backspace.into()]);
    write(&ui, "+");
    assert_eq!(seen(&ui)[8..], ["9.Item 9+n"]);
}

#[test]
fn tab_changes_the_level_and_is_no_trap() {
    let ui = window(&Memory::default(), "One\nTwo");
    let tab = || press(&ui, &[Key::Tab.into()]);
    let back = || press(&ui, &[Key::Shift.into(), Key::Backtab.into()]);
    ui.invoke_palette_run(120);
    at_end(&ui);
    press(&ui, &[Key::Home.into()]);
    tab();
    assert_eq!(seen(&ui), ["1.One", "-1.Two"]);
    back();
    assert_eq!(seen(&ui), ["1.One", "2.Two"]);
    assert!(ui.get_inline_open());
    // At the last level the key leads out of the text, as it does everywhere
    // else in it.
    for _ in 0..8 {
        tab();
    }
    assert_eq!(seen(&ui)[1], "--------1.Two");
    let writes = |ui: &EditorWindow| {
        let was = seen(ui);
        write(ui, "z");
        let now = seen(ui);
        if was != now {
            ui.invoke_action(Command::Undo);
            settle();
        }
        was != now
    };
    assert!(writes(&ui));
    at_end(&ui);
    press(&ui, &[Key::Home.into()]);
    tab();
    assert_eq!(seen(&ui)[1], "--------1.Two");
    assert!(!writes(&ui), "Tab leads out");
    // In the middle of a line nothing changes either.
    at_end(&ui);
    tab();
    assert_eq!(seen(&ui)[1], "--------1.Two");
    assert!(!writes(&ui), "Tab leads out");
}

/// Who comes to a text with Tab goes on with it. After a click it is a key of
/// the text.
#[test]
fn tab_before_a_click_is_forgotten() {
    let ui = window(&Memory::default(), "Other");
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed("One".into());
    ui.invoke_palette_run(120);
    settle();
    // To the other object, and with Tab back to this one.
    press(&ui, &[Key::Shift.into(), Key::Backtab.into()]);
    press(&ui, &[Key::Tab.into()]);
    assert!(ui.get_selection().active);
    ui.invoke_write_here();
    settle();
    press(&ui, &[Key::Tab.into()]);
    assert_eq!(seen(&ui), ["-1.One"]);
}

/// Tab goes through all the fields, the text among them, and changes nothing.
#[test]
fn tab_passes_by_a_list() {
    let ui = window(&Memory::default(), "One");
    ui.invoke_palette_run(120);
    at_end(&ui);
    for _ in 0..80 {
        press(&ui, &[Key::Tab.into()]);
    }
    assert_eq!(seen(&ui), ["1.One"]);
}

#[test]
fn a_line_that_is_no_item_keeps_its_tab() {
    let ui = window(&Memory::default(), "One\nTwo");
    at_end(&ui);
    press(&ui, &[Key::Home.into()]);
    press(&ui, &[Key::Tab.into()]);
    assert_eq!(seen(&ui), ["One", "Two"]);
}

#[test]
fn arrows_change_the_level_the_way_the_text_goes() {
    if cfg!(target_os = "macos") {
        return;
    }
    let ui = window(&Memory::default(), "One");
    ui.invoke_palette_run(120);
    at_end(&ui);
    let with = |key: Key| press(&ui, &[Key::Alt.into(), Key::Shift.into(), key.into()]);
    with(Key::RightArrow);
    assert_eq!(seen(&ui), ["-1.One"]);
    ui.invoke_action(Command::Rtl);
    settle();
    with(Key::LeftArrow);
    assert_eq!(seen(&ui), ["--1.One"]);
    with(Key::RightArrow);
    assert_eq!(seen(&ui), ["-1.One"]);
}

#[test]
fn lists_go_through_the_clipboard() {
    let clipboard = Memory::default();
    let ui = window(&clipboard, "One\nTwo\nThree");
    ui.invoke_palette_run(120);
    ui.invoke_write_here();
    settle();
    control(&ui, "a");
    control(&ui, "x");
    let copied = clipboard.0.borrow().clone().expect("a list is copied");
    assert_eq!(copied.text, "1. One\n2. Two\n3. Three");
    assert!(copied.html.starts_with("<ol "), "{}", copied.html);
    assert_eq!(seen(&ui).len(), 1);
    control(&ui, "v");
    assert_eq!(seen(&ui), ["1.One", "2.Two", "3.Three"]);
    // The caret is behind it.
    write(&ui, "!");
    assert_eq!(seen(&ui)[2], "3.Three!");
    // A list of a page, with a level.
    *clipboard.0.borrow_mut() = Some(Copied {
        html: "<ul><li>A<ol><li>B</li></ol></li></ul>".into(),
        text: "A\nB".into(),
    });
    write(&ui, "\n");
    control(&ui, "v");
    assert_eq!(seen(&ui)[3..], ["•A", "-1.B"]);
}

#[test]
fn a_part_of_one_item_is_only_its_letters() {
    let clipboard = Memory::default();
    let ui = window(&clipboard, "One\nTwo");
    ui.invoke_palette_run(120);
    at_end(&ui);
    press(&ui, &[Key::Shift.into(), Key::LeftArrow.into()]);
    control(&ui, "c");
    assert!(clipboard.0.borrow().is_none());
}

#[test]
fn footer_panel_by_keyboard_and_accessible_names() {
    let ui = window(&Memory::default(), "Body");
    press(&ui, &[Key::Control.into(), Key::Shift.into(), "h".into()]);
    settle();
    click(&ui, "Slide number");
    click(&ui, "Apply to this slide");
    assert_eq!(saved(&ui)[0].plain_text(), "1");
    ui.invoke_action(Command::Undo);
    assert_eq!(saved(&ui)[0].plain_text(), "Body");
    ui.invoke_action(Command::Redo);
    assert_eq!(saved(&ui)[0].plain_text(), "1");
}
