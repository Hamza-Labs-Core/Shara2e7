// SPDX-License-Identifier: MPL-2.0
//! Cells from a spreadsheet, and the lines of a table that are moved.
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, Grid, GridError, Merged, NARROWEST_COLUMN, SlideAspect,
        TableCell, TableEdit, TableRow,
    },
    write::write_pptx_bytes,
};
use std::io::Write;

#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn page(rows: usize, cells: usize) -> String {
    let row = format!("<tr>{}</tr>", "<TD class=x>1</TD>".repeat(cells));
    let rows = row.repeat(rows);
    format!("Version:0.9\r\n<html><Table border=0>{rows}</Table></html>")
}

fn grid(html: Option<&str>, text: &str) -> Option<Vec<Vec<String>>> {
    let grid = Grid::from_clipboard(html, text).unwrap();
    grid.map(|grid| grid.rows)
}

#[test]
fn a_copy_from_a_spreadsheet_is_read() {
    let html = page(2, 2);
    let rows = grid(Some(&html), "Port\tميناء\r\n20\t\r\n").unwrap();
    assert_eq!(rows, [["Port", "ميناء"], ["20", ""]]);
    // A line break, a tab and quotes inside of a cell.
    let rows = grid(None, "\"a\nb\"\t\"say \"\"hi\"\"\"\n\"c\td\"\t\"e\"").unwrap();
    assert_eq!(rows, [["a\nb", "say \"hi\""], ["c\td", "\"e\""]]);
    // A quote that never ends is one of the text.
    let rows = grid(None, "\"5\t6").unwrap();
    assert_eq!(rows, [["\"5", "6"]]);
    // The last cell of all is empty.
    assert_eq!(grid(None, "a\t").unwrap(), [["a", ""]]);
}

/// A quote sign alone stands for "the same as above", or for inches.
#[test]
fn a_lone_quote_sign_is_one_of_the_text() {
    let text = "Port\tDay\r\n\"\t2\r\n\"\t3\r\n";
    let rows = grid(Some(&page(3, 2)), text).unwrap();
    assert_eq!(rows, [["Port", "Day"], ["\"", "2"], ["\"", "3"]]);
    // Without a table to compare with, rows of one length decide.
    let rows = grid(None, "Port\tDay\n\"\t2\nx\t\"").unwrap();
    assert_eq!(rows, [["Port", "Day"], ["\"", "2"], ["x", "\""]]);
    // A cell in quotes is still one cell.
    let rows = grid(Some(&page(2, 2)), "\"a\nb\"\t1\n\"\t2\n").unwrap();
    assert_eq!(rows, [["a\nb", "1"], ["\"", "2"]]);
    // A hidden row, and two rows that the quotes would put together.
    let html = page(5, 2).replacen("<tr>", "<tr style='display:none'>", 1);
    let text = "a\t1\n\"\t2\n\"\t3\nb\t4\nc\t5\n";
    let rows = grid(Some(&html), text).unwrap();
    assert_eq!(
        rows,
        [["a", "1"], ["\"", "2"], ["\"", "3"], ["b", "4"], ["c", "5"]]
    );
    // Quotes that are no trouble are taken off as always.
    let rows = grid(Some(&page(1, 2)), "\"say \"\"hi\"\"\"\t1\n").unwrap();
    assert_eq!(rows, [["say \"hi\"", "1"]]);
    // Excel adds a row that does not show.
    let html = page(2, 2).replace(
        "</Table>",
        "<tr height=0 style='display: none'></tr></Table>",
    );
    let rows = grid(Some(&html), "\"\t1\n\"\t2\n").unwrap();
    assert_eq!(rows, [["\"", "1"], ["\"", "2"]]);
}

#[test]
fn too_much_text_says_so() {
    let text = "word\tword\n".repeat(40_000);
    let error = Grid::from_clipboard(Some(&page(1, 2)), &text).unwrap_err();
    assert_eq!(error, GridError::TooLarge);
    assert_eq!(grid(None, &text), None);
}

