//! Mesh behaviour that sits above the wire format and below the radio.
//!
//! `bitchat-proto` answers "what bytes are these". This crate answers the questions a node
//! asks about them: have I seen this already, can I put these fragments back together, who
//! is this peer, and should I relay it. It is `#![no_std]` and allocator-free on purpose —
//! the board has 520 KB of SRAM, of which roughly 320 KB is usable DRAM after the radio
//! and the firmware take theirs, and it has no PSRAM, so every store here has a fixed
//! capacity that the caller can reason about.
//!
//! Sources for the numbers, so they can be re-checked rather than trusted:
//!
//! * dedup key `"<sender hex>-<timestamp>-<type>-<SHA256(payload)[0:4]>"`, LRU 1 000
//!   entries, 300 s window (`docs/research/03` §3.5);
//! * fragment reassembly bounds 128 concurrent, 30 s, 1 MiB (same section);
//! * TTL is excluded from signatures precisely so relays can decrement it (§3.4), which is
//!   why [`dedup`] keys on sender/timestamp/type/payload and not on the whole frame.

#![no_std]

pub mod dedup;
pub mod node;
pub mod peer;
pub mod reassembly;

#[cfg(test)]
extern crate std;
