//! Phase P5: the first firmware that is a **bitchat peer** instead of a BLE demo.
//!
//! `p3` (logs/flash-p3-run1-2026-12-13.log, docs/bringup-log.md §6b) answered the radio
//! question: this classic ESP32 boots `esp-radio` 1.0.0-rc.0 BTDM, runs `esp-rtos`, drives
//! `trouble-host` 0.8, advertises bitchat's service UUID, scans while it advertises, and
//! accepted the stock bitchat app as a **peripheral** link at **ATT MTU 251**.
//! `crates/bitchat-node` (host-tested, `docs/STATUS.md` §2) turns bytes into a
//! conversation. This binary is the wire between the two, and nothing else: it invents no
//! frame, no rule and no policy.
//!
//! What it does, in order:
//!   1. brings the radio and the host stack up in `p3`'s order (allocator → scheduler →
//!      controller → HCI → `trouble_host::new`), unchanged, because that order is proven on
//!      this board;
//!   2. publishes bitchat's real GATT shape (`f47b5e2d-4a9e-4c5a-9b3f-8e1d2c3a4b5c` with
//!      characteristic `a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d`, research/03 §2.1) with a
//!      **512-byte** value instead of `p3`'s 32, and advertises/scans for the same UUID;
//!   3. owns one `bitchat_node::Node` — identity, mesh tables, Noise sessions — shared by
//!      both roles, and feeds it exactly one bitchat frame per write (peripheral link) and
//!      per notification (central link);
//!   4. sends our signed announce as soon as a link can carry it, acts on every `Event`, and
//!      logs every action as one `P5 ` line so a run can be grepped out of `espflash
//!      monitor`.
//!
//! # Why the characteristic is 512 bytes
//!
//! `p3` served a 32-byte value and the phone wrote **168-byte** values into it anyway — the
//! value was smaller than one announce. Upstream's planning constant is `bleMaxMTU = 512`
//! (research/03 §8): a 512-byte ATT MTU gives a 509-byte value, which is the largest frame
//! one ATT write can carry, so 512 is the size that cannot be too small for a real peer's
//! packet. The *written* length is still whatever each link negotiated — 251 on the link `p3`
//! measured, i.e. 248 value bytes — which is why fragmentation below exists at all.
//!
//! # One frame per write, and fragmentation
//!
//! Inbound: research/03 §7 point 4 says one frame per write is the common case and a real
//! peer may split a frame across writes; `p3`'s log shows the phone sending whole frames
//! (168, then 104–108 bytes), so this transport treats one write as exactly one frame and
//! says so out loud when a write arrives with a non-zero offset instead of pretending to
//! reassemble a byte stream. Reassembly of *fragments* is the node's job, not the transport's:
//! `bitchat_node::Node::on_frame` rebuilds the frame inside `frame` (which is why the write's
//! length travels beside the buffer rather than as a slice) and puts it through the same path
//! a whole frame takes, so a fragmented announce is tabled and a fragmented private message is
//! decrypted here exactly as an unfragmented one would be. One limit is this binary's, not the
//! crate's: a rebuilt frame has to fit `FRAME_BUF` and `OUT_BUF`, and a set that would exceed
//! them arrives as `Event::Unusable` instead of being truncated.
//!
//! Outbound: a frame longer than one write is split with `bitchat_proto::fragment` at
//! `limit − 43` per chunk (research/03 §7 point 10 — the value that makes a fragment's own
//! frame fit: 22-byte v1 header + 13-byte fragment header + chunk). A relayed frame takes the
//! same path: `Event::Relay` carries the length the node wants forwarded, which is the rebuilt
//! length when the frame arrived as fragments.
//!
//! # Known gaps, recorded rather than papered over
//!
//! * **Nothing is relayed, for two independent reasons.** With one board and one phone there is
//!   never a second link to forward to (`docs/STATUS.md` §3), so `Action::Relay` only ever
//!   reaches the "no second link" log line; and `bitchat-node` reports an announce or a public
//!   message that is for us as `Peer`/`Public` without a relay instruction, so those are not
//!   flooded even when a link exists. `Event::Relay` is raised for a frame addressed to somebody
//!   else, which is what a fragmented set now reaches too.
//! * **Identity is compiled in.** `NOISE_STATIC` and `SIGNING_SEED` are constants, so every
//!   flash of this binary is the same peer and the secret is in the image. NVS
//!   (`docs/STATUS.md` §4 decision 2) is the next step. The generation and the nickname can be
//!   overridden per build (`BITCHAT_IDENTITY_GEN`, `BITCHAT_NICKNAME`) because two boards on one
//!   bench must not share a peer ID — see [`IDENTITY_GEN`].
//! * **The announce timestamp is boot-relative milliseconds.** There is no RTC and no SNTP
//!   yet, so a stock peer's `±120 s` freshness window (research/03 §7 point 9) will likely
//!   discard our frames. Nothing here fakes a clock.
//! * **Two links are untestable here** (one board, one phone — `docs/STATUS.md` §3). The
//!   relay path exists and logs, but in practice only ever prints "no second link".
//! * BLE behaviour on the board is **unverified** for this binary: it builds and passes
//!   clippy in the sandbox, and nothing here has been flashed.
//!
//! Build (`p3-ble` is a default feature and `bitchat-node` a plain dependency, see
//! `firmware/Cargo.toml` — no extra flags):
//!
//! ```text
//! cargo +esp build --release --locked --bin p5
//! ```
//!
//! Flash it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/p5 ./flash-host.sh

#![no_std]
#![no_main]

extern crate alloc;

use bitchat_node::{Clock, Event, Identity, Node};
use bitchat_proto::{fragment, frame, inner, private_message, signing};
use bt_hci::param::FilterDuplicates;
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_time::{Duration, Instant, Timer};
use esp_alloc as _;
use esp_hal::clock::{ClockConfig, CpuClock, ll::BleLpClkConfig};
use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_hal::uart::{Config as UartConfig, Uart, UartRx};
use esp_radio::ble::controller::BleConnector;
use esp_sync::NonReentrantMutex;
use trouble_host::prelude::*;

esp_bootloader_esp_idf::esp_app_desc!();

// ---------------------------------------------------------------------------
// bitchat's real GATT identifiers (upstream `BLE/BLEService.swift`, mainnet; research/03
// §2.1). Unchanged from `p3` on purpose: these two UUIDs are the whole of bitchat's
// discoverability contract, and a vendor look-alike would make the phone ignore us.
// ---------------------------------------------------------------------------

/// Service UUID as a string, for the `#[gatt_service]` attribute.
const SERVICE_UUID_STR: &str = "f47b5e2d-4a9e-4c5a-9b3f-8e1d2c3a4b5c";

/// The same UUID in BLE air order (little endian: the byte order the advertisement and the
/// ATT tables use on the wire). Derived by hand from `F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C`.
const SERVICE_UUID_LE: [u8; 16] = [
    0x5c, 0x4b, 0x3a, 0x2c, 0x1d, 0x8e, 0x3f, 0x9b, 0x5a, 0x4c, 0x9e, 0x4a, 0x2d, 0x5e, 0x7b, 0xf4,
];

/// Characteristic UUID as a string, for the `#[characteristic]` attribute and the logs.
const CHAR_UUID_STR: &str = "a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d";

/// The same characteristic UUID in air order, for the central role's GATT discovery.
const CHAR_UUID_LE: [u8; 16] = [
    0x5d, 0x4c, 0x3b, 0x2a, 0x1f, 0x0e, 0x9d, 0x8c, 0x5b, 0x4a, 0xf6, 0xe5, 0xd4, 0xc3, 0xb2, 0xa1,
];

/// Size of the characteristic's value.
///
/// Upstream plans around `bleMaxMTU = 512` (research/03 §8), and a 512-byte ATT MTU gives a
/// 509-byte value — the biggest frame one ATT write can carry. `p3`'s 32-byte value was
/// smaller than a single announce (the phone wrote 168 bytes into it regardless), so
/// anything less than this is a value the peer cannot fill.
const GATT_VALUE_LEN: usize = 512;

// ---------------------------------------------------------------------------
// Sizing. Copied from `p3`, where each value has a reason; the new ones are the frame
// buffers and the fragment staging.
// ---------------------------------------------------------------------------

/// Links: one accepted, one initiated — the same number `p3` runs with.
const CONNECTIONS_MAX: usize = 2;
/// L2CAP channels: ATT + signal per connection.
const L2CAP_CHANNELS_MAX: usize = 4;
/// HCI command slots in flight. Four for the same reason as `p3`: two roles issue commands
/// concurrently (scan-enable from the central task, adv-enable from the peripheral task) and
/// one slot would serialise them.
const HCI_SLOTS: usize = 4;
/// Heap in internal DRAM. `heap_allocator!` backs this with an array in `.bss` — no PSRAM on
/// this board.
///
/// 36 KiB rather than `p3`'s 72 KiB, and the reason is a measurement, not a preference:
/// `dram_seg` on the classic ESP32 is 128 KB (`esp-bootloader-esp-idf`'s `memory.x`:
/// `192K − RESERVE_DRAM`, the BT stack's reservation) and it has to hold `.data`, `.bss`
/// **and** the main stack — the stack is whatever is left over, so every KiB of heap is a KiB
/// the stack does not get. At 72 KiB and then 64 KiB this binary overflowed the region (by
/// 4,704 bytes, then past the linker's 8 KB minimum-stack assertion); at 48 KiB `.stack` was
/// 37,024 bytes and the eighth flash overran it while verifying a 168-byte announce on the
/// **peripheral** route — the first run where the phone connected to us instead of the other
/// way round, i.e. a deeper call tree (`docs/bringup-log.md` §6l). 36 KiB leaves `.stack`
/// 46,624 bytes, measured (`llvm-size -A`), against 37,024 at 48 KiB.
///
/// What `main`, both role tasks and every temporary in them share is this stack: `esp-rtos`
/// runs the embassy executor on it, so a function-local array is stack, not future. The
/// receive path's biggest temporary is now one `MAX_PREIMAGE_LEN` (2 KB) scratch on the signed
/// branches only, not 4 KB on every frame. `p3`'s run measured 14,752 of 73,728 bytes of heap
/// live (`logs/flash-p3-run1-2026-12-13.log`) and `p5`'s runs 14,752 of 49,152, so 36 KiB
/// still leaves ~22 KB unused. The status line prints live use: raise this against
/// `heap_used=` and the stack figures rather than by guess. NVS/identity persistence will
/// want heap too.
const HEAP_BYTES: usize = 36 * 1024;
/// Status line cadence (`p3`'s `STATUS_PERIOD`).
const STATUS_PERIOD: Duration = Duration::from_secs(10);

/// How often to repeat our announce while a link is up.
///
/// research/03 §7 point 7: upstream announces immediately, then every ~4 s while it hears
/// nobody and every 15–30 s while connected. One announce at link-up is not enough for two
/// reasons. A stock peer expires peers it has not heard from (`Node::expire_peers` exists
/// here for the same rule), so a single announce means we fade out of the phone's list. And
/// the announce built at link-up may carry our uptime as its timestamp, because no peer has
/// stamped a frame yet for `bitchat_node::Clock` to learn from — the first repeat is the one
/// the phone can place in its ±120 s window.
///
/// 30 s, at the slow end of that band, for a reason the tenth flash made expensive: every
/// announce we publish can make a stock app *mint a new handshake initiation* for us
/// (`BLEService+AnnounceAndRebind` initiates when it has no session and our announce advertises
/// the capability bits, which ours does), and the app's handshake rate limiter is 10/min per
/// peer and 30/min globally, shared between what it receives and what it initiates. At 10 s we
/// were spending that budget on ourselves: `answers message 1, ignores everything after` is
/// what exhaustion looks like from the wire (`docs/bringup-log.md` §6p).
const ANNOUNCE_PERIOD: Duration = Duration::from_secs(30);
/// Poll period: how often a role task re-reads the ATT MTU, retries a deferred announce and
/// drains the relay slot. Also `p3`'s value.
const POLL_PERIOD: Duration = Duration::from_millis(200);

/// One received frame. A peer's frame arrives as a single write (peripheral link) or a
/// single notification (central link); the largest either can be is the characteristic
/// value, hence 512 plus slack — the slack exists to *detect* an over-long write rather than
/// silently truncating it into a malformed frame.
///
/// The buffer is also where `Node::on_frame` puts a frame it reassembled from fragments
/// (`received` is the write's length, the rest is capacity), so it is sized for the largest
/// reassembled frame this link can be sent: a full-size private message is a 22-byte header +
/// 8 sender + 8 recipient + `MAX_INNER` (512) of ciphertext-and-tag = 550 bytes, and a rebuilt
/// frame longer than this is refused as `Event::Unusable` rather than truncated. That makes
/// this constant and [`OUT_BUF`] the same number on purpose: the node needs both buffers to
/// hold the frame before it can deliver it.
const FRAME_BUF: usize = OUT_BUF;

/// Node scratch, i.e. what `Node::on_frame` writes into: a Noise handshake reply (~120
/// bytes), a decrypted inner body, a delivered public payload, or the rebuilt frame itself.
/// `bitchat_node::node::MAX_INNER` is 512, and the node refuses to deliver a body that does
/// not fit, so 512 plus a frame header is the number that matters and the slack keeps a body
/// exactly 512 bytes long from being refused. See [`FRAME_BUF`] for why they match.
///
/// It is also where a **compressed** frame is expanded (`Node::inflate_frame` inflates into this
/// buffer and rebuilds the frame), so it has to hold the *expanded* payload, not the compressed
/// one: a stock peer compresses its fragments (`docs/bringup-log.md` §6f) at a 469-byte chunk,
/// which expands to 13 + 469 = 482 of fragment payload — and a whole compressed frame can expand
/// to `MAX_FRAME`. 1088 is that ceiling plus a header, and an expansion beyond it is refused as
/// `Event::Unusable` rather than truncated.
const OUT_BUF: usize = 1088;

/// Our signed announce is put together here before it is sent: a v1 header (22 bytes) +
/// announce TLVs (~83) + a 64-byte Ed25519 signature ≈ 169 bytes, which is exactly what the
/// phone's own announce measured in `p3`'s log.
const ANNOUNCE_BUF: usize = 320;

/// Fragments one outbound frame may take. At `limit − 43` per chunk (208 bytes when the ATT
/// MTU is 251) a 512-byte frame needs three; four is the staging limit, and a frame needing
/// more is refused with a log line rather than truncated.
const FRAGMENT_MAX: usize = 4;

/// Largest chunk this transport can be asked for, used to size the fragment staging.
///
/// Upstream produces 469-byte chunks at its `bleMaxMTU` of 512 (research/03 §8), but our ATT
/// MTU cannot exceed the packet pool's: `DefaultPacketPool::MTU` is 251 on this build
/// (`default-packet-pool-mtu-255` in `firmware/Cargo.toml`), the central role *requests*
/// `MTU − 4 = 247`, and the peripheral role *grants* at most 251 — which is exactly the MTU
/// `p3` measured. So the biggest legal chunk here is `251 − 43 = 208`, and staging four of
/// them costs 4 × (13 + 208) bytes instead of the 1.9 KB a 512-byte-MTU board would need.
/// Raising the pool MTU means raising this constant with it.
const FRAGMENT_MAX_CHUNK: usize = 208;

/// Largest one staged fragment can occupy: a directed v1 frame's envelope (30 bytes:
/// 14 header + 8 sender + 8 recipient) + the 13-byte fragment header + the chunk.
const FRAGMENT_STRIDE_MAX: usize = 30 + fragment::FRAGMENT_HEADER_LEN + FRAGMENT_MAX_CHUNK;

// ---------------------------------------------------------------------------
// Identity. DEVELOPMENT CONSTANTS — see the module docs.
// ---------------------------------------------------------------------------

