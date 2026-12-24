// SPDX-License-Identifier: MPL-2.0
//! Settings and help in the window: how they open, that language, theme and
//! dark page are one choice for all Maktab apps, and that help asks before it
//! opens a web page.
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use maktab_kit::{
    paper::THEMES,
    settings,
    shared::{Choices, DarkPage, Language, Store, Theme},
};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{
    Command, EditorWindow, HelpWindow, KitText, MaktabHelp, SettingsWindow, UpdatePhase, editor,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, SharedString};
use std::{cell::RefCell, rc::Rc, time::Duration};

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}

fn window() -> EditorWindow {
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    wait(1);
    ui
}

fn choose(language: Language, theme: Theme) -> Choices {
    Choices {
        language: Some(language),
        theme: Some(theme),
        ..Choices::default()
    }
}

fn press(ui: &EditorWindow, keys: &[SharedString]) {
    for text in keys.iter().cloned() {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in keys.iter().rev().cloned() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    wait(1);
}

fn button(ui: &EditorWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button) && e.size().width > 0.)
        .unwrap_or_else(|| panic!("no button {label:?}"))
}

fn click_at(ui: &EditorWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        ui.window().dispatch_event(event);
    }
    wait(1);
}

fn click(ui: &EditorWindow, label: &str) {
    let element = button(ui, label);
    let (at, size) = (element.absolute_position(), element.size());
    click_at(ui, at.x + size.width / 2., at.y + size.height / 2.);
}

/// Open the File menu and choose from it. What is in the menu reports its
/// place inside the menu, which hangs from the edge of its button.
fn choose_in_file_menu(ui: &EditorWindow, label: &str) {
    let rtl = ui.get_ui_rtl();
    let name = if rtl { "ملف" } else { "File" };
    click(ui, name);
    let file = button(ui, name);
    let left = if rtl {
        file.absolute_position().x + file.size().width - 340.
    } else {
        file.absolute_position().x
    };
    let entry = ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button) && e.size().width > 300.)
        .unwrap_or_else(|| panic!("no entry {label:?}"));
    let (at, size) = (entry.absolute_position(), entry.size());
    click_at(
        ui,
        left + at.x + size.width / 2.,
        file.absolute_position().y + 30. + at.y + size.height / 2.,
    );
}

fn run_command(ui: &EditorWindow, query: &str) {
    press(ui, &[Key::Control.into(), "k".into()]);
    for c in query.chars() {
        press(ui, &[c.into()]);
    }
    press(ui, &[Key::Return.into()]);
}

/// Whether the Settings or help window shows. Closes it for the next try.
fn shows<T: ComponentHandle + 'static>() -> bool {
    settings::window::<T>().is_some_and(|window| {
        let shown = window.window().is_visible();
        window.hide().unwrap();
        shown
    })
}

#[test]
fn settings_and_help_open_from_buttons_keys_menu_and_commands() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = window();
    for (language, words, commas) in [
        (Language::English, ["Settings", "Help"], [",", ","]),
        // The key of the comma types a letter on an Arabic keyboard.
        (Language::Arabic, ["الإعدادات", "المساعدة"], ["و", ","]),
    ] {
        settings::change(choose(language, Theme::Dark));
        wait(1);
        assert!(!shows::<SettingsWindow>() && !shows::<HelpWindow>());

        click(&ui, words[0]);
        assert!(shows::<SettingsWindow>(), "the gear, {language:?}");
        for comma in commas {
            press(&ui, &[Key::Control.into(), comma.into()]);
            assert!(shows::<SettingsWindow>(), "Ctrl+{comma}");
        }
        choose_in_file_menu(&ui, words[0]);
        assert!(shows::<SettingsWindow>(), "the File menu, {language:?}");
        run_command(&ui, words[0]);
        assert!(shows::<SettingsWindow>(), "the command, {language:?}");
        assert!(!shows::<HelpWindow>());

        click(&ui, words[1]);
        assert!(shows::<HelpWindow>(), "the Help button, {language:?}");
        press(&ui, &[Key::F1.into()]);
        assert!(shows::<HelpWindow>(), "F1, {language:?}");
        choose_in_file_menu(&ui, words[1]);
        assert!(shows::<HelpWindow>(), "the File menu, {language:?}");
        run_command(&ui, words[1]);
        assert!(shows::<HelpWindow>(), "the Help command, {language:?}");
        assert!(!shows::<SettingsWindow>());
    }
}

