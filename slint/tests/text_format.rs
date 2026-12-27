// SPDX-License-Identifier: MPL-2.0
//! Fonts by name, exact sizes and any colour, from the controls that people
//! use, with the keyboard and by the names a screen reader says.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, EditorWindow, Paint, ScreenPoint, TextFormat, editor};
use slint::{
    Color, ComponentHandle, Global, LogicalSize, Model, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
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

fn find(ui: &EditorWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.size().width > 0.)
        .unwrap_or_else(|| panic!("no {label}"))
}

fn shown(ui: &EditorWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).any(|e| e.size().width > 0.)
}

fn window() -> EditorWindow {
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
    ui.invoke_text_changed("Port ميناء".into());
    ui
}

#[test]
fn each_script_gets_its_own_font() {
    let ui = window();
    let now = match ui.get_selection().latin_font {
        name if name.is_empty() => "Default font".into(),
        name => name,
    };
    find(&ui, &format!("Latin font: {now}")).invoke_accessible_default_action();
    assert_eq!(ui.get_fonts_open(), 1);
    // The search has the keyboard at once.
    let arabic = ui.get_selection().arabic_font;
    write(&ui, "alex");
    let names = TextFormat::get(&ui).invoke_fonts("alex".into(), 0);
    assert_eq!(names.iter().collect::<Vec<_>>(), ["Alexandria"]);
    assert!(shown(&ui, "Alexandria"));
    assert!(shown(&ui, "Use “\u{2068}alex\u{2069}”"));
    press(&ui, &[Key::DownArrow.into()]);
    press(&ui, &[Key::Return.into()]);
    assert_eq!(ui.get_fonts_open(), 0);
    let s = ui.get_selection();
    assert_eq!(s.latin_font, "Alexandria");
    assert_eq!(s.arabic_font, arabic);

    // A name that another one starts with is that name.
    ui.invoke_palette_run(82);
    write(&ui, "Noto Naskh");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(ui.get_selection().latin_font, "Noto Naskh");
    // The very name of a font has no other row, in capitals or not.
    ui.invoke_palette_run(82);
    write(&ui, "alexandria");
    assert!(!shown(&ui, "Use “\u{2068}alexandria\u{2069}”"));
    press(&ui, &[Key::Return.into()]);
    assert_eq!(ui.get_selection().latin_font, "Alexandria");

    // A name that is not on this computer is used as it is typed.
    ui.invoke_palette_run(83);
    assert_eq!(ui.get_fonts_open(), 2);
    write(&ui, "Marsa Nonesuch");
    press(&ui, &[Key::Return.into()]);
    let s = ui.get_selection();
    assert_eq!(s.arabic_font, "Marsa Nonesuch");
    assert_eq!(s.latin_font, "Alexandria");

    // Escape closes the list and changes nothing.
    ui.invoke_palette_run(82);
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(ui.get_fonts_open(), 0);
    assert_eq!(ui.get_selection().latin_font, "Alexandria");
    ui.invoke_action(Command::Undo);
    assert_ne!(ui.get_selection().arabic_font, "Marsa Nonesuch");
}

#[test]
fn sizes_are_exact_and_wrong_ones_are_explained() {
    let ui = window();
    let apply = |kind: &str, value: &str| {
        TextFormat::get(&ui)
            .invoke_apply(kind.into(), value.into())
            .to_string()
    };
    assert_eq!(apply("size", "10.5"), "");
    assert_eq!(ui.get_selection().size, 10.5);
    assert_eq!(apply("size", "٣٦"), "");
    assert_eq!(ui.get_selection().size, 36.);
    assert_eq!(apply("size", "900"), "Type a size from 4 to 400.");
    assert_eq!(ui.get_selection().size, 36.);
    assert_eq!(apply("ink", "blue"), "Type a color such as #1D4ED8.");
    ui.set_ui_rtl(true);
    assert_eq!(apply("size", "0"), "اكتب حجمًا من 4 إلى 400.");
    assert!(shown(&ui, "حجم الخط"));
}