/// X25519 static secret (Noise `s`).
///
/// **This is a development constant and it is in the binary.** Every flash of `p5` is the
/// same bitchat peer, and anyone holding the ELF can impersonate it. The next step is
/// persistence: generate both secrets from the TRNG on first boot, store them in NVS and
/// never log them (`docs/STATUS.md` §4 decision 2, and `crates/bitchat-node/src/identity.rs`
/// says the same). Until then a fixed seed is what makes a run repeatable — the peer ID the
/// log prints stays the same across flashes, which is what makes two runs comparable.
/// Identity generation: bump this to present a **different peer**.
///
/// The peer ID is `SHA-256(noise public)[0..8]`, so a different seed is a different peer as far
/// as a phone is concerned — and that matters, because a phone app persists Noise sessions,
/// spooled packets and pending messages keyed by peer ID. Nine flashes against one identity
/// left the app answering our XX message 1 and then hanging the link up, with four private
/// messages sitting undelivered in its queue: the app's own retry loop for those messages is
/// what keeps re-initiating XX, and any state it has cached for that peer ID is reused on every
/// attempt. A new generation is the one experiment that separates "the app has us in a bad
/// state" from "our framing is wrong" (`docs/bringup-log.md` §6m).
///
/// Case B (the app is fine, we are wrong) looks identical from here, so this is not a fix —
/// it is a discriminator. Generation 1 was `cyd`, generation 2 is `cyd2`.
///
/// **Two boards need two generations.** The seeds below are derived from this number, so two
/// boards flashed with the same value share one peer ID *and* one key pair — the mesh would
/// treat them as a single peer, and every session would be keyed to a node that is actually
/// somebody else. Override at build time for the bench:
///
/// ```text
/// BITCHAT_IDENTITY_GEN=3 BITCHAT_NICKNAME=c1 cargo +esp build --release --bin p5
/// BITCHAT_IDENTITY_GEN=4 BITCHAT_NICKNAME=c2 cargo +esp build --release --bin p5
/// ```
///
/// The defaults are the desk board's identity, so a plain build is unchanged.
///
/// **Keep it under 30 for this base.** The increment lands in the seed's last byte, and X25519
/// clamping clears exactly that byte's top bit (`k[31] &= 127; k[31] |= 64`), so generations
/// 0…29 (last byte `0x62`…`0x7F`) are distinct while generation 30 (`0x80`) clamps to a scalar
/// another generation already uses — a silent key collision, verified by an independent
/// computation of the peer IDs (2026-12-13).
const IDENTITY_GEN: u8 = match parse_env_u8(option_env!("BITCHAT_IDENTITY_GEN")) {
    Some(generation) => generation,
    None => 2,
};

/// Parse a build-time override (`BITCHAT_IDENTITY_GEN=3`), or `None` when it is absent or is
/// not a plain number — an unparseable value falls back to the default rather than silently
/// becoming generation 0, which would collide with an identity nothing else uses.
const fn parse_env_u8(value: Option<&str>) -> Option<u8> {
    let bytes = match value {
        Some(text) => text.as_bytes(),
        None => return None,
    };
    if bytes.is_empty() {
        return None;
    }
    let mut number: u16 = 0;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte < b'0' || byte > b'9' {
            return None;
        }
        number = number * 10 + (byte - b'0') as u16;
        if number > u8::MAX as u16 {
            return None;
        }
        at += 1;
    }
    Some(number as u8)
}

/// The seed for one generation: the same constant with the generation folded in.
const fn generation_seed(seed: [u8; 32], generation: u8) -> [u8; 32] {
    let mut seed = seed;
    seed[31] = seed[31].wrapping_add(generation);
    seed
}

const NOISE_STATIC: [u8; 32] = generation_seed(*b"p5/cyd-noise-static-dev-seed-32b", IDENTITY_GEN);

/// Ed25519 signing seed (the announce's signature key). Same warning as [`NOISE_STATIC`].
const SIGNING_SEED: [u8; 32] = generation_seed(*b"p5/cyd-ed25519-signing-seed-32b!", IDENTITY_GEN);

/// The nickname peers see in our announce (24 bytes maximum in `Identity`, truncated on a
/// character boundary if longer). Short on purpose: it travels in every announce and a phone
/// shows it in a list. Override with `BITCHAT_NICKNAME=c1` so two boards are told apart by eye
/// in the same peer list — the generation above separates them cryptographically, this is what
/// makes the separation readable.
const NICKNAME: &str = match option_env!("BITCHAT_NICKNAME") {
    Some(nickname) => nickname,
    None => "cyd2",
};

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// The HCI controller: esp-radio's `BleConnector` (BTDM on esp32) plus the bt-hci 0.10
/// `ExternalController` adapter that trouble-host drives.
type Hci = ExternalController<BleConnector<'static>, HCI_SLOTS>;
/// The host stack: central + peripheral + GATT server in ONE `Stack`, which is the point.
type BtStack<'a> = Stack<'a, Hci, DefaultPacketPool>;
/// The GATT client the central role needs to write into the peer's characteristic.
/// `MAX_SERVICES = 1`: bitchat has one service.
type Client<'a> = GattClient<'a, Hci, DefaultPacketPool, 1>;

// ---------------------------------------------------------------------------
// Shared state. Both role tasks and the status line write here; nothing is held across an
// `.await`, so `p3`'s non-reentrant mutex (the primitive esp-radio uses for its own HCI
// state) is enough and needs no async machinery.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Stats {
    /// Advertising reports the host handed us.
    adv_reports: u32,
    /// Reports that carried our 128-bit service UUID.
    adv_matches: u32,
    /// Link-role bookkeeping: is a link up in each role, and what MTU did it get.
    central_up: bool,
    central_mtu: u16,
    peripheral_up: bool,
    peripheral_mtu: u16,
    /// Connect attempts and their outcome.
    connects: u32,
    connect_failures: u32,
    disconnects: u32,
    /// Values written into our characteristic (frames from a peripheral peer).
    gatt_writes: u32,
    gatt_write_bytes: u32,
    /// HCI ACL packets the controller reported as sent.
    packets_completed: u32,
    /// Highest number of links seen up at once.
    peak_links: u8,
    /// Peers that already have a link, in either role. BLE allows one ACL per peer, so
    /// dialling an address that is already connected fails with "Connection Already
    /// Exists" — a property of the controller, not a dual-role failure (`p3`'s first run).
    linked: [Option<Address>; CONNECTIONS_MAX],
    /// Discovery reports ignored because that peer is already linked.
    linked_skips: u32,
    /// Address of the first matching advertiser, waiting for the central task.
    candidate: Option<Address>,
    /// Our own BLE address, so a report of ourselves is not mistaken for a peer.
    self_addr: Option<Address>,
    /// Frames handed to the node — one per write or notification.
    frames_in: u32,
    /// Values we handed to the host to send: one per notification or ATT write.
    frames_out: u32,
    /// Fragments we sent (a subset of `frames_out`).
    fragments_out: u32,
    /// Announces we built and sent.
    announces: u32,
    /// Relayed frames: parked for the other link, taken and sent, or dropped for want of a
    /// second link.
    relay_parked: u32,
    relay_forwarded: u32,
    relay_dropped: u32,
    /// Fragment identifier counter; see [`next_frag_id`].
    frag_id: u64,
}

impl Stats {
    const fn new() -> Self {
        Self {
            adv_reports: 0,
            adv_matches: 0,
            central_up: false,
            central_mtu: 0,
            peripheral_up: false,
            peripheral_mtu: 0,
            connects: 0,
            connect_failures: 0,
            disconnects: 0,
            gatt_writes: 0,
            gatt_write_bytes: 0,
            packets_completed: 0,
            peak_links: 0,
            linked: [None; CONNECTIONS_MAX],
            linked_skips: 0,
            candidate: None,
            self_addr: None,
            frames_in: 0,
            frames_out: 0,
            fragments_out: 0,
            announces: 0,
            relay_parked: 0,
            relay_forwarded: 0,
            relay_dropped: 0,
            frag_id: 0,
        }
    }

    const fn links(&self) -> u8 {
        self.central_up as u8 + self.peripheral_up as u8
    }

    const fn up(&self, role: LinkRole) -> bool {
        match role {
            LinkRole::Central => self.central_up,
            LinkRole::Peripheral => self.peripheral_up,
        }
    }
}

static STATS: NonReentrantMutex<Stats> = NonReentrantMutex::new(Stats::new());

fn stats<R>(f: impl FnOnce(&mut Stats) -> R) -> R {
    STATS.with(f)
}

/// The two BLE roles. Also the direction a frame is sent in, which is why the relay slot is
/// keyed on it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LinkRole {
    Central,
    Peripheral,
}

impl LinkRole {
    const fn as_str(self) -> &'static str {
        match self {
            LinkRole::Central => "central",
            LinkRole::Peripheral => "peripheral",
        }
    }

    /// The other role — i.e. where a frame that arrived on this one may be relayed to.
    const fn other(self) -> Self {
        match self {
            LinkRole::Central => LinkRole::Peripheral,
            LinkRole::Peripheral => LinkRole::Central,
        }
    }
}

/// Remember that this peer now has a link, so the scan side stops dialling it.
fn mark_linked(addr: Address) {
    stats(|s| {
        for slot in s.linked.iter_mut() {
            if *slot == Some(addr) {
                return;
            }
            if slot.is_none() {
                *slot = Some(addr);
                return;
            }
        }
    });
}

/// The peer's link is gone; it is diallable again.
fn unmark_linked(addr: Address) {
    stats(|s| {
        for slot in s.linked.iter_mut() {
            if *slot == Some(addr) {
                *slot = None;
            }
        }
    });
}

fn is_linked(addr: Address) -> bool {
    stats(|s| s.linked.contains(&Some(addr)))
}

/// Record a link going up/down and return the new link count.
fn set_link(role: LinkRole, up: bool, mtu: u16) -> u8 {
    stats(|s| {
        match role {
            LinkRole::Central => {
                s.central_up = up;
                s.central_mtu = if up { mtu } else { 0 };
            }
            LinkRole::Peripheral => {
                s.peripheral_up = up;
                s.peripheral_mtu = if up { mtu } else { 0 };
            }
        }
        let links = s.links();
        if up && links > s.peak_links {
            s.peak_links = links;
        }
        links
    })
}

fn set_mtu(role: LinkRole, mtu: u16) {
    stats(|s| match role {
        LinkRole::Central => s.central_mtu = mtu,
        LinkRole::Peripheral => s.peripheral_mtu = mtu,
    });
}

/// How many links are currently up (0, 1 or 2).
fn links_up() -> u8 {
    stats(|s| s.links())
}

/// Snapshot of the counters the status line needs, taken in one lock so the line is
/// consistent and the UART write does not happen while the lock is held.
struct Snapshot {
    links: u8,
    peak_links: u8,
    central_up: bool,
    central_mtu: u16,
    peripheral_up: bool,
    peripheral_mtu: u16,
    adv_reports: u32,
    adv_matches: u32,
    linked_skips: u32,
    connects: u32,
    connect_failures: u32,
    disconnects: u32,
    gatt_writes: u32,
    gatt_write_bytes: u32,
    packets_completed: u32,
    frames_in: u32,
    frames_out: u32,
    fragments_out: u32,
    announces: u32,
    relay_parked: u32,
    relay_forwarded: u32,
    relay_dropped: u32,
}

fn snapshot() -> Snapshot {
    stats(|s| Snapshot {
        links: s.links(),
        peak_links: s.peak_links,
        central_up: s.central_up,
        central_mtu: s.central_mtu,
        peripheral_up: s.peripheral_up,
        peripheral_mtu: s.peripheral_mtu,
        adv_reports: s.adv_reports,
        adv_matches: s.adv_matches,
        linked_skips: s.linked_skips,
        connects: s.connects,
        connect_failures: s.connect_failures,
        disconnects: s.disconnects,
        gatt_writes: s.gatt_writes,
        gatt_write_bytes: s.gatt_write_bytes,
        packets_completed: s.packets_completed,
        frames_in: s.frames_in,
        frames_out: s.frames_out,
        fragments_out: s.fragments_out,
        announces: s.announces,
        relay_parked: s.relay_parked,
        relay_forwarded: s.relay_forwarded,
        relay_dropped: s.relay_dropped,
    })
}

// ---------------------------------------------------------------------------
// The relay slot: one frame the mesh asked us to forward, waiting for the *other* role's
// task to pick it up.
//
// The two roles are separate futures with no channel between them, and adding one would
// mean another dependency for a path this desk cannot even test (two links need two peers,
// `docs/STATUS.md` §3). So the frame parks here — sized for the largest frame a write can
// carry — and the other task drains it on its [`POLL_PERIOD`] tick. One slot is enough:
// nothing is forwarded until it has been sent, and the mesh decremented the TTL before
// parking, exactly as it does for a frame we do not relay ourselves.
// ---------------------------------------------------------------------------

struct RelaySlot {
    /// Role that should send what is in `bytes`, or `None` when the slot is empty.
    for_role: Option<LinkRole>,
    len: usize,
    bytes: [u8; FRAME_BUF],
}

impl RelaySlot {
    const fn new() -> Self {
        Self {
            for_role: None,
            len: 0,
            bytes: [0u8; FRAME_BUF],
        }
    }
}

static RELAY: NonReentrantMutex<RelaySlot> = NonReentrantMutex::new(RelaySlot::new());

/// Park `bytes` for `for_role`, replacing anything already there.
fn relay_park(for_role: LinkRole, bytes: &[u8]) {
    let len = core::cmp::min(bytes.len(), FRAME_BUF);
    stats(|s| s.relay_parked += 1);
    RELAY.with(|slot| {
        slot.bytes[..len].copy_from_slice(&bytes[..len]);
        slot.len = len;
        slot.for_role = Some(for_role);
    });
}

/// Take the parked frame if it is addressed to `role`, copying it into `out`.
fn relay_take(role: LinkRole, out: &mut [u8]) -> Option<usize> {
    RELAY.with(|slot| {
        if slot.for_role != Some(role) {
            return None;
        }
        let len = core::cmp::min(slot.len, out.len());
        out[..len].copy_from_slice(&slot.bytes[..len]);
        slot.for_role = None;
        slot.len = 0;
        Some(len)
    })
}

// ---------------------------------------------------------------------------
// The node. One per firmware, shared by both roles: a frame from the peripheral link and a
// frame from the central link have to go through the same peer table and the same Noise
// sessions, or the same phone would appear as two peers and no session would ever match.
//
// `Node::new` is not a `const fn` (it derives two public keys), so it cannot sit in a
// `const`-initialised static; it lives in an `Option` that `main` fills before either role
// task is started. Access is by closure because `on_frame` needs `&mut self`, and nothing
// here may hold the lock across an `.await` — no accessor is `async`, by construction.
// ---------------------------------------------------------------------------

static NODE: NonReentrantMutex<Option<Node>> = NonReentrantMutex::new(None);

/// Build the node from the development constants. Called once, from `main`, before the role
/// tasks exist.
fn node_init() {
    let identity = Identity::new(NOISE_STATIC, &SIGNING_SEED, NICKNAME);
    NODE.with(|slot| *slot = Some(Node::new(identity)));
}

/// Run `f` against the node, or `None` if it was never initialised (only possible if `main`
/// failed before [`node_init`], which is why the call sites log rather than assume).
fn node<R>(f: impl FnOnce(&mut Node) -> R) -> Option<R> {
    NODE.with(|slot| slot.as_mut().map(f))
}

// ---------------------------------------------------------------------------
// Logging. Every line starts with `P5 ` so a run can be grepped out of an `espflash
// monitor` session — the same convention as `p3`'s `P3 `.
// ---------------------------------------------------------------------------

macro_rules! p5 {
    ($($arg:tt)*) => {
        esp_println::println!("P5 {}", format_args!($($arg)*))
    };
}

/// Longest body text printed on one line. Enough for a chat message, short enough that one
/// peer cannot bury the log in a single line.
const TEXT_LOG: usize = 96;

/// `requestSync` — link-local, unimplemented in the node, answered here (`research/03` §3.2).
const TYPE_REQUEST_SYNC: u8 = 0x21;
/// `noiseEncrypted`: an encrypted frame we cannot open is the trigger for a fresh XX above.
const TYPE_NOISE_ENCRYPTED: u8 = 0x11;

/// Payload bytes printed when the node refuses a frame. Sixteen is enough to recognise a type
/// by its first field and short enough that a stream of them stays readable.
const IGNORED_HEAD: usize = 16;

