//! Display driver for the classic CYD panel (ILI9341-family, 240×320, SPI).
//!
//! Only the `hardware` feature pulls this in, because it needs esp-hal. The parts that
//! can be wrong silently — clipping, pixel byte order, glyph bits — live in
//! [`crate::geom`] and [`crate::font`] and are tested on the host instead.
//!
//! No framebuffer: a full 240×320 RGB565 frame is 153.6 KB and this part has no PSRAM,
//! so every operation is a clipped rectangle streamed in 128-byte chunks. That is why
//! full-screen animated content is out of scope — a fill is visible as it is written.

use core::convert::Infallible;

use embedded_graphics::Pixel;
use embedded_graphics::draw_target::DrawTarget;
use embedded_graphics::geometry::{OriginDimensions, Point, Size};
use embedded_graphics::pixelcolor::IntoStorage;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::primitives::Rectangle as EgRect;
use esp_hal::Blocking;
use esp_hal::gpio::Output;
use esp_hal::spi::master::Spi;
use esp_hal::time::{Duration, Instant};

use crate::font::{self, GLYPH_COLS};
use crate::geom::{CHUNK_PX, GLYPH_ADVANCE, GLYPH_H, LINE_ADVANCE, Rect, fill_run};
use crate::{PANEL_H, PANEL_W};

/// SPI clock for the display bus. The CYD's ST7789/ILI9341 panels are specified far above
/// this (the CYD2USB reference config uses 55 MHz, TFT_eSPI's CYD config 40 MHz); 10 MHz
/// worked but made a full repaint visibly crawl top-to-bottom. 26 MHz is the fastest setting
/// both panels have taken without speckle or scrambling (40 MHz produced a scrambled image
/// on the CYD2USB units, 2026-12-14).
pub const BUS_HZ: u32 = 40_000_000; // 26 MHz -> 40 MHz measured: full repaint 168 -> 106 ms; 60 MHz is no faster, so the clock is no longer the bottleneck (#38)

/// Longest single glyph cell: advance × line pitch, in pixels.
const CELL_PX: usize = GLYPH_ADVANCE as usize * LINE_ADVANCE as usize;

/// Which controller init the panel needs. The pins are identical on both; only the
/// start-up sequence differs, and a wrong sequence leaves the glass white with the
/// backlight on (bringup-log §1e/§2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Panel {
    /// The classic CYD: ILI9341-family, MADCTL MX|BGR. Confirmed on the yellow board.
    #[default]
    Ili9341,
    /// The `CYD2USB` flavour (2.8" + resistive touch + micro-USB *and* USB-C): an ST7789
    /// that wants BGR with no mirror, `RAMCTRL 0xB0`, its own porches/gammas and
    /// inversion **off** (witnessmenow/ESP32-Cheap-Yellow-Display `DisplayConfig/CYD2USB`).
    Cyd2Usb,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Config {
    /// Send INVON. ST7789-class IPS panels usually want `true`, ILI9341-class `false`
    /// (which is the default). Measured on hardware: bringup-log §2.
    pub inverted: bool,
    /// Which controller init to run.
    pub panel: Panel,
}

