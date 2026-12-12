//! The **confirmed** pin map — see `docs/bringup-log.md` §4b for the observation
//! behind every row. Nothing here may be changed without a new measurement.
//!
//! These live as constants because esp-hal hands out typed peripheral singletons
//! (`peripherals.GPIO14`); the constants document which field the firmware must pick,
//! and give the tests and the log a single place to agree on.

// --- display: SPI (HSPI / SPI2) ----------------------------------------------
pub const LCD_SCLK: u8 = 14;
pub const LCD_MOSI: u8 = 13;
pub const LCD_CS: u8 = 15;
pub const LCD_DC: u8 = 2;
/// Backlight, active high. **Inferred**, not yet observed pin-by-pin: the panel
/// lights when driven and goes dark when released (bringup-log §2).
pub const LCD_BL: u8 = 21;

// --- touch: XPT2046 on its own SPI (VSPI / SPI3) ------------------------------
pub const TOUCH_SCLK: u8 = 25;
pub const TOUCH_MOSI: u8 = 32;
pub const TOUCH_MISO: u8 = 39;
pub const TOUCH_CS: u8 = 33;
/// PENIRQ, active low, needs a pull-up.
pub const TOUCH_IRQ: u8 = 36;

// --- misc --------------------------------------------------------------------
/// One discrete LED (colour not recorded); the P0 heartbeat proved it.
pub const LED: u8 = 4;