/// Copy at most `out.len()` bytes of `bytes`, replacing everything outside printable ASCII
/// with a dot, and return the length copied.
///
/// Why: a log line is only greppable if one event is one line. A body containing a newline
/// (or an escape sequence) would otherwise forge a second `P5 ` line, and a copy cut in the
/// middle of a multi-byte character would make `from_utf8` fail. So the copy is ASCII-only by
/// construction, non-ASCII text (accents, emoji) shows up as dots, and the length printed
/// next to it is the real length — nothing is hidden.
fn sanitise(bytes: &[u8], out: &mut [u8]) -> usize {
    let len = core::cmp::min(bytes.len(), out.len());
    for (dst, src) in out[..len].iter_mut().zip(bytes) {
        *dst = if (0x20..=0x7e).contains(src) {
            *src
        } else {
            b'.'
        };
    }
    len
}

/// A sanitised buffer as text. [`sanitise`] only stores printable ASCII, so this cannot fail;
/// `unwrap_or` keeps the path infallible without a panic.
fn ascii(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap_or("")
}

/// `yes`/`no`, so a state is one word to grep rather than a bool's spelling.
const fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

// ---------------------------------------------------------------------------
// The clock. This board has no RTC, so every frame we send would carry our uptime as
// "milliseconds since the epoch" and a stock peer drops stamps more than 120 s from its own
// time (research/03 §7 point 9). Any received frame carries the sender's stamp, so the first
// announce the phone sends is enough to place ours inside that window; `bitchat_node::Clock`
// holds the offset and its module docs carry the argument.
//
// It sits next to the node because both roles need it and it must not be per-link: the phone
// appears as one peer whichever role connected, so it has to carry one offset.
// ---------------------------------------------------------------------------

static CLOCK: NonReentrantMutex<Clock> = NonReentrantMutex::new(Clock::new());

/// When we last opened a Noise handshake (boot ms), so a peer that announces every few seconds
/// does not get one every time. See the `Event::Peer` handler.
static HANDSHAKE_RETRY: NonReentrantMutex<Option<u64>> = NonReentrantMutex::new(None);

/// Sequence number for the message ids of our auto-replies, so each reply is its own message.
static REPLY_SEQ: NonReentrantMutex<u32> = NonReentrantMutex::new(0);

/// Encrypted frames that arrived while no usable session existed (fresh boot, or the peer
/// re-handshaking mid-link), parked so that the session which comes up a moment later can
/// still open them. The stock app covers this gap by re-sending stored packets; this board
/// covers it itself, so a queued message is answered even when the peer's resend lands inside
/// the no-session window (`docs/bringup-log.md` §6z continued — the "tester offline" case).
/// Bounded and static: [`STASH_SLOTS`] × [`STASH_FRAME`], deduplicated by the 0x11 nonce so a
/// resend flood parks each distinct frame once.
const STASH_SLOTS: usize = 4;
const STASH_FRAME: usize = 512;

/// Heap-allocated, not a static: `.bss` and the main stack share one DRAM region on this
/// board, and the 2 KiB a static stash would add was enough to push the node-sized temporary
/// in `main` past the stack guard (the "write to the stack guard value on ProCpu" crash after
/// the 20:30 flash). The heap has ~20 KiB free, so the stash lives there instead.
struct Stash {
    buf: [[u8; STASH_FRAME]; STASH_SLOTS],
    len: [usize; STASH_SLOTS],
    tag: [[u8; 4]; STASH_SLOTS],
    cursor: usize,
}

impl Stash {
    const fn new() -> Self {
        Self {
            buf: [[0u8; STASH_FRAME]; STASH_SLOTS],
            len: [0; STASH_SLOTS],
            tag: [[0u8; 4]; STASH_SLOTS],
            cursor: 0,
        }
    }

    /// Park one whole 0x11 frame. `frame` must be the frame itself (for a reassembled set
    /// that is the rebuilt frame, which the node has already moved to the front of the receive
    /// buffer), not the fragment envelope.
    fn push(&mut self, frame: &[u8]) {
        if frame.len() > STASH_FRAME {
            return;
        }
        let tag = match frame::decode(frame) {
            Ok(f) if f.payload.len() >= 4 => {
                let mut t = [0u8; 4];
                t.copy_from_slice(&f.payload[..4]);
                t
            }
            _ => [0u8; 4],
        };
        if self
            .tag
            .iter()
            .zip(self.len.iter())
            .any(|(t, l)| *l > 0 && *t == tag)
        {
            return; // a resend of a frame we already hold
        }
        let at = self.cursor;
        self.buf[at][..frame.len()].copy_from_slice(frame);
        self.len[at] = frame.len();
        self.tag[at] = tag;
        self.cursor = (at + 1) % STASH_SLOTS;
    }

    /// Take the oldest parked frame out (a single 512-byte copy, not the whole table — the
    /// drain runs on a role-task stack), or `None` when the stash is empty.
    fn take_one(&mut self) -> Option<([u8; STASH_FRAME], usize, [u8; 4])> {
        let slot = if self.len.iter().all(|l| *l > 0) {
            self.cursor % STASH_SLOTS
        } else {
            (0..STASH_SLOTS).find(|i| self.len[*i] > 0)?
        };
        let len = self.len[slot];
        let tag = self.tag[slot];
        let buf = self.buf[slot];
        self.len[slot] = 0;
        Some((buf, len, tag))
    }
}

static STASH: NonReentrantMutex<Option<alloc::boxed::Box<Stash>>> = NonReentrantMutex::new(None);
/// Set while parked frames are being retried, so a retry that fails again does not re-park
/// (and recurse) forever.
static DRAINING: NonReentrantMutex<bool> = NonReentrantMutex::new(false);
/// Set when a handshake completes with `established`, so the role loop retries the stash once.
static SESSION_JUST_UP: NonReentrantMutex<bool> = NonReentrantMutex::new(false);
/// Set when the peer's clock is first adopted, so the role loop re-announces immediately.
///
/// The announce is built at link-up, before any frame has arrived, so it carries our *uptime* —
/// two milliseconds after 1970 — and a stock peer drops it as outside its ±120 s window. Until
/// this flag existed the only second chance was [`ANNOUNCE_PERIOD`] (30 s), and the phone
/// terminates a central-role link at 25–30 s, so that chance regularly never came: the app
/// showed "nobody around" while holding an open session with us
/// (`docs/bringup-log.md`, 2026-12-13). Announcing again as soon as the clock is known closes
/// the window at its cause rather than racing a timer against the peer's patience.
static ANNOUNCE_AFTER_SYNC: NonReentrantMutex<bool> = NonReentrantMutex::new(false);

/// The peer of the most recent established session, and which link role carries it.
///
/// A board with no input path can only ever *answer* a message — which makes it half a client,
/// and leaves two boards on a bench unable to start a conversation at all. The console is the
/// missing half: `dm <text>` on UART0 seals a private message to this peer and hands it to the
/// role loop that owns the link, so the frame leaves through the same `plan_outbound` → fragment
/// → notify/write path an answer takes. A DM is sealed to one peer and never broadcast, so the
/// digest rule for *public* traffic (AGENTS.md §4) does not apply: only the session peer reads it.
static LAST_SESSION: NonReentrantMutex<Option<([u8; 8], LinkRole)>> = NonReentrantMutex::new(None);

/// A frame the console queued, waiting for the role loop that owns its link.
struct Outbound {
    bytes: [u8; OUT_BUF],
    len: usize,
    role: LinkRole,
}

/// One queued frame at most: the console is a human typing, not a producer, and a deeper queue
/// would need a policy about what to drop when it fills.
static OUTBOUND: NonReentrantMutex<Option<alloc::boxed::Box<Outbound>>> =
    NonReentrantMutex::new(None);

/// Hand `frame` to the role loop for `role`. False when one is already queued.
fn queue_outbound(role: LinkRole, frame: &[u8]) -> bool {
    if frame.len() > OUT_BUF {
        return false;
    }
    OUTBOUND.with(|slot| {
        if slot.is_some() {
            return false;
        }
        let mut outbound = alloc::boxed::Box::new(Outbound {
            bytes: [0u8; OUT_BUF],
            len: frame.len(),
            role,
        });
        outbound.bytes[..frame.len()].copy_from_slice(frame);
        *slot = Some(outbound);
        true
    })
}

/// Take the queued frame if it belongs to `role`.
fn take_outbound(role: LinkRole) -> Option<alloc::boxed::Box<Outbound>> {
    OUTBOUND.with(|slot| match slot {
        Some(outbound) if outbound.role == role => slot.take(),
        _ => None,
    })
}

/// Retry every parked encrypted frame through the node now that a session exists, sending any
/// reply through the `$send` expression (which sees the reply as `$reply`). Inlined at each role
/// loop because the send path (`send_peripheral`/`send_central`) borrows that loop's state, and a
/// generic sink over those borrows does not satisfy the borrow checker.
macro_rules! drain_stash_here {
    ($role:expr, $reply:ident = $send:expr) => {{
        DRAINING.with(|d| *d = true);
        // One parked frame at a time: copying the whole table to the stack is what overflowed
        // the task stack, so `take_one` hands over a single 512-byte frame.
        loop {
            let taken = STASH.with(|s| s.as_mut().and_then(|stash| stash.take_one()));
            let (mut buf, len, tag) = match taken {
                Some(t) => t,
                None => break,
            };
            p5!(
                "stash: retrying a {} byte encrypted frame (nonce {:02x?}) now that a session is up",
                len,
                tag
            );
            let mut out = [0u8; OUT_BUF];
            match node_on_frame(&mut buf, len, &mut out, $role) {
                Action::Reply(n) => {
                    let $reply = &out[..n];
                    let _ = $send.await;
                }
                Action::Relay(n) => {
                    forward_or_park($role, &buf[..n]);
                }
                Action::Nothing => {}
            }
        }
        DRAINING.with(|d| *d = false);
    }};
}

/// Minimum gap between handshake attempts to the same peer. The app drops and re-establishes
/// the link every ~15–30 s on its own, so a NoSession-triggered XX that lands just before a
/// disconnect must be re-armed quickly on the next one — 5 s still keeps a flood of `0x11`s from
/// minting a handshake per frame (`docs/bringup-log.md` §6v).
const HANDSHAKE_RETRY_MS: u64 = 5_000;

/// How often a `requestSync` may be answered with an announce.
///
/// The app re-requests as soon as it sees new peer data, and our answer is peer data, so
/// unthrottled answering is a feedback loop (26 answers in one run). 10 s keeps us visible
/// while leaving the app's handshake rate-limit budget for the handshake itself.
const SYNC_ANSWER_PERIOD_MS: u64 = 10_000;

/// When this node last answered a `requestSync`, boot-relative ms.
static SYNC_ANSWERED_AT: NonReentrantMutex<Option<u64>> = NonReentrantMutex::new(None);

/// Whether this node opens a Noise handshake of its own when it meets a peer.
///
/// On. A stock app opens XX when it has something to send, but on a short link window its
/// message 1 can be lost and the window closes before it retries (`docs/bringup-log.md` §6y:
/// the 19:01 run lost exactly that race), so this node also opens one as soon as it meets a
/// peer and no session exists. The crossed-initiation case is safe: the app's arbiter keeps
/// the lower peer ID as initiator (its `e0ab…` sorts before our `fad8…`), so while its own
/// handshake is in flight it ignores our message 1 and we answer its message 1 instead —
/// both paths converge on one session. The NoSession/DecryptFailed trigger in the `0x11`
/// handler remains as the backstop (`docs/bringup-log.md` §6v).
const INITIATE_XX: bool = true;

/// Boot-relative milliseconds, the only time this board can measure on its own.
fn boot_ms() -> u64 {
    Instant::now().as_millis()
}

/// Learn the peer's notion of now from a stamp on an inbound frame.
///
/// Called before the node sees the frame: the offset is only needed for frames *we* send, and
/// taking it first means an announce built in the same wake-up is already right. A stamp of 0
/// is not a time (an encrypted private frame carries none in this port), so it is ignored
/// rather than adopted as 1970.
fn clock_observe(peer_ms: u64) {
    if peer_ms == 0 {
        return;
    }
    let was_synced = CLOCK.with(|clock| clock.synced());
    let changed = CLOCK.with(|clock| clock.observe(peer_ms, boot_ms()));
    if changed {
        let offset = CLOCK.with(|clock| clock.offset_ms()).unwrap_or(0);
        p5!(
            "clock: adopted the peer's time, offset {} ms from our uptime (frames we send are now stamped {:?})",
            offset,
            CLOCK.with(|clock| clock.synced())
        );
        // First time we know the peer's clock: everything we announced before this carried our
        // uptime, so replace it with a frame the peer will actually accept.
        if !was_synced && CLOCK.with(|clock| clock.synced()) {
            ANNOUNCE_AFTER_SYNC.with(|flag| *flag = true);
        }
    }
}

/// Take the "announce again now that the clock is known" request, if one is pending.
fn take_announce_after_sync() -> bool {
    ANNOUNCE_AFTER_SYNC.with(core::mem::take)
}

/// Our best estimate of the peer's clock, for the frames we originate.
fn wall_ms() -> u64 {
    CLOCK.with(|clock| clock.now_ms(boot_ms()))
}

/// `synced` or `unsynced`, for the status line: whether our timestamps are inside a peer's
/// window is a fact worth one word, because everything the phone accepts depends on it.
fn clock_state() -> &'static str {
    if CLOCK.with(|clock| clock.synced()) {
        "synced"
    } else {
        "unsynced"
    }
}