#[test]
fn any_colour_for_the_text_and_behind_it() {
    let ui = window();
    find(&ui, "More text colors").invoke_accessible_default_action();
    assert_eq!(ui.get_colouring(), "ink");
    assert!(shown(&ui, "Text color"));
    // The colours of the theme come first.
    let theme: Vec<_> = TextFormat::get(&ui).get_theme().iter().collect();
    assert_eq!(theme.len(), 10);
    press(&ui, &[Key::RightArrow.into()]);
    press(&ui, &[Key::RightArrow.into()]);
    press(&ui, &[Key::Return.into()]);
    assert_eq!(ui.get_colouring(), "");
    assert_eq!(ui.get_selection().ink, theme[1]);

    ui.invoke_palette_run(78);
    assert_eq!(ui.get_colouring(), "highlight");
    assert_eq!(
        TextFormat::get(&ui).invoke_apply("highlight".into(), "#12ab34".into()),
        ""
    );
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(ui.get_colouring(), "");
    let green = Color::from_rgb_u8(0x12, 0xab, 0x34);
    assert_eq!(ui.get_selection().highlight, green);
    ui.invoke_paint(Paint::Highlight, Color::from_argb_u8(0, 0, 0, 0));
    assert_eq!(ui.get_selection().highlight.alpha(), 0);

    // The page behind the dialog does not get the keys.
    let before = ui.get_selection();
    ui.invoke_palette_run(77);
    press(&ui, &[Key::Delete.into()]);
    for _ in 0..12 {
        press(&ui, &[Key::Tab.into()]);
    }
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(ui.get_selection(), before);
}

const FROM_SCREEN: &str = "Pick a color from the screen";

/// Close the colour dialog with its colour. It is gone before the next one
/// opens, as in the app, where the window is drawn in between.
fn apply(ui: &EditorWindow) {
    find(ui, "Apply").invoke_accessible_default_action();
    assert!(!shown(ui, FROM_SCREEN));
}