#[test]
fn the_look_is_one_choice_for_all_maktab_apps() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = std::env::temp_dir().join(format!("shara2e7-shared-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let another_app = Store::at(&folder);
    settings::start_in(
        Some(Store::at(&folder)),
        choose(Language::English, Theme::Light),
    );
    let ui = window();
    let look = |ui: &EditorWindow| (ui.get_ui_rtl(), ui.get_dark());
    assert_eq!(look(&ui), (false, false));
    assert_eq!((ui.get_dark_page(), ui.get_page_shade()), (1, 0));

    // Another app changes it: the open window follows, a new one starts so.
    another_app
        .change(&Choices {
            dark_page: DarkPage::from_number(3),
            ..choose(Language::Arabic, Theme::Dark)
        })
        .unwrap();
    settings::refresh();
    let [r, g, b] = THEMES[2].page;
    for ui in [&ui, &window()] {
        assert_eq!(look(ui), (true, true));
        assert_eq!(ui.get_page_shade(), 3);
        assert_eq!(ui.get_dark_paper(), slint::Color::from_rgb_u8(r, g, b));
    }

    // The page button, its key and the command change it for the others too,
    // and keep the color.
    let kept = || {
        let kept = another_app.read().unwrap();
        (kept.dark_pages, kept.dark_page)
    };
    click(&ui, "صفحة بيضاء");
    assert_eq!(kept(), (Some(false), DarkPage::from_number(3)));
    assert_eq!(ui.get_page_shade(), 0);
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Control.into(), Key::Shift.into(), "9".into()]);
    assert_eq!(kept(), (Some(true), DarkPage::from_number(3)));
    assert_eq!(ui.get_page_shade(), 3);
    run_command(&ui, "White page");
    assert_eq!(kept(), (Some(false), DarkPage::from_number(3)));

    // So do the commands for theme and language.
    run_command(&ui, "Switch dark and light");
    run_command(&ui, "Switch to English");
    assert_eq!(look(&ui), (false, false));
    let kept = another_app.read().unwrap();
    assert_eq!(kept.language, Some(Language::English));
    assert_eq!(kept.theme, Some(Theme::Light));
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_page_command_is_there_only_in_the_dark_theme() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = window();
    for (theme, page) in [(Theme::Light, false), (Theme::Dark, true)] {
        settings::change(choose(Language::English, theme));
        wait(1);
        for (query, there) in [("Insert picture", true), ("White page", page)] {
            press(&ui, &[Key::Control.into(), "k".into()]);
            for c in query.chars() {
                press(&ui, &[c.into()]);
            }
            // The toolbar has a button with this name too.
            let rows = ElementHandle::find_by_accessible_label(&ui, query)
                .filter(|e| e.size().width > 150.)
                .count();
            let more =
                ElementHandle::find_by_accessible_label(&ui, &format!("{query}, Ctrl+Shift+9"))
                    .count();
            assert_eq!(rows + more > 0, there, "{query} in {theme:?}");
            press(&ui, &[Key::Escape.into()]);
        }
    }
}

