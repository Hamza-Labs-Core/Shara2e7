// SPDX-License-Identifier: MPL-2.0
//! A part of a text gets a look of its own, from the controls and the keys
//! that people use while they write on the slide.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{DeckSession, ElementKind, SlideAspect, TextRun};
use shara2e7_slint::{Command, EditorWindow, Paint, TextFormat, editor};
use slint::{
    Color, ComponentHandle, Global, LogicalSize, Model, SharedString,
    platform::{Key, WindowEvent},
};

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

/// What changed is told to the window, as between two events of the system.
fn settle() {
    mock_elapsed_time(std::time::Duration::from_millis(1));
}

fn write(ui: &EditorWindow, text: &str) {
    for c in text.chars() {
        press(ui, &[c.into()]);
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

fn window(text: &str) -> EditorWindow {
    // A thread has one backend for all its windows.
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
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

/// Write on the slide, with the letters between two places chosen. Places
/// are letters from the start of the text.
fn choose(ui: &EditorWindow, from: usize, count: usize) {
    if !ui.get_inline_open() {
        ui.invoke_write_here();
        settle();
    }
    press(ui, &[Key::Home.into()]);
    for _ in 0..from {
        press(ui, &[Key::RightArrow.into()]);
    }
    for _ in 0..count {
        press(ui, &[Key::Shift.into(), Key::RightArrow.into()]);
    }
}

/// The lines of the first object as another app would open them.
fn saved(ui: &EditorWindow) -> Vec<Vec<TextRun>> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.pptx");
    assert!(ui.invoke_save_to(path.to_str().unwrap().into(), true));
    let deck = shara2e7_core::open(&std::fs::read(&path).unwrap()).unwrap();
    let (deck, _) = DeckSession::import(&deck, |_| panic!("a slide became a picture")).unwrap();
    let slide = &deck.slides()[0];
    let el = slide.elements.last().unwrap();
    match &el.kind {
        ElementKind::Shape { paragraphs, .. } => {
            paragraphs.iter().map(|line| line.runs.clone()).collect()
        }
        ElementKind::Table { rows, .. } => rows[0].cells[0]
            .paragraphs
            .iter()
            .map(|line| line.runs.clone())
            .collect(),
        other => panic!("{other:?}"),
    }
}

/// The letters with a look, as `is` sees it, in brackets.
fn marked(lines: &[Vec<TextRun>], is: impl Fn(&TextRun) -> bool) -> String {
    let lines = lines.iter().map(|runs| {
        let runs = runs.iter().filter(|run| !run.text.is_empty());
        let runs = runs.map(|run| match is(run) {
            true => format!("[{}]", run.text),
            false => run.text.clone(),
        });
        runs.collect::<String>().replace("][", "")
    });
    lines.collect::<Vec<_>>().join("|")
}

#[test]
fn one_word_gets_its_own_look() {
    let ui = window("The ferry leaves");
    let was = ui.get_selection();
    assert!(!was.bold && !was.mixed_bold);
    choose(&ui, 4, 5);
    // From the keyboard, then with the buttons.
    control(&ui, "b");
    for name in ["Italic", "Underline", "Strikethrough", "Superscript"] {
        click(&ui, name);
    }
    ui.invoke_palette_run(91);
    settle();
    assert!(ui.get_inline_open() && !ui.get_canvas_has_focus());
    let now = ui.get_selection();
    assert!(now.bold && now.italic && now.underline && now.strike);
    assert_eq!(now.raised, 1);
    assert_eq!(ui.get_body(), "The FERRY leaves");
    let lines = saved(&ui);
    for is in [
        |run: &TextRun| run.bold,
        |run: &TextRun| run.italic,
        |run: &TextRun| run.underline,
        |run: &TextRun| run.strike,
        |run: &TextRun| run.baseline > 0,
    ] {
        assert_eq!(marked(&lines, is), "The [FERRY] leaves");
    }
    // The buttons of all the text are neither on nor off.
    press(&ui, &[Key::Escape.into()]);
    let all = ui.get_selection();
    assert!(!all.bold && all.mixed_bold && all.mixed_italic && all.mixed_raised);
    let name = "Bold: only some of the selected letters";
    assert!(ElementHandle::find_by_accessible_label(&ui, name).count() > 0);
    // All of it is bold then, and one press later none is.
    click(&ui, "Bold");
    assert!(ui.get_selection().bold && !ui.get_selection().mixed_bold);
    click(&ui, "Bold");
    assert!(!ui.get_selection().bold && !ui.get_selection().mixed_bold);
}

#[test]
fn a_font_a_size_and_colours_for_a_part() {
    let ui = window("The ferry leaves");
    let format = TextFormat::get(&ui);
    choose(&ui, 0, 3);
    let was = ui.get_selection();
    let red = Color::from_rgb_u8(0xe3, 0x74, 0x35);
    for (kind, value) in [
        ("latin", "Harbour Sans"),
        ("size", "31.5"),
        ("highlight", "#FFFF00"),
    ] {
        assert_eq!(format.invoke_apply(kind.into(), value.into()), "");
    }
    ui.invoke_paint(Paint::Ink, red);
    settle();
    let lines = saved(&ui);
    for is in [
        |run: &TextRun| run.font.latin.as_deref() == Some("Harbour Sans"),
        |run: &TextRun| run.font_size == 31.5,
        |run: &TextRun| run.highlight == Some([255, 255, 0, 255]),
        |run: &TextRun| run.color == [0xe3, 0x74, 0x35, 255],
    ] {
        assert_eq!(marked(&lines, is), "[The] ferry leaves");
    }
    // The next letters show their own look, and all of them what is mixed.
    choose(&ui, 5, 2);
    let plain = ui.get_selection();
    assert_eq!((plain.size, plain.ink), (was.size, was.ink));
    assert!(!plain.mixed_size && !plain.mixed_ink && !plain.mixed_latin);
    control(&ui, "a");
    let all = ui.get_selection();
    assert!(all.mixed_size && all.mixed_ink && all.mixed_latin && all.mixed_highlight);
    assert_eq!(all.size, was.size.min(31.5));
}

/// Room between the letters of one word.
#[test]
fn letters_of_a_part_further_apart() {
    let ui = window("The ferry leaves");
    choose(&ui, 4, 5);
    ui.invoke_palette_run(98);
    settle();
    assert_eq!(ui.get_selection().spacing, 600);
    assert!(ui.get_inline_open());
    let wide = |run: &TextRun| run.spacing == 600;
    assert_eq!(marked(&saved(&ui), wide), "The [ferry] leaves");
    control(&ui, "a");
    assert!(ui.get_selection().mixed_spacing);
    ui.invoke_palette_run(212);
    settle();
    let field = ElementHandle::find_by_accessible_label(&ui, "Spacing in points")
        .next()
        .unwrap();
    assert_eq!(field.accessible_value().unwrap(), "—");
    assert!(
        field
            .accessible_description()
            .unwrap()
            .contains("Mixed values")
    );
    write(&ui, "1.35");
    press(&ui, &[Key::Escape.into()]);
    assert!(ui.get_selection().mixed_spacing);
    ui.invoke_palette_run(212);
    settle();
    write(&ui, "۲٫۲۵");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(ui.get_selection().spacing, 225);
    assert!(!ui.get_selection().mixed_spacing);
    ui.invoke_action(Command::Undo);
    assert_eq!(marked(&saved(&ui), wide), "The [ferry] leaves");
}

/// The colour dialog takes the keyboard and gives it back.
#[test]
fn a_dialog_goes_back_to_the_letters() {
    let ui = window("The ferry leaves");
    choose(&ui, 4, 5);
    ui.invoke_palette_run(77);
    settle();
    assert_eq!(ui.get_colouring(), "ink");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(ui.get_colouring(), "");
    assert!(ui.get_inline_open() && !ui.get_canvas_has_focus());
    write(&ui, "boat");
    assert_eq!(ui.get_body(), "The boat leaves");
    // The colour of a shape is not for its letters: that ends the writing.
    ui.invoke_palette_run(79);
    settle();
    assert!(!ui.get_inline_open());
}

/// Without chosen letters, a look is for what is typed next. The caret in
/// another place forgets it, and typing goes on like the letter before.
#[test]
fn a_look_for_what_is_typed_next() {
    let ui = window("ab");
    let bold = |run: &TextRun| run.bold;
    choose(&ui, 1, 0);
    control(&ui, "b");
    assert!(ui.get_selection().bold);
    assert_eq!(marked(&saved(&ui), bold), "ab");
    write(&ui, "xy");
    assert_eq!(marked(&saved(&ui), bold), "a[xy]b");
    control(&ui, "b");
    write(&ui, "z");
    assert_eq!(marked(&saved(&ui), bold), "a[xy]zb");
    press(&ui, &[Key::LeftArrow.into()]);
    assert!(ui.get_selection().bold);
    write(&ui, "w");
    assert_eq!(marked(&saved(&ui), bold), "a[xyw]zb");
    control(&ui, "b");
    press(&ui, &[Key::LeftArrow.into()]);
    press(&ui, &[Key::RightArrow.into()]);
    write(&ui, "v");
    assert_eq!(marked(&saved(&ui), bold), "a[xywv]zb");
    // A new line goes on too.
    press(&ui, &[Key::Return.into()]);
    write(&ui, "u");
    assert_eq!(marked(&saved(&ui), bold), "a[xywv]|[u]zb");
}

/// A change of a part is one step back, and the letters stay chosen.
#[test]
fn one_step_back() {
    let ui = window("The ferry leaves");
    let bold = |run: &TextRun| run.bold;
    choose(&ui, 4, 5);
    control(&ui, "b");
    assert_eq!(marked(&saved(&ui), bold), "The [ferry] leaves");
    control(&ui, "z");
    assert_eq!(marked(&saved(&ui), bold), "The ferry leaves");
    assert_eq!(ui.get_body(), "The ferry leaves");
    control(&ui, "y");
    assert_eq!(marked(&saved(&ui), bold), "The [ferry] leaves");
    control(&ui, "i");
    assert_eq!(marked(&saved(&ui), |run| run.italic), "The [ferry] leaves");
}

/// Arabic words, and numbers beside them, by the keys that go to a side.
#[test]
fn a_part_of_an_arabic_line() {
    let ui = window("ميناء بحر 12");
    ui.invoke_write_here();
    settle();
    press(&ui, &[Key::Home.into()]);
    for _ in 0..5 {
        press(&ui, &[Key::Shift.into(), Key::LeftArrow.into()]);
    }
    control(&ui, "b");
    assert_eq!(marked(&saved(&ui), |run| run.bold), "[ميناء] بحر 12");
    press(&ui, &[Key::End.into()]);
    control(&ui, "i");
    write(&ui, "م");
    let lines = saved(&ui);
    assert_eq!(marked(&lines, |run| run.bold), "[ميناء] بحر 12م");
    assert_eq!(marked(&lines, |run| run.italic), "ميناء بحر 12[م]");
}

/// Alignment and the direction are for the lines of the chosen letters.
#[test]
fn lines_of_a_part() {
    let ui = window("one\ntwo");
    choose(&ui, 0, 1);
    let was = ui.get_selection().alignment;
    control(&ui, "e");
    assert_eq!(ui.get_selection().alignment, 1);
    control(&ui, "a");
    assert_eq!(ui.get_selection().alignment, -1);
    choose(&ui, 0, 0);
    press(&ui, &[Key::Escape.into()]);
    assert_ne!(was, 1);
    assert_eq!(ui.get_selection().alignment, -1);
}

/// In the field of the side pane, for the text of a cell too.
#[test]
fn letters_of_a_cell() {
    let ui = window("");
    ui.invoke_action(Command::Table);
    settle();
    ui.invoke_text_changed("Riders".into());
    // The field tells the letters it has chosen.
    ui.invoke_choose_part(0, 4);
    ui.invoke_action(Command::Bold);
    assert_eq!(marked(&saved(&ui), |run| run.bold), "[Ride]rs");
    ui.invoke_typed("Riding".into(), 6);
    assert_eq!(ui.get_body(), "Riding");
    // Another cell starts anew.
    ui.invoke_step_cell(1, 0);
    ui.invoke_text_changed("Days".into());
    ui.invoke_action(Command::Bold);
    assert!(ui.get_selection().bold && !ui.get_selection().mixed_bold);
}

/// People see the real look while they write: the caret and the chosen
/// letters are on the slide, and not in a plain field above it.
#[test]
fn writing_on_the_slide_itself() {
    let ui = window("The ferry leaves\nat noon");
    assert!(!ui.get_on_slide());
    choose(&ui, 0, 0);
    press(&ui, &[Key::UpArrow.into()]);
    choose(&ui, 4, 5);
    assert_eq!((ui.get_part_from(), ui.get_part_to()), (4, 9));
    assert!(ui.get_written_on_slide());
    let areas = ui.get_chosen_areas();
    assert_eq!(areas.row_count(), 1);
    let small = areas.row_data(0).unwrap();
    ui.invoke_action(Command::Larger);
    settle();
    let large = ui.get_chosen_areas().row_data(0).unwrap();
    assert!(large.w > small.w && large.h > small.h);
    // The caret goes down in the lines as the slide has them, and back.
    press(&ui, &[Key::Home.into()]);
    let top = ui.get_slide_caret();
    assert_eq!(ui.get_chosen_areas().row_count(), 0);
    press(&ui, &[Key::DownArrow.into()]);
    assert_eq!(ui.get_part_to(), 17);
    assert!(ui.get_slide_caret().top > top.top);
    press(&ui, &[Key::Shift.into(), Key::End.into()]);
    assert_eq!((ui.get_part_from(), ui.get_part_to()), (17, 24));
    press(&ui, &[Key::Shift.into(), Key::UpArrow.into()]);
    assert!(ui.get_part_to() < 17 && ui.get_part_from() == 17);
    // What is typed moves it at once.
    press(&ui, &[Key::Home.into()]);
    let was = ui.get_slide_caret();
    write(&ui, "W");
    assert!(ui.get_slide_caret().left > was.left);
    press(&ui, &[Key::Escape.into()]);
    assert!(!ui.get_on_slide() && ui.get_chosen_areas().row_count() == 0);
}

#[test]
fn pasted_lines_of_windows() {
    let ui = window("ab");
    choose(&ui, 1, 0);
    ui.set_body("ax\r\nyb".into());
    ui.invoke_typed("ax\r\nyb".into(), 5);
    settle();
    assert_eq!(ui.get_body(), "ax\nyb");
    assert_eq!((ui.get_part_from(), ui.get_part_to()), (4, 4));
    assert!(ui.get_written_on_slide());
    assert_eq!(marked(&saved(&ui), |_| false), "ax|yb");
    write(&ui, "z");
    assert_eq!(ui.get_body(), "ax\nyzb");
    // The break inside a paragraph of PowerPoint, and that of an old Mac.
    ui.set_body("ax\nyz\u{b}p\rqb".into());
    ui.invoke_typed("ax\nyz\u{b}p\rqb".into(), 9);
    settle();
    assert_eq!(ui.get_body(), "ax\nyz\np\nqb");
    assert!(ui.get_written_on_slide());
    assert_eq!(marked(&saved(&ui), |_| false), "ax|yz|p|qb");
}

/// The view changes and the writing goes on. What takes the keyboard to the
/// slide ends it, and never leaves a plain field on it.
#[test]
fn commands_of_the_view_while_people_write() {
    let ui = window("The ferry leaves");
    choose(&ui, 4, 5);
    for id in [36, 37, 38, 39, 40, 41, 42, 74] {
        ui.invoke_palette_run(id);
        settle();
        settle();
        assert!(ui.get_written_on_slide(), "{id}");
        assert_eq!((ui.get_part_from(), ui.get_part_to()), (4, 9), "{id}");
    }
    ui.invoke_palette_run(49);
    settle();
    settle();
    assert!(!ui.get_inline_open());
}

/// A turned text is written in a plain field, as before.
#[test]
fn a_turned_text_has_a_field() {
    let ui = window("The ferry leaves");
    ui.invoke_angle(30.);
    choose(&ui, 4, 5);
    assert!(ui.get_inline_open() && !ui.get_written_on_slide());
    control(&ui, "b");
    assert_eq!(marked(&saved(&ui), |run| run.bold), "The [ferry] leaves");
}

/// The same in a presentation of PowerPoint, in both directions and with a list
/// of the side pane open.
#[test]
fn writing_on_a_slide_of_a_file() {
    drop(window(""));
    let ar = "أعلى مدّ في Tideline عند 11:50\nومساحة الرصيف 420 m2";
    let en = "High water\nat 11:50";
    let mut wrong = vec![];
    for (file, rtl, text, list) in [
        ("مرافئ.pptx", true, ar, false),
        ("مرافئ.pptx", true, "بحر", true),
        ("مرافئ.pptx", false, en, false),
        ("Tideline.pptx", false, en, false),
        ("", true, ar, false),
    ] {
        let (deck, path) = if file.is_empty() {
            let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
            (deck, None)
        } else {
            let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
            let deck = std::fs::read(docs.join(file)).unwrap();
            let deck = shara2e7_core::open(&deck).unwrap();
            (
                shara2e7_slint::import_deck(&deck).unwrap().0,
                Some(docs.join(file)),
            )
        };
        let ui = editor(deck, path).unwrap();
        ui.set_ui_rtl(rtl);
        ui.window().set_size(LogicalSize::new(1440., 1400.));
        ui.show().unwrap();
        ui.set_inspector_open(true);
        ui.invoke_action(Command::Blank);
        // Another slide ends the writing, but only after this.
        settle();
        ui.invoke_action(Command::TextBox);
        ui.invoke_text_changed(text.into());
        if list {
            ui.invoke_palette_run(83);
        }
        let mut check = |step: &str| {
            let place = (ui.get_part_from(), ui.get_part_to());
            let open = (ui.get_inline_open(), ui.get_writing_in(), ui.get_on_slide());
            if !ui.get_written_on_slide() || open != (true, 1, true) {
                let (locked, error) = (ui.get_read_only(), ui.get_error());
                let can = ui.get_selection().writable;
                wrong.push(format!(
                    "{file} {rtl} {list} {step}: {open:?} {place:?} {locked} {can} {error}"
                ));
            }
        };
        ui.invoke_write_here();
        check("at once");
        settle();
        check("then");
        ui.invoke_action(Command::Bold);
        settle();
        check("bold");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Press, drag, and press twice and three times.
#[test]
fn the_pointer_in_the_text() {
    let ui = window("The ferry leaves\nat noon");
    ui.invoke_write_here();
    settle();
    let at = |place: i32| {
        ui.invoke_choose_part(place, place);
        ui.set_part_from(place);
        ui.set_part_to(place);
        ui.invoke_choose_part(place, place);
        let caret = ui.get_slide_caret();
        (caret.left, caret.top + caret.h / 2.)
    };
    let (word, line, far) = (at(6), at(19), at(12));
    let chosen = |span: shara2e7_slint::Span| (span.from, span.to);
    let to = |(x, y): (f32, f32), how| chosen(ui.invoke_write_at(x, y, how));
    assert_eq!(to(word, 0), (6, 6));
    assert_eq!(to(far, 2), (6, 12));
    assert_eq!(to(word, 0), (4, 9));
    // By words now.
    assert_eq!(to(far, 2), (4, 16));
    assert_eq!(to(word, 0), (0, 16));
    assert_eq!(to(line, 2), (0, 24));
    assert_eq!(to(line, 0), (19, 19));
    // The double click that starts the writing.
    assert_eq!(to(word, 3), (4, 9));
}
