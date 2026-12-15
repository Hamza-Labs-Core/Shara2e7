// SPDX-License-Identifier: MPL-2.0
//! CPU rendering at the slide aspect ratio.
use anyhow::Result;
pub use rosoom_render::sk::Pixmap;
use shara2e7_core::Slide;
pub fn render(slide: &Slide, long_edge: u32) -> Result<Pixmap> {
    render_cancellable(slide, long_edge, &|| false)
}
pub fn render_cancellable(
    slide: &Slide,
    long_edge: u32,
    cancel: &dyn Fn() -> bool,
) -> Result<Pixmap> {
    let p = &slide.page;
    let scale = long_edge as f32 / p.width.max(p.height);
    let dim = |v: f32| (v * scale).round().max(1.) as u32;
    let (w, h) = (dim(p.width), dim(p.height));
    let scale = (w as f32 / p.width).min(h as f32 / p.height);
    let tr = shara2e7_core::Transform::from_row(
        scale,
        0.,
        0.,
        scale,
        (w as f32 - scale * p.width) / 2.,
        (h as f32 - scale * p.height) / 2.,
    );
    rosoom_render::viewport_cancellable(p, w, h, tr, &rosoom_render::LocalText, cancel)
}
pub fn thumbnail(slide: &Slide) -> Result<Pixmap> {
    render(slide, 192)
}