#[test]
fn help_asks_before_it_opens_the_website() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = window();
    let opened = Rc::new(RefCell::new(Vec::new()));
    let list = Rc::clone(&opened);
    ui.on_open_link(move |address| list.borrow_mut().push(address.to_string()));
    let site = "https://shara2e7.hamzalabs.dev";
    for (language, guide, answers) in [
        (Language::English, "/guide/", ["Cancel", "Open in browser"]),
        (Language::Arabic, "/ar/guide/", ["إلغاء", "فتح في المتصفح"]),
    ] {
        settings::change(choose(language, Theme::Light));
        press(&ui, &[Key::F1.into()]);
        let help = settings::window::<HelpWindow>().unwrap();
        for answer in answers {
            help.global::<MaktabHelp>().invoke_online();
            wait(1);
            let address = ui.get_link();
            assert!(address.starts_with(&format!("{site}{guide}")), "{address}");
            assert!(opened.borrow().is_empty(), "nothing opens unasked");
            click(&ui, answer);
            assert!(ui.get_link().is_empty());
        }
        assert_eq!(opened.take().len(), 1, "only Open opens it");
    }

    // Not over another question of the window.
    let help = settings::window::<HelpWindow>().unwrap();
    ui.invoke_action(Command::TextBox);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(ui.get_confirm_close());
    help.global::<MaktabHelp>().invoke_online();
    assert!(ui.get_link().is_empty() && ui.get_confirm_close());
}

/// Type a letter where the keyboard is.
fn type_letter(ui: &EditorWindow, letter: &str) {
    press(ui, &[letter.into()]);
}

/// Places to type in: how to get there, and the text that is there.
type Place = (&'static str, fn(&EditorWindow), fn(&EditorWindow) -> String);

const PLACES: [Place; 4] = [
    (
        "slide text",
        |ui| {
            ui.invoke_action(Command::TextBox);
            wait(1);
            ui.invoke_write_here();
        },
        |ui| ui.get_body().to_string(),
    ),
    (
        "a table cell",
        |ui| {
            ui.window().set_size(LogicalSize::new(1440., 1400.));
            ui.set_inspector_open(true);
            ui.invoke_action(Command::Table);
            wait(1);
            // A cell is written in the inspector, at the right.
            let text = ui.get_body();
            let field = ui
                .root_element()
                .query_descendants()
                .match_predicate(move |e| {
                    e.accessible_role() == Some(AccessibleRole::TextInput)
                        && e.accessible_value().as_ref() == Some(&text)
                        && e.absolute_position().x > 1100.
                })
                .find_first()
                .expect("the text of the cell");
            let (at, size) = (field.absolute_position(), field.size());
            click_at(ui, at.x + size.width / 2., at.y + size.height / 2.);
        },
        |ui| ui.get_body().to_string(),
    ),
    (
        "the notes",
        |ui| ui.invoke_focus_notes(),
        |ui| ui.get_notes().to_string(),
    ),
    (
        "the search",
        |ui| {
            ui.invoke_focus_canvas();
            press(ui, &[Key::Control.into(), "f".into()]);
        },
        |ui| ui.get_find_text().to_string(),
    ),
];

/// Go to the place and type "abcd", with the caret after "b" or, with
/// `marked`, "bc" selected.
fn write(ui: &EditorWindow, go: fn(&EditorWindow), marked: bool) {
    go(ui);
    wait(1);
    press(ui, &[Key::Control.into(), "a".into()]);
    for c in ["a", "b", "c", "d"] {
        type_letter(ui, c);
    }
    press(ui, &[Key::LeftArrow.into()]);
    if marked {
        press(ui, &[Key::Shift.into(), Key::LeftArrow.into()]);
        press(ui, &[Key::Shift.into(), Key::LeftArrow.into()]);
    } else {
        press(ui, &[Key::LeftArrow.into()]);
    }
}

/// What "abcd" is after "x" is typed at the place that [`write`] left.
fn expected(marked: bool) -> &'static str {
    if marked { "axd" } else { "abxcd" }
}

