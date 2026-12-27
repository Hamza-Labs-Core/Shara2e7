// SPDX-License-Identifier: MPL-2.0
//! Printing and "Save as PDF" from the editor. The printers only take notes.
use maktab_kit::files::{self, Answer};
use maktab_kit::print::{
    Cancel, Error, Printout, Result, Setup, Source,
    preview::Preview,
    session::Printers,
    setup::{Orientation, Paper as Sized, Scale},
    system::{JobOptions, Printer},
};
use shara2e7_core::{
    Box2, Color, Deck, Item, Path as Shape, TextRun, Transform,
    edit::{DeckSession, SlideAspect, SlideLayoutKind, TextParagraph},
};
use shara2e7_render::{Ink, Pen, Surface, draw_slide};
use shara2e7_slint::print::{self, Desktop, Paper};
use shara2e7_slint::{EditorWindow, PrintState, editor, open_deck};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, PhysicalSize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TIDELINE: &[u8] = include_bytes!("../../docs/Tideline.pptx");
const HARBOURS: &[u8] = include_bytes!("../../docs/مرافئ.pptx");

fn deck(bytes: &[u8]) -> Deck {
    shara2e7_slint::document_fonts().unwrap();
    shara2e7_core::open(bytes).unwrap()
}

fn build(paper: &Paper, setup: &Setup) -> Printout {
    paper.build(setup, &Cancel::default()).unwrap()
}

/// The words of a slide, a paragraph each, without its bullets.
fn words(deck: &Deck, index: usize) -> Vec<String> {
    let slide = deck.slide(index).unwrap();
    let texts = slide
        .paragraphs
        .iter()
        .map(|p| p.text[p.bullet_end..].trim());
    let short = |t: &&str| !t.is_empty() && !t.contains('\n') && t.chars().count() < 24;
    texts.filter(short).map(String::from).collect()
}

/// Keeps the file for other PDF readers, with the text they must find.
fn keep(name: &str, job: &Printout, pages: &[Vec<String>]) {
    let Some(folder) = std::env::var_os("SHARA2E7_PRINT_OUT") else {
        return;
    };
    let folder = PathBuf::from(folder);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name).with_extension("pdf"), &job.pdf).unwrap();
    let mut pages: Vec<String> = pages.iter().map(|lines| lines.join("\n")).collect();
    pages.resize(job.sheets.len(), String::new());
    let text = pages.join("\n\u{c}\n");
    std::fs::write(folder.join(name).with_extension("txt"), text).unwrap();
}

/// Slides are on paper what they are on screen, the same letters in the same
/// places, one sheet each.
#[test]
fn a_page_is_the_slide_on_screen() {
    for (name, bytes) in [("tideline", TIDELINE), ("harbours", HARBOURS)] {
        let deck = deck(bytes);
        let paper = Paper::of(&deck, name);
        // A PDF has sheets as large as the slides.
        let setup = paper.config(false, true).setup;
        let job = build(&paper, &setup);
        assert_eq!(job.sheets.len(), deck.len());
        assert!(!job.partial, "{name} is not whole");
        let pdf = Preview::open(Arc::new(job.pdf.clone())).unwrap();
        for (index, &sheet) in job.sheets.iter().enumerate() {
            let slide = deck.slide(index).unwrap();
            let size = (slide.page.width * 0.75, slide.page.height * 0.75);
            assert!((sheet.0 - size.0).abs() < 0.1 && (sheet.1 - size.1).abs() < 0.1);
            let printed = pdf.page(index, 96. / 72., &Cancel::default()).unwrap();
            let (w, h) = (printed.width, printed.height);
            let shown = shara2e7_render::render(&slide, w.max(h)).unwrap();
            assert!(shown.width().abs_diff(w) <= 1 && shown.height().abs_diff(h) <= 1);
            let (w, h) = (w.min(shown.width()), h.min(shown.height()));
            let shade = |x: u32, y: u32| {
                let p = shown.pixel(x, y).unwrap();
                i32::from(p.red()) + i32::from(p.green()) + i32::from(p.blue())
            };
            let at = |x: u32, y: u32| {
                let i = ((y * printed.width + x) * 4) as usize;
                let rgb = &printed.rgba[i..i + 3];
                rgb.iter().map(|&v| i32::from(v)).sum::<i32>()
            };
            let mut far = 0;
            for y in 2..h - 2 {
                for x in 2..w - 2 {
                    let here = shade(x, y);
                    let near = (y - 2..=y + 2)
                        .flat_map(|y| (x - 2..=x + 2).map(move |x| (x, y)))
                        .map(|(x, y)| (at(x, y) - here).abs())
                        .min()
                        .unwrap();
                    far += u32::from(near > 200);
                }
            }
            let of = w * h;
            assert!(far * 200 < of, "{name} {}: {far} pixels of {of}", index + 1);
        }
        let text: Vec<_> = (0..deck.len()).map(|i| words(&deck, i)).collect();
        assert!(text.iter().flatten().count() > 5, "{name} has text");
        keep(name, &job, &text);
    }
}

