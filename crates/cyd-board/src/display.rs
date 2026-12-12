//! Display driver for the classic CYD panel (ILI9341-family, 240×320, SPI).
//!
//! Only the `hardware` feature pulls this in, because it needs esp-hal. The parts that
//! can be wrong silently — clipping, pixel byte order, glyph bits — live in
//! [`crate::geom`] and [`crate::font`] and are tested on the host instead.
//!
//! No framebuffer: a full 240×320 RGB565 frame is 153.6 KB and this part has no PSRAM,
//! so every operation is a clipped rectangle streamed in 128-byte chunks. That is why
//! full-screen animated content is out of scope — a fill is visible as it is written.

use esp_hal::Blocking;
use esp_hal::gpio::Output;
use esp_hal::spi::master::Spi;
use esp_hal::time::{Duration, Instant};

use crate::font::{self, GLYPH_COLS};
use crate::geom::{CHUNK_PX, GLYPH_ADVANCE, GLYPH_H, LINE_ADVANCE, Rect, fill_run};
use crate::{PANEL_H, PANEL_W};

/// Longest single glyph cell: advance × line pitch, in pixels.
const CELL_PX: usize = GLYPH_ADVANCE as usize * LINE_ADVANCE as usize;

#[derive(Clone, Copy, Debug, Default)]
pub struct Config {
    /// Send INVON. ST7789-class IPS panels usually want `true`, ILI9341-class `false`
    /// (which is the default). Measured on hardware: bringup-log §2.
    pub inverted: bool,
}

pub struct Display<'d> {
    spi: Spi<'d, Blocking>,
    dc: Output<'d>,
    cs: Output<'d>,
}

fn wait_ms(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

impl<'d> Display<'d> {
    /// Take ownership of the bus and the two control lines. The caller builds the SPI
    /// peripheral with its pins, because those types are chip-specific.
    pub fn new(spi: Spi<'d, Blocking>, dc: Output<'d>, cs: Output<'d>) -> Self {
        Self { spi, dc, cs }
    }

    pub fn panel_size(&self) -> (u16, u16) {
        (PANEL_W, PANEL_H)
    }

    fn cmd(&mut self, byte: u8) {
        self.dc.set_low();
        let _ = self.spi.write(&[byte]);
    }

    fn data(&mut self, bytes: &[u8]) {
        self.dc.set_high();
        let _ = self.spi.write(bytes);
    }

    fn cmd_data(&mut self, cmd: u8, bytes: &[u8]) {
        self.cmd(cmd);
        self.data(bytes);
    }

    /// Generic ILI9341/ST7789 init: software reset, sleep out, 16-bit colour, MADCTL
    /// MX|BGR (0x48 — confirmed on this panel: docs/bringup-log.md §2), inversion per
    /// config, display on.
    pub fn init(&mut self, config: &Config) {
        self.cs.set_low();
        wait_ms(20);
        self.cmd(0x01); // software reset
        wait_ms(150);
        self.cmd(0x11); // sleep out
        wait_ms(150);
        self.cmd_data(0x3A, &[0x55]); // 16 bits per pixel
        wait_ms(10);
        self.cmd_data(0x36, &[0x48]); // MADCTL: MX | BGR
        self.cmd(if config.inverted { 0x21 } else { 0x20 });
        wait_ms(10);
        self.cmd(0x29); // display on
        wait_ms(50);
        self.cs.set_high();
    }

    fn set_window(&mut self, r: Rect) {
        let (x0, y0) = (r.x, r.y);
        let x1 = r.x + r.w - 1;
        let y1 = r.y + r.h - 1;
        self.cmd(0x2A);
        self.data(&[(x0 >> 8) as u8, x0 as u8, (x1 >> 8) as u8, x1 as u8]);
        self.cmd(0x2B);
        self.data(&[(y0 >> 8) as u8, y0 as u8, (y1 >> 8) as u8, y1 as u8]);
        self.cmd(0x2C); // memory write
    }

    /// Fill a rectangle. Clipped to the panel; off-panel rectangles are dropped with a
    /// `false` rather than streamed, because a panel answers junk instead of complaining.
    pub fn fill(&mut self, rect: Rect, colour: u16) -> bool {
        let Some(r) = rect.clipped() else {
            return false;
        };
        self.cs.set_low();
        self.set_window(r);

        let mut buf = [0u8; CHUNK_PX * 2];
        fill_run(&mut buf, colour, CHUNK_PX);
        let mut remaining = r.pixel_count();
        while remaining > 0 {
            let px = core::cmp::min(remaining, CHUNK_PX as u32) as usize;
            self.data(&buf[..px * 2]);
            remaining -= px as u32;
        }
        self.cs.set_high();
        true
    }

    pub fn fill_screen(&mut self, colour: u16) {
        self.fill(Rect::full_screen(), colour);
    }

    /// Draw one cell per character: glyph pixels in `fg`, the rest in `bg`. Unknown
    /// characters render as blank space (see [`crate::font`]).
    pub fn draw_text(&mut self, x: u16, y: u16, text: &str, fg: u16, bg: u16) {
        let mut cell = [0u8; CELL_PX * 2];
        let mut pen = x;
        for ch in text.chars() {
            let glyph = font::glyph(ch);

            // Build the cell: LINE_ADVANCE rows of GLYPH_ADVANCE columns.
            let mut i = 0;
            for row in 0..LINE_ADVANCE {
                for col in 0..GLYPH_ADVANCE {
                    let set = match glyph {
                        Some(g) if row < GLYPH_H && col < GLYPH_ADVANCE - 1 => {
                            let c = col as usize;
                            c < GLYPH_COLS && (g[c] >> row) & 1 == 1
                        }
                        _ => false,
                    };
                    let colour = if set { fg } else { bg };
                    fill_run(&mut cell[i..], colour, 1);
                    i += 2;
                }
            }

            let cell_rect = Rect::new(pen, y, GLYPH_ADVANCE, LINE_ADVANCE);
            if !self.fill(cell_rect, bg) {
                return; // off panel: stop rather than write garbage
            }
            self.cs.set_low();
            self.set_window(cell_rect);
            self.data(&cell);
            self.cs.set_high();
            pen += GLYPH_ADVANCE;
        }
    }

    /// A rectangle outline, drawn as four fills — the P1 geometry check.
    pub fn border(&mut self, thickness: u16, colour: u16) {
        let _ = self.fill(Rect::new(0, 0, PANEL_W, thickness), colour);
        let _ = self.fill(
            Rect::new(0, PANEL_H - thickness, PANEL_W, thickness),
            colour,
        );
        let _ = self.fill(Rect::new(0, 0, thickness, PANEL_H), colour);
        let _ = self.fill(
            Rect::new(PANEL_W - thickness, 0, thickness, PANEL_H),
            colour,
        );
    }
}