/// As on Windows: the dialog shows what is below the pointer.
#[test]
fn a_colour_below_the_pointer() {
    let ui = window();
    let format = TextFormat::get(&ui);
    let screen = std::rc::Rc::new(std::cell::RefCell::new(ScreenPoint::default()));
    let below = screen.clone();
    format.set_screen_follows(true);
    format.on_screen_point(move || below.borrow().clone());
    let seen = |state, colour| {
        *screen.borrow_mut() = ScreenPoint { state, colour };
        mock_elapsed_time(std::time::Duration::from_millis(100));
    };
    let (red, green) = (
        Color::from_rgb_u8(200, 20, 30),
        Color::from_rgb_u8(20, 200, 30),
    );
    let was = ui.get_selection().ink;
    let look = || {
        ui.invoke_palette_run(77);
        find(&ui, FROM_SCREEN).invoke_accessible_default_action();
        assert!(shown(&ui, "Point at a color and press Enter."));
    };
    let hint = || shown(&ui, "Point at a color and press Enter.");

    // Escape goes back to the colour from before, and then closes.
    look();
    seen(1, red);
    press(&ui, &[Key::Escape.into()]);
    assert_eq!((hint(), ui.get_colouring().as_str()), (false, "ink"));
    apply(&ui);
    assert_eq!(ui.get_selection().ink, was);

    // Enter takes the colour that is there now, and the pointer is not
    // followed any more.
    look();
    seen(1, green);
    *screen.borrow_mut() = ScreenPoint {
        state: 1,
        colour: red,
    };
    press(&ui, &[Key::Return.into()]);
    assert_eq!((hint(), ui.get_colouring().as_str()), (false, "ink"));
    seen(1, green);
    apply(&ui);
    assert_eq!(ui.get_selection().ink, red);

    // A click takes it too, and one with the right button goes back.
    let mouse = |event: WindowEvent| ui.window().dispatch_event(event);
    let click = |button| {
        let position = slint::LogicalPosition::new(40., 700.);
        mouse(WindowEvent::PointerMoved { position });
        mouse(WindowEvent::PointerPressed { position, button });
        mouse(WindowEvent::PointerReleased { position, button });
        mock_elapsed_time(std::time::Duration::from_millis(1));
    };
    for (button, taken) in [
        (PointerEventButton::Left, green),
        (PointerEventButton::Right, red),
    ] {
        look();
        seen(1, green);
        click(button);
        assert_eq!((hint(), ui.get_colouring().as_str()), (false, "ink"));
        apply(&ui);
        assert_eq!(ui.get_selection().ink, taken);
        ui.invoke_paint(Paint::Ink, red);
    }

    // In one go: press the button, drag to the colour and let go. When another
    // app comes to the front on the way, nothing is taken.
    for (state, taken) in [(1, green), (2, red)] {
        ui.invoke_palette_run(77);
        let button = find(&ui, FROM_SCREEN);
        let (at, size) = (button.absolute_position(), button.size());
        let from = slint::LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.);
        let left = PointerEventButton::Left;
        mouse(WindowEvent::PointerMoved { position: from });
        mouse(WindowEvent::PointerPressed {
            position: from,
            button: left,
        });
        assert!(hint());
        // Out of the window, to a screen on the left.
        let position = slint::LogicalPosition::new(-500., 300.);
        mouse(WindowEvent::PointerMoved { position });
        seen(state, green);
        mouse(WindowEvent::PointerReleased {
            position,
            button: left,
        });
        assert_eq!((hint(), ui.get_colouring().as_str()), (false, "ink"));
        apply(&ui);
        assert_eq!(ui.get_selection().ink, taken);
        ui.invoke_paint(Paint::Ink, red);
    }

    // Another app in front ends it, and a screen that can't be read says so.
    let refused = "The system does not let Shara2e7 read the screen.";
    for (state, says) in [(2, false), (0, true)] {
        look();
        seen(1, green);
        seen(state, green);
        assert_eq!((hint(), shown(&ui, refused)), (false, says));
        apply(&ui);
        assert_eq!(ui.get_selection().ink, red);
    }
}

/// As on macOS and Linux: the system has a tool, and answers later.
#[test]
fn a_colour_from_the_tool_of_the_system() {
    let ui = window();
    let format = TextFormat::get(&ui);
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    format.set_screen_follows(false);
    format.on_screen_pick(move |request| count.set(request));
    let wait = || {
        // The timer starts between two events, and then it runs.
        mock_elapsed_time(std::time::Duration::from_millis(1));
        mock_elapsed_time(std::time::Duration::from_millis(200));
    };
    let answer = |request, colour: Option<Color>, refused| {
        format.set_screen_answer(request);
        format.set_screen_taken(colour.is_some());
        if let Some(colour) = colour {
            format.set_screen_colour(colour);
        }
        format.set_screen_refused(refused);
        format.set_screen_answers(format.get_screen_answers() + 1);
        mock_elapsed_time(std::time::Duration::from_millis(1));
    };
    let red = Color::from_rgb_u8(200, 20, 30);
    let waits = || shown(&ui, "Click a color on the screen.");
    ui.invoke_palette_run(77);
    find(&ui, FROM_SCREEN).invoke_accessible_default_action();
    // The window is drawn without its shade first.
    assert!(waits() && asked.get() == 0);
    wait();
    assert!(waits() && asked.get() == 1);
    answer(1, Some(red), false);
    assert!(!waits());
    apply(&ui);
    assert_eq!(ui.get_selection().ink, red);

    ui.invoke_palette_run(77);
    find(&ui, FROM_SCREEN).invoke_accessible_default_action();
    wait();
    answer(2, None, true);
    assert!(shown(
        &ui,
        "The system does not let Shara2e7 read the screen."
    ));
    // An answer that comes after Escape changes nothing.
    find(&ui, FROM_SCREEN).invoke_accessible_default_action();
    wait();
    press(&ui, &[Key::Escape.into()]);
    let late = Color::from_rgb_u8(1, 2, 3);
    answer(3, Some(late), false);
    // Nor when the next request waits for its own.
    find(&ui, FROM_SCREEN).invoke_accessible_default_action();
    answer(3, Some(late), false);
    wait();
    answer(3, Some(late), false);
    assert!(waits() && asked.get() == 4);
    press(&ui, &[Key::Escape.into()]);
    // One that is cancelled at once is not made.
    find(&ui, FROM_SCREEN).invoke_accessible_default_action();
    press(&ui, &[Key::Escape.into()]);
    wait();
    assert_eq!(asked.get(), 4);
    apply(&ui);
    assert_eq!(ui.get_selection().ink, red);
}

