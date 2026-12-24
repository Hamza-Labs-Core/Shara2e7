// SPDX-License-Identifier: MPL-2.0
//! Cells from a spreadsheet, and the lines of a table that are moved.
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, Grid, GridError, Merged, NARROWEST_COLUMN, SlideAspect,
        TableCell, TableEdit, TableRow,
    },
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn page(rows: usize, cells: usize) -> String {
    let row = format!("<tr>{}</tr>", "<TD class=x>1</TD>".repeat(cells));
    let rows = row.repeat(rows);
    format!("Version:0.9\r\n<html><Table border=0>{rows}</Table></html>")
}

fn grid(html: Option<&str>, text: &str) -> Option<Vec<Vec<String>>> {
    Grid::from_clipboard(html, text).map(|grid| grid.rows)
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
    assert!(!Grid::from_clipboard(None, "a\tb").unwrap().sure);
    assert!(
        Grid::from_clipboard(Some(&page(1, 2)), "a\tb")
            .unwrap()
            .sure
    );
    // A tag that only starts like the one of a table.
    assert!(!Grid::from_clipboard(Some("<tablet>"), "a\tb").unwrap().sure);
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
