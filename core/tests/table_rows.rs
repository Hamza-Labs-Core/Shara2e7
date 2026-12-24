// SPDX-License-Identifier: MPL-2.0
//! Rows and columns of an opened table come and go, and the rest of its file
//! stays as it was.
use samples::{Page, Parts, deck, frame, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, ElementKind, Merged, SlideAspect, TableEdit, TextRun},
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const MEDIUM: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
const URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";

fn cell(more: &str, words: &str) -> String {
    format!(
        r#"<a:tc{more}><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1400"/><a:t>{words}</a:t></a:r></a:p></a:txBody><a:tcPr anchor="ctr"/></a:tc>"#
    )
}

/// Four rows of 40 px and three columns of 160 px. "Both" is over two rows
/// and two columns.
fn file(rtl: bool) -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let id = std::cell::Cell::new(0);
    let row = |cells: [String; 3]| {
        id.set(id.get() + 1);
        format!(
            r#"<a:tr h="381000">{}<a:extLst><a:ext uri="{{0D108BD9-81ED-4DB2-BD59-A6C34878D82A}}"><a16:rowId xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main" val="{}"/></a:ext></a:extLst></a:tr>"#,
            cells.concat(),
            id.get()
        )
    };
    let rtl = if rtl { r#" rtl="1""# } else { "" };
    let table = format!(
        r#"<a:tbl><a:tblPr firstRow="1" bandRow="1"{rtl}><a:tableStyleId>{MEDIUM}</a:tableStyleId></a:tblPr><a:tblGrid>{}</a:tblGrid>{}{}{}{}</a:tbl>"#,
        r#"<a:gridCol w="1524000"/>"#.repeat(3),
        row(["Port", "ميناء", "Riders"].map(|words| cell("", words))),
        row([
            cell(r#" rowSpan="2" gridSpan="2""#, "Both"),
            cell(r#" rowSpan="2" hMerge="1""#, ""),
            cell("", "20"),
        ]),
        row([
            cell(r#" gridSpan="2" vMerge="1""#, ""),
            cell(r#" hMerge="1" vMerge="1""#, ""),
            cell("", "30"),
        ]),
        row(["April", "May", "June"].map(|words| cell("", words))),
    );
    let page = Page {
        name: "rows",
        objects: frame(2, "Ports", [60, 60, 480, 160], URI, &table),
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

fn edit(s: &mut DeckSession, edit: TableEdit) {
    let id = s.slides()[0].elements[0].id;
    s.edit_table(0, id, edit).unwrap();
}

fn table(s: &DeckSession) -> &ElementKind {
    &s.slides()[0].elements[0].kind
}

/// The words of each cell, and `<` or `^` for what is merged.
fn words(s: &DeckSession) -> Vec<Vec<String>> {
    let ElementKind::Table { rows, .. } = table(s) else {
        panic!()
    };
    rows.iter()
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| match cell.merged {
                    Merged::Before => "<".into(),
                    Merged::Above => "^".into(),
                    Merged::No => cell.paragraphs.iter().map(|p| p.plain_text()).collect(),
                })
                .collect()
        })
        .collect()
}

fn sizes(s: &DeckSession) -> (Vec<f32>, Vec<f32>) {
    let ElementKind::Table {
        rows, col_widths, ..
    } = table(s)
    else {
        panic!()
    };
    (
        rows.iter().map(|row| row.height).collect(),
        col_widths.clone(),
    )
}

fn first_run(s: &DeckSession, (row, col): (usize, usize)) -> TextRun {
    let ElementKind::Table { rows, .. } = table(s) else {
        panic!()
    };
    rows[row].cells[col].paragraphs[0].runs[0].clone()
}

/// Save, open again, and see the same table.
fn round_trip(name: &str, s: &DeckSession) -> String {
    let saved = save(name, s);
    let again = read(&saved);
    assert_eq!(words(&again), words(s), "{name}");
    let ((rows, columns), (old_rows, old_columns)) = (sizes(&again), sizes(s));
    let near = |a: &[f32], b: &[f32]| {
        assert_eq!(a.len(), b.len(), "{name}");
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01),
            "{name}: {a:?} {b:?}"
        );
    };
    near(&rows, &old_rows);
    near(&columns, &old_columns);
    text(&saved, SLIDE)
}

#[test]
fn new_rows_look_like_the_one_beside_them() {
    let mut s = read(&file(false));
    let before = round_trip("rows-same.pptx", &s);
    edit(
        &mut s,
        TableEdit::AddRows {
            at: 4,
            count: 2,
            like: 3,
        },
    );
    assert_eq!(words(&s)[3], ["April", "May", "June"]);
    assert_eq!(words(&s)[4..], [["", "", ""], ["", "", ""]]);
    assert_eq!(s.slides()[0].elements[0].bounds.h, 240.);
    let xml = round_trip("rows-added.pptx", &s);
    // All that was there is the very text of the file.
    let end = before.find("</a:tbl>").unwrap();
    assert_eq!(
        xml[before.find("<a:tbl>").unwrap()..end],
        before[before.find("<a:tbl>").unwrap()..end]
    );
    assert_eq!(xml.matches(r#"anchor="ctr""#).count(), 18);
    // A number of a row is there once.
    assert_eq!(xml.matches("rowId ").count(), 4);
    s.undo();
    assert_eq!(round_trip("rows-undone.pptx", &s), before);
}

/// Below the heading comes an ordinary row, and what becomes the heading looks
/// like one. The file says nothing about it: the style does.
#[test]
fn a_heading_is_where_the_style_puts_it() {
    let mut s = read(&file(false));
    edit(
        &mut s,
        TableEdit::AddRows {
            at: 1,
            count: 1,
            like: 0,
        },
    );
    assert!(!first_run(&s, (1, 0)).bold);
    round_trip("rows-below-heading.pptx", &s);
    s.undo();
    edit(&mut s, TableEdit::DeleteRows(0..3));
    assert_eq!(words(&s), [["April", "May", "June"]]);
    let heading = first_run(&s, (0, 0));
    assert!(heading.bold);
    assert_eq!(heading.color, [255; 4]);
    let xml = round_trip("rows-new-heading.pptx", &s);
    assert!(!xml.contains(r#" b="1""#), "{xml}");
    assert!(!xml.contains("srgbClr val=\"FFFFFF\""), "{xml}");
    s.undo();
    // One above the heading takes its place.
    edit(
        &mut s,
        TableEdit::AddRows {
            at: 0,
            count: 1,
            like: 0,
        },
    );
    assert!(first_run(&s, (0, 0)).bold);
    assert!(!first_run(&s, (1, 0)).bold);
    round_trip("rows-above-heading.pptx", &s);
}

#[test]
fn a_merged_cell_grows_and_shrinks() {
    let both = |s: &DeckSession| -> Vec<Vec<String>> { words(s)[1..].to_vec() };
    let mut s = read(&file(false));
    assert_eq!(both(&s)[0], ["Both", "<", "20"]);
    assert_eq!(both(&s)[1], ["^", "<", "30"]);
    // Between its rows and between its columns.
    edit(
        &mut s,
        TableEdit::AddRows {
            at: 2,
            count: 1,
            like: 1,
        },
    );
    edit(
        &mut s,
        TableEdit::AddColumns {
            at: 1,
            count: 1,
            like: 0,
        },
    );
    assert_eq!(both(&s)[0], ["Both", "<", "<", "20"]);
    assert_eq!(both(&s)[1], ["^", "<", "<", ""]);
    assert_eq!(both(&s)[2], ["^", "<", "<", "30"]);
    assert_eq!(both(&s)[3], ["April", "", "May", "June"]);
    let xml = round_trip("merged-grown.pptx", &s);
    assert!(xml.contains(r#"rowSpan="3" gridSpan="3""#), "{xml}");
    assert_eq!(xml.matches("<a:gridCol ").count(), 4);
    // Its first row and column go, and its words stay.
    edit(&mut s, TableEdit::DeleteRows(1..2));
    edit(&mut s, TableEdit::DeleteColumns(0..1));
    assert_eq!(both(&s)[0], ["Both", "<", ""]);
    assert_eq!(both(&s)[1], ["^", "<", "30"]);
    round_trip("merged-first-gone.pptx", &s);
    // One place of it is left: an ordinary cell.
    edit(&mut s, TableEdit::DeleteRows(1..2));
    edit(&mut s, TableEdit::DeleteColumns(0..1));
    assert_eq!(
        words(&s),
        [["ميناء", "Riders"], ["Both", "30"], ["May", "June"]]
    );
    let xml = round_trip("merged-gone.pptx", &s);
    for name in ["rowSpan", "gridSpan", "hMerge", "vMerge"] {
        assert!(!xml.contains(name), "{name} {xml}");
    }
    for _ in 0..6 {
        s.undo();
    }
    assert_eq!(both(&s)[0], ["Both", "<", "20"]);
}

#[test]
fn columns_take_room_where_there_is_some() {
    for rtl in [false, true] {
        let mut s = read(&file(rtl));
        let was = s.slides()[0].elements[0].bounds;
        let (width, height) = (s.width(), was.h);
        edit(
            &mut s,
            TableEdit::AddColumns {
                at: 3,
                count: 1,
                like: 2,
            },
        );
        let now = s.slides()[0].elements[0].bounds;
        assert_eq!(now.h, height);
        if rtl {
            // The right side stays, and there is little room at the left.
            assert!((now.x + now.w - was.x - was.w).abs() < 0.01);
            assert!((now.w - 540.).abs() < 0.01, "{now:?}");
        } else {
            assert_eq!((now.x, now.w), (60., 640.));
        }
        round_trip(&format!("column-added-{rtl}.pptx"), &s);
        for _ in 0..6 {
            edit(
                &mut s,
                TableEdit::AddColumns {
                    at: 4,
                    count: 1,
                    like: 3,
                },
            );
        }
        let now = s.slides()[0].elements[0].bounds;
        assert!(now.x > -0.01 && now.x + now.w < width + 0.01, "{now:?}");
        edit(&mut s, TableEdit::DeleteColumns(1..10));
        assert_eq!(words(&s)[0], ["Port"]);
        round_trip(&format!("columns-deleted-{rtl}.pptx"), &s);
    }
}

#[test]
fn sizes_are_exact_and_leave_room_for_the_text() {
    let mut s = read(&file(false));
    edit(&mut s, TableEdit::RowHeight(1..2, Some(90.)));
    edit(&mut s, TableEdit::ColumnWidth(2..3, Some(100.)));
    assert_eq!(sizes(&s).0[..2], [40., 90.]);
    assert_eq!(sizes(&s).1, [160., 160., 100.]);
    let bounds = s.slides()[0].elements[0].bounds;
    assert_eq!((bounds.w, bounds.h), (420., sizes(&s).0.iter().sum()));
    round_trip("sizes.pptx", &s);
    // A line of 14 pt does not fit into 5 px.
    edit(&mut s, TableEdit::RowHeight(3..4, Some(5.)));
    let least = sizes(&s).0[3];
    assert!(least > 20. && least < 40., "{least}");
    edit(&mut s, TableEdit::RowHeight(0..4, None));
    let equal = sizes(&s).0;
    assert!(equal.iter().all(|h| *h == equal[0]), "{equal:?}");
    edit(&mut s, TableEdit::ColumnWidth(0..3, None));
    let equal = sizes(&s).1;
    assert!(equal.iter().all(|w| (w - 140.).abs() < 0.01));
    round_trip("sizes-equal.pptx", &s);
    // Words that no longer fit beside each other make their row higher.
    let mut s = read(&file(false));
    edit(&mut s, TableEdit::ColumnWidth(2..3, Some(16.)));
    assert!(sizes(&s).0[0] > 40.);
}

/// A new cell has the look of the one beside it, and not its link or number.
#[test]
fn a_new_cell_is_empty() {
    let mut parts = file(false);
    let number = r#"<a:p><a:fld id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}" type="slidenum"><a:rPr lang="en-US" sz="1400" i="1"><a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=nextslide"/></a:rPr><a:t>7</a:t></a:fld></a:p>"#;
    let old = r#"<a:p><a:r><a:rPr lang="en-US" sz="1400"/><a:t>April</a:t></a:r></a:p>"#;
    let slide = text(&parts, SLIDE).replace(old, number);
    assert!(slide.contains("slidenum"));
    parts.insert(SLIDE.into(), slide.into_bytes());
    let mut s = read(&parts);
    edit(
        &mut s,
        TableEdit::AddRows {
            at: 4,
            count: 1,
            like: 3,
        },
    );
    let id = s.slides()[0].elements[0].id;
    let xml = round_trip("new-cell-empty.pptx", &s);
    assert_eq!(xml.matches("slidenum").count(), 1, "{xml}");
    s.set_table_cell_text(0, id, 4, 0, "typed".into(), false)
        .unwrap();
    assert!(first_run(&s, (4, 0)).italic);
    let xml = round_trip("new-cell-typed.pptx", &s);
    assert_eq!(xml.matches("slidenum").count(), 1, "{xml}");
    assert_eq!(xml.matches("hlinkClick").count(), 1, "{xml}");
}

#[test]
fn a_new_cell_has_the_letter_spacing_of_the_one_beside_it() {
    let mut parts = file(false);
    let old = r#"sz="1400"/><a:t>May<"#;
    let slide = text(&parts, SLIDE).replace(old, r#"sz="1400" spc="300"/><a:t>May<"#);
    parts.insert(SLIDE.into(), slide.into_bytes());
    let mut s = read(&parts);
    let edit_row = TableEdit::AddRows {
        at: 4,
        count: 1,
        like: 3,
    };
    edit(&mut s, edit_row);
    assert_eq!(first_run(&s, (4, 1)).spacing, 300);
    let xml = round_trip("new-cell-spaced.pptx", &s);
    assert_eq!(xml.matches(r#"spc="300""#).count(), 2, "{xml}");
}

/// Some apps write a width for the table that is not that of its columns. The
/// columns are what is drawn, from the left side of the table.
#[test]
fn the_right_side_stays_when_the_width_of_the_table_is_wrong() {
    let mut parts = file(true);
    let slide = text(&parts, SLIDE);
    let wide = slide.replace(r#"cx="4572000""#, r#"cx="5715000""#);
    assert_ne!(slide, wide);
    parts.insert(SLIDE.into(), wide.into_bytes());
    let mut s = read(&parts);
    let right =
        |s: &DeckSession| s.slides()[0].elements[0].bounds.x + sizes(s).1.iter().sum::<f32>();
    let was = right(&s);
    assert_eq!(was, 540.);
    edit(&mut s, TableEdit::DeleteColumns(2..3));
    assert!((right(&s) - was).abs() < 0.01);
    let again = read(&save("column-deleted-wrong-width.pptx", &s));
    assert!((right(&again) - was).abs() < 0.01);
}

#[test]
fn what_cannot_be_is_refused() {
    let mut s = read(&file(false));
    let id = s.slides()[0].elements[0].id;
    let before = words(&s);
    for wrong in [
        TableEdit::DeleteRows(0..4),
        TableEdit::DeleteColumns(0..3),
        TableEdit::DeleteRows(2..2),
        TableEdit::DeleteRows(3..5),
        TableEdit::AddRows {
            at: 5,
            count: 1,
            like: 0,
        },
        TableEdit::AddRows {
            at: 0,
            count: 253,
            like: 0,
        },
        TableEdit::AddColumns {
            at: 0,
            count: 62,
            like: 0,
        },
        TableEdit::RowHeight(0..1, Some(f32::NAN)),
        TableEdit::ColumnWidth(0..1, Some(1e9)),
    ] {
        assert!(s.edit_table(0, id, wrong.clone()).is_err(), "{wrong:?}");
    }
    assert_eq!(words(&s), before);
    // The same size again is no step.
    edit(&mut s, TableEdit::RowHeight(0..1, Some(40.)));
    assert!(!s.can_undo());
}