#[test]
fn letters_of_both_keyboards_format_the_text() {
    let ui = window();
    let control = |key: &str| press(&ui, &[Key::Control.into(), key.into()]);
    press(&ui, &[Key::Escape.into()]);
    ui.invoke_sweep(0., 0., 960., 540., false);
    let was = ui.get_selection();
    assert!(was.active);
    control("b");
    control("ه");
    control("u");
    let s = ui.get_selection();
    assert_eq!(
        (s.bold, s.italic, s.underline),
        (!was.bold, !was.italic, !was.underline)
    );
    for (key, place) in [("e", 1), ("j", 3), ("م", 0), ("r", 2)] {
        control(key);
        assert_eq!(ui.get_selection().alignment, place, "{key}");
    }
    find(&ui, "Strikethrough").invoke_accessible_default_action();
    assert!(ui.get_selection().strike);
    find(&ui, "Justify").invoke_accessible_default_action();
    assert_eq!(ui.get_selection().alignment, 3);
}

#[test]
fn text_above_and_below_the_line() {
    let ui = window();
    let control = |keys: &[&str]| {
        let mut all: Vec<SharedString> = vec![Key::Control.into()];
        all.extend(keys.iter().map(|key| SharedString::from(*key)));
        press(&ui, &all);
    };
    let raised = || ui.get_selection().raised;
    find(&ui, "Superscript").invoke_accessible_default_action();
    assert_eq!(raised(), 1);
    // The other one takes its place, and the same one again ends it.
    find(&ui, "Subscript").invoke_accessible_default_action();
    assert_eq!(raised(), -1);
    control(&["="]);
    assert_eq!(raised(), 0);
    control(&["+"]);
    assert_eq!(raised(), 1);
    ui.invoke_action(Command::Undo);
    assert_eq!(raised(), 0);
    // In the notes the keys do nothing to the slide.
    ui.invoke_focus_notes();
    control(&["="]);
    control(&["+"]);
    assert_eq!(raised(), 0);
}

#[test]
fn palette_decorations_follow_history() {
    let ui = window();
    ui.invoke_palette_run(163);
    assert!(ui.get_selection().strike);
    ui.invoke_palette_run(189);
    assert!(ui.get_selection().underline);
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_selection().underline);
    assert!(ui.get_selection().strike);
    ui.invoke_action(Command::Redo);
    assert!(ui.get_selection().underline);
}

