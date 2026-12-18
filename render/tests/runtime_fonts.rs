// SPDX-License-Identifier: MPL-2.0
#![cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]

use shara2e7_core::{Box2, Item, TextBox, open};
use shara2e7_render::{FontRegistry, render};
use std::io::{Cursor, Write};

// Font registration is process-wide. Exercise both states in one isolated test.
#[test]
fn registering_fonts_refreshes_imported_and_live_text() -> anyhow::Result<()> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("styles.xml", opts)?;
    zip.write_all(
        br#"<styles><master-page name="M">
        <frame width="120" height="80"><p font-size="48">I</p></frame>
        </master-page></styles>"#,
    )?;
    zip.start_file("content.xml", opts)?;
    zip.write_all(br#"<presentation><page master-page-name="M"/></presentation>"#)?;
    let deck = open(&zip.finish()?.into_inner())?;
    let before = deck.slide(0).unwrap();
    assert!(before.truncated && deck.any_truncated());
    assert_eq!(before.paragraphs[0].text, "I");
    let has_ink = |slide: &shara2e7_core::Slide| -> anyhow::Result<bool> {
        Ok(render(slide, 640)?.pixels().iter().any(|p| p.red() < 255))
    };
    assert!(!has_ink(&before)?);

    let mut live = (*before).clone();
    live.page.items.push(Item::Text(TextBox {
        bounds: Box2::new(0., 0., 120., 80.),
        text: "I".into(),
        size: 48.,
        ..Default::default()
    }));
    assert!(!has_ink(&live)?);

    // Rosoom's synthetic test-ink.ttf has a single rectangular U+0049 glyph.
    let bytes = std::fs::read("../core/tests/fixtures/test-ink.ttf")?;
    FontRegistry::default().register("Carlito", 400, false, &bytes, 0)?;
    assert!(has_ink(&live)?);

    deck.reset_font_cache();
    assert!(deck.cached_slide(0).is_none());
    let after = deck.slide(0).unwrap();
    assert!(!after.truncated && !deck.any_truncated());
    assert!(has_ink(&after)?);
    assert!(!has_ink(&before)?);
    Ok(())
}