pub struct Display<'d> {
    spi: Spi<'d, Blocking>,
    dc: Output<'d>,
    cs: Output<'d>,
    /// The window currently open on the panel, so consecutive draws on the same rectangle do
    /// not resend `0x2A`/`0x2B` (each pair costs a command phase at 10 MHz, and text draws
    /// dozens of runs per line).
    window: Option<Rect>,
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
        Self {
            spi,
            dc,
            cs,
            window: None,
        }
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
    /// Read the controller's ID register (0x04, RDDID): three bytes, e.g. 85 85 52 for an
    /// ST7789. Needs MISO on the display bus; harmless if the pin is not wired — the read
    /// just returns garbage, which is exactly what the bring-up log wants to see (#31).
    pub fn read_id(&mut self) -> [u8; 3] {
        // RDDID (0x04) answers with one dummy byte then the 3 ID bytes. CS must be low for
        // the whole exchange — without it the panel never sees the command and MISO reads
        // zeros (that is what the first read returned, 2026-12-14, #31).
        let mut buf = [0u8; 4];
        self.cs.set_low();
        self.dc.set_low();
        let _ = self.spi.write(&[0x04]);
        self.dc.set_high();
        let _ = self.spi.transfer(&mut buf);
        self.cs.set_high();
        [buf[1], buf[2], buf[3]]
    }

    pub fn init(&mut self, config: &Config) {
        match config.panel {
            Panel::Ili9341 => self.init_ili9341(config),
            Panel::Cyd2Usb => self.init_cyd2usb(config),
        }
    }

    fn init_ili9341(&mut self, config: &Config) {
        self.window = None;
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

    /// The `CYD2USB` ST7789 start-up, transcribed from TFT_eSPI's `ST7789_Init.h` with the
    /// CYD2USB settings (`TFT_RGB_ORDER TFT_BGR`, `TFT_INVERSION_OFF`). The reference
    /// sequence paints red first, before the sleep-out; kept, because the panel was
    /// confirmed to come up with it on hardware (bringup-log §2, 2026-12-14).
    fn init_cyd2usb(&mut self, config: &Config) {
        self.window = None;
        self.cs.set_low();
        // The reference sequence paints red before waking the panel. `fill` releases CS on
        // the way out, so take it back — otherwise everything below is sent to a
        // de-selected panel and the glass stays white (found on hardware 2026-12-14).
        self.fill(Rect::new(0, 0, PANEL_W, PANEL_H), 0xF800);
        self.cs.set_low();
        self.cmd(0x11); // sleep out
        wait_ms(120);
        self.cmd(0x13); // normal display mode on
        self.cmd_data(0x36, &[0x08]); // MADCTL: BGR only, no mirror
        self.cmd_data(0xB6, &[0x0A, 0x82]); // display function control
        self.cmd_data(0xB0, &[0x00, 0xE0]); // RAM control
        self.cmd_data(0x3A, &[0x55]); // 16 bits per pixel
        wait_ms(10);
        self.cmd_data(0xB2, &[0x0C, 0x0C, 0x00, 0x33, 0x33]); // porch control
        self.cmd_data(0xB7, &[0x35]); // gate control
        self.cmd_data(0xBB, &[0x28]); // VCOMS
        self.cmd_data(0xC0, &[0x0C]); // LCM control
        self.cmd_data(0xC2, &[0x01, 0xFF]); // VDV and VRH enable
        self.cmd_data(0xC3, &[0x10]); // VRH set
        self.cmd_data(0xC4, &[0x20]); // VDV set
        self.cmd_data(0xC6, &[0x0F]); // frame rate control
        self.cmd_data(0xD0, &[0xA4, 0xA1]); // power control
        self.cmd_data(
            0xE0,
            &[
                0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x32, 0x44, 0x42, 0x06, 0x0E, 0x12, 0x14, 0x17,
            ],
        ); // positive gamma
        self.cmd_data(
            0xE1,
            &[
                0xD0, 0x00, 0x02, 0x07, 0x0A, 0x28, 0x31, 0x54, 0x47, 0x0E, 0x1C, 0x17, 0x1B, 0x1E,
            ],
        ); // negative gamma
        self.cmd(if config.inverted { 0x21 } else { 0x20 }); // CYD2USB: inversion off
        self.cmd_data(0x2A, &[0x00, 0x00, 0x00, 0xEF]); // column window 0..239
        self.cmd_data(0x2B, &[0x00, 0x00, 0x01, 0x3F]); // row window 0..319
        wait_ms(120);
        self.cmd(0x29); // display on
        wait_ms(120);
        self.cs.set_high();
    }

    /// Select the write window. When the same window is already selected, re-issuing `0x2C`
    /// restarts the write pointer at the window's origin — cheaper than repeating the two
    /// address commands, and correct, which the earlier "skip everything" version was not:
    /// the RAM pointer advances with every pixel written, so a stream after a skipped
    /// address command lands somewhere else (that is what scrambled the panel on
    /// 2026-12-14).
    fn set_window(&mut self, r: Rect) {
        if self.window == Some(r) {
            self.cmd(0x2C);
            return;
        }
        self.window = Some(r);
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
        // Leaving the window open is deliberate: the next draw is usually the same rectangle
        // (a fill then its text), and `set_window` skips redundant commands.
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

/// `embedded-graphics` support: the P7 UI draws with real primitives (rectangles, lines,
/// circles, and `embedded-text`'s text boxes) instead of hand-placed glyph cells.
///
/// Colour conversion is `Rgb565` — the panel's native 16-bit format — so no colour
/// bookkeeping happens between the UI and the bus. The driver has no framebuffer, so every
/// call ends up as a window plus a stream: `fill_solid` maps to the existing `fill`, and
/// `draw_iter` batches consecutive pixels on the same row into runs so glyph-sized work
/// does not pay a window command per pixel.
impl OriginDimensions for Display<'_> {
    fn size(&self) -> Size {
        Size::new(PANEL_W as u32, PANEL_H as u32)
    }
}

impl DrawTarget for Display<'_> {
    type Color = Rgb565;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        // Pixels arrive in scan order for most primitives, so collect them into runs along
        // one row and flush each run with a single window command.
        const RUN: usize = 64;
        let mut run = [0u16; RUN];
        let mut n = 0usize;
        let mut run_x = 0u16;
        let mut run_y = 0u16;
        let mut active = false;

        for Pixel(Point { x, y }, colour) in pixels {
            if x < 0 || y < 0 || x >= PANEL_W as i32 || y >= PANEL_H as i32 {
                continue;
            }
            let (x, y) = (x as u16, y as u16);
            let value = colour.into_storage();
            if active && y == run_y && x == run_x + n as u16 && n < RUN {
                run[n] = value;
                n += 1;
                continue;
            }
            if active && n > 0 {
                self.blit_run(run_x, run_y, &run[..n]);
            }
            run[0] = value;
            run_x = x;
            run_y = y;
            n = 1;
            active = true;
        }
        if active && n > 0 {
            self.blit_run(run_x, run_y, &run[..n]);
        }
        Ok(())
    }

    fn fill_solid(&mut self, area: &EgRect, colour: Self::Color) -> Result<(), Self::Error> {
        self.fill_pixels(area, colour.into_storage());
        Ok(())
    }

    /// A filled shape whose pixel colours arrive in row-major order over `area` — which is
    /// how `embedded-graphics` draws a filled circle or rounded rectangle: the area is the
    /// shape's bounding box and each colour belongs to the next point of it, some of which
    /// (the corners) are dropped from the iterator entirely.
    ///
    /// This must open its own window. The earlier version streamed the colours straight at
    /// the panel, relying on whatever window the previous draw had left open: correct only
    /// by accident, and the reason the `embedded-graphics` UI came up scrambled on
    /// 2026-12-14 while the plain `fill`-based UI did not.
    fn fill_contiguous<I>(&mut self, area: &EgRect, colours: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Self::Color>,
    {
        let w = area.size.width as i64;
        let h = area.size.height as i64;
        if w == 0 || h == 0 {
            return Ok(());
        }

        // Clip to the panel, in `i64` so a UI element placed off the left/top edge cannot
        // wrap into a huge `u16`.
        let (ax, ay) = (i64::from(area.top_left.x), i64::from(area.top_left.y));
        let x0 = ax.max(0);
        let y0 = ay.max(0);
        let x1 = (ax + w).min(i64::from(PANEL_W));
        let y1 = (ay + h).min(i64::from(PANEL_H));
        if x1 <= x0 || y1 <= y0 {
            return Ok(()); // entirely off panel
        }
        let on_panel = x0 == ax && y0 == ay && x1 == ax + w && y1 == ay + h;

        self.cs.set_low();
        self.set_window(Rect::new(
            x0 as u16,
            y0 as u16,
            (x1 - x0) as u16,
            (y1 - y0) as u16,
        ));

        let mut buf = [0u8; CHUNK_PX * 2];
        let mut used = 0usize;
        let mut src = colours.into_iter();
        for row in 0..h {
            let y = ay + row;
            for col in 0..w {
                // Consume unconditionally: the colour stream is positional, so skipping an
                // off-panel pixel must not shift the rest of the area.
                let Some(colour) = src.next() else {
                    break;
                };
                let x = ax + col;
                if !on_panel && (y < y0 || y >= y1 || x < x0 || x >= x1) {
                    continue;
                }
                let [hi, lo] = colour.into_storage().to_be_bytes();
                buf[used] = hi;
                buf[used + 1] = lo;
                used += 2;
                if used == buf.len() {
                    self.data(&buf);
                    used = 0;
                }
            }
        }
        if used > 0 {
            self.data(&buf[..used]);
        }
        Ok(())
    }
}