#[test]
fn exact_letter_spacing_by_keyboard_and_screen_reader() {
    let ui = window();
    let open = || {
        ui.invoke_palette_run(212);
        settle();
    };
    open();
    let field = find(&ui, "Spacing in points");
    assert!(
        field
            .accessible_description()
            .unwrap()
            .contains("joined Arabic")
    );
    write(&ui, "1.35 pt");
    assert_eq!(ui.get_selection().spacing, 0);
    press(&ui, &[Key::Return.into()]);
    settle();
    assert_eq!(ui.get_selection().spacing, 135);
    open();
    assert_eq!(
        find(&ui, "Spacing in points").accessible_value().unwrap(),
        "1.35"
    );
    write(&ui, "2.345");
    press(&ui, &[Key::Return.into()]);
    assert!(shown(
        &ui,
        "Enter −4000 to 4000 pt with up to two decimal places."
    ));
    press(&ui, &[Key::Escape.into()]);
    settle();
    assert_eq!(ui.get_selection().spacing, 135);
    ui.set_ui_rtl(true);
    open();
    assert!(
        find(&ui, "التباعد بالنقاط")
            .accessible_description()
            .unwrap()
            .contains("الحروف العربية")
    );
    write(&ui, "-٠٫٨");
    find(&ui, "تطبيق").invoke_accessible_default_action();
    settle();
    assert_eq!(ui.get_selection().spacing, -80);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().spacing, 135);
    ui.invoke_action(Command::Redo);
    assert_eq!(ui.get_selection().spacing, -80);
}

#[test]
fn room_between_the_letters() {
    let ui = window();
    let spacing = || ui.get_selection().spacing;
    ui.invoke_text_changed("Port ميناء".into());
    for (command, room) in [(94, -300), (95, -150), (97, 300), (98, 600), (96, 0)] {
        ui.invoke_palette_run(command);
        assert_eq!(spacing(), room);
    }
    ui.invoke_action(Command::Undo);
    assert_eq!(spacing(), 600);
    // From the menu.
    let button = || find(&ui, "Letter spacing");
    button().invoke_accessible_default_action();
    let current = find(&ui, "Very loose");
    assert_eq!(
        current.accessible_description().as_deref(),
        Some("Current spacing")
    );
    find(&ui, "Tight").invoke_accessible_default_action();
    assert_eq!(spacing(), -150);
    // Arabic letters are joined, so there is nothing to change.
    assert_eq!(button().accessible_enabled(), Some(true));
    ui.invoke_text_changed("ميناء".into());
    assert_eq!(button().accessible_enabled(), Some(false));
    // Nor from the commands: the step to undo is still the typing.
    let before = spacing();
    ui.invoke_palette_run(98);
    assert_eq!(spacing(), before);
    ui.invoke_action(Command::Undo);
    assert_ne!(ui.get_body(), "ميناء");
}

#[test]
fn small_and_capital_letters() {
    let ui = window();
    let next = || press(&ui, &[Key::Shift.into(), Key::F3.into()]);
    ui.invoke_text_changed("don't stop AT ميناء. open".into());
    for (command, done) in [
        (89, "Don't stop at ميناء. Open"),
        (90, "don't stop at ميناء. open"),
        (91, "DON'T STOP AT ميناء. OPEN"),
        (92, "Don't Stop At ميناء. Open"),
        (93, "dON'T sTOP aT ميناء. oPEN"),
    ] {
        ui.invoke_palette_run(command);
        assert_eq!(ui.get_body(), done);
    }
    press(&ui, &[Key::Escape.into()]);
    for done in [
        "DON'T STOP AT ميناء. OPEN",
        "don't stop at ميناء. open",
        "Don't Stop At ميناء. Open",
    ] {
        next();
        assert_eq!(ui.get_body(), done);
    }
    // While it is written, the letters change in place.
    ui.invoke_write_here();
    press(&ui, &[Key::End.into()]);
    // With only the caret it is the word there.
    next();
    write(&ui, "!");
    assert_eq!(ui.get_body(), "Don't Stop At ميناء. OPEN!");
    press(&ui, &[Key::Control.into(), "a".into()]);
    next();
    assert_eq!(ui.get_body(), "DON'T STOP AT ميناء. OPEN!");
    press(&ui, &[Key::Escape.into()]);
    // In the notes the key does nothing to the slide, nor in another field.
    ui.invoke_focus_notes();
    next();
    assert_eq!(ui.get_body(), "DON'T STOP AT ميناء. OPEN!");
    press(&ui, &[Key::Escape.into()]);
    next();
    assert_eq!(ui.get_body(), "don't stop at ميناء. open!");
    next();
    next();
    // With a search open the key goes to the place before.
    ui.invoke_start_finding(false);
    next();
    assert_eq!(ui.get_body(), "DON'T STOP AT ميناء. OPEN!");
    // Text without such letters has nothing to change.
    assert_eq!(find(&ui, "Change case").accessible_enabled(), Some(true));
    ui.invoke_text_changed("ميناء 12".into());
    assert_eq!(find(&ui, "Change case").accessible_enabled(), Some(false));
}

