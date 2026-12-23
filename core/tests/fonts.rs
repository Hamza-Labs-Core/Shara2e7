// SPDX-License-Identifier: MPL-2.0
//! The font names of a text, for Latin letters, for Arabic and for East Asian
//! text, are read, edited and saved one by one.
use samples::{Page, Parts, deck, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{Arrived, DeckSession, Design, ElementKind, SlideAspect, TextFont, TextParagraph},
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
const OWN: &str = r#"<a:latin typeface="Quay &amp; Pier"/><a:ea typeface="MS Mincho"/><a:cs typeface="Traditional Arabic"/>"#;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

/// Three lines: one with fonts of its own, one with those of the theme, and
/// one with the heading font of the theme for its Latin letters.
fn file() -> Parts {
    let line = |look: &str| {
        format!(
            r#"<a:p><a:r><a:rPr lang="en-US">{look}</a:rPr><a:t>Port ميناء 港</a:t></a:r></a:p>"#
        )
    };
    let lines = line(OWN) + &line("") + &line(r#"<a:latin typeface="+mj-lt"/>"#);
    let page = Page {
        name: "fonts",
        objects: shape(2, [60, 60, 600, 300], "", &lines),
        ..Default::default()
    };
    let mut parts = deck(&write_pptx_bytes(&blank()).unwrap(), &[page]);
    let mut theme = text(&parts, "ppt/theme/theme1.xml");
    for (tag, latin) in [("majorFont", "Georgia"), ("minorFont", "Palatino Linotype")] {
        let empty = format!(
            r#"<a:{tag}><a:latin typeface="DejaVu Sans"/><a:ea typeface=""/><a:cs typeface=""/></a:{tag}>"#
        );
        assert!(theme.contains(&empty));
        theme = theme.replace(
            &empty,
            &format!(
                r#"<a:{tag}><a:latin typeface="{latin}"/><a:ea typeface="Yu Gothic"/><a:cs typeface=""/><a:font script="Arab" typeface="Sakkal Majalla"/></a:{tag}>"#
            ),
        );
    }
    parts.insert("ppt/theme/theme1.xml".into(), theme.into_bytes());
    parts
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

fn lines(s: &DeckSession, element: usize) -> &[TextParagraph] {
    match &s.slides()[0].elements[element].kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs,
        other => panic!("{other:?}"),
    }
}

fn fonts(s: &DeckSession, element: usize) -> Vec<TextFont> {
    let lines = lines(s, element);
    lines.iter().map(|line| line.runs[0].font.clone()).collect()
}

fn three(latin: &str, arabic: &str, asian: &str) -> TextFont {
    TextFont {
        latin: Some(latin.into()),
        arabic: Some(arabic.into()),
        asian: Some(asian.into()),
    }
}

fn expected() -> [TextFont; 3] {
    [
        three("Quay & Pier", "Traditional Arabic", "MS Mincho"),
        three("Palatino Linotype", "Sakkal Majalla", "Yu Gothic"),
        three("Georgia", "Sakkal Majalla", "Yu Gothic"),
    ]
}

#[test]
fn every_script_has_the_font_the_file_names() {
    let s = read(&file());
    assert_eq!(fonts(&s, 0), expected());
    let font = &expected()[0];
    assert_eq!(font.shown("Port", false), Some("Quay & Pier"));
    assert_eq!(font.shown("ميناء", false), Some("Traditional Arabic"));
    assert_eq!(font.shown("港", false), Some("MS Mincho"));
    // Nothing looks for the fonts of the computer until the app asks.
    assert!(s.missing_fonts().is_empty());
}

/// A file that can't be put together again is written from its objects.
#[test]
fn a_file_built_again_has_the_same_fonts() {
    let package = Package::plain()
        .swap(
            SLIDE,
            "</a:solidFill></a:rPr>",
            &format!("</a:solidFill>{OWN}</a:rPr>"),
        )
        .swap(
            "ppt/theme/theme1.xml",
            r#"<a:minorFont><a:latin typeface="DejaVu Sans"/>"#,
            r#"<a:minorFont><a:latin typeface="Palatino Linotype"/>"#,
        );
    let saved = save("fonts-apart.pptx", &package.import_apart());
    let xml = text(&saved, SLIDE);
    assert!(xml.contains(OWN), "{xml}");
    // The theme is not written, so the text has to name its font.
    assert!(xml.contains(r#"<a:latin typeface="Palatino Linotype"/>"#));
}

#[test]
fn an_edit_keeps_the_fonts_it_does_not_change() {
    let mut s = read(&file());
    let id = s.slides()[0].elements[0].id;
    let mut new = lines(&s, 0).to_vec();
    for line in &mut new {
        line.runs[0].bold = true;
    }
    s.set_shape_paragraphs(0, id, new.clone()).unwrap();
    let saved = save("fonts-bold.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert!(xml.contains(OWN));
    assert_eq!(xml.matches("<a:latin ").count(), 2, "{xml}");
    assert!(xml.contains(r#"typeface="+mj-lt""#));
    assert_eq!(fonts(&read(&saved), 0), expected());

    // Another font for the letters leaves the East Asian one.
    for line in &mut new[..2] {
        line.runs[0].font.set("Alexandria");
    }
    s.set_shape_paragraphs(0, id, new).unwrap();
    let saved = save("fonts-changed.pptx", &s);
    let xml = text(&saved, SLIDE);
    let own = OWN
        .replace("Quay &amp; Pier", "Alexandria")
        .replace("Traditional Arabic", "Alexandria");
    assert!(xml.contains(&own), "{xml}");
    let mut now = expected();
    now[0] = three("Alexandria", "Alexandria", "MS Mincho");
    now[1] = three("Alexandria", "Alexandria", "Yu Gothic");
    assert_eq!(fonts(&read(&saved), 0), now);
}

#[test]
fn fonts_travel_with_their_text() {
    let from = read(&file());
    let html = from
        .copy_elements(0, &[from.slides()[0].elements[0].id])
        .unwrap()
        .html;
    for (design, name) in [(Design::Keep, "keep"), (Design::Target, "target")] {
        let mut to = blank();
        let Arrived::Objects(ids) = to.paste(0, &html, design).unwrap() else {
            panic!()
        };
        let at = |s: &DeckSession| {
            let mut all = s.slides()[0].elements.iter();
            all.position(|el| el.id == ids[0]).unwrap()
        };
        let place = at(&to);
        // With the design of the slide it comes to, text has the font of that
        // slide, and an empty one names none.
        let own = match design {
            Design::Keep => expected()[0].clone(),
            Design::Target => TextFont::default(),
        };
        assert_eq!(fonts(&to, place)[0], own, "{name}");
        let saved = read(&save(&format!("fonts-pasted-{name}.pptx"), &to));
        assert_eq!(fonts(&saved, place)[0], own, "{name}");
        if design == Design::Keep {
            let heading = &fonts(&saved, place)[2];
            assert_eq!(heading.latin.as_deref(), Some("Georgia"));
        }
    }
}
