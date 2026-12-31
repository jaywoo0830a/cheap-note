//! What the canvas is asked to paint: the desk, the paper, the page's picture, and the ink.
//!
//! The view builds a canvas description each frame. The installed surface uses [`plan`] to
//! reuse finished ink while the page moves underneath the interface.
//!
//! The colours are [`Hsla`](gpui_kit::Hsla) because the view computes them from the theme; they are
//! converted to whatever the renderer wants at the far end of the seam.

pub mod canvas;
mod image;
pub use image::{PageFormat, PageImage, PageLayout};
pub mod plan;

pub use canvas::{Canvas, Ink, Page, Rect};

use gpui_kit::{rgb, rgba, Hsla};

/// An ink colour — `0xRRGGBB`, or `0xAARRGGBB` for a highlighter — as a colour the canvas can paint.
///
/// The one conversion from the *format's* colour to the *view's*, and it lives here rather than in a
/// renderer because two things need the same answer: the surface that draws the ink, and the app's own
/// preview of a highlighter's band ([`crate::app`]). Two conversions would be two colours, and a
/// preview that did not match the ink it previews is the kind of bug nobody reports and everybody
/// notices.
pub fn ink_colour(color: u32) -> Hsla {
    let alpha = note_format::ink::alpha_of(color);
    if alpha >= 1.0 {
        return rgb(color).into();
    }

    let byte = (alpha * 255.0).round() as u32;
    let (r, g, b) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);

    rgba((r << 24) | (g << 16) | (b << 8) | byte).into()
}