/// The colour dialog changes the colour and not how much shows through it.
#[test]
fn another_colour_is_as_transparent() {
    let ui = window();
    let half = Color::from_argb_u8(128, 200, 40, 40);
    for paint in [Paint::Fill, Paint::Stroke, Paint::Ink, Paint::Highlight] {
        ui.invoke_paint(paint, half);
    }
    for kind in ["fill", "stroke", "ink", "highlight"] {
        let format = TextFormat::get(&ui);
        assert_eq!(format.invoke_apply(kind.into(), "#102030".into()), "");
    }
    let s = ui.get_selection();
    let now = Color::from_argb_u8(128, 0x10, 0x20, 0x30);
    assert_eq!([s.fill, s.stroke, s.ink, s.highlight], [now; 4]);
}

#[test]
fn shortcuts_stay_out_of_other_text() {
    let ui = window();
    let control = |key: &str| press(&ui, &[Key::Control.into(), key.into()]);
    let was = ui.get_selection();
    ui.invoke_focus_notes();
    write(&ui, "a");
    // Also those that work on objects: duplicate, group.
    for key in ["b", "i", "u", "e", "j", "لا", "d", "g"] {
        control(key);
    }
    write(&ui, "c");
    assert_eq!(ui.get_notes(), "ac");
    assert_eq!(ui.get_selection(), was);
    // Undo works, and leaves the keyboard where it was.
    control("z");
    assert!(!ui.get_canvas_has_focus());
    press(&ui, &[Key::Delete.into()]);
    assert!(ui.get_selection().active);

    // The search for a font, and the search of the presentation.
    ui.invoke_palette_run(82);
    control("b");
    assert_eq!(
        (ui.get_fonts_open(), ui.get_selection().bold),
        (1, was.bold)
    );
    ui.invoke_start_finding(false);
    write(&ui, "Port");
    control("i");
    assert_eq!(ui.get_find_text(), "Port");
    assert_eq!(ui.get_selection().italic, was.italic);
}

/// End is where the text ends, and not the right side of the line, which is
/// the start of an Arabic word.
#[test]
fn text_is_formatted_while_it_is_written() {
    for (text, done) in [
        ("Port", "Port12"),
        ("Port ميناء", "Port ميناء12"),
        ("ميناء", "ميناء12"),
        ("ميناء Port", "ميناء Port12"),
        ("ميناء 7", "ميناء 712"),
    ] {
        let ui = window();
        let control = |key: &str| press(&ui, &[Key::Control.into(), key.into()]);
        ui.invoke_text_changed(text.into());
        let was = ui.get_selection();
        ui.invoke_write_here();
        assert!(ui.get_inline_open());
        press(&ui, &[Key::End.into()]);
        write(&ui, "1");
        control("b");
        write(&ui, "2");
        assert!(ui.get_inline_open() && !ui.get_canvas_has_focus());
        assert_eq!(ui.get_selection().bold, !was.bold);
        assert_eq!(ui.get_body(), done);
        press(&ui, &[Key::Home.into()]);
        write(&ui, "3");
        assert_eq!(ui.get_body(), format!("3{done}"));
        // With Shift, what is on the way is chosen, and typed over.
        press(&ui, &[Key::Shift.into(), Key::End.into()]);
        write(&ui, "4");
        assert_eq!(ui.get_body(), "34");
    }
}