#[test]
fn typing_goes_on_after_the_question_of_help() {
    i_slint_backend_testing::init_no_event_loop();
    for (place, go, text) in PLACES {
        for marked in [false, true] {
            for answer in ["Escape", "Enter", "Cancel", "Open in browser"] {
                let ui = window();
                settings::change(choose(Language::English, Theme::Light));
                let opened = Rc::new(RefCell::new(0));
                let count = Rc::clone(&opened);
                ui.on_open_link(move |_| *count.borrow_mut() += 1);
                write(&ui, go, marked);
                assert_eq!(text(&ui), "abcd", "{place}");
                ui.invoke_ask_online("https://shara2e7.hamzalabs.dev/guide/".into());
                wait(1);
                // Nothing is typed behind the question, and no command runs.
                type_letter(&ui, "z");
                press(&ui, &[Key::Control.into(), "z".into()]);
                assert!(!ui.get_link().is_empty() && opened.take() == 0);
                match answer {
                    "Escape" => press(&ui, &[Key::Escape.into()]),
                    "Enter" => press(&ui, &[Key::Return.into()]),
                    button => click(&ui, button),
                }
                assert!(ui.get_link().is_empty(), "{answer}");
                let opens = matches!(answer, "Enter" | "Open in browser");
                assert_eq!(opened.take(), i32::from(opens), "{answer}");
                type_letter(&ui, "x");
                assert_eq!(text(&ui), expected(marked), "{place}, {answer}");
                ui.hide().unwrap();
            }
        }
    }
}

#[test]
fn keys_and_other_apps_do_not_disturb_typing() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = std::env::temp_dir().join(format!("shara2e7-typing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let another_app = Store::at(&folder);
    settings::start_in(
        Some(Store::at(&folder)),
        choose(Language::English, Theme::Light),
    );
    for (place, go, text) in PLACES {
        for marked in [false, true] {
            another_app
                .change(&choose(Language::English, Theme::Light))
                .unwrap();
            settings::refresh();
            let ui = window();
            write(&ui, go, marked);
            press(&ui, &[Key::F1.into()]);
            assert!(shows::<HelpWindow>(), "F1 in {place}");
            for held in [Key::Control, Key::Shift] {
                press(&ui, &[held.into(), Key::F1.into()]);
                assert!(!shows::<HelpWindow>(), "{held:?}+F1 in {place}");
            }
            press(&ui, &[Key::Control.into(), ",".into()]);
            assert!(shows::<SettingsWindow>(), "Ctrl+, in {place}");
            another_app
                .change(&choose(Language::Arabic, Theme::Dark))
                .unwrap();
            settings::refresh();
            wait(1);
            assert!(ui.get_ui_rtl() && ui.get_dark());
            assert_eq!(text(&ui), "abcd", "{place}");
            type_letter(&ui, "x");
            assert_eq!(text(&ui), expected(marked), "{place}");
            ui.hide().unwrap();
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_keys_work_from_every_part_of_the_window() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = window();
    settings::change(choose(Language::English, Theme::Light));
    let works = |place: &str| {
        press(&ui, &[Key::F1.into()]);
        assert!(shows::<HelpWindow>(), "F1 in {place}");
    };
    // Tab goes through the slide, the panes, the title bar and the rest.
    for i in 0..60 {
        press(&ui, &[Key::Tab.into()]);
        works(&format!("the place after Tab {i}"));
        press(&ui, &[Key::Control.into(), ",".into()]);
        assert!(shows::<SettingsWindow>(), "Ctrl+, after Tab {i}");
    }

    ui.set_update_phase(UpdatePhase::Available);
    ui.set_update_version("9.9.9".into());
    wait(1);
    ui.invoke_enter_update_banner();
    assert!(ui.get_update_banner_has_focus());
    works("the update bar");
    press(&ui, &[Key::Control.into(), ",".into()]);
    assert!(shows::<SettingsWindow>(), "Ctrl+, in the update bar");

    // The command field closes, and leaves the keyboard where it was.
    let open = |ui: &EditorWindow| {
        press(ui, &[Key::Control.into(), "k".into()]);
        ElementHandle::find_by_accessible_label(ui, &ui.global::<KitText>().get_type_command())
            .next()
            .is_some()
    };
    assert!(open(&ui));
    for held in [Key::Control, Key::Shift] {
        press(&ui, &[held.into(), Key::F1.into()]);
        assert!(!shows::<HelpWindow>(), "{held:?}+F1 in the command field");
    }
    works("the command field");
    assert!(open(&ui));
    press(&ui, &[Key::Control.into(), ",".into()]);
    assert!(shows::<SettingsWindow>(), "Ctrl+, in the command field");
}
