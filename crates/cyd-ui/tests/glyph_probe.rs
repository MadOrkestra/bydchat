//! One-off probe: does the Boutique face carry arrow glyphs? (bench, 2026-12-17 — the
//! drawn chevron read ugly; a real glyph is the better mark). Delete once answered.
use cyd_ui::draw_probe_text;
use embedded_graphics::Pixel;
use embedded_graphics::draw_target::DrawTarget;
use embedded_graphics::geometry::{OriginDimensions, Size};
use embedded_graphics::pixelcolor::Rgb565;

struct Counting {
    pixels: u32,
}

impl DrawTarget for Counting {
    type Color = Rgb565;
    type Error = core::convert::Infallible;
    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for _ in pixels {
            self.pixels += 1;
        }
        Ok(())
    }
}

impl OriginDimensions for Counting {
    fn size(&self) -> Size {
        Size::new(240, 320)
    }
}

#[test]
fn probe() {
    for c in ["↑", "⌃", "˄", "▲", "‹", "ˆ", "^", "A", "8"] {
        let mut d = Counting { pixels: 0 };
        draw_probe_text(&mut d, c);
        println!("{c:?} -> {} pixels", d.pixels);
    }
}