/// The caret stays where it is when the text gets another look.
#[test]
fn formatting_in_the_middle_of_an_arabic_word() {
    let ui = window();
    ui.invoke_text_changed("ميناء".into());
    ui.invoke_write_here();
    press(&ui, &[Key::Home.into()]);
    press(&ui, &[Key::LeftArrow.into()]);
    press(&ui, &[Key::LeftArrow.into()]);
    write(&ui, "ا");
    for key in ["b", "ه", "e"] {
        press(&ui, &[Key::Control.into(), key.into()]);
    }
    write(&ui, "ب");
    assert_eq!(ui.get_body(), "ميابناء");
}

/// The arrows go to the side they point to, in the text on the slide too.
#[test]
fn arrows_in_arabic_text() {
    let word: SharedString = if cfg!(target_os = "macos") {
        Key::Alt.into()
    } else {
        Key::Control.into()
    };
    let (left, right): (SharedString, SharedString) =
        (Key::LeftArrow.into(), Key::RightArrow.into());
    let start = |text: &str| {
        let ui = window();
        ui.invoke_text_changed(text.into());
        ui.invoke_write_here();
        press(&ui, &[Key::Home.into()]);
        ui
    };
    let ui = start("ميناء بحر");
    press(&ui, std::slice::from_ref(&left));
    write(&ui, "1");
    assert_eq!(ui.get_body(), "م1يناء بحر");
    press(&ui, std::slice::from_ref(&right));
    press(&ui, std::slice::from_ref(&right));
    write(&ui, "2");
    assert_eq!(ui.get_body(), "2م1يناء بحر");
    // By a word, and with Shift.
    let ui = start("ميناء بحر");
    press(&ui, &[word, left.clone()]);
    write(&ui, "3");
    assert_eq!(ui.get_body(), "ميناء3 بحر");
    // The caret is on the right side of the 3, which is passed first.
    press(&ui, &[Key::Shift.into(), left.clone()]);
    press(&ui, &[Key::Shift.into(), left.clone()]);
    write(&ui, "4");
    assert_eq!(ui.get_body(), "ميناء34بحر");
    // An arrow that is held goes through a line from right to left and on
    // through one from left to right, and the other arrow goes back.
    let hold = |ui: &EditorWindow, text: &SharedString| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        for _ in 0..20 {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
        }
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
    };
    for (back, body) in [(false, "ميناء\n6Port"), (true, "6ميناء\nPort")] {
        let ui = start("ميناء\nPort");
        press(&ui, &[Key::UpArrow.into()]);
        settle();
        ui.invoke_action(Command::Rtl);
        settle();
        press(&ui, &[Key::Home.into()]);
        hold(&ui, &left);
        if back {
            hold(&ui, &right);
        }
        write(&ui, "6");
        assert_eq!(ui.get_body(), body);
    }
    // In other text too.
    let ui = start("Port");
    press(&ui, &[right]);
    write(&ui, "5");
    assert_eq!(ui.get_body(), "P5ort");
}