#[test]
fn one_column_needs_a_table_that_is_just_as_long() {
    let rows = grid(Some(&page(2, 1)), "one\r\ntwo\r\n").unwrap();
    assert_eq!(rows, [["one"], ["two"]]);
    assert_eq!(grid(Some(&page(1, 1)), "one\r\n").unwrap(), [["one"]]);
    assert_eq!(grid(Some(&page(1, 1)), "Title\none"), None);
    assert_eq!(grid(Some("<p>one</p><p>two</p>"), "one\ntwo"), None);
    assert_eq!(grid(None, "one\ntwo"), None);
}

#[test]
fn other_text_is_no_table() {
    assert_eq!(grid(None, ""), None);
    assert_eq!(grid(None, "\t\n\t"), None);
    assert_eq!(grid(None, "fn main() {\n\tmain()\n}"), None);
    // Text around the table of a page.
    assert_eq!(grid(Some(&page(1, 2)), "Title\na\tb\n"), None);
    // Tabs alone can be something else.
    let sure = |html: Option<&str>| Grid::from_clipboard(html, "a\tb").unwrap().unwrap().sure;
    assert!(!sure(None));
    assert!(sure(Some(&page(1, 2))));
    // A tag that only starts like the one of a table.
    assert!(!sure(Some("<tablet>")));
}

/// Three rows of 40 and three columns of 100. "Both" is over the last two
/// cells of the second row.
fn deck(rtl: bool) -> (DeckSession, u64) {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let row = |words: [&str; 3]| TableRow {
        origin: Default::default(),
        height: 40.,
        cells: words.map(|word| TableCell::text(word, rtl)).to_vec(),
    };
    let mut rows = vec![
        row(["A", "B", "C"]),
        row(["D", "Both", ""]),
        row(["E", "F", "G"]),
    ];
    rows[1].cells[2].merged = Merged::Before;
    rows[2].cells[2].paragraphs[0].runs[0].bold = true;
    let kind = ElementKind::Table {
        style: Default::default(),
        rtl,
        col_widths: vec![100.; 3],
        rows,
    };
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let id = deck
        .add_element(0, Box2::new(100., 100., 300., 120.), kind)
        .unwrap();
    (deck, id)
}

fn table(deck: &DeckSession, id: u64) -> (Vec<f32>, Vec<TableRow>, Box2) {
    let el = deck.slides()[0].element(id).unwrap();
    let ElementKind::Table {
        col_widths, rows, ..
    } = &el.kind
    else {
        panic!("no table")
    };
    (col_widths.clone(), rows.clone(), el.bounds)
}

fn words(deck: &DeckSession, id: u64) -> Vec<Vec<String>> {
    let text = |cell: &TableCell| {
        let lines: Vec<_> = cell.paragraphs.iter().map(|p| p.plain_text()).collect();
        lines.join("|")
    };
    let rows = table(deck, id).1;
    rows.iter()
        .map(|row| row.cells.iter().map(text).collect())
        .collect()
}

fn cells(rows: &[&[&str]]) -> Grid {
    Grid {
        rows: rows
            .iter()
            .map(|row| row.iter().map(|text| text.to_string()).collect())
            .collect(),
        sure: true,
    }
}

#[test]
fn a_table_grows_for_what_is_pasted() {
    let (mut deck, id) = deck(false);
    let grid = cells(&[&["1", "2"], &["3\n4", "5"]]);
    let to = deck.fill_cells(0, id, (2, 2), &grid).unwrap();
    assert_eq!(to, ((2, 2), (3, 3)));
    assert_eq!(
        words(&deck, id),
        [
            ["A", "B", "C", ""],
            ["D", "Both", "", ""],
            ["E", "F", "1", "2"],
            ["", "", "3|4", "5"]
        ]
    );
    // The cells keep the look that they had, and new ones have that of the
    // cells beside them.
    let rows = table(&deck, id).1;
    assert!(rows[2].cells[2].paragraphs[0].runs[0].bold);
    assert!(rows[3].cells[3].paragraphs[0].runs[0].bold);
    assert!(!rows[0].cells[2].paragraphs[0].runs[0].bold);
    // It was one step.
    assert!(deck.undo());
    assert_eq!(words(&deck, id)[2], ["E", "F", "G"]);
    assert_eq!(table(&deck, id).0.len(), 3);
}

