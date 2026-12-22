<img src="assets/logo.svg" alt="Shara2e7 logo" width="64" height="64">

[![Made with Slint](https://slint.dev/logo/MadeWithSlint-logo-light.svg)](https://slint.dev)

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

Open a local deck by passing its path. Right, Down, N, Enter, Space and Page Down advance. Left, Up, P and Page Up go back. Home and End select the first and last visible slides. Use the toolbar to fit, zoom and change the colour mode. Drag the canvas to pan. F5 opens the audience view fullscreen on a second monitor when the window system exposes one. With a single monitor or unavailable monitor information, the audience view opens in a separate movable window so notes and the end button remain accessible. Click the audience view to advance. The presenter keeps notes, the next visible slide and a timer in the original window. Escape ends the presentation. Hidden slides remain available in the viewer.

## Edit a presentation

Run `shara2e7` or `shara2e7 edit` for a blank 16:9 deck. Use `shara2e7 edit FILE` or `shara2e7 --edit FILE` to edit a copy. Opening a file without the edit switch still starts the read-only viewer.

Use **+ Slide** to choose a layout. Select an object to edit its geometry, text and colors. Drag it to move, drag an edge or corner to resize, and double-click a shape to type on the slide. Select a table cell to change its text in the inspector. Press **Esc** to finish inline editing. **Ctrl+Z**, **Ctrl+Y** and **Ctrl+Shift+Z** step through history. Use **F5** to present the current unsaved deck or **Shift+F5** to start at the current slide. Hidden slides are skipped. The editor shows the current slide, notes and next visible slide. The audience window opens fullscreen on another monitor when available and stays movable on a single monitor.

**Ctrl+S** saves the open presentation. New presentations and other formats open **Save as**. Use **Ctrl+Shift+S** or **F12** to choose a new `.pptx` path. The editor keeps simple fades on editable slides. Animations, sound, complex transitions, slides converted to pictures and other differences from the original can trigger a warning. You can save a copy, replace the file or cancel. If the destination already exists, enter a new name in the same dialog. Relative paths use the launch directory. **Export** writes a separate new file and leaves the saved revision unchanged.

The editor imports simple PowerPoint text boxes, layout placeholders, shapes, tables and PNG/JPEG pictures as objects. Fonts, numbered lists, theme styles and paragraph spacing can change. Editing a paragraph uses its first run’s style. ODP and unsupported PowerPoint slides open as full-slide pictures with speaker notes and visibility retained. You can place new objects on top. Import rejects truncated decks and presentations over the editing or media limits.

## Architecture

- **shara2e7-core** reads a byte slice with `open`. Each slide carries a Rosoom page in CSS pixels, paragraph runs, notes and visibility. Nosos shapes the text with bundled fonts by default. A small adapter places glyph outlines in the display list so sizes, colours, alignment and paragraph direction survive rendering.
- **shara2e7-render** rasterizes a slide or thumbnail through Rosoom and tiny-skia. Neither this crate nor the core depends on Slint.
- **shara2e7-slint** exports the embeddable [Slides component](slint/src/viewer.slint) and a Rust `viewer(deck)` window. Supply raster images and callbacks directly when embedding. The title bar, chrome colours, window behaviour and UI font come from [Maktab-Kit](https://github.com/Hamza-Labs-Core/Maktab-Kit): `build.rs` compiles the windows with the kit as the `@maktab-kit` library, so a host that imports `viewer.slint` passes the same library path. Slides takes the host's kit theme and keeps the Shara2e7 accent. A worker rasterizes frames and thumbnails. The viewer caches thumbnails on demand and discards obsolete frames. Register `on_link` on the window to handle untrusted targets.
- **shara2e7** is the desktop host. An optional second path writes a window snapshot and closes the viewer.

### WASM and runtime fonts

Build `shara2e7-core` and `shara2e7-render` with `--no-default-features` to omit bundled fonts. On `wasm32`, use `open`, `render` and `shara2e7_core::write::write_pptx_bytes` for in-memory work. Atomic disk saves are available on native targets.

Before requesting slides, use `shara2e7_core::FontRegistry::default().register(name, 400, false, bytes, 0)` to register trusted Carlito and Noto Naskh Arabic fonts. Registration is process-wide. Without fonts, imported text can be missing and the slide is marked truncated. After adding fonts, call `deck.reset_font_cache()` and fetch slides again with `deck.slide(index)` to rebuild glyph outlines, including master artwork.

## Format coverage

| Area | Working subset | Limitations |
| --- | --- | --- |
| PPTX | Presentation order and size, slide visibility, notes, master and layout artwork, placeholder frames and text defaults, backgrounds, theme colour maps, font aliases, luminance, tint, shade and alpha | Partial style cascade and theme matrices. No animations or transitions. |
| Drawing | Rosoom presets with numeric adjustments, custom line and Bézier paths, fills, strokes, rotation, flips, nested groups, embedded PNG, JPEG, GIF and BMP, crop, stretch and tile | Guide formulae, arc commands, complex gradients, effects and vector picture formats are incomplete. |
| Text | Arabic shaping, bidi, run font and colour, paragraph alignment, explicit autofit scale and line spacing reduction, insets, anchoring, columns, indentation, character bullets, hanging indents and numbered lists | Font substitution, wrapping, overflow, spacing and numbering formats can differ from Office. Links use object bounds. |
| Tables | PPTX grid spans, merged cells, RTL grids, cell margins, fills, borders and table styles | Built-in styles approximate the default Office accent treatment. ODP uses equal cell sizes and simplified borders. |
| ODP | Page layouts and masters, named and inherited styles, text frames, polygons, paths, lines, transformed groups, images, links, notes, visibility and simple tables | Partial placeholder, transform and list support. No enhanced geometry formula language. |
| Other content | Charts, SmartArt and media have placeholder representations | No chart engine, SmartArt layout or playback. |

## Attachment handling

The importer works in memory. It rejects unsafe archive names and symlinks, DTDs, deeply nested XML and over-budget input. Limits include 32 MiB input, 4,096 ZIP entries, 16 MiB per entry, 64 MiB expanded, a 250× expansion ratio, 6 MiB per XML part, 100,000 nodes per part and 512 slides. Slides are imported lazily on navigation or thumbnail request using a deterministic per-slide budget, with bounded LRU caches for imported slides, master/layout artwork and decoded pictures (including CMYK JPEGs). Custom paths are capped at 4,096 points per path and 16,384 points per slide, and the renderer preflights scanline edge complexity and shader cost before rasterizing. Check `Slide::truncated` and `Deck::any_truncated()` for incomplete content (also surfaced as a compact info bar in the viewer) and `Slide::jumps` for internal navigation. The desktop host reads at most the input cap plus one byte.

No resource is fetched from a URL or the filesystem during import. Inspect `Deck::external`, page links and placeholder references before offering actions. The standalone viewer only reports clicked URLs. Macros, OLE and ActiveX are never executed. These limits can reject large legitimate decks. For email integration, run import and rendering in a worker with host-enforced time and memory limits.

Run `cargo +nightly fuzz run attachment` and `cargo +nightly fuzz run pptx` with cargo-fuzz on a supported sanitizer platform. Tests build archives from XML. To deliberately regenerate the examples and PNG references set `UPDATE_GOLDENS=1` for the render crate's golden tests, then inspect the results and run the tests again with the variable unset.

See the [regression log](docs/reproductions.md) and the PPTX references for [multiline Arabic](docs/pptx-text.png) and [RTL tables](docs/pptx-table.png).

## Roadmap

1. Embed the desktop viewer in Bareed for attachment previews.
2. Reuse the same importer and display list in Bareed Mobile.
3. Extend the editor with Jadawel charts and richer tables.

## License

Shara2e7 is licensed under [MPL-2.0](LICENSE). Slint uses its royalty-free licence option. Applications embedding the viewer must follow Slint's terms. Dependencies retain their own licences. Include the [font licence notices](docs/font-licenses) for the fonts bundled by Nosos when redistributing the viewer. The app interface uses the Alexandria typeface bundled with [Maktab-Kit](https://github.com/Hamza-Labs-Core/Maktab-Kit) (SIL OFL 1.1); the same variable face is available for slide text at regular and bold weights. PPTX stores the name Alexandria, so other applications may substitute if the font is unavailable.