/// The caret on the slide goes over the letters as they are drawn, also where
/// the directions meet, in paragraphs of both directions.
#[test]
fn arrows_follow_the_drawn_letters() {
    let start = |text: &str, rtl: bool| {
        let ui = window();
        ui.invoke_text_changed(text.into());
        ui.invoke_action(if rtl { Command::Rtl } else { Command::Ltr });
        settle();
        assert_eq!(ui.get_selection().rtl, rtl);
        ui.invoke_write_here();
        settle();
        press(&ui, &[Key::Home.into()]);
        settle();
        assert!(ui.get_written_on_slide());
        ui
    };
    for text in ["ميناء 12", "ميناء Port بحر", "Port ميناء", "Portميناء12"] {
        for rtl in [true, false] {
            let ui = start(text, rtl);
            press(&ui, &[Key::Control.into(), "a".into()]);
            settle();
            let areas: Vec<_> = ui.get_chosen_areas().iter().collect();
            let first = areas.iter().map(|a| a.left).fold(f32::MAX, f32::min);
            let last = areas.iter().map(|a| a.left + a.w).fold(f32::MIN, f32::max);
            press(&ui, &[Key::Home.into()]);
            settle();
            // From the start of the text, and then from side to side.
            for (i, right) in [false, true, false].into_iter().enumerate() {
                let now = || (ui.get_part_to(), ui.get_slide_caret().left);
                let key = if right {
                    Key::RightArrow
                } else {
                    Key::LeftArrow
                };
                let mut way = vec![now()];
                loop {
                    press(&ui, &[key.into()]);
                    settle();
                    let (was, to) = (way[way.len() - 1], now());
                    if to == was {
                        break;
                    }
                    way.push(to);
                    let on = if right { to.1 - was.1 } else { was.1 - to.1 };
                    assert!(on > -0.1, "{text} {rtl} {right}: {way:?}");
                    assert!(way.len() < 40, "{text} {rtl} {right}: {way:?}");
                }
                let side = if right { last } else { first };
                let end = way[way.len() - 1].1;
                assert!((end - side).abs() < 0.1, "{text} {rtl} {right}: {way:?}");
                if i > 0 {
                    assert_eq!(way.len(), text.chars().count() + 1, "{text} {rtl}: {way:?}");
                }
            }
        }
    }
    let left = |ui: &EditorWindow, times: usize| {
        for _ in 0..times {
            press(ui, &[Key::LeftArrow.into()]);
            settle();
        }
    };
    // At the side where the text ends, what is typed goes on after it.
    let ui = start("ميناء 12", true);
    left(&ui, 8);
    write(&ui, "ب");
    assert_eq!(ui.get_body(), "ميناء 12ب");
    let ui = start("Port ميناء", false);
    for _ in 0..10 {
        press(&ui, &[Key::RightArrow.into()]);
        settle();
    }
    write(&ui, "x");
    assert_eq!(ui.get_body(), "Port ميناءx");
    // Also after an Arabic word in a paragraph from left to right.
    let ui = start("ميناء", false);
    left(&ui, 5);
    write(&ui, "ب");
    assert_eq!(ui.get_body(), "ميناءب");
    // With Shift, all the letters on the way are chosen.
    for (from, times, part) in [(Key::Home, 8, (0, 13)), (Key::End, 2, (13, 11))] {
        let ui = start("ميناء 12", true);
        press(&ui, &[from.into()]);
        settle();
        for _ in 0..times {
            press(&ui, &[Key::Shift.into(), Key::LeftArrow.into()]);
            settle();
        }
        assert_eq!((ui.get_part_from(), ui.get_part_to()), part);
    }
    // In the word, one on each side.
    let ui = start("ميناء Port بحر", true);
    left(&ui, 7);
    press(&ui, &[Key::Backspace.into()]);
    assert_eq!(ui.get_body(), "ميناء Pot بحر");
    press(&ui, &[Key::Delete.into()]);
    assert_eq!(ui.get_body(), "ميناء Po بحر");
}

/// Nothing runs behind a dialog.
#[test]
fn commands_wait_for_the_dialog() {
    let ui = window();
    let slides = ui.get_count();
    ui.invoke_palette_run(77);
    assert_eq!(ui.get_colouring(), "ink");
    for id in [0, 6, 21, 49, 78, 101] {
        ui.invoke_palette_run(id);
    }
    assert_eq!(ui.get_colouring(), "ink");
    assert_eq!(ui.get_count(), slides);
    assert!(!ui.get_writing() && ui.get_dirty());
    for name in ["File", "Save"] {
        assert_eq!(find(&ui, name).accessible_enabled(), Some(false), "{name}");
    }
    press(&ui, &[Key::Escape.into()]);
    ui.invoke_palette_run(6);
    assert_eq!(ui.get_count(), slides + 1);
}