#[test]
fn no_text_is_lost_in_a_merged_cell() {
    let (mut deck, id) = deck(false);
    let was = words(&deck, id);
    let grid = cells(&[&["1", "2"], &["3", "4"], &["5", "6"], &["7", "8"]]);
    let error = deck.fill_cells(0, id, (0, 1), &grid).unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&GridError::Merged));
    assert_eq!(words(&deck, id), was, "nothing changed, no row came");
    // Without text for the covered place, it fits.
    deck.fill_cells(0, id, (0, 1), &cells(&[&["1", "2"], &["3", ""]]))
        .unwrap();
    assert_eq!(words(&deck, id)[..2], [["A", "1", "2"], ["D", "3", ""]]);
}

#[test]
fn a_table_has_its_limits() {
    let (mut deck, id) = deck(false);
    let long = cells(&[&["x"] as &[&str]; 255]);
    let error = deck.fill_cells(0, id, (2, 0), &long).unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&GridError::TooLarge));
    let one = cells(&[&["x"]]);
    assert!(deck.fill_cells(0, id, (3, 0), &one).is_err(), "no such row");
    let wide = cells(&[&["x"; 65]]);
    let error = deck.add_grid(0, &wide, false).unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&GridError::TooLarge));
    assert_eq!(deck.slides()[0].elements.len(), 1);
}

#[test]
fn a_new_table_is_in_the_middle_of_the_slide() {
    let mut deck = deck(false).0;
    let id = deck
        .add_grid(0, &cells(&[&["المدينة", "السكان"], &["مرفأ", "20"]]), true)
        .unwrap();
    assert_eq!(words(&deck, id), [["المدينة", "السكان"], ["مرفأ", "20"]]);
    let el = deck.slides()[0].element(id).unwrap();
    assert!(matches!(el.kind, ElementKind::Table { rtl: true, .. }));
    let b = el.bounds;
    assert!((b.x + b.w / 2. - deck.width() / 2.).abs() < 0.1);
    assert!(b.y > 0. && b.y + b.h < deck.height());
    assert!(deck.undo());
    assert!(deck.slides()[0].element(id).is_none());
}

#[test]
fn a_line_between_two_columns_moves() {
    for rtl in [false, true] {
        let (mut deck, id) = deck(rtl);
        let line = |line, by| TableEdit::ColumnLine { line, by };
        let was = table(&deck, id).2;
        deck.edit_table(0, id, line(1, 30.)).unwrap();
        let (widths, _, b) = table(&deck, id);
        assert_eq!(widths, [130., 70., 100.]);
        assert_eq!((b.x, b.w), (was.x, was.w));
        // No column gets narrower than it can be.
        deck.edit_table(0, id, line(2, -500.)).unwrap();
        let (widths, _, b) = table(&deck, id);
        assert_eq!(widths, [130., NARROWEST_COLUMN, 170. - NARROWEST_COLUMN]);
        assert_eq!((b.x, b.w), (was.x, was.w));
        assert!(deck.undo() && deck.undo());
        assert_eq!(table(&deck, id).0, [100.; 3]);
        for (at, by) in [(0, 5.), (3, 5.), (1, f32::NAN)] {
            assert!(deck.edit_table(0, id, line(at, by)).is_err());
        }
    }
}

fn ones(rows: usize, cols: usize) -> Grid {
    Grid {
        rows: vec![vec!["1".into(); cols]; rows],
        sure: true,
    }
}

