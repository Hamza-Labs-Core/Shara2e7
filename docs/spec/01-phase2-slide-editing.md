# Shara2e7 — Phase 2 Specification: Slide Organization, Authoring & `.pptx` Export

## Goals
Turn Shara2e7 from a hardened read-only presentation viewer into a fast, secure, PowerPoint-class slide organizer and editor with native `.pptx` saving, PDF/image export, and Presenter Mode — keeping `#![forbid(unsafe_code)]`, strict resource budgets, and first-class Arabic/RTL text support.

## 1. Core Deck Editing Engine (`shara2e7-core::edit`)
- **`DeckSession`**: Wraps a parsed or new blank `Deck` (16:9 widescreen or 4:3 standard) with bounded undo/redo history (`VecDeque<DeckSnapshot>`, memory-capped).
- **Slide Organization**:
  - Add blank or layout-based slides (Title, Title + Content, Section Header, Two Content, Blank).
  - Duplicate, delete, reorder (drag/move), hide/unhide slides, and edit slide background fill (solid/gradient/image).
  - Edit speaker notes per slide (plain + bulleted UTF-8/Arabic text).
- **Slide Element Authoring**:
  - Insert, select, move, resize, rotate, reorder z-index, group/ungroup, and delete elements: Text Boxes, Basic Shapes (Rect, Rounded Rect, Oval, Arrow, Line), Images (PNG/JPEG/WebP bounded decode), and Simple Tables (add/remove rows & columns, cell text/fill).
  - Rich text formatting inside text boxes & shapes: paragraphs, bulleted/numbered lists, bold/italic/underline, font family/size/color, alignment, and explicit LTR/RTL paragraph direction.
  - Alignment & distribution tools + snap guides on the slide canvas.

## 2. Deterministic Writers & Exporters (`shara2e7-core::write`, `shara2e7-render::export`)
- **Native `.pptx` OPC Writer**:
  - Emits standards-compliant OOXML PresentationML packages (`[Content_Types].xml`, `_rels/.rels`, `ppt/presentation.xml`, `ppt/slides/slideN.xml`, `ppt/notesSlides/`, `ppt/media/`, slide layouts/masters).
  - Strict XML escaping, deterministic ZIP entries, zero macros/VBA/external relationships (`TargetMode="External"` sanitized/blocked unless explicit safe `http(s)` hyperlink).
  - Atomic save (temp file + rename) with contributing-input protection (never clobbers open source `.pptx` or imported image files without explicit target).
- **Slide Image & PDF Export**:
  - High-DPI PNG/JPEG export of all or selected slides (`72–600 DPI`, bounded pixel budget, background worker).
  - Multi-slide PDF export (1 slide/page or handout grid) via deterministic PDF writer.

## 3. Interactive Editor & Presenter Mode (`shara2e7-slint`, `shara2e7`)
- **Slide Filmstrip**: Live thumbnails with drag/button reorder, hide indicator, right-click duplicate/delete, and multi-select.
- **Stage Canvas**: Direct-manipulation selection handles, inline text editing, zoom fit/custom, and speaker notes drawer.
- **Presenter / Slideshow Mode**: Fullscreen slide presentation (`F5` / `Shift+F5`), keyboard navigation (`Space`/`Right`/`Left`/`Esc`), blackout/whiteout (`B`/`W`), and slide-jump overlay.
- **CLI Subcommands**: `export-images`, `export-pdf`, `extract-notes`, `merge-decks`, `info`.
- **Bilingual LTR/RTL UI & Privacy**: English & Arabic labels, zero raw input/path echoing in diagnostics, structured `tracing` file logging.

## 4. Verification & Acceptance Gates
- TDD unit tests in `core` and `render`: slide CRUD + undo/redo, element transforms, RTL text round-trip, `.pptx` write -> reload -> render parity, XML/ZIP injection resistance, budget caps (`max_slides`, `max_shapes`, `max_media_bytes`).
- Sync `rosoom-core`/`rosoom-render` workspace dependency to latest hardened `Rosoom` `main`.
- 100% green GitHub Actions CI (`macos-latest`, `ubuntu-latest`, `windows-latest`, `fuzz`, `CodeQL`), followed by independent review to `SHIP`.
