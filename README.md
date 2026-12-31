<img src="assets/logo.svg" alt="Shara2e7 logo" width="64" height="64">

[![Made with Slint](https://slint.dev/logo/MadeWithSlint-logo-light.svg)](https://slint.dev)

# Shara2e7 · شرائح

شرائح means “slides” in Arabic. Shara2e7 is an Arabic-first presentation viewer and editor for PPTX and ODP files. It runs as a desktop application, and its viewer embeds in other Slint apps.

![Arabic slide in the viewer](docs/arabic.png)
![English slide in the viewer](docs/english.png)

## Run

Use stable Rust with the desktop prerequisites for Slint 1.19.1. On Ubuntu install libfontconfig1-dev, libxkbcommon-dev and libwayland-dev. On Linux the presenter uses alsa-utils for microphone recording and playback. The built-in WAV reader and movie writer run offline. Decoding compressed audio in imported decks requires a local FFmpeg installation.

```sh
cargo build --release --locked -j 4
cargo test --release --locked -j 4
cargo run --release --locked -p shara2e7 -- docs/arabic.odp
```

The app has one window, the editor. It starts on a blank 16:9 deck, or on the file passed to it. With nothing selected, Right, Down, N, Enter, Space and Page Down show the next slide. Left, Up, P and Page Up go back. Home and End show the first and last slides. Use the bar at the bottom to zoom, show or hide the panes and read about the app. In the dark appearance, a slide without a background of its own is drawn on a dark page, and so is its thumbnail in the slides pane. The page button or Ctrl+Shift+9 shows them in white. The show, saving and exporting always use the real colors. Settings (Ctrl+,) has the language, the theme and the dark page, one choice for all Maktab apps that use the shared Settings. F1 opens the user guide, which is built in and also in [docs/guide](docs/guide/en/01-start-here.md). Ctrl+click follows a link in an unchanged slide. Web and mail addresses open only after you confirm the full address.

F5 opens the audience view fullscreen on a second monitor when the window system exposes one. With a single monitor or unavailable monitor information, the audience view opens in a separate movable window so notes and the end button remain accessible. Click the audience view to advance. The presenter keeps notes, the next visible slide and a timer in the original window. Escape ends the presentation.

## Edit a presentation

Run `shara2e7` for a blank deck or `shara2e7 FILE` to open one. `edit` and `--edit` are still accepted. The slides show at once and become editable a moment later.

Use **+ Slide** to choose a layout. Select an object to edit its geometry, text and colors. Drag it to move, drag an edge or corner to resize, and double-click a shape to type on the slide. Select a table cell to change its text in the inspector. Press **Esc** to finish inline editing. **Ctrl+Z**, **Ctrl+Y** and **Ctrl+Shift+Z** step through history. Use **F5** to present the current unsaved deck or **Shift+F5** to start at the current slide. Hidden slides are skipped, and remain available in the editor. The editor shows the current slide, notes and next visible slide. The audience window opens fullscreen on another monitor when available and stays movable on a single monitor.

Choose **Video or sound** in **More** to embed a local clip. Select it and use **Trim, captions and playback** to set a range, poster, bookmarks and subtitles. Press **V** to play or pause. The desktop app reads the length and size of MP4, WebM, WAV and GIF files itself and plays GIF and WAV. For everything else it looks for ffprobe, ffmpeg and ffplay on the system path, and shows the poster without them. It never downloads a decoder or follows a media URL.

To add a picture, use **Picture** in the **More** toolbar, drag a file onto the window, or press **Ctrl+V** with a picture or a copied file on the clipboard. PNG, JPEG, GIF, BMP and WebP work. A picture wider or taller than 2933 pixels, or over 4 MB, is made smaller. A corner keeps the proportions unless you turn off **Lock proportions** in the inspector. Double-click a picture to crop it: drag the handles to cut, drag inside to move the picture behind the frame, and press **Esc** or **Enter** to finish. The inspector also replaces the picture, sets the crop in numbers, and holds the description that screen readers read.

To work on several objects, drag a box around them, hold **Shift** while you click, or press **Ctrl+A**. **Ctrl+C**, **Ctrl+X**, **Ctrl+V** and **Ctrl+D** copy, cut, paste and duplicate them, also between windows. With no object selected, they work on the slide, or on all the slides you chose in the slides pane with **Shift** or **Ctrl**. **Ctrl+Shift+V** pastes with the colours and font of the current slide. Text copied in another app becomes a text box. **Ctrl+G** groups objects and **Ctrl+Shift+G** ungroups them. A second click selects the object inside a group. The inspector aligns objects and makes the gaps between them equal. While you drag, lines show where an object meets the others or the slide; hold **Alt** to move freely.

From the keyboard, **Tab** goes from object to object on the slide, and the arrows move the selected one by 8 pixels, or by 1 with **Ctrl**.

**Ctrl+F** finds text on all slides and in the notes, and **Ctrl+H** replaces it. **Enter** or **F3** goes to the next place, with **Shift** to the one before, and **Esc** closes the bar. Arabic is found without its vowel signs, tatweel and kinds of alef, unless you choose exact letters. **Replace all** is one undo step.

**Ctrl+S** saves the open presentation. New presentations and other formats open **Save as**. Use **Ctrl+Shift+S** or **F12** to choose a new `.pptx` file in the system's own window. **Ctrl+N** opens a new presentation and **Ctrl+O** opens files, each in a window of its own. The **File** menu and the command field (**Ctrl+K**) list the ten files opened last; the list stays on the computer. The new version is written beside the file, read back and only then put in its place. What you did not edit stays in the file as it was. When a save leaves something of the opened file out, such as its macros or animations of edited paragraphs that can no longer be matched to their text, a dialog lists each kind with its slides, and says which slides become pictures. You can save a copy, replace the file or cancel. The same dialog asks when another program changed the file. If a save was cut short, the next time you open the file the app offers the other version once. The system asks before **Save as** or **Export** replaces a file. On a Linux desktop without such a window, the path is typed, and a file that is there is never replaced. **Export** leaves the saved revision unchanged.

PowerPoint slides open with every object in its place. Text, shapes, tables and pictures can be edited; charts, SmartArt, connectors, video and other objects can be moved, resized, copied and deleted, and the line of a connector can get another color. Saving starts from the opened file: a part that was not edited is written back unchanged, and an edited object keeps the rest of its look, links and animation. Macros are left out, and a signature is removed. ODP slides, and PowerPoint files with an unusual structure, open as full-slide pictures with speaker notes and visibility retained. You can place new objects on top. A truncated deck, or one over the editing or media limits, opens in the same window for reading only, with a line that says why.

**Save as** and **Export** show the same list before they ask for a name, when the new file would leave something out.

**Print** (**Ctrl+P**) shows the pages before they are printed or saved as a PDF: the slides, notes pages, or handouts with 2, 3, 4, 6 or 9 slides on a page. **Save as PDF** makes pages as large as the slides. The PDF keeps text that can be searched and copied, shapes, web links and a list of the slides.

## Architecture

- **shara2e7-core** reads a byte slice with `open`. Each slide carries a Rosoom page in CSS pixels, paragraph runs, notes and visibility. Nosos shapes the text with bundled fonts by default. A small adapter places glyph outlines in the display list so sizes, colours, alignment and paragraph direction survive rendering.
- **shara2e7-render** rasterizes a slide or thumbnail through Rosoom and tiny-skia. Neither this crate nor the core depends on Slint.
- **shara2e7-slint** holds the embeddable [Slides component](slint/src/viewer.slint) and the editor window, which `open_deck(deck, path)` opens on a presentation. Supply raster images and callbacks directly when embedding. The title bar, chrome colours, window behaviour and UI font come from [Maktab-Kit](https://github.com/Hamza-Labs-Core/Maktab-Kit): `build.rs` compiles the windows with the kit as the `@maktab-kit` library, so a host that imports `viewer.slint` passes the same library path. Slides takes the host's kit theme and keeps the Shara2e7 accent. Workers rasterize frames, draw thumbnails and import the deck for editing. Obsolete frames are discarded.
- **shara2e7** is the desktop host. An optional second path, ending in `.png`, writes a snapshot of the window and closes it.

### Diagnostic log

For a desktop diagnostic run, set `SHARA2E7_TRACE_FILE` to a new file path before starting the app. The first relevant operation creates the file. It holds up to 4,096 event names and system error categories for outline, crop, text layout and save operations. It excludes document content, paths and error messages. An existing file is left untouched. Unset the variable to turn file logging off.

### WASM and runtime fonts

Build `shara2e7-core` and `shara2e7-render` with `--no-default-features` to omit bundled fonts. On `wasm32`, use `open`, `render` and `shara2e7_core::write::write_pptx_bytes` for in-memory work. Atomic disk saves are available on native targets.

Before requesting slides, use `shara2e7_core::FontRegistry::default().register(name, 400, false, bytes, 0)` to register trusted Carlito and Noto Naskh Arabic fonts. Registration is process-wide. Without fonts, imported text can be missing and the slide is marked truncated. After adding fonts, call `deck.reset_font_cache()` and fetch slides again with `deck.slide(index)` to rebuild glyph outlines, including master artwork.

## Format coverage

| Area | Working subset | Limitations |
| --- | --- | --- |
| PPTX | Presentation order and size, slide visibility, notes, master and layout artwork, placeholder frames and text defaults, backgrounds, theme colour maps, font aliases, luminance, tint, shade and alpha | Partial style cascade and theme matrices. The editor and movie export support timed animations, paths, triggers and Morph. The presenter also supports Zoom navigation and plays embedded audio. Complex effects may look different. |
| Drawing | Rosoom presets with numeric adjustments, custom line and Bézier paths, fills, strokes, rotation, flips, nested groups, embedded PNG, JPEG, GIF and BMP, crop, stretch and tile | Guide formulae, arc commands, complex gradients, effects and vector picture formats are incomplete. |
| Text | Arabic shaping, bidi, run font and colour, paragraph alignment, explicit autofit scale and line spacing reduction, insets, anchoring, columns, indentation, character bullets, hanging indents and numbered lists | Font substitution, wrapping, overflow, spacing and numbering formats can differ from Office. Links use object bounds. |
| Tables | PPTX grid spans, merged cells, RTL grids, cell margins, fills, borders and table styles | Built-in styles approximate the default Office accent treatment. ODP uses equal cell sizes and simplified borders. |
| ODP | Page layouts and masters, named and inherited styles, text frames, polygons, paths, lines, transformed groups, images, links, notes, visibility and simple tables | Partial placeholder, transform and list support. No enhanced geometry formula language. |
| Video and sound | Embed local clips and captions, trim, set fades and play in the editor and slide show | GIF and WAV play directly. Other formats use local ffprobe, ffmpeg and ffplay, and show their poster without them. A static export shows the poster. |

## Attachment handling

The importer works in memory. It rejects unsafe archive names and symlinks, DTDs, deeply nested XML and over-budget input. Limits include 32 MiB input, 16,384 ZIP entries, 16 MiB per entry, 64 MiB expanded, a 250× expansion ratio, embedded clips beside that with 128 MiB each, 512 MiB together and a 20× expansion ratio, 6 MiB and 100,000 nodes per XML part, and 2,048 slides. The one part with all slides of an OpenDocument file, and a flat OpenDocument file, can have 16 MiB, 500,000 nodes and 1,000,000 attributes, with 6 MiB and 100,000 nodes for each slide and for what is around the slides. Slides are imported lazily on navigation or thumbnail request using a deterministic per-slide budget, with bounded LRU caches for imported slides, master/layout artwork and decoded pictures (including CMYK JPEGs). Custom paths are capped at 4,096 points per path and 16,384 points per slide, and the renderer preflights scanline edge complexity and shader cost before rasterizing. Check `Slide::truncated` and `Deck::any_truncated()` for incomplete content (also surfaced as a compact info bar in the embedded viewer) and `Slide::jumps` for internal navigation. The desktop host reads at most the input cap plus one byte.

No resource is fetched from a URL or the filesystem during import. Inspect `Deck::external`, page links and placeholder references before offering actions. The app opens only web and mail addresses, after a confirmation that shows the address. Macros, OLE and ActiveX are never executed. These limits can reject large legitimate decks. For email integration, run import and rendering in a worker with host-enforced time and memory limits.

Run `cargo +nightly fuzz run attachment` and `cargo +nightly fuzz run pptx` with cargo-fuzz on a supported sanitizer platform. Tests build archives from XML. To deliberately regenerate the examples and PNG references set `UPDATE_GOLDENS=1` for the render crate's golden tests, then inspect the results and run the tests again with the variable unset.

See the [regression log](docs/reproductions.md) and the PPTX references for [multiline Arabic](docs/pptx-text.png) and [RTL tables](docs/pptx-table.png).

## Roadmap

1. Embed the desktop viewer in Bareed for attachment previews.
2. Reuse the same importer and display list in Bareed Mobile.
3. Extend the editor with Jadawel charts and richer tables.

## License

Shara2e7 is licensed under [MPL-2.0](LICENSE). Slint uses its royalty-free licence option. Applications embedding the viewer must follow Slint's terms. Dependencies retain their own licences. Include the [font licence notices](docs/font-licenses) for the fonts bundled by Nosos when redistributing the viewer. The app interface uses the Alexandria typeface bundled with [Maktab-Kit](https://github.com/Hamza-Labs-Core/Maktab-Kit) (SIL OFL 1.1); the same variable face is available for slide text at regular and bold weights. Some icons are adapted from [Tabler Icons](https://tabler.io/icons) (MIT). [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) has the licenses of the icons and the fonts, and `LIBRARY-LICENSES.txt`, which the release writes, those of the libraries. Both come with every download. PPTX stores the name Alexandria, so other applications may substitute if the font is unavailable.
