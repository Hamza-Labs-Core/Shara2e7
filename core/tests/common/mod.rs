// SPDX-License-Identifier: MPL-2.0

// Editor import and export validate text layout even when the test only
// inspects the document model. Use the same synthetic face as the render test.
pub fn register_test_font() {
    let bytes = std::fs::read("tests/fixtures/test-ink.ttf").unwrap();
    nosos_text::FontRegistry::default()
        .register("Carlito", 400, false, &bytes, 0)
        .unwrap();
}
