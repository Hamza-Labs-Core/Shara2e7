// SPDX-License-Identifier: MPL-2.0
//! Text in the cells of a table is formatted, drawn and saved like any other,
//! and the cells nobody touched stay as they are in the file.
use samples::{Page, Parts, deck, frame, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, Design, ElementKind, SlideAspect, TextParagraph, TextRun},
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const STYLES: &str = "ppt/tableStyles.xml";
/// "Medium Style 2 - Accent 1", what PowerPoint gives every new table.
const MEDIUM: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
const URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";

fn cell(more: &str, words: &str) -> String {
    let text = if words.is_empty() {
        r#"<a:p><a:endParaRPr lang="en-US"/></a:p>"#.to_owned()
    } else {
        format!(r#"<a:p><a:r><a:rPr lang="en-US" sz="1400"/><a:t>{words}</a:t></a:r></a:p>"#)
    };
    format!(r#"<a:tc{more}><a:txBody><a:bodyPr/><a:lstStyle/>{text}</a:txBody><a:tcPr/></a:tc>"#)
}

/// Three rows of 40 px and three columns of 160 px. The second row starts
/// with a cell over two columns.
fn file(rtl: bool) -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let row = |cells: [String; 3]| format!(r#"<a:tr h="381000">{}</a:tr>"#, cells.concat());
    let rtl = if rtl { r#" rtl="1""# } else { "" };
    let table = format!(
        r#"<a:tbl><a:tblPr firstRow="1" bandRow="1"{rtl}><a:tableStyleId>{MEDIUM}</a:tableStyleId></a:tblPr><a:tblGrid>{}</a:tblGrid>{}{}{}</a:tbl>"#,
        r#"<a:gridCol w="1524000"/>"#.repeat(3),
        row(["Port", "ميناء", "Riders"].map(|words| cell("", words))),
        row([
            cell(r#" gridSpan="2""#, "Both"),
            cell(r#" hMerge="1""#, ""),
            cell("", "20"),
        ]),
        row(["April", "May", ""].map(|words| cell("", words))),
    );
    let page = Page {
        name: "table",
        objects: frame(2, "Ports", [60, 60, 480, 120], URI, &table),
        ..Default::default()
    };
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck(&write_pptx_bytes(&blank).unwrap(), &[page])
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

fn table(s: &DeckSession) -> &ElementKind {
    &s.slides()[0].elements[0].kind
}

fn lines(s: &DeckSession, (row, col): (usize, usize)) -> &Vec<TextParagraph> {
    match table(s) {
        ElementKind::Table { rows, .. } => &rows[row].cells[col].paragraphs,
        other => panic!("{other:?}"),
    }
}

fn run(s: &DeckSession, cell: (usize, usize)) -> TextRun {
    lines(s, cell)[0].runs[0].clone()
}

fn heights(s: &DeckSession) -> Vec<f32> {
    match table(s) {
        ElementKind::Table { rows, .. } => rows.iter().map(|row| row.height).collect(),
        other => panic!("{other:?}"),
    }
}

fn change(
    s: &mut DeckSession,
    (from, to): ((usize, usize), (usize, usize)),
    edit: impl Fn(&mut TextRun),
) {
    let cells = table(s)
        .cells_between(from, to)
        .into_iter()
        .map(|cell| {
            let mut new = lines(s, cell).clone();
            new.iter_mut().flat_map(|p| &mut p.runs).for_each(&edit);
            (cell, new)
        })
        .collect();
    let id = s.slides()[0].elements[0].id;
    s.set_table_cells(0, id, cells).unwrap();
}

#[test]
fn only_the_cells_that_are_chosen_change() {
    let mut s = read(&file(false));
    let before = text(&save("table-same.pptx", &s), SLIDE);
    change(&mut s, ((2, 0), (2, 1)), |run| {
        run.bold = true;
        run.italic = true;
        run.strike = true;
        run.color = [0x1d, 0x4e, 0xd8, 255];
        run.highlight = Some([255, 255, 0, 255]);
        run.font.latin = Some("Harbour Sans".into());
    });
    let saved = save("table-two-cells.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert_eq!(xml.matches(r#"strike="sngStrike""#).count(), 2, "{xml}");
    assert_eq!(xml.matches("<a:highlight>").count(), 2, "{xml}");
    // The first two rows are the very text of the file.
    let head = |xml: &str| xml[..xml.find("April").unwrap()].rfind("<a:tr ").unwrap();
    assert_eq!(xml[..head(&xml)], before[..head(&before)]);
    let again = read(&saved);
    for col in 0..2 {
        assert_eq!(run(&again, (2, col)).highlight, Some([255, 255, 0, 255]));
    }
    // One step takes all of it back.
    s.undo();
    assert!(!run(&s, (2, 0)).bold && !run(&s, (2, 1)).bold);
    assert_eq!(text(&save("table-undone.pptx", &s), SLIDE), before);
}

/// The first row is bold and white because the style of the table says so.
#[test]
fn a_heading_shows_the_look_of_its_style_and_can_lose_it() {
    let own = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" def="{MEDIUM}"><a:tblStyle styleId="{MEDIUM}" styleName="Medium Style 2 - Accent 1"><a:wholeTbl><a:tcTxStyle><a:fontRef idx="minor"><a:prstClr val="black"/></a:fontRef><a:srgbClr val="112233"/></a:tcTxStyle><a:tcStyle><a:tcBdr/></a:tcStyle></a:wholeTbl><a:firstRow><a:tcTxStyle b="on"><a:fontRef idx="minor"><a:prstClr val="black"/></a:fontRef><a:srgbClr val="FFFFFF"/></a:tcTxStyle><a:tcStyle><a:tcBdr/><a:fill><a:solidFill><a:srgbClr val="1D4ED8"/></a:solidFill></a:fill></a:tcStyle></a:firstRow></a:tblStyle></a:tblStyleLst>"#
    );
    for (name, styles, body) in [
        ("builtin", None, [0, 0, 0, 255]),
        ("own", Some(own), [0x11, 0x22, 0x33, 255]),
    ] {
        let mut parts = file(false);
        if let Some(styles) = styles {
            parts.insert(STYLES.into(), styles.into_bytes());
        }
        let mut s = read(&parts);
        let heading = run(&s, (0, 0));
        assert!(heading.bold, "{name}");
        assert_eq!(heading.color, [255; 4], "{name}");
        let other = run(&s, (2, 0));
        assert!(!other.bold, "{name}");
        assert_eq!(other.color, body, "{name}");
        // Black and not bold is said in the file: the style says otherwise.
        change(&mut s, ((0, 0), (0, 0)), |run| {
            run.bold = false;
            run.color = [0, 0, 0, 255];
        });
        let saved = save(&format!("table-heading-{name}.pptx"), &s);
        let again = read(&saved);
        let now = run(&again, (0, 0));
        assert!(!now.bold, "{name}");
        assert_eq!(now.color, [0, 0, 0, 255], "{name}");
        assert!(run(&again, (0, 1)).bold, "{name}");
    }
}

/// White letters are read only from a style that is known to have them.
#[test]
fn a_heading_of_another_style_is_other_text() {
    let grid = "{5940675A-B579-460E-94D1-54222C63F5DA}";
    let light = "{3B4B98B0-60AC-42C2-AFA5-B58CD77FA1E5}";
    let nobody = "{00000000-1111-2222-3333-444444444444}";
    let medium_1 = "{793D81CF-94F2-401A-BA57-92F5A7B2D0C5}";
    for (style, row, column) in [
        (MEDIUM, true, true),
        (medium_1, true, false),
        (grid, false, false),
        (light, false, false),
        (nobody, false, false),
    ] {
        let mut parts = file(false);
        let slide = text(&parts, SLIDE)
            .replace(MEDIUM, style)
            .replace("firstRow=", r#"firstCol="1" firstRow="#);
        parts.insert(SLIDE.into(), slide.into_bytes());
        let s = read(&parts);
        for (cell, white) in [((0, 1), row), ((2, 0), column), ((2, 1), false)] {
            let run = run(&s, cell);
            let color = if white { [255; 4] } else { [0, 0, 0, 255] };
            assert_eq!((run.bold, run.color), (white, color), "{style} {cell:?}");
        }
        // A copy says how it looks, and must not turn white by a guess.
        let id = s.slides()[0].elements[0].id;
        let html = s.copy_elements(0, &[id]).unwrap().html;
        let mut to = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        to.paste(0, &html, Design::Keep).unwrap();
        let saved = save(&format!("table-pasted-{row}-{column}.pptx"), &to);
        let pasted = read(&saved);
        let last = pasted.slides()[0].elements.last().unwrap();
        let ElementKind::Table { rows, .. } = &last.kind else {
            panic!("{:?}", last.kind)
        };
        let heading = &rows[0].cells[1].paragraphs[0].runs[0];
        assert_eq!(heading.color == [255; 4], row, "{style}");
    }
}

#[test]
fn a_row_grows_with_its_text() {
    let mut s = read(&file(false));
    let (was, box_was) = (heights(&s), s.slides()[0].elements[0].bounds);
    change(&mut s, ((2, 0), (2, 0)), |run| run.color = [9, 9, 9, 255]);
    change(&mut s, ((2, 0), (2, 0)), |run| run.font_size = 12.);
    assert_eq!(heights(&s), was);
    change(&mut s, ((2, 0), (2, 0)), |run| run.font_size = 60.);
    let now = heights(&s);
    assert_eq!(now[..2], was[..2]);
    // 60 pt are 80 px, and a line is higher than its letters.
    assert!(now[2] > 80. && now[2] < 200., "{now:?}");
    let bounds = s.slides()[0].elements[0].bounds;
    assert!((bounds.h - box_was.h - (now[2] - was[2])).abs() < 0.01);
    // Arabic letters without a font of their own count too.
    let mut arabic = read(&file(false));
    change(&mut arabic, ((0, 1), (0, 1)), |run| {
        run.font.arabic = None;
        run.font_size = 60.;
    });
    assert!(heights(&arabic)[0] > 80.);
    // Smaller text leaves the row, and undo brings the old one back.
    change(&mut s, ((2, 0), (2, 0)), |run| run.font_size = 12.);
    assert_eq!(heights(&s), now);
    let again = read(&save("table-grown.pptx", &s));
    assert!((heights(&again)[2] - now[2]).abs() < 0.01);
    s.undo();
    s.undo();
    assert_eq!(heights(&s), was);
}

#[test]
fn an_empty_cell_and_a_merged_one() {
    let mut s = read(&file(false));
    change(&mut s, ((2, 2), (2, 2)), |run| run.bold = true);
    // Both places of the merged cell are one cell.
    assert_eq!(table(&s).cells_between((1, 0), (1, 1)), [(1, 0)]);
    // One that reaches out of the box takes the box along.
    assert_eq!(table(&s).cells_between((2, 2), (0, 1)).len(), 8);
    let column = [(0, 0), (0, 1), (1, 0), (2, 0), (2, 1)];
    assert_eq!(table(&s).cells_between((0, 1), (2, 1)), column);
    assert_eq!(table(&s).cells_between((0, 2), (2, 2)).len(), 3);
    change(&mut s, ((1, 1), (1, 1)), |run| run.underline = true);
    let saved = save("table-empty-merged.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert!(!xml.contains("<a:t></a:t>"), "{xml}");
    let again = read(&saved);
    assert!(run(&again, (2, 2)).bold && run(&again, (1, 0)).underline);
    // What is merged away cannot be changed.
    let id = s.slides()[0].elements[0].id;
    let any = vec![((1, 1), vec![TextParagraph::plain("x", 14., false)])];
    assert!(s.set_table_cells(0, id, any).is_err());
    let none = vec![((9, 0), vec![])];
    assert!(s.set_table_cells(0, id, none).is_err());
}

#[test]
fn cells_are_where_they_are_drawn() {
    for (rtl, first, merged) in [(false, 0., 0.), (true, 320., 160.)] {
        let s = read(&file(rtl));
        let place = |cell| {
            let b = table(&s).cell_box(cell).unwrap();
            [b.x, b.y, b.w, b.h]
        };
        assert_eq!(place((0, 0)), [first, 0., 160., 40.]);
        assert_eq!(place((1, 0)), [merged, 40., 320., 40.]);
        assert!(table(&s).cell_box((3, 0)).is_none());
    }
}

/// Space around a paragraph makes its row higher.
#[test]
fn a_row_has_room_for_the_spaces_of_its_text() {
    use shara2e7_core::edit::Space;
    let mut s = read(&file(false));
    let was = heights(&s)[2];
    let mut now = lines(&s, (2, 0)).clone();
    now[0].space.after = Space::Points(9000);
    let id = s.slides()[0].elements[0].id;
    s.set_table_cells(0, id, vec![((2, 0), now)]).unwrap();
    assert!(heights(&s)[2] > was + 50., "{was} {:?}", heights(&s));
    let again = read(&save("table-spaces.pptx", &s));
    assert_eq!(lines(&again, (2, 0))[0].space.after, Space::Points(9000));
}
