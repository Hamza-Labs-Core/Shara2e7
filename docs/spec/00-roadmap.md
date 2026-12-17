# Shara2e7 — Multi-Phase Product Roadmap (Maktab Suite Presentation Editor)

**License:** MPL-2.0 (`cargo-deny` enforced; permissive-only dependencies)  
**Security Posture:** `#![forbid(unsafe_code)]` across core/render crates, zero macros/ActiveX/external-media fetching, strict OPC/ZIP/XML/image/font budgets, full Arabic/RTL & Latin shaping via `nosos-text`.

## Architecture Overview
- `core` (`shara2e7-core`) — Hardened deck IR (`Deck`, `Slide`, masters/layouts, shapes, text frames, tables, charts, media, speaker notes), `.pptx`/`.odp`/`.ppt` parsers, and Phase 2+ editing/export engine.
- `render` (`shara2e7-render`) — Deterministic slide rasterizer (tiny-skia + `nosos-text` + `rosoom-render` for DrawingML/diagrams), thumbnail generator, and presenter/export renderer.
- `slint` (`shara2e7-slint`) — Embeddable Slint slide stage, filmstrip navigator, presenter view, and editor panels.
- `viewer` (`shara2e7`) — Standalone desktop & CLI binary.
- `fuzz` — Cargo-fuzz targets for untrusted `.pptx`, `.odp`, and attachment inputs.

## Phases

| Phase | Milestone | Status | Scope |
|---|---|---|---|
| **Phase 1** | Hardened Read-Only Presentation Viewer | **SHIPPED (`main`)** | `.pptx`, `.odp`, legacy `.ppt` read/render, strict ZIP/XML/font/pixel budgets, RTL/Arabic typography, fuzz targets, 100% green cross-platform CI. |
| **Phase 2** | Slide Organization, Authoring & Native `.pptx` / PDF Export | **NEXT** | `DeckSession` (undo/redo), slide reorder/add/duplicate/delete/hide, text box/shape/image/table editing, speaker notes editor, clean `.pptx` OPC writer, high-DPI PNG & multi-slide PDF handout export, Presenter Mode. |
| **Phase 3** | Slide Masters, Themes & Rich Media/Charts | Planned | Theme color/font schemes, master & layout inheritance editing, SmartArt/diagram live editing via `rosoom-core`, editable native charts via `jadawel-core`, crop/mask image controls. |
| **Phase 4** | Transitions, Animations & Full PowerPoint Parity | Planned | Deterministic slide transitions & entrance/emphasis/exit timelines, live Presenter View with timer/next-slide preview/laser pointer, `.odp` native writer, comments & review mode. |
| **Phase 5** | Suite Integration & Print/Accessibility Parity | Planned | Handout/notes-page imposition, accessible tagged PDF export, keyboard-first authoring & full Arabic UI localization. |