#[test]
fn handouts_put_slides_side_by_side() {
    for (name, bytes, arabic) in [("tideline", TIDELINE, false), ("harbours", HARBOURS, true)] {
        let deck = deck(bytes);
        let paper = Paper::of(&deck, name);
        let mut setup = paper.config(arabic, false).setup;
        assert_eq!(setup.paper, Sized::A4);
        // A wide slide takes a wide sheet.
        let slides = build(&paper, &setup);
        assert!(slides.sheets.iter().all(|s| s.0 > s.1));
        for (choice, each) in [(2, 2), (3, 3), (4, 4), (5, 6), (6, 9)] {
            setup.options.insert("what", choice);
            let job = build(&paper, &setup);
            assert_eq!(job.sheets.len(), deck.len().div_ceil(each), "{each} each");
            assert!(job.sheets.iter().all(|s| s.0 < s.1));
            let text: Vec<Vec<String>> = (0..deck.len())
                .collect::<Vec<_>>()
                .chunks(each)
                .map(|slides| slides.iter().flat_map(|&i| words(&deck, i)).collect())
                .collect();
            keep(&format!("{name}-handout-{each}"), &job, &text);
        }
        setup.orientation = Orientation::Landscape;
        assert!(build(&paper, &setup).sheets.iter().all(|s| s.0 > s.1));
        setup.pages = "99".into();
        let cancel = Cancel::default();
        assert_eq!(paper.build(&setup, &cancel), Err(Error::NoPages));
        cancel.cancel();
        setup.pages.clear();
        assert_eq!(paper.build(&setup, &cancel), Err(Error::Cancelled));
    }
}

fn spoken(notes: &str, arabic: bool) -> DeckSession {
    let layout = SlideLayoutKind::TitleAndContent;
    let mut deck =
        DeckSession::new_with_layout(SlideAspect::Widescreen16x9, layout, arabic).unwrap();
    let title = deck.slides()[0].elements[0].id;
    let text = if arabic {
        "خطة الموسم"
    } else {
        "Season plan"
    };
    let line = TextParagraph::plain(text, 32., arabic);
    deck.set_shape_paragraphs(0, title, vec![line]).unwrap();
    deck.set_slide_notes(0, notes.into()).unwrap();
    deck
}

