// SPDX-License-Identifier: MPL-2.0
use super::*;
use shara2e7_core::edit::{Arrived, Design};
use std::io::Read;

pub(super) fn read(path: &str) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let limit = shara2e7_core::MAX_INPUT as u64;
    ensure!(file.metadata()?.is_file(), "expected file");
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "file too large");
    Ok(bytes)
}

pub(super) fn parse_number(s: &str) -> Option<usize> {
    s.trim()
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            _ => c,
        })
        .collect::<String>()
        .parse()
        .ok()
}

pub(super) fn selection(input: &str, count: usize) -> Result<Vec<usize>> {
    ensure!(input.len() <= 8192, "selection too long");
    if input.trim() == "*" {
        return Ok((0..count).collect());
    }
    let mut chosen = std::collections::BTreeSet::new();
    let number = |s: &str| -> Result<usize> {
        let n = parse_number(s).context("invalid slide number")?;
        ensure!((1..=count).contains(&n), "slide out of range");
        Ok(n - 1)
    };
    for item in input.split([',', '،']) {
        let (from, to) = item.split_once(['-', '–']).unwrap_or((item, item));
        let (from, to) = (number(from)?, number(to)?);
        ensure!(from <= to, "reversed range");
        chosen.extend(from..=to);
    }
    Ok(chosen.into_iter().collect())
}

fn reuse(
    deck: &mut DeckSession,
    at: usize,
    source: &DeckSession,
    input: &str,
    design: Design,
) -> Result<usize> {
    let slides = selection(input, source.slide_count())?;
    let fragment = source.copy_slides(&slides)?;
    let Arrived::Slides(_, count) = deck.paste(at, &fragment.html, design)? else {
        bail!("expected slides")
    };
    Ok(count)
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let source = Rc::new(RefCell::new(None));
    let pending = source.clone();
    ui.on_load_source(move |path| {
        let mut slot = pending.borrow_mut();
        *slot = None;
        if path.is_empty() {
            return 0;
        }
        let cleaned = path.trim().trim_matches('"');
        match read(cleaned).and_then(|bytes| {
            import_deck(&super::open_presentation_bytes(
                Some(Path::new(cleaned)),
                &bytes,
            )?)
        }) {
            Ok((deck, _)) => {
                let count = deck.slide_count();
                *slot = Some(deck);
                count as i32
            }
            Err(err) => {
                tracing::info!("cannot open source: {err:#}");
                0
            }
        }
    });
    let weak = ui.as_weak();
    let state = state.clone();
    ui.on_insert_source(move |input, mode| {
        let Some(ui) = weak.upgrade() else { return 0 };
        if ui.get_read_only() || ui.get_update_installing() {
            return 0;
        }
        let mut inserted = 0;
        let ok = update(&ui, &state, true, |s| {
            if (8..=13).contains(&mode) {
                let start = s.deck.slide_count();
                let (count, still) = pictures::album(&mut s.deck, &input, mode, ui.get_ui_rtl())?;
                if still {
                    s.hint = Some(pictures::STILL);
                }
                s.mark_slides(start, count);
                inserted = count as i32;
                return Ok(());
            }
            let count = if mode == 7 {
                let path = input.trim().trim_matches('"');
                let bytes = read(path)?;
                s.deck.insert_outline(
                    s.index,
                    &bytes,
                    path.to_ascii_lowercase().ends_with(".docx"),
                )?
            } else {
                let design = if mode == 5 {
                    Design::Keep
                } else {
                    Design::Target
                };
                reuse(
                    &mut s.deck,
                    s.index,
                    source.borrow().as_ref().context("no source")?,
                    &input,
                    design,
                )?
            };
            s.mark_slides(s.index + 1, count);
            inserted = count as i32;
            Ok(())
        });
        if ok {
            inserted
        } else {
            ui.set_error(Default::default());
            0
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use shara2e7_core::edit::{Picture, SlideAspect};
    use shara2e7_core::write::write_pptx_bytes;

    #[test]
    fn ranges_are_one_based_in_source_order() {
        assert_eq!(selection("٣، 1-2,2", 3).unwrap(), vec![0, 1, 2]);
        assert_eq!(selection("*", 2).unwrap(), vec![0, 1]);
        for bad in ["", "0", "3-1", "1,4"] {
            assert!(selection(bad, 3).is_err());
        }
    }

    #[test]
    fn both_designs_keep_notes_and_picture_after_save() -> Result<()> {
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        deck.add_slide(Some(0), SlideLayoutKind::TitleAndContent, true)?;
        deck.set_slide_background(1, [10, 20, 30, 255])?;
        deck.set_slide_notes(1, "ملاحظات".into())?;
        deck.insert_picture(1, Picture::from_rgba(2, 2, vec![255; 16]).unwrap())?;
        let reopen = |s: &DeckSession| -> Result<DeckSession> {
            Ok(import_deck(&shara2e7_core::open(&write_pptx_bytes(s)?)?)?.0)
        };
        let source = reopen(&deck)?;
        for (design, color) in [
            (Design::Keep, [10, 20, 30, 255]),
            (Design::Target, [255; 4]),
        ] {
            let mut to = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
            assert_eq!(reuse(&mut to, 0, &source, "٢", design)?, 1);
            assert!(to.undo());
            assert_eq!(to.slide_count(), 1);
            assert!(to.redo());
            let saved = reopen(&to)?;
            let slide = &saved.slides()[1];
            assert_eq!(slide.background, color);
            assert_eq!(slide.notes, "ملاحظات");
            assert!(
                slide
                    .elements
                    .iter()
                    .any(|e| matches!(&e.kind, ElementKind::Image { .. }))
            );
            assert!(slide.elements.iter().any(|e|matches!(&e.kind,ElementKind::Shape{paragraphs,..} if paragraphs.iter().any(|p|p.rtl))));
        }
        Ok(())
    }
}
