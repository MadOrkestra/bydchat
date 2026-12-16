//! Board support for the **classic ESP32 CYD** on the desk (the board).
//!
//! Everything hardware-independent — [`geom`], [`font`], [`touch`] and [`store`] — is
//! compiled and tested on the host; the esp-hal drivers sit behind the `hardware` feature.
//!
//! The pin numbers are not typed here — esp-hal wants its own peripheral singletons —
//! but [`pins`] holds them as constants so the code and
//! `docs/bringup-log.md` §4b cannot drift apart silently.

#![no_std]

pub mod font;
pub mod geom;
pub mod msglog;
pub mod pins;
pub mod sd_flash;
pub mod store;
pub mod touch;

#[cfg(feature = "hardware")]
pub mod display;
#[cfg(feature = "hardware")]
pub mod xpt2046;

/// Panel geometry, measured on hardware (probe fill covers the whole panel).
pub const PANEL_W: u16 = 240;
pub const PANEL_H: u16 = 320;
