// SPDX-License-Identifier: MPL-2.0
//! Strikethrough, the highlight colour and exact sizes are read, edited, drawn
//! and saved, and the parts of a text that nobody touched stay as they are.
use samples::{Page, Parts, deck, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2, Item, PresetPathFill,
    edit::{
        Arrived, DeckSession, Design, ElementKind, ShapeKind, SlideAspect, TextParagraph, TextRun,
    },
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
#[path = "common/package.rs"]
mod package;
#[allow(dead_code)]
mod samples;
use package::Package;

const SLIDE: &str = "ppt/slides/slide1.xml";
const YELLOW: [u8; 4] = [0xff, 0xff, 0, 255];
const PINK: [u8; 4] = [0xff, 0, 0xff, 255];
const MARKED: &str = r#"<a:rPr lang="en-US" sz="1050" u="sng" strike="sngStrike"><a:solidFill><a:srgbClr val="1D4ED8"/></a:solidFill><a:highlight><a:srgbClr val="FFFF00"/></a:highlight><a:latin typeface="Quay"/><a:cs typeface="Marsa"/></a:rPr>"#;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

/// A marked text beside a plain one, on one line.
fn file() -> Parts {
    let line = format!(
        r#"<a:p><a:r>{MARKED}<a:t>Port ميناء</a:t></a:r><a:r><a:rPr lang="en-US" sz="1800"/><a:t> open</a:t></a:r></a:p>"#
    );
    let page = Page {
        name: "marks",
        objects: shape(2, [60, 60, 600, 300], "", &line),
        ..Default::default()
    };
    deck(&write_pptx_bytes(&blank()).unwrap(), &[page])
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn save(name: &str, s: &DeckSession) -> Parts {
    let bytes = write_pptx_bytes(s).unwrap();
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
    }
    unzip(&bytes)
}

fn runs(s: &DeckSession, element: usize) -> Vec<TextRun> {
    match &s.slides()[0].elements[element].kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs[0].runs.clone(),
        other => panic!("{other:?}"),
    }
}

/// The box of the letters of each run on the first slide, as they are drawn.
/// The font of the tests has only an I.
fn letters(s: &DeckSession) -> Vec<[f32; 4]> {
    let slide = s.to_deck().unwrap().slide(0).unwrap();
    slide
        .page
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Shape(shape) if shape.role == PresetPathFill::None => {
                let at = shape.path.bounds();
                Some([at.left(), at.top(), at.right(), at.bottom()])
            }
            _ => None,
        })
        .collect()
}

fn change(s: &mut DeckSession, edit: impl Fn(&mut TextRun)) {
    change_in(s, 0, edit);
}

fn change_in(s: &mut DeckSession, element: usize, edit: impl Fn(&mut TextRun)) {
    let element = &s.slides()[0].elements[element];
    let id = element.id;
    let ElementKind::Shape { paragraphs, .. } = &element.kind else {
        panic!()
    };
    let mut lines = paragraphs.clone();
    lines
        .iter_mut()
        .flat_map(|line| &mut line.runs)
        .for_each(edit);
    s.set_shape_paragraphs(0, id, lines).unwrap();
}