fn refused(error: &anyhow::Error) {
    assert_eq!(
        error.downcast_ref(),
        Some(&GridError::TooLarge),
        "{error:?}"
    );
}

/// What a table takes in can be saved, or it is refused and nothing changes.
#[test]
fn a_table_is_never_too_large_to_be_saved() {
    for (rows, cols, never) in [(250, 20, false), (256, 64, true)] {
        let grid = ones(rows, cols);
        let (mut deck, id) = deck(false);
        let (was, undo) = (words(&deck, id), deck.can_undo());
        match deck.add_grid(0, &grid, false) {
            Ok(_) => {
                assert!(!never, "{rows} x {cols}");
                assert!(deck.undo());
            }
            Err(error) => {
                refused(&error);
                assert_eq!(deck.can_undo(), undo);
            }
        }
        assert_eq!(deck.slides()[0].elements.len(), 1);
        match deck.fill_cells(0, id, (0, 0), &grid) {
            Ok(_) => assert!(!never, "{rows} x {cols}"),
            Err(error) => {
                refused(&error);
                assert_eq!(words(&deck, id), was);
                assert_eq!(deck.can_undo(), undo);
            }
        }
        write_pptx_bytes(&deck).unwrap();
    }
}

#[test]
fn rows_and_columns_come_until_the_slide_is_full() {
    let mut deck = deck(false).0;
    let id = deck.add_grid(0, &ones(250, 2), false).unwrap();
    let error = loop {
        let count = table(&deck, id).0.len();
        assert!(count < 56, "the slide is never full");
        let more = TableEdit::AddColumns {
            at: count,
            count: 8,
            like: 0,
        };
        if let Err(error) = deck.edit_table(0, id, more) {
            assert_eq!(table(&deck, id).0.len(), count, "nothing changed");
            break error;
        }
    };
    refused(&error);
    write_pptx_bytes(&deck).unwrap();
}

/// Tab in the last cell adds a row, and the slide is looked at each time. The
/// time goes to the log of the checks, around the capture of the tests.
#[test]
fn the_time_of_a_new_row_in_a_large_table() {
    let mut deck = deck(false).0;
    let (cols, id) = (1..=18)
        .rev()
        .find_map(|cols| Some((cols, deck.add_grid(0, &ones(250, cols), false).ok()?)))
        .unwrap();
    let row = TableEdit::AddRows {
        at: 250,
        count: 1,
        like: 249,
    };
    let start = std::time::Instant::now();
    let done = deck.edit_table(0, id, row);
    let time = start.elapsed().as_millis();
    let ok = done.is_ok();
    let line = format!("\nTIME one more row in 250 x {cols}: {time} ms, added: {ok}\n");
    std::io::stderr().write_all(line.as_bytes()).unwrap();
    if let Err(error) = done {
        refused(&error);
    }
}

#[test]
fn new_table_writes_a_linked_style_and_rectangular_merge() {
    let (mut deck, id) = deck(true);
    for edit in [
        TableEdit::Style(1),
        TableEdit::Toggle("firstCol"),
        TableEdit::Toggle("bandCol"),
        TableEdit::Merge((0, 0), (1, 2)),
    ] {
        deck.edit_table(0, id, edit).unwrap();
    }
    let bytes = write_pptx_bytes(&deck).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("ppt/slides/slide1.xml").unwrap(), &mut xml)
        .unwrap();
    for expected in [
        r#"firstCol="1""#,
        r#"bandCol="1""#,
        r#"rtl="1""#,
        "<a:tableStyleId>{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}</a:tableStyleId>",
    ] {
        assert!(xml.contains(expected), "{expected}");
    }
    for (attribute, count) in [
        (r#"gridSpan="3""#, 2),
        (r#"rowSpan="2""#, 3),
        (r#"hMerge="1""#, 4),
        (r#"vMerge="1""#, 3),
    ] {
        assert_eq!(xml.matches(attribute).count(), count);
    }
}
