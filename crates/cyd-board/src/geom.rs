//! Geometry and pixel packing: no hardware, no `esp-hal`, host-tested.
//!
//! The panel has no framebuffer on this part (153.6 KB for a full 240×320 RGB565
//! frame, and there is no PSRAM), so every drawing operation is expressed as a
//! clipped rectangle plus a run of 16-bit pixels streamed in small chunks.

use crate::{PANEL_H, PANEL_W};

pub const GLYPH_W: u16 = 5;
pub const GLYPH_H: u16 = 7;
/// Glyph cell incl. one column of spacing.
pub const GLYPH_ADVANCE: u16 = GLYPH_W + 1;
/// Line pitch: glyph height plus two rows of leading.
pub const LINE_ADVANCE: u16 = GLYPH_H + 2;

/// Largest pixel run we are willing to build on the stack: 64 px = 128 bytes.
pub const CHUNK_PX: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }

    pub const fn full_screen() -> Self {
        Self::new(0, 0, PANEL_W, PANEL_H)
    }

    pub const fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// Clip against the panel. Returns `None` when nothing would be drawn, so callers
    /// cannot stream pixels to an off-panel window (the display answers junk rather
    /// than complaining).
    pub const fn clipped(&self) -> Option<Self> {
        if self.is_empty() {
            return None;
        }
        let x0 = self.x;
        let y0 = self.y;
        if x0 >= PANEL_W || y0 >= PANEL_H {
            return None;
        }
        let x1 = if self.x.saturating_add(self.w) > PANEL_W {
            PANEL_W
        } else {
            self.x.saturating_add(self.w)
        };
        let y1 = if self.y.saturating_add(self.h) > PANEL_H {
            PANEL_H
        } else {
            self.y.saturating_add(self.h)
        };
        Some(Self::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub const fn pixel_count(&self) -> u32 {
        self.w as u32 * self.h as u32
    }
}

/// Pixel width of a string drawn with the built-in font: glyph cells minus the
/// trailing spacing column, so text width is exact for layout.
pub const fn text_width(len: usize) -> u16 {
    if len == 0 {
        0
    } else {
        (len as u16) * GLYPH_ADVANCE - 1
    }
}

/// Write `count` pixels of `colour` into `buf` (big-endian RGB565, which is what the
/// panel expects). Kept separate from the SPI call so the byte order is testable:
/// getting this backwards is what makes a "red" fill show up blue.
pub fn fill_run(buf: &mut [u8], colour: u16, count: usize) {
    let [hi, lo] = colour.to_be_bytes();
    let mut i = 0;
    while i < count && i * 2 + 1 < buf.len() {
        buf[i * 2] = hi;
        buf[i * 2 + 1] = lo;
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_screen_is_the_panel() {
        assert_eq!(Rect::full_screen().clipped(), Some(Rect::full_screen()));
    }

    #[test]
    fn off_panel_rects_are_dropped() {
        assert_eq!(Rect::new(PANEL_W, 0, 10, 10).clipped(), None);
        assert_eq!(Rect::new(0, PANEL_H, 10, 10).clipped(), None);
        assert_eq!(Rect::new(0, 0, 0, 10).clipped(), None);
    }

    #[test]
    fn oversize_rects_are_clipped_to_the_panel() {
        assert_eq!(
            Rect::new(200, 300, 100, 100).clipped(),
            Some(Rect::new(200, 300, PANEL_W - 200, PANEL_H - 300))
        );
        // saturating_add, not panic-at-overflow
        assert_eq!(
            Rect::new(239, 319, u16::MAX, u16::MAX).clipped(),
            Some(Rect::new(239, 319, 1, 1))
        );
    }

    #[test]
    fn text_width_has_no_trailing_gap() {
        assert_eq!(text_width(0), 0);
        assert_eq!(text_width(1), GLYPH_W);
        assert_eq!(text_width(2), GLYPH_W * 2 + 1);
    }

    #[test]
    fn pixels_are_big_endian_rgb565() {
        let mut buf = [0u8; 4];
        fill_run(&mut buf, 0xF800, 2); // pure red
        assert_eq!(buf, [0xF8, 0x00, 0xF8, 0x00]);
    }

    #[test]
    fn fill_run_never_writes_past_the_buffer() {
        let mut buf = [0u8; 3];
        fill_run(&mut buf, 0xFFFF, 64);
        assert_eq!(buf, [0xFF, 0xFF, 0x00]);
    }
}