#[test]
fn exact_spacing_survives_both_formats_and_history() {
    let mut input = file();
    let xml =
        text(&input, SLIDE).replace(MARKED, &MARKED.replace("<a:rPr ", r#"<a:rPr spc="135" "#));
    input.insert(SLIDE.into(), xml.into_bytes());
    let mut session = read(&input);
    let values = |s: &DeckSession| runs(s, 0).iter().map(|run| run.spacing).collect::<Vec<_>>();
    assert_eq!(values(&session), [135, 0]);
    change(&mut session, |run| run.spacing = -80);
    assert_eq!(values(&session), [-80, -80]);
    assert!(session.undo());
    assert_eq!(values(&session), [135, 0]);
    let odp = |s: &DeckSession| unzip(&shara2e7_core::write::write_odp_bytes(s, None).unwrap());
    let original = odp(&session);
    assert!(text(&original, "content.xml").contains(r#"fo:letter-spacing="1.35pt""#));
    assert_eq!(values(&read(&original)), [135, 0]);
    assert!(session.redo());
    let condensed = odp(&session);
    assert!(text(&condensed, "content.xml").contains(r#"fo:letter-spacing="-0.8pt""#));
    let again = read(&condensed);
    assert!(values(&again).iter().all(|v| *v == -80));
    let pptx = save("exact-spacing.pptx", &again);
    assert!(text(&pptx, SLIDE).contains(r#"spc="-80""#));
    assert_eq!(values(&read(&pptx)), values(&again));
    change(&mut session, |run| run.spacing = 0);
    assert!(!text(&odp(&session), "content.xml").contains("fo:letter-spacing"));
}

#[test]
fn marks_are_read() {
    let s = read(&file());
    let now = runs(&s, 0);
    assert!(now[0].strike && now[0].underline);
    assert_eq!(now[0].highlight, Some(YELLOW));
    assert!((now[0].font_size - 10.5).abs() < 0.001);
    let last = now.last().unwrap();
    assert!(!last.strike && last.highlight.is_none());
}

#[test]
fn an_edit_writes_only_the_marks_it_changes() {
    // Another setting leaves them alone.
    let mut s = read(&file());
    change(&mut s, |run| run.bold = true);
    let saved = save("marks-bold.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert_eq!(xml.matches("<a:highlight>").count(), 1, "{xml}");
    assert_eq!(xml.matches(r#"strike="sngStrike""#).count(), 1, "{xml}");

    // All of the text gets them, and every value of the file is exact.
    change(&mut s, |run| {
        run.strike = true;
        run.highlight = Some(PINK);
        run.font_size = 12.5;
        run.font.latin = Some("Harbour Sans".into());
    });
    let saved = save("marks-all.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert_eq!(xml.matches(r#"strike="sngStrike""#).count(), 2, "{xml}");
    assert_eq!(xml.matches(r#"sz="1250""#).count(), 2, "{xml}");
    assert_eq!(xml.matches(r#"<a:srgbClr val="FF00FF"/>"#).count(), 2);
    assert!(!xml.contains("FFFF00"), "{xml}");
    let again = read(&saved);
    for run in runs(&again, 0) {
        assert!(run.strike && run.bold);
        assert_eq!(run.highlight, Some(PINK));
        assert_eq!(run.font.latin.as_deref(), Some("Harbour Sans"));
    }
    // The Arabic letters keep their own font.
    assert_eq!(runs(&again, 0)[0].font.arabic.as_deref(), Some("Marsa"));

    // And all of it goes again.
    change(&mut s, |run| {
        run.strike = false;
        run.highlight = None;
    });
    let xml = text(&save("marks-none.pptx", &s), SLIDE);
    assert!(
        !xml.contains("highlight") && !xml.contains("sngStrike"),
        "{xml}"
    );
}

/// Text above and below the line: the exact height of the file stays, only a
/// change is written, and the letters are drawn smaller and higher or lower.
#[test]
fn raised_and_lowered_text() {
    let line = r#"<a:p><a:r><a:rPr lang="en-US" sz="4000"/><a:t>I</a:t></a:r><a:r><a:rPr lang="en-US" sz="4000" baseline="33000"/><a:t>I</a:t></a:r><a:r><a:rPr lang="en-US" sz="4000" baseline="-25000"/><a:t>I</a:t></a:r></a:p>"#;
    let open = |line: &str| {
        let page = Page {
            name: "raised",
            objects: shape(2, [60, 60, 600, 300], "", line),
            ..Default::default()
        };
        read(&deck(&write_pptx_bytes(&blank()).unwrap(), &[page]))
    };
    let mut s = open(line);
    let heights = |s: &DeckSession| runs(s, 0).iter().map(|r| r.baseline).collect::<Vec<_>>();
    assert_eq!(heights(&s), [0, 33_000, -25_000]);

    let letters = letters(&s);
    let [plain, high, low] = &letters[..] else {
        panic!("{letters:?}")
    };
    let height = |[_, top, _, bottom]: &[f32; 4]| bottom - top;
    assert!(high[3] < plain[3] - 5. && height(high) < height(plain) * 0.8);
    assert!(low[3] > plain[3] + 5. && height(low) < height(plain) * 0.8);
    assert!(plain[2] <= high[0] && high[2] <= low[0]);

    change(&mut s, |run| run.italic = true);
    let xml = text(&save("raised-italic.pptx", &s), SLIDE).to_owned();
    assert!(
        xml.contains(r#"baseline="33000""#) && xml.contains(r#"baseline="-25000""#),
        "{xml}"
    );
    assert_eq!(xml.matches("baseline=").count(), 2, "{xml}");
    change(&mut s, |run| run.baseline = 30_000);
    let saved = save("raised-all.pptx", &s);
    assert_eq!(
        text(&saved, SLIDE).matches(r#"baseline="30000""#).count(),
        3
    );
    assert_eq!(heights(&read(&saved)), [30_000; 3]);
    change(&mut s, |run| run.baseline = 0);
    assert_eq!(heights(&read(&save("raised-none.pptx", &s))), [0; 3]);

    // Some files have percents. They stay as they are.
    let mut s = open(&line.replace("-25000", "-25%"));
    assert_eq!(heights(&s), [0, 33_000, -25_000]);
    change(&mut s, |run| run.italic = true);
    let xml = text(&unzip(&write_pptx_bytes(&s).unwrap()), SLIDE).to_owned();
    assert!(xml.contains(r#"baseline="-25%""#), "{xml}");

    // In a file that is built again.
    let mut s = Package::plain().import_apart();
    change(&mut s, |run| run.baseline = -25_000);
    let saved = save("raised-apart.pptx", &s);
    assert_eq!(runs(&read(&saved), 0)[0].baseline, -25_000);
}

/// Letters further apart or closer. Arabic ones keep the value of the file.
#[test]
fn room_between_the_letters() {
    let line = |spacing: &str, text: &str| {
        format!(
            r#"<a:p><a:r><a:rPr lang="en-US" sz="2400"{spacing}/><a:t>{text}</a:t></a:r></a:p>"#
        )
    };
    let objects = [
        ("", "IIII"),
        (r#" spc="600""#, "IIII"),
        (r#" spc="-150""#, "IIII"),
        ("", "ميناء"),
        (r#" spc="600""#, "ميناء"),
    ]
    .iter()
    .enumerate()
    .map(|(i, (spacing, text))| {
        let at = [60, 20 + 100 * i as i32, 600, 80];
        shape(i as u32 + 2, at, "", &line(spacing, text))
    })
    .collect::<String>();
    let open = |objects| {
        let page = Page {
            name: "spacing",
            objects,
            ..Default::default()
        };
        read(&deck(&write_pptx_bytes(&blank()).unwrap(), &[page]))
    };
    // The standard has a value with a unit too, which the validator does not
    // know. It is read, and stays as it is.
    let mut unit = open(objects.replace(r#"spc="-150""#, r#"spc="-1.5pt""#));
    assert_eq!(runs(&unit, 2)[0].spacing, -150);
    change_in(&mut unit, 2, |run| run.italic = true);
    let saved = unzip(&write_pptx_bytes(&unit).unwrap());
    let xml = text(&saved, SLIDE).to_owned();
    assert!(xml.contains(r#"spc="-1.5pt""#), "{xml}");

    let mut s = open(objects);
    let gaps = |s: &DeckSession| {
        (0..5)
            .map(|object| runs(s, object)[0].spacing)
            .collect::<Vec<_>>()
    };
    assert_eq!(gaps(&s), [0, 600, -150, 0, 600]);

    // Three gaps between four letters: 6 points are 8 pixels.
    let letters = letters(&s);
    let [plain, loose, tight, ..] = &letters[..] else {
        panic!("{letters:?}")
    };
    let width = |[left, _, right, _]: &[f32; 4]| right - left;
    assert!(
        (width(loose) - width(plain) - 24.).abs() < 0.1,
        "{letters:?}"
    );
    assert!(
        (width(tight) - width(plain) + 6.).abs() < 0.1,
        "{letters:?}"
    );

    change_in(&mut s, 2, |run| run.italic = true);
    let xml = text(&save("spacing-italic.pptx", &s), SLIDE).to_owned();
    assert!(xml.contains(r#"spc="-150""#), "{xml}");
    change(&mut s, |run| run.spacing = -300);
    let saved = save("spacing-tight.pptx", &s);
    assert!(text(&saved, SLIDE).contains(r#"spc="-300""#));
    assert_eq!(runs(&read(&saved), 0)[0].spacing, -300);
    change(&mut s, |run| run.spacing = 0);
    assert_eq!(runs(&read(&save("spacing-none.pptx", &s)), 0)[0].spacing, 0);

    // In a file that is built again.
    let mut s = Package::plain().import_apart();
    change(&mut s, |run| run.spacing = 300);
    let saved = save("spacing-apart.pptx", &s);
    assert_eq!(runs(&read(&saved), 0)[0].spacing, 300);
}

/// Calibri's stand-in draws "ti" as one letter, which has no room inside.
#[cfg(feature = "bundled-fonts")]
#[test]
fn spaced_letters_are_all_apart() {
    let objects = ["", r#" spc="600""#]
        .iter()
        .enumerate()
        .map(|(i, spacing)| {
            let line = format!(
                r#"<a:p><a:r><a:rPr lang="en-US" sz="2400"{spacing}><a:latin typeface="Carlito"/></a:rPr><a:t>titi</a:t></a:r></a:p>"#
            );
            shape(i as u32 + 2, [60, 20 + 100 * i as i32, 600, 80], "", &line)
        })
        .collect();
    let page = Page {
        name: "ligatures",
        objects,
        ..Default::default()
    };
    let s = read(&deck(&write_pptx_bytes(&blank()).unwrap(), &[page]));
    let letters = letters(&s);
    let [plain, wide] = &letters[..] else {
        panic!("{letters:?}")
    };
    let grown = (wide[2] - wide[0]) - (plain[2] - plain[0]);
    assert!((grown - 24.).abs() < 3., "{letters:?}");
}

/// A copy of a title is not a title, so it has the spacing of the layout.
#[test]
fn a_copied_title_keeps_its_spacing() {
    let mut parts = file();
    let (master, slide) = ("ppt/slideMasters/slideMaster1.xml", SLIDE);
    let xml = text(&parts, master).to_owned();
    let (start, title) = xml.split_once("<p:titleStyle>").unwrap();
    let title = title.replacen("<a:defRPr ", r#"<a:defRPr spc="-150" "#, 1);
    parts.insert(
        master.into(),
        format!("{start}<p:titleStyle>{title}").into_bytes(),
    );
    let xml = text(&parts, slide).to_owned();
    let (start, object) = xml.split_once("<p:sp>").unwrap();
    let object = object.replacen("<p:nvPr/>", r#"<p:nvPr><p:ph type="title"/></p:nvPr>"#, 1);
    assert!(object.contains("<p:ph "), "{xml}");
    parts.insert(slide.into(), format!("{start}<p:sp>{object}").into_bytes());
    let mut s = read(&parts);
    assert_eq!(runs(&s, 0)[0].spacing, -150);
    let title = s.slides()[0].elements[0].id;
    s.duplicate_elements(0, &[title]).unwrap();
    let copy = runs(&read(&save("spacing-copy.pptx", &s)), 1);
    assert!(copy.iter().all(|run| run.spacing == -150), "{copy:?}");
}

/// A file that can't be put together again is written from its objects.
#[test]
fn a_file_built_again_has_the_same_marks() {
    let package = Package::plain().swap(
        SLIDE,
        "</a:solidFill></a:rPr>",
        r#"</a:solidFill><a:highlight><a:srgbClr val="FFFF00"/></a:highlight></a:rPr>"#,
    );
    let mut s = package.import_apart();
    assert_eq!(runs(&s, 0)[0].highlight, Some(YELLOW));
    change(&mut s, |run| run.strike = true);
    let saved = save("marks-apart.pptx", &s);
    let now = runs(&read(&saved), 0);
    assert!(now[0].strike);
    assert_eq!(now[0].highlight, Some(YELLOW));
}

#[test]
fn marks_travel_with_their_text() {
    let from = read(&file());
    let html = from
        .copy_elements(0, &[from.slides()[0].elements[0].id])
        .unwrap()
        .html;
    let mut to = blank();
    let Arrived::Objects(ids) = to.paste(0, &html, Design::Keep).unwrap() else {
        panic!()
    };
    let mut all = to.slides()[0].elements.iter();
    let at = all.position(|el| el.id == ids[0]).unwrap();
    let run = &runs(&read(&save("marks-pasted.pptx", &to)), at)[0];
    assert!(run.strike && run.underline);
    assert_eq!(run.highlight, Some(YELLOW));
}

/// A line without text keeps what is chosen for it, where PowerPoint looks.
#[test]
fn an_empty_line_keeps_its_look() {
    for (name, line) in [
        ("bare", r#"<a:p/>"#),
        (
            "end",
            r#"<a:p><a:endParaRPr lang="en-US" sz="1800"/></a:p>"#,
        ),
        (
            "run",
            r#"<a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t></a:t></a:r></a:p>"#,
        ),
        (
            "runs",
            r#"<a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t></a:t></a:r><a:r><a:rPr lang="ar-EG" b="1"/><a:t></a:t></a:r></a:p>"#,
        ),
    ] {
        let page = Page {
            name: "empty",
            objects: shape(2, [60, 60, 600, 300], "", line),
            ..Default::default()
        };
        let mut s = read(&deck(&write_pptx_bytes(&blank()).unwrap(), &[page]));
        change(&mut s, |run| {
            run.font_size = 40.;
            run.bold = true;
            run.highlight = Some(YELLOW);
        });
        let saved = save(&format!("empty-{name}.pptx"), &s);
        let xml = text(&saved, SLIDE);
        assert!(!xml.contains("<a:r>"), "{name}: {xml}");
        assert_eq!(xml.matches("<a:endParaRPr").count(), 1, "{name}: {xml}");
        let run = &runs(&read(&saved), 0)[0];
        assert!(run.bold && run.font_size == 40., "{name}");
        assert_eq!(run.highlight, Some(YELLOW), "{name}");
    }
}

/// Arabic letters without a font of their own follow the theme, and not the
/// font of the Latin ones.
#[test]
fn a_latin_font_leaves_the_arabic_letters() {
    let mut s = blank();
    let kind = ElementKind::Shape {
        shape: ShapeKind::TextBox,
        fill: None,
        stroke: None,
        paragraphs: vec![TextParagraph::plain("ميناء", 32., true)],
    };
    s.add_element(0, Box2::new(60., 60., 600., 120.), kind)
        .unwrap();
    let drawn = |s: &DeckSession| {
        let slide = s.to_deck().unwrap().slide(0).unwrap();
        format!("{:?}", slide.page.items)
    };
    let before = drawn(&s);
    change(&mut s, |run| run.font.latin = Some("Alexandria".into()));
    assert_eq!(drawn(&s), before);
    let xml = text(&save("fonts-latin-only.pptx", &s), SLIDE);
    assert!(xml.contains(r#"<a:latin typeface="Alexandria"/>"#), "{xml}");
    assert!(!xml.contains("<a:cs "), "{xml}");
}

#[test]
fn a_slide_tells_the_colours_of_its_theme() {
    let mut parts = file();
    let theme = text(&parts, "ppt/theme/theme1.xml").to_owned();
    let start = theme.find("<a:accent2>").unwrap();
    let end = theme.find("</a:accent2>").unwrap();
    let theme = format!(
        r#"{}<a:accent2><a:srgbClr val="123456"/>{}"#,
        &theme[..start],
        &theme[end..]
    );
    parts.insert("ppt/theme/theme1.xml".into(), theme.into_bytes());
    let colours = read(&parts).theme_colors(0);
    assert_eq!(colours[5], [0x12, 0x34, 0x56, 255]);
    // A new presentation has those it is saved with.
    let new = blank();
    let saved = read(&unzip(&write_pptx_bytes(&new).unwrap()));
    assert_eq!(new.theme_colors(0), saved.theme_colors(0));
}

#[test]
fn detailed_marks_survive_rebuild_and_history() {
    let mut s = Package::plain().import_apart();
    change(&mut s, |run| {
        run.strike = true;
        run.underline = true;
        run.effects.double_strike = true;
        run.effects.underline = "wavyDbl";
        run.effects.cap = "small";
        run.effects.fill = Some(PINK);
        run.effects.line = Some(YELLOW);
        run.effects.width = Some(12700);
    });
    let expected = runs(&s, 0)[0].effects;
    assert!(s.undo());
    assert_ne!(runs(&s, 0)[0].effects, expected);
    assert!(s.redo());
    let saved = save("detailed.pptx", &s);
    let xml = text(&saved, SLIDE);
    for token in [
        r#"strike="dblStrike""#,
        r#"u="wavyDbl""#,
        r#"cap="small""#,
        "<a:uLn",
        "<a:uFill>",
    ] {
        assert!(xml.contains(token), "{xml}");
    }
    let mut again = read(&saved);
    assert_eq!(runs(&again, 0)[0].effects, expected);
    change(&mut again, |run| {
        run.effects.cap = "all";
        run.effects.fill = Some(YELLOW);
    });
    assert_eq!(
        runs(&read(&save("recolored.pptx", &again)), 0)[0].effects,
        runs(&again, 0)[0].effects
    );
}

fn one_run() -> DeckSession {
    let page = Page {
        name: "effects",
        objects: shape(
            2,
            [60, 60, 600, 300],
            "",
            r#"<a:p><a:r><a:rPr sz="2400"/><a:t>i</a:t></a:r></a:p>"#,
        ),
        ..Default::default()
    };
    read(&deck(&write_pptx_bytes(&blank()).unwrap(), &[page]))
}

#[test]
fn capitals_change_the_drawing_only() {
    let mut s = one_run();
    change(&mut s, |run| run.effects.cap = "all");
    let full = letters(&s);
    change(&mut s, |run| run.effects.cap = "small");
    let small = letters(&s);
    assert!(small[0][3] - small[0][1] < full[0][3] - full[0][1]);
    let saved = save("small-caps.pptx", &s);
    assert_eq!(runs(&read(&saved), 0)[0].text, "i");
    change(&mut s, |run| {
        run.underline = true;
        run.effects.underline = "dbl";
        run.effects.fill = Some(PINK);
    });
    assert_eq!(letters(&s).len(), small.len() + 2);
}

#[test]
fn double_strike_adds_two_strokes() {
    let mut s = one_run();
    change(&mut s, |run| run.text = "IIII".into());
    let plain = letters(&s).len();
    change(&mut s, |run| {
        run.strike = true;
        run.effects.double_strike = true;
    });
    assert_eq!(letters(&s).len(), plain + 2);
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn spacing_and_caps_leave_joined_arabic_alone() {
    let mut s = one_run();
    change(&mut s, |run| run.text = "ميناء".into());
    let plain = letters(&s);
    assert!(!plain.is_empty());
    change(&mut s, |run| {
        run.spacing = 600;
        run.effects.cap = "small";
    });
    assert_eq!(letters(&s), plain);
}
