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
//! * **The peripheral role serves two links** ([`SLOTS`]): the peer that dials us first takes slot 0
//!   and, while that one is being served, the role advertises once more and serves a second peer on
//!   slot 1. That is what lets a board hold the phone *and* the other board at once, the 3-device
//!   mesh, and it is also why every send on a peripheral link goes through
//!   `Characteristic::notify_raw` on that link's own `GattConnection` rather than
//!   `AttributeServer::notify`, which would notify *every* subscribed peer. The central role still
//!   serves one link at a time. A relay is parked for the first up slot of the other role
//!   (`Stats::relay_target`), and with only one peer in the room `Action::Relay` still only ever
//!   reaches the "no other link" line; `bitchat-node` reports an announce or a public message that
//!   is for us as `Peer`/`Public` without a relay instruction, so those are not flooded even when a
//!   link exists.
//! * **Identity is derived from the board's MAC** (see [`BOARDS`]): the same binary gives each
//!   bench board its own nickname, peer ID, key pair and touch calibration. It used to be
//!   compiled in and overridden per build, which on 2026-12-14 flashed both boards with one
//!   identity — one contact in the app, each board listing the other as itself.
//!   The historical note below still applies to the seed material:
//! * **Identity was compiled in** — historically. Since 2026-12-14 (`#22`) the Noise static
//!   key, the Ed25519 seed and the nickname live in two sectors of the `nvs` partition via
//!   `cyd_board::store`'s append-only log: a persisted identity survives reboot *and*
//!   reflash, and first boot generates one from the TRNG. The dev seeds are used only when
//!   the store is empty AND the build sets `ALLOW_DEV_IDENTITY=1` (bench reproducibility);
//!   those identities stay publicly derivable and gated (#23). `BITCHAT_IDENTITY_GEN` /
//!   `BITCHAT_NICKNAME` remain as the dev-seed/default overrides — see [`IDENTITY_GEN`].
//! * **The announce timestamp is boot-relative milliseconds.** There is no RTC and no SNTP
//!   yet, so a stock peer's `±120 s` freshness window (research/03 §7 point 9) will likely
//!   discard our frames. Nothing here fakes a clock.
//! * **Two peripheral links are new and unverified on hardware.** The two-slot role is proven only
//!   by `cargo +esp build` and clippy: the controller's `max_connections(2)`, one advertiser at a
//!   time and per-peer CCCD tables are the parts that can only be settled on the bench, and the
//!   `peripheral0=`/`peripheral1=` fields in the status line are what would show it working.
//! * BLE behaviour on the board is **unverified** for this binary: it builds and passes
//!   clippy in the sandbox, and nothing here has been flashed.
//!
//! Build (`p3-ble` is a default feature and `bitchat-node` a plain dependency, see
//! `firmware/Cargo.toml` — no extra flags):
//!
//! ```text
//! cargo +esp build --release --locked --bin bydchat
//! ```
//!
//! Flash it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/bydchat ./flash-host.sh

#![no_std]
#![no_main]

extern crate alloc;

use bitchat_node::{Clock, Event, Identity, Node, identity};
use bitchat_proto::{fragment, frame, inner, private_message, request_sync, signing};
use bt_hci::param::FilterDuplicates;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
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
// 28 KiB, not 30: the UI log ring grew to full message length (TEXT_LOG 64 → 255, so
// long messages are not cut on the screen — #68 follow-up), +2.3 KiB of .bss that comes
// straight off the stack, and the guard tripped at boot at BOTH 32 KiB and 30 KiB heap
// ("write to the stack guard value", 2026-12-14): the node/NVS boot chain measured
// ~34.6 KiB deep at the trip, so 30 KiB heap (stack 34,656) was still short. 28 KiB puts
// .stack at ~36.7 KiB, ~2 KiB over the measured demand.
// 26 KiB, not 28: the message log's RAM index (#79) is another 1.2 KiB of .bss straight
// off the stack, and the msglog boot restore adds ~1.3 KiB of call depth on the same
// chain — the first boot with both tripped the guard ("write to the stack guard value",
// 2026-12-17) even though 28 KiB had fit with ~2 KiB to spare. Runtime heap use is
// ~15-19 KiB, peak seen 17.4 KiB before the serve buffers moved onto the heap (#109,
// +3.4 KiB), so 26 KiB still leaves ~2-5 KiB free; the status line's heap_used= is the
// thing to watch, and the trade is documented at the top of this file's memory note.
// 24 KiB, not 26 (#140, bench 2026-12-17): the SD statics (`SD_CARD` with its 512-byte
// block cache, `CAP_STAGING`, the `LogBackend` enum) cost ~1.2 KiB of .bss, and .stack —
// the leftover of the DRAM segment — shrank by exactly that; the SD-backed boot chain
// (sd_init + the card restore path) then tripped the stack guard under `node_init`'s
// 12 KiB `Node` temporary at the OLD 26 KiB. Two KiB back to the stack; measured peak
// heap ~20.8 KiB leaves ~3 KiB of headroom, watched via heap_used= in the status line.
const HEAP_BYTES: usize = 24 * 1024;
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

/// The announce cadence on a link whose peer we hold an ESTABLISHED session with (#16):
/// upstream's own rule is "recent traffic → announce at least every 10 s"
/// (`BLEMaintenancePolicy.shouldSendAnnounce`), and the reason the 30 s floor exists — an
/// announce can make a sessionless app mint a handshake initiation and burn its rate
/// budget — does not apply to a sessioned peer: there is nothing left to mint. What a
/// quiet 15-30 s stretch DOES do on a sessioned link is unreadable in the cause but
/// visible in the effect: the phone terminated exactly these links every 15-30 s (§6z),
/// and 30 s is precisely the staleness window several of its policies share. A sessioned
/// link therefore announces at the 10 s pace upstream uses; the sessionless pace keeps
/// the 30 s budget floor.
const ANNOUNCE_PERIOD_SESSIONED: Duration = Duration::from_secs(10);

/// The announce cadence for `link`: 10 s once the link carries an established session,
/// 30 s before that.
fn announce_period_for(link: LinkId) -> Duration {
    let sessioned = SESSION_PEERS
        .with(|slots| slots[link.index()])
        .is_some_and(|peer| node(|n| n.session(&peer).is_some()).unwrap_or(false));
    if sessioned {
        ANNOUNCE_PERIOD_SESSIONED
    } else {
        ANNOUNCE_PERIOD
    }
}
/// Poll period: how often a role task re-reads the ATT MTU, retries a deferred announce and
/// drains the relay slot. Also `p3`'s value.
const POLL_PERIOD: Duration = Duration::from_millis(200);

/// How long the radio is left alone before an initiator starts, so a peer's `CONNECT_IND` that is
/// already on the air is processed first (see [`DIAL_PENDING`]).
const DIAL_SETTLE: Duration = Duration::from_millis(500);

/// Longest a dial may take before it is cancelled. A connect to a peer that is advertising
/// completes in well under a second; ten seconds is the supervision timeout's territory, and
/// anything longer is the controller leaving the initiator pending (see `central_role`).
const DIAL_TIMEOUT: Duration = Duration::from_secs(10);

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
/// to `MAX_FRAME`. The absolute worst case is a v2 frame with recipient, a 7-hop route, a
/// signature and a full 512-byte payload: 16 + 8 + 8 + 65 + 64 + 512 = 673 bytes, measured by
/// `bitchat-proto/tests/maxframe.rs`. 680 is that ceiling plus a little slack, and an expansion
/// beyond it is refused as `Event::Unusable` rather than truncated. (It was 1088 before
/// 2026-12-14; the tighter bound saves ~400 B of task stack per link, see issue #37.)
const OUT_BUF: usize = 680;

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

/// X25519 static secret (Noise `s`) — **dev-seed material only**. Since #22 the real identity
/// is loaded from NVS (`identity_init`); these constants are used only when the store is empty
/// AND the build sets `ALLOW_DEV_IDENTITY=1`, and anyone holding the repo can derive them —
/// such a binary refuses sessions/DMs (see [`dev_seed_identity`], #23) — and so does a build
/// that merely *loads* one from NVS, because detection runs on the loaded keys (#66). The
/// historical reason
/// for a fixed seed was repeatable runs; a persisted identity now provides that, because NVS
/// survives a reflash.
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
/// cargo +esp build --release --bin bydchat   # one binary, per-board identity from the MAC
/// ```
///
/// The defaults are the desk board's identity, so a plain build is unchanged.
///
/// **Keep it under 30 for this base.** The increment lands in the seed's last byte, and X25519
/// clamping clears exactly that byte's top bit (`k[31] &= 127; k[31] |= 64`), so generations
/// 0…29 (last byte `0x62`…`0x7F`) are distinct while generation 30 (`0x80`) clamps to a scalar
/// another generation already uses — a silent key collision, verified by an independent
/// computation of the peer IDs (2026-12-13).
/// One bench board: what it calls itself, the identity generation that keeps its keys and peer
/// ID apart from its neighbour, and its touch calibration.
struct Board {
    /// Last byte of the station MAC — the only fact a wrong flash cannot change.
    mac_last: u8,
    nickname: &'static str,
    generation: u8,
    /// Raw XPT2046 ranges, measured by `p2` (`docs/bringup-log.md` §2).
    cal: [u16; 4],
    /// Which panel controller init this board needs. In the table for the same reason as the
    /// nickname: it used to be a build flag (`BITCHAT_PANEL=cyd2usb`), and a build that forgot it
    /// left the desk boards white with the backlight on (2026-12-14). Measured on the glass with
    /// `ui_demo`: both CYD2USB boards (green and black) paint with the `Cyd2Usb` start-up and stay
    /// white under the generic ILI9341 sequence; the yellow board is the other way round.
    panel: cyd_board::display::Panel,
}

/// Parse a build-time override (`BITCHAT_IDENTITY_GEN=3`), or `None` when it is absent or is
/// not a plain number — an unparseable value falls back to the table rather than silently
/// becoming generation 0, which nothing else uses.
fn parse_env_u8(value: Option<&str>) -> Option<u8> {
    let bytes = value?.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut number: u16 = 0;
    for byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        number = number * 10 + u16::from(*byte - b'0');
        if number > u8::MAX as u16 {
            return None;
        }
    }
    Some(number as u8)
}

/// The boards on this desk, by MAC. Identity used to come from `BITCHAT_IDENTITY_GEN` /
/// `BITCHAT_NICKNAME` at build time, and on 2026-12-14 both boards were flashed with the
/// defaults: one peer ID, one key pair, one nickname (`cyd2`), so the app showed a single
/// contact and each board listed the other as itself. Deriving from the MAC makes that
/// mistake unrepresentable — one binary, distinct identities, no flags to forget.
const BOARDS: [Board; 3] = [
    // green, /dev/ttyUSB0
    Board {
        mac_last: 0x28,
        nickname: "c1",
        generation: 3,
        cal: [608, 3494, 484, 3624],
        panel: cyd_board::display::Panel::Cyd2Usb,
    },
    // black, /dev/ttyUSB1
    Board {
        mac_last: 0x9C,
        nickname: "c2",
        generation: 4,
        cal: [481, 3416, 469, 3513],
        panel: cyd_board::display::Panel::Cyd2Usb,
    },
    // yellow, the desk board: keeps the identity it has always had
    Board {
        mac_last: 0xFC,
        nickname: "cyd",
        generation: 2,
        cal: [549, 3519, 495, 3390],
        panel: cyd_board::display::Panel::Ili9341,
    },
];

/// This board's MAC, from eFuse. The same value `espflash board-info` prints.
fn mac() -> [u8; 6] {
    let mut out = [0u8; 6];
    out.copy_from_slice(esp_hal::efuse::base_mac_address().as_bytes());
    out
}

/// The table row for this board, or `None` for a board we have never seen.
fn board_entry() -> Option<&'static Board> {
    let last = mac()[5];
    BOARDS.iter().find(|b| b.mac_last == last)
}

/// What this board calls itself. `BITCHAT_NICKNAME` still wins, for a board that is not in
/// the table; an unknown board names itself after its MAC's last byte rather than borrowing a
/// name that is already taken.
fn nickname() -> &'static str {
    if let Some(name) = option_env!("BITCHAT_NICKNAME") {
        return name;
    }
    match board_entry() {
        Some(board) => board.nickname,
        None => match mac()[5] {
            0x10 => "c10",
            0x11 => "c11",
            0x12 => "c12",
            0x13 => "c13",
            _ => "cyd",
        },
    }
}

/// The identity generation: distinct per board, so two boards never share a peer ID or a key
/// pair. `BITCHAT_IDENTITY_GEN` still wins for a board that is not in the table.
fn identity_generation() -> u8 {
    if let Some(generation) = parse_env_u8(option_env!("BITCHAT_IDENTITY_GEN")) {
        return generation;
    }
    match board_entry() {
        Some(board) => board.generation,
        // Not in the table: spread the MAC over the usable range (0…29 — see the clamping note
        // on [`identity::generation_seed`]).
        None => mac()[5] % 29,
    }
}

/// The seed for one generation: the same constant with the generation folded in.
///
/// **Keep the generation under 30.** The increment lands in the seed's last byte, and X25519
/// clamping clears exactly that byte's top bit (`k[31] &= 127; k[31] |= 64`), so generations
/// 0…29 (last byte `0x62`…`0x7F`) are distinct while generation 30 (`0x80`) clamps to a scalar
/// another generation already uses — a silent key collision, verified by an independent
/// computation of the peer IDs (2026-12-13).
/// Dev-seed builds carry publicly derivable identity keys — anyone who can read this repo
/// can compute both bench boards' Noise static keys and Ed25519 seeds, complete XX *as*
/// the board and sign anything the board would sign (issue #23). Sessions are therefore
/// refused at runtime unless the binary was built with `ALLOW_DEV_IDENTITY=1` (the bench
/// flow sets it in `dev.sh`; CI and release builds do not). The gate itself
/// ([`dev_seed_identity`]) keys off the detected key material
/// ([`identity::is_dev_seed`]), not this flag — a dev seed survives a reflash in NVS, so
/// a build without the flag can still be running one (#66).
const ALLOW_DEV_IDENTITY: bool = option_env!("ALLOW_DEV_IDENTITY").is_some();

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
    /// Link bookkeeping, one entry per [`LinkId`]: is that slot serving somebody, and what MTU
    /// did it get. Two peripheral slots are why this is a table and not a pair of bools — a
    /// board has to hold the phone *and* the other board at once, and they are different links
    /// with different MTUs and different peers.
    slot_up: [bool; ROLE_SLOTS],
    slot_mtu: [u16; ROLE_SLOTS],
    /// The BLE address each slot is serving. A peer id only becomes known *after* a link is up (an
    /// announce or a handshake), so the pair (peer id, address) is only learnable here — and that
    /// pair is what [`PEER_ADDR`] exists for.
    slot_addr: [Option<Address>; ROLE_SLOTS],
    /// Connect attempts and their outcome.
    connects: u32,
    connect_failures: u32,
    disconnects: u32,
    /// Connections that arrived when no slot (or no controller link) was free, so they were hung
    /// up on immediately instead of being left to time out in the peer's service discovery.
    link_refused_full: u32,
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
    /// Peers skipped because a bench policy named a different one.
    dial_only_skips: u32,
    /// Advertisers not queued because the dial arbitration gives them the dial (#16).
    dial_arbitrated_skips: u32,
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
            slot_up: [false; ROLE_SLOTS],
            slot_mtu: [0; ROLE_SLOTS],
            slot_addr: [None; ROLE_SLOTS],
            connects: 0,
            connect_failures: 0,
            disconnects: 0,
            link_refused_full: 0,
            gatt_writes: 0,
            gatt_write_bytes: 0,
            packets_completed: 0,
            peak_links: 0,
            linked: [None; CONNECTIONS_MAX],
            linked_skips: 0,
            dial_only_skips: 0,
            dial_arbitrated_skips: 0,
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

    /// How many links are up, over every role and slot: what the controller's
    /// [`CONNECTIONS_MAX`] limits.
    const fn links(&self) -> u8 {
        let mut up = 0;
        let mut index = 0;
        while index < ROLE_SLOTS {
            if self.slot_up[index] {
                up += 1;
            }
            index += 1;
        }
        up
    }

    /// Is this specific link serving a peer?
    const fn up(&self, link: LinkId) -> bool {
        self.slot_up[link.index()]
    }

    /// The ATT MTU that link negotiated (0 while it is down).
    const fn mtu(&self, link: LinkId) -> u16 {
        self.slot_mtu[link.index()]
    }

    /// Peripheral slots that are free right now. Zero is the answer that stops the advertiser.
    const fn free_peripheral_slots(&self) -> u8 {
        let mut free = 0;
        let mut slot = 0;
        while slot < SLOTS {
            if !self.slot_up[LinkId::peripheral(slot as u8).index()] {
                free += 1;
            }
            slot += 1;
        }
        free
    }

    /// Whether a connection offered to `link` could actually be served.
    ///
    /// Two independent limits, and both have to hold: the controller has [`CONNECTIONS_MAX`]
    /// aggregate link slots, and this firmware runs exactly one serve future per slot. A link
    /// offered past either limit is one nobody can serve, and the peer does not learn that until
    /// its GATT service discovery times out ~20 s later (`c1: P5 gatt: service discovery failed
    /// on the central link: BleHost(Timeout)`, 2026-12-13 — the bug this gating removes).
    const fn can_offer(&self, link: LinkId) -> bool {
        !self.up(link) && (self.links() as usize) < CONNECTIONS_MAX
    }

    /// Where a frame that arrived on `from` may be relayed to, if anywhere.
    ///
    /// The first up slot of the *other* role, in slot order, so the choice is deterministic and
    /// a two-board-plus-phone room forwards to the phone's link first (it is the peer the
    /// advertiser accepted as slot 0). A frame is never parked for the link it arrived on.
    const fn relay_target(&self, from: LinkId) -> Option<LinkId> {
        // Prefer the other role — that is the classic two-link relay (phone on one role, the
        // other board on the other). But when both links live in the same role (two peers both
        // dialled in as peripheral, which is what happens when a phone holds one board's
        // peripheral slot), the frame must still leave on the *other* link of that role rather
        // than be dropped: a mesh that only relays across roles is not a mesh.
        let other = from.role.other();
        let mut slot = 0;
        while slot < SLOTS {
            let link = LinkId::slot(other, slot as u8);
            if self.up(link) {
                return Some(link);
            }
            slot += 1;
        }
        let mut index = 0;
        while index < ROLE_SLOTS {
            if index != from.index() && self.up(LinkId::from_index(index)) {
                return Some(LinkId::from_index(index));
            }
            index += 1;
        }
        None
    }
}

static STATS: NonReentrantMutex<Stats> = NonReentrantMutex::new(Stats::new());

fn stats<R>(f: impl FnOnce(&mut Stats) -> R) -> R {
    STATS.with(f)
}

/// P7: run the touch UI instead of (only) the serial console. Build-time, like the identity:
/// `BITCHAT_UI=1 cargo +esp build --bin bydchat`.
///
/// Bench features live behind `BITCHAT_DEV=1` (`--dev`): the automatic `ack:` reply to a text
/// DM exists so the send path is exercised over the air, and a shipped build must never answer
/// on its own. Off unless the build asks for it.
/// Bench-only behaviour, off in anything that ships: `BITCHAT_DEV=1 cargo +esp build --bin bydchat`.
const DEV: bool = match option_env!("BITCHAT_DEV") {
    Some(v) => matches!(v.as_bytes(), b"1" | b"yes" | b"true" | b"on"),
    None => false,
};

const UI_ENABLED: bool = match option_env!("BITCHAT_UI") {
    Some(v) => matches!(v.as_bytes(), b"1"),
    None => false,
};

/// The boot splash (#160): on unless the build says otherwise — `BITCHAT_SPLASH=0`
/// skips the animation for fast bench boots. Meaningful only with `BITCHAT_UI=1`
/// (no panel, no splash).
const SPLASH: bool = match option_env!("BITCHAT_SPLASH") {
    Some(v) => !matches!(v.as_bytes(), b"0" | b"no" | b"false" | b"off"),
    None => true,
};

/// The version string, as shown on the splash's bottom line (#171) and in the boot
/// banner — one source, so what the glass shows is what the log (and the OTA check,
/// #171) compares against.
const SPLASH_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

/// Which panel controller init to use. Build-time, like the identity: the classic yellow
/// board is an ILI9341, the black/green "CYD2USB" boards (2.8" + resistive + micro-USB and
/// USB-C) are ST7789s that need the CYD2USB start-up or they stay white (bringup-log §2).
/// `BITCHAT_PANEL=cyd2usb cargo +esp build --bin bydchat`.
/// Raw touch ranges for this board, `BITCHAT_CAL="x_min,x_max,y_min,y_max"`, as printed by
/// `p2`'s calibration pass. Falls back to the yellow board's measured values.
fn panel_calibration() -> [u16; 4] {
    let fallback = match board_entry() {
        Some(board) => board.cal,
        None => [549, 3519, 495, 3390],
    };
    let text = match option_env!("BITCHAT_CAL") {
        Some(v) => v,
        None => return fallback,
    };
    let mut out = [0u16; 4];
    let mut n = 0;
    let mut acc: u32 = 0;
    let mut seen_digit = false;
    for b in text.bytes() {
        match b {
            b'0'..=b'9' => {
                acc = acc * 10 + (b - b'0') as u32;
                seen_digit = true;
            }
            b',' | b' ' => {
                if seen_digit && n < 4 {
                    out[n] = acc.min(u16::MAX as u32) as u16;
                    n += 1;
                }
                acc = 0;
                seen_digit = false;
            }
            _ => {}
        }
    }
    if seen_digit && n < 4 {
        out[n] = acc.min(u16::MAX as u32) as u16;
        n += 1;
    }
    if n == 4 { out } else { fallback }
}

/// This board's panel init: the table first, the build flag only for a board the table does not
/// know (a new unit, before its first probe).
fn panel() -> cyd_board::display::Panel {
    match board_entry() {
        Some(board) => board.panel,
        None => panel_from_env(),
    }
}

const fn panel_from_env() -> cyd_board::display::Panel {
    match option_env!("BITCHAT_PANEL") {
        Some(v) => {
            if matches!(v.as_bytes(), b"cyd2usb" | b"CYD2USB") {
                cyd_board::display::Panel::Cyd2Usb
            } else {
                cyd_board::display::Panel::Ili9341
            }
        }
        None => cyd_board::display::Panel::Ili9341,
    }
}

/// One line of the on-screen message log. `target` is the conversation it belongs to, so a
/// room, a direct chat and a group each show their own messages instead of one mixed stream.
/// `Copy` because the persistence path duplicates a line out of the ring to re-encode it.
#[derive(Clone, Copy)]
struct UiLine {
    target: Target,
    peer: [u8; 8],
    len: usize,
    /// One message's text, up to the standard content maximum (`TEXT_LOG`, 255). Was 64,
    /// which cut every longer message mid-word on the screen even though the wire had it
    /// whole (#68 follow-up). Costs 191 more bytes per slot in .bss, which shares DRAM
    /// with the main stack — the stack is ~1.9 KB above the size that once halted boot,
    /// so a boot check on hardware is part of this change's verification.
    text: [u8; TEXT_LOG],
    /// Arrival sequence of the frame that produced this line, so the log can be ordered by
    /// first arrival rather than by when a stashed frame was finally replayed (#3).
    seq: u32,
    /// Wall-clock stamp of the frame in seconds (0 = unknown), shown as HH:MM (#62). Kept
    /// small: UI_LOG lives in .bss, which shares DRAM with the main stack on this board.
    ts: u32,
    /// FNV hash of our own DM's message id (0 = not a DM we sent) — drives the receipt mark.
    id: u64,
}

/// Monotonic arrival counter: one seq per frame entering [`node_on_frame`].
static ARRIVAL_SEQ: AtomicU32 = AtomicU32::new(0);
/// The seq of the frame currently being processed (0 = none); [`ui_push`] stamps lines with it.
static CURRENT_ARRIVAL: AtomicU32 = AtomicU32::new(0);
/// Set by the stash drain to a parked frame's original seq, so a replayed frame keeps its
/// true position in the conversation instead of sorting after newer frames (#3).
static PENDING_ARRIVAL: AtomicU32 = AtomicU32::new(0);

struct UiLog {
    lines: [Option<UiLine>; 12],
    next: usize,
}

impl UiLog {
    const fn new() -> Self {
        Self {
            lines: [const { None }; 12],
            next: 0,
        }
    }
}

static UI_LOG: NonReentrantMutex<UiLog> = NonReentrantMutex::new(UiLog::new());
static COMPOSE: NonReentrantMutex<([u8; 96], usize)> = NonReentrantMutex::new(([0u8; 96], 0));
/// What the compose line sends to: the public channel (optionally a #channel room), a DM peer,
/// or a private group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Public,
    Channel([u8; 24], usize),
    Dm([u8; 8]),
    Group([u8; 16]),
}

static SELECTED: NonReentrantMutex<Target> = NonReentrantMutex::new(Target::Public);

/// The count the header currently shows, so the status refresh can pass the previous
/// paint's count to `draw_header_status` — the flush-right count's width moves the mark
/// slot, and the refresh's clear must start left of the old count's region or its pixels
/// stay behind (#77).
static HEADER_COUNT: NonReentrantMutex<Option<(usize, usize)>> = NonReentrantMutex::new(None);

/// Whether the settings screen is up (#75). The UI task owns the real flag (`UiMode`), but
/// the BLE arrival path needs it for the read-receipt decision and cannot see a local.
static SETTINGS_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether the conversation dropdown is open (#88). Like `SETTINGS_OPEN`, a mirror of the
/// UI task's `UiMode` for the BLE arrival path: a dropdown over the conversation means the
/// user is browsing, not reading the chat underneath — an arrival there is not a read.
static DROPDOWN_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether the open dropdown panel is the USERS list (#74) rather than the rooms list.
/// Purely a draw/hit-test discriminator — the arrival path's presence rule is
/// [`DROPDOWN_OPEN`]'s job either way.
static USERS_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether `target`'s conversation is on screen right now, with nothing covering it
/// (#75, #88): selected, no settings screen, no dropdown. This is the whole presence
/// condition — no touch-latch, no time window (#88): the #85 latch ("any tap anywhere
/// within three minutes") still read-receipted arrivals for a chat that was never opened.
fn screen_viewing(target: Target) -> bool {
    SELECTED.with(|s| *s) == target
        && !SETTINGS_OPEN.load(Ordering::Relaxed)
        && !DROPDOWN_OPEN.load(Ordering::Relaxed)
}

/// The dropdown geometry actually on screen: the row count drawn (capped to the layout's
/// capacity) and the pixel band it covered, recorded at draw time. Closing restores
/// exactly this instead of recomputing it from the current room list — the list can shrink
/// (a peer times out) or the band can move while the dropdown sits open, and a recomputed
/// panel then covers less than the open drew, leaving its bottom strip behind as stale
/// pixels (#73: the bench log's "48 rows restored" was a 2-row recomputed panel under a
/// 9-row drawn one).
struct DrawnDropdown {
    items: usize,
    band: core::ops::Range<i32>,
    /// Which panel this is: the rooms list (false) or the USERS list (#74). The hit test's
    /// row semantics differ (BACK + users vs rooms + USERS + SETTINGS), and they must come
    /// from the drawn panel, not the current flag — the flag can flip between draw and tap,
    /// and #73's lesson is that the drawn geometry is the authority.
    users: bool,
}

static DRAWN_DROPDOWN: NonReentrantMutex<Option<DrawnDropdown>> = NonReentrantMutex::new(None);

/// One seen #channel: the tag bytes and its length.
type ChannelTag = ([u8; 24], usize);
/// #channel rooms seen in received public posts, so they become selectable too.
static CHANNELS: NonReentrantMutex<([ChannelTag; 4], usize)> =
    NonReentrantMutex::new(([([0u8; 24], 0); 4], 0));

/// Group names from invites (`0x06`/`0x07`), which is the only place a name ever comes from: the
/// `0x25` envelope carries the group id in the clear and nothing else. The name lives here and not
/// in `bitchat_node::Group` because it is display state and `Node` is a stack temporary with a
/// 12 KiB budget (see `the_node_fits_the_stack_that_has_to_hold_a_temporary_of_it`).
/// One `(group id, name, name length)` row; see [`GROUP_NAMES`].
type GroupNameRow = ([u8; 16], [u8; bitchat_node::group::MAX_GROUP_NAME], usize);

static GROUP_NAMES: NonReentrantMutex<[GroupNameRow; 4]> =
    NonReentrantMutex::new([([0u8; 16], [0u8; bitchat_node::group::MAX_GROUP_NAME], 0); 4]);

fn remember_group_name(id: [u8; 16], name: &[u8]) {
    GROUP_NAMES.with(|table| {
        let len = core::cmp::min(name.len(), bitchat_node::group::MAX_GROUP_NAME);
        let slot = match table.iter_mut().find(|(gid, _, _)| *gid == id) {
            Some(entry) => entry,
            None => match table.iter_mut().find(|(gid, _, _)| *gid == [0u8; 16]) {
                // A free row: the id has to be written too, or the lookup below never matches
                // and the room keeps its id-derived label (bench, 2026-12-14: the invite said
                // name="yolo" but the dropdown still showed #341C).
                Some(entry) => {
                    entry.0 = id;
                    entry
                }
                None => return,
            },
        };
        slot.1[..len].copy_from_slice(&name[..len]);
        slot.2 = len;
    });
}

fn group_name(id: [u8; 16]) -> Option<alloc::string::String> {
    GROUP_NAMES.with(|table| {
        table
            .iter()
            .find(|(gid, _, len)| *gid == id && *len > 0)
            .map(|(_, name, len)| {
                alloc::string::String::from_utf8_lossy(&name[..*len]).into_owned()
            })
    })
}

/// Bumped whenever something the screen shows has changed without a message arriving (a group
/// invite naming a room, an unread mark). The screen task polls it, because a message can land in
/// another task and there is no cross-task wake-up here.
static UI_GEN: AtomicU32 = AtomicU32::new(0);

/// Set when the change behind [`UI_GEN`] is a message in the conversation *on screen*: that needs
/// the log repainted. Without it the change is only an unread mark, and the header band is enough —
/// a full repaint for a dot is the whole-screen flash (bench, 2026-12-14).
static UI_FULL: AtomicBool = AtomicBool::new(false);
/// Settings-screen state (#21): STEALTH suppresses our announces, OUT_TTL is the TTL on
/// frames we originate. Both are changed from the touch UI only.
static STEALTH: AtomicBool = AtomicBool::new(false);
static OUT_TTL: AtomicU8 = AtomicU8::new(7);

/// The TTL for frames we originate, as set on the settings screen.
fn out_ttl() -> u8 {
    OUT_TTL.load(Ordering::Relaxed)
}

fn ui_wake() {
    UI_GEN.fetch_add(1, Ordering::SeqCst);
}

/// Note that the change needs the log itself repainted (a message in the open conversation).
fn ui_wake_full() {
    UI_FULL.store(true, Ordering::SeqCst);
    ui_wake();
}

fn ui_generation() -> u32 {
    UI_GEN.load(Ordering::SeqCst)
}

/// Record one delivered message for the screen, in the conversation it belongs to.
fn ui_push(target_in: Target, peer: [u8; 8], text: &[u8]) {
    ui_push_full(target_in, peer, text, wall_ms(), None);
}

/// [`ui_push`] with the frame's timestamp and (for our own DMs) its message id, so bubbles
/// can show HH:MM and a read-receipt mark (#62).
fn ui_push_full(target_in: Target, peer: [u8; 8], text: &[u8], ts: u64, id: Option<[u8; 16]>) {
    if !UI_ENABLED {
        return;
    }
    let mut target = target_in;
    let mut body = text;
    // A public post with a leading #tag names a room: remember the room, retarget the line
    // to it, and drop the tag from the body (the header already says which room this is).
    if target == Target::Public && text.first() == Some(&b'#') {
        let end = text.iter().position(|&b| b == b' ').unwrap_or(text.len());
        if end > 1 && end <= 24 {
            // The tag is text[1..end] — end-1 bytes; `end` is the space's index, not the tag's
            // length (off-by-one here panicked on every `pub #tag text`, found 2026-12-14).
            let tag_len = end - 1;
            CHANNELS.with(|c| {
                let known =
                    c.0.iter()
                        .take(c.1)
                        .any(|(t, l)| *l == tag_len && t[..tag_len] == text[1..end]);
                if !known && c.1 < 4 {
                    c.0[c.1] = ([0u8; 24], tag_len);
                    c.0[c.1].0[..tag_len].copy_from_slice(&text[1..end]);
                    c.1 += 1;
                }
            });
            let mut tag = [0u8; 24];
            tag[..tag_len].copy_from_slice(&text[1..end]);
            target = Target::Channel(tag, tag_len);
            body = if end < text.len() {
                &text[end + 1..]
            } else {
                &[]
            };
        }
    }
    let text = body;
    note_activity(target);
    let len = core::cmp::min(text.len(), TEXT_LOG);
    // Arrival order, not processing order: a frame replayed from the stash carries its
    // original seq via CURRENT_ARRIVAL; a local echo (no frame in progress) takes a fresh one.
    let current = CURRENT_ARRIVAL.load(Ordering::SeqCst);
    let seq = if current != 0 {
        current
    } else {
        ARRIVAL_SEQ.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    };
    let mut line = UiLine {
        target,
        peer,
        len,
        text: [0u8; TEXT_LOG],
        seq,
        ts: (ts / 1000) as u32,
        id: id.map(|i| id_hash(&i)).unwrap_or(0),
    };
    // Shown exactly as it arrived: the old screen uppercased everything because cyd-board's
    // 5×7 font had no lowercase glyphs. The U8g2 face has them (measured: "hello" 26 px,
    // "HELLO" 30 px), so mangling what someone typed is no longer necessary.
    line.text[..len].copy_from_slice(&text[..len]);
    // Encode before the line moves into the ring (its only copy): the record carries the
    // line's final shape — tag retarget, seq, stamp, receipt id (#80 step 2).
    let rec = msgrec_encode(&line, OUR_PEER.with(|p| *p) == peer, msglog_status(&line));
    UI_LOG.with(|log| {
        log.lines[log.next] = Some(line);
        log.next = (log.next + 1) % log.lines.len();
    });
    if SELECTED.with(|s| *s) == target {
        // The open conversation changed: the log has to be repainted, not just the header dot.
        ui_wake_full();
        // The badge follows the same viewing rule as the read receipt (#75, #88): a
        // message that rendered to a screen nobody is watching must still be flagged, or
        // it is invisible in both places — on the log only in passing, in the header never.
        if !screen_viewing(target) {
            unread_note(target);
        }
    } else {
        unread_note(target);
        ui_wake();
    }
    // Persist the line, now that it carries its final shape (tag retarget, seq, stamp,
    // receipt id): the log is the boot restore's source (#80 step 2).
    msglog_append(&rec);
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

// ---------------------------------------------------------------------------
// Message persistence (#80 step 2). Every line [`ui_push_full`] shows is appended to a
// CRC'd ring in the flash's last 64 KiB; at boot the newest twelve restore into
// `UI_LOG` and our own DMs' receipt states rebuild into `SENT_STATUS`, so a reboot
// (bench reflash, power cycle) no longer wipes the conversation. Receipt-state changes
// re-append the record — the restore scans newest-first and the newest record per line
// wins, which is also how a re-sent outbox DM supersedes its older self.
// ---------------------------------------------------------------------------

/// The message log lives in the last 64 KiB of the 4 MB flash: the app binary ends well
/// below 0xD3000 and nothing else claims the tail. Sixteen 4 KiB sectors ≈ 190 records of
/// ~320 B — several days of bench conversation. Recorded in `05` §2.1. With a card in the
/// slot this is the FALLBACK only (#140): see `sd_init`.
const MSG_LOG_OFFSET: u32 = 0x3F_0000;
const MSG_LOG_SECTORS: usize = 16;

// ---------------------------------------------------------------------------
// The SD card (#140): one card, several logs. The card is brought up once
// (`sd_init`) into `SD_CARD`; every log mounts a zero-sized [`SdGate`] handle whose
// `Flash` impl forwards into that static (serialized by the non-reentrant mutex) —
// the logs cannot each own the one card, and the gate keeps the log code unchanged.
// Card layout, all windows logged at boot (bringup-log §6zz-4):
//   block 0                    untouched — never the MBR of whatever the card carried;
//   4 MiB    +   8 KiB         `sdtest`'s acceptance window (kept, §6zz-4);
//   8 MiB    + 512 KiB         the message log (history);
//   12 MiB   + 512 KiB         the frame-capture ring (`BITCHAT_CAP=1` only).
// A card smaller than the top of the last window disables that window rather than
// writing past its end.
// ---------------------------------------------------------------------------
const SD_HISTORY_BASE: usize = 8 * 1024 * 1024;
const SD_HISTORY_LEN: usize = 512 * 1024;
const SD_CAPTURE_BASE: usize = 12 * 1024 * 1024;
const SD_CAPTURE_LEN: usize = 512 * 1024;
const SD_WINDOW_END: usize = SD_CAPTURE_BASE + SD_CAPTURE_LEN;

type SdFlashT =
    cyd_board::sd_flash::SdFlash<cyd_sd::spi::BitBangSpi<'static>, cyd_sd::spi::CsOut<'static>>;

/// The card, brought up at boot. `None` when no card answered: everything then falls
/// back the way it was before #140.
static SD_CARD: NonReentrantMutex<Option<SdFlashT>> = NonReentrantMutex::new(None);

/// The card slot as a [`cyd_board::store::Flash`]: forwards into [`SD_CARD`]. Both
/// SD-backed logs mount their own [`cyd_board::store::Region`] over this handle — the
/// region does the windowing and bounds-checking, the gate does the arbitration.
struct SdGate;

impl cyd_board::store::Flash for SdGate {
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), cyd_board::store::Error> {
        SD_CARD.with(|slot| {
            slot.as_mut()
                .map_or(Err(cyd_board::store::Error::Flash), |sd| {
                    sd.read(offset, buf)
                })
        })
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), cyd_board::store::Error> {
        SD_CARD.with(|slot| {
            slot.as_mut()
                .map_or(Err(cyd_board::store::Error::Flash), |sd| {
                    sd.write(offset, data)
                })
        })
    }

    fn erase(&mut self, offset: usize, len: usize) -> Result<(), cyd_board::store::Error> {
        SD_CARD.with(|slot| {
            slot.as_mut()
                .map_or(Err(cyd_board::store::Error::Flash), |sd| {
                    sd.erase(offset, len)
                })
        })
    }

    fn len(&self) -> usize {
        SD_CARD.with(|slot| slot.as_ref().map_or(0, |sd| sd.len()))
    }
}

/// Which device backs the message log this boot — one type for `MSG_LOG` either way.
/// The flash tail when no card answered; the card's window when it did.
enum LogBackend {
    Sd(cyd_board::store::Region<SdGate>),
    Flash(cyd_board::store::Region<RawFlash>),
}

impl cyd_board::store::Flash for LogBackend {
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), cyd_board::store::Error> {
        match self {
            LogBackend::Sd(region) => region.read(offset, buf),
            LogBackend::Flash(region) => region.read(offset, buf),
        }
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), cyd_board::store::Error> {
        match self {
            LogBackend::Sd(region) => region.write(offset, data),
            LogBackend::Flash(region) => region.write(offset, data),
        }
    }

    fn erase(&mut self, offset: usize, len: usize) -> Result<(), cyd_board::store::Error> {
        match self {
            LogBackend::Sd(region) => region.erase(offset, len),
            LogBackend::Flash(region) => region.erase(offset, len),
        }
    }

    fn len(&self) -> usize {
        match self {
            LogBackend::Sd(region) => region.len(),
            LogBackend::Flash(region) => region.len(),
        }
    }
}

/// The mounted log; `None` after a mount failure (boot logs it loudly, the session
/// continues RAM-only). All ops under this mutex are synchronous — on the card that is
/// ~10-20 ms per 512-byte block over the bit-banged bus, so appends run at most once
/// per shown line and the boot restore is a bounded tail scan, never a full index
/// (`index_tail`, bringup-log §6zz-4).
static MSG_LOG: NonReentrantMutex<Option<cyd_board::msglog::MsgLog<LogBackend>>> =
    NonReentrantMutex::new(None);

/// The RAM index of what the flash ring contains, for the scrollback to read history on
/// demand (#79) instead of rescanning 64 KiB. One record is always 319 B (fixed 307-byte
/// payload + header + CRC), so 16 sectors hold at most 192; 96 entries cap the scrollback
/// ~5 screens deep beyond the RAM ring and keep .bss at ~0.8 KiB — this board's DRAM shares .bss with the main
/// stack, whose boot margin is razor-thin (the first boot with this tripped the guard,
/// and the heap gave the stack 2 KiB back). `RecordLoc`s, ascending by seq; entries are
/// never removed, and a wrapped-erased record simply refuses its point read.
const MSG_INDEX_SLOTS: usize = 64;
static MSG_INDEX: NonReentrantMutex<([cyd_board::msglog::RecordLoc; MSG_INDEX_SLOTS], usize)> =
    NonReentrantMutex::new((
        [cyd_board::msglog::RecordLoc {
            seq: 0,
            at: 0,
            len: 0,
        }; MSG_INDEX_SLOTS],
        0,
    ));

/// Our own peer id, captured at boot. `ui_push_full` runs inside frame processing where
/// taking the node mutex again would deadlock, and the persist/restore paths need to tell
/// our own echoes (which carry our peer) from received lines without it.
static OUR_PEER: NonReentrantMutex<[u8; 8]> = NonReentrantMutex::new([0u8; 8]);

/// Consecutive append failures before the log gives up for the session: a flash that
/// refuses writes three times in a row (erased-out region, controller trouble) should not
/// cost every message a retry.
static MSGLOG_FAULTS: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// Record payload layout (fixed, 307 B): `flags | tag | tag_len | target[24] | peer[8] |
/// seq(u32 LE) | ts(u32 LE, s) | id(u64 LE) | text_len | text[255]`.
/// `flags` bit0 = ours (an echo of a DM we sent); bits1–2 = receipt state 0–3 (0 = n/a,
/// 1 = sent, 2 = delivered, 3 = read — the checkmark's colour, #96).
const MSGREC_TEXT_MAX: usize = TEXT_LOG;
const MSGREC_LEN: usize = 1 + 1 + 1 + 24 + 8 + 4 + 4 + 8 + 1 + MSGREC_TEXT_MAX;

/// Encode one shown line for the flash ring.
fn msgrec_encode(line: &UiLine, ours: bool, status: u8) -> [u8; MSGREC_LEN] {
    debug_assert!(status <= 3);
    let mut rec = [0u8; MSGREC_LEN];
    rec[0] = (ours as u8) | (status & 0b11) << 1;
    let (tag, bytes, tag_len): (u8, &[u8], usize) = match &line.target {
        Target::Public => (0, &[], 0),
        Target::Channel(t, l) => (1, &t[..*l], *l),
        Target::Dm(id) => (2, id, 8),
        Target::Group(g) => (3, g, 16),
    };
    rec[1] = tag;
    rec[2] = tag_len as u8;
    rec[3..3 + tag_len].copy_from_slice(&bytes[..tag_len]);
    let at = 3 + 24;
    rec[at..at + 8].copy_from_slice(&line.peer);
    rec[at + 8..at + 12].copy_from_slice(&line.seq.to_le_bytes());
    rec[at + 12..at + 16].copy_from_slice(&line.ts.to_le_bytes());
    rec[at + 16..at + 24].copy_from_slice(&line.id.to_le_bytes());
    let text_at = at + 24;
    rec[text_at] = line.len as u8;
    rec[text_at + 1..text_at + 1 + line.len].copy_from_slice(&line.text[..line.len]);
    rec
}

/// Decode a record payload back into a line (ours flag + status out). `false` = a shape
/// the decoder does not trust (tag beyond the table, tag_len over its field) — skipped,
/// never guessed at.
fn msgrec_decode(payload: &[u8]) -> Option<(UiLine, bool, u8)> {
    if payload.len() != MSGREC_LEN {
        return None;
    }
    let ours = payload[0] & 1 != 0;
    let status = (payload[0] >> 1) & 0b11;
    let (tag, tag_len) = (payload[1], payload[2] as usize);
    if tag_len > 24 {
        return None;
    }
    let target = match (tag, tag_len) {
        (0, 0) => Target::Public,
        (1, 1..=24) => {
            let mut t = [0u8; 24];
            t[..tag_len].copy_from_slice(&payload[3..3 + tag_len]);
            Target::Channel(t, tag_len)
        }
        (2, 8) => {
            let mut id = [0u8; 8];
            id.copy_from_slice(&payload[3..11]);
            Target::Dm(id)
        }
        (3, 16) => {
            let mut g = [0u8; 16];
            g.copy_from_slice(&payload[3..19]);
            Target::Group(g)
        }
        _ => return None,
    };
    let at = 3 + 24;
    let mut peer = [0u8; 8];
    peer.copy_from_slice(&payload[at..at + 8]);
    let seq = u32::from_le_bytes(payload[at + 8..at + 12].try_into().ok()?);
    let ts = u32::from_le_bytes(payload[at + 12..at + 16].try_into().ok()?);
    let id = u64::from_le_bytes(payload[at + 16..at + 24].try_into().ok()?);
    let text_at = at + 24;
    let len = core::cmp::min(payload[text_at] as usize, MSGREC_TEXT_MAX);
    let mut text = [0u8; TEXT_LOG];
    text[..len].copy_from_slice(&payload[text_at + 1..text_at + 1 + len]);
    Some((
        UiLine {
            target,
            peer,
            len,
            text,
            seq,
            ts,
            id,
        },
        ours,
        status,
    ))
}

/// The receipt state a line should carry in the log right now (0 = n/a).
fn msglog_status(line: &UiLine) -> u8 {
    if line.id == 0 {
        return 0;
    }
    let ours = OUR_PEER.with(|p| *p);
    if line.peer != ours {
        return 0;
    }
    // The remote our own DM went to is not in the line (the echo carries our own peer as
    // `peer`); the receipt ring is keyed by (remote, id), so look the id up across the
    // ring the same way `conversation`'s status lookup does.
    SENT_STATUS.with(|slots| {
        slots
            .iter()
            .flatten()
            .find(|(_, i, _)| *i == line.id)
            .map(|(_, _, st)| *st)
            .unwrap_or(1)
    })
}

/// Append one shown line to the flash ring. Failures count toward a give-up threshold;
/// the first one is logged.
fn msglog_append(rec: &[u8; MSGREC_LEN]) {
    if MSGLOG_FAULTS.load(Ordering::SeqCst) >= 3 {
        return;
    }
    let loc = MSG_LOG.with(|slot| slot.as_mut().and_then(|log| log.append(&rec[..]).ok()));
    match loc {
        Some(loc) => {
            // Extend the RAM index (ascending by seq, since appends only go up) so the
            // scrollback can read this record back without a rescan (#79).
            MSG_INDEX.with(|slot| {
                if slot.1 < MSG_INDEX_SLOTS {
                    slot.0[slot.1] = loc;
                    slot.1 += 1;
                }
            });
            MSGLOG_FAULTS.store(0, Ordering::SeqCst);
        }
        None => {
            let faults = MSGLOG_FAULTS.fetch_add(1, Ordering::SeqCst) + 1;
            if faults == 1 {
                p5!("msglog: append failed ({faults}) — check the flash region");
            } else if faults == 3 {
                p5!("msglog: three append failures — persistence off for this session");
            }
        }
    }
}

/// A sent DM's state moved (`note_sent`/`note_receipt`): re-append the line's record so
/// the restore picks up the newest state. The line is found by id hash — receipt marks
/// only ever decorate our own echoes (#96), which the peer check confirms.
fn msglog_repersist(id: u64, status: u8) {
    if id == 0 {
        return;
    }
    let ours = OUR_PEER.with(|p| *p);
    let line = UI_LOG.with(|log| {
        log.lines
            .iter()
            .flatten()
            .find(|slot| slot.id == id && slot.peer == ours)
            .map(|slot| UiLine { ..*slot })
    });
    if let Some(line) = line {
        msglog_append(&msgrec_encode(&line, true, status));
    }
}

/// Mount the log and restore what it holds. Runs in `main` before the node exists — the
/// frame there is shallow, and the scan holds ~3 KB of index that must not sit on the
/// UI path's stack.
/// Bring the card up, once, at boot (before `msglog_init`). The four SD GPIOs are
/// unused by everything else in `bydchat` (bringup-log §4b), so stealing the peripherals a
/// second time — the same pattern `msglog_init` already uses for the flash — is safe.
fn sd_init() {
    use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};

    let p = unsafe { esp_hal::peripherals::Peripherals::steal() };
    let bus = cyd_sd::spi::BitBangSpi::new(
        Output::new(p.GPIO18, Level::Low, OutputConfig::default()),
        Output::new(p.GPIO23, Level::Low, OutputConfig::default()),
        Input::new(p.GPIO19, InputConfig::default().with_pull(Pull::Up)),
    );
    let cs = cyd_sd::spi::CsOut::new(Output::new(p.GPIO5, Level::High, OutputConfig::default()));
    let mut sd = cyd_board::sd_flash::SdFlash::new(cyd_sd::sd::Card::new(bus, cs));
    match sd.init() {
        Ok(capacity) if capacity as usize >= SD_WINDOW_END => {
            esp_println::println!(
                "P5 sd: card up, {} MiB — history on {} KiB @ {:#x}, capture on {} KiB @ {:#x}",
                capacity / (1024 * 1024),
                SD_HISTORY_LEN / 1024,
                SD_HISTORY_BASE,
                SD_CAPTURE_LEN / 1024,
                SD_CAPTURE_BASE
            );
            SD_CARD.with(|slot| *slot = Some(sd));
        }
        Ok(capacity) => {
            esp_println::println!(
                "P5 sd: card up but {} MiB is smaller than the {} MiB window end — history/capture disabled",
                capacity / (1024 * 1024),
                SD_WINDOW_END / (1024 * 1024)
            );
        }
        Err(e) => {
            esp_println::println!(
                "P5 sd: no card ({:?} — {}) — history stays on the flash tail",
                e,
                e.describe()
            );
        }
    }
}

fn msglog_init() {
    // The card first (#140): when it is up, the message log lives in its window and the
    // boot restore is a bounded tail scan (`index_tail`) — a full index over the
    // bit-banged bus would cost minutes (§6zz-4). No card: the flash tail, unchanged.
    let sd_backed = SD_CARD.with(|slot| slot.is_some());
    let region = if sd_backed {
        LogBackend::Sd(cyd_board::store::Region::new(
            SdGate,
            SD_HISTORY_BASE,
            SD_HISTORY_LEN,
        ))
    } else {
        let storage = esp_storage::FlashStorage::new(unsafe {
            esp_hal::peripherals::Peripherals::steal().FLASH
        });
        LogBackend::Flash(cyd_board::store::Region::new(
            RawFlash(storage),
            MSG_LOG_OFFSET as usize,
            MSG_LOG_SECTORS * cyd_board::msglog::MSG_SECTOR_LEN,
        ))
    };
    // Mount INTO the static — the first draft mounted into a local, scanned it, and
    // dropped it: every append then found `MSG_LOG` empty and the log never wrote a byte
    // (found on hardware, 2026-12-17: "msglog: append failed (1)" on the first DM).
    let mounted = MSG_LOG.with(|slot| {
        match cyd_board::msglog::MsgLog::mount(region, cyd_board::msglog::MSG_SECTOR_LEN) {
            Ok(log) => {
                *slot = Some(log);
                true
            }
            Err(e) => {
                p5!(
                    "msglog: mount failed ({:?}) — messages will not survive a reboot",
                    e
                );
                false
            }
        }
    });
    if !mounted {
        return;
    }
    // The flash→card migration is NOT on the boot chain (bench 2026-12-17): mounting a
    // second `MsgLog` over the flash tail and replaying records through the SD write
    // chain added the depth that tripped the stack guard under `node_init`'s 12 KiB
    // `Node` temporary. It runs once, from `status_loop`'s first tick, when the
    // scheduler is up and the frame is shallow again.
    if sd_backed {
        MIGRATE_PENDING.store(true, Ordering::SeqCst);
    }
    // One scan serves both jobs: `index` orders every record ascending by seq — written
    // STRAIGHT INTO the static (the scan allocates nothing, and a stack copy here tripped
    // the boot stack guard on hardware) — the newest-12 restore walks it backwards (newest
    // first), and the same index stays resident for the scrollback's reads (#79). Kept
    // lines dedupe by the line's own (payload) seq below: a receipt bump re-appends a
    // record whose header seq is fresh but whose payload seq is the original one, and the
    // newest record per line is the one to show. Receipt states rebuild first-wins the
    // same way (newest record per (peer, id)).
    let indexed = MSG_INDEX.with(|ix| {
        let n = MSG_LOG.with(|slot| {
            let Some(log) = slot.as_mut() else {
                return 0;
            };
            // On the card the bounded tail scan replaces the full index: 4 of the 32
            // history sectors cover the newest records the 64-slot index can hold
            // anyway, and each unscanned sector saves ~50 bit-banged block reads
            // (bringup-log §6zz-4). On flash the full index costs nothing and is kept.
            if sd_backed {
                log.index_tail(&mut ix.0[..], 4)
            } else {
                log.index(&mut ix.0[..])
            }
        });
        // Publish the count: the scrollback and the recents read `ix.0[..ix.1]`, and `ix.1`
        // stayed 0 after every boot — restored history was invisible to them until the
        // first live append extended the index (bench: "flash index (0)" right after a
        // boot that had just logged "37 indexed", 2026-12-17).
        ix.1 = n;
        n
    });
    // The restore scratch stays ON THE FRAME, not in statics: `.stack` is the leftover of
    // the 128 KiB DRAM segment after `.data` + `.bss` (§ heap note at the top of this
    // file), so every static byte here is a stack byte gone at the `node_init` trip point
    // below — a zero-sum trade, measured on hardware 2026-12-17 (statics: .stack 31.6 KiB,
    // same guard trip; frame: scratch popped by the time `node_init` runs). The SD-backed
    // chain is deeper than the flash one was, which is paid for by the smaller heap below.
    let mut kept: [Option<UiLine>; 12] = [const { None }; 12];
    let mut seen: [u32; 12] = [0; 12];
    let mut kept_n = 0usize;
    let mut max_seq = 0u32;
    let mut visited = 0usize;
    let mut buffer = [0u8; MSGREC_LEN];
    MSG_INDEX.with(|ix| {
        for loc in ix.0[..indexed].iter().rev() {
            max_seq = max_seq.max(loc.seq);
            let Some(read) = MSG_LOG.with(|slot| {
                slot.as_mut()
                    .and_then(|log| log.read_at(loc.at, &mut buffer).ok())
            }) else {
                continue;
            };
            visited += 1;
            let Some((line, ours, status)) = msgrec_decode(&buffer[..read.len as usize]) else {
                continue;
            };
            if ours && line.id != 0 {
                // The receipt ring is keyed by the REMOTE peer (`note_sent`/`note_receipt`),
                // but an echo line's `peer` is our own id — the remote it was sent to is the
                // `Target::Dm` payload (see `conversation`'s lookup, #90's lesson).
                if let Target::Dm(remote) = line.target {
                    SENT_STATUS.with(|slots| {
                        let present = slots
                            .iter()
                            .any(|s| s.is_some_and(|(p, i, _)| p == remote && i == line.id));
                        if !present && let Some(at) = slots.iter().position(|s| s.is_none()) {
                            slots[at] = Some((remote, line.id, status));
                        }
                    });
                }
            }
            // Dedupe by the LINE's seq (the payload's arrival stamp), not the record
            // header's: a receipt bump re-appends a record whose *payload* keeps the
            // original seq while the header gets a fresh one — deduping by header seq
            // let every copy restore, and one sent DM appeared three times on the screen
            // (sent + delivered + read bumps; bench 2026-12-17). Walking newest first,
            // the first record per line seq is the newest state of that line.
            if kept_n < seen.len() && !seen[..kept_n].contains(&line.seq) {
                seen[kept_n] = line.seq;
                kept[kept_n] = Some(line);
                kept_n += 1;
            }
        }
    });
    // Oldest first into the ring, so `next` lands after the newest.
    UI_LOG.with(|log| {
        for i in (0..kept_n).rev() {
            log.lines[log.next] = kept[i].take();
            log.next = (log.next + 1) % log.lines.len();
        }
    });
    // New arrivals must sort after everything restored (#3's ordering across reboots).
    ARRIVAL_SEQ.fetch_max(max_seq, Ordering::SeqCst);
    p5!("msglog: mounted, {indexed} indexed / {visited} verified, restored {kept_n} lines");
}

/// One-time migration: the card's history log mounted empty but the flash tail has
/// records — replay the flash log's newest records into the card, oldest first, so the
/// history continues where the flash ring left off instead of restarting. Bounded at
/// [`MIGRATE_RECORDS`] records (a 64-slot stack index, and ~20-40 ms of card bus per
/// record: the one-time boot cost is logged, not hidden).
///
/// Set by `msglog_init` when the log mounted card-backed; consumed (and cleared) by
/// `status_loop`'s first tick — see the note there for why this is off the boot chain.
static MIGRATE_PENDING: AtomicBool = AtomicBool::new(false);
// The appended records carry fresh header seqs but keep their payload seqs, which is
// exactly the receipt-bump shape the restore already dedupes by (§80's newest-per-line
// rule) — and the UI orders by the payload's arrival stamp, so migrated lines order
// exactly where they did before.
const MIGRATE_RECORDS: usize = 64;

fn migrate_flash_log_to_sd() {
    // Only a card-backed log migrates, and only from an empty one.
    let empty = MSG_LOG.with(|slot| {
        slot.as_mut()
            .map(|log| {
                let mut probe = [cyd_board::msglog::RecordLoc {
                    seq: 0,
                    at: 0,
                    len: 0,
                }; 1];
                log.index_tail(&mut probe, 1) == 0
            })
            .unwrap_or(false)
    });
    if !empty {
        return;
    }
    let storage =
        esp_storage::FlashStorage::new(unsafe { esp_hal::peripherals::Peripherals::steal().FLASH });
    let region = cyd_board::store::Region::new(
        RawFlash(storage),
        MSG_LOG_OFFSET as usize,
        MSG_LOG_SECTORS * cyd_board::msglog::MSG_SECTOR_LEN,
    );
    let mut flash_log =
        match cyd_board::msglog::MsgLog::mount(region, cyd_board::msglog::MSG_SECTOR_LEN) {
            Ok(log) => log,
            Err(_) => return,
        };
    // The newest records of the flash ring, newest first, then append in reverse so the
    // card's log ends oldest-first like any mounted history.
    let mut index = [cyd_board::msglog::RecordLoc {
        seq: 0,
        at: 0,
        len: 0,
    }; MIGRATE_RECORDS];
    let found = flash_log.index(&mut index);
    let mut buffer = [0u8; MSGREC_LEN];
    let mut moved = 0usize;
    for loc in index[..found].iter() {
        let Ok(read) = flash_log.read_at(loc.at, &mut buffer) else {
            continue;
        };
        let payload = &buffer[..read.len as usize];
        let appended = MSG_LOG.with(|slot| {
            slot.as_mut()
                .and_then(|log| log.append(payload).ok())
                .is_some()
        });
        if !appended {
            break;
        }
        moved += 1;
    }
    if moved > 0 {
        p5!(
            "msglog: migrated {moved} records from the flash tail to the card (one-time, {} kept of {} scanned)",
            MIGRATE_RECORDS.min(found),
            found
        );
    }
}

// ---------------------------------------------------------------------------
// Frame capture (#140, build-time dev gate). `BITCHAT_CAP=1` mounts a second MsgLog
// window on the card and records every frame the radio funnels, exactly as it crossed
// the GATT: received writes (dir `r`) at the two receive funnels, sent frames
// pre-fragmentation (dir `t`) in the two send funnels — relays and outbox flushes
// included, because they leave through the same funnels. Payload layout:
//   [0]=0xC1 magic | [1]=dir | [2]=link index (0xFF = n/a) | [3..5]=wire len (u16 LE) |
//   [5..9]=wall seconds (u32 LE) | [9..]=the bytes, truncated at 504 (writes longer
//   than that are the rare >MTU value; the header keeps the true length).
// Everything on the wire is ciphertext or already-public (announces, digests) —
// capture never holds plaintext (`docs/research/10-sd-card.md` §6).
//
// OFF by default: an append is ~20-40 ms of bit-banged bus inside a link task — a
// latency a bench session accepts and a phone's link supervision may not. The ring is
// `capdump`-able from the console (newest records as hex, replayed host-side).
// ---------------------------------------------------------------------------
const CAPTURE: bool = option_env!("BITCHAT_CAP").is_some();

/// `0xC1` + dir + link + len(u16) + ts(u32): the capture record's header.
const CAP_HDR_LEN: usize = 9;
const CAP_BYTES_MAX: usize = cyd_board::msglog::MSG_PAYLOAD_MAX - CAP_HDR_LEN;

type CaptureLog = cyd_board::msglog::MsgLog<cyd_board::store::Region<SdGate>>;

static CAP_LOG: NonReentrantMutex<Option<CaptureLog>> = NonReentrantMutex::new(None);
static CAP_FAULTS: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
/// One capture record staged here, not on a link task's stack (the msglog's own append
/// frame sits under it; both together would be ~1.3 KB of stack the rx task does not
/// have to spare).
static CAP_STAGING: NonReentrantMutex<[u8; cyd_board::msglog::MSG_PAYLOAD_MAX]> =
    NonReentrantMutex::new([0; cyd_board::msglog::MSG_PAYLOAD_MAX]);

fn cap_init() {
    if !CAPTURE {
        return;
    }
    // Card presence first, mount outside the lock — the mount's restore I/O goes through
    // `SdGate`, which locks `SD_CARD` again; `NonReentrantMutex` panics on the nesting.
    let card_up = SD_CARD.with(|slot| slot.is_some());
    let mounted = if !card_up {
        false
    } else {
        let region = cyd_board::store::Region::new(SdGate, SD_CAPTURE_BASE, SD_CAPTURE_LEN);
        CAP_LOG.with(|cap| {
            cap.as_mut().map(|_| true).unwrap_or_else(|| {
                match cyd_board::msglog::MsgLog::mount(region, cyd_board::msglog::MSG_SECTOR_LEN) {
                    Ok(log) => {
                        *cap = Some(log);
                        true
                    }
                    Err(_) => false,
                }
            })
        })
    };
    if mounted {
        // p5!/format_args prints without allocating — this runs BEFORE the heap
        // exists (`heap_allocator!` comes later in `main`, after the whole shallow
        // init chain), so an `alloc::format!` here fails the whole boot (bench
        // 2026-12-17: "memory allocation of 46 bytes failed" right after the
        // msglog line).
        p5!(
            "cap: capture ring on {} KiB @ {:#x}",
            SD_CAPTURE_LEN / 1024,
            SD_CAPTURE_BASE
        );
    } else {
        p5!("cap: capture requested but no usable card — off for this boot");
    }
}

/// Record one frame crossing the radio. Safe to call from any task: the gate and the
/// faults check are atomics, the staging buffer and the log each sit behind their own
/// non-reentrant mutex, and a card that refuses three appends in a row turns capture
/// off for the session (the same rule `msglog_append` applies).
fn cap_record(dir: u8, link: u8, bytes: &[u8]) {
    if !CAPTURE || CAP_FAULTS.load(Ordering::SeqCst) >= 3 || bytes.is_empty() {
        return;
    }
    let wire_len = bytes.len();
    let take = wire_len.min(CAP_BYTES_MAX);
    let ts = (wall_ms() / 1000) as u32;
    CAP_STAGING.with(|staging| {
        staging[0] = 0xC1;
        staging[1] = dir;
        staging[2] = link;
        staging[3..5].copy_from_slice(&(wire_len as u16).to_le_bytes());
        staging[5..9].copy_from_slice(&ts.to_le_bytes());
        staging[9..9 + take].copy_from_slice(&bytes[..take]);
        let appended = CAP_LOG.with(|slot| {
            slot.as_mut()
                .and_then(|log| log.append(&staging[..CAP_HDR_LEN + take]).ok())
                .is_some()
        });
        if appended {
            CAP_FAULTS.store(0, Ordering::SeqCst);
        } else {
            let faults = CAP_FAULTS.fetch_add(1, Ordering::SeqCst) + 1;
            if faults == 1 || faults == 3 {
                p5!("cap: append failed ({faults}) — capture degrades after the third");
            }
        }
    });
}

/// `capdump [n]` — the newest `n` capture records as hex lines a host test replays.
/// Direction and link come back with each record; the byte count is the WIRE length,
/// so a truncated capture (>504 bytes) is visible instead of silently short.
fn cap_dump(newest: usize) {
    if !CAPTURE {
        p5!("cap: not a BITCHAT_CAP=1 build — nothing was captured");
        return;
    }
    let mut budget = newest;
    CAP_LOG.with(|slot| {
        let Some(log) = slot.as_mut() else {
            p5!("cap: no capture ring this boot");
            return;
        };
        log.scan_newest_first(|record| {
            if budget == 0 {
                return false;
            }
            budget -= 1;
            let body = record.payload;
            if body.len() < CAP_HDR_LEN || body[0] != 0xC1 {
                p5!("cap: record {} does not decode — skipped", record.seq);
                return true;
            }
            let wire_len = u16::from_le_bytes([body[3], body[4]]) as usize;
            let held = body.len() - CAP_HDR_LEN;
            let mut hex = alloc::string::String::new();
            for b in &body[CAP_HDR_LEN..] {
                use core::fmt::Write as _;
                let _ = write!(hex, "{b:02x}");
            }
            p5!(
                "cap: seq={} dir={} link={} wire={} held={} ts={} {}{}",
                record.seq,
                body[1] as char,
                body[2],
                wire_len,
                held,
                u32::from_le_bytes([body[5], body[6], body[7], body[8]]),
                hex,
                if wire_len > held { " …TRUNCATED" } else { "" }
            );
            true
        });
    });
}

// ---------------------------------------------------------------------------
// Group table in the NVS log — the same append-only store as the identity (sectors
// 0xC000–0xDFFF), one [`cyd_board::store::Key::GroupN`] record per group, CRC-checked and
// torn-write-safe by construction (#24). Before this the table was a hand-rolled raw sector
// at 0xE000 with an FNV-1a checksum and an unchecked name_len; that sector is migrated once
// on the first boot that finds no group records in the log, then erased.
//
// Record layout, [`cyd_board::store::GROUP_RECORD_LEN`] bytes:
// id(16) + key(32) + epoch(4, LE) + name_len(1) + name(24, zero-padded).
// ---------------------------------------------------------------------------

/// Set when the group table changed since the last flash write; the status loop flushes it.
static GROUP_STORE_DIRTY: AtomicBool = AtomicBool::new(false);

/// The favourite peer ids, in the order they were pinned: count in `.1`, ids in `.0[..count]`.
static FAVOURITES: NonReentrantMutex<([[u8; 8]; cyd_board::store::FAVOURITE_SLOTS], usize)> =
    NonReentrantMutex::new(([[0u8; 8]; cyd_board::store::FAVOURITE_SLOTS], 0));

/// Set when the favourites changed since the last flash write; the status loop flushes it.
static FAVOURITES_DIRTY: AtomicBool = AtomicBool::new(false);

/// The legacy group sector (pre-#24), read once for migration and then erased.
const LEGACY_GROUP_STORE_OFFSET: u32 = 0xE000;
const LEGACY_GROUP_STORE_MAGIC: &[u8; 8] = b"CYDGRP01";
const LEGACY_GROUP_STORE_USED: usize =
    (13 + cyd_board::store::GROUP_SLOTS * cyd_board::store::GROUP_RECORD_LEN + 3) & !3;

/// FNV-1a, 32-bit — only used to validate the legacy sector during the one-time migration.
fn fnv1a(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for b in bytes {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Encode one group as a fixed-width record.
fn group_record_encode(
    id: &[u8; 16],
    key: &[u8; 32],
    epoch: u32,
    name: &[u8],
) -> [u8; cyd_board::store::GROUP_RECORD_LEN] {
    let mut rec = [0u8; cyd_board::store::GROUP_RECORD_LEN];
    rec[..16].copy_from_slice(id);
    rec[16..48].copy_from_slice(key);
    rec[48..52].copy_from_slice(&epoch.to_le_bytes());
    let len = core::cmp::min(name.len(), cyd_board::store::MAX_GROUP_NAME);
    rec[52] = len as u8;
    rec[53..53 + len].copy_from_slice(&name[..len]);
    rec
}

/// One decoded group record.
type GroupRecord<'a> = ([u8; 16], [u8; 32], u32, &'a [u8]);

/// Decode one group record. Every byte is untrusted flash: `name_len` is bounds-checked
/// before any slice is taken, so a corrupt record is skipped, never a panic (#24).
fn group_record_decode(rec: &[u8]) -> Option<GroupRecord<'_>> {
    if rec.len() != cyd_board::store::GROUP_RECORD_LEN {
        return None;
    }
    let name_len = rec[52] as usize;
    if name_len > cyd_board::store::MAX_GROUP_NAME {
        return None;
    }
    let mut id = [0u8; 16];
    id.copy_from_slice(&rec[..16]);
    let mut key = [0u8; 32];
    key.copy_from_slice(&rec[16..48]);
    let epoch = u32::from_le_bytes([rec[48], rec[49], rec[50], rec[51]]);
    Some((id, key, epoch, &rec[53..53 + name_len]))
}

/// Load one group record from the log into the node and the name table.
fn load_group_record(rec: &[u8]) -> bool {
    match group_record_decode(rec) {
        Some((id, key, epoch, name)) => {
            let group = bitchat_node::Group::unnamed(id, key, epoch);
            if node(|n| n.join_group(group)).unwrap_or(false) {
                remember_group_name(id, name);
                p5!(
                    "group store: loaded {:02x?} epoch={} name=\"{}\"",
                    id,
                    epoch,
                    ascii(name)
                );
                true
            } else {
                false
            }
        }
        None => {
            p5!("group store: a record failed validation — skipped, not panicked on (#24)");
            false
        }
    }
}

/// Read the stored groups into the node and the name table. Called once at boot, after
/// [`identity_init`] (the log is mounted there). If the log has no group records but the
/// legacy 0xE000 sector does, it is imported once and erased.
fn group_store_load() {
    use cyd_board::store::Key;
    let mut loaded = 0usize;
    IDENTITY_STORE.with(|slot| {
        let Some(store) = slot.as_mut() else {
            return;
        };
        for key in Key::GROUPS {
            let mut rec = [0u8; cyd_board::store::GROUP_RECORD_LEN];
            if store.read_into(key, &mut rec) == Ok(cyd_board::store::GROUP_RECORD_LEN)
                && load_group_record(&rec)
            {
                loaded += 1;
            }
        }
    });
    if loaded == 0 {
        legacy_group_store_migrate();
    }
    if loaded > 0 {
        p5!("group store: {} group(s) from the NVS log", loaded);
    }
}

/// One-time migration: if the log has no groups but the legacy 0xE000 sector does, import its
/// records into the log and erase the sector, so the raw-sector format is gone for good.
fn legacy_group_store_migrate() {
    use cyd_board::store::Key;
    #[repr(align(4))]
    struct Aligned([u8; LEGACY_GROUP_STORE_USED]);
    let mut image = Aligned([0xFF; LEGACY_GROUP_STORE_USED]);
    let mut flash =
        esp_storage::FlashStorage::new(unsafe { esp_hal::peripherals::Peripherals::steal().FLASH });
    // 0xE000 and LEGACY_GROUP_STORE_USED are both multiples of 4, so this stays on
    // read_nor's word-aligned direct path (no 4 KiB stack buffer).
    if flash
        .read_nor(LEGACY_GROUP_STORE_OFFSET, &mut image.0)
        .is_err()
        || &image.0[..8] != LEGACY_GROUP_STORE_MAGIC
    {
        return; // never written, or unreadable: nothing to migrate
    }
    let count = image.0[8] as usize;
    if count > cyd_board::store::GROUP_SLOTS {
        return;
    }
    let crc_stored = u32::from_le_bytes([image.0[9], image.0[10], image.0[11], image.0[12]]);
    let end = 13 + count * cyd_board::store::GROUP_RECORD_LEN;
    if fnv1a(&image.0[13..end]) != crc_stored {
        p5!("group store: legacy sector checksum mismatch — not migrated");
        return;
    }
    let mut imported = 0usize;
    for (slot, record) in image.0[13..end]
        .chunks(cyd_board::store::GROUP_RECORD_LEN)
        .enumerate()
    {
        // load_group_record validates name_len; anything bad is skipped, not panicked on.
        if let Some((id, key, epoch, name)) = group_record_decode(record)
            && IDENTITY_STORE.with(|s| {
                s.as_mut().map(|store| {
                    store.write(
                        Key::GROUPS[slot],
                        &group_record_encode(&id, &key, epoch, name),
                    )
                })
            }) == Some(Ok(()))
        {
            let group = bitchat_node::Group::unnamed(id, key, epoch);
            if node(|n| n.join_group(group)).unwrap_or(false) {
                remember_group_name(id, name);
                imported += 1;
            }
        }
    }
    if imported > 0 {
        let _ = flash.erase(LEGACY_GROUP_STORE_OFFSET, LEGACY_GROUP_STORE_OFFSET + 4096);
        p5!(
            "group store: migrated {} group(s) from the legacy 0xE000 sector into the NVS log, sector erased (#24)",
            imported
        );
    }
}

/// Write the current group table (node keys + names) back to the log: one record per group
/// slot in use, tombstones for the slots that are now free.
fn group_store_save() {
    use cyd_board::store::Key;
    // Snapshot what is stored: the node's groups and the names beside them.
    // NB: `node()` is a NonReentrantMutex — read the key inside this one
    // closure instead of calling n_group(), which would lock it again.
    let groups: alloc::vec::Vec<([u8; 16], [u8; 32], u32)> = node(|n| {
        n.group_ids()
            .copied()
            .map(|id| {
                let (key, epoch) = n
                    .group_key(&id)
                    .map(|g| (g.key, g.epoch))
                    .unwrap_or(([0u8; 32], 0));
                (id, key, epoch)
            })
            .collect()
    })
    .unwrap_or_default();
    IDENTITY_STORE.with(|slot| {
        let Some(store) = slot.as_mut() else {
            return;
        };
        let count = core::cmp::min(groups.len(), cyd_board::store::GROUP_SLOTS);
        for (slot, (id, key, epoch)) in groups.iter().take(count).enumerate() {
            let name = group_name(*id).unwrap_or_default();
            let rec = group_record_encode(id, key, *epoch, name.as_bytes());
            if store.write(Key::GROUPS[slot], &rec).is_err() {
                p5!(
                    "group store: write of slot {} failed — lives until the next reboot",
                    slot
                );
            }
        }
        // Slots beyond the current count are tombstoned so a removed group does not come back.
        for slot in count..cyd_board::store::GROUP_SLOTS {
            let _ = store.erase_key(Key::GROUPS[slot]);
        }
        p5!("group store: wrote {} group(s) to the NVS log", count);
    });
}

/// Encode the favourites table as its fixed-width record: count(1) + ids(8 each).
fn favourite_record_encode(ids: &[[u8; 8]]) -> [u8; cyd_board::store::FAVOURITE_RECORD_LEN] {
    let mut rec = [0u8; cyd_board::store::FAVOURITE_RECORD_LEN];
    let count = core::cmp::min(ids.len(), cyd_board::store::FAVOURITE_SLOTS);
    rec[0] = count as u8;
    for (i, id) in ids.iter().take(count).enumerate() {
        rec[1 + i * 8..1 + (i + 1) * 8].copy_from_slice(id);
    }
    rec
}

/// Decode a favourites record into (ids, count). Every byte is untrusted flash: `count` is
/// bounds-checked before any id is copied, so a corrupt record is skipped, never a panic.
fn favourite_record_decode(
    rec: &[u8],
) -> Option<([[u8; 8]; cyd_board::store::FAVOURITE_SLOTS], usize)> {
    if rec.len() != cyd_board::store::FAVOURITE_RECORD_LEN {
        return None;
    }
    let count = rec[0] as usize;
    if count > cyd_board::store::FAVOURITE_SLOTS {
        return None;
    }
    let mut ids = [[0u8; 8]; cyd_board::store::FAVOURITE_SLOTS];
    for (i, id) in ids.iter_mut().enumerate().take(count) {
        id.copy_from_slice(&rec[1 + i * 8..1 + (i + 1) * 8]);
    }
    Some((ids, count))
}

/// Persist the favourites table on the status tick, one record for the whole set.
fn favourite_save() {
    use cyd_board::store::Key;
    let rec = FAVOURITES.with(|f| favourite_record_encode(&f.0[..f.1]));
    IDENTITY_STORE.with(|slot| {
        if let Some(store) = slot.as_mut()
            && store.write(Key::Favourites, &rec).is_err()
        {
            p5!("favourites: could not persist to the NVS log — lives until the next reboot");
        }
    });
}

/// Load the favourites table from the log at boot (#22).
fn favourite_load() {
    use cyd_board::store::Key;
    IDENTITY_STORE.with(|slot| {
        let Some(store) = slot.as_mut() else {
            return;
        };
        let mut rec = [0u8; cyd_board::store::FAVOURITE_RECORD_LEN];
        if store.read_into(Key::Favourites, &mut rec) == Ok(cyd_board::store::FAVOURITE_RECORD_LEN)
            && let Some((ids, count)) = favourite_record_decode(&rec)
        {
            FAVOURITES.with(|f| {
                f.0 = ids;
                f.1 = count;
            });
            p5!("favourites: loaded {} from the NVS log", count);
        }
    });
}

/// Restore the last-known wall clock from the NVS log at boot (#28): the offset becomes
/// `wall - boot_at_save`, so frames we send right after a reboot are stamped in real time
/// instead of ~1970. Power-off time is not counted (no RTC) — the estimate is stale by the
/// downtime and the first peer sample beyond jitter corrects it.
fn clock_load() {
    use cyd_board::store::Key;
    IDENTITY_STORE.with(|slot| {
        let Some(store) = slot.as_mut() else {
            return;
        };
        let mut rec = [0u8; cyd_board::store::CLOCK_RECORD_LEN];
        if store.read_into(Key::Clock, &mut rec) == Ok(cyd_board::store::CLOCK_RECORD_LEN) {
            let wall = u64::from_le_bytes(rec[..8].try_into().unwrap_or([0; 8]));
            let boot_at_save = u64::from_le_bytes(rec[8..].try_into().unwrap_or([0; 8]));
            if wall > 0 && CLOCK.with(|c| c.restore(wall, boot_at_save)) {
                p5!(
                    "nvs: clock restored from the log (wall={}, saved at uptime {} ms) — synced",
                    wall,
                    boot_at_save
                );
            }
        }
    });
}

/// Persist (wall_ms, boot_ms) on the status tick, only while synced (#28).
fn clock_save() {
    use cyd_board::store::Key;
    if !CLOCK.with(|c| c.synced()) {
        return;
    }
    let mut rec = [0u8; cyd_board::store::CLOCK_RECORD_LEN];
    rec[..8].copy_from_slice(&wall_ms().to_le_bytes());
    rec[8..].copy_from_slice(&boot_ms().to_le_bytes());
    IDENTITY_STORE.with(|slot| {
        if let Some(store) = slot.as_mut()
            && store.write(Key::Clock, &rec).is_err()
        {
            p5!("nvs: could not persist the clock");
        }
    });
}

/// Is this peer pinned as a favourite?
fn is_favourite(id: [u8; 8]) -> bool {
    FAVOURITES.with(|f| f.0[..f.1].contains(&id))
}

/// One remembered peer: the id and the nickname it announced (#120). The live peer table
/// is presence-scoped — a peer is forgotten 30 s after its last word — but the
/// conversation list still needs a name for it: an offline favourite's row and a "recent"
/// row both label from this cache, falling back to the peer id when even it is empty.
struct KnownPeer {
    id: [u8; 8],
    nick: [u8; cyd_board::store::MAX_NICKNAME],
    nick_len: usize,
}

/// The name cache, mirrored one slot per key into the NVS log (`Key::PeerName0..`), so it
/// survives a reboot — the exact case #120 grew out of (a board rebooted mid-session and
/// its row vanished from the peer's dropdown within 30 s, chat unreachable).
static KNOWN_PEERS: NonReentrantMutex<[Option<KnownPeer>; cyd_board::store::PEER_NAME_SLOTS]> =
    NonReentrantMutex::new([const { None }; cyd_board::store::PEER_NAME_SLOTS]);
/// Set when the name cache changed since the last flash write; the status loop flushes it.
static PEER_NAMES_DIRTY: AtomicBool = AtomicBool::new(false);
/// Round-robin eviction cursor: the cache names the conversation list, it is not a trust
/// store, so the slot a new peer takes when all are full is simply the next one.
static PEER_NAME_CURSOR: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Remember a peer's announced name (#120). A changed nickname updates in place; a new
/// peer takes a free slot, else evicts the cursor's.
fn peer_name_note(id: [u8; 8], nick: &[u8]) {
    if nick.is_empty() {
        return;
    }
    let n = core::cmp::min(nick.len(), cyd_board::store::MAX_NICKNAME);
    KNOWN_PEERS.with(|slots| {
        if let Some(slot) = slots.iter_mut().flatten().find(|p| p.id == id) {
            if slot.nick[..slot.nick_len] != nick[..n] {
                slot.nick[..n].copy_from_slice(&nick[..n]);
                slot.nick_len = n;
                PEER_NAMES_DIRTY.store(true, Ordering::SeqCst);
            }
            return;
        }
        let slot = match slots.iter_mut().find(|s| s.is_none()) {
            Some(slot) => slot,
            None => {
                let i = PEER_NAME_CURSOR.fetch_add(1, Ordering::SeqCst) % slots.len();
                &mut slots[i]
            }
        };
        let mut kp = KnownPeer {
            id,
            nick: [0u8; cyd_board::store::MAX_NICKNAME],
            nick_len: n,
        };
        kp.nick[..n].copy_from_slice(&nick[..n]);
        *slot = Some(kp);
        PEER_NAMES_DIRTY.store(true, Ordering::SeqCst);
    });
}

/// Persist the name cache, one record per occupied slot (#120). A slot evicted in RAM
/// keeps its stale flash record, which a reboot reloads as a name for a peer the list may
/// not show — harmless by construction: the cache only ever supplies display labels.
fn peer_name_save() {
    use cyd_board::store::{Key, peer_name_entry_encode};
    IDENTITY_STORE.with(|slot| {
        let Some(store) = slot.as_mut() else {
            return;
        };
        KNOWN_PEERS.with(|slots| {
            for (i, key) in Key::PEER_NAMES.iter().enumerate() {
                let Some(peer) = slots[i].as_ref() else {
                    continue;
                };
                let rec = peer_name_entry_encode(&peer.id, &peer.nick);
                if store.write(*key, &rec).is_err() {
                    p5!(
                        "peer names: could not persist slot {} — lives until the next reboot",
                        i
                    );
                }
            }
        });
    });
}

/// Load the name cache from the log at boot (#120).
fn peer_name_load() {
    use cyd_board::store::{Key, peer_name_entry_decode};
    IDENTITY_STORE.with(|slot| {
        let Some(store) = slot.as_mut() else {
            return;
        };
        let mut rec = [0u8; cyd_board::store::PEER_NAME_ENTRY_LEN];
        let mut loaded = 0usize;
        for (i, key) in Key::PEER_NAMES.iter().enumerate() {
            if store.read_into(*key, &mut rec) != Ok(cyd_board::store::PEER_NAME_ENTRY_LEN) {
                continue;
            }
            let Some((id, nick, nick_len)) = peer_name_entry_decode(&rec) else {
                continue;
            };
            KNOWN_PEERS.with(|slots| {
                if slots[i].is_none() {
                    slots[i] = Some(KnownPeer { id, nick, nick_len });
                    loaded += 1;
                }
            });
        }
        if loaded > 0 {
            p5!("peer names: loaded {} from the NVS log", loaded);
        }
    });
}

/// The row label for a peer that may not be in the live table any more (#120): the name
/// cache, then the live table, then the id rendered the way an unknown peer renders.
fn peer_display_label(id: [u8; 8]) -> alloc::string::String {
    let cached = KNOWN_PEERS.with(|slots| {
        slots.iter().flatten().find(|p| p.id == id).and_then(|p| {
            (p.nick_len > 0)
                .then(|| alloc::string::String::from_utf8_lossy(&p.nick[..p.nick_len]).into_owned())
        })
    });
    let nick = cached.or_else(|| {
        node(|n| {
            n.peers().find(|(pid, _)| *pid == id).and_then(|(_, nick)| {
                (!nick.is_empty())
                    .then(|| alloc::string::String::from_utf8_lossy(nick).into_owned())
            })
        })
        .flatten()
    });
    match nick {
        Some(nick) => alloc::format!("@{}", nick),
        None => alloc::format!("@{:02X?}", id),
    }
}

/// The bare display name of a peer, for the sender row above a bubble (#159): the name
/// cache, then the live peer table, then a short id form — the same `=XXXX` shape the
/// room list uses for an unnamed group, never an empty string and never "[c0, …]"
/// array debug output. Callers that want the `@`-prefixed label use
/// [`peer_display_label`].
fn peer_display_name(id: [u8; 8]) -> alloc::string::String {
    let cached = KNOWN_PEERS.with(|slots| {
        slots.iter().flatten().find(|p| p.id == id).and_then(|p| {
            (p.nick_len > 0)
                .then(|| alloc::string::String::from_utf8_lossy(&p.nick[..p.nick_len]).into_owned())
        })
    });
    let nick = cached.or_else(|| {
        node(|n| {
            n.peers().find(|(pid, _)| *pid == id).and_then(|(_, nick)| {
                (!nick.is_empty())
                    .then(|| alloc::string::String::from_utf8_lossy(nick).into_owned())
            })
        })
        .flatten()
    });
    nick.unwrap_or_else(|| alloc::format!("={:02X}{:02X}", id[0], id[1]))
}

/// Is this DM already a row of the conversation list? (Live peers and offline favourites
/// are listed before the recents walk, which must not repeat them.)
fn dm_listed(out: &[(Target, alloc::string::String, alloc::string::String)], id: &[u8; 8]) -> bool {
    out.iter()
        .any(|(t, _, _)| matches!(t, Target::Dm(p) if p == id))
}

/// Remember a DM target's newest arrival for the recents list (#120).
fn recents_upsert(recents: &mut alloc::vec::Vec<([u8; 8], u32)>, id: [u8; 8], seq: u32) {
    match recents.iter_mut().find(|(i, _)| *i == id) {
        Some(entry) if entry.1 < seq => entry.1 = seq,
        Some(_) => {}
        None => recents.push((id, seq)),
    }
}

// ---------------------------------------------------------------------------
// NVS identity store: the Noise static key, the Ed25519 seed and the nickname,
// in two sectors of the otherwise-unused `nvs` partition, via the host-tested
// append-only log in `cyd_board::store` (issue #22). The group store keeps the
// last sector (0xE000) for now; moving it onto this log is a follow-up.
// ---------------------------------------------------------------------------

/// Offset of the identity log: sectors 0xC000 and 0xD000 of the `nvs` partition
/// (0x9000..0xF000), which nothing else in this firmware uses.
const IDENTITY_STORE_OFFSET: u32 = 0xC000;
/// Two 4 KiB sectors — what `cyd_board::store::Store` wants (`SECTORS = 2`).
const IDENTITY_STORE_LEN: u32 = 2 * cyd_board::store::SECTOR_LEN as u32;

/// A word-aligned 4-byte buffer, so `read_nor`/`write_nor` take their direct path
/// (esp-storage 0.11 without `bytewise-read` refuses unaligned offsets *and* lengths).
#[repr(align(4))]
struct Word([u8; 4]);

/// `cyd_board::store::Flash` over the whole internal flash at absolute offsets, via
/// esp-storage 0.11. The store reads and writes *records* at arbitrary offsets, so this
/// adapter works word by word: reads pull the containing aligned words, writes do a
/// read-modify-write per word (`current & new` — NOR programming can only clear bits).
/// Erase is sector-granular already, which is what the store asks for. Bounds of the
/// *region* live in [`cyd_board::store::Region`] (host-tested), not here.
struct RawFlash(esp_storage::FlashStorage<'static>);

impl cyd_board::store::Flash for RawFlash {
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), cyd_board::store::Error> {
        let mut at = offset;
        let mut done = 0;
        while done < buf.len() {
            let word_off = (at & !3) as u32;
            let mut word = Word([0u8; 4]);
            self.0
                .read_nor(word_off, &mut word.0)
                .map_err(|_| cyd_board::store::Error::Flash)?;
            let skip = at & 3;
            let take = core::cmp::min(4 - skip, buf.len() - done);
            buf[done..done + take].copy_from_slice(&word.0[skip..skip + take]);
            at += take;
            done += take;
        }
        Ok(())
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), cyd_board::store::Error> {
        let mut at = offset;
        let mut done = 0;
        while done < data.len() {
            let word_off = (at & !3) as u32;
            let mut word = Word([0xFF; 4]);
            if let Err(e) = self.0.read_nor(word_off, &mut word.0) {
                p5!(
                    "flash: read_nor failed at 0x{word_off:x} ({} bytes pending): {:?}",
                    data.len() - done,
                    e
                );
                return Err(cyd_board::store::Error::Flash);
            }
            let skip = at & 3;
            let take = core::cmp::min(4 - skip, data.len() - done);
            for i in 0..take {
                // NOR rule: programming clears bits only, so the byte that lands is
                // `current & new`.
                word.0[skip + i] &= data[done + i];
            }
            self.0.write_nor(word_off, &word.0).map_err(|e| {
                p5!(
                    "flash: write_nor failed at 0x{word_off:x} ({} bytes pending): {:?}",
                    data.len() - done,
                    e
                );
                cyd_board::store::Error::Flash
            })?;
            at += take;
            done += take;
        }
        Ok(())
    }

    fn erase(&mut self, offset: usize, len: usize) -> Result<(), cyd_board::store::Error> {
        self.0
            .erase(offset as u32, (offset + len) as u32)
            .map_err(|_| cyd_board::store::Error::Flash)
    }

    fn len(&self) -> usize {
        // 4 MB flash; only ever used through a `Region` window, which is what bounds-checks.
        4 * 1024 * 1024
    }
}

type IdentityStore = cyd_board::store::Store<cyd_board::store::Region<RawFlash>>;

static IDENTITY_STORE: NonReentrantMutex<Option<IdentityStore>> = NonReentrantMutex::new(None);
/// The identity secrets for this boot, filled by [`identity_init`] before [`node_init`].
static IDENTITY_SECRETS: NonReentrantMutex<([u8; 32], [u8; 32])> =
    NonReentrantMutex::new(([0u8; 32], [0u8; 32]));
/// A nickname read from NVS, applied to the node right after [`node_init`].
static STORED_NICKNAME: NonReentrantMutex<([u8; cyd_board::store::MAX_NICKNAME], usize)> =
    NonReentrantMutex::new(([0u8; cyd_board::store::MAX_NICKNAME], 0));
/// True when this boot's identity is the public dev seed — detected from the running key
/// material ([`identity::is_dev_seed`]), not from a build flag: a dev seed is minted under
/// `ALLOW_DEV_IDENTITY=1` but persists in NVS, so a later build without the flag can still
/// be running one (#66). The #23 session gate keys off this, so a persisted or TRNG
/// identity is never refused.
static DEV_SEED_IN_USE: AtomicBool = AtomicBool::new(false);
/// Set when the nickname changed since the last flash write; flushed on the status tick.
static NICKNAME_DIRTY: AtomicBool = AtomicBool::new(false);

/// The #23 gate: refuse sessions/DMs on a dev-seed identity in a build that did not opt in.
/// The detection ([`DEV_SEED_IN_USE`]) is set by [`identity_init`] from the running keys,
/// which is what makes the second conjunct reachable (#66).
fn dev_seed_identity() -> bool {
    identity::refuse_dev_seed_sessions(DEV_SEED_IN_USE.load(Ordering::SeqCst), ALLOW_DEV_IDENTITY)
}

/// Load the identity from NVS, or create and persist one on first boot (#22).
///
/// Called from `main` before [`node_init`] — not inside it, for the same stack reason as the
/// group store: `node_init`'s frame holds the node-sized temporary, and the flash read's call
/// chain must not sit on top of it. Secrets land in [`IDENTITY_SECRETS`]; a stored nickname in
/// [`STORED_NICKNAME`].
fn identity_init() {
    use cyd_board::store::{Key, Store};
    let storage =
        esp_storage::FlashStorage::new(unsafe { esp_hal::peripherals::Peripherals::steal().FLASH });
    let region = cyd_board::store::Region::new(
        RawFlash(storage),
        IDENTITY_STORE_OFFSET as usize,
        IDENTITY_STORE_LEN as usize,
    );
    let mut store = match Store::mount(region) {
        Ok(store) => store,
        Err(e) => {
            // Unreadable store: fall back to a fresh TRNG identity in RAM. It is not
            // persisted, so the next boot tries again — the failure is logged loudly.
            p5!(
                "nvs: identity store mount failed ({:?}) — using a non-persisted TRNG identity",
                e
            );
            let rng = Rng::new();
            let mut noise = [0u8; 32];
            let mut signing = [0u8; 32];
            rng.read(&mut noise);
            rng.read(&mut signing);
            IDENTITY_SECRETS.with(|s| *s = (noise, signing));
            return;
        }
    };
    let mut noise = [0u8; 32];
    let mut signing = [0u8; 32];
    let have_noise = store.read_into(Key::NoiseStatic, &mut noise).is_ok();
    let have_signing = store.read_into(Key::SigningSeed, &mut signing).is_ok();
    if have_noise && have_signing {
        p5!(
            "nvs: identity loaded from flash at 0x{:x} (survives reboot and reflash)",
            IDENTITY_STORE_OFFSET
        );
    } else {
        // First boot, or a torn first write (only one of the two keys present): make a pair.
        // Dev seeds only when the build explicitly opted in (bench reproducibility across
        // reflashes — NVS survives a reflash, so they are persisted too); anything else gets
        // a TRNG identity, which is the permanent fix for #23.
        if ALLOW_DEV_IDENTITY {
            let generation = identity_generation();
            noise = identity::generation_seed(*identity::DEV_SEED_DOMAIN_NOISE, generation);
            signing = identity::generation_seed(*identity::DEV_SEED_DOMAIN_SIGNING, generation);
            p5!(
                "nvs: empty store — dev-seed identity in use (ALLOW_DEV_IDENTITY=1), persisted (#23); \
                 the keys are derivable from this public repo"
            );
        } else {
            let rng = Rng::new();
            rng.read(&mut noise);
            rng.read(&mut signing);
            p5!("nvs: empty store — generated a fresh TRNG identity, persisting it (#22)");
        }
        if store.write(Key::NoiseStatic, &noise).is_err() {
            p5!("nvs: could not persist the noise key — the identity resets on reboot");
        }
        if store.write(Key::SigningSeed, &signing).is_err() {
            p5!("nvs: could not persist the signing seed — the identity resets on reboot");
        }
    }
    // Detect a dev seed from the keys this boot will actually run, whatever path produced
    // them — loaded from NVS (a dev seed persists across reflashes, so a build without
    // ALLOW_DEV_IDENTITY can load one) or freshly minted (#66).
    let dev_seed = identity::is_dev_seed(&noise, &signing, identity_generation());
    DEV_SEED_IN_USE.store(dev_seed, Ordering::SeqCst);
    if dev_seed && !ALLOW_DEV_IDENTITY {
        p5!(
            "nvs: WARNING — the loaded identity is a public dev seed but this build did not opt in; sessions/DMs will be refused (#23, #66)"
        );
    }
    IDENTITY_SECRETS.with(|s| *s = (noise, signing));
    // Nickname: the stored value wins over the table/build default; persist the default if
    // the store has none.
    let mut nick = [0u8; cyd_board::store::MAX_NICKNAME];
    match store.read_into(Key::Nickname, &mut nick) {
        Ok(len) => {
            STORED_NICKNAME.with(|s| *s = (nick, len));
            p5!("nvs: nickname loaded from flash");
        }
        Err(_) => {
            if store.write(Key::Nickname, nickname().as_bytes()).is_err() {
                p5!("nvs: could not persist the nickname");
            }
        }
    }
    IDENTITY_STORE.with(|slot| *slot = Some(store));
}

/// Persist the node's current nickname, if it changed (called on the status tick).
fn nickname_save() {
    use cyd_board::store::Key;
    let mut buf = [0u8; cyd_board::store::MAX_NICKNAME];
    let len = node(|n| {
        let nick = n.nickname();
        let len = core::cmp::min(nick.len(), buf.len());
        buf[..len].copy_from_slice(&nick.as_bytes()[..len]);
        len
    })
    .unwrap_or(0);
    if len == 0 {
        return;
    }
    IDENTITY_STORE.with(|slot| {
        if let Some(store) = slot.as_mut()
            && store.write(Key::Nickname, &buf[..len]).is_err()
        {
            p5!("nvs: could not persist the nickname");
        }
    });
}

/// The two BLE roles. A role is a *direction*, not a link: the console's `dmc`/`dmp` name it,
/// and each role owns [`SLOTS`] links.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LinkRole {
    Central,
    Peripheral,
}

/// Links each role can serve at once.
///
/// Two for the peripheral role, because the peer that dials a board and the peer that board dials
/// are different devices that can be in the room at the same time: the phone connects to both
/// boards (each board serves it as peripheral), and then c1 dials c2 as central. A one-slot
/// peripheral role is what made that impossible — c2's peripheral slot was already carrying the
/// phone, so c1's new link got an HCI connection and then no GATT server, and its service
/// discovery failed with `BleHost(Timeout)` after ~20 s (2026-12-13, `docs/bringup-log.md`).
///
/// The central role keeps one slot: two peripheral slots plus one central is what a three-device
/// mesh needs, and [`CONNECTIONS_MAX`] (the controller's own limit) is 2 links anyway.
const SLOTS: usize = 2;

/// Entries in every per-link table: one role block per [`LinkRole`], [`SLOTS`] wide in total.
/// `LinkId::index()` is what keeps the two numbers in step.
const ROLE_SLOTS: usize = 2 * SLOTS;

impl LinkRole {
    /// First index of this role's block in the per-link tables.
    const fn base(self) -> usize {
        match self {
            LinkRole::Central => 0,
            LinkRole::Peripheral => SLOTS,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            LinkRole::Central => "central",
            LinkRole::Peripheral => "peripheral",
        }
    }

    /// The other role — i.e. the direction a frame that arrived in this one may be relayed to.
    const fn other(self) -> Self {
        match self {
            LinkRole::Central => LinkRole::Peripheral,
            LinkRole::Peripheral => LinkRole::Central,
        }
    }

    /// This role's links, in slot order, for the console's "first slot that can take it" lookups.
    const fn links(self) -> [LinkId; SLOTS] {
        let mut links = [LinkId::slot(self, 0); SLOTS];
        let mut slot = 0;
        while slot < SLOTS {
            links[slot] = LinkId::slot(self, slot as u8);
            slot += 1;
        }
        links
    }
}

/// One specific link: a role **and** the slot inside that role.
///
/// Everything that used to be keyed by [`LinkRole`] alone — the peer of the established session,
/// the console's queued frame, the relay slot, the per-link state in [`Stats`] — is keyed by this
/// instead. The role alone cannot tell two peripheral peers apart, and telling them apart is the
/// whole point: a frame sealed for the phone must not leave over the other board's link, and two
/// links have two MTUs, so one MTU field per role reported the wrong number whenever the phone
/// (251) and a peer at the ATT default (23) were both connected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct LinkId {
    role: LinkRole,
    slot: u8,
}

impl LinkId {
    /// The central role's `slot` (only slot 0 is ever used: the central role serves one link).
    const fn central(slot: u8) -> Self {
        Self {
            role: LinkRole::Central,
            slot,
        }
    }

    /// Peripheral slot `slot`: 0 is the peer the advertiser accepted first, 1 the second.
    const fn peripheral(slot: u8) -> Self {
        Self {
            role: LinkRole::Peripheral,
            slot,
        }
    }

    const fn slot(role: LinkRole, slot: u8) -> Self {
        Self { role, slot }
    }

    /// Index into every per-link table. Roles and slots do not overlap, so this is injective.
    const fn index(self) -> usize {
        self.role.base() + self.slot as usize
    }

    const fn role(self) -> LinkRole {
        self.role
    }

    const fn slot_of(self) -> u8 {
        self.slot
    }

    /// Inverse of [`LinkId::index`].
    const fn from_index(index: usize) -> Self {
        let role = if index < LinkRole::Central.base() + SLOTS {
            LinkRole::Central
        } else {
            LinkRole::Peripheral
        };
        Self {
            role,
            slot: (index - role.base()) as u8,
        }
    }

    /// One word for a log line (`central0`, `peripheral1`), so an action can be attributed to a
    /// link without printing two fields that a reader has to join up.
    const fn label(self) -> &'static str {
        match (self.role, self.slot) {
            (LinkRole::Central, 0) => "central0",
            (LinkRole::Central, _) => "central1",
            (LinkRole::Peripheral, 0) => "peripheral0",
            (LinkRole::Peripheral, _) => "peripheral1",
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
fn set_link(link: LinkId, up: bool, mtu: u16) -> u8 {
    stats(|s| {
        s.slot_up[link.index()] = up;
        s.slot_mtu[link.index()] = if up { mtu } else { 0 };
        let links = s.links();
        if up && links > s.peak_links {
            s.peak_links = links;
        }
        links
    })
}

fn set_mtu(link: LinkId, mtu: u16) {
    stats(|s| s.slot_mtu[link.index()] = mtu);
}

/// Record (or clear) the address a slot is serving.
fn set_link_addr(link: LinkId, addr: Option<Address>) {
    stats(|s| s.slot_addr[link.index()] = addr);
}

/// How many links are currently up (0, 1 or 2 — [`CONNECTIONS_MAX`]).
fn links_up() -> u8 {
    stats(|s| s.links())
}

/// Snapshot of the counters the status line needs, taken in one lock so the line is
/// consistent and the UART write does not happen while the lock is held.
struct Snapshot {
    links: u8,
    peak_links: u8,
    /// Per-link state, indexed by [`LinkId::index`]: `slot_up` says whether that slot is serving
    /// somebody, `slot_mtu` what it negotiated. The status line prints one `slot=up(mtu=N)` per
    /// entry, which is how a run shows the phone and the other board side by side.
    slot_up: [bool; ROLE_SLOTS],
    slot_mtu: [u16; ROLE_SLOTS],
    adv_reports: u32,
    adv_matches: u32,
    linked_skips: u32,
    /// Peers skipped because a bench policy named a different one.
    dial_only_skips: u32,
    /// Advertisers not queued because the dial arbitration gives them the dial (#16).
    dial_arbitrated_skips: u32,
    /// Connections hung up on because no slot was free to serve them.
    link_refused_full: u32,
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
        slot_up: s.slot_up,
        slot_mtu: s.slot_mtu,
        adv_reports: s.adv_reports,
        adv_matches: s.adv_matches,
        linked_skips: s.linked_skips,
        dial_only_skips: s.dial_only_skips,
        dial_arbitrated_skips: s.dial_arbitrated_skips,
        link_refused_full: s.link_refused_full,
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
// The relay slot: one frame the mesh asked us to forward, waiting for the destination link's
// serve future to pick it up.
//
// The links are separate futures with no channel between them, and adding one would mean
// another dependency. So the frame parks here — sized for the largest frame a write can carry —
// and the destination link drains it on its [`POLL_PERIOD`] tick. One slot is enough for the
// common case: nothing is forwarded until it has been sent, and the mesh decremented the TTL
// before parking, exactly as it does for a frame we do not relay ourselves. With two peripheral
// links the single slot can be needed by two destinations within one tick; [`relay_park`] then
// counts the frame it displaced rather than dropping it silently.
// ---------------------------------------------------------------------------

struct RelaySlot {
    /// Link that should send what is in `bytes`, or `None` when the slot is empty.
    for_link: Option<LinkId>,
    len: usize,
    bytes: [u8; FRAME_BUF],
}

impl RelaySlot {
    const fn new() -> Self {
        Self {
            for_link: None,
            len: 0,
            bytes: [0u8; FRAME_BUF],
        }
    }
}

static RELAY: NonReentrantMutex<RelaySlot> = NonReentrantMutex::new(RelaySlot::new());

/// Park `bytes` for `for_link`, replacing anything already there.
///
/// One [`OUT_BUF`]-sized buffer, keyed by destination link rather than by destination role. Two peripheral
/// slots make a *table* of those buffers sound tidier, but it would put ~2 KB of `.bss` on a
/// board where `.bss` and the 46,624-byte main stack share one DRAM region, for a path that has
/// never carried a frame in anger — so the slot stays single and says out loud when it has to
/// choose. The destination link drains it on its next [`POLL_PERIOD`] tick (200 ms), which is
/// normally long before another frame wants the slot.
fn relay_park(for_link: LinkId, bytes: &[u8]) {
    let len = core::cmp::min(bytes.len(), FRAME_BUF);
    // A frame already waiting for a *different* link is lost to the overwrite: count it instead of
    // pretending it was forwarded. (Same link: the newer frame is the one worth sending.)
    let displaced = RELAY.with(|slot| slot.for_link.filter(|held| *held != for_link));
    if let Some(held) = displaced {
        stats(|s| s.relay_dropped += 1);
        p5!(
            "relay: dropping {} bytes parked for the {} link — the {} link needs the one relay slot first",
            RELAY.with(|slot| slot.len),
            held.label(),
            for_link.label()
        );
    }
    stats(|s| s.relay_parked += 1);
    RELAY.with(|slot| {
        slot.bytes[..len].copy_from_slice(&bytes[..len]);
        slot.len = len;
        slot.for_link = Some(for_link);
    });
}

/// Take the parked frame if it is addressed to `link`, copying it into `out`.
fn relay_take(link: LinkId, out: &mut [u8]) -> Option<usize> {
    RELAY.with(|slot| {
        if slot.for_link != Some(link) {
            return None;
        }
        let len = core::cmp::min(slot.len, out.len());
        out[..len].copy_from_slice(&slot.bytes[..len]);
        slot.for_link = None;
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
    // The secrets came from NVS (`identity_init`, run just before this from `main`) — a
    // persisted identity, or a fresh TRNG one on first boot; the compiled-in dev seeds are
    // used only when the build opted in and the store is empty (#22/#23).
    let (noise_static, signing_seed) = IDENTITY_SECRETS.with(|s| *s);
    let identity = Identity::new(noise_static, &signing_seed, nickname());
    NODE.with(|slot| *slot = Some(Node::new(identity)));
    // A nickname persisted in NVS (the settings screen's edits survive a reboot) wins over
    // the table/build default. No flash access here — the value was read in `identity_init`.
    let (nick, len) = STORED_NICKNAME.with(|s| *s);
    if len > 0
        && let Ok(stored) = core::str::from_utf8(&nick[..len])
        && stored != nickname()
    {
        node(|n| n.set_nickname(stored));
        p5!("nvs: applied the stored nickname {:?}", stored);
    }
    // NOTE: the flash load is deliberately NOT here. `Node::new` returns the whole node by value,
    // so this frame holds a 12 KiB temporary for the duration of the call; running the flash read
    // inside `node_init` put its own call chain on top of that temporary and wrote past the main
    // stack guard, halting both boards right after `boot: esp-hal init ok` (2026-12-14). Called
    // from `main` instead, after this frame has been popped.
}

/// Run `f` against the node, or `None` if it was never initialised (only possible if `main`
/// failed before [`node_init`], which is why the call sites log rather than assume).
fn node<R>(f: impl FnOnce(&mut Node) -> R) -> Option<R> {
    NODE.with(|slot| slot.as_mut().map(f))
}

/// Longest body text kept for the screen and the log line. One message's content is at
/// most `bitchat_proto::private_message::MAX_CONTENT` (255) bytes in the standard encoding,
/// so this keeps every standard message whole — the old 96 cut messages mid-word on the
/// screen (bench: "…when text needs to overflo", #68 follow-up). Content beyond 255 bytes
/// (the extended encoding) still truncates here; the length printed next to it says so.
const TEXT_LOG: usize = 255;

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
/// A short label for a peer id in a system line: the nickname if we have tabled one, else the id
/// in hex.
fn peer_label(peer: [u8; 8]) -> alloc::string::String {
    let nick = node(|n| {
        n.peers()
            .find(|(id, _)| *id == peer)
            .map(|(_, nick)| alloc::string::String::from_utf8_lossy(nick).into_owned())
    })
    .flatten();
    match nick {
        Some(nick) if !nick.is_empty() => alloc::format!("@{}", nick),
        _ => alloc::format!("{:02x?}", peer),
    }
}

fn ascii(bytes: &[u8]) -> &str {
    core::str::from_utf8(bytes).unwrap_or("")
}

/// `yes`/`no`, so a state is one word to grep rather than a bool's spelling.
const fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// `up`/`down`, the link-state spelling the status line has always used.
const fn up_word(value: bool) -> &'static str {
    if value { "up" } else { "down" }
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

/// The last few private message ids we have already shown, so a retransmission does not become a
/// second bubble.
///
/// A stock app re-sends a `0x11` until its `delivered` receipt comes back, and on a slow link that
/// means the recipient decrypts the same message several times — on 2026-12-14 one "boom" from the
/// phone appeared three times on the board (`docs/bringup-log.md` §6ze). The wire has an id for
/// exactly this (TLV `0x00`, the value the receipt echoes), so the screen keys on it: a message id
/// already shown is not shown again, while the receipt still goes out every time — the sender is
/// asking, and silence is what makes it retransmit forever.
const SEEN_DM_SLOTS: usize = 8;
/// One shown message: who sent it and the message id they will echo in the receipt.
type DmKey = ([u8; 8], [u8; 16]);
/// Ring of shown ids plus the write cursor.
type SeenDm = ([DmKey; SEEN_DM_SLOTS], usize);

/// Is this message one we have already displayed? Records it when it is new.
/// One sent-DM receipt record: (peer, message id, status) — 1 = sent, 2 = delivered, 3 = read.
type SentReceipt = ([u8; 8], u64, u8);
/// Receipt status of our own sent DMs (#62).
static SENT_STATUS: NonReentrantMutex<[Option<SentReceipt>; 8]> = NonReentrantMutex::new([None; 8]);
/// One received-but-unread DM id: (peer, message id, id length) (#62, #91). The id is the
/// **full** wire id — the read receipt's body must be the exact id the sender knows, and a
/// truncated one is discarded by the app as "unknown message id" (#91: the old 16-byte
/// `id16` cut the 36-character UUIDs to a prefix no app could match).
const RECV_ID_MAX: usize = 64;
type UnreadDm = ([u8; 8], [u8; RECV_ID_MAX], usize);
/// Received DM ids not yet acknowledged with a read receipt, per peer (#62).
static RECV_UNREAD: NonReentrantMutex<[Option<UnreadDm>; 8]> = NonReentrantMutex::new([None; 8]);

fn id16(id: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    let n = core::cmp::min(id.len(), 16);
    out[..n].copy_from_slice(&id[..n]);
    out
}

/// FNV-1a of a message id, as a compact receipt key (the 8-slot tables make collisions
/// harmless; the full id still goes on the wire).
fn id_hash(id: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in id {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Record that we sent DM `id` to `peer` (status = sent).
fn note_sent(peer: [u8; 8], id: &[u8]) {
    SENT_STATUS.with(|slots| {
        if slots
            .iter()
            .any(|s| s.is_some_and(|(p, i, _)| p == peer && i == id_hash(id)))
        {
            return;
        }
        let at = slots.iter().position(|s| s.is_none()).unwrap_or(0);
        slots[at] = Some((peer, id_hash(id), 1));
    });
    // Persist the state change so a reboot restores "sent", not an older shape (#80).
    msglog_repersist(id_hash(id), 1);
}

/// A delivered (0x03) / read (0x02) receipt arrived for `id` from `peer`: bump the status.
fn note_receipt(peer: [u8; 8], kind: u8, id: &[u8]) {
    let status = if kind == inner::TYPE_READ_RECEIPT {
        3
    } else {
        2
    };
    SENT_STATUS.with(|slots| {
        for s in slots.iter_mut() {
            if s.is_some_and(|(p, i, _)| p == peer && i == id_hash(id)) {
                if let Some((_, _, st)) = s.as_mut() {
                    *st = (*st).max(status);
                }
                // A full wake, not a header-only one (#102): the mark's colour lives in
                // the log's bubbles — dark grey → white → green (#96) — and a plain
                // wake only repainted the header, so the checkmark sat dark grey on
                // screen however far the ring had advanced. No message was appended,
                // so the UI_FULL branch's append fast-path falls through to a log
                // repaint, which is exactly what the new colour needs.
                ui_wake_full();
                return;
            }
        }
    });
    // Persist the state change so a reboot restores the newest mark colour (#80).
    msglog_repersist(id_hash(id), status);
    ui_wake_full();
}

/// The current receipt status of our own DM `id` to `peer` (0 = unknown).
fn status_of(peer: [u8; 8], id: &u64) -> u8 {
    SENT_STATUS.with(|slots| {
        slots
            .iter()
            .flatten()
            .find(|(p, i, _)| *p == peer && i == id)
            .map(|(_, _, st)| *st)
            .unwrap_or(0)
    })
}

/// Remember a received DM id until the conversation is opened and a read receipt goes out.
/// The full id is stored verbatim (#91): the `0x02` body must equal the id the sender
/// knows, byte for byte.
fn note_unread_dm(peer: [u8; 8], id: &[u8]) {
    if id.len() > RECV_ID_MAX {
        // Upstream sends 36-character UUIDs; a longer id is non-stock. Withholding the
        // receipt beats sending one the app can never match (the #91 truncation bug).
        p5!(
            "pm: message id {} bytes exceeds the unread ring's {} — read receipt withheld",
            id.len(),
            RECV_ID_MAX
        );
        return;
    }
    RECV_UNREAD.with(|slots| {
        if slots
            .iter()
            .any(|s| s.is_some_and(|(p, i, l)| p == peer && &i[..l] == id))
        {
            return;
        }
        let at = slots.iter().position(|s| s.is_none()).unwrap_or(0);
        let mut stored = [0u8; RECV_ID_MAX];
        stored[..id.len()].copy_from_slice(id);
        slots[at] = Some((peer, stored, id.len()));
    });
}

/// Seal and queue a delivered/read receipt (`kind` = 0x03/0x02) for message id `id` (#62).
fn send_receipt(peer: &[u8; 8], kind: u8, id: &[u8]) {
    let mut out = [0u8; OUT_BUF];
    match node(|n| n.send_private(peer, kind, id, out_ttl(), wall_ms(), &mut out)) {
        Some(Ok(len)) => {
            // The link that carries THIS peer (#102): LAST_SESSION is whichever session
            // event fired last — a handshake with the *other* peer — and a receipt queued
            // there dies on a relay that has no route onward. The phone never saw the
            // read receipt it was owed when c2's handshake had been the last event.
            let link = link_carrying(*peer);
            if let Some(link) = link {
                let mut frame = [0u8; OUT_BUF];
                frame[..len].copy_from_slice(&out[..len]);
                let _ = queue_outbound(link, *peer, &frame[..len]);
                p5!(
                    "pm: sent {} receipt to {:02x?} for message id {:02x?}",
                    if kind == inner::TYPE_READ_RECEIPT {
                        "read"
                    } else {
                        "delivered"
                    },
                    peer,
                    id
                );
            }
        }
        _ => p5!("pm: could not seal a receipt to {:02x?}", peer),
    }
}

/// Opening a DM conversation marks its pending messages read: send 0x02 for each (#62).
fn send_read_receipts_for(peer: [u8; 8]) {
    if STEALTH.load(Ordering::Relaxed) {
        return; // upstream also disables read receipts in stealth mode
    }
    RECV_UNREAD.with(|slots| {
        for s in slots.iter_mut() {
            if let Some((p, i, l)) = s
                && *p == peer
            {
                let mut id = [0u8; RECV_ID_MAX];
                id.copy_from_slice(i);
                send_receipt(&peer, inner::TYPE_READ_RECEIPT, &id[..*l]);
                *s = None;
            }
        }
    });
}

fn seen_dm_first_time(from: [u8; 8], id: &[u8], id_len: usize) -> bool {
    let mut key_id = [0u8; 16];
    let n = core::cmp::min(id_len, key_id.len());
    key_id[..n].copy_from_slice(&id[..n]);
    SEEN_DM.with(|(slots, cursor)| {
        if slots.contains(&(from, key_id)) {
            return false;
        }
        slots[*cursor % SEEN_DM_SLOTS] = (from, key_id);
        *cursor += 1;
        true
    })
}

static SEEN_DM: NonReentrantMutex<SeenDm> =
    NonReentrantMutex::new(([([0u8; 8], [0u8; 16]); SEEN_DM_SLOTS], 0));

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
    /// Original arrival seq of each parked frame, so replay keeps send order (#3).
    seq: [u32; STASH_SLOTS],
    cursor: usize,
}

impl Stash {
    const fn new() -> Self {
        Self {
            buf: [[0u8; STASH_FRAME]; STASH_SLOTS],
            len: [0; STASH_SLOTS],
            tag: [[0u8; 4]; STASH_SLOTS],
            seq: [0; STASH_SLOTS],
            cursor: 0,
        }
    }

    /// Park one whole 0x11 frame. `frame` must be the frame itself (for a reassembled set
    /// that is the rebuilt frame, which the node has already moved to the front of the receive
    /// buffer), not the fragment envelope.
    fn push(&mut self, frame: &[u8], seq: u32) {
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
        self.seq[at] = seq;
        self.cursor = (at + 1) % STASH_SLOTS;
    }

    /// Take the oldest parked frame out (a single 512-byte copy, not the whole table — the
    /// drain runs on a role-task stack), or `None` when the stash is empty.
    fn take_one(&mut self) -> Option<([u8; STASH_FRAME], usize, [u8; 4], u32)> {
        let slot = if self.len.iter().all(|l| *l > 0) {
            self.cursor % STASH_SLOTS
        } else {
            (0..STASH_SLOTS).find(|i| self.len[*i] > 0)?
        };
        let len = self.len[slot];
        let tag = self.tag[slot];
        let seq = self.seq[slot];
        let buf = self.buf[slot];
        self.len[slot] = 0;
        Some((buf, len, tag, seq))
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

/// Bench policy: dial only this peer's BLE address, when set.
///
/// Why it exists: with a phone in the room, both boards dial *it* first — it advertises the same
/// bitchat UUID and is the nearest peer — and `p5` then stops advertising while linked, so two of
/// our own boards cannot find each other at all. That is a policy of a one-board setup, not a
/// property of bitchat, and on a two-board bench it is the wrong policy. Setting
/// `BITCHAT_DIAL_ONLY=00:70:07:81:4b:ec` makes a board ignore every peer but that one, so the
/// boards link to each other and the phone stops being able to interrupt the experiment. Unset
/// (the default) keeps the product behaviour: dial anything advertising the service.
///
/// Addresses are the static random address derived from each board's EFUSE MAC, so they are
/// stable across flashes: c1 is `6c:c8:40:5c:54:fc`, c2 is `00:70:07:81:4b:ec`.
const DIAL_ONLY: Option<[u8; 6]> = match option_env!("BITCHAT_DIAL_ONLY") {
    Some(text) => parse_mac(text.as_bytes()),
    None => None,
};

/// Parse `aa:bb:cc:dd:ee:ff` (colons optional) into six bytes, at compile time.
const fn parse_mac(text: &[u8]) -> Option<[u8; 6]> {
    let mut bytes = [0u8; 6];
    let mut out = 0;
    let mut at = 0;
    while at < text.len() && out < 6 {
        if text[at] == b':' || text[at] == b'-' {
            at += 1;
            continue;
        }
        // Two hex digits per byte; anything else means "no policy", never "policy with zeros".
        // (`?` is not usable in a const fn, so the match is explicit.)
        if at + 1 >= text.len() {
            return None;
        }
        let high = match hex_nibble(text[at]) {
            Some(nibble) => nibble,
            None => return None,
        };
        let low = match hex_nibble(text[at + 1]) {
            Some(nibble) => nibble,
            None => return None,
        };
        bytes[out] = (high << 4) | low;
        out += 1;
        at += 2;
    }
    if out == 6 {
        // The controller advertises the EFUSE MAC as a **static random** address: the two top
        // bits of the last byte are forced on (`0x28` -> `0xe8`, measured on today's boards;
        // the older bench MACs — `0xfc`, `0xec` — already had them set, which is why the raw
        // form used to compare equal). Without this, a `DIAL_ONLY` given the EFUSE MAC never
        // matches the advertised address and the policy silently filters *everything*.
        bytes[5] |= 0xC0;
        Some(bytes)
    } else {
        None
    }
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Parse 16 hex characters into an 8-byte peer id, for the console's `dmto`.
fn parse_peer_id(text: &str) -> Option<[u8; 8]> {
    let bytes = text.as_bytes();
    if bytes.len() != 16 {
        return None;
    }
    let mut id = [0u8; 8];
    let mut i = 0;
    while i < 8 {
        let hi = hex_nibble(bytes[2 * i])?;
        let lo = hex_nibble(bytes[2 * i + 1])?;
        id[i] = (hi << 4) | lo;
        i += 1;
    }
    Some(id)
}

/// The peer of the most recent established session, and which link carries it.
///
/// A board with no input path can only ever *answer* a message — which makes it half a client,
/// and leaves two boards on a bench unable to start a conversation at all. The console is the
/// missing half: `dm <text>` on UART0 seals a private message to this peer and hands it to the
/// link loop that owns the link, so the frame leaves through the same `plan_outbound` → fragment
/// → notify/write path an answer takes. A DM is sealed to one peer and never broadcast, so the
/// digest rule for *public* traffic (AGENTS.md §4) does not apply: only the session peer reads it.
static LAST_SESSION: NonReentrantMutex<Option<([u8; 8], LinkId)>> = NonReentrantMutex::new(None);

/// The peer of the established session on each link, indexed by [`LinkId::index`].
///
/// Keyed by link rather than by role because a board can now hold two peripheral peers at once (a
/// phone and the other board) as well as a central one, so "the session on the peripheral role" is
/// ambiguous. `dmc`/`dmp` name the direction and the slot is where the frame then goes.
static SESSION_PEERS: NonReentrantMutex<[Option<[u8; 8]>; ROLE_SLOTS]> =
    NonReentrantMutex::new([None; ROLE_SLOTS]);

/// How many (peer id, BLE address) pairs are remembered. A bench has three peers at most (two
/// boards and a phone), so four entries is one spare.
const PEER_ADDR_SLOTS: usize = 4;

/// Which BLE address each peer id last used.
///
/// A stock phone re-connects under a fresh resolvable-random address, so the peripheral-role
/// `linked` table — keyed by address — cannot tell "the phone again" from "a new peer". Bench
/// 2026-12-14: c1 held `peripheral0` and `peripheral1`, *both* the phone under two addresses,
/// `central0=down`, and c2's advert was never dialled, so the board-to-board link the test needs
/// was never attempted. Peer ids are public and stable (they key every announce), so they are the
/// key; the address is only the hint that lets the scan side stop re-dialling a peer it already
/// talks to, and that lets a second link be recognised for what it is.
/// One `(peer id, address)` entry; see [`PEER_ADDR`].
type PeerAddr = (Option<[u8; 8]>, Option<Address>);

static PEER_ADDR: NonReentrantMutex<[PeerAddr; PEER_ADDR_SLOTS]> =
    NonReentrantMutex::new([(None, None); PEER_ADDR_SLOTS]);

/// Slots whose peer turned out to be one another link already serves.
///
/// The event handler is where a peer id first becomes known, but it does not own the connection, so
/// it cannot hang the link up itself — it raises this flag and the link's own loop disconnects,
/// which is the only place the handle exists.
static DUPLICATE: NonReentrantMutex<[bool; ROLE_SLOTS]> =
    NonReentrantMutex::new([false; ROLE_SLOTS]);

/// Remember the address a peer id came from (or update it when the peer rotates its address).
fn remember_peer_addr(peer: [u8; 8], addr: Address) {
    PEER_ADDR.with(|table| {
        if let Some(entry) = table.iter_mut().find(|entry| entry.0 == Some(peer)) {
            entry.1 = Some(addr);
            return;
        }
        if let Some(entry) = table.iter_mut().find(|entry| entry.0.is_none()) {
            *entry = (Some(peer), Some(addr));
        }
    });
}

fn peer_for_addr(addr: Address) -> Option<[u8; 8]> {
    PEER_ADDR.with(|table| {
        table
            .iter()
            .find(|entry| entry.1 == Some(addr))
            .and_then(|entry| entry.0)
    })
}

/// Which link each peer id was last *heard* on — the link its most recent authenticated
/// evidence (a signed announce, or a completed handshake) arrived on, kept in two grades:
/// a DIRECT arrival (the peer's own connection) and the latest arrival of any kind.
///
/// `link_carrying` needs this for the session its slot map has lost (#81: one link can carry
/// two sessions, the one-peer-per-link slot names whichever completed last) — and, since #110,
/// it is the ONLY fallback: the peer's latest traffic names the link a reply can leave from,
/// because "reachable through this relay" and "gone from the mesh" look identical to a slot
/// map. Bench 2026-12-16: the phone's link dropped with its session still in the table, the
/// old fallback sealed a DM for it and handed the frame to c2, which relayed the undecryptable
/// cargo into the mesh where dedup dropped it — and the single outbound slot burned with it.
/// Bench 2026-12-16 (#76): a relayed announce overwrote a direct one, the relay died, and the
/// still-connected direct peer became unreachable for `link_carrying` — hence the two grades.
const PEER_LINK_SLOTS: usize = 4;

/// One `(peer id, any-link index, direct-link index)` entry; see [`PEER_LINK`].
type PeerLink = (Option<[u8; 8]>, Option<u8>, Option<u8>);

static PEER_LINK: NonReentrantMutex<[PeerLink; PEER_LINK_SLOTS]> =
    NonReentrantMutex::new([(None, None, None); PEER_LINK_SLOTS]);

/// Remember the link a peer id was last heard on. `direct` marks an arrival on the peer's own
/// connection (its announce, not one a relay forwarded) — that link is strictly the better
/// path and must survive a relayed arrival on another link: bench 2026-12-16 (#76): c1's
/// announce rode the phone's relay AFTER arriving direct, `PEER_LINK` named the phone's link,
/// the phone hung up, and `link_carrying` returned None for a peer still connected on its own
/// link — the first lazy DM parked forever.
fn remember_peer_link(peer: [u8; 8], link: LinkId, direct: bool) {
    PEER_LINK.with(|table| {
        if let Some(entry) = table.iter_mut().find(|entry| entry.0 == Some(peer)) {
            entry.1 = Some(link.index() as u8);
            if direct {
                entry.2 = Some(link.index() as u8);
            }
            return;
        }
        if let Some(entry) = table.iter_mut().find(|entry| entry.0.is_none()) {
            *entry = (
                Some(peer),
                Some(link.index() as u8),
                direct.then_some(link.index() as u8),
            );
        }
    });
}

/// The link the peer was last DIRECTLY heard on (its own connection), falling back to the
/// last link of any kind — a relay's link is a path back to the peer, just not the best one.
/// The links a peer can be reached on, best first: the DIRECT one (its own connection),
/// then the last link of any kind — a relay's link is a path back to the peer, just not
/// the best one. Callers still gate each candidate on the link being up and the peer
/// being fresh.
fn peer_last_links(peer: [u8; 8]) -> [Option<LinkId>; 2] {
    PEER_LINK.with(|table| {
        let entry = table.iter().find(|entry| entry.0 == Some(peer));
        let direct = entry.and_then(|entry| entry.2);
        let any = entry.and_then(|entry| entry.1);
        let to_link = |index: Option<u8>| index.map(|index| LinkId::from_index(index as usize));
        [to_link(direct), to_link(any)]
    })
}

/// The peer id behind `addr` when a session with it already exists: dialling it again would be the
/// duplicate link [`PEER_ADDR`] describes.
fn addr_has_session(addr: Address) -> Option<[u8; 8]> {
    let peer = peer_for_addr(addr)?;
    match node(|n| n.session(&peer).is_some()) {
        Some(true) => Some(peer),
        _ => None,
    }
}

/// How many matching advertisers are remembered.
const SEEN_SLOTS: usize = 4;

/// Advertisers heard announcing the bitchat service, with the time they were last heard.
///
/// The scan reports an address once (`FilterDuplicates::Enabled`) and the handler used to queue only
/// the first match, so a peer whose advert arrived while a link to it was up was dropped for the
/// rest of the run: c1 saw c2 once, skipped it as "already linked", and never dialled it again
/// (bench, 2026-12-14 — `adv_match=1 linked_skips=1 central0=down` for a whole run). Discovery is
/// therefore a table that remembers, and the central role picks a candidate out of it.
static SEEN: NonReentrantMutex<[(Option<Address>, u64); SEEN_SLOTS]> =
    NonReentrantMutex::new([(None, 0); SEEN_SLOTS]);

fn seen_record(addr: Address) {
    SEEN.with(|table| {
        let now = boot_ms();
        if let Some(entry) = table.iter_mut().find(|entry| entry.0 == Some(addr)) {
            entry.1 = now;
            return;
        }
        if let Some(entry) = table.iter_mut().find(|entry| entry.0.is_none()) {
            *entry = (Some(addr), now);
            return;
        }
        // Full: replace the stalest entry, so a fixed table still follows the room.
        let mut stalest = 0;
        for (index, entry) in table.iter().enumerate() {
            if entry.1 < table[stalest].1 {
                stalest = index;
            }
        }
        table[stalest] = (Some(addr), now);
    });
}

/// The first remembered advertiser that is worth a dial: not linked, not a peer we already have
/// a session with (the address behind that peer is [`PEER_ADDR`]'s business), and not a peer
/// the #16 dial arbitration gives to the other side.
fn pick_dialable() -> Option<Address> {
    // Snapshot first: the table is a Copy, so the arbitration below resolves
    // `peer_for_addr`/`node` without any mutex held while taking another.
    let table = SEEN.with(|t| *t);
    table
        .iter()
        .filter_map(|entry| entry.0)
        // Same bench policy as the adv handler: a peer this build must never talk to is
        // never dialled. The table is populated *before* that check (the scan reports each
        // address once, so refused addresses must still be remembered for the serve side's
        // refusal log), so the filter has to be repeated here — without it the first relay
        // test dialled the phone straight out of this table (2026-12-15).
        .filter(|addr| match DIAL_ONLY {
            Some(only) => *addr == Address::random(only),
            None => true,
        })
        .find(|addr| {
            !is_linked(*addr) && addr_has_session(*addr).is_none() && !dial_arbitrated_out(*addr)
        })
}

fn mark_duplicate_link(link: LinkId) {
    DUPLICATE.with(|flags| flags[link.index()] = true);
}

/// Take the flag for `link`, so the disconnect below is logged exactly once.
fn take_duplicate_link(link: LinkId) -> bool {
    DUPLICATE.with(|flags| core::mem::replace(&mut flags[link.index()], false))
}

/// Whether the central role is about to start an initiator.
///
/// The ESP32's link layer cannot arm an initiator while a peer's `CONNECT_IND` is being processed:
/// it takes `ASSERT_PARAM(0 0)` in `llc.c` and the whole controller halts (`Illegal` exception,
/// bench 2026-12-14 — `docs/bringup-log.md` §6ze, upstream IDFGH-18923). Advertising is therefore
/// withdrawn for the duration of a dial, and the dial waits a moment first so a connection that is
/// already on the air can complete.
static DIAL_PENDING: AtomicBool = AtomicBool::new(false);

fn set_dial_pending(pending: bool) {
    DIAL_PENDING.store(pending, Ordering::SeqCst);
}

fn dial_pending() -> bool {
    DIAL_PENDING.load(Ordering::SeqCst)
}

/// A frame the console queued, waiting for the links that still have to send it.
struct Outbound {
    bytes: [u8; OUT_BUF],
    len: usize,
    /// Which links still owe this frame a send: the fan-out loop queues it once and
    /// sets one bit per up link (#81 — the queue used to be a single slot, so the
    /// second link's `queue_outbound` was refused and broadcasts left on one link only).
    pending: [bool; ROLE_SLOTS],
    /// The peer this frame was sealed for; a link can change hands.
    peer: [u8; 8],
}

/// One queued frame at most: the console is a human typing, not a producer, and a deeper queue
/// would need a policy about what to drop when it fills. The frame itself is link-independent
/// (its recipient field routes it) — the pending mask says which links still have to send it.
static OUTBOUND: NonReentrantMutex<Option<alloc::boxed::Box<Outbound>>> =
    NonReentrantMutex::new(None);

/// Hand `frame` to the link loops for `link`: a new frame is queued for `link`; a frame already
/// waiting **gains `link` as a sender** — that is how one sealed frame floods every live link
/// without being sealed (or stored) twice. False only when this link already has the bit, so
/// the caller's "queued on N link(s)" count is honest.
fn queue_outbound(link: LinkId, peer: [u8; 8], frame: &[u8]) -> bool {
    if frame.len() > OUT_BUF {
        return false;
    }
    OUTBOUND.with(|slot| match slot {
        Some(outbound) => {
            if outbound.pending[link.index()] {
                return false;
            }
            outbound.pending[link.index()] = true;
            true
        }
        None => {
            let mut pending = [false; ROLE_SLOTS];
            pending[link.index()] = true;
            let mut outbound = alloc::boxed::Box::new(Outbound {
                bytes: [0u8; OUT_BUF],
                len: frame.len(),
                pending,
                peer,
            });
            outbound.bytes[..frame.len()].copy_from_slice(frame);
            *slot = Some(outbound);
            true
        }
    })
}

/// Take the queued frame if this link can deliver it — directly, or into the mesh.
///
/// History, because each rule here was paid for on the bench:
/// * **2026-12-13:** sending one peer's sealed message over another's link looks like a
///   delivered message that never arrives (`queued a 113 byte DM` with no `pm:` on the other
///   board) — so the frame only leaves on a link that demonstrably carries its peer.
/// * **2026-12-15, first attempt:** a link that is up but whose handshake has not re-run yet
///   has an empty session slot; dropping there ate a queued DM exactly when its link came
///   back (`queued a 76 byte DM` → link up → `dropped a queued frame … carries None` → the
///   reply never left). The frame must wait through that window: the seal is tied to the
///   *session*, which survives link drops.
/// * **2026-12-15, second attempt:** the one-peer-per-link slot map is itself lossy — one
///   link can carry two sessions (a handshake relayed through this peer), and the slot names
///   whichever handshake completed last, so a strict slot match jams the single-frame queue
///   forever (the c2 reply that never appeared on screen or on the phone). The node's session
///   table is the authority; see the match arms. Known limit: a *re-handshake* while a frame
///   waits leaves the seal stale — the phone's decrypt fails and its content is lost.
///   Re-sealing at send time is the thorough fix.
/// * **2026-12-15, third attempt:** the queue used to be a single slot *per send*, so a
///   broadcast's fan-out loop queued on the first link and was refused on the rest — public
///   and group posts left on ONE link only, and a peer that existed only behind the other
///   link (the mesh-only c2) never heard them at all (#81). The frame now carries a pending
///   per-link bitmask: the fan-out loop widens it, each link loop consumes its own bit, and
///   a DM is consumed whole by its first delivering send.
///
/// The peer tag a broadcast frame (a public post) carries: no single recipient, so it is
/// delivered on whichever links owe it a send.
const BROADCAST_PEER: [u8; 8] = [0; 8];

fn take_outbound(link: LinkId) -> Option<alloc::boxed::Box<Outbound>> {
    let up = stats(|s| s.up(link));
    OUTBOUND.with(|slot| {
        let outbound = slot.as_mut()?;
        if !up {
            return None;
        }
        let peer = outbound.peer;
        // Deliverable on this link: a broadcast still owing this link a send, a direct
        // hit (this link's session slot names the frame's peer), or — the slot map being
        // one-peer-per-link and lossy (one link carries TWO sessions once a handshake is
        // relayed through the peer; the slot names whichever completed last, #81) — the
        // node's own session table saying the peer's session exists. In that last case
        // this link may not be the peer's own: the receiving peer relays the frame
        // (directed frames are relayable — that is the mesh working). A frame whose peer
        // has NO session anywhere can never be opened — its seal died with the session —
        // so it is dropped loudly, which also unblocks the queue.
        //
        // #113: the session-exists clause is the RELAY path, not a licence to race the
        // peer's own link. Both link loops tick against the one outbound entry, and the
        // clause as written let whichever tick ran first consume a DM that the peer's own
        // (up!) link was about to send — with the mesh-only c2 the "relay" is a dead end,
        // so the DM burned (bench 2026-12-15: queued on peripheral0, left on peripheral1).
        // The clause now fires only when no other up link is the peer's own: its session
        // slot names it, or it holds the frame's pending bit — those links' ticks take it.
        let own_link_up = (0..ROLE_SLOTS).any(|index| {
            index != link.index()
                && (outbound.pending[index]
                    || SESSION_PEERS.with(|slots| slots[index]) == Some(peer))
                && stats(|s| s.up(LinkId::from_index(index)))
        });
        let deliverable = peer == BROADCAST_PEER
            || outbound.pending[link.index()]
            || (node(|n| n.session(&peer).is_some()).unwrap_or(false) && !own_link_up);
        if !deliverable {
            // #113: "I cannot deliver it" is not "nobody can". The drop is for a seal that is
            // undecryptable EVERYWHERE — no pending bit, no slot naming the peer, no session.
            // The bench round-trip that proved it: the phone's session lived on central0 while
            // the slot named c2 (one link, two sessions, #81), the DM was queued on
            // peripheral1 (the phone's last-heard link), and central0's tick — non-deliverable
            // for itself after the own-link check above — dropped the entry peripheral1 was
            // still owed.
            let owed_elsewhere = (0..ROLE_SLOTS).any(|index| {
                index != link.index()
                    && stats(|s| s.up(LinkId::from_index(index)))
                    && (outbound.pending[index]
                        || SESSION_PEERS.with(|slots| slots[index]) == Some(peer))
            });
            if owed_elsewhere {
                return None;
            }
            let dead = slot.take();
            p5!(
                "console: dropped a queued DM for {:02x?} — no session with that peer exists any more, the seal is undecryptable",
                dead.as_ref().map(|out| out.peer),
            );
            return None;
        }
        // Consume this link's bit. A broadcast keeps the other links' bits (each link loop
        // sends its own copy; the last one empties the entry); a DM is delivered by this
        // one send, so the whole entry leaves.
        if peer != BROADCAST_PEER {
            return slot.take();
        }
        let for_me = alloc::boxed::Box::new(Outbound {
            bytes: outbound.bytes,
            len: outbound.len,
            pending: outbound.pending,
            peer,
        });
        outbound.pending[link.index()] = false;
        if !outbound.pending.iter().any(|p| *p) {
            slot.take();
        }
        Some(for_me)
    })
}

/// Retry every parked encrypted frame through the node now that a session exists, sending any
/// reply through the `$send` expression (which sees the reply as `$reply`). Inlined at each link
/// loop because the send path (`send_peripheral`/`send_central`) borrows that loop's state, and a
/// generic sink over those borrows does not satisfy the borrow checker.
macro_rules! drain_stash_here {
    ($link:expr, $reply:ident = $send:expr) => {{
        DRAINING.with(|d| *d = true);
        // One parked frame at a time: copying the whole table to the stack is what overflowed
        // the task stack, so `take_one` hands over a single 512-byte frame.
        loop {
            let taken = STASH.with(|s| s.as_mut().and_then(|stash| stash.take_one()));
            let (mut buf, len, tag, seq) = match taken {
                Some(t) => t,
                None => break,
            };
            // Replay under the frame's original arrival seq, so the UI log orders it where
            // it was first received, not where the drain happened (#3).
            PENDING_ARRIVAL.store(seq, Ordering::SeqCst);
            p5!(
                "stash: retrying a {} byte encrypted frame (nonce {:02x?}) now that a session is up",
                len,
                tag
            );
            let mut out = [0u8; OUT_BUF];
            match node_on_frame(&mut buf, len, &mut out, $link) {
                Action::Reply(n) => {
                    let $reply = &out[..n];
                    let _ = $send.await;
                }
                Action::Relay(n) => {
                    forward_or_park($link, &buf[..n]);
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
/// Lazy session establishment (#76, owner decision 2026-12-16): **false** by default —
/// the board no longer opens XX with every peer it meets, only with peers it has private
/// traffic for (the send path and the outbox sweep request it through
/// [`maybe_begin_xx`]). Upstream does the same (`sendOrQueueNoisePayload`: no session →
/// enqueue + initiate), and the pro-active dial burned the phone's shared handshake rate
/// budget (10/min per peer, 30/min global) on bystanders the user never messages. A
/// session with a peer who never sends and never receives from us never exists — that is
/// the point. Flipped to `true` only for a bench experiment; the peer-id tie-break below
/// still applies when it is.
const INITIATE_XX: bool = false;

/// Whether *we* dial `peer`, or wait to be dialled.
///
/// Two nodes that meet at the same moment both dial, and each then waits for a message 2 the
/// other is not going to send: the handshake deadlocks at step 1 with no session on either side
/// (c1 and c2, 2026-12-13 — `link up` both ways, `step=1 established=no` twice). The comment above
/// records upstream's arbiter: **the lower peer ID is the initiator**. That rule was invisible
/// while the only peer was the app, whose ID happens to sort below ours, so we always dialled and
/// it always yielded. Two boards of our own have no such luck.
///
/// Peer IDs are public — they key every announce — so both sides know the answer and no new frame
/// is needed. A stock app ignores our arithmetic and dials when it wants; that stays harmless,
/// because then we simply answer, which is what we do today.
fn should_dial(peer: &[u8; 8]) -> bool {
    match node(|n| n.peer_id()) {
        Some(ours) => ours < *peer,
        None => false,
    }
}

/// #16's role arbitration, applied to the DIAL itself: an address that resolves to a peer
/// whose id ranks below ours is theirs to dial — they see our advertisement and connect,
/// into the role the bench has never seen the phone drop. `None` (a stranger, or a
/// freshly rotated address) is dialable: discovery must work for a first meeting, and
/// `remember_peer_addr` re-anchors the mapping on the peer's next announce.
fn dial_arbitrated_out(addr: Address) -> bool {
    peer_for_addr(addr).is_some_and(|peer| !should_dial(&peer))
}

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
/// payload. The links differ in how bytes arrive and how they leave, not in what the bytes mean,
/// so this is shared and the caller acts on the returned [`Action`]. `link` is only used for the
/// log lines and to file the session peer under the right slot: with two peripheral peers at
/// once, "which link did this arrive on" is the difference between a diagnosable run and a log
/// that cannot say who is talking.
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

/// Seal `text` as a text private message to `peer`, into `out`, under the message id
/// `msg_id` — a re-send passes the id it was first sealed with, so the receiver's
/// seen-id dedupe treats the retransmission as the same message (#120's bench round).
fn seal_text_id(
    peer: &[u8; 8],
    text: &[u8],
    msg_id: &[u8; 16],
    out: &mut [u8],
) -> Result<(usize, [u8; 16]), bitchat_node::Error> {
    let reply = private_message::PrivateMessage {
        message_id: msg_id,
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
            out_ttl(),
            wall_ms(),
            out,
        )
    }) {
        Some(Ok(len)) => {
            note_sent(*peer, msg_id);
            Ok((len, *msg_id))
        }
        Some(Err(e)) => Err(e),
        None => Err(bitchat_node::Error::BufferTooSmall),
    }
}

/// [`seal_text_id`] with a freshly minted id.
fn seal_text(
    peer: &[u8; 8],
    text: &[u8],
    out: &mut [u8],
) -> Result<(usize, [u8; 16]), bitchat_node::Error> {
    let msg_id = next_message_id();
    seal_text_id(peer, text, &msg_id, out)
}

fn node_on_frame(frame: &mut [u8], received: usize, out: &mut [u8], link: LinkId) -> Action {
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
    // The mesh gets both clocks: wall for the ±120 s freshness check, monotonic uptime for
    // every lifetime it keeps (dedup, reassembly, peer last_seen) — a clock re-sync must not
    // age the whole peer table out at once (bench: header count flapped to 0/0, 2026-12-14).
    let mono_ms = boot_ms();
    // Arrival stamp for this frame: a parked frame being replayed keeps its original seq
    // (PENDING_ARRIVAL, set by the stash drain), anything else gets a fresh one. The guard
    // clears CURRENT_ARRIVAL on every return path, so ui_push outside frame processing
    // (console echo) takes a fresh seq instead of reusing the last frame's.
    struct ArrivalGuard;
    impl Drop for ArrivalGuard {
        fn drop(&mut self) {
            CURRENT_ARRIVAL.store(0, Ordering::SeqCst);
        }
    }
    let _arrival_guard = ArrivalGuard;
    let pending = PENDING_ARRIVAL.swap(0, Ordering::SeqCst);
    let arrival = if pending != 0 {
        pending
    } else {
        ARRIVAL_SEQ.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    };
    CURRENT_ARRIVAL.store(arrival, Ordering::SeqCst);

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
    // The sender's send stamp, from the header captured before the node touches the
    // buffer (fragments keep the original frame's timestamp, so a reassembled set
    // reports the true send time too). A received DM is shown at when it was WRITTEN,
    // not when it drained out of the stash or landed on a late link — the same stamp the
    // public path already shows (bench 2026-12-17: "yolo" ordered after "what").
    let frame_ts = frame::decode(&frame[..received])
        .ok()
        .map(|header| header.timestamp)
        .unwrap_or(0);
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

    let event = match node(|n| n.on_frame(frame, received, now_ms, mono_ms, ephemeral, out)) {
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
            if dev_seed_identity() {
                p5!(
                    "noise: dev-seed identity — refusing XX with {:02x?} (build with ALLOW_DEV_IDENTITY=1 to allow; #23)",
                    peer
                );
                return Action::Nothing;
            }
            let sessions = node(|n| n.session_count()).unwrap_or(0);
            // `in_len` is what makes a rejected handshake diagnosable: XX message 1 is 32 bytes,
            // message 2 is 96 and message 3 is 64 for a peer that sends an empty payload, so a
            // different number says how that peer pads. Without it the log only says "we
            // answered and nothing came back" (docs/bringup-log.md §6k).
            p5!(
                "noise: handshake link={} step={} peer={:02x?} in_len={} in_head={:02x?} reply_len={} established={} sessions={}",
                link.label(),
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
                // Remember who we can talk to, so the console's `dm` has a destination — both the
                // most recent and the one per link, because three links can be up at once.
                if let Some(peer_id) = peer {
                    LAST_SESSION.with(|slot| *slot = Some((peer_id, link)));
                    SESSION_PEERS.with(|slots| slots[link.index()] = Some(peer_id));
                    // The session's own evidence of where this peer lives — the completing
                    // handshake frames arrived on `link` (for a relayed handshake, the relay's
                    // link), which is exactly the fallback knowledge `PEER_LINK` exists for.
                    // NOT marked direct: a relayed handshake's link is the relay's path, and
                    // marking it so would outrank the peer's true direct link in
                    // `link_carrying`'s candidate order. `SESSION_PEERS` still resolves this
                    // link first — it is checked before `PEER_LINK` is consulted at all.
                    remember_peer_link(peer_id, link, false);
                }
            }
            // `step == 1` is the responder's reply to a fresh message 1. While unsynced, our
            // stamp is raw uptime (~1970) and a stock peer drops it silently (±120 s window) —
            // the handshake then dies at message 3 and the phone's 0x11 frames pile up as
            // `no session` (#16). Answering at all is worse than not answering: skip the
            // reply and let the app retry (it mints fresh ephemerals each time, §6i). The
            // next stamped announce syncs the clock (`clock_observe`) and the retry is then
            // answered with a wall-stamped msg2. Initiation is gated the same way (#28).
            if step == 1 && len > 0 && !CLOCK.with(|c| c.synced()) {
                p5!(
                    "noise: clock unsynced — not sending XX msg2 to {:02x?}; an uptime-stamped reply is dropped by a stock peer (#16). Waiting for a stamped frame to sync.",
                    peer
                );
                return Action::Nothing;
            }
            if len > 0 {
                Action::Reply(len)
            } else {
                Action::Nothing
            }
        }
        Event::Private { from, kind, len } => {
            // Upstream's receipts: inner 0x03 (delivered) and 0x02 (read), body = the message id
            // of the message being acknowledged (research/03 §7 Noise payload table). A stock
            // app sends them when it receives ours; logging them is how a board's own message
            // becomes visible as delivered instead of guessed at.
            if kind == inner::TYPE_DELIVERED || kind == inner::TYPE_READ_RECEIPT {
                let what = if kind == inner::TYPE_DELIVERED {
                    "delivered"
                } else {
                    "read"
                };
                p5!(
                    "pm: from={:02x?} {} receipt for message id {:02x?} ({} bytes)",
                    from,
                    what,
                    &out[..len],
                    len
                );
                note_receipt(from, kind, &out[..len]);
                return Action::Nothing;
            }
            let mut text = [0u8; TEXT_LOG];
            let parsed = if kind == inner::TYPE_PRIVATE_MESSAGE {
                match private_message::PrivateMessage::parse(&out[..len]) {
                    Ok(message) => {
                        let n = sanitise(message.content, &mut text);
                        // Copied out of `out` so the reply below can reuse that buffer.
                        let mut id = [0u8; private_message::MAX_CONTENT];
                        let id_len = message.message_id.len();
                        id[..id_len].copy_from_slice(message.message_id);
                        Some((id, id_len, n))
                    }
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
            } else {
                None
            };
            let (message_id, id_len, n) = match parsed {
                Some(pair) => pair,
                None => {
                    if kind == inner::TYPE_AUTHENTICATED_PEER_STATE {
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
                    } else {
                        p5!(
                            "pm: from={:02x?} kind=0x{:02x} len={} (not a text message, body not decoded)",
                            from,
                            kind,
                            len
                        );
                    }
                    return Action::Nothing;
                }
            };
            if seen_dm_first_time(from, &message_id, id_len) {
                ui_push_full(
                    Target::Dm(from),
                    from,
                    &text[..n],
                    if frame_ts != 0 { frame_ts } else { wall_ms() },
                    Some(id16(&message_id[..id_len])),
                );
                // Read receipt: only when the message actually appeared on the user's
                // screen (#75, #88) — the conversation is open with nothing over it — or
                // when the user opens it from the dropdown (the flush there). No
                // touch-latch: the #85 "any tap within three minutes" heuristic still
                // read-receipted arrivals for a merely-selected chat. The reason is logged
                // so a bench log can settle which path fired (#88).
                let decision = cyd_ui::arrival_decision(
                    screen_viewing(Target::Dm(from)),
                    STEALTH.load(Ordering::Relaxed),
                );
                match decision {
                    cyd_ui::Arrival::ReadNow => {
                        p5!("pm: read receipt (message appeared on the open chat screen)");
                        send_receipt(&from, inner::TYPE_READ_RECEIPT, &message_id[..id_len]);
                    }
                    cyd_ui::Arrival::NoteUnread => {
                        p5!("pm: read receipt deferred (chat not on screen) — noted unread");
                        note_unread_dm(from, &message_id[..id_len]);
                    }
                    cyd_ui::Arrival::Ignore => {
                        p5!("pm: read receipt suppressed (stealth)");
                    }
                }
                p5!(
                    "pm: from={:02x?} kind=0x{:02x} len={} text=\"{}\"",
                    from,
                    kind,
                    len,
                    ascii(&text[..n])
                );
            } else {
                // A retransmission: the sender has not seen our receipt yet. Show it once, but
                // still answer below, otherwise the phone keeps re-sending.
                p5!(
                    "pm: from={:02x?} id={:02x?} is a retransmission — already shown, receipt goes again",
                    from,
                    &message_id[..id_len]
                );
            }
            // Answer a text DM with a text DM — a **bench** feature, behind `BITCHAT_DEV=1`.
            // It exists so the send path is exercised over the air and the phone's chat shows a
            // message from us; a shipped build stays silent and only acknowledges delivery.
            // The reply is its own PrivateMessagePacket: TLV 0x00 = message id (fresh, from the
            // boot counter), TLV 0x01 = content ("ack: <their text>", capped at 255 bytes).
            let prefix = b"ack: ";
            let room = private_message::MAX_CONTENT.saturating_sub(prefix.len());
            let echo_len = core::cmp::min(n, room);
            let mut content = [0u8; private_message::MAX_CONTENT];
            content[..prefix.len()].copy_from_slice(prefix);
            content[prefix.len()..prefix.len() + echo_len].copy_from_slice(&text[..echo_len]);
            // And answer with the delivered receipt (inner 0x03, body = *their* message id).
            // Without it the sender keeps the message queued as pending and our answer shows up
            // as an unrelated new message — the misaligned replies a stock app shows when
            // several messages are pending at once. The echo is queued for the next tick and
            // the receipt goes out now, so the pending state clears first.
            //
            // An echo of our own echo is not answered with another echo: two boards that both
            // do this ping-pong "ack: ack: ack: …" forever (observed on the first two-slot
            // run, 2026-12-13), so a text that already carries our prefix gets the receipt
            // only.
            if DEV && !text[..n].starts_with(prefix) {
                match seal_text(&from, &content[..prefix.len() + echo_len], out).map(|(l, _)| l) {
                    Ok(echo_len) => {
                        if queue_outbound(link, from, &out[..echo_len]) {
                            p5!(
                                "pm: queued the {} byte echo to {:02x?} on {} for the next tick",
                                echo_len,
                                from,
                                link.label()
                            );
                        } else {
                            p5!(
                                "pm: a frame is already queued for {} — the echo is dropped, the receipt still goes",
                                link.label()
                            );
                        }
                    }
                    Err(e) => p5!("pm: could not seal the echo: {:?}", e),
                }
            }
            match node(|node| {
                node.send_private(
                    &from,
                    inner::TYPE_DELIVERED,
                    &message_id[..id_len],
                    out_ttl(),
                    wall_ms(),
                    out,
                )
            }) {
                Some(Ok(frame_len)) => {
                    p5!(
                        "pm: delivered receipt to {:02x?} for message id {:02x?} ({} byte 0x11 frame)",
                        from,
                        &message_id[..id_len],
                        frame_len
                    );
                    return Action::Reply(frame_len);
                }
                Some(Err(e)) => p5!("pm: could not seal the receipt: {:?}", e),
                None => p5!("pm: no node to seal the receipt with"),
            }
            Action::Nothing
        }
        Event::Public {
            from,
            timestamp,
            len,
            relay,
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
            // The channel is a hashtag in the text, not a payload field (research/03 §6):
            // a leading #tag selects the channel, and the body after it is what the app shows.
            let (channel, body) = match text[..n].iter().position(|&b| b == b'#') {
                Some(0) => {
                    let end = text[..n].iter().position(|&b| b == b' ').unwrap_or(n);
                    (
                        ascii(&text[..end]),
                        ascii(&text[core::cmp::min(end + 1, n)..n]),
                    )
                }
                _ => ("", ascii(&text[..n])),
            };
            // Our own public post comes back via relay as its digest (the wire carries only
            // the hash — public rule); the plaintext was already echoed locally by
            // console_echo, so showing the relayed copy would draw the 64-hex digest as a
            // second, "hashed" line on the sender's own screen (bench, 2026-12-14).
            let own = node(|n| n.peer_id()).unwrap_or([0u8; 8]);
            if from != own {
                let ts = if timestamp != 0 { timestamp } else { wall_ms() };
                ui_push_full(Target::Public, from, &out[..len], ts, None);
            }
            if channel.is_empty() {
                p5!(
                    "public: from={:02x?} ts={} len={} text=\"{}\"",
                    from,
                    timestamp,
                    len,
                    body
                );
            } else {
                p5!(
                    "public: from={:02x?} channel={} len={} body=\"{}\"",
                    from,
                    channel,
                    len,
                    body
                );
            }
            // A public message is delivered *and* flooded: forward the whole frame (its TTL is
            // already decremented in place) so peers beyond one hop see it too.
            match relay {
                Some(_) => Action::Relay(received),
                None => Action::Nothing,
            }
        }
        Event::Peer { peer, new, relay } => {
            let sessions = node(|n| n.session_count()).unwrap_or(0);
            p5!(
                "peer: {:02x?} new={} (announce checked and tabled; sessions={}) link={}",
                peer,
                yes_no(new),
                sessions,
                link.label()
            );
            // Our own announce, relayed back by a peer: tabling it would start a handshake with
            // ourselves, which is what c2 did on the bench (2026-12-14 — `noise: starting XX with
            // cb52…` on the board whose own peer id *is* cb52…). Relayed announces are legitimate,
            // so it is only the local consequences that are skipped.
            if node(|n| n.peer_id()) == Some(peer) {
                p5!(
                    "peer: {:02x?} is our own announce coming back — not a peer, not dialled",
                    peer
                );
                return match relay {
                    Some(_) => Action::Relay(received),
                    None => Action::Nothing,
                };
            }
            // An authenticated announce from a foreign peer: this link is where the peer was
            // last heard (its own link, or the relay's — both are a path back to it), so
            // remember it for `link_carrying`'s fallback ([`PEER_LINK`], #110). A relayed
            // announce (`relay.is_some()`) must not erase a DIRECT arrival's entry — #76's
            // bench round, 2026-12-16: c1's announce rode the phone's relay after arriving
            // direct, the phone hung up, and a parked DM to c1 lost the live direct path.
            remember_peer_link(peer, link, relay.is_none());
            // Identity dedupe, first half: learn which address this peer id answers on, and notice
            // when the link we heard it on is a *second* link to a peer another slot already
            // serves. The phone reconnects under a fresh resolvable-random address, so the
            // address-keyed `linked` table cannot see that; the second link then holds one of the
            // controller's two links for nothing (bench, 2026-12-14 — see [`PEER_ADDR`]).
            //
            // Only *authenticated* evidence may condemn a link: the announce's sender must be the
            // peer of the session on *this* link. An announce can also arrive relayed — c1's
            // announce riding the phone's link names c1, not the phone — and hanging up that link
            // on the strength of it killed the phone's XX mid-handshake, which is why c2 showed
            // "reachable on mesh" but never verified (bench, 2026-12-14, logs/inv-c2-*).
            let index = link.index();
            let mut duplicate = false;
            if SESSION_PEERS.with(|slots| slots[index]) == Some(peer) {
                if let Some(addr) = stats(|s| s.slot_addr[index]) {
                    remember_peer_addr(peer, addr);
                }
                duplicate = SESSION_PEERS.with(|served| {
                    served
                        .iter()
                        .enumerate()
                        .any(|(slot, served)| slot != index && *served == Some(peer))
                });
                if duplicate {
                    mark_duplicate_link(link);
                    p5!(
                        "peer: {:02x?} is already served on another link — hanging this duplicate link up (its frames stop here)",
                        peer
                    );
                }
            }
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
            // "No session" means no session with *this* peer, not no sessions at all: with a
            // phone session already up, `sessions == 0` never holds again and this board would
            // never open a handshake with a second peer — while the tie-break (`should_dial`)
            // makes the *other* board wait for us. Observed deadlock, 2026-12-13: c2 had the
            // phone session and never initiated with c1, c1 refused because its peer id sorts
            // higher, and the c1↔c2 link carried announces but no session.
            let no_session_with_peer = node(|n| n.session(&peer).is_none()).unwrap_or(true);
            // The tie-break above is a tie-break between two nodes that both *can* dial. A stock
            // app cannot: it only ever answers an XX, so waiting for the peer whose ID sorts lower
            // to open one waits forever. It announced twice on this link with no session starting,
            // which is the whole evidence available, so that is when the tie-break is dropped —
            // and the peer orders the handshake by the same rule, so no new frame or flag is
            // needed. Bench 2026-12-14: c1's peer id sorts above both the phone's and c2's, so c1
            // sat with `sessions=0` for a whole run and every DM it tried died with NoSession.
            let peer_is_silent = !new && due;
            if INITIATE_XX
                && no_session_with_peer
                && !duplicate
                && (new || due)
                && (should_dial(&peer) || peer_is_silent)
            {
                let mut ephemeral = [0u8; 32];
                Rng::new().read(&mut ephemeral);
                // `wall_ms()`, not our uptime: a stock peer drops a frame stamped outside
                // ±120 s of its own clock (research/03 §7 point 9), which is why the previous
                // run's well-formed XX message 1 went unanswered.
                if dev_seed_identity() {
                    p5!("noise: dev-seed identity — not dialing {:02x?} (#23)", peer);
                    return Action::Nothing;
                }
                // Unsynced our msg1 would carry a ~1970 stamp and be silently dropped (#28);
                // the peer's next announce syncs us and then we initiate.
                if !CLOCK.with(|c| c.synced()) {
                    p5!(
                        "noise: clock not synced yet — not starting XX with {:02x?}",
                        peer
                    );
                    return Action::Nothing;
                }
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
            // An announce is flooded too (its TTL is already decremented in place), so a peer
            // two hops away can table this one; the handshake reply above wins if both apply.
            match relay {
                Some(_) => Action::Relay(received),
                None => Action::Nothing,
            }
        }
        Event::GroupState {
            from,
            group_id,
            epoch,
            name_len,
        } => {
            // An invite (0x06) or a key update (0x07): the group is now in the key table, so its
            // `0x25` traffic is readable, and `out[..name_len]` carries the name it was given. This
            // is the only path by which a board learns a group exists *by name* — before it, a
            // group the phone had put us in showed up as `=7A7A` or not at all.
            let name = &out[..core::cmp::min(name_len, out.len())];
            remember_group_name(group_id, name);
            // Mark dirty, save on the status tick: one 4 KiB sector erase per invite is flash
            // wear and a tens-of-ms stall in the BLE receive task (#13).
            GROUP_STORE_DIRTY.store(true, Ordering::SeqCst);
            // A join/invite is a line in the group's own conversation, not just a mark: the roster
            // itself is not decoded yet, so the line names what the state actually said — who sent
            // it and which epoch — rather than guessing "x joined".
            let mut line = alloc::string::String::from("group state from ");
            line.push_str(&peer_label(from));
            line.push_str(&alloc::format!(" (epoch {})", epoch));
            line.truncate(64);
            ui_push(Target::Group(group_id), from, line.as_bytes());
            // A new room is something to look at when it is not the one on screen.
            unread_note(Target::Group(group_id));
            ui_wake();
            p5!(
                "group: invite from={:02x?} group={:02x?} epoch={} name=\"{}\"",
                from,
                group_id,
                epoch,
                ascii(name)
            );
            Action::Nothing
        }
        Event::Left { peer } => {
            p5!("peer: {:02x?} said goodbye (frame type 0x03)", peer);
            Action::Nothing
        }
        Event::Group {
            from,
            group_id,
            nickname,
            nickname_len,
            len,
            relay,
        } => {
            // A decrypted private group message (frame 0x25): the content is in `out[..len]`.
            let mut text = [0u8; TEXT_LOG];
            let n = sanitise(&out[..len], &mut text);
            // The inner payload names its author (#159): the signature over it is verified,
            // and the name cache is display-only — so the self-reported nickname is kept
            // against the frame's sender id and survives in the NVS log like any announce.
            // This is what lets a two-hop group sender's name row resolve even when we
            // have never received that peer's announce.
            peer_name_note(from, &nickname[..nickname_len]);
            ui_push(Target::Group(group_id), from, &text[..n]);
            p5!(
                "group: from={:02x?} group={:02x?} nick=\"{}\" text=\"{}\"",
                from,
                group_id,
                ascii(&nickname[..nickname_len]),
                ascii(&text[..n])
            );
            // Group messages are fanout: forward the whole frame (TTL already decremented).
            match relay {
                Some(_) => Action::Relay(received),
                None => Action::Nothing,
            }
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
                link.label()
            );
            Action::Relay(len)
        }
        Event::SyncRequest { from, len } => {
            // `0x21` is `requestSync`, which is link-local and asks exactly one thing: "tell
            // me who you are" (research/03 §3.2). It is the only neighbourly answer to give,
            // and it is also why a peer that re-syncs does not need us to be announcing
            // blindly every ten seconds to stay visible. The mesh now names the type
            // (`Outcome::SyncRequest`) so a throttled request is understood, not an
            // `UnknownType(33)` (#108): the payload is parsed and its shape is one log line,
            // whether or not we answer.
            match request_sync::RequestSync::parse(&out[..len]) {
                Ok(request) => p5!(
                    "sync: request from={:02x?} p={} m={} data={}B types={:?} since={:?} frag={:?} ({} bytes)",
                    from,
                    request.p,
                    request.m,
                    request.data.len(),
                    request.types.map(|t| t.len()),
                    request.since_timestamp,
                    request.fragment_id_filter,
                    len
                ),
                Err(e) => p5!(
                    "sync: request from={:02x?} UNPARSEABLE ({:?}) len={} head={:02x?}",
                    from,
                    e,
                    len,
                    &out[..core::cmp::min(len, 16)]
                ),
            }
            // **Throttled.** The app asks again the moment it sees a new announce, and our
            // answer *is* an announce, so answering every request is a loop: one run counted 26
            // of them. That loop is expensive rather than harmless — every announce we publish
            // can make the app mint a new handshake initiation, and its handshake budget
            // (10/min per peer, 30/min global, shared between received and initiated) is what
            // decides whether our XX reply is processed at all. Answering once per
            // `SYNC_ANSWER_PERIOD` says "here I am" without spending the budget on ourselves
            // (`docs/bringup-log.md` §6q). The throttle suppresses ANSWERING, never
            // UNDERSTANDING — the parse above runs on every request (#108).
            let due = SYNC_ANSWERED_AT.with(|last| match *last {
                None => true,
                Some(at) => boot_ms().saturating_sub(at) >= SYNC_ANSWER_PERIOD_MS,
            });
            if due && let Some(len) = announce_rsr_frame(out) {
                SYNC_ANSWERED_AT.with(|last| *last = Some(boot_ms()));
                p5!(
                    "sync: answering with our announce as RSR ({} bytes, ttl=0, flag 0x10)",
                    len
                );
                return Action::Reply(len);
            }
            p5!(
                "sync: peer asked again within {}ms — not answering twice",
                SYNC_ANSWER_PERIOD_MS
            );
            Action::Nothing
        }
        Event::Ignored { kind, reason } => {
            // The reason comes from the mesh layer and the type byte from the header, because
            // "ignored" on its own is not a fact anyone can act on: the first `p5` run logged
            // 45 unidentified frames that way and could not say whether the phone was sending
            // an unimplemented type, a duplicate or a fragment set. The head of the payload is
            // hex for the same reason — a type we do not implement is recognisable by its
            // first bytes (research/03 §4's table), and it is bounded so one peer cannot bury
            // the log.
            if let Some(snapshot) = snapshot {
                p5!(
                    "frame: ignored kind=0x{:02x} reason={:?} len={} head={:02x?} (ver={} flags=0x{:02x} ttl={} payload={} consumed={}) link={}",
                    snapshot.kind,
                    reason,
                    received,
                    &snapshot.head[..snapshot.head_len],
                    snapshot.version,
                    snapshot.flags,
                    snapshot.ttl,
                    snapshot.payload_len,
                    snapshot.consumed,
                    link.label()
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
                            .push(&frame[..f.consumed], CURRENT_ARRIVAL.load(Ordering::SeqCst));
                    });
                }
                let sender = sender_id;
                // Which peer's traffic is being refused, against which sessions — the #16
                // diagnostic that was missing: "NoSession" alone cannot say whether the
                // sender's session evaporated, was never adopted, or belongs to the other
                // link's peer. The stash/dial lines below only fire when throttling allows.
                p5!(
                    "noise: 0x11 refused ({:?}) from {:02x?} — sessions={} {:?} stash={}",
                    reason,
                    sender,
                    node(|n| n.session_count()).unwrap_or(0),
                    node(|n| n.session_peer_ids()),
                    STASH.with(|s| {
                        s.as_ref()
                            .map_or(0, |s| s.len.iter().filter(|&&l| l > 0).count())
                    }),
                );
                // A DecryptFailed only proves the session is stale when the frame is *newer*
                // than the session. A frame replayed from the stash was by construction
                // encrypted before the current session existed (it was parked while we had
                // none, or under a dead older one), so its failure says nothing about the
                // session we just established — dropping it here killed the fresh session,
                // re-armed the re-handshake, and the drain re-refused the next parked frame:
                // a livelock that kept c2 refusing every DM the phone sent (#16, measured
                // 2026-12-15: `DecryptFailed → sessions=2 → drop → NoSession → sessions=1`
                // in three consecutive lines). Replayed frames drop the frame, not the
                // session; a genuinely stale session still trips this on a *live* frame.
                if DRAINING.with(|d| *d) {
                    p5!(
                        "noise: refusing a replayed frame ({:?}) — the session is newer than this frame, keeping it (#16)",
                        reason
                    );
                } else if matches!(reason, bitchat_node::Ignored::DecryptFailed)
                    && let Some(peer) = sender
                {
                    // #100: a DecryptFailed on a session that *just* completed is an
                    // in-flight straggler from before the handshake — the frame was
                    // sealed under the previous epoch while the handshake was still
                    // running. Dropping the session here killed it, re-armed the
                    // re-handshake and fed the churn that lost every DM of the window.
                    // The frame goes; a young session stays and the sender's
                    // re-sealed retransmission lands on it. An old session failing is
                    // the peer's epoch really changing (the phone rebooted): drop and
                    // re-handshake, as before.
                    const STALE_SESSION_GRACE_MS: u64 = 10_000;
                    let young = node(|n| n.session_established_at(&peer))
                        .flatten()
                        .is_some_and(|established_at| {
                            now_ms.saturating_sub(established_at) < STALE_SESSION_GRACE_MS
                        });
                    if young {
                        p5!(
                            "noise: 0x11 from {:02x?} predates the fresh session — frame dropped, session kept (#100)",
                            peer
                        );
                    } else {
                        let dropped = node(|n| n.drop_session(&peer)).unwrap_or(false);
                        if dropped {
                            p5!(
                                "noise: dropped stale session with {:02x?} after DecryptFailed",
                                peer
                            );
                            // The session epoch changed: (sender, id) pairs from the old session
                            // must not suppress retransmissions of the new one.
                            SEEN_DM.with(|(slots, cursor)| {
                                *slots = [([0u8; 8], [0u8; 16]); SEEN_DM_SLOTS];
                                *cursor = 0;
                            });
                        }
                    }
                }
                let due = HANDSHAKE_RETRY.with(|last| match *last {
                    None => true,
                    Some(at) => boot_ms().saturating_sub(at) >= HANDSHAKE_RETRY_MS,
                });
                let no_session_with_peer =
                    node(|n| sender.is_some_and(|p| n.session(&p).is_none())).unwrap_or(false);
                if let (Some(peer), true) = (sender, no_session_with_peer && due)
                    && should_dial(&peer)
                {
                    let mut ephemeral = [0u8; 32];
                    Rng::new().read(&mut ephemeral);
                    if dev_seed_identity() {
                        p5!(
                            "noise: dev-seed identity — not dialing {:02x?} after its 0x11 (#23)",
                            peer
                        );
                        return Action::Nothing;
                    }
                    if !CLOCK.with(|c| c.synced()) {
                        p5!(
                            "noise: clock not synced yet — not answering 0x11 from {:02x?} with XX msg1",
                            peer
                        );
                        return Action::Nothing;
                    }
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
                "unusable: frame dropped link={} (rebuilt frame larger than FRAME_BUF/OUT_BUF, no session for that sender, or an inner payload that failed to parse)",
                link.label()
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

/// Send `bytes` over one peripheral link: one notification if it fits, fragments if not.
///
/// `conn` is the *specific* connection, not the stack: `AttributeServer::notify` walks every
/// connection on the stack and notifies each subscribed one, which was correct while only one
/// peripheral link could exist and is wrong now — a frame sealed for the phone would also be sent to
/// the other board, which cannot decrypt it and logs it as unusable. `Characteristic::notify_raw` on
/// a `GattConnection` addresses one peer, and the CCCD check inside it is per peer identity too.
///
/// Returns whether the host accepted everything. Note that trouble-host reports success even when no
/// peer has subscribed to the CCCD, so `true` means "handed to the host"; delivery is only visible as
/// the peer answering.
async fn send_peripheral(
    conn: &GattConnection<'_, '_, DefaultPacketPool>,
    server: &Server<'_>,
    mtu: u16,
    bytes: &[u8],
) -> bool {
    cap_record(b't', 0xFF, bytes);
    let mut staging = [0u8; FRAGMENT_MAX * FRAGMENT_STRIDE_MAX];
    let mut marks = [(0usize, 0usize); FRAGMENT_MAX];
    match plan_outbound(bytes, mtu, &mut staging, &mut marks) {
        Plan::Single => notify_peripheral(conn, server, bytes).await,
        Plan::Fragmented { count } => {
            for (offset, len) in marks[..count].iter().copied() {
                if !notify_peripheral(conn, server, &staging[offset..offset + len]).await {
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
    cap_record(b't', 0xFF, bytes);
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

/// One notification on our characteristic, to this peer only.
///
/// `store: false` on purpose: storing would write the outbound frame into the characteristic's
/// value, which is also where the peer's *inbound* write lands — the frame we last received would be
/// replaced by the frame we are sending.
async fn notify_peripheral(
    conn: &GattConnection<'_, '_, DefaultPacketPool>,
    server: &Server<'_>,
    bytes: &[u8],
) -> bool {
    match server.bitchat.packet.notify_raw(conn, bytes, false).await {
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
            if matches {
                // Remember it whether or not it is diallable *now*: the scan will not report this
                // address again (`FilterDuplicates::Enabled`), so the table is the only place a
                // later dial can come from.
                seen_record(addr);
            }

            let (first_match, seen) = {
                // Resolved OUTSIDE the stats closure: the arbitration takes the PEER_ADDR
                // and node mutexes, and no mutex is taken while holding another.
                let arbitrated = matches && dial_arbitrated_out(addr);
                stats(|s| {
                    s.adv_reports += 1;
                    if !matches {
                        return (false, s.adv_reports);
                    }
                    s.adv_matches += 1;
                    // Bench policy: when a peer is named, everything else is ignored — not merely
                    // logged — so a phone in the room cannot take the link we came for.
                    if let Some(only) = DIAL_ONLY
                        && addr != Address::random(only)
                    {
                        s.dial_only_skips += 1;
                        return (false, s.adv_reports);
                    }
                    // One ACL per peer: dialling a peer we are already linked to (in either role)
                    // always fails, so it is never a candidate.
                    if s.linked.contains(&Some(addr)) {
                        s.linked_skips += 1;
                        return (false, s.adv_reports);
                    }
                    // #16's role arbitration: a known peer whose id sorts below ours dials
                    // US (should_dial's rule, applied to the dial) — the phone's
                    // central-role links were never dropped in any run, ours were killed
                    // every 15-30 s. Its advertisement stays remembered (above) but never
                    // becomes a candidate.
                    if arbitrated {
                        s.dial_arbitrated_skips += 1;
                        return (false, s.adv_reports);
                    }
                    // First match wins; later ones are logged but not queued, so a second identical
                    // board does not make the central task chase a moving target.
                    let first = s.candidate.is_none();
                    if first {
                        s.candidate = Some(addr);
                    }
                    (first, s.adv_reports)
                })
            };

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

/// `connections_max = 2` is not decoration: the generated server keeps **one CCCD table per peer**
/// (`ClientAttTables<CONN_MAX>`), and the default is 1. With two peers connected, the second
/// `GattConnection::try_new` → `AttributeServer::connect` finds every slot taken and every one of them
/// still connected, and fails with `ConnectionLimitReached` — the link would be up with no GATT
/// server attached, which is the same dead end as the bug this file fixes. Two peers, two tables.
#[gatt_server(connections_max = 2)]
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

    // 0a. The hardware SHA-256 accelerator, before anything that hashes (the node's dedup
    //     tag, peer IDs, public digests, the Noise HKDF all route through
    //     `bitchat_proto::sha256`, which uses this peripheral when built with `hw-sha` —
    //     issue #35). The known-answer self-test below must pass before the radio starts:
    //     a wrong hash would corrupt dedup and peer IDs silently.
    bitchat_proto::sha256::init_hw(peripherals.SHA);
    {
        use bitchat_proto::sha256::{sha256, sha256_parts};
        // NIST FIPS 180-4: SHA-256("abc").
        let expect: [u8; 32] = [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ];
        let ok = sha256(b"abc") == expect && sha256_parts(&[b"a", b"b", b"c"]) == expect;
        // The shape that broke on 2026-12-14 (#65): two parts, 32 + 48 bytes, whose
        // boundary crosses the engine's 64-byte chunk inside the SECOND part. The old
        // wrapper discarded `update`'s returned remainder, so every such hash lost its
        // tail — the Noise transcript hash corrupted on exactly this shape and no
        // correct peer could complete a handshake with us. "abc" (3 bytes, one part)
        // cannot catch it; this vector can.
        let part_a: [u8; 32] = core::array::from_fn(|i| i as u8);
        let part_b: [u8; 48] = core::array::from_fn(|i| (i + 32) as u8);
        let expect_multipart: [u8; 32] = [
            0xc5, 0x67, 0x05, 0xfe, 0xa5, 0xb1, 0x10, 0xb8, 0xdc, 0x63, 0x68, 0x85, 0x33, 0xce,
            0xd2, 0x11, 0x67, 0xe6, 0x28, 0x01, 0x73, 0x87, 0xc8, 0x85, 0x42, 0x3b, 0x83, 0x5a,
            0x55, 0xed, 0xd5, 0xef,
        ];
        let ok = ok && sha256_parts(&[&part_a, &part_b]) == expect_multipart;
        if ok {
            p5!("boot: hw sha256 self-test ok (NIST abc + 32+48 chunk-boundary vectors)");
        } else {
            p5!("boot: hw sha256 self-test FAILED — hashes are wrong, dedup/peer ids unsafe");
        }
    }
    // 0. The node first, and for a stack reason rather than a hardware one: `Node::new` returns
    //    the whole node by value, so it exists as a temporary before it is written into the
    //    static, and that temporary is as large as the node. Built here it sits on a `main`
    //    frame that holds nothing else yet; built after `HostResources` and the GATT tables it
    //    overflows the main stack (which is what the first `p5` boot did: sp 21,856 bytes below
    //    the stack bottom, i.e. one node-sized temporary). Nothing in it touches the radio,
    //    the heap or the scheduler, so the order is free. The identity comes from NVS first
    //    (#22): `identity_init` only does flash reads through esp-storage, no node temporary.
    identity_init();
    // The message log mounts at the same shallow point of the frame as the identity store:
    // its boot scan holds ~3 KB of index, and everything later on this stack (the node
    // temporary, the radio bring-up) is deeper (#80 step 2). The card comes up first when
    // there is one (#140): `msglog_init` then mounts the history on the card.
    sd_init();
    msglog_init();
    cap_init();
    if DEV_SEED_IN_USE.load(Ordering::SeqCst) {
        p5!(
            "boot: WARNING — dev-seed identity in use: the keys are derivable from this public repo, sessions/DMs are refused without ALLOW_DEV_IDENTITY=1 (#23)."
        );
    }
    node_init();
    // The persistence paths must tell our own echoes from received lines without taking
    // the node mutex (they run inside frame processing) — capture the id once, here.
    node(|n| OUR_PEER.with(|p| *p = n.peer_id()));
    // Groups the phone invited us to last run, so a reflash does not cost the group its name or
    // key (bench, 2026-12-14: after every flash the dropdown went back to #341C). Here, not inside
    // `node_init`, because that frame still holds the 12 KiB `Node` temporary.
    group_store_load();
    favourite_load();
    peer_name_load();
    clock_load();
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

    p5!("bydchat — a bitchat node over BLE (bitchat-node + trouble-host 0.8)");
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
    //    could see a frame. Logged with the MAC and the generation it derived, because that is
    //    the only way to tell from a log whether two boards ended up with one identity.
    p5!(
        "board: mac={:02x?} nickname=\"{}\" generation={} firmware={}",
        mac.as_bytes(),
        nickname(),
        identity_generation(),
        SPLASH_VERSION
    );
    match node(|n| n.peer_id()) {
        Some(peer_id) => p5!("node: peer_id={:02x?}", peer_id),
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

    // 8. P7: the touch UI, when the build asks for it (BITCHAT_UI=1). Pins and calibration are
    // bringup-log §4b / §3; the display and touch have their own SPI buses, so they do not
    // disturb the radio or the console.
    let ui = if UI_ENABLED {
        use cyd_board::display::{Config as DisplayConfig, Display};
        use cyd_board::touch::{Calibration, Raw};
        use cyd_board::xpt2046::Touch;
        use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
        use esp_hal::spi::master::{Config as SpiConfig, Spi};
        use esp_hal::time::Rate;

        // Backlight LOW through init: the panel's RAM holds garbage until the first
        // clear, and the backlight pin used to come up here — a boot showed white noise
        // before the UI's first frame (#160 bench). It goes high only after the panel
        // has been cleared below.
        let mut bl = Output::new(peripherals.GPIO21, Level::Low, OutputConfig::default());
        let dc = Output::new(peripherals.GPIO2, Level::Low, OutputConfig::default());
        let cs = Output::new(peripherals.GPIO15, Level::High, OutputConfig::default());
        let lcd_spi = Spi::new(
            peripherals.SPI2,
            SpiConfig::default().with_frequency(Rate::from_hz(cyd_board::display::BUS_HZ)),
        )
        .expect("display spi")
        .with_sck(peripherals.GPIO14)
        .with_mosi(peripherals.GPIO13)
        .with_miso(peripherals.GPIO12);
        let mut display = Display::new(lcd_spi, dc, cs);
        let id = display.read_id();
        // RDDID (0x04) on these CYD boards returns garbage (MISO is unreliable/unwired:
        // c1 read 00 0c 03 pre-init and 02 01 c0 post-init; c2 read 02 02 00 — never the
        // ST7789's 85 85 52), so the panel is identified functionally, not by ID (#31).
        p5!(
            "ui: panel RDDID id={:02x?} (unreliable on this board; ST7789 = 85 85 52)",
            id
        );
        let panel = panel();
        p5!(
            "ui: panel init {:?} for mac={:02x?}",
            panel,
            esp_hal::efuse::base_mac_address().as_bytes()
        );
        display.init(&DisplayConfig {
            panel,
            ..DisplayConfig::default()
        });
        // Clear the whole panel BEFORE the backlight comes up (#160 bench): the splash
        // only repaints its own band, and every pixel outside it keeps the panel RAM's
        // garbage until the first full frame — with the backlight already on, boot read
        // as a broken screen. Black first, then light. Dropping the pin keeps its level.
        cyd_ui::Screen::clear(&mut display);
        bl.set_high();
        let _ = bl;
        let t_cs = Output::new(peripherals.GPIO33, Level::High, OutputConfig::default());
        let t_irq = Input::new(
            peripherals.GPIO36,
            InputConfig::default().with_pull(Pull::Up),
        );
        let t_spi = Spi::new(
            peripherals.SPI3,
            SpiConfig::default().with_frequency(Rate::from_khz(1000)),
        )
        .expect("touch spi")
        .with_sck(peripherals.GPIO25)
        .with_mosi(peripherals.GPIO32)
        .with_miso(peripherals.GPIO39);
        let touch = Touch::new(t_spi, t_cs, t_irq);
        // silence the unused-calibration warning path: the loop builds its own
        let _ = (Calibration::from_targets, Raw { x: 0, y: 0 });
        Some(ui_loop(display, touch))
    } else {
        None
    };

    // 9. Runner + both roles + status line + console (+ UI), all forever.
    let core = join(
        runner.run_with_handler(&EVENTS),
        join(
            peripheral_role(&stack),
            join(
                central_role(&stack),
                join(status_loop(), console_loop(console_rx)),
            ),
        ),
    );
    match ui {
        Some(ui) => {
            let _ = join(core, ui).await;
        }
        None => {
            let _ = core.await;
        }
    }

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
        "help" => p5!(
            "console: dm <text> | dmto <peer-id-hex> <text> | dmc <text> | dmp <text> | pub [#channel] <text> | gnew | gjoin <id-hex> <key-hex> | gdm <id-hex> <text> | fav <peer-id-hex> | unfav <peer-id-hex> | favs | status | announce | capdump | capdump-all | help"
        ),
        "status" => console_status(),
        "capdump" => cap_dump(16),
        "capdump-all" => cap_dump(usize::MAX / 2),
        "seqs" => {
            // Diagnostic (#120's bench round): the order the screen's conversation actually
            // has — each RAM line's seq, target and first text bytes in the order
            // `conversation()` would walk it (arrival seq order), plus the flash index's
            // seq range. A message displaying out of order means its seq is wrong; this
            // says which one and by how much.
            p5!("seqs: RAM ring in arrival order:");
            UI_LOG.with(|log| {
                let n = log.lines.len();
                let mut lines: alloc::vec::Vec<&UiLine> = (0..n)
                    .filter_map(|i| log.lines[(log.next + i) % n].as_ref())
                    .collect();
                lines.sort_by_key(|slot| slot.seq);
                for slot in lines {
                    let tag = match &slot.target {
                        Target::Public => alloc::string::String::from("pub"),
                        Target::Channel(t, l) => {
                            alloc::format!("ch:{}", ascii(&t[..*l]))
                        }
                        Target::Dm(id) => alloc::format!("dm:{:02x}{:02x}", id[0], id[1]),
                        Target::Group(g) => alloc::format!("gp:{:02x}{:02x}", g[0], g[1]),
                    };
                    p5!(
                        "seqs: seq={} {} id={:016x} ts={} text={:?}",
                        slot.seq,
                        tag,
                        slot.id,
                        slot.ts,
                        ascii(&slot.text[..slot.len.min(16)])
                    );
                }
            });
            MSG_INDEX.with(|ix| {
                let seqs: alloc::vec::Vec<u32> = ix.0[..ix.1].iter().map(|l| l.seq).collect();
                p5!("seqs: flash index ({}): {:?}", seqs.len(), seqs);
            });
        }
        "announce" => {
            ANNOUNCE_AFTER_SYNC.with(|f| *f = true);
            p5!("console: announce requested — it goes out on the next tick of a live link");
        }
        _ => {
            if let Some(rest) = command.strip_prefix("pub ") {
                console_pub(rest);
                return;
            }
            if command == "gnew" {
                console_gnew();
                return;
            }
            if let Some(rest) = command.strip_prefix("gjoin ") {
                console_gjoin(rest);
                return;
            }
            if let Some(rest) = command.strip_prefix("gdm ") {
                console_gdm(rest);
                return;
            }
            if command == "favs" {
                console_favs();
                return;
            }
            if let Some(rest) = command.strip_prefix("fav ") {
                console_fav(rest, true);
                return;
            }
            if let Some(rest) = command.strip_prefix("unfav ") {
                console_fav(rest, false);
                return;
            }
            if let Some(rest) = command.strip_prefix("dmto ") {
                // `dmto <16 hex chars> <text>`: seal to a peer that is not the last session
                // peer — the phone while a board-to-board link is up, say. The frame carries
                // the recipient, so it can leave on any live link and the mesh relays it.
                let (id_text, body) = match rest.split_once(' ') {
                    Some(pair) => pair,
                    None => {
                        p5!("console: dmto needs a 16-hex-char peer id and some text");
                        return;
                    }
                };
                match parse_peer_id(id_text) {
                    Some(peer) => console_dm_to(peer, body),
                    None => p5!(
                        "console: {:?} is not a peer id (16 hex chars, e.g. e0abb195b8fc219b)",
                        id_text
                    ),
                }
                return;
            }
            let named = command
                .strip_prefix("dmc ")
                .map(|body| (body, Some(LinkRole::Central)))
                .or_else(|| {
                    command
                        .strip_prefix("dmp ")
                        .map(|body| (body, Some(LinkRole::Peripheral)))
                })
                .or_else(|| command.strip_prefix("dm ").map(|body| (body, None)));
            match named {
                Some((body, role)) if !body.trim().is_empty() => console_dm(body, role),
                Some(_) => p5!("console: dm needs some text"),
                None => p5!("console: unknown command {command:?} (try help)"),
            }
        }
    }
}

fn console_status() {
    let sessions = node(|n| n.session_count()).unwrap_or(0);
    let session = LAST_SESSION.with(|slot| *slot);
    // One line, one slot per field: the whole point of the second peripheral slot is that a board
    // can show `peripheral0=up(mtu=251) peripheral1=up(mtu=251)` — the phone and the other board
    // at the same time — so the console command has to be able to print exactly that.
    let (c0, p0, p1) = (
        LinkId::central(0),
        LinkId::peripheral(0),
        LinkId::peripheral(1),
    );
    stats(|st| {
        p5!(
            "console: links={} central0={}(mtu={}) peripheral0={}(mtu={}) peripheral1={}(mtu={}) free_peripheral_slots={} sessions={} clock={} session={:?}",
            st.links(),
            up_word(st.up(c0)),
            st.mtu(c0),
            up_word(st.up(p0)),
            st.mtu(p0),
            up_word(st.up(p1)),
            st.mtu(p1),
            st.free_peripheral_slots(),
            sessions,
            clock_state(),
            session
        )
    });
    SESSION_PEERS.with(|slots| {
        p5!(
            "console: session peers central0={:02x?} peripheral0={:02x?} peripheral1={:02x?}",
            slots[c0.index()],
            slots[p0.index()],
            slots[p1.index()]
        )
    });
}

/// `dm <text>`: seal a text message to the last session peer and queue it for its link.
///
/// `dmc`/`dmp` name a direction, and with [`SLOTS`] peripheral slots a direction is not yet a
/// link: the first slot of that role with a session wins, and the log line says which one it was
/// so a DM that lands on the wrong peer is visible rather than mysterious.
/// Parse `text` as lowercase/uppercase hex into `out`, returning the byte count.
fn parse_hex(text: &str, out: &mut [u8]) -> Option<usize> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) || bytes.len() / 2 > out.len() {
        return None;
    }
    let mut at = 0;
    while at < bytes.len() {
        let hi = hex_nibble(bytes[at])?;
        let lo = hex_nibble(bytes[at + 1])?;
        out[at / 2] = (hi << 4) | lo;
        at += 2;
    }
    Some(at / 2)
}

/// `gnew`: create a private group — random 16-byte ID and 32-byte key from the TRNG — and print
/// both as hex so they can be handed to another board (`gjoin`). The key never leaves the board
/// except by an explicit console command.
fn console_gnew() {
    let mut id = [0u8; bitchat_node::group::GROUP_ID_LEN];
    let mut key = [0u8; bitchat_node::group::GROUP_KEY_LEN];
    Rng::new().read(&mut id);
    Rng::new().read(&mut key);
    let g = bitchat_node::Group::unnamed(id, key, 0);
    if node(|n| n.join_group(g)).unwrap_or(false) {
        // Persist on the next status tick — without this the group lived only in RAM (#24).
        GROUP_STORE_DIRTY.store(true, Ordering::SeqCst);
        p5!(
            "console: new group id={:02x?} key={:02x?} — share both with a peer's gjoin",
            id,
            key
        );
    } else {
        p5!("console: the group table is full (4)");
    }
}

/// `gjoin <32-hex id> <64-hex key>`: store a shared group key.
fn console_gjoin(rest: &str) {
    let Some((id_text, key_text)) = rest.split_once(' ') else {
        p5!("console: gjoin needs <32-hex id> <64-hex key>");
        return;
    };
    let mut id = [0u8; bitchat_node::group::GROUP_ID_LEN];
    let mut key = [0u8; bitchat_node::group::GROUP_KEY_LEN];
    let (Some(id_len), Some(key_len)) =
        (parse_hex(id_text, &mut id), parse_hex(key_text, &mut key))
    else {
        p5!("console: gjoin needs hex ids");
        return;
    };
    if id_len != bitchat_node::group::GROUP_ID_LEN || key_len != bitchat_node::group::GROUP_KEY_LEN
    {
        p5!("console: id must be 16 bytes (32 hex), key 32 bytes (64 hex)");
        return;
    }
    let g = bitchat_node::Group::unnamed(id, key, 0);
    if node(|n| n.join_group(g)).unwrap_or(false) {
        GROUP_STORE_DIRTY.store(true, Ordering::SeqCst);
        p5!("console: joined group {:02x?} (key stored, epoch 0)", id);
    } else {
        p5!("console: the group table is full (4)");
    }
}

/// `fav <16-hex peer id>` / `unfav <16-hex peer id>`: pin or unpin a peer as a favourite. The
/// set persists in the NVS log on the next status tick (#22) and the room list marks it.
fn console_fav(rest: &str, add: bool) {
    let Some(peer) = parse_peer_id(rest.trim()) else {
        p5!(
            "console: {:?} is not a peer id (16 hex chars, e.g. e0abb195b8fc219b)",
            rest.trim()
        );
        return;
    };
    let changed = FAVOURITES.with(|f| {
        let count = f.1;
        if add {
            if f.0[..count].contains(&peer) {
                return false;
            }
            if count >= cyd_board::store::FAVOURITE_SLOTS {
                return false;
            }
            f.0[count] = peer;
            f.1 = count + 1;
            true
        } else {
            match f.0[..count].iter().position(|id| *id == peer) {
                Some(i) => {
                    f.0.copy_within(i + 1..count, i);
                    f.1 = count - 1;
                    true
                }
                None => false,
            }
        }
    });
    if !changed {
        p5!(
            "console: {} {:02x?} {}",
            if add {
                "favourites full (4) —"
            } else {
                "not a favourite —"
            },
            peer,
            "nothing changed"
        );
        return;
    }
    FAVOURITES_DIRTY.store(true, Ordering::SeqCst);
    p5!(
        "console: {} favourite {:02x?} — persisted on the next status tick",
        if add { "pinned" } else { "unpinned" },
        peer
    );
}

/// `favs`: list the pinned peers.
fn console_favs() {
    FAVOURITES.with(|f| {
        if f.1 == 0 {
            p5!("console: no favourites (fav <peer-id-hex> to pin one)");
        } else {
            for id in &f.0[..f.1] {
                p5!("console: favourite {:02x?}", id);
            }
        }
    });
}

/// `gdm <32-hex id> <text>`: seal a group message (frame 0x25) and broadcast it on every live
/// link, like `pub`.
fn console_gdm(rest: &str) {
    let Some((id_text, text)) = rest.split_once(' ') else {
        p5!("console: gdm needs <32-hex id> <text>");
        return;
    };
    if text.trim().is_empty() {
        p5!("console: gdm needs some text");
        return;
    }
    let mut id = [0u8; bitchat_node::group::GROUP_ID_LEN];
    if parse_hex(id_text, &mut id) != Some(bitchat_node::group::GROUP_ID_LEN) {
        p5!(
            "console: {:?} is not a 16-byte group id (32 hex chars)",
            id_text
        );
        return;
    }
    let mut nonce = [0u8; bitchat_node::group::NONCE_LEN];
    Rng::new().read(&mut nonce);
    let mut frame = [0u8; OUT_BUF];
    let len = match node(|n| {
        n.send_group(
            &id,
            text.as_bytes(),
            out_ttl(),
            wall_ms(),
            &nonce,
            &mut frame,
        )
    }) {
        Some(Ok(len)) => len,
        Some(Err(e)) => {
            p5!(
                "console: could not seal the group message: {:?} (unknown group id?)",
                e
            );
            return;
        }
        None => {
            p5!("console: the node is not initialised");
            return;
        }
    };
    let mut queued = 0;
    let mut index = 0;
    while index < ROLE_SLOTS {
        let link = LinkId::from_index(index);
        if stats(|s| s.up(link)) && queue_outbound(link, BROADCAST_PEER, &frame[..len]) {
            queued += 1;
        }
        index += 1;
    }
    p5!(
        "console: sent a {} byte group message to {:02x?} — queued on {} link(s)",
        len,
        id,
        queued
    );
    if queued > 0 {
        console_echo(Target::Group(id), text);
    }
}

/// Post to the public channel: `pub [#channel] <text>`.
///
/// The owner's rule for anything a board publishes is that the body is a bare SHA-256 digest,
/// never content (`bitchat_node::Digest` has no constructor that takes a body without hashing
/// it), so the text given here is hashed and only the 64 hex characters go on the wire. An
/// optional leading `#channel` selects the channel — upstream carries the channel as a hashtag
/// in the message text, there is no channel field in the payload (`research/03` §6/§7) — and
/// stays in front of the digest, because a channel name is not content.
fn console_pub(rest: &str) {
    let (channel, text) = match rest.strip_prefix('#') {
        Some(after_hash) => match after_hash.split_once(' ') {
            Some((tag, text)) => (Some(tag), text),
            None => (None, after_hash),
        },
        None => (None, rest),
    };
    if text.trim().is_empty() {
        p5!("console: pub needs some text to hash");
        return;
    }
    if let Some(tag) = channel {
        let ok = !tag.is_empty()
            && tag.len() <= 24
            && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !ok {
            p5!(
                "console: {:?} is not a channel tag (1-24 chars of [a-z0-9_])",
                tag
            );
            return;
        }
    }
    // The screen shows what was typed; the wire gets the digest only (public rule).
    console_echo(Target::Public, rest);
    let digest = bitchat_node::Digest::of(text.as_bytes());
    let mut body = [0u8; 1 + 24 + 1 + bitchat_node::public::DIGEST_LEN];
    let mut body_len = 0;
    if let Some(tag) = channel {
        body[0] = b'#';
        body[1..1 + tag.len()].copy_from_slice(tag.as_bytes());
        body[1 + tag.len()] = b' ';
        body_len = 1 + tag.len() + 1;
    }
    body[body_len..body_len + bitchat_node::public::DIGEST_LEN].copy_from_slice(digest.as_bytes());
    body_len += bitchat_node::public::DIGEST_LEN;

    let mut preimage = [0u8; 2048];
    let mut frame = [0u8; OUT_BUF];
    let len = match node(|n| {
        n.send_public(
            &body[..body_len],
            wall_ms(),
            out_ttl(),
            &mut preimage,
            &mut frame,
        )
    }) {
        Some(Ok(len)) => len,
        Some(Err(e)) => {
            p5!("console: could not build the public frame: {:?}", e);
            return;
        }
        None => {
            p5!("console: the node is not initialised");
            return;
        }
    };
    // A public post goes out on every live link at once; peers relay it onward (TTL-1).
    let mut queued = 0;
    let mut index = 0;
    while index < ROLE_SLOTS {
        let link = LinkId::from_index(index);
        if stats(|s| s.up(link)) && queue_outbound(link, BROADCAST_PEER, &frame[..len]) {
            queued += 1;
        }
        index += 1;
    }
    match channel {
        Some(tag) => p5!(
            "console: posted a {} byte frame to #{} (digest {}) — queued on {} link(s)",
            len,
            tag,
            digest.as_str(),
            queued
        ),
        None => p5!(
            "console: posted a {} byte frame to the public channel (digest {}) — queued on {} link(s)",
            len,
            digest.as_str(),
            queued
        ),
    }
}

/// Seal a DM to an explicit peer id and queue it on any live link — the frame's recipient field
/// is what routes it, so with two links up the mesh relays it to the peer that is not on the
/// link it leaves on.
/// The link that actually carries `peer`: a frame sealed for a peer must leave on its own
/// link, not on whichever link's session event fired last — a relay cannot decrypt or
/// re-seal, so a frame queued on a neighbour's link dies there when the neighbour has no
/// route onward (#102: the phone's read receipt left on the c2 link and was never seen).
/// Prefers the live link whose session peer is `peer`; falls back to any live link (the
/// mesh relays); `None` when nothing is up.
fn link_carrying(peer: [u8; 8]) -> Option<LinkId> {
    stats(|s| {
        let mut index = 0;
        while index < ROLE_SLOTS {
            let link = LinkId::from_index(index);
            if s.up(link) && SESSION_PEERS.with(|slots| slots[link.index()]) == Some(peer) {
                return Some(link);
            }
            index += 1;
        }
        // #110: the only fallback is the link the peer was last heard on. The old fallback —
        // any up link — could not tell "reachable through this relay" from "gone from the
        // mesh", and sealed a DM for a vanished peer onto whichever link was up: the frame is
        // undecryptable there, the relay floods it into dedup, and the outbound slot burns.
        // The last-heard link is proven by the peer's own traffic ([`PEER_LINK`]); without
        // fresh traffic, there is no path and the caller learns so.
        //
        // #120's bench round adds the second half of that test: "last heard" includes
        // traffic that arrived RELAYED through the link, and a relayed arrival is not a
        // path — the bench sent a DM to c1 the moment c1's direct link had died, the
        // last-heard entry pointed at the phone's link (c1's frames had been arriving
        // relayed through it), the c1-sealed frame went to the phone and died quietly,
        // and because the queue accepted it the outbox never parked a copy: nothing
        // re-sent when c1 came back. The fallback now answers only while the peer is
        // still FRESH on the mesh (`peer_active`, the same 30 s window the peer table
        // expires on) — a peer heard only through relays is tabled by its relayed
        // announces, so multi-hop routing keeps working; a peer gone past the timeout
        // has no path, and the caller parks.
        //
        // #76's bench round splits the memory in two: a DIRECT arrival (the peer's own
        // connection) beats a relayed one, and each candidate is tried independently —
        // a stale direct entry whose link died must not shadow a live relay path either.
        peer_last_links(peer)
            .into_iter()
            .flatten()
            .find(|&candidate| {
                s.up(candidate) && node(|n| n.peer_active(&peer, boot_ms())).unwrap_or(false)
            })
    })
}

/// Local echo for a console send: the on-screen log then reads as both halves of the
/// conversation. What is *typed* is drawn on our own screen only — what leaves the board is
/// unchanged (a digest for anything public), same rule as `ui_send`'s echo.
fn console_echo(target: Target, body: &str) {
    console_echo_id(target, body, None);
}

fn console_echo_id(target: Target, body: &str, id: Option<[u8; 16]>) {
    let ours = node(|n| n.peer_id()).unwrap_or([0u8; 8]);
    ui_push_full(target, ours, body.as_bytes(), wall_ms(), id);
}

// ---------------------------------------------------------------------------
// The unsent outbox (#80 step 1). Upstream queues a DM whose peer has no session
// pre-handshake and retries on reconnect (`MessageOutboxStore`, persisted); we lost the
// message the moment no link carried the peer. The outbox parks the PLAINTEXT — the seal
// needs a session, which may not exist yet, so every retry re-seals fresh (upstream's
// re-seal does the same; #99/#100's refused frames are exactly why a stale seal must not be
// kept) — and sends it on two triggers: the link loops' session-just-up fast path, and a
// sweep beside the status line. RAM only, ~1.1 KB of .bss: a reboot drops it, which is #80
// step 2's (persistence) scope.
// ---------------------------------------------------------------------------

/// How long a parked DM keeps trying before it is dropped. Upstream retries until its outbox
/// expiry; an hour bounds how long a checkmark says "sent" without any user-visible
/// expired state. Monotonic (`boot_ms`), like every other lifetime here.
const OUTBOX_TTL_MS: u64 = 60 * 60 * 1000;

/// How long a sent-but-unacknowledged DM waits before the sweep re-sends it. The wait is
/// what keeps a flapping link from flooding the receiver: within it the first copy is
/// either on its way or its delivered receipt is about to retire the entry.
const OUTBOX_RESEND_WAIT_MS: u64 = 60 * 1000;

const OUTBOX_SLOTS: usize = 4;

struct OutboxEntry {
    queued_ms: u64,
    peer: [u8; 8],
    len: usize,
    text: [u8; private_message::MAX_CONTENT],
    /// The message id the last sealed send carried — all-zero when nothing has left yet.
    /// A re-send REUSES it: the receiver keys its seen-id dedupe on the id, so a
    /// retransmission is the same message, never a second bubble (#120's bench round,
    /// where re-sealed retries showed one parked DM as four).
    sent_id: [u8; 16],
    /// When the last send left (`boot_ms`); the re-send throttle's other half.
    sent_ms: u64,
}

// Heap, not .bss, on purpose: the outbox's ~1.1 KB as a static is .bss "straight off the
// stack" (the memory note at the top of this file), and the first build with it tripped the
// boot chain's stack guard again. Allocated on the first park instead — boot never touches
// it, and the heap only pays while someone has actually parked a DM (the same lazy pattern
// as OUTBOUND).
static OUTBOX_PARK: NonReentrantMutex<
    Option<alloc::boxed::Box<[Option<OutboxEntry>; OUTBOX_SLOTS]>>,
> = NonReentrantMutex::new(None);

/// Run `f` on the outbox slots, allocating them on the first use.
fn outbox_with<R>(f: impl FnOnce(&mut [Option<OutboxEntry>; OUTBOX_SLOTS]) -> R) -> R {
    OUTBOX_PARK.with(|slot| {
        let slots =
            slot.get_or_insert_with(|| alloc::boxed::Box::new([const { None }; OUTBOX_SLOTS]));
        f(slots)
    })
}

fn outbox_len() -> usize {
    outbox_with(|slots| slots.iter().filter(|e| e.is_some()).count())
}

/// Park a DM as the at-least-once safety net every outgoing DM gets (#120's bench round):
/// the entry lives until the DELIVERED receipt for its id retires it, or the TTL drops
/// it. `sent_id` non-zero means the frame already left once (the direct send's seal — a
/// session the peer has since rebooted away from seals a frame it can never open, and
/// without this copy the message was lost while reading as sent); zero means nothing has
/// left yet and the session-up flush sends it fresh. Entries APPEND — the old
/// replace-the-peer's-entry rule silently lost every DM but the newest when two were
/// parked in a row; a full table drops its oldest.
fn outbox_park(peer: [u8; 8], text: &[u8], sent_id: [u8; 16], sent_ms: u64) {
    let len = text.len();
    outbox_with(|slots| {
        let at = match slots.iter().position(|e| e.is_none()) {
            Some(at) => at,
            None => slots
                .iter()
                .enumerate()
                .filter(|(_, e)| e.is_some())
                .min_by_key(|(_, e)| e.as_ref().unwrap().queued_ms)
                .map(|(at, _)| at)
                .unwrap_or(0),
        };
        if slots[at].is_some() {
            p5!("outbox: full — the oldest parked DM is dropped to make room");
        }
        let mut stored = [0u8; private_message::MAX_CONTENT];
        stored[..len].copy_from_slice(text);
        slots[at] = Some(OutboxEntry {
            queued_ms: boot_ms(),
            peer,
            len,
            text: stored,
            sent_id,
            sent_ms,
        });
    });
    p5!(
        "outbox: parked a {} byte DM to {:02x?} ({} pending) — it retires on the delivered receipt (#80, #120)",
        len,
        peer,
        outbox_len()
    );
}

/// Seal `text` to `peer` under message id `msg_id` and queue it on `link`. True when it
/// left: sealed (which also `note_sent`s it for receipt tracking) and queued; a busy
/// outbound slot or a dead session keeps the entry for the next retry.
fn outbox_try_one(peer: [u8; 8], text: &[u8], msg_id: &[u8; 16], link: LinkId) -> bool {
    let mut frame = [0u8; OUT_BUF];
    match seal_text_id(&peer, text, msg_id, &mut frame) {
        Ok((len, _)) => {
            if queue_outbound(link, peer, &frame[..len]) {
                p5!(
                    "outbox: sent a {} byte DM to {:02x?} on the {} link (#80)",
                    len,
                    peer,
                    link.label()
                );
                true
            } else {
                p5!("outbox: the outbound slot is busy — the parked DM waits");
                false
            }
        }
        Err(e) => {
            p5!(
                "outbox: could not seal the parked DM to {:02x?}: {:?} — kept for retry",
                peer,
                e
            );
            false
        }
    }
}

/// Send every parked DM for `peer` on the link that carries it (the session-just-up fast
/// path; the sweep is the backstop). At-least-once (#120): a send does NOT remove its
/// entry — the delivered receipt does — and a re-send reuses the entry's message id, so
/// a receiver that already showed the first copy swallows the retransmission. A session
/// that just (re)established is exactly why a previous send may have died unread: the
/// flush re-sends regardless of the throttle, under the same id.
fn outbox_flush_peer(peer: [u8; 8]) {
    let Some(link) = link_carrying(peer) else {
        return; // no path right now; the sweep retries
    };
    let mut pending = [const { None }; OUTBOX_SLOTS];
    outbox_with(|slots| {
        for (at, entry) in slots.iter().enumerate() {
            if let Some(entry) = entry
                && entry.peer == peer
            {
                let mut text = [0u8; private_message::MAX_CONTENT];
                text[..entry.len].copy_from_slice(&entry.text[..entry.len]);
                pending[at] = Some((text, entry.len, entry.sent_id));
            }
        }
    });
    for (at, slot) in pending.into_iter().enumerate() {
        let Some((text, len, sent_id)) = slot else {
            continue;
        };
        let fresh = sent_id == [0u8; 16];
        let id = if fresh { next_message_id() } else { sent_id };
        if outbox_try_one(peer, &text[..len], &id, link) {
            outbox_with(|slots| {
                if let Some(entry) = slots[at].as_mut().filter(|e| e.peer == peer) {
                    entry.sent_id = id;
                    entry.sent_ms = boot_ms();
                }
            });
        }
    }
}

/// Retire delivered entries, drop expired ones, then re-send survivors whose wait has
/// elapsed and whose peer a link now carries. Called from the status tick (10 s) — the
/// backstop behind the session-up flush. At-least-once (#120): an entry leaves the table
/// only on its delivered receipt (the receiver opened the message) or the TTL; a send
/// that died unread — a stale seal against a peer that rebooted, a link that dropped
/// mid-flight — re-sends after [`OUTBOX_RESEND_WAIT_MS`], under the SAME message id, so
/// the receiver's seen-id dedupe never shows it twice.
fn outbox_sweep() {
    let now = boot_ms();
    outbox_with(|slots| {
        for slot in slots.iter_mut() {
            let Some(entry) = slot else { continue };
            if now.saturating_sub(entry.queued_ms) > OUTBOX_TTL_MS {
                p5!(
                    "outbox: a DM to {:02x?} expired after an hour of retries — dropped (#80)",
                    entry.peer
                );
                *slot = None;
            } else if entry.sent_id != [0u8; 16]
                && status_of(entry.peer, &id_hash(&entry.sent_id)) >= 2
            {
                p5!(
                    "outbox: a DM to {:02x?} was delivered — the entry retires (#120)",
                    entry.peer
                );
                *slot = None;
            }
        }
    });
    // Copy the survivors out first: sending takes the node and OUTBOUND locks, which must not
    // nest inside OUTBOX_PARK.
    let mut pending = [const { None }; OUTBOX_SLOTS];
    outbox_with(|slots| {
        for (at, entry) in slots.iter().enumerate() {
            if let Some(entry) = entry {
                let mut text = [0u8; private_message::MAX_CONTENT];
                text[..entry.len].copy_from_slice(&entry.text[..entry.len]);
                pending[at] = Some((text, entry.len, entry.sent_id, entry.sent_ms, entry.peer));
            }
        }
    });
    for (at, slot) in pending.into_iter().enumerate() {
        let Some((text, len, sent_id, sent_ms, peer)) = slot else {
            continue;
        };
        if sent_id != [0u8; 16] && now.saturating_sub(sent_ms) < OUTBOX_RESEND_WAIT_MS {
            continue; // in flight: the receipt has time to come back
        }
        let Some(link) = link_carrying(peer) else {
            continue;
        };
        let fresh = sent_id == [0u8; 16];
        let id = if fresh { next_message_id() } else { sent_id };
        // Lazy sessions (#76): a parked DM that has never left and whose peer has no
        // session IS the private traffic that justifies a handshake — ask for one before
        // the seal attempt (which would just fail NoSession again). The retry gap and the
        // session-just-up flush make this a once-per-5 s nudge, not a flood; the DM
        // itself leaves when `established` fires.
        if fresh {
            maybe_begin_xx(peer, link);
        }
        if outbox_try_one(peer, &text[..len], &id, link) {
            outbox_with(|slots| {
                if let Some(entry) = slots[at].as_mut().filter(|e| e.peer == peer) {
                    entry.sent_id = id;
                    entry.sent_ms = boot_ms();
                }
            });
        }
    }
}

/// Lazy session establishment's engine (#76): open XX to `peer` on `link` when the send
/// path (or the sweep) first has traffic for a peer we hold no session with. The same
/// gates as the 0x11-triggered dial: the dev-seed refusal (#23), a synced clock (an
/// uptime-stamped message 1 is dropped by a stock peer), and the shared handshake retry
/// gap — so a lazy dial cannot flood a peer that is not answering. The message-1 frame
/// leaves through the ordinary outbound queue on `link`; when the session completes, the
/// session-just-up path flushes the parked DM that asked for it. Returns true when a
/// handshake was actually started.
fn maybe_begin_xx(peer: [u8; 8], link: LinkId) -> bool {
    if node(|n| n.session(&peer).is_some()).unwrap_or(true) {
        return false;
    }
    if dev_seed_identity() {
        return false;
    }
    if !CLOCK.with(|c| c.synced()) {
        return false;
    }
    let due = HANDSHAKE_RETRY.with(|last| match *last {
        None => true,
        Some(at) => boot_ms().saturating_sub(at) >= HANDSHAKE_RETRY_MS,
    });
    if !due {
        return false;
    }
    let mut ephemeral = [0u8; 32];
    Rng::new().read(&mut ephemeral);
    let mut frame = [0u8; OUT_BUF];
    match node(|n| n.begin_handshake(&peer, ephemeral, wall_ms(), &mut frame)) {
        Some(Ok(len)) => {
            HANDSHAKE_RETRY.with(|last| *last = Some(boot_ms()));
            if queue_outbound(link, peer, &frame[..len]) {
                p5!(
                    "lazy: no session with {:02x?} — XX message 1 queued on the {} link (#76)",
                    peer,
                    link.label()
                );
                true
            } else {
                p5!("lazy: the outbound slot is busy — the XX waits for the sweep");
                false
            }
        }
        Some(Err(e)) => {
            p5!(
                "lazy: could not start XX with {:02x?}: {:?} — the sweep retries",
                peer,
                e
            );
            false
        }
        None => false,
    }
}

fn console_dm_to(peer: [u8; 8], body: &str) {
    // Bound to what one content TLV carries, on a character boundary so the text stays UTF-8.
    // Done before the link check: a parked DM needs the bounded text too (#80).
    let mut end = core::cmp::min(body.len(), private_message::MAX_CONTENT);
    while end > 0 && !body.is_char_boundary(end) {
        end -= 1;
    }
    let text = &body.as_bytes()[..end];
    let Some(link) = link_carrying(peer) else {
        // #80 step 1: park instead of losing. The echo still happens (upstream shows such a
        // message as NotSentYet); the sweep or the session-up flush sends it. The echoed
        // line carries no message id, so its checkmark stays dark grey — the receipt only
        // attaches to a sealed id, and the flush mints one when it sends.
        outbox_park(peer, text, [0u8; 16], 0);
        console_echo_id(Target::Dm(peer), &body[..end], None);
        return;
    };
    let mut frame = [0u8; OUT_BUF];
    match seal_text(&peer, text, &mut frame) {
        Ok((len, msg_id)) => {
            if queue_outbound(link, peer, &frame[..len]) {
                p5!(
                    "console: queued a {} byte DM to {:02x?} on the {} link; it leaves on the next tick",
                    len,
                    peer,
                    link.label()
                );
                // At-least-once (#120): the outbox keeps a copy under this id until the
                // delivered receipt retires it — a frame sealed on a session the peer has
                // since rebooted away from is undecryptable there and would otherwise be
                // lost while reading as sent. A re-send reuses the id, so a receiver that
                // already showed the first copy never shows it twice.
                outbox_park(peer, text, msg_id, boot_ms());
                console_echo_id(Target::Dm(peer), &body[..end], Some(msg_id));
            } else {
                // The outbound slot is busy — parking beats refusing: the sweep sends this
                // once the slot frees (#80). The already-sealed id is burned (its re-seal
                // mints a fresh one), so the echoed line has no receipt tracking.
                outbox_park(peer, text, [0u8; 16], 0);
                p5!("console: the outbound slot is busy — the DM is parked in the outbox (#80)");
                console_echo_id(Target::Dm(peer), &body[..end], None);
            }
        }
        Err(e) => {
            // A link without a session: park (#80) — and, lazy sessions (#76), START the
            // handshake now: the link is up, this DM is the private traffic that justifies
            // it, and the session-just-up flush sends the parked text the moment the XX
            // completes. Upstream's sendOrQueueNoisePayload is exactly this shape.
            outbox_park(peer, text, [0u8; 16], 0);
            maybe_begin_xx(peer, link);
            p5!(
                "console: could not seal the DM to {:02x?}: {:?} — parked in the outbox, XX requested (#76)",
                peer,
                e
            );
            console_echo_id(Target::Dm(peer), &body[..end], None);
        }
    }
}

fn console_dm(body: &str, named: Option<LinkRole>) {
    let chosen = match named {
        Some(role) => role.links().into_iter().find_map(|link| {
            SESSION_PEERS
                .with(|slots| slots[link.index()])
                .map(|peer| (peer, link))
        }),
        // #110: the remembered session's link may have dropped or changed hands since; re-resolve
        // the peer's link the same way `console_dm_to` does, and refuse when nothing carries it.
        None => LAST_SESSION
            .with(|slot| *slot)
            .and_then(|(peer, _)| link_carrying(peer).map(|link| (peer, link))),
    };
    let Some((peer, link)) = chosen else {
        p5!("console: no session on that link yet — dm needs one (watch for SESSION UP)");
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
        Ok((len, msg_id)) => {
            if queue_outbound(link, peer, &frame[..len]) {
                p5!(
                    "console: queued a {} byte DM to {:02x?} on the {} link; it leaves on the next tick",
                    len,
                    peer,
                    link.label()
                );
                // At-least-once (#120), same as the UI's send path.
                outbox_park(peer, &body.as_bytes()[..end], msg_id, boot_ms());
                console_echo_id(Target::Dm(peer), &body[..end], Some(msg_id));
            } else {
                p5!("console: a frame is already queued — wait for it to leave");
                outbox_park(peer, &body.as_bytes()[..end], [0u8; 16], 0);
            }
        }
        Err(e) => {
            p5!("console: could not seal the DM: {:?}", e);
            outbox_park(peer, &body.as_bytes()[..end], [0u8; 16], 0);
        }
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
// ---------------------------------------------------------------------------
// P7: the touch UI, on `cyd-ui`. The design is locked in `crates/cyd-ui/src/lib.rs`:
// the header names the conversation and opens a dropdown of rooms, direct chats and
// groups; messages are bubbles in that conversation; the input line is empty until it is
// tapped, with a blinking caret; the keyboard exists only while typing. This file owns no
// pixels — every rect and every hit test comes from `cyd_ui::Layout` and `cyd_ui::tap`.
// ---------------------------------------------------------------------------

/// How many conversations the dropdown offers at once: eight 22 px rows fit under the
/// header without reaching the input line.
const ROOM_ROWS: usize = 8;

/// Conversations with messages that arrived while they were not on screen, counted per
/// conversation so several messages from one room are one mark.
///
/// Static and bounded: a message can arrive on the BLE task at any time, and the UI task
/// reads this to decorate the header and the dropdown. Opening a conversation clears its
/// mark, which is what "seen" means here — there is no separate read state on the wire.
type UnreadRow = Option<(Target, u8)>;
type Unread = ([UnreadRow; ROOM_ROWS], usize);
static UNREAD: NonReentrantMutex<Unread> = NonReentrantMutex::new(([None; ROOM_ROWS], 0));

/// Note that a message landed in `target`, unless that conversation is on screen right
/// now, with nothing over it (#75, #88): a conversation that is selected but covered
/// (dropdown, settings) — or simply stale-selected — still gets its badge, or the message
/// is invisible in both places.
fn unread_note(target: Target) {
    if screen_viewing(target) {
        return; // the message just appeared where the user is looking
    }
    UNREAD.with(|(slots, n)| {
        for slot in slots.iter_mut().take(*n) {
            if let Some((t, count)) = slot
                && *t == target
            {
                *count = count.saturating_add(1);
                return;
            }
        }
        if *n < slots.len() {
            slots[*n] = Some((target, 1));
            *n += 1;
        }
    });
}

/// Is any conversation other than the open one waiting? The header dot answers exactly this.
fn unread_any() -> bool {
    let selected = SELECTED.with(|s| *s);
    UNREAD.with(|(slots, n)| {
        slots
            .iter()
            .take(*n)
            .flatten()
            .any(|(t, count)| *t != selected && *count > 0)
    })
}

/// How many messages wait in this conversation (#29: the dropdown shows the count, not a dot).
fn unread_for(target: Target) -> u8 {
    UNREAD.with(|(slots, n)| {
        slots
            .iter()
            .take(*n)
            .flatten()
            .find(|(t, _)| *t == target)
            .map(|(_, count)| *count)
            .unwrap_or(0)
    })
}

/// Last-activity sequence number per conversation, for sorting the room list newest first.
/// `None` = never active; the counter only has to be monotonic, not wall-clock.
static ACTIVITY: NonReentrantMutex<[Option<(Target, u32)>; 12]> =
    NonReentrantMutex::new([const { None }; 12]);
static ACTIVITY_SEQ: AtomicU32 = AtomicU32::new(0);

/// Stamp `target` as the most recently active conversation.
fn note_activity(target: Target) {
    let seq = ACTIVITY_SEQ.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    ACTIVITY.with(|slots| {
        for slot in slots.iter_mut() {
            if slot.is_some_and(|(t, _)| t == target) {
                *slot = Some((target, seq));
                return;
            }
        }
        // New conversation: take the first free slot, else evict the oldest.
        let slot = match slots.iter_mut().find(|s| s.is_none()) {
            Some(slot) => slot,
            None => {
                let oldest = slots
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, s)| s.map(|(_, q)| q).unwrap_or(0))
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                &mut slots[oldest]
            }
        };
        *slot = Some((target, seq));
    });
}

/// The last-activity stamp of a conversation (0 = never active).
fn activity_of(target: Target) -> u32 {
    ACTIVITY.with(|slots| {
        slots
            .iter()
            .flatten()
            .find(|(t, _)| *t == target)
            .map(|(_, seq)| *seq)
            .unwrap_or(0)
    })
}

/// Opening a conversation is reading it: clear its mark.
fn unread_clear(target: Target) {
    UNREAD.with(|(slots, n)| {
        for slot in slots.iter_mut().take(*n) {
            if slot.is_some_and(|(t, _)| t == target) {
                *slot = None;
                return;
            }
        }
    });
}

/// The conversation list — public, every #channel seen, every peer we know, every group —
/// as (target, label, detail). Drawing and hit-testing both walk this list in this order, so
/// a row that is visible is a row that can be tapped.
fn rooms() -> alloc::vec::Vec<(Target, alloc::string::String, alloc::string::String)> {
    use alloc::string::String;
    let mut out: alloc::vec::Vec<(Target, String, String)> = alloc::vec::Vec::new();
    out.push((
        Target::Public,
        String::from("#PUBLIC"),
        String::from("public"),
    ));
    CHANNELS.with(|c| {
        for (tag, len) in c.0.iter().take(c.1) {
            let mut label = String::from("#");
            label.push_str(&ascii(&tag[..*len]).to_uppercase());
            out.push((Target::Channel(*tag, *len), label, String::from("room")));
        }
    });
    let peers: alloc::vec::Vec<([u8; 8], String)> = node(|n| {
        n.peers()
            .map(|(id, nick)| (id, String::from_utf8_lossy(nick).into_owned()))
            .collect()
    })
    .unwrap_or_default();
    for (id, nick) in peers {
        let label = if nick.is_empty() {
            alloc::format!("@{:02X?}", id)
        } else {
            alloc::format!("@{}", nick)
        };
        let detail = if is_favourite(id) {
            String::from("favourite")
        } else {
            String::from("direct")
        };
        out.push((Target::Dm(id), label, detail));
    }
    // Groups we can read, then groups we only heard of (their id travels in the clear in a `0x25`
    // envelope). A room is named by its invite; without one it is shown by id, and a room we have no
    // key for cannot be sent to at all (`ui_send` refuses) — that difference is the `no key` detail.
    let groups: alloc::vec::Vec<([u8; 16], bool)> = node(|n| {
        n.seen_group_ids()
            .map(|(id, readable)| (*id, readable))
            .collect()
    })
    .unwrap_or_default();
    for (id, readable) in groups {
        let label = match group_name(id) {
            Some(name) if !name.is_empty() => alloc::format!("#{}", name),
            _ => alloc::format!("#{:02X}{:02X}", id[0], id[1]),
        };
        let detail = if readable {
            String::from("group")
        } else {
            String::from("no key")
        };
        out.push((Target::Group(id), label, detail));
    }
    // #120: a peer we pinned or chatted with stays openable after it goes offline — the
    // live table forgets it within 30 s, but the favourite pin and the message log do
    // not. Offline favourites first (pinned order), then the DMs the message log
    // remembers (recents), so opening one shows the restored history and a send parks in
    // the outbox for the peer's return.
    let fav_ids: alloc::vec::Vec<[u8; 8]> = FAVOURITES.with(|f| f.0[..f.1].to_vec());
    for id in fav_ids {
        if !dm_listed(&out, &id) {
            out.push((
                Target::Dm(id),
                peer_display_label(id),
                String::from("offline"),
            ));
        }
    }
    let mut recents: alloc::vec::Vec<([u8; 8], u32)> = alloc::vec::Vec::new();
    UI_LOG.with(|log| {
        for slot in log.lines.iter().flatten() {
            if let Target::Dm(id) = slot.target {
                recents_upsert(&mut recents, id, slot.seq);
            }
        }
    });
    let mut buffer = [0u8; MSGREC_LEN];
    MSG_INDEX.with(|ix| {
        for loc in ix.0[..ix.1].iter() {
            let Some(read) = MSG_LOG.with(|slot| {
                slot.as_mut()
                    .and_then(|log| log.read_at(loc.at, &mut buffer).ok())
            }) else {
                continue;
            };
            let Some((line, _, _)) = msgrec_decode(&buffer[..read.len as usize]) else {
                continue;
            };
            if let Target::Dm(id) = line.target {
                recents_upsert(&mut recents, id, line.seq);
            }
        }
    });
    recents.sort_by_key(|&(_, seq)| core::cmp::Reverse(seq));
    for (id, _) in recents {
        if !dm_listed(&out, &id) {
            out.push((
                Target::Dm(id),
                peer_display_label(id),
                String::from("recent"),
            ));
        }
    }
    out.truncate(ROOM_ROWS);
    // Newest first: #PUBLIC stays pinned on top, everything else sorts by last activity,
    // newest at the top; never-active rooms keep their relative order at the bottom (the sort
    // is stable).
    if out.len() > 1 {
        let mut tail = out.split_off(1);
        tail.sort_by_key(|(t, _, _)| core::cmp::Reverse(activity_of(*t)));
        out.extend(tail);
    }
    out
}

/// The name the header shows: this target's label in the conversation list.
fn room_name(target: Target) -> alloc::string::String {
    for (t, label, _) in rooms() {
        if t == target {
            return label;
        }
    }
    alloc::string::String::from("#PUBLIC")
}

/// The header title: the room name plus `(active/total)` users. Public/channel counts the
/// peer table (active = announced within the mesh timeout); a DM counts the peer itself;
/// a group with a stored roster counts roster members present and fresh. Groups joined by
/// key only have no roster, so they show no count.
/// The header's text, split the way the header draws it: the room name, and the
/// `(active/total)` count as its own piece — the count changes on every status tick while
/// the name does not, and the tick's refresh only redraws the count (#68 follow-up).
fn header_parts(target: Target) -> (alloc::string::String, Option<(usize, usize)>) {
    let name = room_name(target);
    // Monotonic clock: peer last_seen is stamped in uptime, so a wall-clock jump must not
    // make everyone look stale.
    let now = boot_ms();
    // The counter is the discovered-users count in every view (#77): the same
    // active/total from the peer table regardless of which room is open. A DM's
    // hard-coded (active, 1) read like a connections count beside a name that was
    // already the whole title.
    let counts = Some(node(|n| n.peer_counts(now)).unwrap_or((0, 0)));
    (name, counts)
}

/// The compose line as text, for drawing and for measuring the caret.
fn compose_text() -> alloc::string::String {
    let (buf, len) = COMPOSE.with(|c| *c);
    alloc::string::String::from_utf8_lossy(&buf[..len]).into_owned()
}

/// Repaint everything for `layout`, with the dropdown over it when `dropdown`.
///
/// Only called when a band moved: a mode change, a room switch, a new message, the dropdown
/// opening or closing. Typing a key redraws that key and the input line instead.
/// Draw only the conversation band: the tail of this conversation's messages, newest at the
/// bottom. Used both by the full repaint and on its own when a message lands in the chat that is
/// already on screen — repainting the log band alone is what makes a new message *appear* instead
/// of flashing the whole frame (bench, 2026-12-14).
fn ui_draw_log(
    display: &mut cyd_board::display::Display<'_>,
    layout: &cyd_ui::Layout,
) -> (usize, i32) {
    use cyd_ui::Screen;
    Screen::clear_log(display, layout);
    let talks = conversation(layout);
    // The tail that fits, whole messages only: a message whose bubble spans several lines
    // is never cut in half at the top of the log. Drawn top-down, the first bubble a
    // BUBBLE_MARGIN below the band's top edge — the same margin bubbles keep from the
    // screen's side edges (bench request, #68 follow-up). The returned (count, pixel
    // extent) lets the caller append one message later without a full-band repaint.
    let (start, _extent) = visible_tail(&talks, layout);
    let mut y = layout.log.y + cyd_ui::BUBBLE_MARGIN;
    for talk in &talks[start..] {
        let lines: alloc::vec::Vec<&str> = talk
            .lines
            .iter()
            .map(alloc::string::String::as_str)
            .collect();
        Screen::draw_log_message(
            display,
            layout,
            y,
            cyd_ui::LogMessage {
                lines: &lines,
                mine: talk.mine,
                status: talk.status,
                ts: &talk.ts,
                name: &talk.name,
            },
        );
        y += talk.h();
    }
    (talks.len() - start, _extent)
}

/// The conversation's flash ranks: the records older than the RAM ring, deduped by seq
/// (receipt bumps re-append records — same seq, newer state, #79's bench round), walked
/// newest-first and returned in ASCENDING order so a rank maps to chronological
/// position: ranks `0..hist_n` are flash, ranks `hist_n..total` are the RAM ring's
/// matching lines. Returns the rank table, the flash count, and the conversation's total.
fn conversation_ranks() -> ([(u32, u32, u32); MSG_INDEX_SLOTS], usize, usize) {
    let selected = SELECTED.with(|s| *s);
    // The ring's payload seqs, so history records that are already live in the ring are
    // matched exactly — the old header-seq-vs-payload-seq comparison (`loc.seq >=
    // oldest`) skipped repersisted records whose header seq had grown past the ring's
    // oldest line while their line was nowhere in it (history lost), and kept records
    // whose line WAS in the ring when the header/payload seqs drifted apart.
    let mut ram_seqs = [0u32; 12];
    let mut ram_n = 0usize;
    let ram_matching = UI_LOG.with(|log| {
        let mut m = 0usize;
        for slot in log.lines.iter().flatten() {
            if slot.target == selected {
                m += 1;
            }
            if ram_n < ram_seqs.len() {
                ram_seqs[ram_n] = slot.seq;
                ram_n += 1;
            }
        }
        m
    });
    let mut buffer = [0u8; MSGREC_LEN];
    // (payload ts, payload seq, flash offset): the conversation orders by the message's
    // send time, so the history ranks must too — a header-seq order put a receipt-bumped
    // old line after newer ones and a late-arriving (parked, then drained) message stayed
    // at its arrival position instead of where it was written.
    let mut entries = [(0u32, 0u32, 0u32); MSG_INDEX_SLOTS];
    let hist_n = {
        let mut n = 0usize;
        MSG_INDEX.with(|ix| {
            for loc in ix.0[..ix.1].iter().rev() {
                let Some(read) = MSG_LOG.with(|slot| {
                    slot.as_mut()
                        .and_then(|log| log.read_at(loc.at, &mut buffer).ok())
                }) else {
                    continue;
                };
                let Some((line, _, _)) = msgrec_decode(&buffer[..read.len as usize]) else {
                    continue;
                };
                if line.target != selected {
                    continue;
                }
                // Newest record first: the first entry per line seq carries that line's
                // newest receipt state, and every later copy is a repersist bump.
                if ram_seqs[..ram_n].contains(&line.seq)
                    || entries[..n].iter().any(|(_, s, _)| *s == line.seq)
                {
                    continue;
                }
                if n < entries.len() {
                    entries[n] = (line.ts, line.seq, read.at);
                    n += 1;
                }
            }
        });
        // Oldest first for the rank walk, by send time (seq only breaks same-second ties).
        entries[..n].sort_by_key(|&(ts, seq, _)| (ts, seq));
        n
    };
    (entries, hist_n, ram_matching + hist_n)
}

/// The `Talk` at one conversation rank, or `None` when the record is unreadable: ranks
/// below `hist_n` come from the flash log through `entries`, the rest from the RAM ring
/// (built once per paint into `ram_talks`, on the first rank that reaches it — a deep
/// scroll never does, it lives in the flash records). The one fetch for the scrolled
/// window and the first-page measurement, so the two cannot disagree.
fn rank_talk(
    rank: usize,
    hist_n: usize,
    entries: &[(u32, u32, u32); MSG_INDEX_SLOTS],
    buffer: &mut [u8; MSGREC_LEN],
    ram_talks: &mut Option<alloc::vec::Vec<Talk>>,
    layout: &cyd_ui::Layout,
) -> Option<Talk> {
    let selected = SELECTED.with(|s| *s);
    let ours = OUR_PEER.with(|p| *p);
    if rank < hist_n {
        let (_ts, _seq, at) = entries[rank];
        let read =
            MSG_LOG.with(|slot| slot.as_mut().and_then(|log| log.read_at(at, buffer).ok()))?;
        let (line, _, _) = msgrec_decode(&buffer[..read.len as usize])?;
        Some(line_to_talk(&line, layout, selected, ours))
    } else {
        if ram_talks.is_none() {
            *ram_talks = Some(conversation(layout));
        }
        let talk = ram_talks.as_ref()?.get(rank - hist_n)?;
        Some(Talk {
            mine: talk.mine,
            status: talk.status,
            ts: alloc::string::String::clone(&talk.ts),
            lines: talk.lines.clone(),
            name: alloc::string::String::clone(&talk.name),
        })
    }
}

/// The first page's length: how many of the conversation's OLDEST messages fill one
/// band, whole messages only — the same pixel budget and the same rules as the scrolled
/// window (a bubble is never cut in half; the first message is kept even when it alone
/// overflows). The page count derives from THIS measurement, not from the live tail's
/// tail-fit count: the tail's messages can be taller than the oldest ones, which made
/// the old estimate (`total - visible`) overshoot the deepest scroll, and a shorter old
/// message let one scroll step absorb two — the bench's missing 2/4 page (#123).
fn first_page_len(
    entries: &[(u32, u32, u32); MSG_INDEX_SLOTS],
    hist_n: usize,
    total: usize,
    layout: &cyd_ui::Layout,
) -> usize {
    let cap = layout.log.h - cyd_ui::BUBBLE_MARGIN;
    let mut buffer = [0u8; MSGREC_LEN];
    let mut ram_talks: Option<alloc::vec::Vec<Talk>> = None;
    let mut sum = 0i32;
    let mut count = 0usize;
    for rank in 0..total {
        let Some(talk) = rank_talk(rank, hist_n, entries, &mut buffer, &mut ram_talks, layout)
        else {
            continue;
        };
        let h = talk.h();
        if sum + h > cap && count > 0 {
            break;
        }
        sum += h;
        count += 1;
        if sum >= cap {
            break;
        }
    }
    count
}

/// The conversation's deepest scroll: the window anchored at the oldest message —
/// `total` minus the first page's length. The page count derives from it (`pages` is
/// this plus one) and the drag clamps here, so the numbers the badge shows and the
/// scroll's limit come from ONE measurement of the conversation's content. Computed
/// fresh per paint — a pure function of the messages, not a stateful guess: the old cap
/// was *discovered* by scrolling and only grew, which is how it both overshot the oldest
/// message and starved the badge of a honest denominator (#123).
fn scroll_cap_exact(layout: &cyd_ui::Layout) -> usize {
    let (entries, hist_n, total) = conversation_ranks();
    total.saturating_sub(first_page_len(&entries, hist_n, total, layout))
}

/// Draw the page badge when the keyboard is down — on the live tail too, so
/// scrollability shows before the first scroll. The page counts POSITIONS: the live
/// tail is page `pages`, the deepest scroll (the oldest message at the band's top) is
/// page 1, and every step between shows the next number — none skipped (#123). The
/// caller passes the cap from the same paint that drew the band.
fn draw_page_badge(
    display: &mut cyd_board::display::Display<'_>,
    layout: &cyd_ui::Layout,
    scroll: usize,
    scroll_cap: usize,
) {
    // While the keyboard is up the strip belongs to typing — no badge on it.
    if layout.keys.is_some() {
        return;
    }
    let (page, pages) = cyd_ui::scroll_pages(scroll, scroll_cap);
    cyd_ui::draw_scroll_hint(display, layout, page, pages);
}

/// Repaint the log band showing the window that sits `back` messages above the live tail
/// (#79). Ranks the conversation newest-first — the RAM ring's matching lines, then the
/// flash log's older records for this conversation (walked via the RAM index, decoded into
/// a stack buffer) — and draws ONLY the visible window, one bubble at a time. Nothing on
/// the heap grows with the drag depth: the first draft collected `back + 24` heap `Talk`s
/// per step and OOM'd the board at depth four (#117); now the per-step heap is
/// `conversation()`'s RAM vec when the window reaches into the ring, plus one `Talk` at a
/// time. Returns the conversation's exact scroll cap (`total` minus the first page's
/// length, [`scroll_cap_exact`]'s measurement from this paint's own rank table): the
/// caller clamps against it and the badge's page count comes from it (#123).
fn ui_draw_log_scrolled(
    display: &mut cyd_board::display::Display<'_>,
    layout: &cyd_ui::Layout,
    back: usize,
) -> usize {
    use cyd_ui::Screen;
    let (entries, hist_n, total) = conversation_ranks();
    if back == 0 {
        // Live tail: the newest `count` visible; everything above hides.
        let _ = ui_draw_log(display, layout);
        return total.saturating_sub(first_page_len(&entries, hist_n, total, layout));
    }
    // Scrolled: the window is anchored at its BOTTOM — the newest visible message is
    // `back` above the conversation's newest — and older messages fill upward, exactly
    // like every chat's scroll. The first draft anchored at the TOP instead (window =
    // ranks [back..]), which let `back` run to total-1 past the oldest message with blank
    // space and no stop (bench, 2026-12-17: "10 where 4 would be enough").
    Screen::clear_log(display, layout);
    let cap = layout.log.h - cyd_ui::BUBBLE_MARGIN;
    let mut window: alloc::vec::Vec<Talk> = alloc::vec::Vec::new();
    let mut sum = 0i32;
    let mut buffer = [0u8; MSGREC_LEN];
    let mut ram_talks: Option<alloc::vec::Vec<Talk>> = None;
    let bottom = total.saturating_sub(1 + back);
    // Walk upward from `bottom`, collecting the window (heights first: a bubble is placed
    // from the band's top only after the whole window is known).
    let mut r = bottom as isize;
    while r >= 0 && sum < cap {
        let rank = r as usize;
        let Some(talk) = rank_talk(rank, hist_n, &entries, &mut buffer, &mut ram_talks, layout)
        else {
            r -= 1;
            continue;
        };
        let h = talk.h();
        if sum + h > cap && !window.is_empty() {
            // The band is full: the window holds a full page of messages.
            break;
        }
        sum += h;
        window.push(talk);
        r -= 1;
    }
    // Draw the window top-down from the band's top edge.
    let mut y = layout.log.y + cyd_ui::BUBBLE_MARGIN;
    for talk in &window {
        let lines: alloc::vec::Vec<&str> = talk
            .lines
            .iter()
            .map(alloc::string::String::as_str)
            .collect();
        Screen::draw_log_message(
            display,
            layout,
            y,
            cyd_ui::LogMessage {
                lines: &lines,
                mine: talk.mine,
                status: talk.status,
                ts: &talk.ts,
                name: &talk.name,
            },
        );
        y += talk.h();
    }
    // The deepest scroll is the window anchored at the OLDEST message — the first page's
    // measurement, not this window's: `total - back - window.len()` moved with the
    // window's content (taller tail messages made the live tail underestimate the depth;
    // a shorter old message let one step absorb two, skipping a page — the bench's
    // missing 2/4, #123). Measured from this paint's own rank table, it is the same
    // number every paint of this conversation returns.
    total.saturating_sub(first_page_len(&entries, hist_n, total, layout))
}

/// Which of `talks` are visible in the band, and how many pixels they occupy: the newest
/// whole messages that fit between the band's top and bottom edges, oldest first. The
/// pixel extent is what lets a caller append one message later at exactly `log.y +
/// extent` — the one-message append repaint.
fn visible_tail(talks: &[Talk], layout: &cyd_ui::Layout) -> (usize, i32) {
    let mut count = 0usize;
    let mut extent = 0i32;
    // The band's BUBBLE_MARGIN at the top is not stack space (it is the first bubble's
    // margin from the header), so the stack fits into what is left.
    let cap = layout.log.h - cyd_ui::BUBBLE_MARGIN;
    for talk in talks.iter().rev() {
        extent += talk.h();
        if extent > cap {
            break;
        }
        count += 1;
    }
    // Undo the overhang the loop added before it noticed the band was full.
    if count < talks.len() {
        extent -= talks[talks.len() - 1 - count].h();
    }
    (talks.len() - count, extent)
}

fn ui_draw(
    display: &mut cyd_board::display::Display<'_>,
    layout: &cyd_ui::Layout,
    dropdown: bool,
    settings: bool,
    scroll: usize,
    scroll_cap: &mut usize,
) -> (usize, i32) {
    use cyd_ui::Screen;

    let mut shown = (0usize, 0i32);
    Screen::clear(display);
    if settings {
        // The settings screen owns the header and the log band; the compose strip stays
        // visible underneath because editing the nickname happens there, with the keyboard.
        let nick = node(|n| alloc::string::ToString::to_string(n.nickname())).unwrap_or_default();
        Screen::draw_settings(
            display,
            layout,
            &nick,
            STEALTH.load(Ordering::Relaxed),
            out_ttl(),
        );
    } else {
        let selected = SELECTED.with(|s| *s);
        let (name, count) = header_parts(selected);
        // The name, the (active/total) count and, in the marker slot, whether anything
        // else is waiting.
        Screen::draw_header(display, layout, &name, count, unread_any());
        HEADER_COUNT.with(|h| *h = count);

        if scroll == 0 {
            shown = ui_draw_log(display, layout);
            // The live tail measures the conversation's full depth from the first page:
            // that IS the cap, and the badge's denominator.
            *scroll_cap = scroll_cap_exact(layout);
        } else {
            // Scrolled: the window repaint never leaves an appendable tail state behind.
            *scroll_cap = ui_draw_log_scrolled(display, layout, scroll);
            shown = (0, 0);
        }
    }

    let compose = compose_text();
    Screen::draw_compose(display, layout, &compose, true);
    Screen::draw_keyboard(display, layout);
    // The page badge rides ON the compose strip's right side, so it goes on after the
    // strip's own paint — on the live tail too when history hides above it (#79), never
    // under the settings screen.
    if !settings {
        draw_page_badge(display, layout, scroll, *scroll_cap);
    }

    if dropdown {
        ui_draw_dropdown(display, layout);
    }
    shown
}

/// Draw the conversation dropdown over whatever is on screen. Never paints the whole screen:
/// the panel is opaque, so only its own rect has to be written. Records the geometry drawn
/// (capped to this layout's capacity) so the restore and the hit test later agree with it
/// by construction (#73).
fn ui_draw_dropdown(display: &mut cyd_board::display::Display<'_>, layout: &cyd_ui::Layout) {
    use cyd_ui::{Item, Screen};
    if USERS_OPEN.load(Ordering::Relaxed) {
        ui_draw_users_panel(display, layout);
        return;
    }
    let selected = SELECTED.with(|s| *s);
    let list = rooms();
    let mut items: alloc::vec::Vec<Item> = list
        .iter()
        .map(|(target, label, detail)| {
            Item::new(label.as_str(), detail.as_str()).with_unread(unread_for(*target))
        })
        .collect();
    // The two rows that are never a conversation (#74): USERS (the discovery surface — who
    // is on the mesh, second to last) and SETTINGS (the way into the settings screen, #21).
    items.push(Item::new("USERS", "users"));
    items.push(Item::new("SETTINGS", "ui"));
    // Only what fits above the input line in this layout (#73): the restore and the hit
    // test derive their geometry from the same recorded count, so the three cannot
    // disagree.
    let drawn = cyd_ui::dropdown_draw_items(items.len(), layout);
    let band = cyd_ui::dropdown_covered_band(items.len(), layout);
    // A redraw with fewer rows than the last draw left (the room list shrank while the
    // dropdown sat open) would leave the dropped rows behind as stale pixels: clear the
    // strip they covered. The recorded band keeps the larger extent, so closing still
    // repaints the messages that belong there.
    let prev_end = DRAWN_DROPDOWN.with(|d| d.as_ref().map_or(0, |prev| prev.band.end));
    if prev_end > band.end {
        Screen::fill_rect(
            display,
            cyd_ui::R::new(0, band.end, cyd_ui::PANEL_W, prev_end - band.end),
            cyd_ui::BG,
        );
    }
    items.truncate(drawn);
    let open = list
        .iter()
        .position(|(t, _, _)| *t == selected)
        .unwrap_or(0) as i32;
    Screen::draw_dropdown(display, &items, open);
    DRAWN_DROPDOWN.with(|d| {
        *d = Some(DrawnDropdown {
            items: drawn,
            band: band.start..band.end.max(prev_end),
            users: false,
        });
    });
}

/// The USERS panel (#74): the board's discovered peers as tappable DM starts. Row 0 is the
/// way back to the rooms dropdown (level 1); every other row selects `Target::Dm(peer)` —
/// the same target type the send path already takes, so a conversation opens even when it
/// has never had a message (the send parks in the outbox until the session comes up).
fn ui_draw_users_panel(display: &mut cyd_board::display::Display<'_>, layout: &cyd_ui::Layout) {
    use cyd_ui::{Item, Screen};
    let mono = boot_ms();
    let mut users: alloc::vec::Vec<([u8; 8], alloc::string::String, bool)> = node(|n| {
        // Sorted inside the node borrow: `order_users` runs on the borrowed `User`s before
        // they are copied out (#74's pure ordering logic, host-tested in bitchat-node).
        let mut collected: alloc::vec::Vec<bitchat_node::User> = n.users(mono).collect();
        bitchat_node::order_users(&mut collected);
        collected
            .into_iter()
            .map(|u| {
                (
                    u.id,
                    alloc::string::String::from_utf8_lossy(u.nickname).into_owned(),
                    u.online,
                )
            })
            .collect()
    })
    .unwrap_or_default();
    let mut items: alloc::vec::Vec<Item> = alloc::vec::Vec::new();
    items.push(Item::new("< USERS", "back"));
    // The labels outlive the `Item`s (which borrow their text): build the rows first, then
    // view them — a `label` built in the loop body would drop before the draw reads it.
    let mut rows: alloc::vec::Vec<(alloc::string::String, &'static str)> = alloc::vec::Vec::new();
    for (id, nick, online) in &users {
        let label = if nick.is_empty() {
            alloc::format!("@{:02X?}", id)
        } else {
            alloc::format!("@{}", nick)
        };
        let detail = if is_favourite(*id) {
            "favourite"
        } else if *online {
            "online"
        } else {
            "seen"
        };
        rows.push((label, detail));
    }
    for (label, detail) in &rows {
        items.push(Item::new(label.as_str(), detail));
    }
    // The users list reuses the rooms panel's geometry, cap and stale-row clear (#73): one
    // authoritative computation per draw, recorded for the hit test.
    let drawn = cyd_ui::dropdown_draw_items(items.len(), layout);
    let band = cyd_ui::dropdown_covered_band(items.len(), layout);
    let prev_end = DRAWN_DROPDOWN.with(|d| d.as_ref().map_or(0, |prev| prev.band.end));
    if prev_end > band.end {
        Screen::fill_rect(
            display,
            cyd_ui::R::new(0, band.end, cyd_ui::PANEL_W, prev_end - band.end),
            cyd_ui::BG,
        );
    }
    items.truncate(drawn);
    users.truncate(drawn.saturating_sub(1));
    Screen::draw_dropdown(display, &items, -1);
    DRAWN_DROPDOWN.with(|d| {
        *d = Some(DrawnDropdown {
            items: drawn,
            band: band.start..band.end.max(prev_end),
            users: true,
        });
    });
    // `users` is drained to the drawn rows so the tap handler's indexing matches exactly
    // what is on the glass — a row the panel never painted cannot be selected.
    USERS_DRAWN.with(|d| *d = Some(alloc::boxed::Box::new(users)));
}

/// The users rows actually on the glass (#74): (peer id, nickname, online) truncated to the
/// drawn count. The tap handler indexes THIS, never the live table — a peer that arrives or
/// expires between draw and tap would otherwise shift the rows under the user's finger
/// (the same phantom-row bug #73 fixed for the rooms panel).
type DrawnUsers = alloc::vec::Vec<([u8; 8], alloc::string::String, bool)>;

static USERS_DRAWN: NonReentrantMutex<Option<alloc::boxed::Box<DrawnUsers>>> =
    NonReentrantMutex::new(None);

/// One rendered message: whose it is, its receipt state, its `HH:MM` stamp (empty = none),
/// and its text pre-wrapped into the lines the bubble will show. One message = one bubble
/// over as many rows as its lines need — the old row-per-line rendering drew a multi-line
/// message as a stack of separate bubbles (bench, #68 follow-up).
struct Talk {
    mine: bool,
    status: u8,
    ts: alloc::string::String,
    lines: alloc::vec::Vec<alloc::string::String>,
    /// The sender's display name for the name row above the bubble (#159): resolved once
    /// per line at build time (peer-name cache → live table → short id form), empty for
    /// DMs — the conversation header already names that peer. Set here rather than at
    /// draw time so every painter (full tail, scrolled window, one-row append) shows the
    /// same attribution from the same build, and so heights are a pure function of one
    /// line — no adjacency, no window-boundary cases.
    name: alloc::string::String,
}

impl Talk {
    /// Height the message occupies in the log's flow: the bubble plus the air below it,
    /// plus the name row when the message carries one (#159).
    fn h(&self) -> i32 {
        cyd_ui::message_height(self.lines.len(), !self.name.is_empty()) + cyd_ui::BUBBLE_GAP
    }
}

/// The selected conversation's messages, oldest first, with "was it us" beside each.
///
/// One builder for the three places that draw them (full paint, dropdown restore) so a
/// partial repaint cannot disagree with the frame it lands in.
/// Build one conversation row from one log line — the shared body of [`conversation`]
/// (the RAM ring) and the scrollback's flash reads (#79), so a scrolled repaint cannot
/// disagree with the live one.
fn line_to_talk(slot: &UiLine, layout: &cyd_ui::Layout, selected: Target, ours: [u8; 8]) -> Talk {
    // The peer our own DMs were sent to: the receipt ring is keyed by the *remote* peer
    // (`note_sent`/`note_receipt`), while the echo line's `slot.peer` is our own id —
    // that is what `mine` is computed from. Looking the status up by `slot.peer` therefore
    // never matched and no ✓ ever rendered (#90).
    let remote = match selected {
        Target::Dm(id) => Some(id),
        _ => None,
    };
    let raw = alloc::string::String::from_utf8_lossy(&slot.text[..slot.len]).into_owned();
    // #62: public bubbles carry the sender's name; the HH:MM stamp moved out of the
    // bubble to the opposite screen edge (#68 follow-up). #159 replaces the in-text
    // `@name` prefix with a name row above the bubble in every multi-party conversation
    // (public, channel, group): the name is resolved once here, the stamp moves onto
    // that row, and the bubble wraps at the full width.
    let mine = slot.peer == ours;
    let multi = !matches!(selected, Target::Dm(_));
    let name = if multi {
        peer_display_name(slot.peer)
    } else {
        alloc::string::String::new()
    };
    let text = raw;
    let ts = if slot.ts > 0 {
        let secs = slot.ts as u64;
        alloc::format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
    } else {
        alloc::string::String::new()
    };
    let status = match (mine, remote) {
        (true, Some(peer)) if slot.id != 0 => status_of(peer, &slot.id),
        _ => 0,
    };
    // Word-wrap: a long message takes several rows inside ONE bubble (#30, #68
    // follow-up). A message with a stamp wraps inside the stamp's narrower budget
    // on every line, so no bubble can reach across and overlap the stamp. A
    // message of ours that carries a receipt mark reserves the checkmark's room
    // too: the mark sits beside the stamp at the screen edge (#96), so the
    // stamp+check block and the right-aligned bubble can never overlap. A named
    // message (#159) carries neither stamp nor mark beside its bubble — both live
    // on the name row — so it wraps at the full width.
    let named = !name.is_empty();
    let mark_w = if mine && status > 0 && !named {
        cyd_ui::RECEIPT_CHECK_W + cyd_ui::RECEIPT_MARK_GAP
    } else {
        0
    };
    let limit = (layout.wrap_limit(!ts.is_empty() && !named) - mark_w).max(20);
    let lines = cyd_ui::wrap_text(&text, limit)
        .into_iter()
        .map(alloc::borrow::ToOwned::to_owned)
        .collect();
    Talk {
        mine,
        status,
        ts,
        lines,
        name,
    }
}

fn conversation(layout: &cyd_ui::Layout) -> alloc::vec::Vec<Talk> {
    let selected = SELECTED.with(|s| *s);
    // Captured at boot (`OUR_PEER`): taking the node mutex here is fine on the UI task,
    // but the scrollback reads the same id from flash records and must agree with it.
    let ours = OUR_PEER.with(|p| *p);
    UI_LOG.with(|log| {
        let mut v = alloc::vec::Vec::new();
        // Insertion order, not slot order: `next` is where the next write lands, so the oldest
        // entry is at `next`. Slot order scrambles the conversation once the ring wraps
        // (12 lines), newest message first.
        let n = log.lines.len();
        // Arrival order (seq), not ring order: a stashed frame replayed late must still sort
        // where it was first received (#3).
        let mut matching: alloc::vec::Vec<&UiLine> = (0..n)
            .filter_map(|i| log.lines[(log.next + i) % n].as_ref())
            .filter(|slot| slot.target == selected)
            .collect();
        // Send order (the message's own timestamp), not arrival order: a DM that sat
        // parked through a session gap and drained late must sort where it was WRITTEN,
        // not where it finally arrived (bench 2026-12-17: "yolo" above "what" although it
        // was sent before it). The seq only breaks same-second ties.
        matching.sort_by_key(|slot| (slot.ts, slot.seq));
        for slot in matching {
            v.push(line_to_talk(slot, layout, selected, ours));
        }
        v
    })
}

/// Handle one tap. Returns true when a band moved and the whole screen must be repainted; a
/// keypress repaints only its own key and the input line, and does that here.
/// The touch UI's mode flags, bundled because `ui_tap` already had seven arguments.
struct UiMode {
    dropdown: bool,
    typing: bool,
    settings: bool,
    editing_nick: bool,
}

/// What [`ui_tap`] did that the repaint loop has to react to. The loop used to key
/// everything off a bool plus a typing-change check, which forced SEND through the
/// full-screen repaint — the flash on every send.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TapOutcome {
    /// Nothing moved (or the tap repainted its own pixels already).
    None,
    /// A band moved: repaint the whole frame.
    Full,
    /// SEND closed the keyboard: the log band grew over the keys and the compose strip
    /// moved down, but the header did not move — repaint exactly those two, never the
    /// whole frame.
    KeyboardClosed,
    /// The dropdown closed over the log band without a selection: repaint the whole band
    /// plus the compose strip (#122). The old per-row repair left every pixel the panel
    /// touched that no message slot covered — its frame row in the header's edge, its
    /// bottom padding, the gap under a short conversation — as stale pixels, and the
    /// full band repaint costs the same as any band paint anyway.
    DropdownClosed,
    /// A different conversation was selected: repaint the header's INSIDE and the log
    /// band — nothing else (#121). The full-frame repaint flashed every pixel of the
    /// panel three to four times in one frame (BG clear, green frame fill, blue inset,
    /// text); the compose text is one global buffer and identical across conversations,
    /// and the keyboard never moved. Only the header's inside (name, count, mark), the
    /// band (which also erases the panel's rows) and the page badge change.
    Selected,
}

fn ui_tap(
    display: &mut cyd_board::display::Display<'_>,
    layout: &cyd_ui::Layout,
    mode: &mut UiMode,
    x: i32,
    y: i32,
) -> TapOutcome {
    use cyd_ui::{Key, Screen, Setting, Tap, dropdown_hit, settings_hit, tap};
    let UiMode {
        dropdown,
        typing,
        settings,
        editing_nick,
    } = mode;

    // The settings screen owns the panel: the header is the way back, the rows are the
    // settings, anything else does nothing.
    if *settings {
        if layout.header.contains(x, y) {
            *settings = false;
            *editing_nick = false;
            SETTINGS_OPEN.store(false, Ordering::Relaxed);
            p5!("ui: settings closed");
            return TapOutcome::Full;
        }
        match settings_hit(x, y) {
            Some(Setting::Nick) => {
                // Edit the nickname in the compose strip with the keyboard, like a message;
                // SEND applies it (see the Key::Send arm below).
                let nick =
                    node(|n| alloc::string::ToString::to_string(n.nickname())).unwrap_or_default();
                COMPOSE.with(|c| {
                    let bytes = nick.as_bytes();
                    let n = bytes.len().min(c.0.len());
                    c.0[..n].copy_from_slice(&bytes[..n]);
                    c.1 = n;
                });
                *settings = false;
                *editing_nick = true;
                *typing = true;
                SETTINGS_OPEN.store(false, Ordering::Relaxed);
                p5!("ui: editing nickname");
                return TapOutcome::Full;
            }
            Some(Setting::Stealth) => {
                let now = !STEALTH.load(Ordering::Relaxed);
                STEALTH.store(now, Ordering::Relaxed);
                p5!(
                    "ui: stealth {}",
                    if now {
                        "on — announces suppressed"
                    } else {
                        "off"
                    }
                );
                return TapOutcome::Full;
            }
            Some(Setting::TtlDown) | Some(Setting::TtlUp) => {
                let down = matches!(settings_hit(x, y), Some(Setting::TtlDown));
                let cur = out_ttl();
                let next = if down {
                    if cur <= 1 { 7 } else { cur - 1 }
                } else if cur >= 7 {
                    1
                } else {
                    cur + 1
                };
                OUT_TTL.store(next, Ordering::Relaxed);
                p5!("ui: outbound ttl {}", next);
                return TapOutcome::Full;
            }
            None => return TapOutcome::None,
        }
    }

    // With the dropdown open the whole screen belongs to it: a row switches conversation,
    // the last row opens settings, anything else closes it, and nothing leaks through to
    // the keys underneath.
    if *dropdown {
        // Which panel is on the glass decides the row semantics (#74): the USERS list
        // (BACK + users) or the rooms list (rooms + USERS + SETTINGS). The drawn record is
        // the authority, not the live flag (#73).
        if DRAWN_DROPDOWN.with(|d| d.as_ref().is_some_and(|drawn| drawn.users)) {
            let rows = DRAWN_DROPDOWN
                .with(|d| d.as_ref().map(|drawn| drawn.items))
                .unwrap_or(1);
            if let Some(i) = dropdown_hit(rows, x, y) {
                if i == 0 {
                    // BACK: level 1 comes back — the rooms dropdown is redrawn over the
                    // users panel's pixels, its own restore path (#74).
                    USERS_OPEN.store(false, Ordering::Relaxed);
                    ui_draw_dropdown(display, layout);
                    return TapOutcome::None;
                }
                // A user row: the peer list actually drawn is what is indexed — a peer
                // that arrived or expired between draw and tap must not shift the rows
                // under the finger (the phantom-row lesson, #73).
                let picked = USERS_DRAWN
                    .with(|d| d.as_ref().and_then(|users| users.get(i - 1).map(|u| u.0)));
                if let Some(peer) = picked {
                    let target = Target::Dm(peer);
                    SELECTED.with(|s| *s = target);
                    unread_clear(target);
                    send_read_receipts_for(peer);
                    *dropdown = false;
                    DROPDOWN_OPEN.store(false, Ordering::Relaxed);
                    USERS_OPEN.store(false, Ordering::Relaxed);
                    DRAWN_DROPDOWN.with(|d| *d = None);
                    p5!("ui: user selected: dm to {:02x?}", peer);
                    return TapOutcome::Selected;
                }
            }
            // No row (the header, the frame's edge): back to the rooms panel — the users
            // list is a level over it, not a screen (#74).
            USERS_OPEN.store(false, Ordering::Relaxed);
            ui_draw_dropdown(display, layout);
            return TapOutcome::None;
        }
        let list = rooms();
        // Hit test against the rows actually drawn (#73), not the current room list: a
        // row the panel never painted must close it, not select a phantom conversation.
        // When the list outgrew the panel the fixed rows were cut off and are unreachable
        // — `i >= list.len()` cannot occur because `i < drawn <= list.len() + 2`.
        let rows = DRAWN_DROPDOWN
            .with(|d| d.as_ref().map(|drawn| drawn.items))
            .unwrap_or(list.len() + 2);
        let before = SELECTED.with(|s| *s);
        if let Some(i) = dropdown_hit(rows, x, y) {
            if i == list.len() {
                // USERS (#74): the discovery surface opens as a level over this panel.
                USERS_OPEN.store(true, Ordering::Relaxed);
                ui_draw_users_panel(display, layout);
                p5!("ui: users opened");
                return TapOutcome::None;
            }
            if i == list.len() + 1 {
                *settings = true;
                SETTINGS_OPEN.store(true, Ordering::Relaxed);
                p5!("ui: settings opened");
            } else {
                let target = list[i].0;
                SELECTED.with(|s| *s = target);
                unread_clear(target);
                if let Target::Dm(peer) = target {
                    send_read_receipts_for(peer);
                }
                p5!("ui: conversation selected: {:?}", target);
            }
        }
        let changed = SELECTED.with(|s| *s) != before || *settings;
        if changed {
            *dropdown = false;
            DROPDOWN_OPEN.store(false, Ordering::Relaxed);
            USERS_OPEN.store(false, Ordering::Relaxed);
            DRAWN_DROPDOWN.with(|d| *d = None);
            if *settings {
                // A mode change: every band says something new, the settings screen owns
                // the panel — the full frame is the honest repaint here.
                return TapOutcome::Full;
            }
            // A different conversation: the header's inside and the log band are all
            // that changed (#121) — the full-frame repaint flashed the whole panel.
            return TapOutcome::Selected;
        }
        // Same conversation (or no row at all): the panel comes down and the band it
        // covered is repainted in full by the caller (#122) — the per-row repair left
        // every pixel the panel touched that no message slot owned as stale pixels.
        *dropdown = false;
        DROPDOWN_OPEN.store(false, Ordering::Relaxed);
        USERS_OPEN.store(false, Ordering::Relaxed);
        DRAWN_DROPDOWN.with(|d| *d = None);
        return TapOutcome::DropdownClosed;
    }

    match tap(layout, x, y) {
        Tap::Header => {
            // Opening the keyboard's dropdown would cover the keys, so the list always opens
            // with the keyboard down; the layout change is handled by the caller.
            *dropdown = true;
            DROPDOWN_OPEN.store(true, Ordering::Relaxed);
            // A fresh open is the rooms list, even if the users panel was what a previous
            // open had up when it closed mid-level (#74).
            USERS_OPEN.store(false, Ordering::Relaxed);
            *typing = false;
            let t = Instant::now();
            ui_draw_dropdown(display, layout);
            p5!("ui: dropdown opened in {} ms", t.elapsed().as_millis());
            // No frame repaint from this either: the panel is opaque, and dropping the
            // keyboard is the caller's business (it compares `typing`).
            TapOutcome::None
        }
        Tap::Compose => {
            if *typing {
                TapOutcome::None
            } else {
                *typing = true;
                TapOutcome::Full
            }
        }
        Tap::Dismiss => {
            if *typing {
                *typing = false;
                TapOutcome::Full
            } else {
                TapOutcome::None
            }
        }
        Tap::Key(Key::Send) => {
            if *editing_nick {
                ui_apply_nick(editing_nick);
                TapOutcome::None
            } else if ui_send() {
                // Something was sent: the echo is already in the log (every send path
                // pushes it), so closing the keyboard needs only the log band — which now
                // covers where the keys were — and the compose strip at its new position.
                // The header never moves, and a full-screen clear here is the flash the
                // bench complained about (#68 follow-up).
                *typing = false;
                TapOutcome::KeyboardClosed
            } else {
                // Empty compose: nothing to send, keep the keys up.
                TapOutcome::None
            }
        }
        Tap::Key(key) => {
            Screen::draw_key(display, layout, key, true);
            if key == Key::Bksp {
                // The backspace button in the compose strip: drop the last character.
                // Keyboard input is ASCII-only, so one byte is one character.
                COMPOSE.with(|comp| {
                    if comp.1 > 0 {
                        comp.1 -= 1;
                    }
                });
            } else if let Some(c) = key.ch()
                && c.is_ascii()
            {
                COMPOSE.with(|comp| {
                    if comp.1 < comp.0.len() {
                        comp.0[comp.1] = c as u8;
                        comp.1 += 1;
                    }
                });
            }
            let compose = compose_text();
            Screen::draw_compose(display, layout, &compose, true);
            Screen::draw_key(display, layout, key, false);
            TapOutcome::None
        }
    }
}

/// SEND while the nickname is being edited (settings screen, #21): apply it to the
/// identity and ask for a fresh announce, so peers see the new name on the next one.
fn ui_apply_nick(editing_nick: &mut bool) {
    let text = compose_text();
    COMPOSE.with(|c| c.1 = 0);
    *editing_nick = false;
    if text.is_empty() {
        return;
    }
    let applied = node(|n| {
        n.set_nickname(&text);
        alloc::string::ToString::to_string(n.nickname())
    })
    .unwrap_or_default();
    // Persist the new nickname on the next status tick, so a reboot keeps it (#22).
    NICKNAME_DIRTY.store(true, Ordering::SeqCst);
    ANNOUNCE_AFTER_SYNC.with(|f| *f = true);
    p5!("ui: nickname set to {:?} — re-announcing", applied);
}

/// SEND: send the compose line to the selected conversation, and show it in the log.
fn ui_send() -> bool {
    let text = compose_text();
    if text.is_empty() {
        return false;
    }
    COMPOSE.with(|c| c.1 = 0);
    let target = SELECTED.with(|s| *s);

    // No local echo here: every send path below (console_dm_to/console_pub/console_gdm) already
    // echoes through console_echo -> ui_push, exactly like a console `dm` does. Pushing here as
    // well showed a UI-sent message twice on the sender's own screen (bench, 2026-12-14: "OP"
    // drawn twice on c2).
    match target {
        Target::Public => {
            p5!("ui: posting digest of: {}", text);
            console_pub(&text);
        }
        Target::Channel(tag, clen) => {
            let mut room = alloc::string::String::from("#");
            room.push_str(ascii(&tag[..clen]));
            room.push(' ');
            room.push_str(&text);
            p5!("ui: posting digest of: {} to {}", text, room);
            console_pub(&room);
        }
        Target::Dm(peer) => {
            p5!("ui: sending DM to {:02x?}: {}", peer, text);
            console_dm_to(peer, &text);
        }
        Target::Group(id) => {
            p5!("ui: sending group message to {:02x?}: {}", id, text);
            let mut hex = [0u8; 32];
            for (i, b) in id.iter().enumerate() {
                let h = b"0123456789abcdef";
                hex[2 * i] = h[(b >> 4) as usize];
                hex[2 * i + 1] = h[(b & 0xf) as usize];
            }
            let id_text = ascii(&hex);
            let mut cmd = alloc::string::String::from("gdm ");
            cmd.push_str(id_text);
            cmd.push(' ');
            cmd.push_str(&text);
            console_gdm(&cmd[4..]);
        }
    }
    true
}

/// The P7 loop: draw, poll the touchscreen, redraw only what changed.
/// Finger travel that scrolls one message in the drag gesture (#79) — about one talk's
/// height on this layout, so a step visibly moves the window.
const SCROLL_PX: i32 = 24;

async fn ui_loop(
    mut display: cyd_board::display::Display<'static>,
    mut touch: cyd_board::xpt2046::Touch<'static>,
) {
    use cyd_board::touch::Calibration;
    // Touch calibration. The anchors are the inset targets p2 draws (panel 24/216 x 24/296),
    // and the raw ranges come from `BITCHAT_CAL="x_min,x_max,y_min,y_max"` — the numbers p2
    // prints on that board — defaulting to the green board's measured values (bringup-log §2).
    // Extended to the panel edges: the panel has no dead zone.
    let [x_min, x_max, y_min, y_max] = panel_calibration();
    let cal = Calibration {
        x_min,
        x_max,
        y_min,
        y_max,
        x_at_min: 216,
        x_at_max: 24,
        y_at_min: 24,
        y_at_max: 296,
        swap: false,
        invert_x: true,
        invert_y: false,
    }
    .extend_to_edges(240, 320);

    let mut mode = UiMode {
        dropdown: false,
        typing: false,
        settings: false,
        editing_nick: false,
    };
    let mut layout = cyd_ui::Layout::chat();
    // The splash (#160): the identity animation plays while the radio comes up in the
    // other task — every frame is one region repaint (cyd_ui::splash_rect), a tap ends
    // it early, and the loop below starts with `dirty` set, so the first chat frame
    // repaints the whole panel over it. `BITCHAT_SPLASH=0` skips it for fast bench
    // boots; the dwell is the owner's choice: 25 frames × 200 ms = 5 s.
    if SPLASH {
        // One-shot paints first: the version strip, then the static mark. The frames
        // own only the arcs' box, so the logo cannot flicker while it pulses.
        cyd_ui::draw_splash_version(&mut display, SPLASH_VERSION);
        cyd_ui::draw_splash_mark(&mut display, &layout);
        for frame in 0..cyd_ui::SPLASH_FRAMES {
            cyd_ui::draw_splash_frame(&mut display, &layout, frame);
            if touch.pressed() {
                break;
            }
            Timer::after(Duration::from_millis(cyd_ui::SPLASH_FRAME_MS)).await;
        }
    }
    let mut dirty = true;
    let mut was_pressed = false;
    let mut caret_on = true;
    let mut last_blink = Instant::now();
    let mut seen_generation = ui_generation();
    // How much of the selected conversation is currently painted: the message count and
    // the pixel extent the drawn stack occupies, so an appended message can repaint its
    // own slot instead of the whole log band (bench, 2026-12-14: clear+redraw of ~84% of
    // the panel read as a whole-screen flash). Reset whenever the frame is redrawn in full.
    let mut shown = (0usize, 0i32);
    // Scrollback (#79): how many messages the window sits above the live tail (0 = live),
    // and the conversation's deepest scroll as the last paint measured it from the first
    // page's heights (0 until then — the loop handles `dirty` before it reads the panel,
    // so the first full frame always measures before any drag can start). It was
    // usize::MAX once, a "no cap yet" sentinel that every update only raised — no
    // measurement could ever replace it, and the badge's `cap + 1` wrapped it to zero
    // pages, so the badge vanished on the first drag step and never came back (#123).
    // The cap is now re-measured per paint (`scroll_cap_exact`), not accumulated.
    let mut scroll = 0usize;
    let mut scroll_cap = 0usize;
    let mut last_selected = SELECTED.with(|s| *s);
    loop {
        // A conversation switch snaps back to the live tail: the scroll belongs to the
        // conversation that was open, not to the one just opened.
        let selected = SELECTED.with(|s| *s);
        if selected != last_selected {
            last_selected = selected;
            scroll = 0;
            scroll_cap = 0;
        }
        // Anything the other tasks changed for the screen (a delivered message, an unread mark, a
        // group invite naming a room) bumps [`UI_GEN`]. Without this the chat only repainted on a
        // tap or a send, so a message that arrived while its conversation was open sat unseen on
        // the wire until the user touched the screen (2026-12-14).
        let generation = ui_generation();
        if generation != seen_generation {
            seen_generation = generation;
            if mode.settings {
                // The settings screen owns the log band; redraw the frame, don't row-paint
                // a message bubble over the NICK/STEALTH/TTL rows.
                dirty = true;
            } else if UI_FULL.swap(false, Ordering::SeqCst) {
                // A message landed in the conversation on screen. If it simply appended (the
                // log did not scroll and the previous append left the log one message
                // shorter), only the new message's rows changed — draw that message alone.
                // A scroll, or a conversation switch, still repaints the whole log band. The
                // compose strip goes with it — a send clears the line, and the cleared line
                // has to be drawn, not just emptied in memory.
                let talks = conversation(&layout);
                // The fast path fires only when exactly ONE message was added to what is
                // already painted, and the new message's slot still fits the band. Anything
                // else (a scroll, a conversation switch) repaints the whole tail.
                let (count, extent) = shown;
                let last = talks.last();
                let appends = talks.len() == count + 1;
                if scroll > 0 {
                    // Scrolled back: the window is anchored to the tail, so the new message
                    // pushes it — repaint the scrolled window, no append fast path.
                    let cap = ui_draw_log_scrolled(&mut display, &layout, scroll);
                    scroll_cap = cap;
                    scroll = scroll.min(scroll_cap);
                    shown = (0, 0);
                    if !mode.typing {
                        let (page, pages) = cyd_ui::scroll_pages(scroll, scroll_cap);
                        cyd_ui::draw_scroll_hint(&mut display, &layout, page, pages);
                    }
                    p5!("ui: scrolled repaint (new message in the open chat)");
                } else if let (true, Some(talk)) = (appends, last) {
                    let (top, ext) = (
                        layout.log.y + cyd_ui::BUBBLE_MARGIN + extent,
                        cyd_ui::BUBBLE_MARGIN + extent + talk.h(),
                    );
                    if ext <= layout.log.h {
                        let lines: alloc::vec::Vec<&str> = talk
                            .lines
                            .iter()
                            .map(alloc::string::String::as_str)
                            .collect();
                        cyd_ui::Screen::draw_log_message(
                            &mut display,
                            &layout,
                            top,
                            cyd_ui::LogMessage {
                                lines: &lines,
                                mine: talk.mine,
                                status: talk.status,
                                ts: &talk.ts,
                                name: &talk.name,
                            },
                        );
                        shown = (count + 1, ext);
                        p5!("ui: one-message append repaint (new message in the open chat)");
                    } else {
                        shown = ui_draw_log(&mut display, &layout);
                        p5!("ui: log-only repaint (new message in the open chat)");
                    }
                } else {
                    shown = ui_draw_log(&mut display, &layout);
                    p5!("ui: log-only repaint (new message in the open chat)");
                }
                let compose = compose_text();
                cyd_ui::Screen::draw_compose(&mut display, &layout, &compose, true);
                if scroll == 0 {
                    // The live tail was (re)painted: re-measure the depth from the first
                    // page — a new message grew the conversation, the cap grows with it.
                    scroll_cap = scroll_cap_exact(&layout);
                }
                draw_page_badge(&mut display, &layout, scroll, scroll_cap);
            } else {
                // Only the count and the mark moved (a status tick, a message in another
                // conversation, a new group): refresh those two in place — wiping and
                // repainting the whole band made the header flicker on every tick. The
                // dropdown, which carries the per-room counts, still goes with it.
                let selected = SELECTED.with(|s| *s);
                let (name, count) = header_parts(selected);
                let prev = HEADER_COUNT.with(|h| *h);
                cyd_ui::Screen::draw_header_status(
                    &mut display,
                    &layout,
                    &name,
                    count,
                    prev,
                    unread_any(),
                );
                HEADER_COUNT.with(|h| *h = count);
                if mode.dropdown {
                    ui_draw_dropdown(&mut display, &layout);
                }
                p5!(
                    "ui: mark-only repaint (header{}, no frame flash)",
                    if mode.dropdown { " + dropdown" } else { "" }
                );
            }
        }
        if dirty {
            let t = Instant::now();
            shown = ui_draw(
                &mut display,
                &layout,
                mode.dropdown,
                mode.settings,
                scroll,
                &mut scroll_cap,
            );
            p5!("ui: repaint {} ms", t.elapsed().as_millis());
            dirty = false;
        }
        let pressed = touch.pressed();
        if pressed
            && !was_pressed
            && let Some((x, y)) = touch.read_panel(&cal)
        {
            // A press in the log band (no overlay, keys down) is a scrollback drag (#79):
            // poll the panel while held, step one message per SCROLL_PX of finger travel,
            // repaint the band per step. A release that never scrolled is just a tap on
            // the conversation — the old behaviour (dismiss) costs nothing to skip.
            let drag_start = !mode.dropdown
                && !mode.settings
                && !mode.typing
                && layout.log.contains(i32::from(x), i32::from(y));
            if drag_start {
                let mut last_y = i32::from(y);
                let mut acc = 0i32;
                let mut moved = false;
                loop {
                    Timer::after(Duration::from_millis(20)).await;
                    if !touch.pressed() {
                        break;
                    }
                    let Some((_, y2)) = touch.read_panel(&cal) else {
                        continue;
                    };
                    // Finger up the glass = scroll back into history.
                    acc += last_y - i32::from(y2);
                    last_y = i32::from(y2);
                    let mut changed = false;
                    while acc >= SCROLL_PX {
                        acc -= SCROLL_PX;
                        if scroll < scroll_cap {
                            scroll += 1;
                            changed = true;
                        }
                    }
                    while acc <= -SCROLL_PX {
                        acc += SCROLL_PX;
                        if scroll > 0 {
                            scroll -= 1;
                            changed = true;
                        }
                    }
                    if changed {
                        moved = true;
                        let cap = ui_draw_log_scrolled(&mut display, &layout, scroll);
                        scroll_cap = cap;
                        scroll = scroll.min(scroll_cap);
                        shown = (0, 0);
                        // The badge lives on the compose strip: repaint the strip (which
                        // erases a stale badge) and draw the current page on top.
                        cyd_ui::Screen::draw_compose(&mut display, &layout, &compose_text(), true);
                        let (page, pages) = cyd_ui::scroll_pages(scroll, scroll_cap);
                        p5!(
                            "ui: badge page={} pages={} scroll={} cap={}",
                            page,
                            pages,
                            scroll,
                            scroll_cap
                        );
                        cyd_ui::draw_scroll_hint(&mut display, &layout, page, pages);
                    }
                }
                if moved {
                    p5!("ui: scrollback drag to {scroll}");
                }
                caret_on = true;
            } else {
                p5!("ui: tap at ({},{})", x, y);
                let was_typing = mode.typing;
                match ui_tap(&mut display, &layout, &mut mode, i32::from(x), i32::from(y)) {
                    TapOutcome::KeyboardClosed => {
                        // SEND sent and dropped the keyboard. The layout changed, but only the
                        // log band (now taller, covering the keys) and the compose strip moved;
                        // the header is untouched. Repaint exactly those two — a full frame
                        // clear here is the flash the bench complained about. The echo of our
                        // own message is already in the log, so this paints it too; consume
                        // UI_FULL so the next loop does not redraw the row again.
                        layout = cyd_ui::Layout::chat();
                        let t = Instant::now();
                        if scroll > 0 {
                            // The send landed while scrolled: repaint the scrolled window,
                            // not the live tail — the echo sorts below the window (#79).
                            let cap = ui_draw_log_scrolled(&mut display, &layout, scroll);
                            scroll_cap = cap;
                            scroll = scroll.min(scroll_cap);
                        } else {
                            shown = ui_draw_log(&mut display, &layout);
                            scroll_cap = scroll_cap_exact(&layout);
                        }
                        cyd_ui::Screen::draw_compose(&mut display, &layout, &compose_text(), true);
                        draw_page_badge(&mut display, &layout, scroll, scroll_cap);
                        UI_FULL.store(false, Ordering::SeqCst);
                        p5!(
                            "ui: send closed the keyboard in {} ms",
                            t.elapsed().as_millis()
                        );
                    }
                    TapOutcome::DropdownClosed => {
                        // The dropdown came down over the log band: repaint the WHOLE band
                        // (#122 — the per-row repair left the panel's unowned pixels
                        // stale), honouring the scroll the conversation was in, plus the
                        // compose strip and the page badge. The header is untouched: the
                        // panel's frame line IS the header's frame line, and the header
                        // itself never moved.
                        let t = Instant::now();
                        if scroll > 0 {
                            scroll_cap = ui_draw_log_scrolled(&mut display, &layout, scroll);
                            scroll = scroll.min(scroll_cap);
                            shown = (0, 0);
                        } else {
                            shown = ui_draw_log(&mut display, &layout);
                            scroll_cap = scroll_cap_exact(&layout);
                        }
                        cyd_ui::Screen::draw_compose(&mut display, &layout, &compose_text(), true);
                        draw_page_badge(&mut display, &layout, scroll, scroll_cap);
                        p5!(
                            "ui: dropdown closed, band repainted in {} ms",
                            t.elapsed().as_millis()
                        );
                    }
                    TapOutcome::Selected => {
                        // A different conversation (#121): the header's inside and the log
                        // band, nothing else — the full frame here was the flash the bench
                        // complained about. The band repaint also erases the panel's rows
                        // (the panel spans the log band, #73), and the compose strip goes
                        // with it because the page badge's numbers belong to the
                        // conversation just left.
                        let t = Instant::now();
                        // The scroll belonged to the conversation that was open — the same
                        // rule the loop's conversation-switch check applies.
                        scroll = 0;
                        last_selected = SELECTED.with(|s| *s);
                        let selected = last_selected;
                        let (name, count) = header_parts(selected);
                        cyd_ui::Screen::draw_header_inner(
                            &mut display,
                            &layout,
                            &name,
                            count,
                            unread_any(),
                        );
                        HEADER_COUNT.with(|h| *h = count);
                        shown = ui_draw_log(&mut display, &layout);
                        scroll_cap = scroll_cap_exact(&layout);
                        cyd_ui::Screen::draw_compose(&mut display, &layout, &compose_text(), true);
                        draw_page_badge(&mut display, &layout, scroll, scroll_cap);
                        p5!(
                            "ui: conversation selected, header+band in {} ms",
                            t.elapsed().as_millis()
                        );
                    }
                    outcome => {
                        if outcome == TapOutcome::Full {
                            dirty = true;
                        }
                        if mode.typing != was_typing {
                            layout = if mode.typing {
                                cyd_ui::Layout::typing()
                            } else {
                                cyd_ui::Layout::chat()
                            };
                            dirty = true;
                        }
                    }
                }
                caret_on = true;
            }
        }
        was_pressed = pressed;
        if pressed {
            // Wait for the finger to lift: one tap, one key, no key repeat.
            while touch.pressed() {
                Timer::after(Duration::from_millis(20)).await;
            }
            was_pressed = false;
        }
        // The caret blinks in both modes — an empty input line with a cursor is the only
        // thing that says the strip is an input.
        if !mode.dropdown && !mode.settings && last_blink.elapsed() >= Duration::from_millis(500) {
            last_blink = Instant::now();
            caret_on = !caret_on;
            let compose = compose_text();
            let r = cyd_ui::caret_rect(&layout, &compose);
            let colour = if caret_on {
                cyd_ui::ACCENT
            } else {
                cyd_ui::HEADER
            };
            cyd_ui::Screen::fill_rect(&mut display, r, colour);
        }
        Timer::after(Duration::from_millis(40)).await;
    }
}

// Peripheral role: TWO slots. Advertise the service, accept a connection, serve it, and speak
// bitchat on it — twice, because a board has to be able to hold both the phone that dials it and
// the other board that dials it.
//
// Why two slots, in the words of the run that forced it (live logs, 2026-12-13): the phone dials
// both boards, so each serves it in the peripheral role. Then c1 dials c2 as central and the
// controller grants the HCI connection — but c2's one peripheral slot is busy with the phone, so
// nothing attaches the GATT server to the new connection and c1's ATT service discovery times out:
//
//   c1: P5 link up: role=central peer=...72.75.236 ... links=2
//   c1: P5 gatt: service discovery failed on the central link: BleHost(Timeout)
//
// A peripheral role that serves one connection at a time can therefore never be linked to another
// board while a phone holds that role, which is the whole blocker for a three-device mesh. Two
// slots and a join is the smallest change that ends it: the role becomes
// `serve(slot 0) ⋈ (accept + serve(slot 1))`, and the central role stays as it was.
//
// The one thing the two slots must NOT each have is an advertiser. This controller has a single
// legacy advertising set and `advertise()` serialises on the host's advertising state, so exactly
// one advertiser exists at a time: the loop below accepts a first peer, and only then starts
// advertising for a second. Advertising also stops while the host has no link to spare
// ([`CONNECTIONS_MAX`]) or no free peripheral slot, so no peer is ever offered a connection nobody
// would answer — see [`accept_peripheral`].
//
// The deliberate side effect, so it is written down rather than rediscovered: we now advertise
// while a peripheral link is up (that is how a second peer gets in), and a stock app that
// re-discovers an already-connected peer answers with `cancelStaleConnection`
// (upstream `BLEConnectionScheduler.swift:138`), which is what recycled our *central* link every
// 15-30 s when we advertised while centrally linked (`docs/bringup-log.md` §6y). That churn is the
// price of the second slot; with both links busy the controller has no link to grant the phone's
// re-discovery, and the central role simply re-dials when one ends.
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

    // Two slots, one advertiser, and the nesting is the shape of that constraint: there is no
    // spawner here (no threads, one executor) and both serves share `&server`, so the two links are
    // two futures that this one `join` drives.
    //
    // Slot 0 is the peer the advertiser accepts first. Slot 1 is the peer accepted *while* slot 0 is
    // being served. Slot numbers stay meaningful across reconnects: the supervisor hands control
    // back to the outer loop only once both peripheral links are down, so the next connection
    // becomes slot 0 again instead of meaning "whoever was here first". The cost of that choice: a
    // connection arriving in the instant between a slot freeing and the loops noticing is not
    // accepted, and the peer retries a second later.
    //
    // The #109 rule the nesting has to keep: **losing one slot's peer must never stop
    // advertising while the other slot is occupied.** The old version served slot 1 inside the
    // task that was supposed to notice slot 0 dying, so once both slots were up, the advertiser
    // stayed buried under slot 1's serve: a free peripheral slot, an idle radio, and no `adv:`
    // line until the *other* link died too — effectively never on the mesh-only build, whose
    // link is long-lived (bench 2026-12-16: the phone's BT toggled off and back on, c1 never
    // advertised again, and the phone saw a board that no longer existed). The supervisor and
    // its `readvertise_slot0` (below) keep both truths: a serve is never dropped mid-link, and
    // a free slot always has an advertiser.
    //
    // This build does NOT de-duplicate board-to-board links. Two boards dialling each other
    // (`central→` in both directions) is expected — BLE dialling is "first matching advertiser not
    // already linked", and `should_dial` only arbitrates who *opens the Noise handshake*
    // (2026-12-13 note: "duplicate board-to-board links are expected"). Such a pair costs one of the
    // two link slots and the second, redundant link is left alone: closing it after the handshake
    // identifies both ends of the same peer is future work, and two working links beat a new
    // heuristic that fights the phone for the slot it needs.
    loop {
        let Some(first) = accept_peripheral(&mut peripheral, &adv_data[..adv_len], 0).await else {
            continue;
        };
        join(
            serve_peripheral_link(stack, &server, LinkId::peripheral(0), first),
            supervise_slot1(stack, &server, &mut peripheral, &adv_data[..adv_len]),
        )
        .await;
        p5!("periph: both peripheral links are down — advertising for a first peer again");
    }
}

/// Advertise once and accept one peripheral peer into `slot`, or `None` when this round came to
/// nothing.
///
/// Every gate lives here rather than in the callers, because a connection that arrives when it
/// cannot be served is the exact failure this change exists to remove: the controller grants the
/// link, the peer starts ATT service discovery, and nobody ever answers it — 20 s later it reports
/// `BleHost(Timeout)` (c1 on the bench, 2026-12-13). So advertising only starts while
/// [`Stats::can_offer`] holds, i.e. this slot is free **and** the controller has a link to spare
/// ([`CONNECTIONS_MAX`] is 2), and a connection that still arrives — a peer that began dialling a
/// moment earlier — is hung up on and counted in [`Stats::link_refused_full`].
///
/// There is deliberately no timer racing `accept()` any more. The old version wrapped it in
/// `select(advertiser.accept(), Timer::after(500 ms))` and dropped the advertiser whenever *any*
/// link was up, which fired every 500 ms for the whole life of a link in both live logs
/// (`adv: a link came up while advertising — advertiser dropped …`) — and every drop cancels
/// advertising, so an in-progress connection from a peer was cancelled with it. The gate above
/// replaces the timer: nothing can invalidate the offer while we wait, because the offer is only
/// made when the resources it needs are free, and an arrival that races that is refused explicitly
/// below.
async fn accept_peripheral<'d>(
    peripheral: &mut Peripheral<'d, Hci, DefaultPacketPool>,
    adv_data: &[u8],
    slot: u8,
) -> Option<Connection<'d, DefaultPacketPool>> {
    let link = LinkId::peripheral(slot);
    // Wait, rather than advertise into a host that cannot serve the connection: with the phone on
    // slot 0 and a central link up, every link is taken and advertising would only invite a peer to
    // time out.
    while !stats(|s| s.can_offer(link)) || dial_pending() {
        Timer::after(POLL_PERIOD).await;
    }

    let advertiser = match peripheral
        .advertise(
            &AdvertisementParameters::default(),
            Advertisement::ConnectableScannableUndirected {
                adv_data,
                scan_data: &[],
            },
        )
        .await
    {
        Ok(advertiser) => advertiser,
        Err(e) => {
            p5!(
                "adv: start failed for peripheral slot {}: {:?}; retrying in 1s",
                slot,
                e
            );
            Timer::after(Duration::from_secs(1)).await;
            return None;
        }
    };
    p5!(
        "adv: advertising for peripheral slot {} (links={} of {}, peripheral slots free={})",
        slot,
        links_up(),
        CONNECTIONS_MAX,
        stats(|s| s.free_peripheral_slots())
    );

    // A plain `accept()`: it returns when a peer connects, or with an error if the advertiser is
    // stopped underneath us (`advertiser.accept` consumes the handle, and its `Drop` cancels
    // advertising). Both outcomes send the caller back here, which re-checks the gate first.
    // The offer is withdrawn as soon as the central role wants the radio for a dial (see
    // [`DIAL_PENDING`]). Dropping the `Advertiser` cancels advertising, and the gate above keeps it
    // cancelled until the dial is over, so the two roles never arm at the same time.
    let until_dial = async {
        while !dial_pending() {
            Timer::after(POLL_PERIOD).await;
        }
    };
    let connection = match select(advertiser.accept(), until_dial).await {
        Either::First(Ok(connection)) => connection,
        Either::First(Err(e)) => {
            p5!(
                "adv: accept ended on peripheral slot {}: {:?}; advertising again",
                slot,
                e
            );
            return None;
        }
        Either::Second(()) => {
            p5!(
                "adv: withdrawing the offer for peripheral slot {} — the central role is dialling",
                slot
            );
            return None;
        }
    };

    let peer = connection.peer_address();
    // Late arrival: the slot was free when we advertised and is not free now (the central role took
    // the other link, or slot 0 came back while we were waiting). Hanging up says so immediately;
    // keeping the link would leave the peer in a service discovery that can only time out.
    if !stats(|s| s.can_offer(link)) {
        stats(|s| s.link_refused_full += 1);
        p5!(
            "adv: refusing {:?} on peripheral slot {} — no slot to serve it (links={} of {}, peripheral slots free={}); disconnected",
            peer,
            slot,
            links_up(),
            CONNECTIONS_MAX,
            stats(|s| s.free_peripheral_slots())
        );
        connection.disconnect();
        return None;
    }

    // Bench policy: this build talks to one named peer, so a third device is hung up on rather than
    // served. Without it a phone takes a peripheral slot whenever it likes and the other board can
    // never get in — which is why a two-board test used to require a phone-free room.
    if let Some(only) = DIAL_ONLY
        && peer != Address::random(only)
    {
        p5!(
            "adv: refusing {:?} on peripheral slot {} — this build dials only {:?}",
            peer,
            slot,
            Address::random(only)
        );
        connection.disconnect();
        stats(|s| s.dial_only_skips += 1);
        return None;
    }
    Some(connection)
}

/// Own slot 1 for as long as slot 0's link is up: accept a peer into slot 1, serve it, repeat.
///
/// Runs beside slot 0's serve under the role task's `join`. The loop top is the only place a
/// slot-0 death is noticed — and the only place this future can end — which is why the serve
/// below runs beside [`readvertise_slot0`]: without it, this future would sit inside slot 1's
/// serve while slot 0 lay free and unadvertised, and a reconnecting peer would find silence
/// (#109) until slot 1's link ended too.
async fn supervise_slot1<'d>(
    stack: &'d BtStack<'_>,
    server: &Server<'_>,
    peripheral: &mut Peripheral<'d, Hci, DefaultPacketPool>,
    adv_data: &[u8],
) {
    loop {
        if !stats(|s| s.up(LinkId::peripheral(0))) {
            p5!(
                "periph: slot 0 is gone — the supervisor ends so the next connection is accepted as slot 0 again"
            );
            return;
        }
        let Some(second) = accept_peripheral(&mut *peripheral, adv_data, 1).await else {
            continue;
        };
        join(
            serve_peripheral_link(stack, server, LinkId::peripheral(1), second),
            readvertise_slot0(stack, server, &mut *peripheral, adv_data),
        )
        .await;
    }
}

/// #109: keep slot 0 offered while slot 1's serve holds the other future of the supervisor's
/// `join`.
///
/// Slot 0's own serve has ended by the time this runs (that is the only way the supervisor
/// reached its `join` with slot 1 occupied), so slot 0 is free and — if its peer wants back —
/// somebody must advertise into it. This loop accepts into slot 0 and serves each connection to
/// its end, repeating while slot 1 is still up. It returns only when slot 1 is down, which is
/// the supervisor's signal that the role's outer loop (and its "slot 0 again" convention) can
/// take over.
async fn readvertise_slot0<'d>(
    stack: &'d BtStack<'_>,
    server: &Server<'_>,
    peripheral: &mut Peripheral<'d, Hci, DefaultPacketPool>,
    adv_data: &[u8],
) {
    loop {
        if !stats(|s| s.up(LinkId::peripheral(1))) {
            return;
        }
        let Some(connection) = accept_peripheral(&mut *peripheral, adv_data, 0).await else {
            continue;
        };
        serve_peripheral_link(stack, server, LinkId::peripheral(0), connection).await;
    }
}

/// Serve one accepted peripheral connection until it ends.
///
/// This is the old inline body of `peripheral_role`, moved out so two of them can run at once.
/// Everything that used to be a role-task local is a local of *this* future, so each link gets its
/// own frame buffer, node scratch, announce and announce cadence; everything two links must not
/// share is keyed by `link` — the linked-peer table, the session peer, the relay destination and the
/// MTU in [`Stats`].
///
/// Stack, because it is the scarce resource on this board: about 1.7 KB per link, being `FRAME_BUF`
/// (680) plus `OUT_BUF` (680) plus `ANNOUNCE_BUF` (320), and a future here is storage on the
/// executor's stack,
/// which `esp-rtos` puts on the 46,624-byte `.stack` (see [`HEAP_BYTES`]). Two peripheral links plus
/// the central one is therefore about 5 KB of that region, where one peripheral link plus the
/// central one was about 3.3 KB. That added 1.7 KB is the price of the second slot and is why these
/// buffers were not made larger. If the guard ever trips (the panic line reads `write to the stack
/// guard value on ProCpu`), the next lever is a `Box` for `frame`/`out` — the heap holds ~15 KB free
/// and `STASH`/`OUTBOUND` already live there — and not a larger `HEAP_BYTES`, which would take the
/// space straight back out of the stack.
async fn serve_peripheral_link(
    stack: &BtStack<'_>,
    server: &Server<'_>,
    link: LinkId,
    connection: Connection<'_, DefaultPacketPool>,
) {
    let peer = connection.peer_address();
    // Both slots are peers of the same board, so the peer table has to hold two addresses; BLE
    // still allows one ACL per peer, which is what the scan side consults before dialling.
    mark_linked(peer);
    let links = set_link(link, true, connection.att_mtu());
    set_link_addr(link, Some(peer));
    p5!(
        "link up: role=peripheral slot={} peer={:?} mtu={} (ATT default until the peer exchanges) links={}",
        link.slot_of(),
        peer,
        connection.att_mtu(),
        links
    );
    link_summary(links);

    let packet_handle = server.bitchat.packet.handle;
    let cccd_handle = packet_handle + 1;

    let conn = match connection.with_attribute_server(server) {
        Ok(conn) => conn,
        Err(e) => {
            p5!(
                "gatt: attaching the server to the {} link failed: {:?}",
                link.label(),
                e
            );
            set_link(link, false, 0);
            set_link_addr(link, None);
            unmark_linked(peer);
            return;
        }
    };

    // Per-link buffers. They live in this serve future for the whole link, which is what makes
    // "one frame per write" possible without a queue: the notify that answers a write is sent
    // from this task before the next write is looked at. Two links = two sets, which is the
    // stack cost documented on the function.
    //
    // #109: they are heap boxes, not stack arrays. The restructured role future holds up to
    // three serve states (slot 0's, slot 1's, and `readvertise_slot0`'s slot 0), and three
    // inline 1,360-byte buffer pairs blew the ~2 KiB the executor stack had left — first boot
    // after the restructure panicked with "write to the stack guard value on ProCpu". Boxing
    // moves ~3.4 KB to the heap (runtime use was ~15–19 KiB of 28 KiB), the lever the stack
    // note on this function already named.
    let mut frame = alloc::boxed::Box::new([0u8; FRAME_BUF]);
    let mut out = alloc::boxed::Box::new([0u8; OUT_BUF]);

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
        // Identity dedupe, second half: the event handler found that this link goes to a peer
        // another slot already serves, and only this loop holds the handle to hang it up.
        if take_duplicate_link(link) {
            p5!(
                "link: {} is a redundant link to a peer another slot serves — disconnecting",
                link.label()
            );
            conn.raw().disconnect();
        }
        let mtu = conn.raw().att_mtu();
        // The ATT MTU only moves when the *peer* sends ATT_EXCHANGE_MTU_REQ, and
        // trouble-host 0.8 raises no event for that exchange, so it is re-read on every
        // tick rather than waited for (`p3`'s note; its log shows the phone exchanging
        // immediately after subscribing).
        if mtu != mtu_seen {
            mtu_seen = mtu;
            set_mtu(link, mtu);
            p5!(
                "mtu: {} link negotiated att_mtu={} (one notification carries {} value bytes)",
                link.label(),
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
                if send_peripheral(&conn, server, mtu, &announce[..announce_len]).await {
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

        // A frame the mesh asked us to forward, parked by the central link's task — a peripheral
        // slot only ever receives a relay from the central link, because `relay_target` picks the
        // other *role*. It is taken into `frame` because the previous frame has already been fully
        // handled (this runs before the next `conn.next()`), which saves a second 528-byte buffer
        // in a future that is storage, not stack.
        if let Some(len) = relay_take(link, &mut frame[..]) {
            p5!(
                "relay: sending {} bytes parked by the central link as a notification on {}",
                len,
                link.label()
            );
            if send_peripheral(&conn, server, mtu, &frame[..len]).await {
                stats(|s| s.relay_forwarded += 1);
            }
        }

        // A frame the console queued for this link — taken at the top of every tick, not only
        // when a write arrives: a quiet peer must not hold our outbound frame hostage (a DM
        // queued while the phone's link was idle sat unsent for minutes on an earlier build).
        if let Some(queued) = take_outbound(link) {
            p5!(
                "console: sending a {} byte frame on the {} link",
                queued.len,
                link.label()
            );
            let _ = send_peripheral(&conn, server, mtu, &queued.bytes[..queued.len]).await;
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
                if since_ms >= announce_period_for(link).as_millis() as u32 || clock_known {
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
                            p5!(
                                "announce: refreshing ours for {} ({} bytes, {})",
                                link.label(),
                                len,
                                why
                            );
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
                        p5!("rx: {} bytes from {:?} ({})", len, peer, link.label());
                        stats(|s| s.frames_in += 1);
                        cap_record(b'r', link.index() as u8, &frame[..len]);
                        match node_on_frame(&mut frame[..], len, &mut out[..], link) {
                            Action::Reply(n) => {
                                send_peripheral(&conn, server, mtu, &out[..n]).await;
                            }
                            Action::Relay(n) => {
                                forward_or_park(link, &frame[..n]);
                            }
                            Action::Nothing => {}
                        }
                        if SESSION_JUST_UP.with(|f| core::mem::replace(&mut *f, false)) {
                            drain_stash_here!(
                                link,
                                reply = send_peripheral(&conn, server, mtu, reply)
                            );
                            // #80: a session just came up on this link — its peer may have
                            // DMs parked in the outbox.
                            if let Some(peer_id) = SESSION_PEERS.with(|slots| slots[link.index()]) {
                                outbox_flush_peer(peer_id);
                            }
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
                    "link: data length updated ({}) tx_octets={} rx_octets={}",
                    link.label(),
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
                    "link: conn params ({}) interval={:?} latency={} timeout={:?}",
                    link.label(),
                    conn_interval,
                    peripheral_latency,
                    supervision_timeout
                );
            }
            GattConnectionEvent::PhyUpdated { tx_phy, rx_phy } => {
                p5!(
                    "link: phy ({}) tx={:?} rx={:?}",
                    link.label(),
                    tx_phy,
                    rx_phy
                );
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
                p5!(
                    "link: event ({}) (unprintable in trouble-host 0.8)",
                    link.label()
                );
            }
        }
    };

    let links = set_link(link, false, 0);
    set_link_addr(link, None);
    unmark_linked(peer);
    // The slot is free again, so it no longer has a session peer: leaving the old one in would make
    // `dmp` seal to a peer this slot no longer carries (the frame is dropped by `take_outbound`, but
    // only after the console was told it was queued).
    SESSION_PEERS.with(|slots| slots[link.index()] = None);
    stats(|s| s.disconnects += 1);
    p5!(
        "link down: role=peripheral slot={} peer={:?} reason={:?} links={}",
        link.slot_of(),
        peer,
        reason,
        links
    );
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
    const SCAN_START_TIMEOUT_SECS: u64 = 30;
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
        // The scan start is raced with a timer: after a *remote* disconnect the second
        // `scan()` was measured to never return (2026-12-15, c2: the phone terminated the
        // dialed link ~30 s in, the rescan parked forever, `adv_seen` froze and the board
        // never saw the phone again — #16's "board goes mute until reboot"). The dropped
        // future releases the scanner borrow; the next iteration builds a fresh one.
        let scan_start = select(
            scanner.scan(&scan_config),
            Timer::after(Duration::from_secs(SCAN_START_TIMEOUT_SECS)),
        )
        .await;
        let session = match scan_start {
            Either::First(Ok(session)) => session,
            Either::First(Err(e)) => {
                p5!("scan: start failed: {:?}; retrying in 1s", e);
                Timer::after(Duration::from_secs(1)).await;
                continue;
            }
            Either::Second(()) => {
                p5!(
                    "scan: no scan session after {}s — the scanner wedged after the last disconnect; restarting it (#16)",
                    SCAN_START_TIMEOUT_SECS
                );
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
            // The scan reports each address once, so a match that arrived while its link was up is
            // not queued again — take one from the discovery table instead.
            if let Some(candidate) = pick_dialable() {
                stats(|s| s.candidate = Some(candidate));
                break candidate;
            }
            Timer::after(POLL_PERIOD).await;
        };

        // Stop scanning before connecting: the controller needs the scan off to start an
        // initiator, and saying so beats letting the controller do it silently.
        session.stop().await;
        p5!("scan: stopped to connect to {:?}", candidate);

        // No free link: the controller only has CONNECTIONS_MAX, and the peripheral role may be
        // holding both. Dialling anyway would be refused at HCI with `Connection Limit Exceeded`,
        // or worse, granted and left unserved — the failure mode this file now refuses to offer at
        // all. Scanning stays as it was (the central role keeps "scan while a link is free"), only
        // the dial waits, and the candidate is dropped so the next match is tried fresh.
        if links_up() >= CONNECTIONS_MAX as u8 {
            stats(|s| s.candidate = None);
            p5!(
                "connect: {} of {} links are up — waiting for one to end before dialling {:?}",
                links_up(),
                CONNECTIONS_MAX,
                candidate
            );
            Timer::after(Duration::from_secs(1)).await;
            continue;
        }

        // Identity dedupe, third half: do not dial an address we know belongs to a peer we already
        // have a session with. That is how the phone's rotated address used to take both slots.
        if let Some(peer) = addr_has_session(candidate) {
            stats(|s| s.candidate = None);
            p5!(
                "connect: {:?} is the address {:02x?} last used and we already have a session with it — not dialling",
                candidate,
                peer
            );
            continue;
        }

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

        // Arm the gate (see [`DIAL_PENDING`]) and let the radio settle: a peer's `CONNECT_IND`
        // that is already on the air must be processed before our initiator starts, or the
        // controller asserts and halts. Advertising is withdrawn in that window, which is the
        // other half of the same rule.
        set_dial_pending(true);
        Timer::after(DIAL_SETTLE).await;
        // A dial that never completes must not wedge the role: `connect()` waits for a
        // *central-role* connection event whose address matches the accept list, and on this
        // controller that event can stay pending forever while the peer side already has the
        // link (bench, 2026-12-14: c2 dialled c1, c1 logged `peripheral slot=0` from c2, c2's
        // `connect()` never returned, and its scan never resumed). Dropping the future cancels
        // the initiator, so the timeout is the only way out.
        let dialled = select(central.connect(&connect_config), Timer::after(DIAL_TIMEOUT)).await;
        set_dial_pending(false);
        let dialled = match dialled {
            Either::First(result) => result,
            Either::Second(()) => {
                stats(|s| {
                    s.connect_failures += 1;
                    s.candidate = None;
                });
                p5!(
                    "connect: {:?} did not complete within {:?} — the initiator is cancelled and the next candidate is tried",
                    candidate,
                    DIAL_TIMEOUT
                );
                Timer::after(Duration::from_secs(2)).await;
                continue;
            }
        };
        match dialled {
            Ok(conn) => {
                let peer = conn.peer_address();
                let role = conn.role();
                stats(|s| {
                    s.connects += 1;
                    s.candidate = None;
                });
                mark_linked(peer);
                let links = set_link(LinkId::central(0), true, conn.att_mtu());
                set_link_addr(LinkId::central(0), Some(peer));
                p5!(
                    "link up: role=central slot=0 peer={:?} our_role={:?} mtu={} (before the exchange) links={}",
                    peer,
                    role,
                    conn.att_mtu(),
                    links
                );
                link_summary(links);

                let remote_terminated = serve_central_link(stack, &conn).await;

                let links = set_link(LinkId::central(0), false, 0);
                set_link_addr(LinkId::central(0), None);
                unmark_linked(peer);
                SESSION_PEERS.with(|slots| slots[LinkId::central(0).index()] = None);
                stats(|s| s.disconnects += 1);
                p5!(
                    "link down: role=central slot=0 peer={:?} links={}",
                    peer,
                    links
                );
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
    // The central role serves one link, so its LinkId is a constant here. Kept as a value rather
    // than written out at each site so the role's single slot is stated once.
    let link = LinkId::central(0);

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
            // Same rule as the peripheral loop: a second link to a peer another slot already
            // serves costs one of the two controller links and buys nothing.
            if take_duplicate_link(link) {
                p5!(
                    "link: central {} is a redundant link to a peer another slot serves — disconnecting",
                    link.label()
                );
                conn.disconnect();
            }
            let mtu = conn.att_mtu();
            if mtu != mtu_seen {
                let first = mtu_seen == 0;
                mtu_seen = mtu;
                set_mtu(link, mtu);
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
            if let Some(len) = relay_take(link, &mut frame) {
                p5!(
                    "relay: sending {} bytes parked by a peripheral link as a write on {}",
                    len,
                    link.label()
                );
                if send_central(&client, handle, mtu, &frame[..len]).await {
                    stats(|s| s.relay_forwarded += 1);
                }
            }

            // A frame the console queued for this link — taken at the top of every tick, not
            // only when a notification arrives (same reason as the peripheral loop).
            if let Some(queued) = take_outbound(link) {
                p5!(
                    "console: sending a {} byte frame on the {} link",
                    queued.len,
                    link.label()
                );
                let _ = send_central(&client, handle, mtu, &queued.bytes[..queued.len]).await;
            }

            let event = select3(conn.next(), listener.next(), Timer::after(POLL_PERIOD)).await;
            match event {
                Either3::First(ConnectionEvent::Disconnected { reason }) => {
                    p5!(
                        "link down: role=central slot=0 peer={:?} reason={:?}",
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
                        cap_record(b'r', link.index() as u8, &frame[..len]);
                        stats(|s| s.frames_in += 1);
                        match node_on_frame(&mut frame, len, &mut out, link) {
                            Action::Reply(n) => {
                                send_central(&client, handle, mtu, &out[..n]).await;
                            }
                            Action::Relay(n) => {
                                forward_or_park(link, &frame[..n]);
                            }
                            Action::Nothing => {}
                        }
                        if SESSION_JUST_UP.with(|f| core::mem::replace(&mut *f, false)) {
                            drain_stash_here!(
                                link,
                                reply = send_central(&client, handle, mtu, reply)
                            );
                            // #80: a session just came up on this link — its peer may have
                            // DMs parked in the outbox.
                            if let Some(peer_id) = SESSION_PEERS.with(|slots| slots[link.index()]) {
                                outbox_flush_peer(peer_id);
                            }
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
                    if since_ms >= announce_period_for(link).as_millis() as u32 || clock_known {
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
    // Unsynced, our stamp is raw uptime (~1970) and stock peers drop the frame silently
    // (±120 s window, research/03 §7 point 9). The clock comes from a persisted record
    // (clock_load, #28) or the first peer announce — until then we listen but stay quiet.
    if !CLOCK.with(|c| c.synced()) {
        return None;
    }
    if STEALTH.load(Ordering::Relaxed) {
        // Stealth mode (settings screen, #21): we still receive and relay, but we do not
        // put our own name on the air.
        return None;
    }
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

/// Forward a frame the mesh relayed: park it for another link, or say why not.
///
/// The destination is the first up slot of the *other role* (see [`Stats::relay_target`]), which
/// with two peripheral slots and one central one means: a frame that arrived from the phone goes to
/// the other peripheral peer if there is one, and a frame that arrived from the central link goes to
/// the first peripheral peer. It is deliberately never the link it arrived on — that would be a loop
/// — and the drop line stays, because with one peer in the room it is still the normal outcome and
/// a fact about the setup rather than a bug in this firmware.
fn forward_or_park(from: LinkId, bytes: &[u8]) {
    match stats(|s| s.relay_target(from)) {
        Some(to) => {
            relay_park(to, bytes);
            p5!(
                "relay: {} bytes parked for the {} link (arrived on the {})",
                bytes.len(),
                to.label(),
                from.label()
            );
        }
        None => {
            stats(|s| s.relay_dropped += 1);
            p5!(
                "relay: no {} link to forward {} bytes to (arrived on the {}); dropped",
                from.role().other().as_str(),
                bytes.len(),
                from.label()
            );
        }
    }
}

/// Print the per-slot link state after every change.
///
/// One line, every slot, because the state a three-device bench has to reason about is *which*
/// links are up at once: `peripheral0` serving the phone while `peripheral1` serves the other board
/// is the configuration this file exists to make possible, and a summary that only said "1 link up"
/// could not tell it apart from "the phone only".
fn link_summary(links: u8) {
    let (c0, p0, p1) = (
        LinkId::central(0),
        LinkId::peripheral(0),
        LinkId::peripheral(1),
    );
    let (c0_state, p0_state, p1_state) = stats(|s| {
        (
            (s.up(c0), s.mtu(c0)),
            (s.up(p0), s.mtu(p0)),
            (s.up(p1), s.mtu(p1)),
        )
    });
    p5!(
        "links: {} up — central0={}(mtu={}) peripheral0={}(mtu={}) peripheral1={}(mtu={})",
        links,
        up_word(c0_state.0),
        c0_state.1,
        up_word(p0_state.0),
        p0_state.1,
        up_word(p1_state.0),
        p1_state.1
    );
    if links as usize >= CONNECTIONS_MAX {
        p5!(
            "links: at CONNECTIONS_MAX ({}) — no advertiser, no dial, until one of them ends",
            CONNECTIONS_MAX
        );
    } else if stats(|s| s.free_peripheral_slots() == 0) {
        p5!(
            "links: both peripheral slots are busy — the peripheral role serves them and does not advertise"
        );
    }
}

// ---------------------------------------------------------------------------
// Periodic status line: `p3`'s transport counters plus what the node has seen.
// ---------------------------------------------------------------------------

async fn status_loop() {
    // #140: the one-time flash→card history migration runs here, not at boot —
    // `msglog_init` sets `MIGRATE_PENDING`; see the note there for the stack-guard
    // arithmetic that moved it off the boot chain.
    if MIGRATE_PENDING.swap(false, Ordering::SeqCst) {
        migrate_flash_log_to_sd();
    }
    let start = Instant::now();
    loop {
        Timer::after(STATUS_PERIOD).await;
        // Age the peer table out on the same beat as the status line. A stock peer stops
        // announcing when it goes away, and an entry that is never expired would keep a stale
        // key in the table that a later announce from a different device could be checked
        // against. The window is the mesh's own rule; the transport only has to call it, once,
        // with the clock it already passes to `on_frame`.
        // boot_ms, not wall_ms: the peer table's last_seen stamps come from on_frame's
        // monotonic clock (see node_on_frame), so expiring on wall_ms would age every
        // peer out at once whenever the adopted clock offset jumps.
        if let Some(gone) = node(|n| n.expire_peers(boot_ms()))
            && gone > 0
        {
            p5!("peer: {} stale entr(y/ies) expired", gone);
        }
        // One flash write per status tick at most, no matter how many invites arrived.
        if GROUP_STORE_DIRTY.swap(false, Ordering::SeqCst) {
            group_store_save();
        }
        // #80 step 1: the outbox sweep — expired entries drop, survivors whose peer a link
        // now carries get their re-sealed send. The session-up flush in the role loops is the
        // fast path; this is the backstop (and the only path for a link that never
        // re-handshook but still carries the peer's session slot).
        outbox_sweep();
        // Same debounce for the favourites (console `fav`/`unfav`).
        if FAVOURITES_DIRTY.swap(false, Ordering::SeqCst) {
            favourite_save();
        }
        // #120: the live peer table forgets a peer 30 s after its last word; cache the
        // names it announced so the conversation list can still show them. Same debounce
        // as the favourites: merge on every tick, flash only when something changed.
        node(|n| {
            for (id, nick) in n.peers() {
                peer_name_note(id, nick);
            }
        });
        if PEER_NAMES_DIRTY.swap(false, Ordering::SeqCst) {
            peer_name_save();
        }
        // Persist the wall clock every tick while synced, so a reboot resumes the real-time
        // line (#28).
        clock_save();
        // Same debounce for the nickname (settings screen edits).
        if NICKNAME_DIRTY.swap(false, Ordering::SeqCst) {
            nickname_save();
        }
        // The header carries the (active/total) user count, which changes as peers come and
        // go with no message involved — bump the generation so the band repaints on this tick
        // (mark-only: header + open dropdown, no log flash; bench showed (0/0) frozen at the
        // boot value until a message arrived, 2026-12-14).
        ui_wake();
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
        // One field per slot, so `peripheral0=up(mtu=251) peripheral1=up(mtu=251)` — the phone and
        // the other board at the same time — is readable straight off the status line. The role
        // names are spelled out rather than derived so a run can be grepped for `peripheral1=up`.
        let (c0, p0, p1) = (
            LinkId::central(0),
            LinkId::peripheral(0),
            LinkId::peripheral(1),
        );
        p5!(
            "status t={}s clock={}(offset={}ms) links={} (peak={}) central0={}(mtu={}) peripheral0={}(mtu={}) peripheral1={}(mtu={}) free_peripheral_slots={} connects={} fails={} disconnects={} link_refused_full={} adv_seen={} adv_match={} linked_skips={} dial_only_skips={} dial_arb_skips={} gatt_writes={} gatt_bytes={} pkts_completed={} node(frames={} verified={} bad_signatures={} unverified={} sessions={} inflated={}) rx_frames={} tx(writes={} fragments={} announces={}) relay(parked={} forwarded={} dropped={}) heap_used={}/{}",
            start.elapsed().as_secs(),
            clock_state(),
            clock_offset_ms(),
            s.links,
            s.peak_links,
            up_word(s.slot_up[c0.index()]),
            s.slot_mtu[c0.index()],
            up_word(s.slot_up[p0.index()]),
            s.slot_mtu[p0.index()],
            up_word(s.slot_up[p1.index()]),
            s.slot_mtu[p1.index()],
            stats(|st| st.free_peripheral_slots()),
            s.connects,
            s.connect_failures,
            s.disconnects,
            s.link_refused_full,
            s.adv_reports,
            s.adv_matches,
            s.linked_skips,
            s.dial_only_skips,
            s.dial_arbitrated_skips,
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
