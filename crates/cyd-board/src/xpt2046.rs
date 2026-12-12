//! XPT2046 driver: the resistive touch controller on its own SPI bus.
//!
//! Wiring is the confirmed one (`docs/bringup-log.md` §4b): SPI3, SCLK 25, MOSI 32,
//! MISO 39, CS 33, PENIRQ 36. The maths — rail rejection, median, calibration — lives in
//! [`crate::touch`] and is host-tested; this file only clocks the chip.
//!
//! Two details are not optional:
//!
//! * **The first conversion after CS goes low is invalid.** The chip samples while the
//!   command byte is still shifting, so its result is a partial conversion. Read once and
//!   throw it away.
//! * **A single reading is not a position.** Untouched or mid-conversion samples land on
//!   the rails; the probe measured exactly that. Take [`crate::touch::SAMPLES`] and keep
//!   the median.

use esp_hal::Blocking;
use esp_hal::gpio::{Input, Output};
use esp_hal::spi::master::Spi;

use crate::PANEL_H;
use crate::PANEL_W;
use crate::touch::{Calibration, Raw, SAMPLES, median};

/// 12-bit single-ended, power-down between conversions — the usual XPT2046 read of the
/// X channel.
pub const CMD_X: u8 = 0xD0;
/// Same for Y.
pub const CMD_Y: u8 = 0x90;

pub struct Touch<'d> {
    spi: Spi<'d, Blocking>,
    cs: Output<'d>,
    irq: Input<'d>,
}

impl<'d> Touch<'d> {
    /// Take the bus, the chip select and the PENIRQ input. The caller builds the SPI
    /// peripheral, because pin types are chip-specific.
    pub fn new(spi: Spi<'d, Blocking>, cs: Output<'d>, irq: Input<'d>) -> Self {
        Self { spi, cs, irq }
    }

    /// PENIRQ is open-drain active low, so this is the cheap "is anything there" poll.
    pub fn pressed(&self) -> bool {
        self.irq.is_low()
    }

    /// One conversion. The first sample after CS asserts is discarded by the caller.
    fn convert(&mut self, cmd: u8) -> u16 {
        let mut buf = [cmd, 0x00, 0x00];
        self.cs.set_low();
        let _ = self.spi.transfer(&mut buf);
        self.cs.set_high();
        (((buf[1] as u16) << 8 | buf[2] as u16) >> 3) & 0x0FFF
    }

    fn axis(&mut self, cmd: u8) -> Option<u16> {
        // Throw the first conversion away, then keep SAMPLES medians of the rest.
        let _ = self.convert(cmd);
        let mut samples = [0u16; SAMPLES];
        for slot in samples.iter_mut() {
            *slot = self.convert(cmd);
        }
        median(&samples)
    }

    /// Untransformed reading, `None` if every sample was implausible.
    pub fn read_raw(&mut self) -> Option<Raw> {
        let x = self.axis(CMD_X)?;
        let y = self.axis(CMD_Y)?;
        Some(Raw::new(x, y))
    }

    /// Panel coordinate for the current touch, or `None` when nothing is pressed or the
    /// reading cannot be trusted.
    pub fn read_panel(&mut self, cal: &Calibration) -> Option<(u16, u16)> {
        if !self.pressed() {
            return None;
        }
        let raw = self.read_raw()?;
        cal.map(raw, PANEL_W, PANEL_H)
    }
}
