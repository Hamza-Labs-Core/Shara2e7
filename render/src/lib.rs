// SPDX-License-Identifier: MPL-2.0
//! CPU rendering at the slide aspect ratio.
use anyhow::Result;
pub use rosoom_render::sk::Pixmap;
use shara2e7_core::Slide;
pub fn render(slide: &Slide, long_edge: u32) -> Result<Pixmap> {
    let p = &slide.page;
    let scale = long_edge as f32 / p.width.max(p.height);
    let dim = |v: f32| (v * scale).round().max(1.) as u32;
    rosoom_render::render(p, dim(p.width), dim(p.height), &rosoom_render::LocalText)
}
pub fn thumbnail(slide: &Slide) -> Result<Pixmap> {
    render(slide, 192)
}