impl Display<'_> {
    /// Stream one horizontal run at `(x, y)`.
    fn blit_run(&mut self, x: u16, y: u16, pixels: &[u16]) {
        if pixels.is_empty() {
            return;
        }
        let w = core::cmp::min(pixels.len() as u16, PANEL_W - x.min(PANEL_W - 1));
        self.cs.set_low();
        self.set_window(Rect::new(x, y, w, 1));
        let mut buf = [0u8; CHUNK_PX * 2];
        let mut used = 0usize;
        for &px in pixels.iter().take(w as usize) {
            let [hi, lo] = px.to_be_bytes();
            buf[used] = hi;
            buf[used + 1] = lo;
            used += 2;
            if used == buf.len() {
                self.data(&buf);
                used = 0;
            }
        }
        if used > 0 {
            self.data(&buf[..used]);
        }
    }

    /// Fill an `embedded-graphics` rectangle, clipped to the panel.
    fn fill_pixels(&mut self, area: &EgRect, colour: u16) {
        let x = area.top_left.x.clamp(0, PANEL_W as i32 - 1) as u16;
        let y = area.top_left.y.clamp(0, PANEL_H as i32 - 1) as u16;
        let w = area.size.width.min(u32::from(PANEL_W - x)) as u16;
        let h = area.size.height.min(u32::from(PANEL_H - y)) as u16;
        if w == 0 || h == 0 {
            return;
        }
        self.fill(Rect::new(x, y, w, h), colour);
    }
}