/// Long notes go on over more sheets, and none of their words is lost.
#[test]
fn notes_pages_hold_all_that_is_said() {
    shara2e7_slint::document_fonts().unwrap();
    for (name, arabic, said) in [
        ("notes-en", false, "Greet the guests and thank the crew"),
        ("notes-ar", true, "رحّب بالضيوف واشكر فريق العمل"),
    ] {
        let short = spoken(said, arabic).to_deck().unwrap();
        let paper = Paper::of(&short, name);
        let mut setup = paper.config(arabic, false).setup;
        setup.options.insert("what", 1);
        let job = build(&paper, &setup);
        assert_eq!(job.sheets.len(), 1);
        keep(name, &job, &[vec![said.into(), "1".into()]]);

        let lines: Vec<_> = (1..=120).map(|n| format!("{said} {n}")).collect();
        let long = spoken(&lines.join("\n\n"), arabic).to_deck().unwrap();
        let paper = Paper::of(&long, name);
        let job = build(&paper, &setup);
        assert!(job.sheets.len() >= 5, "{} sheets", job.sheets.len());
        keep(&format!("{name}-long"), &job, &[]);
    }
}

/// Titles are "Slide A", "Slide B" and so on.
fn lettered(count: u8) -> DeckSession {
    shara2e7_slint::document_fonts().unwrap();
    let mut deck = spoken("Said", false);
    for index in 1..usize::from(count) {
        deck.duplicate_slide(index - 1).unwrap();
    }
    for index in 0..count {
        let at = usize::from(index);
        let title = deck.slides()[at].elements[0].id;
        let text = format!("Slide {}", char::from(b'A' + index % 26));
        let line = TextParagraph::plain(&text, 32., false);
        deck.set_shape_paragraphs(at, title, vec![line]).unwrap();
    }
    deck
}

// Put stale fields and a preview-less object on only the second slide.
fn field_deck(replacement: &str) -> Deck {
    use std::io::{Cursor, Read, Write};
    let bytes = shara2e7_core::write::write_pptx_bytes(&lettered(2)).unwrap();
    let mut input = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut part = input.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = Vec::new();
        part.read_to_end(&mut data).unwrap();
        if name == "ppt/slides/slide2.xml" {
            let mut xml = String::from_utf8(data).unwrap();
            let title = xml.find("<a:t>Slide B</a:t>").unwrap();
            let start = xml[..title].rfind("<a:r>").unwrap();
            let end = title + xml[title..].find("</a:r>").unwrap() + "</a:r>".len();
            xml.replace_range(start..end, replacement);
            data = xml.replace("</p:spTree>", r#"<p:graphicFrame><p:xfrm><a:off x="0" y="0"/><a:ext cx="900000" cy="900000"/></p:xfrm><a:graphic><a:graphicData><p:oleObj/></a:graphicData></a:graphic></p:graphicFrame></p:spTree>"#).into_bytes();
        }
        output
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        output.write_all(&data).unwrap();
    }
    deck(&output.finish().unwrap().into_inner())
}

#[test]
fn print_resolves_fields_and_reports_only_selected_objects() {
    let source = field_deck(
        r#"<a:fld type="slidenum"><a:t>99</a:t></a:fld><a:r><a:t> / </a:t></a:r><a:fld type="datetime1"><a:t>old</a:t></a:fld>"#,
    );
    let screen = source.slide(1).unwrap();
    let moved = source.slide_for_print(1, 4).unwrap();
    assert!(moved.paragraphs.iter().any(|p| p.text.contains("5 / ")));
    assert!(Arc::ptr_eq(&screen, &source.slide(1).unwrap()));
    let today = chrono::Local::now().format("%m/%d/%Y").to_string();
    let expected = field_deck(&format!(
        "<a:r><a:t>2</a:t></a:r><a:r><a:t> / </a:t></a:r><a:r><a:t>{today}</a:t></a:r>"
    ));
    let paper = Paper::of(&source, "Fields");
    for pdf in [false, true] {
        let mut setup = paper.config(false, pdf).setup;
        setup.pages = "1".into();
        assert!(build(&paper, &setup).notes.is_empty());
        setup.pages = "2".into();
        let job = build(&paper, &setup);
        assert_eq!(job.notes.len(), 1);
        let (en, ar) = &job.notes[0];
        assert!(en.contains("without a preview picture") && en.contains("skipped"));
        assert!(ar.contains("تخطي") && ar.contains("صورة معاينة"));
        let render = |job: Printout| {
            Preview::open(Arc::new(job.pdf))
                .unwrap()
                .page(0, 1., &Cancel::default())
                .unwrap()
                .rgba
        };
        if pdf {
            keep("live-fields", &job, &[vec![format!("2 / {today}")]]);
        }
        assert!(render(job) == render(build(&Paper::of(&expected, "Fields"), &setup)));
    }
}

