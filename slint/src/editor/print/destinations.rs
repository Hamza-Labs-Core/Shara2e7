// SPDX-License-Identifier: MPL-2.0
//! Kit 0.9.45 accepts URI annotations only. Append a PDF incremental update
//! to Kit's own output. Its writer emits one classic cross-reference table,
//! generation-zero objects and a flat page tree. Never scan page content,
//! font streams or user text for something resembling a page dictionary.
use super::PageLink;
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, io::Write};

fn after<'a>(bytes: &'a [u8], token: &[u8]) -> Result<&'a [u8]> {
    let pos = bytes
        .windows(token.len())
        .position(|w| w == token)
        .context("missing PDF entry")?;
    Ok(&bytes[pos + token.len()..])
}
fn number(bytes: &[u8]) -> Result<usize> {
    let bytes = bytes.trim_ascii_start();
    let n = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    Ok(std::str::from_utf8(&bytes[..n])?.parse()?)
}

struct Index<'a> {
    body: &'a [u8],
    entries: &'a [[u8; 20]],
    trailer: &'a [u8],
}
impl<'a> Index<'a> {
    fn read(pdf: &'a [u8]) -> Result<Self> {
        let pos = number(
            pdf.trim_ascii_end()
                .rsplit(|b| *b == b'\n')
                .nth(1)
                .context("missing startxref")?,
        )?;
        let (body, table) = pdf.split_at_checked(pos).context("invalid startxref")?;
        let table = table
            .strip_prefix(b"xref\n0 ")
            .context("unexpected PDF index")?;
        let count = number(table)?;
        let (entries, trailer) = after(table, b"\n")?
            .split_at_checked(count.checked_mul(20).context("invalid index size")?)
            .context("short index")?;
        let trailer = after(trailer, b"trailer\n")?;
        let end = trailer
            .windows(9)
            .rposition(|w| w == b"startxref")
            .context("missing trailer")?;
        Ok(Self {
            body,
            entries: entries.as_chunks::<20>().0,
            trailer: trailer[..end].trim_ascii_end(),
        })
    }
    fn object(&self, id: usize) -> Result<&[u8]> {
        let entry = self.entries.get(id).context("unknown PDF object")?;
        let tail = self
            .body
            .get(number(entry)?..)
            .context("invalid PDF offset")?;
        let end = tail
            .windows(7)
            .position(|w| w == b"\nendobj")
            .context("incomplete PDF object")?;
        Ok(&tail[..end])
    }
    fn pages(&self) -> Result<Vec<usize>> {
        let root = self.object(number(after(self.trailer, b"/Root")?)?)?;
        let tree = self.object(number(after(root, b"/Pages")?)?)?;
        let kids = after(after(tree, b"/Kids")?, b"[")?;
        let mut refs = std::str::from_utf8(kids.split(|b| *b == b']').next().unwrap_or_default())?
            .split_ascii_whitespace();
        let mut pages = vec![];
        while let Some(id) = refs.next() {
            ensure!(
                refs.next() == Some("0") && refs.next() == Some("R"),
                "invalid PDF page tree"
            );
            pages.push(id.parse()?);
        }
        Ok(pages)
    }
}

pub(super) fn add(pdf: &mut Vec<u8>, links: &[PageLink]) -> Result<()> {
    let index = Index::read(pdf)?;
    let pages = index.pages()?;
    let first = index.entries.len();
    let mut update = vec![b'\n'];
    let mut offsets = BTreeMap::new();
    let mut annotations = BTreeMap::<usize, Vec<u8>>::new();
    for (i, link) in links.iter().enumerate() {
        let page = *pages.get(link.from).context("missing PDF page")?;
        let target = pages.get(link.to).context("missing PDF target")?;
        let id = first + i;
        write!(annotations.entry(page).or_default(), " {id} 0 R")?;
        offsets.insert(id, pdf.len() + update.len());
        let [l, b, r, t] = link.rect;
        ensure!(link.rect.iter().all(|n| n.is_finite()), "invalid PDF link");
        writeln!(
            update,
            "{id} 0 obj\n<</Type/Annot/Subtype/Link/Rect[{l} {b} {r} {t}]/Border[0 0 0]/Dest [{target} 0 R /XYZ null null null]>>\nendobj"
        )?;
    }
    for (page, refs) in annotations {
        offsets.insert(page, pdf.len() + update.len());
        let original = index.object(page)?;
        if let Ok(existing) = after(original, b"/Annots") {
            let array = existing
                .trim_ascii_start()
                .strip_prefix(b"[")
                .context("unexpected PDF annotations")?;
            let suffix = array
                .iter()
                .position(|b| *b == b']')
                .context("incomplete PDF annotations")?;
            let end = original.len() - array.len() + suffix;
            update.extend_from_slice(&original[..end]);
            update.extend_from_slice(&refs);
            update.extend_from_slice(&original[end..]);
        } else {
            update.extend_from_slice(original.strip_suffix(b">>").context("invalid PDF page")?);
            update.extend_from_slice(b"/Annots[");
            update.extend_from_slice(&refs);
            update.extend_from_slice(b"]>>");
        }
        update.extend_from_slice(b"\nendobj\n");
    }
    let start = pdf.len() + update.len();
    writeln!(update, "xref")?;
    for (id, offset) in offsets {
        write!(update, "{id} 1\n{offset:010} 00000 n\r\n")?;
    }
    // Carry forward the root, metadata and file identifiers verbatim.
    let trailer = after(index.trailer, b"/Size")?.trim_ascii_start();
    let suffix = trailer
        .strip_prefix(first.to_string().as_bytes())
        .and_then(|s| s.strip_suffix(b">>"))
        .context("unexpected PDF trailer")?;
    write!(
        update,
        "trailer\n<</Size {} /Prev {} ",
        first + links.len(),
        index.body.len()
    )?;
    update.extend_from_slice(suffix);
    write!(update, ">>\nstartxref\n{start}\n%%EOF")?;
    pdf.extend_from_slice(&update);
    Ok(())
}
