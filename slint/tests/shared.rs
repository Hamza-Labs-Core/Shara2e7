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
    Command, EditorWindow, HelpWindow, KitText, MaktabHelp, Paint, PrintState, RecentFiles,
    SettingsWindow, UpdatePhase, editor,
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

/// Open the File menu and choose one of its last commands, which may be below
/// the visible rows. Entries report their place inside the menu.
fn choose_in_file_menu(ui: &EditorWindow, id: i32, label: &str) {
    let name = if ui.get_ui_rtl() { "ملف" } else { "File" };
    click(ui, name);
    let commands = ui.get_file_command_count();
    assert!(
        (0..commands).any(|i| ui.invoke_file_command_id(i) == id),
        "missing File command {id}"
    );
    // Settings and Help are the last commands, below the scroll fold.
    // Bring both into view before locating and clicking their actual rows.
    press(ui, &[Key::Home.into()]);
    for _ in 1..commands {
        press(ui, &[Key::DownArrow.into()]);
    }
    let file = button(ui, name);
    let left = if ui.get_ui_rtl() {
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

/// The window comes to the front, or another one does, as the system says it.
fn front(ui: &EditorWindow, active: bool) {
    ui.set_window_active(active);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(active));
    wait(1);
}

/// "Open online" in the help window: it has the keyboard until it is clicked,
/// and then the window of the app comes to the front.
fn open_online(ui: &EditorWindow) {
    front(ui, false);
    settings::window::<HelpWindow>()
        .expect("help is open")
        .global::<MaktabHelp>()
        .invoke_online();
    wait(1);
    front(ui, true);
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
        // The suite supplies Settings and Help separately from editor commands.
        assert_eq!(slint::Model::row_count(&ui.get_palette()), 261);
        assert_eq!(ui.get_file_command_count(), 27);
        assert_eq!(ui.invoke_file_command_id(13), 882);
        assert_eq!(ui.invoke_file_command_id(14), 883);
        assert_eq!(ui.invoke_file_command_id(15), 884);
        assert_eq!(ui.invoke_file_command_id(16), 885);
        assert_eq!(ui.invoke_file_command_id(17), 916);
        assert_eq!(ui.invoke_file_command_id(18), 213);
        assert_eq!(ui.invoke_file_command_id(19), 214);
        assert_eq!(ui.invoke_file_command_id(20), 917);
        assert_eq!(ui.invoke_file_command_id(21), 918);
        assert_eq!(ui.invoke_file_command_id(22), 950);
        assert_eq!(ui.invoke_file_command_id(23), 951);
        assert_eq!(ui.invoke_file_command_id(24), 970);
        assert_eq!(ui.invoke_file_command_id(25), 9200);
        assert_eq!(ui.invoke_file_command_id(26), 9201);

        click(&ui, words[0]);
        assert!(shows::<SettingsWindow>(), "the gear, {language:?}");
        for comma in commas {
            press(&ui, &[Key::Control.into(), comma.into()]);
            assert!(shows::<SettingsWindow>(), "Ctrl+{comma}");
        }
        choose_in_file_menu(&ui, 9200, words[0]);
        assert!(shows::<SettingsWindow>(), "the File menu, {language:?}");
        run_command(&ui, words[0]);
        assert!(shows::<SettingsWindow>(), "the command, {language:?}");
        assert!(!shows::<HelpWindow>());

        click(&ui, words[1]);
        assert!(shows::<HelpWindow>(), "the Help button, {language:?}");
        press(&ui, &[Key::F1.into()]);
        assert!(shows::<HelpWindow>(), "F1, {language:?}");
        choose_in_file_menu(&ui, 9201, words[1]);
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

    // Also the caret of the text that is being written on the slide.
    // Black text takes the color of the text of that page.
    ui.invoke_action(Command::TextBox);
    ui.invoke_paint(Paint::Ink, slint::Color::from_rgb_u8(0, 0, 0));
    wait(1);
    ui.invoke_write_here();
    type_letter(&ui, "a");
    assert!(ui.get_on_slide());
    let mut carets = Vec::new();
    for number in 1..=3 {
        another_app
            .change(&Choices {
                dark_page: DarkPage::from_number(number),
                ..Choices::default()
            })
            .unwrap();
        settings::refresh();
        wait(1);
        carets.push(ui.get_slide_caret().night);
    }
    assert!(carets[0] != carets[1] && carets[1] != carets[2]);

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
}

/// Dialogs and questions of the window: how they open, and whether they are.
type Dialog = (&'static str, fn(&EditorWindow), fn(&EditorWindow) -> bool);

const DIALOGS: [Dialog; 8] = [
    (
        "unsaved changes",
        |ui| ui.window().dispatch_event(WindowEvent::CloseRequested),
        |ui| ui.get_confirm_close(),
    ),
    (
        "the path to open",
        |ui| ui.invoke_ask_typed(),
        |ui| ui.get_picking() == 3,
    ),
    (
        "a color",
        |ui| ui.invoke_palette_run(77),
        |ui| ui.get_colouring() == "ink",
    ),
    (
        "about",
        |ui| ui.set_about_open(true),
        |ui| ui.get_about_open(),
    ),
    (
        "a link on the slide",
        |ui| {
            ui.invoke_focus_canvas();
            ui.set_link("https://example.com/".into());
        },
        |ui| ui.get_link() == "https://example.com/",
    ),
    (
        "a recovered version",
        |ui| ui.invoke_offer_recovered("There is another version".into()),
        |ui| ui.get_save_warning() == "There is another version",
    ),
    (
        "a missing file",
        |ui| {
            let weak = ui.as_weak();
            let recent = ui.global::<RecentFiles>();
            recent.on_answer(move |_| {
                let ui = weak.unwrap();
                ui.global::<RecentFiles>().set_missing("".into());
            });
            recent.set_missing("plan.pptx".into());
        },
        |ui| ui.global::<RecentFiles>().get_missing() == "plan.pptx",
    ),
    (
        "the print window",
        |ui| ui.invoke_palette_run(200),
        |ui| ui.global::<PrintState>().get_open(),
    ),
];

#[test]
fn help_asks_after_another_question_is_answered() {
    i_slint_backend_testing::init_no_event_loop();
    for (name, open, is_open) in DIALOGS {
        let ui = window();
        settings::change(choose(Language::English, Theme::Light));
        ui.invoke_action(Command::TextBox);
        press(&ui, &[Key::F1.into()]);
        open(&ui);
        wait(1);
        assert!(is_open(&ui), "{name}");
        open_online(&ui);
        assert!(is_open(&ui), "{name} stays");
        assert!(!ui.get_link().starts_with("https://shara2e7"), "{name}");
        press(&ui, &[Key::Escape.into()]);
        assert!(!is_open(&ui), "{name} is answered");
        assert!(ui.get_link().starts_with("https://shara2e7"), "{name}");
        // The keys answer this one too, and it comes once.
        press(&ui, &[Key::Escape.into()]);
        assert!(ui.get_link().is_empty(), "{name}");
        open(&ui);
        wait(1);
        press(&ui, &[Key::Escape.into()]);
        assert!(!is_open(&ui) && ui.get_link().is_empty(), "{name}");
        ui.hide().unwrap();
    }

    // Nor does it come up in front of an audience.
    let ui = window();
    press(&ui, &[Key::F1.into()]);
    ui.set_presenting(true);
    wait(1);
    open_online(&ui);
    // The keys do not bring a window up over the show either.
    settings::window::<HelpWindow>().unwrap().hide().unwrap();
    press(&ui, &[Key::F1.into()]);
    assert!(!shows::<HelpWindow>(), "F1 during a show");
    for comma in [",", "و"] {
        press(&ui, &[Key::Control.into(), comma.into()]);
        assert!(!shows::<SettingsWindow>(), "Ctrl+{comma} during a show");
    }
    assert!(ui.get_link().is_empty());
    ui.set_presenting(false);
    wait(1);
    assert!(!ui.get_link().is_empty());
    press(&ui, &[Key::Escape.into()]);
    press(&ui, &[Key::F1.into()]);

    // An update closes the window: it says why no website opens.
    let why = "The website does not open while Shara2e7 updates. Try again after the update.";
    let says = || {
        ElementHandle::find_by_accessible_label(&ui, why)
            .next()
            .is_some()
    };
    ui.set_update_installing(true);
    wait(1);
    assert!(!says());
    open_online(&ui);
    assert!(says() && ui.get_link().is_empty());
    ui.set_update_installing(false);
    wait(1);
    assert!(!says() && ui.get_link().is_empty());
}

#[test]
fn the_keys_work_in_dialogs() {
    i_slint_backend_testing::init_no_event_loop();
    for (name, open, is_open) in DIALOGS {
        let ui = window();
        settings::change(choose(Language::English, Theme::Light));
        ui.invoke_action(Command::TextBox);
        open(&ui);
        wait(1);
        for held in [Key::Control, Key::Shift, Key::Alt] {
            press(&ui, &[held.into(), Key::F1.into()]);
            assert!(!shows::<HelpWindow>(), "{held:?}+F1 in {name}");
        }
        press(&ui, &[Key::F1.into()]);
        assert!(shows::<HelpWindow>(), "F1 in {name}");
        press(&ui, &[Key::Control.into(), ",".into()]);
        assert!(shows::<SettingsWindow>(), "Ctrl+, in {name}");
        assert!(is_open(&ui), "{name} stays");
        ui.hide().unwrap();
    }
}

#[test]
fn the_keys_work_in_menus() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = window();
    settings::change(choose(Language::English, Theme::Light));
    ui.set_more_open(true);
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed("Port".into());
    wait(1);
    let apps = format!("Shara2e7 · {}", ui.global::<KitText>().get_switch_apps());
    let missing = ui.global::<KitText>().get_not_installed_hint();
    for (menu, entry) in [
        ("File", "Export a .pptx copy".to_string()),
        (apps.as_str(), format!("Bareed · {missing}")),
        ("Slide layout", "Title + content".into()),
        ("Change case", "UPPERCASE".into()),
        ("Letter spacing", "Very loose".into()),
        ("List styles", "No list".into()),
        ("Paragraph", "Space before (pt)".into()),
        ("Shape", "Find a shape".into()),
    ] {
        let there = || {
            ElementHandle::find_by_accessible_label(&ui, &entry)
                .filter(|e| e.size().width > 100.)
                .count()
                > 0
        };
        assert!(!there(), "{menu} is closed");
        click(&ui, menu);
        assert!(there(), "{menu} is open");
        for held in [Key::Control, Key::Shift, Key::Alt] {
            press(&ui, &[held.into(), Key::F1.into()]);
            assert!(!shows::<HelpWindow>(), "{held:?}+F1 in {menu}");
        }
        assert!(there(), "{menu} stays open");
        press(&ui, &[Key::F1.into()]);
        assert!(shows::<HelpWindow>(), "F1 in {menu}");
        assert!(!there(), "{menu} closes for help");
        for comma in [",", "و"] {
            click(&ui, menu);
            press(&ui, &[Key::Control.into(), comma.into()]);
            assert!(shows::<SettingsWindow>(), "Ctrl+{comma} in {menu}");
            assert!(!there(), "{menu} closes for Settings");
        }
        // Escape closes it as before, and a question of help does too.
        click(&ui, menu);
        press(&ui, &[Key::Escape.into()]);
        assert!(!there(), "Escape closes {menu}");
        press(&ui, &[Key::F1.into()]);
        click(&ui, menu);
        assert!(there(), "{menu} is open again");
        open_online(&ui);
        assert!(!there(), "{menu} closes for the question");
        press(&ui, &[Key::Escape.into()]);
        assert!(ui.get_link().is_empty(), "the keys answer it");
        assert!(shows::<HelpWindow>(), "help stays open behind it");
    }
}

#[test]
fn a_change_from_another_app_leaves_dialogs_and_messages() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = std::env::temp_dir().join(format!("shara2e7-dialogs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let another_app = Store::at(&folder);
    settings::start_in(
        Some(Store::at(&folder)),
        choose(Language::English, Theme::Light),
    );
    let turn = |choices: Choices| {
        another_app.change(&choices).unwrap();
        settings::refresh();
        wait(1);
    };
    for (name, open, is_open) in DIALOGS {
        turn(choose(Language::English, Theme::Light));
        let ui = window();
        ui.invoke_action(Command::TextBox);
        ui.set_error("The file could not be saved".into());
        let files = Rc::new(slint::VecModel::from(vec![shara2e7_slint::RecentFile {
            name: "plan.pptx".into(),
            ..Default::default()
        }]));
        ui.global::<RecentFiles>().set_files(files.into());
        open(&ui);
        wait(1);
        turn(choose(Language::Arabic, Theme::Dark));
        assert!(ui.get_ui_rtl() && ui.get_dark());
        assert!(is_open(&ui), "{name} stays");
        assert_eq!(ui.get_error(), "The file could not be saved", "{name}");
        let kept = ui.global::<RecentFiles>().get_files();
        assert_eq!(slint::Model::row_count(&kept), 1, "{name}");
        // The keyboard is still in the dialog.
        press(&ui, &[Key::Escape.into()]);
        assert!(!is_open(&ui), "Escape in {name}");
        ui.hide().unwrap();
    }

    // What is typed in a dialog stays, with the caret.
    turn(choose(Language::English, Theme::Light));
    let ui = window();
    ui.invoke_ask_typed();
    wait(1);
    let typed = |text: &str| {
        let text = text.to_string();
        ui.root_element()
            .query_descendants()
            .match_predicate(move |e| {
                e.accessible_role() == Some(AccessibleRole::TextInput)
                    && e.accessible_value().as_deref() == Some(text.as_str())
            })
            .find_first()
            .is_some()
    };
    for c in ["a", "c"] {
        type_letter(&ui, c);
    }
    press(&ui, &[Key::LeftArrow.into()]);
    assert!(typed("ac"));
    turn(choose(Language::Arabic, Theme::Dark));
    type_letter(&ui, "b");
    assert!(typed("abc"));
    let _ = std::fs::remove_dir_all(&folder);
}

/// The command field is written and moved through as an Arabic reader expects.
/// The rules are the kit's, and tested there.
#[test]
fn the_arrows_home_and_end_follow_arabic_text_in_the_command_field() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = window();
    press(&ui, &[Key::Control.into(), "k".into()]);
    let write = |text: &str| {
        for c in text.chars() {
            press(&ui, &[c.into()]);
        }
    };
    write("بحر");
    press(&ui, &[Key::Home.into()]);
    write("م");
    // Over one letter, to the left.
    press(&ui, &[Key::LeftArrow.into()]);
    write("و");
    press(&ui, &[Key::End.into()]);
    write("ة");
    let label = ui.global::<KitText>().get_type_command();
    let shown: Vec<_> = ElementHandle::find_by_accessible_label(&ui, &label)
        .filter_map(|e| e.accessible_value())
        .collect();
    assert!(shown.iter().any(|text| text == "مبوحرة"), "{shown:?}");
}

/// A number counts only when it is finished: the user may look something up in
/// help in between.
#[test]
fn a_number_is_typed_on_after_the_question_of_help() {
    i_slint_backend_testing::init_no_event_loop();
    for answer in [Key::Escape, Key::Return] {
        let ui = window();
        ui.on_open_link(|_| {});
        ui.window().set_size(LogicalSize::new(1440., 1400.));
        settings::change(choose(Language::English, Theme::Light));
        ui.set_more_open(true);
        ui.set_inspector_open(true);
        ui.invoke_action(Command::TextBox);
        wait(1);
        let field = |label: &str| {
            let field = ElementHandle::find_by_accessible_label(&ui, label)
                .find(|e| {
                    e.accessible_role() == Some(AccessibleRole::TextInput) && e.size().width > 0.
                })
                .unwrap_or_else(|| panic!("no field {label}"));
            let (at, size) = (field.absolute_position(), field.size());
            click_at(&ui, at.x + size.width / 2., at.y + size.height / 2.);
            press(&ui, &[Key::Control.into(), "a".into()]);
        };
        let look_up = || {
            press(&ui, &[Key::F1.into()]);
            open_online(&ui);
            assert!(!ui.get_link().is_empty());
            press(&ui, &[answer.into()]);
            assert!(ui.get_link().is_empty());
        };
        field("Font size");
        type_letter(&ui, "3");
        look_up();
        type_letter(&ui, "6");
        press(&ui, &[Key::Return.into()]);
        assert_eq!(ui.get_selection().size, 36.);

        field("Rotation");
        type_letter(&ui, "2");
        look_up();
        type_letter(&ui, "5");
        press(&ui, &[Key::Return.into()]);
        assert_eq!(ui.get_selection().angle, 25.);

        // One that is left for another place is dropped, as before.
        field("Font size");
        type_letter(&ui, "9");
        front(&ui, false);
        front(&ui, true);
        ui.invoke_focus_canvas();
        wait(1);
        assert_eq!(ui.get_selection().size, 36.);
        field("Font size");
        press(&ui, &[Key::Return.into()]);
        assert_eq!(ui.get_selection().size, 36.);
        ui.hide().unwrap();
    }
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
                press(&ui, &[Key::F1.into()]);
                open_online(&ui);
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
            for held in [Key::Control, Key::Shift, Key::Alt] {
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
    for held in [Key::Control, Key::Shift, Key::Alt] {
        press(&ui, &[held.into(), Key::F1.into()]);
        assert!(!shows::<HelpWindow>(), "{held:?}+F1 in the command field");
    }
    works("the command field");
    assert!(open(&ui));
    press(&ui, &[Key::Control.into(), ",".into()]);
    assert!(shows::<SettingsWindow>(), "Ctrl+, in the command field");
}