#[test]
fn handouts_start_on_the_chosen_side() {
    for arabic in [false, true] {
        let paper = Paper::of(&spoken("", arabic).to_deck().unwrap(), "Order");
        let mut setup = paper.config(!arabic, true).setup;
        setup.options.insert("what", 4);
        for (choice, right) in [(0, arabic), (1, false), (2, true)] {
            setup.options.insert("direction", choice);
            let job = build(&paper, &setup);
            let pdf = Preview::open(Arc::new(job.pdf)).unwrap();
            let page = pdf.page(0, 1., &Cancel::default()).unwrap();
            let mut ink = [0, 0];
            for (i, pixel) in page.rgba.as_chunks::<4>().0.iter().enumerate() {
                if pixel[0] < 180 && pixel[3] > 0 {
                    let x = i % page.width as usize;
                    ink[usize::from(x >= page.width as usize / 2)] += 1;
                }
            }
            assert!(ink[usize::from(right)] > ink[usize::from(!right)]);
        }
    }
}

fn texts(sheets: &[&[&str]]) -> Vec<Vec<String>> {
    let sheet = |lines: &&[&str]| lines.iter().map(|&line| line.into()).collect();
    sheets.iter().map(sheet).collect()
}

#[test]
fn hidden_slides_come_out_only_when_asked_for() {
    let mut deck = lettered(12);
    let label = |deck: &DeckSession| {
        let paper = Paper::of(&deck.to_deck().unwrap(), "hidden");
        let config = paper.config(false, false);
        let extra = config.extras.iter().find(|extra| extra.id == "hidden");
        (extra.map(|e| e.label), config.setup.option("hidden"))
    };
    assert_eq!(label(&deck), (None, 0));
    for (count, english, arabic) in [
        (1, "Print the hidden slide", "طباعة الشريحة المخفية"),
        (2, "Print 2 hidden slides", "طباعة الشريحتين المخفيتين"),
        (3, "Print 3 hidden slides", "طباعة 3 شرائح مخفية"),
        (11, "Print 11 hidden slides", "طباعة 11 شريحة مخفية"),
    ] {
        for index in 0..count {
            deck.set_slide_hidden(index, true).unwrap();
        }
        assert_eq!(label(&deck), (Some((english, arabic)), 0));
        let paper = Paper::of(&deck.to_deck().unwrap(), "hidden");
        // For paper and for a PDF.
        for pdf in [false, true] {
            let mut setup = paper.config(false, pdf).setup;
            assert_eq!(build(&paper, &setup).sheets.len(), 12 - count);
            setup.options.insert("hidden", 1);
            assert_eq!(build(&paper, &setup).sheets.len(), 12);
        }
    }
    // There is nothing else to print.
    deck.set_slide_hidden(11, true).unwrap();
    assert_eq!(label(&deck).1, 1);
}

