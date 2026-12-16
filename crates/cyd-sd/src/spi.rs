//! The bit-banged SPI bus for the SD slot (behind the `hardware` feature).
//!
//! The slot is wired to CS 5 / CLK 18 / MOSI 23 / MISO 19 (bringup-log §4b) and both
//! SPI controllers are taken (SPI2 display, SPI3 touch), so the card gets GPIOs and a
//! software clock. The bench (bringup-log §6zz-3) measured the bus as honest only at
//! the identification clock: [`HALF_BIT_SPINS`] pads every half-bit with spin iterations
//! so the effective rate lands around 300-500 kbit/s at 240 MHz — far inside what a
//! message log needs, and where the card's answers came back unshifted. Do not lower
//! this without a scope: 8 spins per half-bit (~5-10 MHz effective) produced bit-shifted
//! responses and dead 512-byte reads on both bench cards while CID/CSD at this speed
//! always worked.

use crate::sd::{CsPin, SpiByte};
use esp_hal::gpio::{Input, Output};

/// Spin iterations per half-bit. Bench-picked: 0 or 8 produced shifted responses and
/// dead reads; 80 is where every phase passed on both boards (2026-12-16).
pub const HALF_BIT_SPINS: u32 = 80;

fn spin(count: u32) {
    for _ in 0..count {
        core::hint::spin_loop();
    }
}

/// The three bus lines (SCK, MOSI, MISO). CS is separate: the card protocol toggles it
/// per command, the bus does not.
pub struct BitBangSpi<'d> {
    sck: Output<'d>,
    mosi: Output<'d>,
    miso: Input<'d>,
}

impl<'d> BitBangSpi<'d> {
    /// `sck`/`mosi` should start low (SPI mode 0 idle), `miso` pulled up — an idle card
    /// tri-states MISO and the pull-up is what keeps the reads 0xFF rather than noise.
    pub fn new(sck: Output<'d>, mosi: Output<'d>, miso: Input<'d>) -> Self {
        Self { sck, mosi, miso }
    }
}

impl SpiByte for BitBangSpi<'_> {
    fn xfer(&mut self, out: u8) -> u8 {
        let mut rx = 0u8;
        for bit in (0..8).rev() {
            if (out >> bit) & 1 == 1 {
                self.mosi.set_high();
            } else {
                self.mosi.set_low();
            }
            spin(HALF_BIT_SPINS);
            self.sck.set_high();
            rx = (rx << 1) | (self.miso.is_high() as u8);
            spin(HALF_BIT_SPINS);
            self.sck.set_low();
        }
        rx
    }
}

/// CS as the [`CsPin`] the core wants (GPIO 5 on this board).
pub struct CsOut<'d>(Output<'d>);

impl<'d> CsOut<'d> {
    /// Start deselected (high) so the card ignores the bus until first addressed.
    pub fn new(mut cs: Output<'d>) -> Self {
        cs.set_high();
        Self(cs)
    }
}

impl CsPin for CsOut<'_> {
    fn select(&mut self) {
        self.0.set_low();
    }

    fn deselect(&mut self) {
        self.0.set_high();
    }
}
