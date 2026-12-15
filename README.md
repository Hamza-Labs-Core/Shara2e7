# Shara2e7 · شرائح

شرائح means “slides” in Arabic. Shara2e7 is an Arabic-first presentation viewer for PPTX and ODP attachments. It runs as a desktop application or an embedded Slint view.

![Arabic slide in the viewer](docs/arabic.png)
![English slide in the viewer](docs/english.png)

## Run

Use stable Rust with the desktop prerequisites for Slint 1.19.1. On Ubuntu install libfontconfig1-dev, libxkbcommon-dev and libwayland-dev.

```sh
cargo build --release --locked -j 4
cargo test --release --locked -j 4
cargo run --release --locked -p shara2e7 -- docs/arabic.odp
```

Open a local deck by passing its path. Left, Down, Space and Page Down advance. Right, Up and Page Up go back. Home and End select the first and last slides. Use the toolbar to fit, zoom and change the colour mode. Drag the canvas to pan. F5 toggles the fullscreen presenter view. Escape leaves it. Presenter mode shows the next visible slide and an elapsed timer. Hidden slides remain available in the viewer.

## Architecture

- **shara2e7-core** reads a byte slice with `open`. Each slide carries a Rosoom page in CSS pixels, paragraph runs, notes and visibility. Nosos shapes the text with its bundled fonts. A small adapter places glyph outlines in the display list so sizes, colours, alignment and paragraph direction survive rendering.
- **shara2e7-render** rasterizes a slide or thumbnail through Rosoom and tiny-skia. Neither this crate nor the core depends on Slint.
- **shara2e7-slint** exports the embeddable [Slides component](slint/src/viewer.slint) and a Rust `viewer(deck)` window. Supply raster images and callbacks directly when embedding. Thumbnail images are cached on demand. Register `on_link` on the window to handle untrusted targets.
- **shara2e7** is the desktop host. An optional second path writes a window snapshot and closes the viewer.

## Format coverage

| Area | Working subset | Limitations |
| --- | --- | --- |
| PPTX | Presentation order and size, slide visibility, notes, master and layout artwork, placeholder frames and text defaults, backgrounds, theme colour maps, font aliases, luminance, tint, shade and alpha | Partial style cascade and theme matrices. No animations or transitions. |
| Drawing | Rosoom presets with numeric adjustments, custom line and Bézier paths, fills, strokes, rotation, flips, nested groups, embedded PNG and JPEG, crop, stretch and tile | Guide formulae, arc commands, complex gradients, effects and vector picture formats are incomplete. |
| Text | Arabic shaping, bidi, run font and colour, paragraph alignment, explicit autofit scale and line spacing reduction, insets, anchoring, columns, indentation, character bullets and decimal numbering | Font substitution, wrapping, overflow, spacing and numbering formats can differ from Office. Links use object bounds. |
| Tables | PPTX grid spans, merged cells, fills, edge strokes and cell text | No table style catalogue. ODP uses equal cell sizes and simplified borders. |
| ODP | Page layouts and masters, named and inherited styles, text frames, basic shapes, translated groups, images, links, notes, visibility and simple tables | Partial placeholder, transform and list support. No enhanced geometry formula language. |
| Other content | Charts, SmartArt and media have placeholder representations | No chart engine, SmartArt layout or playback. |

## Attachment handling

The importer works in memory. It rejects unsafe archive names and symlinks, DTDs, deeply nested XML and over-budget input. Limits include 32 MiB input, 4,096 ZIP entries, 16 MiB per entry, 64 MiB expanded, a 250× expansion ratio, 6 MiB per XML part, 100,000 nodes per part and 512 slides. Additional budgets cover repeated imports, decoded pixels, glyphs and drawing work. The desktop host reads at most the input cap plus one byte.

No resource is fetched from a URL or the filesystem during import. Inspect `Deck::external`, page links and placeholder references before offering actions. The standalone viewer only reports clicked URLs. Macros, OLE and ActiveX are never executed. These limits can reject large legitimate decks. For email integration, run import and rendering in a worker with host-enforced time and memory limits.

Run `cargo +nightly fuzz run attachment` with cargo-fuzz on a supported sanitizer platform. Tests build archives from XML. To deliberately regenerate the examples and PNG references set `UPDATE_GOLDENS=1` for the render crate's golden tests, then inspect the results and run the tests again with the variable unset.

## Roadmap

1. Embed the desktop viewer in Bareed for attachment previews.
2. Reuse the same importer and display list in Bareed Mobile.
3. Build an editor with editable objects and integrate Jadawel for charts and richer tables.

## License

Shara2e7 is licensed under [MPL-2.0](LICENSE). Slint uses its royalty-free licence option. Applications embedding the viewer must follow Slint's terms. Dependencies retain their own licences. Include the [font licence notices](docs/font-licenses) for the fonts bundled by Nosos when redistributing the viewer.