/// The numbers a user writes, and those on paper, are those of the slides.
#[test]
fn pages_are_named_by_their_slides() {
    let mut deck = lettered(6);
    deck.set_slide_hidden(1, true).unwrap();
    let paper = Paper::of(&deck.to_deck().unwrap(), "numbers").at(4);
    let mut setup = paper.config(false, false).setup;
    setup.pages = "2-4, 6".into();
    let cases: [(usize, &str, &[&[&str]]); 3] = [
        (0, "slides", &[&["Slide C"], &["Slide D"], &["Slide F"]]),
        (
            1,
            "notes",
            &[
                &["Slide C", "Said", "3"],
                &["Slide D", "Said", "4"],
                &["Slide F", "Said", "6"],
            ],
        ),
        (
            2,
            "handouts",
            &[&["Slide C", "3", "Slide D", "4"], &["Slide F", "6"]],
        ),
    ];
    for (what, name, text) in cases {
        setup.options.insert("what", what);
        let job = build(&paper, &setup);
        assert_eq!(job.sheets.len(), text.len(), "{name}");
        assert!(!job.partial && job.notes.is_empty());
        keep(&format!("numbers-{name}"), &job, &texts(text));
    }
    // Only a hidden one was named.
    setup.pages = "2".into();
    let none = paper.build(&setup, &Cancel::default());
    assert_eq!(none, Err(Error::NoPages));

    setup.options.insert("what", 1);
    setup.options.insert("which", 1);
    let job = build(&paper, &setup);
    assert_eq!(job.sheets.len(), 1);
    keep(
        "numbers-current",
        &job,
        &texts(&[&["Slide E", "Said", "5"]]),
    );
}

/// A slide that was changed is written and read again to be drawn. That
/// happens once, and not for every choice in the window.
#[test]
fn a_large_edited_deck_is_built_once() {
    let paper = Paper::of_edited(&lettered(200), "large").unwrap();
    let mut setup = paper.config(false, true).setup;
    let mut times = Vec::new();
    for what in [0, 1, 6, 0] {
        setup.options.insert("what", what);
        let start = Instant::now();
        build(&paper, &setup);
        times.push(start.elapsed());
    }
    if let Some(folder) = std::env::var_os("SHARA2E7_PRINT_OUT") {
        std::fs::create_dir_all(&folder).unwrap();
        let text = format!("200 edited slides, then notes, handouts and slides: {times:?}\n");
        std::fs::write(PathBuf::from(folder).join("times.log"), text).unwrap();
    }
    assert!(times[3] < times[0], "{times:?}");
}

/// At its real size a wide slide is larger than A4. That is told, and not when
/// it fits.
#[test]
fn cut_edges_are_told() {
    let paper = Paper::of(&deck(TIDELINE), "cut");
    let mut setup = paper.config(false, false).setup;
    let told = |setup: &Setup| {
        let notes = build(&paper, setup).notes;
        notes.iter().any(|(en, ar)| {
            en == "The slide is larger than the paper. Its edges are cut off." && ar.contains("تُقصّ")
        })
    };
    assert!(!told(&setup));
    for (scale, cut) in [
        (Scale::Actual, true),
        (Scale::Percent(300), true),
        (Scale::Percent(20), false),
    ] {
        setup.scale = scale;
        assert_eq!(told(&setup), cut, "{scale:?}");
    }
    // Handouts always fit, and so do sheets as large as the slides.
    setup.scale = Scale::Actual;
    setup.options.insert("what", 4);
    assert!(!told(&setup));
    let mut setup = paper.config(false, true).setup;
    setup.scale = Scale::Percent(300);
    assert!(!told(&setup));
}

/// A slide that fails while it is drawn is left out with its number, and the
/// others are printed.
#[test]
fn a_slide_that_cannot_be_drawn_is_left_out() {
    let deck = lettered(3).to_deck().unwrap();
    let sound = Paper::of(&deck, "damaged");
    let paper = Paper::of(&deck, "damaged");
    // Deeper than anything that is drawn.
    let mut slide = (*deck.slide(1).unwrap()).clone();
    let mut item = Item::Placeholder {
        bounds: Box2::new(0., 0., 10., 10.),
        reference: "deep".into(),
    };
    for _ in 0..70 {
        item = Item::Group {
            opacity: 1.,
            transform: Transform::identity(),
            clip: None,
            items: vec![item],
        };
    }
    slide.page.items.push(item);
    paper.replace_slide(1, slide);
    for (what, sheets) in [(0, 2), (1, 2), (2, 1)] {
        let mut setup = paper.config(false, false).setup;
        setup.options.insert("what", what);
        let job = build(&paper, &setup);
        assert_eq!(job.sheets.len(), sheets, "{what}");
        assert!(job.partial);
        let (english, arabic) = &job.notes[0];
        assert_eq!(english, "Slide 2 could not be prepared and is left out.");
        assert!(arabic.contains('2'));
        assert!(build(&sound, &setup).notes.is_empty());
    }
    // Alone it is an error.
    let mut setup = paper.config(false, false).setup;
    setup.pages = "2".into();
    let alone = paper.build(&setup, &Cancel::default());
    assert!(matches!(alone, Err(Error::Document(_))));
}

