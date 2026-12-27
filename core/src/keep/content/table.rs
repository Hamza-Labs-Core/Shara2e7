// SPDX-License-Identifier: MPL-2.0
//! The rows, columns and cells of a table, each made from the XML of the cell
//! it was or looks like.
use super::*;
use crate::edit::{TableCell, relook};
use crate::{
    edit::{EDGES, FLAGS, SIDES},
    write::{border_xml, cell_properties, table_properties},
};
use std::borrow::Cow;

type At = (usize, usize);

/// A cell of the file, and its place there.
type Known<'a> = (N<'a>, At);

/// What a cell is made of.
enum From<'a> {
    Moved(Known<'a>),
    /// A new cell that looks like this one.
    Copy(Known<'a>),
    Nothing,
}

impl<'a> From<'a> {
    fn known(&self) -> Option<Known<'a>> {
        match self {
            Self::Moved(known) | Self::Copy(known) => Some(*known),
            Self::Nothing => None,
        }
    }
}

fn tagged<'a>(n: N<'a>, tag: &'static str) -> impl DoubleEndedIterator<Item = N<'a>> {
    n.children().filter(move |n| n.tag() == tag)
}

struct Writer<'a, 'b> {
    text: &'a str,
    base: usize,
    spell: bool,
    new: &'b ElementKind,
    old: &'b ElementKind,
    from: Vec<Vec<From<'a>>>,
    /// The cells they are made of, with the look of their new places.
    was: &'b [Vec<Option<Cow<'b, TableCell>>>],
    moved: Texts<'b>,
}

/// Write a table; how many fields and links are gone from its text.
pub(super) fn write<'a>(
    patch: &mut Patch,
    text: &'a str,
    object: N<'a>,
    was: &ElementOrigin,
    new: &ElementKind,
    spell: bool,
) -> Result<(usize, usize)> {
    let (
        ElementKind::Table {
            rows,
            col_widths,
            style,
            rtl,
        },
        ElementKind::Table {
            rows: old_rows,
            col_widths: old_widths,
            style: old_style,
            rtl: old_rtl,
        },
    ) = (new, &was.kind)
    else {
        return Ok((0, 0));
    };
    let base = object.range().start;
    let table = object.find("tbl");
    if style != old_style || rtl != old_rtl {
        let pr = table.child("tblPr");
        if !pr.is_element() {
            patch.insert(table, &["tblGrid", "tr"], &table_properties(style, *rtl));
        } else {
            if rtl != old_rtl {
                patch.attr(pr, "rtl", Some(if *rtl { "1" } else { "0" }));
            }
            for (i, name) in FLAGS.iter().enumerate() {
                if style.flags[i] != old_style.flags[i] {
                    patch.attr(pr, name, Some(if style.flags[i] { "1" } else { "0" }));
                }
            }
            if style.id != old_style.id {
                let xml = format!(
                    "<a:tableStyleId>{}</a:tableStyleId>",
                    crate::keep::escape(&style.id)
                );
                for tag in ["tableStyleId", "tableStyle"] {
                    let old = pr.child(tag);
                    if old.is_element() {
                        patch.remove(old);
                    }
                }
                patch.insert(pr, &["extLst"], &xml);
            }
        }
    }
    let mut known: HashMap<u32, Known> = HashMap::new();
    for (r, row) in tagged(table, "tr").enumerate() {
        for (c, n) in tagged(row, "tc").enumerate() {
            known.insert((n.range().start - base) as u32, (n, (r, c)));
        }
    }
    let mut used = HashSet::new();
    let from: Vec<Vec<From>> = rows
        .iter()
        .map(|row| {
            let cells = row.cells.iter();
            cells
                .map(|cell| {
                    let find = |at: Option<u32>| known.get(&at?).copied();
                    match (find(cell.origin.at()), find(cell.like.at())) {
                        (Some(own), _) if used.insert(own.1) => From::Moved(own),
                        (Some(like), _) | (None, Some(like)) => From::Copy(like),
                        (None, None) => From::Nothing,
                    }
                })
                .collect()
        })
        .collect();

    // The style of the table gives a cell the look of its place.
    let sizes = (
        (old_rows.len(), old_widths.len()),
        (rows.len(), col_widths.len()),
    );
    let mut before: Vec<Vec<Option<Cow<TableCell>>>> = from
        .iter()
        .map(|row| {
            row.iter()
                .map(|from| {
                    let (_, (r, c)) = from.known()?;
                    Some(Cow::Borrowed(&old_rows[r].cells[c]))
                })
                .collect()
        })
        .collect();
    let mut places = vec![];
    let mut asked = vec![];
    for (r, row) in from.iter().enumerate() {
        for (c, from) in row.iter().enumerate() {
            if let Some((n, at)) = from.known()
                && (at, sizes.0) != ((r, c), sizes.1)
            {
                places.push((r, c));
                let at_file = (n.range().start - base) as u32;
                asked.push((at_file, [(at, sizes.0), ((r, c), sizes.1)]));
            }
        }
    }
    let looks = crate::ppt::restyled(was, &asked)?;
    for ((r, c), look) in places.into_iter().zip(looks) {
        if let (Some(look), Some(cell)) = (look, &mut before[r][c]) {
            relook(&mut cell.to_mut().paragraphs, &look);
        }
    }

    // Text can have come from a cell that is gone.
    let gone = old_rows.iter().enumerate().flat_map(|(r, row)| {
        let used = &used;
        let cells = row.cells.iter().enumerate();
        cells.filter_map(move |(c, cell)| (!used.contains(&(r, c))).then_some(cell))
    });
    let stay = from.iter().zip(&before).flat_map(|(from, before)| {
        from.iter().zip(before).filter_map(|(from, before)| {
            let own = matches!(from, From::Moved(_));
            before.as_deref().filter(|_| own)
        })
    });
    let old = gone.chain(stay).flat_map(|cell| &cell.paragraphs);
    let moved = Texts::of(text, base, object, old.collect(), spell);
    let writer = Writer {
        text,
        base,
        spell,
        new,
        old: &was.kind,
        from,
        was: &before,
        moved,
    };
    writer.columns(patch, table, col_widths, old_widths);
    writer.rows(patch, table, rows, old_rows)?;
    Ok((writer.moved.fixed.get(), writer.moved.unlinked.get()))
}

