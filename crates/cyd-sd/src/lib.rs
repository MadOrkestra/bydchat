//! SD-card storage for the classic-ESP32 CYD.
//!
//! The slot is wired to CS 5 / CLK 18 / MOSI 23 / MISO 19 (bringup-log §4b, verified by
//! `probe21` 2026-12-16), and both general-purpose SPI controllers of the classic ESP32
//! are already taken (SPI2 display, SPI3 touch), so the card is reached over a
//! bit-banged SPI (`spi.rs`, behind the `hardware` feature).
//!
//! ## The decision this crate implements (issue #139)
//!
//! **Raw 512-byte blocks, not a filesystem.** The node's own stores (message history,
//! the future courier queue) are machine-written, and the repo already has a host-tested
//! append-only CRC'd record log over a byte-addressed flash trait
//! (`cyd_board::store`); a block device maps onto that trait and the whole proven format
//! carries over unchanged (`cyd_board::sd_flash` holds the adapter). `embedded-sdmmc`
//! FAT is deliberately *not* wired here: it would be for files a human reads on a PC
//! (log export), which is a later, separate layer — and it must not gate the stores.
//!
//! ## The bench lessons baked into the core (bringup-log §6zz-3)
//!
//! 1. **CS stays low through the whole write-busy phase, plus 8 trailing clocks with CS
//!    low** before the card is released. Deselecting between the response token and the
//!    busy wait dead-ended the next command on both bench cards.
//! 2. **Timeouts are byte counts, not wall time** — the bit-banged bus is only honest at
//!    the identification clock (~300-500 kbit/s), so the core's bounds are expressed in
//!    transferred bytes (deterministic, host-testable) and sized generously against what
//!    the bench observed.
//! 3. **Every failure path drains the busy line and deselects cleanly.** A card left
//!    mid-write by a board reset wedges until a real power cycle (espflash resets the
//!    ESP32, never the card's 3.3 V rail).
//!
//! Nothing read from the card is trusted: every response is shape-checked, every length
//! is bounded, and no card byte ever panics (`AGENTS.md` §4). No secrets and no
//! decrypted plaintext ever reach the card: it is removable media, hence public
//! (`docs/research/10-sd-card.md` §6).

#![no_std]
#![forbid(unsafe_code)]

pub mod sd;

#[cfg(feature = "hardware")]
pub mod spi;

#[cfg(feature = "mock")]
pub mod mock;