struct Nowhere;
impl Surface for Nowhere {
    fn push_transform(&mut self, _: Transform) {}
    fn push_clip(&mut self, _: &Shape, _: bool) {}
    fn push_opacity(&mut self, _: f32) {}
    fn pop(&mut self) {}
    fn fill(&mut self, _: &Shape, _: &Ink, _: bool) {}
    fn stroke(&mut self, _: &Shape, _: &Ink, _: &Pen) {}
    fn text(&mut self, _: &TextRun, _: Color) {}
    fn pixels(&mut self, _: &Arc<[u8]>, _: (u32, u32), _: Box2) {}
}

/// Hatching in place of a picture is told before printing.
#[test]
fn a_missing_picture_is_told() {
    let mut slide = (*deck(TIDELINE).slide(0).unwrap()).clone();
    assert!(!draw_slide(&slide, &mut Nowhere, &|| false).unwrap());
    slide.page.items.push(Item::Placeholder {
        bounds: Box2::new(10., 10., 100., 80.),
        reference: "picture".into(),
    });
    assert!(draw_slide(&slide, &mut Nowhere, &|| false).unwrap());
}

static JOBS: Mutex<Vec<(usize, JobOptions)>> = Mutex::new(vec![]);
struct Notes;
impl Printers for Notes {
    fn list(&self) -> Result<Vec<Printer>> {
        Ok(vec![Printer {
            name: "Office".into(),
            title: "Office".into(),
            default: true,
            duplex: true,
            color: true,
        }])
    }
    fn print(&self, job: &Printout, options: &JobOptions, _: &Cancel) -> Result<()> {
        let job = (job.sheets.len(), options.clone());
        JOBS.lock().unwrap().push(job);
        Ok(())
    }
}

fn saved_to() -> PathBuf {
    std::env::temp_dir().join(format!("shara2e7-print-{}.pdf", std::process::id()))
}

