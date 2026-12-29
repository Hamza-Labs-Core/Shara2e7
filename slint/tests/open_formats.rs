// SPDX-License-Identifier: MPL-2.0
//! Integration tests for first-class open formats (.odp, .fodp, .otp, .md, .svg, .pdf)
//! in Open, Save, Save As, Export dialogs and the Default Presentation Format preference.

use maktab_kit::{
    files::{self, Answer},
    settings,
};
use shara2e7_core::{
    DeckFormat,
    edit::{DeckSession, SlideAspect, SlideLayoutKind},
};
use shara2e7_slint::{
    DefaultFormat, MaktabSettings, SettingsWindow, default_format, editor, keep_default_format_in,
    launch, open_editor, open_presentation_bytes, set_default_format,
};
use slint::{
    ComponentHandle, SharedString,
    platform::{Key, WindowEvent},
};
use std::{cell::RefCell, path::Path, rc::Rc, sync::Mutex, time::Duration};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn init_backend() {
    thread_local!(static READY: std::sync::Once = const { std::sync::Once::new() });
    READY.with(|once| once.call_once(i_slint_backend_testing::init_no_event_loop));
}

#[test]
fn open_save_and_export_dialogs_expose_open_formats_in_english_and_arabic() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    init_backend();
    set_default_format(DefaultFormat::Pptx);
    let dir = tempfile::tempdir().unwrap();
    let deck =
        DeckSession::new_with_layout(SlideAspect::Widescreen16x9, SlideLayoutKind::Title, false)
            .unwrap();
    let ui = editor(deck, None).unwrap();
    ui.show().unwrap();
    launch::remember_files(&ui, None, Some(dir.path().join("data")));

    let open_calls = Rc::new(RefCell::new(Vec::new()));
    let open_sink = open_calls.clone();
    files::stand_in(move |ask| {
        open_sink.borrow_mut().push(ask.clone());
        Answer::Cancelled
    });

    let save_calls = Rc::new(RefCell::new(Vec::new()));
    let save_sink = save_calls.clone();
    files::stand_in_save(move |save| {
        save_sink.borrow_mut().push(save.clone());
        Answer::Cancelled
    });

    for (rtl, expected_md_word, expected_flat_word) in
        [(false, "Markdown", "Flat XML"), (true, "ماركداون", "مسطح")]
    {
        ui.set_ui_rtl(rtl);

        ui.invoke_ask_files();
        let ask = open_calls.borrow_mut().pop().expect("open dialog asked");
        assert_eq!(
            ask.kinds[0].1,
            ["pptx", "ppt", "pptm", "ppsx", "potx", "odp", "otp"]
        );
        for ext in ["odp", "fodp", "otp", "md", "markdown"] {
            assert!(
                ask.kinds
                    .iter()
                    .any(|(_, exts)| exts.iter().any(|e| e == ext)),
                "missing .{ext} in Open dialog filters (rtl={rtl})"
            );
        }
        assert!(
            ask.kinds
                .iter()
                .any(|(label, _)| label.contains(expected_md_word)),
            "missing localized Markdown label in Open dialog (rtl={rtl})"
        );
        assert!(
            ask.kinds
                .iter()
                .any(|(label, _)| label.contains(expected_flat_word)),
            "missing localized FODP label in Open dialog (rtl={rtl})"
        );

        for export in [false, true] {
            assert!(ui.invoke_ask_place(export));
            let save = save_calls.borrow_mut().pop().expect("save dialog asked");
            for ext in ["pptx", "odp", "fodp", "otp", "md", "svg", "pdf"] {
                assert!(
                    save.kinds
                        .iter()
                        .any(|(_, exts)| exts.iter().any(|e| e == ext)),
                    "missing .{ext} in Save/Export dialog filters (export={export}, rtl={rtl})"
                );
            }
            assert!(
                save.kinds
                    .iter()
                    .any(|(label, _)| label.contains(expected_md_word)),
                "missing localized Markdown label in Save/Export dialog (export={export}, rtl={rtl})"
            );
        }
    }
    ui.hide().unwrap();
}

#[test]
fn default_presentation_format_preference_persists_and_updates_settings_and_save_targets() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    init_backend();
    let dir = tempfile::tempdir().unwrap();
    let pref_dir = dir.path().join("prefs");
    keep_default_format_in(Some(pref_dir.clone()));
    set_default_format(DefaultFormat::Pptx);

    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.show().unwrap();
    launch::remember_files(&ui, None, Some(dir.path().join("recent")));

    let save_calls = Rc::new(RefCell::new(Vec::new()));
    let save_sink = save_calls.clone();
    files::stand_in_save(move |save| {
        save_sink.borrow_mut().push(save.clone());
        Answer::Cancelled
    });

    ui.global::<MaktabSettings>().invoke_open();
    let settings_win = settings::window::<SettingsWindow>().expect("settings window opened");
    assert_eq!(settings_win.get_default_format(), 0);

    // Switch default presentation format to ODP (.odp) via Settings window callback.
    settings_win.invoke_choose_default_format(1);
    assert_eq!(default_format(), DefaultFormat::Odp);
    assert!(Path::new(ui.invoke_default_save_target(false).as_str()).ends_with("Presentation.odp"));
    assert!(Path::new(ui.invoke_default_save_target(true).as_str()).ends_with("Export.odp"));

    assert!(ui.invoke_ask_place(false));
    let odp_save = save_calls.borrow_mut().pop().unwrap();
    assert_eq!(odp_save.name, "Presentation.odp");
    assert_eq!(odp_save.kinds[0].1, ["odp"]);

    // Switch to Markdown (.md) and verify disk persistence reload.
    settings_win.invoke_choose_default_format(2);
    assert_eq!(default_format(), DefaultFormat::Markdown);
    assert!(Path::new(ui.invoke_default_save_target(false).as_str()).ends_with("Presentation.md"));
    keep_default_format_in(Some(pref_dir));
    assert_eq!(default_format(), DefaultFormat::Markdown);

    settings_win.hide().unwrap();
    ui.hide().unwrap();

    // Restore clean in-memory test default.
    keep_default_format_in(None);
    set_default_format(DefaultFormat::Pptx);
}

