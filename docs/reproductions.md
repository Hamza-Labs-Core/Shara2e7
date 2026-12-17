# Review regression log

The original Windows release run at 9cfb5ff failed all 18 supplied tests. The expanded importer run failed 36 tests. Four Slint interaction tests also failed. These are recorded observations from those runs. The fixture sources are in [review.rs](../core/tests/review.rs) and the [Slint tests](../slint/src/lib.rs).

| Area | Observed failure before repair |
| --- | --- |
| Public current index | `index out of bounds: the len is 3 but the index is 18446744073709551615` |
| Shared master and images | `Some(presentation work limit)`, `slides without the master picture: [8, 9, 10, 11]` |
| Paragraphs and deck length | `Some(paragraph limit)`, `Some(glyph limit)` |
| Rotated scale and empty links | `bad group escaped or hid sibling` with 2 items instead of 1. The empty URL test failed `page.links.is_empty()`. |
| Breaks and flips | `newline glyphs [(0, 18.0)]`, `glyphs under sx=-1` |
| Placeholder and style precedence | `subtitle size 13.333333 px`. The override fixture measured 8 px instead of 36 px. |
| Run shaping and spacing | Two separate spans in the original joining test. Right-aligned text started at 460.32968 and 476.60703 px for the same visible character. The updated test compares actual glyph IDs across span boundaries. |
| Bullets | `["• One", "• "]`, `"2. X"` instead of `"1. X"`, and `"ü X"` in Wingdings. |
| Background and drawing styles | `1 layout items drawn`, `colour <prstClr val="red"/>`, and three items instead of two for a connector with no fill. |
| Groups and links | `group sibling of OLE dropped`, `mc:AlternateContent shape dropped`, `part path handed to on_link: ["ppt/slides/s1.xml"]` |
| Tables | `first RTL column drawn at the left` at 0 px instead of 100 px. A subsequent built-in header test found black text instead of white. |
| Images | The padding assertion failed for transparent first and last pixels and half opacity. The ODP fallback produced a placeholder instead of a shape. |
| ODP styles and pages | Page width 1280 instead of 960, `LibreOffice-style hidden slide shown`, `paint order [[255, 0, 0, 255], [255, 255, 204, 255]]` |
| ODP text | `end-aligned text starts at x=1.640625`, `"AبBC"` instead of `"A   ب\tB\nC"`, and `"• Two"` instead of `"2. Two"` |
| ODP geometry | `triangle drawn as a 4-corner rectangle`, `rotated shape at x=0`. The line and path fixture drew only one item. |
| Slint navigation and rendering | Right Arrow and Home both selected index 0 instead of 1. First frame width 2048 instead of 0 showed synchronous rendering. |
| Golden images | The new PPTX comparisons initially reported `The system cannot find the file specified.` The new line metrics changed 19,479 Arabic and 22,194 English channel samples. |
| Repository checks | `missing AboutSlint`, `missing Made with Slint`, `missing SPDX`, `missing fuzz run`, `missing 81498d2` |
| Round-3 review | Deck-wide 1.85 s deadline and 180k-glyph cap dropped trailing slides (`b4` 136/160, `b5` 83/120); non-evicting 32 Mi px picture cache dropped photos (`b1` 10/24, `b2` 10/12, `b3` 27/40); CMYK JPEGs > 4 MP rejected; uncapped `custGeom` points and uncharged edge/shader render cost (5–11 s); OLE `r:id` shadowed by `id="dummy"`; `Slide::truncated` hidden from UI; `startAt` reset on every paragraph; RTL alpha/roman bullets overlapped Latin text, `marR` ignored, positive indent overflowed; off-canvas shape dropped siblings; `dropped_picture` poisoned cached master artwork; `AboutSlint` had click-to-browser path; direct `<oleObj><pic>` without `Fallback` blank; table text in flipped `grpSp` mirrored. See [core/tests/round3.rs](../core/tests/round3.rs) and [render/tests/round3.rs](../render/tests/round3.rs). |

Run `cargo test --release --locked -j 4` with `UPDATE_GOLDENS` unset to compare against committed references.
