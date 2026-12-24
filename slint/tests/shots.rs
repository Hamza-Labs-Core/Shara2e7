// SPDX-License-Identifier: MPL-2.0
//! Pictures of the window as the app starts it, at twice the size, drawn by
//! the software renderer without opening a window:
//! `ONE_WINDOW_SHOTS=<folder> cargo test -p shara2e7-slint --test shots -- --ignored`
use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
use shara2e7_core::edit::{
    DeckSession, ElementKind, ShapeKind, SlideAspect, SlideLayoutKind, TextAlign, TextParagraph,
};
use shara2e7_core::{Box2, Deck};
use shara2e7_slint::{EditorWindow, RecentFiles, editor, launch, open_deck};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalSize};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn settle(ui: &EditorWindow) {
    let end = Instant::now() + Duration::from_secs(60);
    let (mut last, mut since) = (0, Instant::now());
    loop {
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
        let width = ui.get_frame().size().width;
        if width != last {
            (last, since) = (width, Instant::now());
        }
        let imported = !ui.get_read_only() || ui.get_read_only_reason() != 0;
        let rail = (0..ui.get_count()).all(|i| ui.invoke_thumbnail(i).size().width > 0);
        if imported && rail && last > 0 && since.elapsed() > Duration::from_millis(500) {
            return;
        }
        assert!(Instant::now() < end, "the window did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A presentation with no background of its own: text, a coloured box, pale
/// boxes and a table on plain white slides.
fn plain(rtl: bool) -> Deck {
    let t = |ar: &'static str, en: &'static str| if rtl { ar } else { en };
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    for _ in 0..2 {
        deck.add_slide(None, SlideLayoutKind::Blank, rtl).unwrap();
    }
    let text = |text: &str, size: f32, color: [u8; 3], bold: bool| {
        let mut p = TextParagraph::plain(text, size, rtl);
        p.align = if rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        p.runs[0].color = [color[0], color[1], color[2], 255];
        p.runs[0].bold = bold;
        p
    };
    let boxed = |shape, fill: Option<[u8; 3]>, paragraphs| ElementKind::Shape {
        shape,
        fill: fill.map(|c| [c[0], c[1], c[2], 255]),
        stroke: None,
        paragraphs,
    };
    let x = |x: f32, w: f32| if rtl { 960. - x - w } else { x };
    let ink = [31, 41, 55];
    let accent = [194, 65, 12];
    for slide in 0..3 {
        let title = [
            t("خطة موسم القراءة", "Reading season plan"),
            t("الميزانية", "Budget"),
            t("الخطوات التالية", "Next steps"),
        ][slide];
        for (at, kind) in [
            (
                Box2::new(x(60., 840.), 44., 840., 64.),
                boxed(ShapeKind::TextBox, None, vec![text(title, 34., ink, true)]),
            ),
            (
                Box2::new(x(60., 96.), 112., 96., 4.),
                boxed(ShapeKind::Rect, Some(accent), vec![]),
            ),
            (
                Box2::new(x(60., 840.), 136., 840., 84.),
                boxed(
                    ShapeKind::TextBox,
                    None,
                    vec![
                        text(
                            t(
                                "ثماني ورش في أربع مكتبات بين يناير ومارس.",
                                "Eight workshops in four libraries, January to March.",
                            ),
                            18.,
                            [75, 85, 99],
                            false,
                        ),
                        text(
                            t("التسجيل مفتوح للمدارس.", "Schools can register now."),
                            18.,
                            accent,
                            false,
                        ),
                    ],
                ),
            ),
        ] {
            deck.add_element(slide, at, kind).unwrap();
        }
        for (i, (number, label, fill, color)) in [
            ("240", t("طالبًا", "students"), accent, [255; 3]),
            ("8", t("ورش", "workshops"), [255, 237, 213], ink),
            ("4", t("مكتبات", "libraries"), [255, 237, 213], ink),
        ]
        .into_iter()
        .enumerate()
        {
            deck.add_element(
                slide,
                Box2::new(x(60. + 290. * i as f32, 260.), 270., 260., 190.),
                boxed(
                    ShapeKind::RoundRect,
                    Some(fill),
                    vec![
                        text(number, 40., color, true),
                        text(label, 18., color, false),
                    ],
                ),
            )
            .unwrap();
        }
    }
    deck.to_deck().unwrap()
}

/// Six files in two folders, the first one pinned.
fn recent_files(ui: &EditorWindow, arabic: bool) {
    let (names, folders) = if arabic {
        (
            [
                "خطة موسم القراءة.pptx",
                "ميزانية المكتبات.pptx",
                "تقرير الربع الثالث.pptx",
                "خطة الورش.pptx",
                "افتتاح الفرع الجديد.odp",
                "دليل المتطوعين.pptx",
            ],
            ["المكتبات", "التقارير"],
        )
    } else {
        (
            [
                "Reading season plan.pptx",
                "Library budget.pptx",
                "Third quarter report.pptx",
                "Workshop plan.pptx",
                "New branch opening.odp",
                "Volunteer guide.pptx",
            ],
            ["Libraries", "Reports"],
        )
    };
    launch::remember_files(ui, None, None);
    let rows: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| shara2e7_slint::RecentFile {
            name: (*name).into(),
            folder: format!("/home/me/{}", folders[i % 2]).into(),
            pinned: i == 0,
            gone: false,
            opening: false,
        })
        .collect();
    let recent = ui.global::<RecentFiles>();
    // Opening the menu reads the list again: it stays as it is here.
    recent.on_refresh(|| {});
    recent.set_files(std::rc::Rc::new(slint::VecModel::from(rows.clone())).into());
    recent.on_commands(move |base, query, first| {
        let found = (first..).zip(&rows).filter(|(_, row)| {
            maktab_kit::commands::matches(&query, &[row.name.as_str(), row.folder.as_str()])
        });
        let files = found.map(|(id, row)| {
            let text = maktab_kit::recent::Row {
                name: row.name.to_string(),
                folder: row.folder.to_string(),
                pinned: row.pinned,
                gone: row.gone,
                opening: row.opening,
            }
            .line();
            shara2e7_slint::PaletteItem {
                id,
                ar: format!("فتح {text}").into(),
                en: format!("Open {text}").into(),
                keys: "".into(),
            }
        });
        let all: Vec<_> = slint::Model::iter(&base).chain(files).collect();
        std::rc::Rc::new(slint::VecModel::from(all)).into()
    });
}

#[test]
#[ignore = "writes screenshots; needs its own process for the software renderer"]
fn starts() {
    let Some(dir) = std::env::var_os("ONE_WINDOW_SHOTS") else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: false,
        threading: true,
    })))
    .unwrap();
    shara2e7_slint::document_fonts().unwrap();
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
    let limit = shara2e7_core::Deck::from_slides(vec![{
        let deck =
            shara2e7_core::open(&std::fs::read(docs.join("Tideline.pptx")).unwrap()).unwrap();
        let mut slide = (*deck.slide(0).unwrap()).clone();
        slide.truncated = true;
        slide
    }]);
    for (lang, file) in [("ar", "مرافئ.pptx"), ("en", "Tideline.pptx")] {
        let deck = shara2e7_core::open(&std::fs::read(docs.join(file)).unwrap()).unwrap();
        let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        for (name, dark, ui) in [
            ("plain", true, open_deck(plain(lang == "ar"), None).unwrap()),
            (
                "plain",
                false,
                open_deck(plain(lang == "ar"), None).unwrap(),
            ),
            ("white", true, open_deck(plain(lang == "ar"), None).unwrap()),
            ("tools", true, open_deck(plain(lang == "ar"), None).unwrap()),
            ("start", true, editor(blank.clone(), None).unwrap()),
            (
                "file-menu",
                true,
                open_deck(plain(lang == "ar"), None).unwrap(),
            ),
            (
                "file-menu",
                false,
                open_deck(plain(lang == "ar"), None).unwrap(),
            ),
            (
                "recent-search",
                true,
                open_deck(plain(lang == "ar"), None).unwrap(),
            ),
            (
                "recent-search",
                false,
                open_deck(plain(lang == "ar"), None).unwrap(),
            ),
            ("unread-file", true, editor(blank.clone(), None).unwrap()),
            ("unread-file", false, editor(blank, None).unwrap()),
            (
                "missing-file",
                true,
                open_deck(plain(lang == "ar"), None).unwrap(),
            ),
            (
                "missing-file",
                false,
                open_deck(plain(lang == "ar"), None).unwrap(),
            ),
            (
                "file",
                true,
                open_deck(deck.clone(), Some(docs.join(file))).unwrap(),
            ),
            (
                "file",
                false,
                open_deck(deck, Some(docs.join(file))).unwrap(),
            ),
            (
                "reading",
                true,
                open_deck(limit.clone(), Some(docs.join(file))).unwrap(),
            ),
            (
                "about",
                true,
                editor(
                    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
                    None,
                )
                .unwrap(),
            ),
            (
                "question",
                true,
                editor(
                    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
                    None,
                )
                .unwrap(),
            ),
        ] {
            ui.set_ui_rtl(lang == "ar");
            ui.set_dark(dark);
            ui.set_white_page(name == "white");
            ui.set_more_open(name == "tools");
            ui.set_about_open(name == "about");
            let size = LogicalSize::new(1440., 900.);
            ui.window()
                .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
            ui.window().set_size(size.to_physical(2.));
            ui.window().dispatch_event(WindowEvent::Resized { size });
            ui.show().unwrap();
            settle(&ui);
            if name == "unread-file" {
                let file = if lang == "ar" {
                    "ميزانية المكتبات.pptx"
                } else {
                    "Library budget.pptx"
                };
                ui.set_unread_document(file.into());
            }
            if name == "question" {
                // An update waits for the user to save.
                ui.invoke_action(shara2e7_slint::Command::TextBox);
                ui.set_update_asking(true);
                ui.set_update_phase(shara2e7_slint::UpdatePhase::Waiting);
                ui.set_update_cancellable(true);
                ui.set_update_message(
                    if lang == "ar" {
                        "جارٍ الاستعداد للتحديث…"
                    } else {
                        "Getting ready to update…"
                    }
                    .into(),
                );
            }
            if matches!(name, "file-menu" | "recent-search" | "missing-file") {
                recent_files(&ui, lang == "ar");
                match name {
                    "file-menu" => {
                        i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                            &ui,
                            if lang == "ar" { "ملف" } else { "File" },
                        )
                        .next()
                        .unwrap()
                        .invoke_accessible_default_action()
                    }
                    "recent-search" => {
                        ui.invoke_open_palette();
                        let text: slint::SharedString =
                            if lang == "ar" { "خطة" } else { "plan" }.into();
                        ui.window()
                            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                        ui.window()
                            .dispatch_event(WindowEvent::KeyReleased { text });
                    }
                    _ => {
                        let files = ui.global::<RecentFiles>().get_files();
                        let gone = slint::Model::row_data(&files, 1).unwrap();
                        ui.global::<RecentFiles>().set_missing(gone.name);
                    }
                }
            }
            settle(&ui);
            if name == "tools" {
                // Rest on a button for longer than the tooltip delay.
                let label = if lang == "ar" {
                    "شريحة جديدة"
                } else {
                    "New slide"
                };
                let button =
                    i_slint_backend_testing::ElementHandle::find_by_accessible_label(&ui, label)
                        .next()
                        .unwrap();
                let (at, size) = (button.absolute_position(), button.size());
                ui.window().dispatch_event(WindowEvent::PointerMoved {
                    position: slint::LogicalPosition::new(
                        at.x + size.width / 2.,
                        at.y + size.height / 2.,
                    ),
                });
                std::thread::sleep(Duration::from_millis(800));
                settle(&ui);
            }
            let shot = ui.window().take_snapshot().unwrap();
            let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
            pix.data_mut().copy_from_slice(shot.as_bytes());
            let path = Path::new(&dir).join(format!(
                "{name}-{lang}-{}@2x.png",
                if dark { "dark" } else { "light" }
            ));
            std::fs::write(&path, pix.encode_png().unwrap()).unwrap();
            println!("{}", path.display());
            ui.hide().unwrap();
        }
    }
}
