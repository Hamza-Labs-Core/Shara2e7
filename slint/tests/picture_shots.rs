// SPDX-License-Identifier: MPL-2.0
//! Pictures of the picture tools, at twice the size, drawn by the software
//! renderer without opening a window:
//! `PICTURE_SHOTS=<folder> cargo test -p shara2e7-slint --test picture_shots -- --ignored`
use i_slint_backend_testing::{ElementHandle, TestingBackend, TestingBackendOptions};
use shara2e7_slint::{EditorWindow, open_deck};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Global, LogicalPosition, LogicalSize};
use std::{
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn settle(ui: &EditorWindow) {
    let end = Instant::now() + Duration::from_secs(60);
    let (mut epoch, mut since) = (-1, Instant::now());
    loop {
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
        if ui.get_epoch() != epoch {
            (epoch, since) = (ui.get_epoch(), Instant::now());
        }
        let imported = !ui.get_read_only() || ui.get_read_only_reason() != 0;
        let rail = (0..ui.get_count()).all(|i| ui.invoke_thumbnail(i).size().width > 0);
        if imported
            && rail
            && ui.get_frame().size().width > 0
            && since.elapsed() > Duration::from_millis(1500)
        {
            return;
        }
        assert!(Instant::now() < end, "the window did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(ui: &EditorWindow, label: &str) {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.size().width > 0.)
        .unwrap_or_else(|| panic!("no {label}"))
        .invoke_accessible_default_action();
}

fn escape(ui: &EditorWindow) {
    let text: slint::SharedString = slint::platform::Key::Escape.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn shoot(ui: &EditorWindow, dir: &Path, name: &str) {
    for dark in [true, false] {
        ui.set_dark(dark);
        settle(ui);
        let shot = ui.window().take_snapshot().unwrap();
        let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
        pix.data_mut().copy_from_slice(shot.as_bytes());
        let theme = if dark { "dark" } else { "light" };
        std::fs::write(
            dir.join(format!("{name}-{theme}@2x.png")),
            pix.encode_png().unwrap(),
        )
        .unwrap();
    }
}

fn window(deck: shara2e7_core::Deck, source: Option<PathBuf>, lang: &str) -> EditorWindow {
    let ui = open_deck(deck, source).unwrap();
    ui.set_ui_rtl(lang == "ar");
    ui.set_more_open(true);
    let size = LogicalSize::new(1440., 900.);
    ui.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
    ui.window().set_size(size.to_physical(2.));
    ui.window().dispatch_event(WindowEvent::Resized { size });
    ui.show().unwrap();
    settle(&ui);
    ui
}

/// The chart page of a designed deck, with the shaded bars and the arrows
/// that someone adds to it in PowerPoint.
fn decorated(file: &[u8], rtl: bool) -> Vec<u8> {
    let mut from = zip::ZipArchive::new(Cursor::new(file)).unwrap();
    let mut to = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..from.len() {
        let mut part = from.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if name == "ppt/slides/slide4.xml" {
            let mut xml = String::from_utf8(data).unwrap();
            for (color, end) in [
                ("FF801F", "C2410C"),
                ("FFBA75", "EA8A3A"),
                ("FFDBAD", "E9B872"),
            ] {
                let bar = xml.find(r#"cy="342900""#).unwrap();
                let solid = format!(r#"<a:solidFill><a:srgbClr val="{color}"/></a:solidFill>"#);
                let at = bar + xml[bar..].find(&solid).unwrap();
                let angle = if rtl { 10800000 } else { 0 };
                xml.replace_range(
                    at..at + solid.len(),
                    &format!(
                        r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="{end}"/></a:gs><a:gs pos="100000"><a:srgbClr val="{color}"/></a:gs></a:gsLst><a:lin ang="{angle}" scaled="0"/></a:gradFill>"#
                    ),
                );
            }
            let (x, flip) = if rtl {
                (7213600, r#" flipH="1""#)
            } else {
                (4470400, "")
            };
            let arrows: String = [3155950, 4514850, 5873750]
                .iter()
                .enumerate()
                .map(|(i, y)| {
                    format!(
                        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="{}" name="{}"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm{flip}><a:off x="{x}" y="{y}"/><a:ext cx="495300" cy="0"/></a:xfrm><a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom><a:ln w="28575"><a:solidFill><a:srgbClr val="C2CCDB"/></a:solidFill><a:tailEnd type="triangle"/></a:ln></p:spPr></p:cxnSp>"#,
                        90 + i,
                        if rtl { "سهم الوجهة" } else { "Route arrow" },
                    )
                })
                .collect();
            data = xml
                .replace("</p:spTree>", &(arrows + "</p:spTree>"))
                .into_bytes();
        }
        to.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        to.write_all(&data).unwrap();
    }
    to.finish().unwrap().into_inner()
}

/// A slide with things the editor has no tools for: it stays editable, and
/// they stay what they are.
fn kept(dir: &Path, docs: &Path) {
    for (lang, file, x) in [("ar", "مرافئ.pptx", 7400.), ("en", "Tideline.pptx", 4700.)] {
        let source = docs.join(file);
        let bytes = decorated(&std::fs::read(&source).unwrap(), lang == "ar");
        let ui = window(shara2e7_core::open(&bytes).unwrap(), Some(source), lang);
        assert!(!ui.get_read_only());
        ui.invoke_navigate(3);
        settle(&ui);
        ui.invoke_sweep(x / 9.525 - 40., 300., 90., 60., false);
        assert!(ui.get_selection().kept == shara2e7_slint::Kept::Connector);
        shoot(&ui, dir, &format!("kept-{lang}"));
        // The line about fonts that are not on this computer.
        let names = ["Sakkal Majalla", "Georgia"].map(slint::SharedString::from);
        ui.set_missing_fonts(slint::ModelRc::from(names));
        shoot(&ui, dir, &format!("fonts-{lang}"));
        ui.hide().unwrap();
    }
}

/// The marks of a text, the list of fonts and the colour dialog.
fn text_format(dir: &Path, docs: &Path) {
    use shara2e7_slint::{Command, TextFormat};
    for (lang, file, words) in [
        ("ar", "مرافئ.pptx", "المدّ العالي في Tideline"),
        ("en", "Tideline.pptx", "High tide at مرافئ"),
    ] {
        let source = docs.join(file);
        let deck = shara2e7_core::open(&std::fs::read(&source).unwrap()).unwrap();
        let ui = window(deck, Some(source), lang);
        ui.set_inspector_open(true);
        ui.invoke_action(Command::Blank);
        ui.invoke_action(Command::TextBox);
        ui.invoke_text_changed(words.into());
        ui.invoke_bounds(100., 180., 700., 120.);
        ui.invoke_action(Command::Underline);
        ui.invoke_action(Command::Strikethrough);
        for (kind, value) in [
            ("size", "42.5"),
            ("ink", "#0E5A6B"),
            ("highlight", "#FFE27A"),
        ] {
            let format = TextFormat::get(&ui);
            assert_eq!(format.invoke_apply(kind.into(), value.into()), "");
        }
        shoot(&ui, dir, &format!("format-{lang}"));
        ui.invoke_palette_run(if lang == "ar" { 83 } else { 82 });
        shoot(&ui, dir, &format!("font-list-{lang}"));
        ui.invoke_palette_run(77);
        shoot(&ui, dir, &format!("colour-{lang}"));
        // The colour below the pointer, as on Windows.
        let format = TextFormat::get(&ui);
        format.set_screen_follows(true);
        format.on_screen_point(|| shara2e7_slint::ScreenPoint {
            state: 1,
            colour: slint::Color::from_rgb_u8(0x0e, 0x74, 0x90),
        });
        let button = if lang == "ar" {
            "أخذ لون من الشاشة"
        } else {
            "Pick a color from the screen"
        };
        ElementHandle::find_by_accessible_label(&ui, button)
            .find(|e| e.size().width > 0.)
            .unwrap()
            .invoke_accessible_default_action();
        shoot(&ui, dir, &format!("colour-screen-{lang}"));
        // The first one stops looking for a colour.
        escape(&ui);
        // A raised number in a text, without the dialog.
        escape(&ui);
        assert_eq!(ui.get_colouring(), "");
        ui.invoke_action(Command::Blank);
        // Another slide ends the writing, but only after this.
        settle(&ui);
        let area = if lang == "ar" { "120 كم2" } else { "120 km2" };
        ui.invoke_action(Command::TextBox);
        ui.invoke_text_changed(area.into());
        ui.invoke_bounds(100., 180., 400., 90.);
        let format = TextFormat::get(&ui);
        assert_eq!(format.invoke_apply("size".into(), "40".into()), "");
        ui.invoke_write_here();
        settle(&ui);
        let end = area.len() as i32;
        ui.set_part_from(end - 1);
        ui.set_part_to(end);
        ui.invoke_choose_part(end - 1, end);
        ui.invoke_action(Command::Superscript);
        escape(&ui);
        settle(&ui);
        assert!(!ui.get_inline_open());
        shoot(&ui, dir, &format!("raised-{lang}"));
        part_of_text(&ui, dir, lang);
        ui.set_inline_open(false);
        // The letters of a title from tight to very loose.
        ui.invoke_action(Command::Blank);
        for (spacing, y) in [(95, 60.), (96, 150.), (97, 240.), (98, 330.)] {
            ui.invoke_action(Command::TextBox);
            ui.invoke_text_changed("PORT 2026 ميناء".into());
            ui.invoke_bounds(100., y, 640., 80.);
            let format = TextFormat::get(&ui);
            assert_eq!(format.invoke_apply("size".into(), "32".into()), "");
            ui.invoke_palette_run(spacing);
        }
        click(
            &ui,
            if lang == "ar" {
                "تباعد الأحرف"
            } else {
                "Letter spacing"
            },
        );
        shoot(&ui, dir, &format!("spacing-{lang}"));
        escape(&ui);
        ui.invoke_action(Command::Blank);
        settle(&ui);
        // Letters that Calibri's stand-in draws as one, and a number beside
        // joined letters. Each is normal and very loose.
        for (text, spacing, y) in [
            ("Presentation titles", 96, 60.),
            ("Presentation titles", 98, 150.),
            ("ميناء 2026", 96, 240.),
            ("ميناء 2026", 98, 330.),
        ] {
            ui.invoke_action(Command::TextBox);
            ui.invoke_text_changed(text.into());
            ui.invoke_bounds(100., y, 640., 80.);
            let format = TextFormat::get(&ui);
            for (kind, value) in [("size", "32"), ("latin", "Calibri")] {
                assert_eq!(format.invoke_apply(kind.into(), value.into()), "");
            }
            ui.invoke_palette_run(spacing);
        }
        shoot(&ui, dir, &format!("spacing-ligatures-{lang}"));
        lists(&ui, dir, lang);
        paragraphs(&ui, dir, lang);
        spelling(&ui, dir, lang);
        text_boxes(&ui, dir, lang);
        ready_shapes(&ui, dir, lang);
        if lang == "en" {
            every_shape(&ui, dir);
        }
        ui.hide().unwrap();
    }
}

/// Words with a look of their own, and one that is chosen while people write.
fn part_of_text(ui: &EditorWindow, dir: &Path, lang: &str) {
    use shara2e7_slint::{Command, TextFormat};
    let (words, strong, area, chosen) = match lang {
        "ar" => (
            "أعلى مدّ في Tideline عند 11:50\nومساحة الرصيف 420 m2",
            "أعلى مدّ",
            "m2",
            "الرصيف",
        ),
        _ => (
            "High water at مرافئ comes at 11:50\nThe quay has 420 m2",
            "High water",
            "m2",
            "quay",
        ),
    };
    ui.invoke_action(Command::Blank);
    // Another slide ends the writing, but only after this.
    settle(ui);
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed(words.into());
    ui.invoke_bounds(100., 160., 760., 170.);
    let apply = |kind: &str, value: &str| {
        let format = TextFormat::get(ui);
        assert_eq!(format.invoke_apply(kind.into(), value.into()), "");
    };
    apply("size", "36");
    let state = || {
        (
            ui.get_inline_open(),
            ui.get_writing_in(),
            ui.get_on_slide(),
            (ui.get_part_from(), ui.get_part_to()),
            ui.get_error(),
        )
    };
    ui.invoke_write_here();
    assert!(ui.get_written_on_slide(), "{:?}", state());
    settle(ui);
    assert!(ui.get_written_on_slide(), "{:?}", state());
    let choose = |from: usize, to: usize| {
        ui.set_part_from(from as i32);
        ui.set_part_to(to as i32);
        ui.invoke_choose_part(from as i32, to as i32);
    };
    let word = |word: &str| (words.find(word).unwrap(), word.len());
    let (from, count) = word(strong);
    choose(from, from + count);
    ui.invoke_action(Command::Bold);
    apply("ink", "#0E5A6B");
    let (from, count) = word(area);
    choose(from + count - 1, from + count);
    ui.invoke_action(Command::Superscript);
    let (from, count) = word(chosen);
    choose(from, from + count);
    apply("highlight", "#FFE27A");
    assert!(ui.get_written_on_slide(), "{:?}", state());
    shoot(ui, dir, &format!("part-{lang}"));
    // All of it: the buttons say what only some letters have.
    choose(0, words.len());
    shoot(ui, dir, &format!("part-mixed-{lang}"));
    // Nobody writes any more: the formats stay.
    escape(ui);
    settle(ui);
    assert!(!ui.get_inline_open(), "{:?}", state());
    shoot(ui, dir, &format!("part-after-{lang}"));
}

/// A table with a formatted heading and a chosen column.
fn table_text(dir: &Path, docs: &Path) {
    use shara2e7_slint::{Command, TextFormat};
    for (lang, file, words) in [
        (
            "ar",
            "مرافئ.pptx",
            [
                ["الميناء", "الركاب", "الرحلات"],
                ["الإسكندرية", "20,400", "312"],
                ["بورسعيد", "18,150", "276"],
            ],
        ),
        (
            "en",
            "Tideline.pptx",
            [
                ["Harbour", "Riders", "Sailings"],
                ["Alexandria", "20,400", "312"],
                ["Port Said", "18,150", "276"],
            ],
        ),
    ] {
        let source = docs.join(file);
        let deck = shara2e7_core::open(&std::fs::read(&source).unwrap()).unwrap();
        let ui = window(deck, Some(source), lang);
        ui.set_inspector_open(true);
        ui.invoke_action(Command::Blank);
        ui.invoke_action(Command::Table);
        ui.invoke_bounds(110., 150., 740., 220.);
        let hit = |row: usize, col: usize| {
            let col = if lang == "ar" { 2 - col } else { col };
            ui.invoke_hit(
                110. + (col as f32 + 0.5) * 740. / 3.,
                150. + (row as f32 + 0.5) * 220. / 3.,
            );
        };
        for (row, cells) in words.iter().enumerate() {
            for (col, text) in cells.iter().enumerate() {
                hit(row, col);
                ui.invoke_text_changed((*text).into());
            }
        }
        let apply = |kind: &str, value: &str| {
            let format = TextFormat::get(&ui);
            assert_eq!(format.invoke_apply(kind.into(), value.into()), "");
        };
        ui.invoke_choose_cells(3);
        apply("size", "20");
        hit(0, 0);
        ui.invoke_choose_cells(1);
        ui.invoke_action(Command::Bold);
        apply("ink", "#0E5A6B");
        hit(0, 1);
        ui.invoke_choose_cells(2);
        ui.invoke_action(Command::Center);
        shoot(&ui, dir, &format!("table-{lang}"));
        // A row and a column more, and equal widths.
        hit(1, 0);
        ui.invoke_action(Command::RowBelow);
        ui.invoke_text_changed(
            if lang == "ar" {
                "دمياط"
            } else {
                "Damietta"
            }
            .into(),
        );
        ui.invoke_action(Command::ColumnRight);
        ui.invoke_action(Command::EqualColumns);
        ui.invoke_choose_cells(2);
        assert_eq!(ui.get_error(), "");
        shoot(&ui, dir, &format!("table-rows-{lang}"));
        ui.hide().unwrap();
    }
}

/// A side on its way to the width of the other objects, between the rulers and
/// the guides of the user.
fn resizing(ui: &EditorWindow, dir: &Path, lang: &str) {
    use shara2e7_slint::Command;
    ui.invoke_action(Command::Blank);
    for (shape, [x, y, w, h]) in [
        (Command::Rounded, [100., 90., 200., 130.]),
        (Command::Arrow, [380., 90., 200., 130.]),
        (Command::Ellipse, [660., 300., 160., 150.]),
    ] {
        ui.invoke_action(shape);
        ui.invoke_bounds(x, y, w, h);
        if shape == Command::Arrow {
            ui.invoke_action(Command::FlipAcross);
        }
    }
    ui.invoke_toggle_guides();
    ui.invoke_add_guide(true, 100.);
    ui.set_ruler(true);
    settle(ui);
    // Where the slide is in the window.
    let top = ui.get_workspace_y() + 90.;
    let (left, right) = (224., if ui.get_inspector_open() { 244. } else { 0. });
    let (w, h) = (1440. - left - right, 900. - top - 32. - 56.);
    let (page_w, page_h) = (ui.get_page_width(), ui.get_page_height());
    let unit = ((w - (w * 0.22f32).min(256.)) / page_w).min((h - 80.) / page_h);
    let left = if lang == "ar" { right } else { left };
    let at = |x: f32, y: f32| {
        let x = left + (w - page_w * unit) / 2. + x * unit;
        LogicalPosition::new(x, top + (h - page_h * unit) / 2. + y * unit)
    };
    let button = PointerEventButton::Left;
    let (from, to) = (at(820., 375.), at(858., 375.));
    for event in [
        WindowEvent::PointerMoved { position: from },
        WindowEvent::PointerPressed {
            position: from,
            button,
        },
        WindowEvent::PointerMoved { position: to },
    ] {
        ui.window().dispatch_event(event);
    }
    shoot(ui, dir, &format!("guides-{lang}"));
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button,
    });
    assert_eq!(ui.get_selection().w, 200., "as wide as the others");
    ui.set_ruler(false);
    ui.invoke_toggle_guides();
}

#[test]
#[ignore = "writes screenshots; needs its own process for the software renderer"]
fn picture_tools() {
    let Some(dir) = std::env::var_os("PICTURE_SHOTS") else {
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
    kept(Path::new(&dir), &docs);
    for (lang, file) in [("ar", "مرافئ.pptx"), ("en", "Tideline.pptx")] {
        let source = docs.join(file);
        let deck = shara2e7_core::open(&std::fs::read(&source).unwrap()).unwrap();
        // The picture on the slide is a designed page of the same deck.
        let cover = shara2e7_render::render(&deck.slide(0).unwrap(), 1600)
            .unwrap()
            .encode_png()
            .unwrap();
        let picture = Path::new(&dir).join(format!("source-{lang}.png"));
        std::fs::write(&picture, cover).unwrap();
        let ui = window(deck, Some(source), lang);
        ui.invoke_action(shara2e7_slint::Command::Blank);
        assert!(
            ui.invoke_use_picture(picture.to_string_lossy().as_ref().into(), false),
            "{}",
            ui.get_error()
        );
        ui.invoke_describe(
            if lang == "ar" {
                "غلاف عرض مرافئ"
            } else {
                "The cover of the Tideline deck"
            }
            .into(),
        );
        let s = ui.get_selection();
        for name in ["picture", "crop", "objects", "guides", "find"] {
            if name == "objects" {
                ui.set_cropping(false);
                ui.invoke_bounds(80., 90., 380., 260.);
                for (shape, x) in [
                    (shara2e7_slint::Command::Rounded, 500.),
                    (shara2e7_slint::Command::Ellipse, 700.),
                ] {
                    ui.invoke_action(shape);
                    ui.invoke_bounds(x, 200., 170., 110.);
                }
                ui.invoke_sweep(0., 0., 960., 540., false);
                ui.invoke_action(shara2e7_slint::Command::ObjectMiddle);
            }
            if name == "find" {
                let (old, new) = if lang == "ar" {
                    ("مرافئ", "موانئ")
                } else {
                    ("tide", "Harbour")
                };
                ui.invoke_navigate(0);
                ui.set_find_text(old.into());
                ui.set_replace_text(new.into());
                ui.invoke_start_finding(true);
                assert!(ui.get_found_count() > 0);
            }
            if name == "crop" {
                ui.invoke_crop_to(s.left + 90., s.top + 60., s.w - 150., s.h - 100.);
                ui.set_cropping(true);
            }
            if name == "guides" {
                resizing(&ui, Path::new(&dir), lang);
                continue;
            }
            shoot(&ui, Path::new(&dir), &format!("{name}-{lang}"));
        }
        std::fs::remove_file(picture).unwrap();
        ui.hide().unwrap();
    }
    // Last: from here on, slides use the fonts of the computer.
    shara2e7_core::use_installed_fonts();
    shara2e7_core::wait_for_fonts();
    text_format(Path::new(&dir), &docs);
    table_text(Path::new(&dir), &docs);
}

/// Lists with signs, numbers and levels, and the menu for them.
fn lists(ui: &EditorWindow, dir: &Path, lang: &str) {
    use shara2e7_slint::{Command, ListFormat, TextFormat};
    escape(ui);
    ui.invoke_action(Command::Blank);
    settle(ui);
    let (plan, bring) = if lang == "ar" {
        (
            [
                "نجهّز العرض",
                "نجمع الأرقام",
                "نختار الصور",
                "نراجع النص",
                "نقدّمه للفريق",
            ],
            ["الحاسوب", "كتيّب المشروع", "بطاقات الأسماء"],
        )
    } else {
        (
            [
                "Prepare the slides",
                "Collect the figures",
                "Choose the pictures",
                "Check the text",
                "Show it to the team",
            ],
            ["Laptop", "Project booklet", "Name cards"],
        )
    };
    let format = TextFormat::get(ui);
    let list = ListFormat::get(ui);
    let letters = if lang == "ar" {
        "number:arabic2Minus"
    } else {
        "number:alphaLcPeriod"
    };
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed(bring.join("\n").into());
    ui.invoke_bounds(60., 330., 640., 150.);
    assert_eq!(format.invoke_apply("size".into(), "24".into()), "");
    list.invoke_apply("sign:✓".into());
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed(plan.join("\n").into());
    // Arabic lines are higher, and stay above the other list.
    ui.invoke_bounds(60., 30., 640., 285.);
    assert_eq!(format.invoke_apply("size".into(), "24".into()), "");
    list.invoke_apply("number:arabicPeriod".into());
    ui.invoke_write_here();
    settle(ui);
    // The second and the third line go one level down, with letters.
    let from = plan[0].len() as i32 + 1;
    let to = from + (plan[1].len() + 1 + plan[2].len()) as i32;
    ui.set_part_from(from);
    ui.set_part_to(to);
    ui.invoke_choose_part(from, to);
    list.invoke_apply("deeper".into());
    list.invoke_apply(letters.into());
    settle(ui);
    click(
        ui,
        if lang == "ar" {
            "أنماط القوائم"
        } else {
            "List styles"
        },
    );
    shoot(ui, dir, &format!("lists-{lang}"));
    escape(ui);
    ui.set_inline_open(false);
}

/// Lines under misspelled words, the card with what was meant, and the menu
/// with the language.
fn spelling(ui: &EditorWindow, dir: &Path, lang: &str) {
    use nosos_spell::Language;
    use shara2e7_slint::{Command, Spelling, TextFormat};
    Language::Arabic.load();
    Language::English.load();
    let (title, text, menu) = match lang {
        "ar" => (
            "مواعيد السفن في المينااء",
            "تصل السفن الكبيرة مع المدّ العالي.\nراجع جدول Tuesday وTursday قبل الإبحاار.",
            "الإملاء واللغة",
        ),
        _ => (
            "Ship times in the harbuor",
            "Large ships arrive with the high tide.\nAsk the pilot in ميناء المدينة befor you leave.",
            "Spelling and language",
        ),
    };
    ui.invoke_action(Command::Blank);
    for (text, y, size) in [(title, 110., "44"), (text, 260., "28")] {
        ui.invoke_action(Command::TextBox);
        ui.invoke_text_changed(text.into());
        ui.invoke_bounds(120., y, 1000., 110.);
        let format = TextFormat::get(ui);
        assert_eq!(format.invoke_apply("size".into(), size.into()), "");
    }
    settle(ui);
    shoot(ui, dir, &format!("spelling-marks-{lang}"));
    assert_ne!(Spelling::get(ui).get_wave(), "");
    // From the title on.
    ui.invoke_hit(if lang == "ar" { 1000. } else { 200. }, 150.);
    ui.invoke_palette_run(140);
    settle(ui);
    assert!(Spelling::get(ui).get_card().shown);
    shoot(ui, dir, &format!("spelling-card-{lang}"));
    escape(ui);
    click(ui, menu);
    shoot(ui, dir, &format!("spelling-menu-{lang}"));
    escape(ui);
}

/// Text at the top, in the middle and at the bottom, one in two columns and one
/// that is turned, and the menu that sets it.
fn text_boxes(ui: &EditorWindow, dir: &Path, lang: &str) {
    use shara2e7_slint::{Command, ParagraphFormat, TextFormat};
    let (short, long, menu) = match lang {
        "ar" => (
            "سوق المرفأ",
            "يفتح السوق أبوابه عند الفجر، ويصل أول القوارب مع المدّ. تُوزَّع الأكشاك قبل السابعة صباحًا، ويبقى المدخل الشرقي مفتوحًا للشاحنات حتى الظهر.",
            "إعدادات مربع النص",
        ),
        _ => (
            "Harbor market",
            "The market opens at dawn, and the first boats arrive with the tide. Stalls are given out before seven, and the east gate stays open for trucks until noon.",
            "Text box settings",
        ),
    };
    let set = |kind: &str, value: &str| {
        let wrong = ParagraphFormat::get(ui).invoke_apply(kind.into(), value.into());
        assert_eq!(wrong, "");
    };
    ui.invoke_action(Command::Blank);
    for (i, anchor) in ["0", "1", "2"].into_iter().enumerate() {
        ui.invoke_action(Command::Rectangle);
        ui.invoke_text_changed(short.into());
        ui.invoke_bounds(60. + 230. * i as f32, 60., 210., 200.);
        set("box-anchor", anchor);
    }
    ui.invoke_action(Command::Rectangle);
    ui.invoke_text_changed(short.into());
    ui.invoke_bounds(750., 60., 80., 200.);
    set("box-turn", "2");
    ui.invoke_action(Command::Rectangle);
    ui.invoke_text_changed(long.into());
    ui.invoke_bounds(60., 300., 770., 330.);
    let size = TextFormat::get(ui).invoke_apply("size".into(), "24".into());
    assert_eq!(size, "");
    for (kind, value) in [
        ("box-left", "1"),
        ("box-right", "1"),
        ("box-columns", "2"),
        ("box-gap", "1"),
        ("box-anchor", "1"),
        ("box-fit", "1"),
    ] {
        set(kind, value);
    }
    let open = ui.get_inspector_open();
    ui.set_inspector_open(true);
    settle(ui);
    click(ui, menu);
    shoot(ui, dir, &format!("text-box-{lang}"));
    escape(ui);
    ui.set_inspector_open(open);
}

/// Ready shapes with text in them, the yellow handles of one, and the gallery.
fn ready_shapes(ui: &EditorWindow, dir: &Path, lang: &str) {
    use shara2e7_slint::{Command, ReadyShapes, TextFormat};
    let (words, menu, change) = match lang {
        "ar" => (
            ["الوصول", "التفريغ", "السوق", "المدّ العالي", "انتبه للرصيف"],
            "شكل",
            "تغيير الشكل",
        ),
        _ => (
            [
                "Arrival",
                "Unloading",
                "Market",
                "High tide",
                "Mind the quay",
            ],
            "Shape",
            "Change shape",
        ),
    };
    ui.invoke_action(Command::Blank);
    let shapes = ui.global::<ReadyShapes>();
    for (form, text, [x, y, w, h], fill) in [
        ("homePlate", words[0], [60., 70., 260., 110.], "#CFE8E4"),
        ("chevron", words[1], [330., 70., 260., 110.], "#A9D5CE"),
        ("chevron", words[2], [600., 70., 260., 110.], "#7FBFB5"),
        ("wave", "", [60., 400., 260., 90.], "#A9D5CE"),
        ("sun", "", [120., 230., 140., 140.], "#F6D58A"),
        (
            "wedgeRoundRectCallout",
            words[4],
            [600., 260., 260., 110.],
            "#F6D58A",
        ),
        ("star8", words[3], [350., 230., 210., 210.], "#CFE8E4"),
    ] {
        shapes.invoke_insert(form.into());
        ui.invoke_text_changed(text.into());
        ui.invoke_bounds(x, y, w, h);
        for (kind, value) in [("fill", fill), ("stroke", "#0E5A6B"), ("size", "18")] {
            if kind != "size" || !text.is_empty() {
                let wrong = TextFormat::get(ui).invoke_apply(kind.into(), value.into());
                assert_eq!(wrong, "");
            }
        }
    }
    let open = ui.get_inspector_open();
    ui.set_inspector_open(true);
    shoot(ui, dir, &format!("shape-handles-{lang}"));
    click(ui, change);
    shoot(ui, dir, &format!("change-shape-{lang}"));
    escape(ui);
    ui.set_inspector_open(open);
    settle(ui);
    click(ui, menu);
    shoot(ui, dir, &format!("shapes-{lang}"));
    escape(ui);
}

/// All shapes of the gallery in its order, 40 on a slide.
fn every_shape(ui: &EditorWindow, dir: &Path) {
    use shara2e7_slint::{Command, ReadyShapes};
    let open = ui.get_inspector_open();
    ui.set_inspector_open(false);
    let shapes = shara2e7_core::edit::families().iter();
    let shapes: Vec<_> = shapes.flat_map(|family| &family.shapes).collect();
    for (page, shapes) in shapes.chunks(40).enumerate() {
        ui.invoke_action(Command::Blank);
        for (i, named) in shapes.iter().enumerate() {
            ui.global::<ReadyShapes>()
                .invoke_insert(named.shape.id().into());
            let s = ui.get_selection();
            let by = 100. / s.w.max(s.h);
            let (w, h) = (s.w * by, s.h * by);
            let (x, y) = (90. + 157. * (i % 8) as f32, 80. + 140. * (i / 8) as f32);
            ui.invoke_bounds(x - w / 2., y - h / 2., w, h);
        }
        // Nothing is chosen, so that no frame hides anything.
        ui.invoke_sweep(1., 1., 2., 2., false);
        shoot(ui, dir, &format!("all-shapes-{}", page + 1));
    }
    ui.set_inspector_open(open);
}

/// Two texts, one with more space between its lines and paragraphs, and the
/// menu that gives it.
fn paragraphs(ui: &EditorWindow, dir: &Path, lang: &str) {
    use shara2e7_slint::{Command, ParagraphFormat, TextFormat};
    let (text, menu) = match lang {
        "ar" => (
            "يفتح السوق أبوابه عند الفجر، ويصل أول القوارب مع المدّ.\nتُوزَّع الأكشاك قبل السابعة صباحًا.",
            "الفقرة",
        ),
        _ => (
            "The market opens at dawn, and the first boats arrive with the tide.\nStalls are given out before seven.",
            "Paragraph",
        ),
    };
    ui.invoke_action(Command::Blank);
    for (x, spaced) in [(60., false), (660., true)] {
        ui.invoke_action(Command::TextBox);
        ui.invoke_text_changed(text.into());
        ui.invoke_bounds(x, 330., 560., 340.);
        assert_eq!(
            TextFormat::get(ui).invoke_apply("size".into(), "24".into()),
            ""
        );
        let values = [("lines", "1.5"), ("after", "18"), ("first-line", "1.27")];
        for (kind, value) in values.into_iter().filter(|_| spaced) {
            let wrong = ParagraphFormat::get(ui).invoke_apply(kind.into(), value.into());
            assert_eq!(wrong, "");
        }
    }
    settle(ui);
    click(ui, menu);
    shoot(ui, dir, &format!("paragraph-{lang}"));
    escape(ui);
}