/// The adopted offset, or 0 while unsynced (printed next to [`clock_state`]).
fn clock_offset_ms() -> i64 {
    CLOCK.with(|clock| clock.offset_ms()).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// The node's side of the transport: one frame in, one [`Action`] out.
// ---------------------------------------------------------------------------

/// What the transport has to do after the node saw a frame.
enum Action {
    /// Send `out[..len]` back over the link the frame arrived on (a handshake step).
    Reply(usize),
    /// Forward `frame[..len]` — TTL already decremented — to the other link. `len` is the
    /// node's, not the write's: a frame it reassembled from fragments is longer than the
    /// fragment that completed it, and `Node::on_frame` has already moved it into `frame`.
    Relay(usize),
    /// Nothing to send.
    Nothing,
}

/// What one received frame looked like on the wire, captured before the node runs.
///
/// Why a copy: `Node::on_frame` **writes into the caller's buffer** — it inflates a compressed
/// frame in place and rebuilds it, and reassembly replaces the fragments. A diagnostic that
/// decodes the buffer after the call therefore describes a frame the peer did not send; the
/// sixth `p5` run printed `header did not decode` for a 183-byte compressed fragment that had
/// decoded perfectly. Sixteen bytes of head is enough to recognise a type, and the header
/// fields are what say whether a fragment's index is our misreading or the sender's.
#[derive(Clone, Copy)]
struct FrameSnapshot {
    kind: u8,
    version: u8,
    flags: u8,
    ttl: u8,
    payload_len: usize,
    consumed: usize,
    head_len: usize,
    head: [u8; IGNORED_HEAD],
}

impl FrameSnapshot {
    fn of(bytes: &[u8]) -> Option<Self> {
        let header = frame::decode(bytes).ok()?;
        let head_len = core::cmp::min(header.payload.len(), IGNORED_HEAD);
        let mut head = [0u8; IGNORED_HEAD];
        head[..head_len].copy_from_slice(&header.payload[..head_len]);
        Some(Self {
            kind: header.kind,
            version: header.version,
            flags: header.flags,
            ttl: header.ttl,
            payload_len: header.payload.len(),
            consumed: header.consumed,
            head_len,
            head,
        })
    }
}

/// Feed one inbound frame to the node and log what it meant.
///
/// `frame[..received]` is what arrived and the rest of `frame` is spare capacity the node uses
/// for a frame it had to reassemble from fragments, which is why the length travels beside the
/// buffer instead of being a slice (`bitchat_node::Node::on_frame`). `frame` is mutated in
/// place only where the protocol allows it (a relayed frame's TTL, a rebuilt frame replacing
/// its fragments); `out` receives a handshake reply, a decrypted body or a delivered public
/// payload. The two roles differ in how bytes arrive and how they leave, not in what the bytes
/// mean, so this is shared and the caller acts on the returned [`Action`].
/// The next private-message id: 16 lowercase-hex bytes.
///
/// The id is a UTF-8 string on the wire — upstream uses a UUID and the app's
/// `PrivateMessagePacket.decode` does `String(data:encoding:.utf8)` — so a raw binary id makes
/// the peer drop a perfectly decrypted message silently (`docs/bringup-log.md` §6w).
fn next_message_id() -> [u8; 16] {
    let seq = REPLY_SEQ.with(|s| {
        let next = s.wrapping_add(1);
        *s = next;
        next
    });
    let mut msg_id = [0u8; 16];
    let hex = b"0123456789abcdef";
    let a = seq.to_be_bytes();
    let b = (boot_ms() as u32).to_be_bytes();
    for (i, byte) in a.iter().chain(b.iter()).enumerate() {
        msg_id[2 * i] = hex[(byte >> 4) as usize];
        msg_id[2 * i + 1] = hex[(byte & 0x0f) as usize];
    }
    msg_id
}

/// Seal `text` as a text private message to `peer`, into `out`.
///
/// One implementation for both directions we send in: the echo of a received message and the
/// [`TEST_DM`] the bench uses to originate one. The frame it produces is a whole `0x11`; whether
/// it fits one ATT write or needs fragments is the transport's business (`plan_outbound`), not
/// this function's.
fn seal_text(peer: &[u8; 8], text: &[u8], out: &mut [u8]) -> Result<usize, bitchat_node::Error> {
    let msg_id = next_message_id();
    let reply = private_message::PrivateMessage {
        message_id: &msg_id,
        content: text,
        extended: false,
    };
    let mut tlv = [0u8; 2 + 8 + 2 + private_message::MAX_CONTENT];
    let tlv_len = match reply.encode(&mut tlv) {
        Ok(len) => len,
        // Encoding only fails when the content is longer than the TLV can hold, which the
        // callers bound before getting here.
        Err(_) => return Err(bitchat_node::Error::BufferTooSmall),
    };
    match node(|node| {
        node.send_private(
            peer,
            inner::TYPE_PRIVATE_MESSAGE,
            &tlv[..tlv_len],
            7,
            wall_ms(),
            out,
        )
    }) {
        Some(result) => result,
        None => Err(bitchat_node::Error::BufferTooSmall),
    }
}

fn node_on_frame(frame: &mut [u8], received: usize, out: &mut [u8], role: LinkRole) -> Action {
    // A fresh ephemeral per call: `bitchat-node` injects it rather than generating one (the
    // TRNG is the caller's job) and only uses it to answer a handshake's first message. The
    // hardware RNG is true-random here because the RF subsystem is on (esp-hal 1.3.0 `rng`
    // module docs).
    let mut ephemeral = [0u8; 32];
    Rng::new().read(&mut ephemeral);
    // `wall_ms()`, not `Instant::now()`: everything the node *answers* with (handshake
    // replies above all) is stamped with this value, and a stock peer silently drops a
    // frame whose stamp is more than ±120 s from its own clock
    // (`BLEIngressLinkRegistry.validatePayload`). Raw uptime is ~1970 and was exactly why
    // the app answered our `begin_handshake` message 1 (stamped `wall_ms()`) but never our
    // message 2/3 replies (`docs/bringup-log.md` §6t). `clock_observe` above has already
    // run for this frame, so the offset is fresh. Mesh expiry keeps `boot_ms()` — monotonic
    // is all it needs.
    let now_ms = wall_ms();

    // Learn the peer's clock from its stamp before the node reads the frame, so anything we
    // send in this wake-up (a handshake reply, our next announce) is already stamped in its
    // window. `frame::decode` is a header parse with no allocation; the node decodes again
    // because it owns the policy, and this copy is only for the timestamp.
    // The sender of the frame as it arrived, captured before the node touches the buffer: a
    // reassembled frame replaces its fragments in place, so decoding `frame` after `on_frame`
    // reads the rebuilt frame, not the one that arrived (§6u — that is why the NoSession
    // handshake trigger once read a truncated buffer and never fired).
    let sender_id = frame::decode(&frame[..received]).ok().map(|header| {
        let mut id = [0u8; 8];
        let n = core::cmp::min(header.sender.len(), 8);
        id[..n].copy_from_slice(&header.sender[..n]);
        id
    });
    if let Ok(header) = frame::decode(&frame[..received])
        && header.sender != node(|n| n.peer_id()).unwrap_or([0u8; 8])
    {
        clock_observe(header.timestamp);
    }

    // What the frame *looked like on the wire*, taken before the node touches it. The node
    // inflates a compressed frame in place and rebuilds it — so a diagnostic that decodes the
    // buffer afterwards reads a frame it did not receive, and the sixth run printed
    // `header did not decode` for a frame that decoded perfectly did.
    let snapshot = FrameSnapshot::of(&frame[..received]);

    let event = match node(|n| n.on_frame(frame, received, now_ms, ephemeral, out)) {
        Some(event) => event,
        None => {
            p5!("node: not initialised — frame dropped");
            return Action::Nothing;
        }
    };

    match event {
        Event::Handshake {
            peer,
            len,
            established,
            step,
            in_len,
            in_head,
        } => {
            let sessions = node(|n| n.session_count()).unwrap_or(0);
            // `in_len` is what makes a rejected handshake diagnosable: XX message 1 is 32 bytes,
            // message 2 is 96 and message 3 is 64 for a peer that sends an empty payload, so a
            // different number says how that peer pads. Without it the log only says "we
            // answered and nothing came back" (docs/bringup-log.md §6k).
            p5!(
                "noise: handshake role={} step={} peer={:02x?} in_len={} in_head={:02x?} reply_len={} established={} sessions={}",
                role.as_str(),
                step,
                peer,
                in_len,
                in_head,
                len,
                yes_no(established),
                sessions
            );
            if established {
                // A session exists now: parked encrypted frames get one retry through the node
                // (the role loop runs `drain_stash` once it sees this flag).
                SESSION_JUST_UP.with(|f| *f = true);
                // Remember who we can talk to, so the console's `dm` has a destination.
                if let Some(peer_id) = peer {
                    LAST_SESSION.with(|slot| *slot = Some((peer_id, role)));
                }
            }
            if len > 0 {
                Action::Reply(len)
            } else {
                Action::Nothing
            }
        }
        Event::Private { from, kind, len } => {
            let mut text = [0u8; TEXT_LOG];
            let n = if kind == inner::TYPE_PRIVATE_MESSAGE {
                match private_message::PrivateMessage::parse(&out[..len]) {
                    Ok(message) => sanitise(message.content, &mut text),
                    Err(e) => {
                        p5!(
                            "pm: from={:02x?} kind=0x{:02x} len={} body is not a private message ({:?})",
                            from,
                            kind,
                            len,
                            e
                        );
                        // Report the body as hex so a payload bug is visible, not guessed at.
                        p5!("pm: body={:02x?}", &out[..core::cmp::min(len, 32)]);
                        return Action::Nothing;
                    }
                }
            } else if kind == inner::TYPE_AUTHENTICATED_PEER_STATE {
                // The one frame a stock app sends the instant a session establishes, always and
                // before anything else: `finalizeNoisePeerAuthentication` emits inner type 0x21
                // and then drains its queued messages. So this line *is* the verdict on the
                // handshake, and it is worth its own wording — "no pm yet" and "the session
                // never came up" are very different reports (`docs/bringup-log.md` §6p).
                p5!(
                    "SESSION UP: {:02x?} authenticated us (inner 0x21, {} bytes) — the handshake completed on BOTH sides",
                    from,
                    len
                );
                return Action::Nothing;
            } else {
                p5!(
                    "pm: from={:02x?} kind=0x{:02x} len={} (not a text message, body not decoded)",
                    from,
                    kind,
                    len
                );
                return Action::Nothing;
            };
            p5!(
                "pm: from={:02x?} kind=0x{:02x} len={} text=\"{}\"",
                from,
                kind,
                len,
                ascii(&text[..n])
            );
            // Answer a text DM with a text DM, so the send path is exercised over the air and
            // the phone's chat shows a message from us (it cannot reply to what it never got).
            // The reply is its own PrivateMessagePacket: TLV 0x00 = message id (fresh, from the
            // boot counter), TLV 0x01 = content ("ack: <their text>", capped at 255 bytes).
            let prefix = b"ack: ";
            let room = private_message::MAX_CONTENT.saturating_sub(prefix.len());
            let echo_len = core::cmp::min(n, room);
            let mut content = [0u8; private_message::MAX_CONTENT];
            content[..prefix.len()].copy_from_slice(prefix);
            content[prefix.len()..prefix.len() + echo_len].copy_from_slice(&text[..echo_len]);
            match seal_text(&from, &content[..prefix.len() + echo_len], out) {
                Ok(frame_len) => {
                    p5!(
                        "pm: replying to {:02x?} ({} byte 0x11 frame, text=\"ack: {}\")",
                        from,
                        frame_len,
                        ascii(&text[..echo_len])
                    );
                    return Action::Reply(frame_len);
                }
                Err(e) => p5!("pm: could not seal the reply: {:?}", e),
            }
            Action::Nothing
        }
        Event::Public {
            from,
            timestamp,
            len,
        } => {
            // `bitchat-node` moves a delivered payload into `out`, whether the frame arrived
            // whole or was reassembled from fragments, so the text is `out[..len]` and this
            // handler never has to decode the frame it came in.
            //
            // The payload is the text itself: a public message (0x02) carries raw UTF-8, not an
            // inner type byte, and the author's nickname comes from their announce
            // (research/03 §4 [S35]). Parsing it as a private message — which this handler did
            // before the node delivered payloads here — would report every public message from
            // the phone as malformed.
            let mut text = [0u8; TEXT_LOG];
            let n = sanitise(&out[..len], &mut text);
            p5!(
                "public: from={:02x?} ts={} len={} text=\"{}\"",
                from,
                timestamp,
                len,
                ascii(&text[..n])
            );
            Action::Nothing
        }
        Event::Peer { peer, new } => {
            let sessions = node(|n| n.session_count()).unwrap_or(0);
            p5!(
                "peer: {:02x?} new={} (announce checked and tabled; sessions={})",
                peer,
                yes_no(new),
                sessions
            );
            // Start an XX with a peer we have just met, and only then: a session is what a
            // private message needs, the handshake is symmetric by design (research/03 §7
            // point 8), and waiting for the phone to begin one means nothing happens until its
            // owner does something. The first `p5` run showed the other side never initiates,
            // so the only session this board would ever get is one it opens itself.
            // Retried until a session exists, at most every HANDSHAKE_RETRY: the first attempt
            // can be lost if the peer has not subscribed to notifications yet (our announce and
            // the handshake are notifications), and an announce alone is not a reason to flood.
            let due = HANDSHAKE_RETRY.with(|last| match *last {
                None => true,
                Some(at) => boot_ms().saturating_sub(at) >= HANDSHAKE_RETRY_MS,
            });
            if INITIATE_XX && sessions == 0 && (new || due) {
                let mut ephemeral = [0u8; 32];
                Rng::new().read(&mut ephemeral);
                // `wall_ms()`, not our uptime: a stock peer drops a frame stamped outside
                // ±120 s of its own clock (research/03 §7 point 9), which is why the previous
                // run's well-formed XX message 1 went unanswered.
                match node(|n| n.begin_handshake(&peer, ephemeral, wall_ms(), out)) {
                    Some(Ok(len)) => {
                        HANDSHAKE_RETRY.with(|last| *last = Some(boot_ms()));
                        p5!(
                            "noise: starting XX with {:02x?} ({} byte frame, XX message 1)",
                            peer,
                            len
                        );
                        return Action::Reply(len);
                    }
                    Some(Err(e)) => p5!("noise: could not start XX with {:02x?}: {:?}", peer, e),
                    None => p5!("noise: the node is not initialised"),
                }
            }
            Action::Nothing
        }
        Event::Left { peer } => {
            p5!("peer: {:02x?} said goodbye (frame type 0x03)", peer);
            Action::Nothing
        }
        Event::Relay { ttl, len } => {
            // `len` is the length in `frame`, which is the received length for a frame that
            // arrived whole and the rebuilt length for one the node put back together — the
            // last fragment of a set is shorter than the frame it was part of, so forwarding
            // `received` bytes instead would truncate a relayed frame.
            p5!(
                "relay: frame of {} bytes to forward, ttl now {} (arrived on the {} link)",
                len,
                ttl,
                role.as_str()
            );
            Action::Relay(len)
        }
        Event::Ignored { kind, reason } => {
            // `0x21` is `requestSync`, which is link-local and asks exactly one thing: "tell me
            // who you are" (research/03 §3.2). It is the only neighbourly answer to give, and
            // it is also why a peer that re-syncs does not need us to be announcing blindly
            // every ten seconds to stay visible. Answered before the log line so the reason
            // (`UnknownType(33)`) is not mistaken for something actionable.
            // **Throttled.** The app asks again the moment it sees a new announce, and our
            // answer *is* an announce, so answering every request is a loop: one run counted 26
            // of them. That loop is expensive rather than harmless — every announce we publish
            // can make the app mint a new handshake initiation, and its handshake budget
            // (10/min per peer, 30/min global, shared between received and initiated) is what
            // decides whether our XX reply is processed at all. Answering once per
            // `SYNC_ANSWER_PERIOD` says "here I am" without spending the budget on ourselves
            // (`docs/bringup-log.md` §6q).
            if kind == Some(TYPE_REQUEST_SYNC) {
                let due = SYNC_ANSWERED_AT.with(|last| match *last {
                    None => true,
                    Some(at) => boot_ms().saturating_sub(at) >= SYNC_ANSWER_PERIOD_MS,
                });
                if due && let Some(len) = announce_rsr_frame(out) {
                    SYNC_ANSWERED_AT.with(|last| *last = Some(boot_ms()));
                    p5!(
                        "sync: peer asked for a sync (0x21), answering with our announce as RSR ({} bytes, ttl=0, flag 0x10)",
                        len
                    );
                    return Action::Reply(len);
                }
                p5!(
                    "sync: peer asked again within {}ms — not answering twice",
                    SYNC_ANSWER_PERIOD_MS
                );
            }
            // The reason comes from the mesh layer and the type byte from the header, because
            // "ignored" on its own is not a fact anyone can act on: the first `p5` run logged
            // 45 unidentified frames that way and could not say whether the phone was sending
            // an unimplemented type, a duplicate or a fragment set. The head of the payload is
            // hex for the same reason — a type we do not implement is recognisable by its
            // first bytes (research/03 §4's table), and it is bounded so one peer cannot bury
            // the log.
            if let Some(snapshot) = snapshot {
                p5!(
                    "frame: ignored kind=0x{:02x} reason={:?} len={} head={:02x?} (ver={} flags=0x{:02x} ttl={} payload={} consumed={}) role={}",
                    snapshot.kind,
                    reason,
                    received,
                    &snapshot.head[..snapshot.head_len],
                    snapshot.version,
                    snapshot.flags,
                    snapshot.ttl,
                    snapshot.payload_len,
                    snapshot.consumed,
                    role.as_str()
                );
            } else {
                p5!(
                    "frame: ignored kind=? reason={:?} len={} — not even a v1/v2 header (first bytes {:02x?})",
                    reason,
                    received,
                    &frame[..core::cmp::min(received, IGNORED_HEAD)],
                );
            }
            // An encrypted frame we cannot open — no session, or a session whose keys no longer
            // match — means the peer's half of XX completed into a *different* session than
            // ours: after a link drop the app re-handshakes and, as initiator, establishes by
            // *writing* message 3, which can be lost to us, leaving us on the stale session
            // (`DecryptFailed`, §6y). The stock app answers exactly this by clearing the
            // session and re-initiating ("Failed to decrypt … clearing session and
            // re-initiating handshake", `BLENoisePacketHandler.handleEncrypted`), so we do too:
            // drop the stale session, then open XX ourselves (the app is established, not
            // handshaking, so its crossed-initiation arbiter does not ignore our message 1).
            // Throttled by the retry timer so a flood mints one handshake, not fifty.
            if kind == Some(TYPE_NOISE_ENCRYPTED)
                && matches!(
                    reason,
                    bitchat_node::Ignored::NoSession | bitchat_node::Ignored::DecryptFailed
                )
            {
                // Park the frame itself before anything else: for a reassembled set the node
                // has already moved the rebuilt 0x11 to the front of `frame`, and `decode`
                // reports its true length in `consumed` (trailing bytes are not part of it).
                if !DRAINING.with(|d| *d)
                    && let Ok(f) = frame::decode(&frame[..])
                    && f.kind == TYPE_NOISE_ENCRYPTED
                {
                    STASH.with(|s| {
                        s.get_or_insert_with(|| alloc::boxed::Box::new(Stash::new()))
                            .push(&frame[..f.consumed]);
                    });
                }
                let sender = sender_id;
                if matches!(reason, bitchat_node::Ignored::DecryptFailed)
                    && let Some(peer) = sender
                {
                    let dropped = node(|n| n.drop_session(&peer)).unwrap_or(false);
                    if dropped {
                        p5!(
                            "noise: dropped stale session with {:02x?} after DecryptFailed",
                            peer
                        );
                    }
                }
                let sessions = node(|n| n.session_count()).unwrap_or(0);
                let due = HANDSHAKE_RETRY.with(|last| match *last {
                    None => true,
                    Some(at) => boot_ms().saturating_sub(at) >= HANDSHAKE_RETRY_MS,
                });
                if let (Some(peer), true) = (sender, sessions == 0 && due) {
                    let mut ephemeral = [0u8; 32];
                    Rng::new().read(&mut ephemeral);
                    match node(|n| n.begin_handshake(&peer, ephemeral, wall_ms(), out)) {
                        Some(Ok(len)) => {
                            HANDSHAKE_RETRY.with(|last| *last = Some(boot_ms()));
                            p5!(
                                "noise: peer sent 0x11 with no session — starting XX with {:02x?} ({} byte frame, XX message 1)",
                                peer,
                                len
                            );
                            return Action::Reply(len);
                        }
                        Some(Err(e)) => {
                            p5!("noise: could not start XX with {:02x?}: {:?}", peer, e)
                        }
                        None => p5!("noise: the node is not initialised"),
                    }
                }
            }
            Action::Nothing
        }
        Event::Unusable => {
            // What reaches here: a frame whose reassembled size does not fit the buffers this
            // binary lends the node, an encrypted frame with no session for its sender, an
            // inner payload that failed to parse, or a handshake that cannot be answered.
            // Recorded, not worked around.
            p5!(
                "unusable: frame dropped role={} (rebuilt frame larger than FRAME_BUF/OUT_BUF, no session for that sender, or an inner payload that failed to parse)",
                role.as_str()
            );
            Action::Nothing
        }
    }
}

// ---------------------------------------------------------------------------
// Outbound: one value per ATT write, fragments when a frame does not fit.
// ---------------------------------------------------------------------------

/// Value bytes one write or notification can carry at this link's ATT MTU.
///
/// Three bytes of the ATT PDU go to the opcode and the value handle, and trouble-host
/// truncates the PDU to the MTU (`gatt::assemble`, so an over-long notification is silently
/// cut — which is exactly why the caller must not send one). At the default MTU of 23 that
/// leaves 20 value bytes and nothing of ours fits, which is why the announce waits for the
/// peer's `ATT_EXCHANGE_MTU_REQ` (research/03 §8: "MTU is negotiated").
const fn write_limit(mtu: u16) -> usize {
    (mtu as usize).saturating_sub(3)
}

/// Fragment chunk size at this MTU: `limit − 43` (research/03 §7 point 10 — the figure that
/// leaves room for a fragment's own frame: v1 header + sender + optional recipient + 13-byte
/// fragment header; at MTU 251 with a directed recipient that is 30 + 13, so the chunk is
/// 248 − 43 = 205 — exactly the chunk size the app itself used on the wire, §6n).
///
/// The limit is the *write* limit (`mtu − 3` for the ATT PDU), not the MTU: sizing from the
/// MTU puts three bytes too many in each fragment and the host silently truncates the PDU.
/// Clamped to [`FRAGMENT_MAX_CHUNK`] so the staging buffer is bounded, and floored at 1 so a
/// nonsense MTU cannot divide by zero; a frame that then needs more than [`FRAGMENT_MAX`]
/// fragments is refused by [`plan_outbound`], with a log line.
const fn chunk_limit(mtu: u16) -> usize {
    let chunk = write_limit(mtu).saturating_sub(43);
    let chunk = if chunk > FRAGMENT_MAX_CHUNK {
        FRAGMENT_MAX_CHUNK
    } else {
        chunk
    };
    if chunk == 0 { 1 } else { chunk }
}

/// Identifier for the next fragment set.
///
/// Upstream fills this with random bytes; a counter is unique per sender, readable in a log
/// and cannot collide with itself, and only one frame is fragmented at a time here (one link,
/// and each fragment is sent before the next is built).
fn next_frag_id() -> [u8; fragment::FRAGMENT_ID_LEN] {
    stats(|s| {
        s.frag_id = s.frag_id.wrapping_add(1);
        s.frag_id.to_be_bytes()
    })
}

/// Build the fragments of one frame into `staging`, recording each fragment's
/// `(offset, len)` in `marks`, and return how many were written.
///
/// Every fragment is a **complete `0x20` frame** (`fragment::write_frame`), copying the
/// original frame's sender/recipient/timestamp/TTL — a bare 13-byte fragment payload is
/// not a frame, the peer's decoder reads its first byte as the protocol version and
/// drops the set (`docs/bringup-log.md` §6s). Sync on purpose: `fragment::split` takes a
/// callback and each fragment has to be *sent* before the next is built, which a
/// callback cannot do.
fn build_fragments(
    bytes: &[u8],
    chunk: usize,
    id: &[u8; fragment::FRAGMENT_ID_LEN],
    staging: &mut [u8],
    marks: &mut [(usize, usize); FRAGMENT_MAX],
) -> Result<usize, fragment::Error> {
    // The fragment header carries the frame type of what is being rebuilt, so the frame has
    // to decode before it can be split at all; its envelope fields ride on every fragment.
    let original = match frame::decode(bytes) {
        Ok(decoded) => decoded,
        Err(_) => return Err(fragment::Error::Truncated),
    };
    // A directed frame's envelope is 8 bytes wider, and the stride has to leave room for
    // it, so size the stride from the frame we actually emit, not from a bare payload.
    let stride =
        original.encoded_len() - original.payload.len() + fragment::FRAGMENT_HEADER_LEN + chunk;
    let mut written = 0usize;
    fragment::split(bytes, chunk, |index, total, piece| {
        if written >= FRAGMENT_MAX {
            return Err(fragment::Error::BufferTooSmall);
        }
        let offset = written * stride;
        let end = offset + stride;
        if end > staging.len() {
            return Err(fragment::Error::BufferTooSmall);
        }
        let len = fragment::write_frame(
            &mut staging[offset..end],
            &original,
            id,
            index,
            total,
            piece,
        )?;
        marks[written] = (offset, len);
        written += 1;
        Ok(())
    })?;
    Ok(written)
}

/// How one outbound frame will be sent.
enum Plan {
    /// It fits in one ATT write.
    Single,
    /// `count` fragments are staged, each marked in the caller's `marks`.
    Fragmented { count: usize },
    /// Refused, and the reason has already been logged.
    Refused,
}

/// Decide how `bytes` leaves, and stage the fragments if it needs more than one write.
///
/// Shared by both roles so the two directions cannot drift apart in chunk size or in what
/// they refuse. Frames go out **bare** (no PKCS#7 pad): at ATT MTU 251 every frame this
/// node originates fits one 248-byte write, and a bare `noiseHandshake` is what the app
/// has twice answered (`docs/bringup-log.md` §6i/§6j); the padded variant only ever
/// produced frames that had to be fragmented, which is how the missing fragment envelope
/// hid (§6s). Padding may be re-added for `noiseEncrypted` once fragmentation is proven
/// on the wire — `WHITEPAPER.md` §4 pads those two types, and the peer's decoder strips a
/// valid tail leniently, so bare remains acceptable.
fn plan_outbound(
    bytes: &[u8],
    mtu: u16,
    staging: &mut [u8],
    marks: &mut [(usize, usize); FRAGMENT_MAX],
) -> Plan {
    if bytes.len() <= write_limit(mtu) {
        return Plan::Single;
    }
    let chunk = chunk_limit(mtu);
    let id = next_frag_id();
    match build_fragments(bytes, chunk, &id, staging, marks) {
        Ok(count) => {
            p5!(
                "tx: fragmenting {} bytes into {} fragments of up to {} (att_mtu={})",
                bytes.len(),
                count,
                chunk,
                mtu
            );
            Plan::Fragmented { count }
        }
        Err(e) => {
            p5!(
                "tx: cannot fragment a {} byte frame at chunk {} ({:?}) — more than {} fragments; dropped",
                bytes.len(),
                chunk,
                e,
                FRAGMENT_MAX
            );
            Plan::Refused
        }
    }
}

/// Send `bytes` over a peripheral link: one notification if it fits, fragments if not.
///
/// Returns whether the host accepted everything. Note that trouble-host reports success even
/// when no peer has subscribed to the CCCD, so `true` means "handed to the host"; delivery is
/// only visible as the peer answering.
async fn send_peripheral(server: &Server<'_>, stack: &BtStack<'_>, mtu: u16, bytes: &[u8]) -> bool {
    let handle = server.bitchat.packet.handle;
    let mut staging = [0u8; FRAGMENT_MAX * FRAGMENT_STRIDE_MAX];
    let mut marks = [(0usize, 0usize); FRAGMENT_MAX];
    match plan_outbound(bytes, mtu, &mut staging, &mut marks) {
        Plan::Single => notify_peripheral(server, stack, handle, bytes).await,
        Plan::Fragmented { count } => {
            for (offset, len) in marks[..count].iter().copied() {
                if !notify_peripheral(server, stack, handle, &staging[offset..offset + len]).await {
                    return false;
                }
                stats(|s| s.fragments_out += 1);
            }
            true
        }
        Plan::Refused => false,
    }
}

/// Send `bytes` over a central link by writing into the peer's characteristic.
///
/// With response (`write_handle`), not without: research/03 §8 says upstream prefers
/// write-without-response for throughput, but here every frame is one ATT write, and a
/// response is what gives backpressure plus an error worth logging. Write-without-response
/// (`write_handle_without_response`, an ATT command) exists in trouble-host 0.8 and is the
/// switch to flip when a file transfer needs the throughput.
async fn send_central(client: &Client<'_>, handle: u16, mtu: u16, bytes: &[u8]) -> bool {
    let mut staging = [0u8; FRAGMENT_MAX * FRAGMENT_STRIDE_MAX];
    let mut marks = [(0usize, 0usize); FRAGMENT_MAX];
    match plan_outbound(bytes, mtu, &mut staging, &mut marks) {
        Plan::Single => write_central(client, handle, bytes).await,
        Plan::Fragmented { count } => {
            for (offset, len) in marks[..count].iter().copied() {
                if !write_central(client, handle, &staging[offset..offset + len]).await {
                    return false;
                }
                stats(|s| s.fragments_out += 1);
            }
            true
        }
        Plan::Refused => false,
    }
}

/// One notification on our characteristic.
async fn notify_peripheral(
    server: &Server<'_>,
    stack: &BtStack<'_>,
    handle: u16,
    bytes: &[u8],
) -> bool {
    match server.notify(stack, handle, bytes).await {
        Ok(()) => {
            stats(|s| s.frames_out += 1);
            true
        }
        Err(e) => {
            p5!("tx: notification of {} bytes failed: {:?}", bytes.len(), e);
            false
        }
    }
}

/// One ATT write to the peer's characteristic value.
async fn write_central(client: &Client<'_>, handle: u16, bytes: &[u8]) -> bool {
    // Write **without** response, which is what works: `hackerhouse-opensource/bitchat-esp32`
    // — the one implementation known to have exchanged encrypted frames with a stock app —
    // sends every frame with `bt_gatt_write_without_response`, and `research/03` §8 says the
    // same ("write-without-response dominates, with a 1 MB pending-write buffer on the sender").
    // An ATT Write Request makes the peer's ATT server acknowledge every frame before the next
    // one, which is a round trip the app's own send path never pays; `write_handle` here was
    // an ATT Write Request (`trouble-host` 0.8 `gatt.rs:1821`). Bare commands also match the
    // "128-item, 25 ms-retry" queue model the app actually has.
    match client.write_handle_without_response(handle, bytes).await {
        Ok(()) => {
            stats(|s| s.frames_out += 1);
            true
        }
        Err(e) => {
            p5!(
                "tx: write of {} bytes to handle 0x{:04x} failed: {:?}",
                bytes.len(),
                handle,
                e
            );
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Advertisement helpers (from `p3`).
// ---------------------------------------------------------------------------

/// Scan AD structures for a 128-bit service UUID list (0x06 incomplete / 0x07 complete). The
/// host hands us the raw advertisement payload and does not filter, so this is where "does
/// the peer speak bitchat" is decided.
fn adv_has_service(data: &[u8], uuid: &[u8; 16]) -> bool {
    let mut i = 0usize;
    while i + 1 < data.len() {
        let len = data[i] as usize;
        if len == 0 {
            break;
        }
        // len counts the type byte plus payload.
        if i + 1 + len > data.len() {
            break;
        }
        let ad_type = data[i + 1];
        let payload = &data[i + 2..i + 1 + len];
        if ad_type == 0x06 || ad_type == 0x07 {
            let mut j = 0usize;
            while j + 16 <= payload.len() {
                if payload[j..j + 16] == *uuid {
                    return true;
                }
                j += 16;
            }
        }
        i += 1 + len;
    }
    false
}

/// Drains advertising reports: logs every discovery and remembers the first peer advertising
/// bitchat's service so the central task can connect to it.
struct Events;

impl EventHandler for Events {
    fn on_adv_reports(&self, mut reports: LeAdvReportsIter<'_>) {
        let me = stats(|s| s.self_addr);
        while let Some(Ok(report)) = reports.next() {
            let addr = Address::new(report.addr_kind, report.addr);
            if me == Some(addr) {
                // Should not happen (a controller does not report its own advertisement), but
                // if it does the central task must not try to connect to this board.
                p5!("adv-report: ignoring our own address {:?}", addr);
                continue;
            }
            let matches = adv_has_service(report.data, &SERVICE_UUID_LE);

            let (first_match, seen) = stats(|s| {
                s.adv_reports += 1;
                if !matches {
                    return (false, s.adv_reports);
                }
                s.adv_matches += 1;
                // One ACL per peer: dialling a peer we are already linked to (in either role)
                // always fails, so it is never a candidate.
                if s.linked.contains(&Some(addr)) {
                    s.linked_skips += 1;
                    return (false, s.adv_reports);
                }
                // First match wins; later ones are logged but not queued, so a second identical
                // board does not make the central task chase a moving target.
                let first = s.candidate.is_none();
                if first {
                    s.candidate = Some(addr);
                }
                (first, s.adv_reports)
            });

            p5!(
                "adv-report #{}: addr={:?} rssi={}dBm match={} adv_len={}",
                seen,
                addr,
                report.rssi,
                if matches { "yes" } else { "no" },
                report.data.len()
            );

            if first_match {
                p5!(
                    "discovery: peer advertising bitchat service uuid (addr={:?}) -> queued for connect",
                    addr
                );
            }
        }
    }

    fn on_packets_completed(&self, num_completed: usize) {
        stats(|s| s.packets_completed += num_completed as u32);
    }
}

static EVENTS: Events = Events;

// ---------------------------------------------------------------------------
// GATT table: bitchat's service and characteristic, so a stock phone sees the same shape it
// sees from an iPhone or the Android client. The value is 512 bytes (see [`GATT_VALUE_LEN`]);
// `p3` had 32, which the phone's first announce already overflowed.
// ---------------------------------------------------------------------------

#[gatt_server]
struct Server {
    bitchat: BitchatService,
}

#[gatt_service(uuid = "f47b5e2d-4a9e-4c5a-9b3f-8e1d2c3a4b5c")]
struct BitchatService {
    #[characteristic(
        uuid = "a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d",
        read,
        write,
        write_without_response,
        notify,
        value = [0u8; 512]
    )]
    packet: [u8; 512],
}

// ---------------------------------------------------------------------------
// Entry point. Initialisation order is `p3`'s, copied from the esp-hal example and proven on
// this board: esp_hal::init (`ble_lp_clk = Xtal`) → allocator → scheduler → controller → HCI
// transport → host stack → runner task + role tasks. Nothing about that order changed; what
// is new is the node underneath the role tasks.
// ---------------------------------------------------------------------------

#[esp_hal::main]
async fn main(_spawner: Spawner) {
    let mut clock = ClockConfig::from(CpuClock::max());
    clock.ble_lp_clk = Some(BleLpClkConfig::Xtal);
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(clock));

    // UART0 **before the first log line**, and that order is load-bearing.
    //
    // On this chip `esp_println` writes through the ROM's tx-one-char routine, which inherits
    // whatever divider and clock this init programs — it does no configuring of its own. So
    // configuring UART0 later resets the peripheral under a half-drained FIFO: the line being
    // printed is truncated mid-word and every line after it is lost (observed 2026-12-13, the
    // log stopped at `P5 hint: o`). Configure first, log second.
    //
    // Both halves are kept: the RX half below becomes the console, and the TX half is bound so
    // dropping it cannot deconfigure TX out from under `esp_println`.
    let (console_rx, uart_tx) = match Uart::new(peripherals.UART0, UartConfig::default()) {
        Ok(uart) => uart
            .with_tx(peripherals.GPIO1)
            .with_rx(peripherals.GPIO3)
            .split(),
        // Nothing to log with: the logger *is* the thing that failed.
        Err(_) => halt().await,
    };
    let _uart_tx = uart_tx;

    // Printed before the heap, the scheduler and the radio: if this line is missing from the
    // monitor, nothing below it ran and the problem is the console, not BLE.
    p5!("boot: esp-hal init ok (cpu 240MHz, ble_lp_clk=Xtal)");

    // 0. The node first, and for a stack reason rather than a hardware one: `Node::new` returns
    //    the whole node by value, so it exists as a temporary before it is written into the
    //    static, and that temporary is as large as the node. Built here it sits on a `main`
    //    frame that holds nothing else yet; built after `HostResources` and the GATT tables it
    //    overflows the main stack (which is what the first `p5` boot did: sp 21,856 bytes below
    //    the stack bottom, i.e. one node-sized temporary). Nothing in it touches the radio,
    //    the heap or the scheduler, so the order is free.
    node_init();
    p5!(
        "node: {} bytes of static RAM for the node (stack temporary included in that figure)",
        core::mem::size_of::<Node>()
    );

    // 1. Allocator first: the controller, the HCI transport and trouble-host all allocate.
    esp_alloc::heap_allocator!(size: HEAP_BYTES);

    // 2. Scheduler next: esp-radio's controller drives its own task through
    //    esp-radio-rtos-driver, which esp-rtos implements. TIMG0 is the tick source.
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    p5!("bitchat-cyd P5 — a bitchat node over BLE (bitchat-node + trouble-host 0.8)");
    p5!(
        "heap: {} bytes in internal DRAM (no PSRAM on this board)",
        HEAP_BYTES
    );

    // Static random address derived from the EFUSE MAC, as in `p3`: the examples hardcode one,
    // which would make every flashed build indistinguishable to a peer.
    let mac = esp_hal::efuse::base_mac_address();
    let mut addr_bytes = [0u8; 6];
    addr_bytes.copy_from_slice(mac.as_bytes());
    // A static random address has the two most significant bits set.
    addr_bytes[5] |= 0xc0;
    let address = Address::random(addr_bytes);
    stats(|s| s.self_addr = Some(address));
    p5!("hw: efuse mac={:?} ble_addr={:?}", mac.as_bytes(), address);

    // 3. Controller. `max_connections(2)` because the two roles may each hold a link; with one
    //    phone BLE refuses the second link with `Connection Already Exists`, which is why the
    //    scan side skips peers it already has a link to.
    let connector = match BleConnector::new(
        peripherals.BT,
        esp_radio::ble::Config::default().with_max_connections(CONNECTIONS_MAX as u8),
    ) {
        Ok(connector) => connector,
        Err(e) => {
            p5!("fatal: BleConnector::new failed: {:?}", e);
            halt().await
        }
    };
    // 4. HCI transport adapter: the controller is driven as an "external" controller.
    let controller: Hci = ExternalController::new(connector);
    p5!(
        "radio: BLE controller up (esp32 BTDM, max_connections={}, hci_slots={})",
        CONNECTIONS_MAX,
        HCI_SLOTS
    );

    // 5. Host stack: central + peripheral + GATT server in ONE `Stack`, which is the point —
    //    one host, one address, two roles.
    let mut resources: HostResources<DefaultPacketPool, CONNECTIONS_MAX, L2CAP_CHANNELS_MAX> =
        HostResources::new();
    let stack: BtStack<'_> = trouble_host::new(controller, &mut resources)
        .set_random_address(address)
        .build();
    let mut runner = stack.runner();
    p5!(
        "host: trouble-host 0.8 up (conns={}, l2cap_channels={})",
        CONNECTIONS_MAX,
        L2CAP_CHANNELS_MAX
    );
    p5!(
        "gatt: characteristic uuid {} (read/write/write-without-response/notify, {}-byte value — upstream's bleMaxMTU planning size, research/03 §8)",
        CHAR_UUID_STR,
        GATT_VALUE_LEN
    );

    // 6. What the node became — it was built at the top of `main` (step 0), before any task
    //    could see a frame, from the development constants at the top of this file.
    match node(|n| n.peer_id()) {
        Some(peer_id) => p5!(
            "node: peer_id={:02x?} nickname=\"{}\" (identity is a compiled-in development constant; NVS is the next step)",
            peer_id,
            NICKNAME
        ),
        None => p5!("fatal: the node was not initialised"),
    }
    p5!(
        "node: frame timestamps are boot-relative milliseconds (no RTC yet) — a stock peer's ±120 s freshness window may drop our frames (research/03 §7 point 9)"
    );
    p5!(
        "hint: open the bitchat app on the phone — the board advertises as a bitchat peer, accepts its link, and answers with a signed announce"
    );

    // 7. The console: the RX half configured at the top of `main`, so this board can originate a
    //    message and not only answer one. Its interrupts are what `into_async` installs; TX stays
    //    with `esp_println`, one owner per direction.
    let console_rx = console_rx.into_async();
    p5!("console: ready on UART0 at 115200 — type help and press enter");

    // 8. Runner + both roles + status line + console, all forever.
    let _ = join(
        runner.run_with_handler(&EVENTS),
        join(
            peripheral_role(&stack),
            join(
                central_role(&stack),
                join(status_loop(), console_loop(console_rx)),
            ),
        ),
    )
    .await;

    // Unreachable: every branch above loops forever.
    p5!("fatal: the host runner stopped; BLE is down");
    halt().await
}

/// Longest console line accepted. `dm` text is bounded by the message TLV, not by this.
const CONSOLE_LINE: usize = 320;

/// The serial console: the half of a client the board was missing.
///
/// Reads UART0 RX (GPIO3, the CH340's TX) asynchronously — `read_async` yields to the executor
/// instead of blocking it, which a polling read would do to both role loops — and turns each line
/// into a command. Commands are deliberately few: this is a bench interface, and every command is
/// another way to break a running experiment.
///
/// ```text
///   dm <text>   seal a private message to the peer of the last established session
///   status      links, MTUs, session count, clock state, who we last sessioned with
///   announce    ask both role loops to re-announce on their next tick
///   help        this list
/// ```
async fn console_loop(mut rx: UartRx<'static, esp_hal::Async>) {
    let mut line = [0u8; CONSOLE_LINE];
    let mut len = 0usize;
    let mut chunk = [0u8; 32];
    loop {
        let read = match rx.read_async(&mut chunk).await {
            Ok(0) => continue,
            Ok(read) => read,
            Err(e) => {
                p5!("console: rx error {:?}", e);
                continue;
            }
        };
        for &byte in &chunk[..read] {
            match byte {
                // `\r\n` from a terminal, `\n` from a pipe: both end a line.
                b'\r' => {}
                b'\n' => {
                    if len > 0 {
                        match core::str::from_utf8(&line[..len]) {
                            Ok(text) => console_command(text),
                            Err(_) => p5!("console: dropped a line that was not utf-8"),
                        }
                    }
                    len = 0;
                }
                _ => {
                    if len < line.len() {
                        line[len] = byte;
                        len += 1;
                    } else {
                        // Resynchronise on a newline rather than running the tail of a long line
                        // as a command.
                        p5!("console: line longer than {} bytes, dropped", CONSOLE_LINE);
                        len = 0;
                    }
                }
            }
        }
    }
}

fn console_command(text: &str) {
    let command = text.trim();
    match command {
        "" => {}
        "help" => p5!("console: dm <text> | status | announce | help"),
        "status" => console_status(),
        "announce" => {
            ANNOUNCE_AFTER_SYNC.with(|f| *f = true);
            p5!("console: announce requested — it goes out on the next tick of a live link");
        }
        _ => match command.strip_prefix("dm ") {
            Some(body) if !body.trim().is_empty() => console_dm(body),
            _ => p5!("console: unknown command {command:?} (try help)"),
        },
    }
}

fn console_status() {
    let sessions = node(|n| n.session_count()).unwrap_or(0);
    let session = LAST_SESSION.with(|slot| *slot);
    stats(|st| {
        p5!(
            "console: links central={} peripheral={} mtu={}/{} sessions={} clock={} session={:?}",
            st.central_up,
            st.peripheral_up,
            st.central_mtu,
            st.peripheral_mtu,
            sessions,
            clock_state(),
            session
        )
    });
}

/// `dm <text>`: seal a text message to the last session peer and queue it for its link.
fn console_dm(body: &str) {
    let Some((peer, role)) = LAST_SESSION.with(|slot| *slot) else {
        p5!("console: no session yet — dm needs one (watch for SESSION UP)");
        return;
    };
    // Bound to what one content TLV carries, on a character boundary so the text stays UTF-8.
    let mut end = core::cmp::min(body.len(), private_message::MAX_CONTENT);
    while end > 0 && !body.is_char_boundary(end) {
        end -= 1;
    }
    if end < body.len() {
        p5!(
            "console: text truncated to {} bytes (a content TLV holds {})",
            end,
            private_message::MAX_CONTENT
        );
    }
    let mut frame = [0u8; OUT_BUF];
    match seal_text(&peer, &body.as_bytes()[..end], &mut frame) {
        Ok(len) => {
            if queue_outbound(role, &frame[..len]) {
                p5!(
                    "console: queued a {} byte DM to {:02x?} on the {:?} link; it leaves on the next tick",
                    len,
                    peer,
                    role
                );
            } else {
                p5!("console: a frame is already queued — wait for it to leave");
            }
        }
        Err(e) => p5!("console: could not seal the DM: {:?}", e),
    }
}

/// Wait forever. Used where a failure leaves nothing sensible to do; the log line printed just
/// before is the deliverable, not a return value.
async fn halt() -> ! {
    loop {
        Timer::after(Duration::from_secs(3600)).await;
    }
}

// ---------------------------------------------------------------------------
// Peripheral role: advertise the service, accept a connection, serve it, and speak bitchat on
// it. The GAP half is `p3`'s, unchanged; the new part is that every write into our
// characteristic is one frame for the node, and every reply leaves as a notification.
// ---------------------------------------------------------------------------

async fn peripheral_role(stack: &BtStack<'_>) {
    let server = match Server::new_with_config(GapConfig::default("bitchat-p5")) {
        Ok(server) => server,
        Err(e) => {
            p5!("fatal: GATT server build failed: {}", e);
            halt().await
        }
    };
    let mut peripheral = stack.peripheral();

    // 31-byte legacy advertisement: flags (3 bytes) + complete 128-bit service list (18
    // bytes) = 21 bytes. bitchat's own advertisement carries only the service UUID and no
    // local name, which is exactly why it fits (research/03 §7 point 1).
    let mut adv_data = [0u8; 31];
    let adv_len = match AdStructure::encode_slice(
        &[
            AdStructure::Flags(LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED),
            AdStructure::CompleteServiceUuids128(&[SERVICE_UUID_LE]),
        ],
        &mut adv_data,
    ) {
        Ok(len) => len,
        Err(e) => {
            p5!("fatal: adv data encoding failed: {:?}", e);
            halt().await
        }
    };
    p5!(
        "gap: service uuid {} (bitchat mainnet, 128-bit), adv payload {} of 31 bytes",
        SERVICE_UUID_STR,
        adv_len
    );

    let packet_handle = server.bitchat.packet.handle;
    let cccd_handle = packet_handle + 1;

    loop {
        // Advertise only while no link is up. While the central role holds a link to the
        // phone, our advertisement makes the phone's scanner re-discover us as a peripheral
        // candidate, and its connection scheduler answers a re-discovered, already-connected
        // peer with `cancelStaleConnection` (upstream BLEConnectionScheduler.swift:138), which
        // recycles the central link every ~15-30 s (bring-up log §6y: peripheral-role links
        // were never dropped, central-role links were terminated 5-9 times per run). Not
        // advertising while linked keeps the link stable.
        while links_up() > 0 {
            Timer::after(Duration::from_millis(500)).await;
        }

        let advertiser = match peripheral
            .advertise(
                &AdvertisementParameters::default(),
                Advertisement::ConnectableScannableUndirected {
                    adv_data: &adv_data[..adv_len],
                    scan_data: &[],
                },
            )
            .await
        {
            Ok(advertiser) => advertiser,
            Err(e) => {
                p5!("adv: start failed: {:?}; retrying in 1s", e);
                Timer::after(Duration::from_secs(1)).await;
                continue;
            }
        };
        p5!("adv: advertising, connectable (PEER: this board is discoverable now)");

        // Wait for a connection, re-checking the link count twice a second: if the central
        // side dials the phone while we are advertising, the timer branch wins, the accept
        // future is dropped and with it the advertiser (`accept` consumes it and `Drop`
        // cancels advertising), so we stop being discoverable for the life of that link.
        let connection = match select(
            advertiser.accept(),
            Timer::after(Duration::from_millis(500)),
        )
        .await
        {
            Either::First(Ok(connection)) => connection,
            Either::First(Err(e)) => {
                p5!("adv: accept ended: {:?}; re-advertising", e);
                continue;
            }
            Either::Second(_) => {
                if links_up() > 0 {
                    p5!(
                        "adv: a link came up while advertising — advertiser dropped so the phone does not recycle the link"
                    );
                }
                continue;
            }
        };
        let peer = connection.peer_address();
        mark_linked(peer);
        let links = set_link(LinkRole::Peripheral, true, connection.att_mtu());
        p5!(
            "link up: role=peripheral peer={:?} mtu={} (ATT default until the peer exchanges) links={}",
            peer,
            connection.att_mtu(),
            links
        );
        link_summary(links);

        let conn = match connection.with_attribute_server(&server) {
            Ok(conn) => conn,
            Err(e) => {
                p5!("gatt: attaching the server to the link failed: {:?}", e);
                set_link(LinkRole::Peripheral, false, 0);
                unmark_linked(peer);
                continue;
            }
        };

        // Per-link buffers. They live in this role's future for the whole link, which is what
        // makes "one frame per write" possible without a queue: the notify that answers a
        // write is sent from this task before the next write is looked at.
        let mut frame = [0u8; FRAME_BUF];
        let mut out = [0u8; OUT_BUF];

        // Our announce, built once per link (it carries a timestamp).
        let mut announce = [0u8; ANNOUNCE_BUF];
        let mut announce_len = announce_frame(&mut announce).unwrap_or(0);
        let mut announce_pending = announce_len > 0;
        let mut announce_waiting_logged = false;
        let mut since_ms: u32 = 0;

        // 0, not the current MTU: the exchange may already have happened by now (the phone sends
        // ATT_EXCHANGE_MTU_REQ right after subscribing), and seeding this with the live value
        // means the `mtu != mtu_seen` branch below never fires — which is exactly why every
        // `p5` status line said `peripheral=up(mtu=23)` on a link whose MTU was 251.
        let mut mtu_seen = 0;

        let reason = loop {
            let mtu = conn.raw().att_mtu();
            // The ATT MTU only moves when the *peer* sends ATT_EXCHANGE_MTU_REQ, and
            // trouble-host 0.8 raises no event for that exchange, so it is re-read on every
            // tick rather than waited for (`p3`'s note; its log shows the phone exchanging
            // immediately after subscribing).
            if mtu != mtu_seen {
                mtu_seen = mtu;
                set_mtu(LinkRole::Peripheral, mtu);
                p5!(
                    "mtu: peripheral link negotiated att_mtu={} (one notification carries {} value bytes)",
                    mtu,
                    write_limit(mtu)
                );
                // A changed MTU means the exchange finished: retry the announce.
                announce_pending = true;
                announce_waiting_logged = false;
            }

            // Announce as soon as the link can carry it. At the ATT default (23) the value is
            // 20 bytes and our ~169-byte announce does not fit, so the first pass waits.
            if announce_pending {
                if announce_len <= write_limit(mtu) {
                    announce_pending = false;
                    p5!(
                        "announce: sending our signed announce to {:?} as a notification ({} bytes, att_mtu={})",
                        peer,
                        announce_len,
                        mtu
                    );
                    if send_peripheral(&server, stack, mtu, &announce[..announce_len]).await {
                        stats(|s| s.announces += 1);
                    }
                } else if !announce_waiting_logged {
                    announce_waiting_logged = true;
                    p5!(
                        "announce: waiting for the ATT MTU exchange (att_mtu={} carries {} value bytes, the announce is {})",
                        mtu,
                        write_limit(mtu),
                        announce_len
                    );
                }
            }

            // A frame the mesh asked us to forward, parked by the central link's task. It is
            // taken into `frame` because the previous frame has already been fully handled
            // (this runs before the next `conn.next()`), which saves a second 528-byte buffer
            // in a future that is storage, not stack.
            if let Some(len) = relay_take(LinkRole::Peripheral, &mut frame) {
                p5!(
                    "relay: sending {} bytes parked by the central link as a notification",
                    len
                );
                if send_peripheral(&server, stack, mtu, &frame[..len]).await {
                    stats(|s| s.relay_forwarded += 1);
                }
            }

            let event = select(conn.next(), Timer::after(POLL_PERIOD)).await;
            let event = match event {
                Either::First(event) => event,
                // The tick is where the announce cadence lives: the link is idle otherwise, so
                // a timer is the only thing that moves it (see `ANNOUNCE_PERIOD`).
                Either::Second(()) => {
                    since_ms += POLL_PERIOD.as_millis() as u32;
                    // The cadence, or the peer's clock having just become known: the frame built
                    // before that stamp carried our uptime, which a stock peer drops.
                    let clock_known = take_announce_after_sync();
                    if since_ms >= ANNOUNCE_PERIOD.as_millis() as u32 || clock_known {
                        since_ms = 0;
                        let why = if clock_known {
                            "the peer's clock is now known"
                        } else {
                            "the cadence"
                        };
                        match announce_frame(&mut announce) {
                            Some(len) => {
                                announce_len = len;
                                announce_pending = true;
                                announce_waiting_logged = false;
                                p5!("announce: refreshing ours ({} bytes, {})", len, why);
                            }
                            None => p5!("announce: refresh could not be built; will retry"),
                        }
                    }
                    continue;
                }
            };

            match event {
                GattConnectionEvent::Disconnected { reason } => break reason,
                GattConnectionEvent::Gatt { event } => {
                    let mut handle = 0u16;
                    let mut offset = 0usize;
                    let mut len = 0usize;
                    let mut overlong = 0usize;
                    match &event {
                        GattEvent::Write(write) => {
                            handle = write.handle();
                            write.with_data(|write_offset, data| {
                                offset = write_offset;
                                len = core::cmp::min(data.len(), frame.len());
                                overlong = data.len() - len;
                                if write_offset == 0 {
                                    frame[..len].copy_from_slice(&data[..len]);
                                }
                                stats(|s| {
                                    s.gatt_writes += 1;
                                    s.gatt_write_bytes += data.len() as u32;
                                });
                            });
                            p5!(
                                "gatt: write handle=0x{:04x} offset={} len={} bitchat_char={}",
                                handle,
                                offset,
                                len,
                                yes_no(handle == packet_handle)
                            );
                        }
                        GattEvent::Read(read) => {
                            p5!("gatt: read handle=0x{:04x}", read.handle());
                        }
                        GattEvent::NotAllowed(other) => {
                            p5!("gatt: request not allowed handle=0x{:04x}", other.handle());
                        }
                        GattEvent::Other(_other) => {
                            // OtherEvent exposes no handle accessor in trouble-host 0.8;
                            // accepting it is what matters (the phone's ATT_EXCHANGE_MTU_REQ
                            // lands here, `p3`'s log shows it).
                            p5!("gatt: other request (no handle accessor in trouble-host 0.8)");
                        }
                    }
                    // Always answer: an unanswered ATT request stalls the peer's stack
                    // (trouble-host's own example does the same).
                    match event.accept() {
                        Ok(reply) => reply.send().await,
                        Err(e) => p5!("gatt: could not reply: {:?}", e),
                    }

                    if handle == packet_handle {
                        if overlong > 0 {
                            p5!(
                                "rx: write of {} bytes is longer than the {} byte frame buffer — dropped rather than truncated into a bad frame",
                                len + overlong,
                                frame.len()
                            );
                        } else if offset != 0 {
                            p5!(
                                "rx: write with offset {} — a frame is one write (research/03 §7 point 4); ignored",
                                offset
                            );
                        } else if len == 0 {
                            p5!("rx: empty write on the bitchat characteristic, ignored");
                        } else {
                            p5!("rx: {} bytes from {:?} (peripheral link)", len, peer);
                            stats(|s| s.frames_in += 1);
                            match node_on_frame(&mut frame, len, &mut out, LinkRole::Peripheral) {
                                Action::Reply(n) => {
                                    send_peripheral(&server, stack, mtu, &out[..n]).await;
                                }
                                Action::Relay(n) => {
                                    forward_or_park(LinkRole::Peripheral, &frame[..n]);
                                }
                                Action::Nothing => {}
                            }
                            if SESSION_JUST_UP.with(|f| core::mem::replace(&mut *f, false)) {
                                drain_stash_here!(
                                    LinkRole::Peripheral,
                                    reply = send_peripheral(&server, stack, mtu, reply)
                                );
                            }
                            // A frame the console queued for this link.
                            if let Some(out) = take_outbound(LinkRole::Peripheral) {
                                p5!(
                                    "console: sending a {} byte frame on the peripheral link",
                                    out.len
                                );
                                let _ = send_peripheral(&server, stack, mtu, &out.bytes[..out.len])
                                    .await;
                            }
                        }
                    } else if handle == cccd_handle {
                        // The CCCD (value handle + 1). A 2-byte write is subscribe or
                        // unsubscribe; `p3`'s log shows the phone writing exactly this first
                        // (handle 0x000a, len 2), which is also the moment our own announce can
                        // actually reach it — trouble-host's notify() reports success even when
                        // nobody is subscribed.
                        // The CCCD is a little-endian u16: 0x0001 (notify) arrives as
                        // [0x01, 0x00], so the *first* byte is the one that carries the bit.
                        // Reading `frame[1]` reported "subscribed=no" for a phone that had
                        // just subscribed, which is what the first `p5` run logged.
                        let bits = if len == 2 {
                            u16::from_le_bytes([frame[0], frame[1]])
                        } else {
                            0
                        };
                        let subscribed = bits & 0x0001 != 0;
                        p5!(
                            "gatt: peer {:?} wrote the CCCD ({} bytes) subscribed={} (a subscription re-sends our announce)",
                            peer,
                            len,
                            yes_no(subscribed)
                        );
                        if subscribed {
                            announce_pending = announce_len > 0;
                            announce_waiting_logged = false;
                        }
                    } else {
                        p5!(
                            "gatt: write to handle 0x{:04x} is not the bitchat characteristic (0x{:04x})",
                            handle,
                            packet_handle
                        );
                    }
                }
                GattConnectionEvent::DataLengthUpdated {
                    max_tx_octets,
                    max_rx_octets,
                    ..
                } => {
                    p5!(
                        "link: data length updated (peripheral) tx_octets={} rx_octets={}",
                        max_tx_octets,
                        max_rx_octets
                    );
                }
                GattConnectionEvent::ConnectionParamsUpdated {
                    conn_interval,
                    peripheral_latency,
                    supervision_timeout,
                } => {
                    p5!(
                        "link: conn params (peripheral) interval={:?} latency={} timeout={:?}",
                        conn_interval,
                        peripheral_latency,
                        supervision_timeout
                    );
                }
                GattConnectionEvent::PhyUpdated { tx_phy, rx_phy } => {
                    p5!("link: phy (peripheral) tx={:?} rx={:?}", tx_phy, rx_phy);
                }
                GattConnectionEvent::RequestConnectionParams(request) => {
                    // Accept whatever the peer asked for; this firmware is about frames, not
                    // link policy. (Only a central receives this, but matching it keeps the arm
                    // honest if that changes.)
                    match request.accept(None, stack).await {
                        Ok(()) => p5!("link: accepted peer connection-param request"),
                        Err(e) => p5!("link: connection-param accept failed: {:?}", e),
                    }
                }
                _ => {
                    // GattConnectionEvent has no Debug impl in 0.8, so this arm cannot print the
                    // payload (subrating/frame-space/rate events land here).
                    p5!("link: event (peripheral) (unprintable in trouble-host 0.8)");
                }
            }
        };

        let links = set_link(LinkRole::Peripheral, false, 0);
        unmark_linked(peer);
        stats(|s| s.disconnects += 1);
        p5!(
            "link down: role=peripheral peer={:?} reason={:?} links={}",
            peer,
            reason,
            links
        );
    }
}

// ---------------------------------------------------------------------------
// Central role: scan for the service, connect to the first match, discover the peer's
// characteristic, subscribe, announce, and pump frames both ways. The scan/connect half is
// `p3`'s; the GATT client half is new, and it is what makes this a peer rather than a
// listener — research/03 §8: "a Notify-only peripheral cannot be messaged by an iOS central".
// ---------------------------------------------------------------------------

async fn central_role(stack: &BtStack<'_>) {
    let mut central = stack.central();

    // Continuous scan while advertising: the two together were `p3`'s question, and the answer
    // on this board was yes.
    let scan_config = ScanConfig {
        active: false,
        phys: PhySet::M1,
        interval: Duration::from_millis(100),
        window: Duration::from_millis(100),
        timeout: Duration::from_secs(0),
        filter_duplicates: FilterDuplicates::Enabled,
        filter_accept_list: &[],
    };

    loop {
        let mut scanner = Scanner::new(&mut central);
        let session = match scanner.scan(&scan_config).await {
            Ok(session) => session,
            Err(e) => {
                p5!("scan: start failed: {:?}; retrying in 1s", e);
                Timer::after(Duration::from_secs(1)).await;
                continue;
            }
        };
        p5!("scan: scanning for the bitchat service (1M phy, 100% duty, dup filter on)");

        // Wait for the event handler to queue a match. The handler runs inside the host runner
        // task, so this polls shared state instead of adding a channel.
        let candidate = loop {
            if let Some(candidate) = stats(|s| s.candidate) {
                break candidate;
            }
            Timer::after(POLL_PERIOD).await;
        };

        // Stop scanning before connecting: the controller needs the scan off to start an
        // initiator, and saying so beats letting the controller do it silently.
        session.stop().await;
        p5!("scan: stopped to connect to {:?}", candidate);

        let connect_config = ConnectConfig {
            scan_config: ScanConfig {
                active: false,
                filter_accept_list: &[candidate],
                phys: PhySet::M1,
                interval: Duration::from_millis(100),
                window: Duration::from_millis(100),
                timeout: Duration::from_secs(0),
                filter_duplicates: FilterDuplicates::Disabled,
            },
            connect_params: RequestedConnParams::default(),
        };

        match central.connect(&connect_config).await {
            Ok(conn) => {
                let peer = conn.peer_address();
                let role = conn.role();
                stats(|s| {
                    s.connects += 1;
                    s.candidate = None;
                });
                mark_linked(peer);
                let links = set_link(LinkRole::Central, true, conn.att_mtu());
                p5!(
                    "link up: role=central peer={:?} our_role={:?} mtu={} (before the exchange) links={}",
                    peer,
                    role,
                    conn.att_mtu(),
                    links
                );
                link_summary(links);

                let remote_terminated = serve_central_link(stack, &conn).await;

                let links = set_link(LinkRole::Central, false, 0);
                unmark_linked(peer);
                stats(|s| s.disconnects += 1);
                p5!("link down: role=central peer={:?} links={}", peer, links);
                if remote_terminated {
                    // The phone terminated a link on which it was the peripheral — observed
                    // every ~25-30 s while we dial it (`docs/bringup-log.md` §6z). Links in
                    // the other role (the phone connects to us) were never dropped, so do
                    // not race it back: pause dialing for a few seconds while the peripheral
                    // role advertises (links == 0), which lets the phone connect to us.
                    p5!(
                        "link down: remote terminated — pausing dialing 8s so the phone can connect to us (peripheral-role links are the stable ones); advertising meanwhile"
                    );
                    Timer::after(Duration::from_secs(8)).await;
                }
            }
            Err(e) => {
                stats(|s| {
                    s.connect_failures += 1;
                    // Drop the candidate so the next match can be tried: a peer that refuses us
                    // should not be retried forever.
                    s.candidate = None;
                });
                if is_linked(candidate) {
                    p5!(
                        "connect: {:?} is already linked in the other role — one ACL per peer, not a dual-role result",
                        candidate
                    );
                } else {
                    p5!("connect: failed to {:?}: {:?}", candidate, e);
                }
                // Cooldown, so a peer that refuses us is retried at a readable rate.
                Timer::after(Duration::from_secs(5)).await;
            }
        }
    }
}

/// The GATT client half of one central link: discover, subscribe, announce, then pump until the
/// link is gone.
///
/// Everything here needs a *discovered* characteristic, and that is not a workaround: the value
/// handle is what `write_handle` takes (research/03 §7 point 3 — each side writes into the
/// other's characteristic), and `subscribe` needs the CCCD handle from the same discovery.
/// trouble-host 0.8 exposes both (`services_by_uuid`, `characteristic_by_uuid`, `subscribe`),
/// so nothing is missing for this direction; when a file transfer needs the throughput the
/// switch is `write_handle_without_response`.
async fn serve_central_link(stack: &BtStack<'_>, conn: &Connection<'_, DefaultPacketPool>) -> bool {
    let peer = conn.peer_address();

    // The client also performs the ATT MTU exchange (`GattClient::new`), which is why the
    // central link's MTU only becomes known here: it requests the packet pool's MTU minus the
    // 4-byte L2CAP header (`P::MTU - 4` = 247 on this build) and the peer grants the smaller
    // of the two, where a peripheral link can reach 251 (`p3` measured that one). **This
    // direction has never been measured on hardware**: `p3`'s connect attempts all failed with
    // `Connection Already Exists`, so 247/251 here is arithmetic from the pool's configuration,
    // not an observation — the `mtu: central link ...` line is what would settle it.
    let client = match Client::new(stack, conn).await {
        Ok(client) => client,
        Err(e) => {
            p5!("gatt: client setup on the central link failed: {:?}", e);
            conn.disconnect();
            return false;
        }
    };
    let mtu = conn.att_mtu();
    p5!(
        "gatt: client up on the central link, att_mtu={} (one write carries {} value bytes)",
        mtu,
        write_limit(mtu)
    );

    let mut frame = [0u8; FRAME_BUF];
    let mut out = [0u8; OUT_BUF];
    // Reused for the announce cadence (see `ANNOUNCE_PERIOD`), so a refresh costs no new future.
    let mut since_ms: u32 = 0;

    // The client's `task()` routes every GATT PDU — the responses to discovery, the
    // subscribe, the notifications and our own write confirmations. It therefore has to be
    // polled *while* the discovery below runs, not after it: awaiting `services_by_uuid` with
    // nobody polling the task is a deadlock, and it is what the fifth `p5` run did (log ends at
    // `client up`, no characteristic, no announce, no error — an await that can never wake).
    let task = client.task();
    // The client's `task()` routes ATT client PDUs: the responses to discovery, the subscribe,
    // notifications, and the confirmations of our own writes. It has to be polled *while* the
    // discovery below runs, not after it — the fifth `p5` run awaited `services_by_uuid` with
    // nobody polling the task, and the log ends with `client up` and then
    // `service discovery failed on the central link: BleHost(Timeout)` thirty seconds later.
    let serve = async {
        let service = match client
            .services_by_uuid(&Uuid::new_long(SERVICE_UUID_LE))
            .await
        {
            Ok(services) => match services.first().cloned() {
                Some(service) => service,
                None => {
                    p5!(
                        "gatt: peer {:?} advertises the bitchat service but does not expose it — cannot be messaged",
                        peer
                    );
                    conn.disconnect();
                    return false;
                }
            },
            Err(e) => {
                p5!(
                    "gatt: service discovery failed on the central link: {:?}",
                    e
                );
                conn.disconnect();
                return false;
            }
        };

        let characteristic = match client
            .characteristic_by_uuid::<[u8]>(&service, &Uuid::new_long(CHAR_UUID_LE))
            .await
        {
            Ok(characteristic) => characteristic,
            Err(e) => {
                p5!(
                    "gatt: peer {:?} has no characteristic {} — not a bitchat peer ({:?})",
                    peer,
                    CHAR_UUID_STR,
                    e
                );
                conn.disconnect();
                return false;
            }
        };
        let handle = characteristic.handle;
        let writable = characteristic.props.any(&[
            CharacteristicProp::Write,
            CharacteristicProp::WriteWithoutResponse,
        ]);
        let notifies = characteristic.props.any(&[CharacteristicProp::Notify]);
        p5!(
            "gatt: peer characteristic handle=0x{:04x} props=0x{:02x} writable={} notifies={}",
            handle,
            characteristic.props.to_raw(),
            yes_no(writable),
            yes_no(notifies)
        );
        if !writable {
            // Say what is missing instead of pretending to send: an ATT server rejects writes to a
            // characteristic that declares neither write property.
            p5!(
                "gatt: the peer's characteristic declares neither write nor write-without-response — nothing can be sent to it (research/03 §2.1 says a bitchat peer declares both)"
            );
        }
        if !notifies {
            p5!(
                "gatt: the peer's characteristic declares no notify — inbound frames cannot arrive on this link"
            );
        }

        // Subscribe: writes the CCCD, so the peer starts notifying us (research/03 §7 point 3, and
        // §8: iOS fires its announce shortly after a central subscribes).
        let mut listener = match client.subscribe(&characteristic, false).await {
            Ok(listener) => {
                p5!("gatt: subscribed to the peer's characteristic (CCCD written)");
                listener
            }
            Err(e) => {
                p5!(
                    "gatt: subscribe failed on the central link: {:?} — inbound frames will not arrive",
                    e
                );
                conn.disconnect();
                return false;
            }
        };

        // Our announce, as a write into the peer's characteristic.
        //
        // This was briefly held back, to test whether a stock app's per-central write buffer
        // gets stuck on a frame it cannot complete and then silently eats everything after it.
        // The answer came back in one run: with the announce held back, the app stopped listing
        // this board at all — an RSR-marked sync reply is *not* how a peer learns who we are.
        // The stuck-buffer theory is therefore untested rather than disproved, but it is not
        // worth being invisible for (`docs/bringup-log.md` §6q).
        let announce_wanted = true;
        let mut announce = [0u8; ANNOUNCE_BUF];
        match announce_frame(&mut announce) {
            Some(len) if !announce_wanted => {
                p5!(
                    "announce: holding ours back ({} bytes) — the link's first frame should be an XX reply, not an announce",
                    len
                );
            }
            Some(len) => {
                p5!(
                    "announce: sending our signed announce to {:?} as a write to handle 0x{:04x} ({} bytes, att_mtu={})",
                    peer,
                    handle,
                    len,
                    mtu
                );
                if send_central(&client, handle, mtu, &announce[..len]).await {
                    stats(|s| s.announces += 1);
                }
            }
            None => p5!("announce: could not be built for the central link"),
        }

        // Seeded with 0 for the reason given in the peripheral loop: at this point the exchange
        // has usually already finished, so anything else hides the very change it watches for.
        let mut mtu_seen = 0;
        loop {
            let mtu = conn.att_mtu();
            if mtu != mtu_seen {
                let first = mtu_seen == 0;
                mtu_seen = mtu;
                set_mtu(LinkRole::Central, mtu);
                // The first read is the ATT default whenever the peer has not exchanged yet, and
                // announcing that as a negotiation would be a lie.
                if !first || mtu > 23 {
                    p5!(
                        "mtu: central link negotiated att_mtu={} (one write carries {} value bytes)",
                        mtu,
                        write_limit(mtu)
                    );
                }
            }

            // Taken into `frame` for the same reason as in the peripheral role: it is free at
            // this point in the loop, and a second buffer would grow a static future.
            if let Some(len) = relay_take(LinkRole::Central, &mut frame) {
                p5!(
                    "relay: sending {} bytes parked by the peripheral link as a write",
                    len
                );
                if send_central(&client, handle, mtu, &frame[..len]).await {
                    stats(|s| s.relay_forwarded += 1);
                }
            }

            let event = select3(conn.next(), listener.next(), Timer::after(POLL_PERIOD)).await;
            match event {
                Either3::First(ConnectionEvent::Disconnected { reason }) => {
                    p5!(
                        "link down: role=central peer={:?} reason={:?}",
                        peer,
                        reason
                    );
                    return true;
                }
                Either3::First(other) => log_central_event(other),
                Either3::Second(notification) => {
                    if notification.is_indication() {
                        // We subscribed to notifications, so an indication is the peer's choice,
                        // not ours; answer it or its stack stalls.
                        p5!(
                            "rx: indication from {:?} (we asked for notifications)",
                            peer
                        );
                        if let Err(e) = client.confirm_indication().await {
                            p5!("rx: confirming the indication failed: {:?}", e);
                        }
                    }
                    let data: &[u8] = notification.as_ref();
                    let len = core::cmp::min(data.len(), frame.len());
                    frame[..len].copy_from_slice(&data[..len]);
                    let overlong = data.len() - len;
                    if notification.handle() != handle {
                        p5!(
                            "rx: notification for handle 0x{:04x}, not the bitchat characteristic (0x{:04x})",
                            notification.handle(),
                            handle
                        );
                    } else if overlong > 0 {
                        // Cannot happen with today's sizes and is kept as a guard: trouble-host
                        // copies a notification into a fixed buffer of its own (NOTIF_MTU =
                        // packet pool MTU - 7 when the pool is fixed, i.e. 244 here), which is
                        // smaller than `FRAME_BUF`, so raising NOTIF_MTU later is the only way to
                        // reach this — and then a truncated frame must be dropped, not parsed.
                        p5!(
                            "rx: notification of {} bytes is longer than the {} byte frame buffer — dropped",
                            len + overlong,
                            frame.len()
                        );
                    } else if len == 0 {
                        p5!("rx: empty notification, ignored");
                    } else {
                        p5!("rx: {} bytes notified by {:?} (central link)", len, peer);
                        stats(|s| s.frames_in += 1);
                        match node_on_frame(&mut frame, len, &mut out, LinkRole::Central) {
                            Action::Reply(n) => {
                                send_central(&client, handle, mtu, &out[..n]).await;
                            }
                            Action::Relay(n) => {
                                forward_or_park(LinkRole::Central, &frame[..n]);
                            }
                            Action::Nothing => {}
                        }
                        if SESSION_JUST_UP.with(|f| core::mem::replace(&mut *f, false)) {
                            drain_stash_here!(
                                LinkRole::Central,
                                reply = send_central(&client, handle, mtu, reply)
                            );
                        }
                        // A frame the console queued for this link.
                        if let Some(out) = take_outbound(LinkRole::Central) {
                            p5!(
                                "console: sending a {} byte frame on the central link",
                                out.len
                            );
                            let _ = send_central(&client, handle, mtu, &out.bytes[..out.len]).await;
                        }
                    }
                }
                // The tick: announce cadence, for the same reason as in the peripheral loop —
                // a peer expires what it stops hearing, and the announce built before the
                // first inbound stamp carries our uptime.
                Either3::Third(()) => {
                    since_ms += POLL_PERIOD.as_millis() as u32;
                    // Cadence, or the peer's clock having just become known — the announce sent
                    // before the first inbound stamp carries our uptime and is dropped.
                    let clock_known = take_announce_after_sync();
                    if since_ms >= ANNOUNCE_PERIOD.as_millis() as u32 || clock_known {
                        since_ms = 0;
                        let why = if clock_known {
                            "the peer's clock is now known"
                        } else {
                            "the cadence"
                        };
                        match announce_frame(&mut announce) {
                            Some(len) => {
                                p5!(
                                    "announce: refreshing ours to {:?} ({} bytes, {})",
                                    peer,
                                    len,
                                    why
                                );
                                if send_central(&client, handle, mtu, &announce[..len]).await {
                                    stats(|s| s.announces += 1);
                                }
                            }
                            None => p5!("announce: refresh could not be built; will retry"),
                        }
                    }
                    continue;
                }
            }
        }
    };

    // `join` yields (Result, bool) — the client's task result is logged rather than
    // propagated, because either way the link is over and the scan loop starts again; the
    // bool says whether the *remote* ended it, which the caller uses to pause re-dialing.
    let (client_result, remote_terminated) = join(task, serve).await;
    if let Err(e) = client_result {
        p5!("gatt: the client task ended: {:?}", e);
    }
    remote_terminated
}

/// Log the central link's non-frame events the way `p3` did.
fn log_central_event(event: ConnectionEvent) {
    match event {
        ConnectionEvent::DataLengthUpdated {
            max_tx_octets,
            max_rx_octets,
            ..
        } => p5!(
            "link: data length updated (central) tx_octets={} rx_octets={}",
            max_tx_octets,
            max_rx_octets
        ),
        ConnectionEvent::ConnectionParamsUpdated {
            conn_interval,
            peripheral_latency,
            supervision_timeout,
        } => p5!(
            "link: conn params (central) interval={:?} latency={} timeout={:?}",
            conn_interval,
            peripheral_latency,
            supervision_timeout
        ),
        ConnectionEvent::PhyUpdated { tx_phy, rx_phy } => {
            p5!("link: phy (central) tx={:?} rx={:?}", tx_phy, rx_phy);
        }
        // ConnectionEvent has no Debug impl in trouble-host 0.8. `Disconnected` never reaches
        // here: the serve loop matches it first, because it has to leave.
        _ => p5!("link: event (central) (unprintable in trouble-host 0.8)"),
    }
}

/// Build our signed announce into `out`, returning its length.
///
/// The signing preimage is a 2 KB scratch buffer and it is only touched here, so it lives in
/// this function's frame instead of in a role task's future. `unwrap_or(0)` at the call sites
/// turns a failure into "no announce", which the log then says out loud.
/// Our announce as a sync *response*: `isRSR` set, `ttl = 0`, or a stock peer rejects it.
fn announce_rsr_frame(out: &mut [u8]) -> Option<usize> {
    let mut preimage = [0u8; signing::MAX_PREIMAGE_LEN];
    let now_ms = wall_ms();
    match node(|n| n.announce_rsr(now_ms, &mut preimage, out)) {
        Some(Ok(len)) => Some(len),
        Some(Err(e)) => {
            p5!("sync: the RSR announce could not be built: {:?}", e);
            None
        }
        None => {
            p5!("sync: the node is not initialised");
            None
        }
    }
}

fn announce_frame(out: &mut [u8]) -> Option<usize> {
    let mut preimage = [0u8; signing::MAX_PREIMAGE_LEN];
    // The peer's time, not our uptime: `research/03` §7 point 9 has a stock peer drop stamps
    // more than 120 s from its own clock, so an uptime-stamped announce is invisible to the
    // brand-new peer that has not stamped a frame for us yet — and once it has, this is right.
    let now_ms = wall_ms();
    match node(|n| n.announce(now_ms, &mut preimage, out)) {
        Some(Ok(len)) => Some(len),
        Some(Err(e)) => {
            p5!("announce: build failed: {:?}", e);
            None
        }
        None => {
            p5!("announce: the node is not initialised");
            None
        }
    }
}

/// Forward a frame the mesh relayed: park it for the other link, or say why not.
///
/// With one board and one phone there is never a second link (`docs/STATUS.md` §3), so the
/// useful output here is the line that says so — a dropped relay is a fact about the setup, not
/// a bug in this firmware.
fn forward_or_park(from: LinkRole, bytes: &[u8]) {
    let to = from.other();
    if stats(|s| s.up(to)) {
        relay_park(to, bytes);
        p5!(
            "relay: {} bytes parked for the {} link (arrived on the {} link)",
            bytes.len(),
            to.as_str(),
            from.as_str()
        );
    } else {
        stats(|s| s.relay_dropped += 1);
        p5!(
            "relay: no {} link to forward {} bytes to (one peer = one link, docs/STATUS.md §3); dropped",
            to.as_str(),
            bytes.len()
        );
    }
}

/// Print the link count after every change, and say plainly what one link means.
///
/// With one board and one phone there is exactly one peer, so `links` can only be 0 or 1 here;
/// 2 would mean the controller holds a central and a peripheral link at once, which only a
/// second peer can show — and would make the relay path live.
fn link_summary(links: u8) {
    if links >= 2 {
        p5!(
            "dual-role: central and peripheral links are up at the same time ({} links) — relay between them is now possible",
            links
        );
    } else {
        p5!(
            "links: {} up (one peer = one link; a second link needs a second peer, which this setup does not have)",
            links
        );
    }
}

// ---------------------------------------------------------------------------
// Periodic status line: `p3`'s transport counters plus what the node has seen.
// ---------------------------------------------------------------------------

async fn status_loop() {
    let start = Instant::now();
    loop {
        Timer::after(STATUS_PERIOD).await;
        // Age the peer table out on the same beat as the status line. A stock peer stops
        // announcing when it goes away, and an entry that is never expired would keep a stale
        // key in the table that a later announce from a different device could be checked
        // against. The window is the mesh's own rule; the transport only has to call it, once,
        // with the clock it already passes to `on_frame`.
        if let Some(gone) = node(|n| n.expire_peers(boot_ms()))
            && gone > 0
        {
            p5!("peer: {} stale entr(y/ies) expired", gone);
        }
        let s = snapshot();
        let heap = esp_alloc::HEAP.stats();
        // `bitchat_mesh::Stats` is not named here (the firmware does not depend on that crate),
        // so the fields are pulled out by pattern and the dependency graph stays as it is.
        // `unverifiable` is the crate's name for "signed by a peer we hold no key for".
        let (frames, verified, bad_sigs, unverifiable, sessions) =
            match node(|n| (n.stats(), n.session_count())) {
                Some((node_stats, sessions)) => (
                    node_stats.frames,
                    node_stats.verified,
                    node_stats.bad_signatures,
                    node_stats.unverifiable,
                    sessions,
                ),
                None => (0, 0, 0, 0, 0),
            };
        p5!(
            "status t={}s clock={}(offset={}ms) links={} (peak={}) central={}(mtu={}) peripheral={}(mtu={}) connects={} fails={} disconnects={} adv_seen={} adv_match={} linked_skips={} gatt_writes={} gatt_bytes={} pkts_completed={} node(frames={} verified={} bad_signatures={} unverified={} sessions={} inflated={}) rx_frames={} tx(writes={} fragments={} announces={}) relay(parked={} forwarded={} dropped={}) heap_used={}/{}",
            start.elapsed().as_secs(),
            clock_state(),
            clock_offset_ms(),
            s.links,
            s.peak_links,
            if s.central_up { "up" } else { "down" },
            s.central_mtu,
            if s.peripheral_up { "up" } else { "down" },
            s.peripheral_mtu,
            s.connects,
            s.connect_failures,
            s.disconnects,
            s.adv_reports,
            s.adv_matches,
            s.linked_skips,
            s.gatt_writes,
            s.gatt_write_bytes,
            s.packets_completed,
            frames,
            verified,
            bad_sigs,
            unverifiable,
            sessions,
            node(|n| n.inflated_count()).unwrap_or(0),
            s.frames_in,
            s.frames_out,
            s.fragments_out,
            s.announces,
            s.relay_parked,
            s.relay_forwarded,
            s.relay_dropped,
            heap.current_usage,
            heap.size,
        );
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // Never leave the owner guessing whether a hang was a panic: this line is the difference
    // between "the RF is broken" and "our code panicked".
    p5!("panic: {info}");
    loop {}
}