fn ctrl_p(ui: &EditorWindow) {
    let send = |event| ui.window().dispatch_event(event);
    send(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    send(WindowEvent::KeyPressed { text: "p".into() });
    send(WindowEvent::KeyReleased { text: "p".into() });
    send(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

fn wait(ui: &EditorWindow, ready: impl Fn(&PrintState<'_>) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    let state = ui.global::<PrintState>();
    loop {
        // The panel comes with the next turn of the event loop.
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
        state.invoke_refresh();
        if ready(&state) {
            return;
        }
        assert!(Instant::now() < end, "never ready");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Escape closes the window and nothing happened.
fn escape(ui: &EditorWindow) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    assert!(!ui.global::<PrintState>().get_open());
}

#[test]
fn ctrl_p_prints_and_saves() {
    i_slint_backend_testing::init_no_event_loop();
    files::stand_in_save(|save| {
        assert_eq!(save.name, "Season.pdf");
        assert_eq!(save.title, "Save as PDF");
        Answer::Files(vec![saved_to()])
    });
    let ui = editor(spoken("", false), None).unwrap();
    ui.window().set_size(PhysicalSize::new(1360, 840));
    ui.show().unwrap();
    ui.set_ui_rtl(false);
    ui.invoke_focus_canvas();
    let state = ui.global::<PrintState>();
    // As the app does it, up to the buttons.
    ctrl_p(&ui);
    assert!(state.get_open());
    wait(&ui, |s| {
        s.get_can_save() && s.get_preview().size().width > 0
    });
    escape(&ui);

    let objects = field_deck("<a:r><a:t>Object</a:t></a:r>");
    for (arabic, notice) in [(true, "صورة معاينة"), (false, "without a preview picture")]
    {
        ui.set_ui_rtl(arabic);
        print::open(
            &ui,
            Paper::of(&objects, "Objects"),
            "Objects.pdf".into(),
            true,
            Desktop {
                printers: || Arc::new(Notes),
            },
        );
        wait(&ui, |s| !s.get_busy() && s.get_notes().contains(notice));
        escape(&ui);
    }

    // From here with printers that only take notes.
    let weak = ui.as_weak();
    ui.on_print(move |pdf| {
        let desktop = Desktop {
            printers: || Arc::new(Notes),
        };
        let paper = Paper::of(&spoken("", false).to_deck().unwrap(), "Season");
        print::open(&weak.unwrap(), paper, "Season.pdf".into(), pdf, desktop);
    });
    ctrl_p(&ui);
    wait(&ui, |s| {
        !s.get_busy() && s.get_can_print() && s.get_preview().size().width > 0
    });
    // Keys go to the window and not to the slides, whoever asks for them.
    ui.invoke_focus_canvas();
    ui.invoke_resume();
    let count = ui.get_count();
    ui.set_dirty(false);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Delete.into(),
    });
    assert!(ui.get_count() == count && !ui.get_dirty());
    state.invoke_write("copies".into(), "2".into());
    state.invoke_print();
    wait(&ui, |s| !s.get_open());
    assert_eq!(ui.get_told(), "Sent to the printer.");
    let jobs = JOBS.lock().unwrap();
    assert_eq!((jobs.len(), jobs[0].0, jobs[0].1.copies), (1, 1, 2));
    assert_eq!(jobs[0].1.title, "Season");
    drop(jobs);

    ctrl_p(&ui);
    wait(&ui, |s| s.get_can_save());
    state.invoke_save();
    wait(&ui, |s| !s.get_open());
    let pdf = std::fs::read(saved_to()).unwrap();
    std::fs::remove_file(saved_to()).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(ui.get_told().starts_with("Saved as "));

    // A question about a link stays in front, and is answered first.
    ui.invoke_focus_canvas();
    ui.set_link("https://example.com/".into());
    ctrl_p(&ui);
    assert!(!state.get_open() && !ui.get_link().is_empty());
    escape(&ui);
    assert!(ui.get_link().is_empty());

    // Closing with unsaved changes asks where the question can be seen.
    ui.set_dirty(true);
    ctrl_p(&ui);
    assert!(state.get_open());
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!state.get_open() && ui.get_confirm_close());
    // And nothing prints over the question.
    ctrl_p(&ui);
    assert!(!state.get_open() && ui.get_confirm_close());

    // Slides that are not editable yet print all the same.
    let ui = open_deck(deck(TIDELINE), None).unwrap();
    ui.show().unwrap();
    assert!(ui.get_read_only());
    ui.invoke_focus_canvas();
    ctrl_p(&ui);
    assert!(ui.global::<PrintState>().get_open());
    escape(&ui);
}

/// The print window at twice the size, in both languages and appearances.
/// Alone in its process, for the renderer.
#[test]
#[ignore = "writes PNG files; set SHARA2E7_PRINT_OUT"]
fn print_window_captures() {
    use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
    let folder = PathBuf::from(std::env::var_os("SHARA2E7_PRINT_OUT").unwrap());
    std::fs::create_dir_all(&folder).unwrap();
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        mock_time: true,
        threading: false,
        renderer_name: Some("software".into()),
    })))
    .unwrap();
    let desktop = || Desktop {
        printers: || Arc::new(Notes),
    };
    for arabic in [false, true] {
        let bytes = if arabic { HARBOURS } else { TIDELINE };
        let ui = open_deck(deck(bytes), None).unwrap();
        ui.set_ui_rtl(arabic);
        let weak = ui.as_weak();
        ui.on_print(move |pdf| {
            let name = if arabic { "مرافئ" } else { "Tideline" };
            let paper = Paper::of(&deck(bytes), name);
            print::open(&weak.unwrap(), paper, "slides.pdf".into(), pdf, desktop());
        });
        ui.show().unwrap();
        let window = ui.window();
        let size = slint::PhysicalSize::new(2720, 1680);
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
        window.set_size(size);
        window.dispatch_event(WindowEvent::Resized {
            size: size.to_logical(2.),
        });
        ui.invoke_focus_canvas();
        ctrl_p(&ui);
        let state = ui.global::<PrintState>();
        for (look, dark) in [("dark", true), ("light", false)] {
            ui.set_dark(dark);
            // Slides in the dark window, a handout in the light one.
            state.invoke_choose("what".into(), if dark { 0 } else { 5 });
            wait(&ui, |s| {
                !s.get_busy() && s.get_can_print() && s.get_preview().size().width > 0
            });
            let shot = ui.window().take_snapshot().unwrap();
            assert_eq!((shot.width(), shot.height()), (2720, 1680));
            let name = format!("window-{}-{look}@2x.png", if arabic { "ar" } else { "en" });
            let file = folder.join(name);
            let mut png = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
            png.data_mut().copy_from_slice(shot.as_bytes());
            std::fs::write(file, png.encode_png().unwrap()).unwrap();
        }
        ui.hide().unwrap();
    }
}