#[test]
fn editor_saves_exports_and_in_place_updates_odp_fodp_otp_md_svg_and_pdf() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    init_backend();
    set_default_format(DefaultFormat::Pptx);
    let dir = tempfile::tempdir().unwrap();

    let mut deck = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    deck.set_slide_notes(0, "ملاحظة البداية".into()).unwrap();
    deck.add_slide(Some(0), SlideLayoutKind::TitleOnly, false)
        .unwrap();

    let ui = editor(deck, None).unwrap();
    ui.show().unwrap();

    // Export vector SVG and vector PDF without hijacking the open document session.
    let svg_path = dir.path().join("slide1.svg");
    let pdf_path = dir.path().join("deck.pdf");
    assert!(ui.invoke_save_to(svg_path.to_str().unwrap().into(), true));
    assert!(ui.invoke_save_to(pdf_path.to_str().unwrap().into(), true));
    assert!(ui.get_document_path().is_empty());

    let svg_bytes = std::fs::read(svg_path).unwrap();
    assert!(svg_bytes.starts_with(b"<svg"));
    let pdf_bytes = std::fs::read(pdf_path).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-"));

    // Choosing a render-only format (.svg) during close-save exports without discarding unsaved work
    // and resets `closing` to false so the window remains open and interactive.
    ui.on_ask_place(|_| true);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.get_confirm_close());
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    let enter: SharedString = Key::Return.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: enter.clone(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: enter });
    assert!(ui.get_closing() && ui.window().is_visible());

    let close_svg = dir.path().join("during_close.svg");
    ui.invoke_place_chosen(close_svg.to_str().unwrap().into(), false);
    assert!(close_svg.is_file());
    assert!(ui.window().is_visible() && ui.get_dirty() && !ui.get_closing());

    // Save As across .odp, .fodp, .otp, and .md.
    for (filename, expected_fmt) in [
        ("native.odp", DeckFormat::Odp),
        ("flat.fodp", DeckFormat::Fodp),
        ("template.otp", DeckFormat::Otp),
        ("slides.md", DeckFormat::Markdown),
    ] {
        let target = dir.path().join(filename);
        assert!(
            ui.invoke_save_to(target.to_str().unwrap().into(), false),
            "save_to failed for {filename}: {}",
            ui.get_error()
        );
        let raw = std::fs::read(&target).unwrap();
        let parsed = open_presentation_bytes(Some(&target), &raw).unwrap();
        assert_eq!(parsed.source_format(), Some(expected_fmt));
        assert_eq!(parsed.len(), 2);
    }
    ui.hide().unwrap();

    // Reopen .odp, .fodp, and .md and verify in-place Save writes back natively in that format.
    for (filename, expected_fmt) in [
        ("native.odp", DeckFormat::Odp),
        ("flat.fodp", DeckFormat::Fodp),
        ("slides.md", DeckFormat::Markdown),
    ] {
        let path = dir.path().join(filename);
        let initial_bytes = std::fs::read(&path).unwrap();
        let win = open_editor(path.clone(), initial_bytes).unwrap();
        win.show().unwrap();
        assert_eq!(win.get_document_name(), filename);

        let updated_note = format!("Updated in {filename}");
        win.invoke_notes_changed(updated_note.clone().into());
        assert!(win.get_dirty());
        win.invoke_quick_save(true);
        assert!(
            !win.get_dirty(),
            "in-place save failed for {filename}: {} / warning={}",
            win.get_error(),
            win.get_save_warning()
        );

        let saved_bytes = std::fs::read(&path).unwrap();
        if expected_fmt == DeckFormat::Fodp {
            assert!(!saved_bytes.starts_with(b"PK"));
        } else if expected_fmt == DeckFormat::Markdown {
            assert!(std::str::from_utf8(&saved_bytes).unwrap().contains("---"));
        }
        let reopened = open_presentation_bytes(Some(&path), &saved_bytes).unwrap();
        assert_eq!(reopened.source_format(), Some(expected_fmt));
        assert_eq!(reopened.slide(0).unwrap().notes, updated_note);
        win.hide().unwrap();
    }
}
