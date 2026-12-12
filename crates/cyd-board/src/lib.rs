//! Board support for the **classic ESP32 CYD** on the desk (board C).
//!
//! Everything hardware-independent lives in [`geom`] and [`font`] and is tested on
//! the host; the esp-hal driver sits behind the `hardware` feature.
//!
//! The pin numbers are not typed here — esp-hal wants its own peripheral singletons —
//! but [`pins`] holds them as constants so the code and
//! `docs/bringup-log.md` §4b cannot drift apart silently.

#![no_std]

pub mod font;
pub mod geom;
pub mod pins;

#[cfg(feature = "hardware")]
pub mod display;

/// Panel geometry, measured on hardware (probe fill covers the whole panel).
pub const PANEL_W: u16 = 240;
pub const PANEL_H: u16 = 320;