#[test]
fn jump_destinations_use_final_sheets() {
    use shara2e7_core::edit::Hyperlink;
    let mut deck = lettered(7);
    deck.set_slide_hidden(1, true).unwrap();
    let links = [
        Hyperlink::Slide(deck.slides()[5].id),
        Hyperlink::First,
        Hyperlink::Next,
        Hyperlink::Previous,
        Hyperlink::First,
        Hyperlink::Last,
        Hyperlink::Slide(deck.slides()[1].id),
    ];
    for (at, link) in links.into_iter().enumerate() {
        let id = deck.slides()[at].elements[0].id;
        deck.set_shape_link(at, id, link).unwrap();
    }
    let paper = Paper::of_edited(&deck, "jumps").unwrap();
    let mut setup = paper.config(false, true).setup;
    setup.pages = "1-4,6-7".into();
    for (what, expected) in [
        (0, vec![3, 2, 1, 4]),
        (1, vec![3, 2, 1, 4]),
        (2, vec![1, 1, 0, 2]),
    ] {
        setup.options.insert("what", what);
        let job = build(&paper, &setup);
        // The PDFium CI test independently enumerates each page's links.
        let text = String::from_utf8_lossy(&job.pdf);
        let kids = text
            .split_once("/Kids")
            .unwrap()
            .1
            .split_once('[')
            .unwrap()
            .1
            .split_once(']')
            .unwrap()
            .0;
        let pages: Vec<_> = kids.split_ascii_whitespace().step_by(3).collect();
        let targets: Vec<_> = text
            .split("/Dest [")
            .skip(1)
            .filter_map(|dest| {
                let (id, rest) = dest.split_once(' ')?;
                if !rest.starts_with("0 R /XYZ null null null]") {
                    return None;
                }
                Some(pages.iter().position(|&page| page == id).unwrap())
            })
            .collect();
        assert_eq!(targets, expected);
        if let Some(folder) = std::env::var_os("SHARA2E7_PRINT_OUT") {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                PathBuf::from(folder).join(format!("links-{what}.bin")),
                job.pdf,
            )
            .unwrap();
        }
    }
}