impl<'a> Writer<'a, '_> {
    /// Each column keeps what the file says about it. Which one it was, its
    /// cells know.
    fn columns(&self, patch: &mut Patch, table: N<'a>, widths: &[f32], old: &[f32]) {
        let nodes: Vec<N> = tagged(table.child("tblGrid"), "gridCol").collect();
        let mut used = HashSet::new();
        let sources: Vec<Option<usize>> = (0..widths.len())
            .map(|c| {
                let mut votes = vec![0; nodes.len()];
                for row in &self.from {
                    if let From::Moved((_, (_, was))) = row[c]
                        && was < votes.len()
                        && !used.contains(&was)
                    {
                        votes[was] += 1;
                    }
                }
                let most = votes.iter().copied().max().filter(|most| *most > 0)?;
                let source = votes.iter().position(|count| *count == most)?;
                used.insert(source);
                Some(source)
            })
            .collect();
        let width = |c: usize| px_to_emu(widths[c]).to_string();
        let change = |patch: &mut Patch, c: usize, i: usize| {
            if widths[c] != old[i] {
                patch.attr(nodes[i], "w", Some(&width(c)));
            }
        };
        if sources.iter().copied().eq((0..nodes.len()).map(Some)) {
            for c in 0..nodes.len() {
                change(patch, c, c);
            }
            return;
        }
        let (Some(first), Some(last)) = (nodes.first(), nodes.last()) else {
            return;
        };
        let mut xml = String::new();
        for (c, source) in sources.into_iter().enumerate() {
            match source {
                Some(i) => {
                    let mut patch = Patch::new(self.text);
                    change(&mut patch, c, i);
                    xml.push_str(&patch.finish(nodes[i].range()));
                }
                None => {
                    let _ = write!(xml, r#"<a:gridCol w="{}"/>"#, width(c));
                }
            }
        }
        patch.replace(first.range().start..last.range().end, xml);
    }

    fn rows(
        &self,
        patch: &mut Patch,
        table: N<'a>,
        rows: &[TableRow],
        old: &[TableRow],
    ) -> Result<()> {
        let nodes: Vec<N> = tagged(table, "tr").collect();
        let mut fresh = String::new();
        let mut kept = vec![];
        let mut last: Option<N> = None;
        for (r, row) in rows.iter().enumerate() {
            let known = row.origin.at().and_then(|at| {
                let i = nodes
                    .iter()
                    .position(|n| (n.range().start - self.base) as u32 == at)?;
                Some((i, nodes[i], old.get(i)?))
            });
            let Some((i, n, was)) = known.filter(|(i, ..)| !kept.contains(i)) else {
                let _ = write!(fresh, r#"<a:tr h="{}">"#, px_to_emu(row.height));
                self.cells(&mut fresh, r, row)?;
                fresh.push_str("</a:tr>");
                continue;
            };
            if !fresh.is_empty() {
                patch.before(n, &std::mem::take(&mut fresh));
            }
            kept.push(i);
            last = Some(n);
            if row.height != was.height {
                patch.attr(n, "h", Some(&px_to_emu(row.height).to_string()));
            }
            let cells: Vec<N> = tagged(n, "tc").collect();
            let places = (0..cells.len()).map(|c| Some((i, c)));
            let same = self.from[r].iter().map(|from| match from {
                From::Moved((_, at)) => Some(*at),
                _ => None,
            });
            if same.eq(places) {
                for (c, cell) in row.cells.iter().enumerate() {
                    self.change(patch, &self.moved, (r, c), cell)?;
                }
            } else if let (Some(first), Some(end)) = (cells.first(), cells.last()) {
                let mut xml = String::new();
                self.cells(&mut xml, r, row)?;
                patch.replace(first.range().start..end.range().end, xml);
            }
        }
        for (i, n) in nodes.iter().enumerate() {
            if !kept.contains(&i) {
                patch.remove(*n);
            }
        }
        if !fresh.is_empty() {
            match last {
                Some(n) => patch.after(n, &fresh),
                None => patch.insert(table, &[], &fresh),
            }
        }
        Ok(())
    }

    /// All cells of a row that has others than it had.
    fn cells(&self, out: &mut String, r: usize, row: &TableRow) -> Result<()> {
        for (c, cell) in row.cells.iter().enumerate() {
            match &self.from[r][c] {
                From::Moved((n, _)) => {
                    let mut patch = Patch::new(self.text);
                    self.change(&mut patch, &self.moved, (r, c), cell)?;
                    out.push_str(&patch.finish(n.range()));
                }
                From::Copy((n, _)) => {
                    let was = self.was[r][c].iter().flat_map(|cell| &cell.paragraphs);
                    let mut texts = Texts::of(self.text, self.base, *n, was.collect(), self.spell);
                    texts.copy = true;
                    let mut patch = Patch::new(self.text);
                    self.change(&mut patch, &texts, (r, c), cell)?;
                    // Only one cell can have a name.
                    patch.attr(*n, "id", None);
                    out.push_str(&patch.finish(n.range()));
                }
                From::Nothing => {
                    out.push_str("<a:tc");
                    for (name, value) in self.new.spans((r, c)) {
                        if let Some(value) = value {
                            let _ = write!(out, r#" {name}="{value}""#);
                        }
                    }
                    let _ = write!(
                        out,
                        "><a:txBody><a:bodyPr/><a:lstStyle/>{}</a:txBody>",
                        self.moved.write(&cell.paragraphs)?
                    );
                    out.push_str(&cell_properties(cell));
                    out.push_str("</a:tc>");
                }
            }
        }
        Ok(())
    }

    /// Make a cell of the file the cell at this place.
    fn change(&self, patch: &mut Patch, texts: &Texts, place: At, cell: &TableCell) -> Result<()> {
        let from = self.from[place.0][place.1].known();
        let (Some((n, at)), Some(was)) = (from, &self.was[place.0][place.1]) else {
            return Ok(());
        };
        let spans = self.new.spans(place).into_iter().zip(self.old.spans(at));
        for ((name, new), (_, old)) in spans {
            if new != old {
                let value = new.map(|value| value.to_string());
                patch.attr(n, name, value.as_deref());
            }
        }
        if !texts.same(&cell.paragraphs, &was.paragraphs) {
            let xml = texts.write(&cell.paragraphs)?;
            let body = n.child("txBody");
            if body.is_element() {
                set_paragraphs(patch, body, &xml);
            } else {
                patch.insert(
                    n,
                    &["tcPr", "extLst"],
                    &format!("<a:txBody><a:bodyPr/><a:lstStyle/>{xml}</a:txBody>"),
                );
            }
        }
        let pr = n.child("tcPr");
        if !pr.is_element() {
            if cell.fill != was.fill || cell.format != was.format {
                patch.insert(n, &["extLst"], &cell_properties(cell));
            }
            return Ok(());
        }
        for (i, name) in SIDES.iter().enumerate() {
            if cell.format.margins[i] != was.format.margins[i] {
                let value = cell.format.margins[i].map(|px| px_to_emu(px).to_string());
                patch.attr(pr, name, value.as_deref());
            }
        }
        if cell.format.anchor != was.format.anchor {
            patch.attr(pr, "anchor", cell.format.anchor);
        }
        for (i, name) in EDGES.iter().enumerate() {
            if cell.format.borders[i] == was.format.borders[i] {
                continue;
            }
            let old = pr.child(name);
            if old.is_element() {
                patch.remove(old);
            }
            if let Some(line) = cell.format.borders[i] {
                let xml = border_xml(name, line);
                let later = pr
                    .children()
                    .find(|n| n.is_element() && !EDGES[..=i].contains(&n.tag()));
                if let Some(next) = later {
                    patch.before(next, &xml);
                } else {
                    patch.append(pr, &xml);
                }
            }
        }
        if cell.fill != was.fill || cell.format.no_fill != was.format.no_fill {
            let paint = cell.fill.map_or("<a:noFill/>".into(), color);
            repaint(patch, pr, &paint, &["headers", "extLst"]);
        }
        Ok(())
    }
}
