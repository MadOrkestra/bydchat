# 05 — Port architecture, interoperability strategy and roadmap

This is the synthesis of `01`–`04`: what we build, on which board, against which
wire format, in which order, and what we deliberately leave out.

---

## 1. The three decisions that shape everything

### 1.1 Hardware: the board on the desk, identified before it is coded

**Resolved on hardware, 2026-12-12: classic ESP32 CYDs, no S3 — and this is the
only target the project develops for** (owner, same day). The
owner-confirmed "Sunton `ESP32-2432S028`-style board with an S3 module" was wrong;
`espflash board-info` on both boards reports **`esp32` revision v3.1, 4 MB flash, no
PSRAM, USB-serial bridge**. The project therefore targets the classic ESP32 (owner
decision, same day), and `08-classic-esp32-retarget.md` carries the consequences: no
PSRAM framebuffers (stripes only), BLE 4.2 with dual role as the top risk, UART0 logs,
4 MB flash. The S3 material below is kept as provenance only; it is not maintained.

What remains is **identification** of the panel and touch controller, because the
classic CYD label still covers ILI9341 vs ST7789 and XPT2046 vs an I²C capacitive
controller, wired to different pins.

Procedure: `01-hardware-esp32s3-cyd-touch.md` §10 (eleven steps, no soldering,
about an hour), results recorded in `docs/bringup-log.md`. Expected shape of an S3
2.8" board in this class, useful as a checklist rather than as truth:

| Fact to confirm | Typical value | Reference design if it matches |
|---|---|---|
| flash / PSRAM | 16 MB + 8 MB octal (N16R8) | LCDWiki ES3C28P, Freenove FNK0104B, Waveshare 2.8" |
| panel | 240×320, ST7789 or ILI9341, SPI 4-wire | as above |
| touch | capacitive on I²C: FT6336 `0x38`, CST328 `0x1A`, CST820 `0x15` | LCDWiki/Freenove = FT6336; Waveshare = CST328 |
| USB | native USB-Serial-JTAG (VID `303a`) or CH340/CP210x bridge | bridge changes reset timing, not the app |

Two constraints survive identification and shape the code either way: 240×320
RGB565 is 153.6 KB per full frame (see §2.1), and GPIO33–37 are unavailable on
octal-PSRAM parts. If the board turns out to be the classic-ESP32 CYD rather than
an S3 (4 MB flash, no PSRAM, BLE 4.2), the project still runs but loses the GUI
headroom — that is the one case worth re-deciding the hardware.

Consequence for the README: it describes "bitchat on a cheap touch terminal" and
names the board as *identified on site*, not as a shopping recommendation.

### 1.2 Wire format: implement upstream v2.x, not the ESP32-C6 firmware's dialect

`04` shows the reference C firmware uses `0x01 = message`, `0x02 = ack`,
`0x03 = read receipt`, random 8-byte sender IDs, uptime timestamps, no Ed25519
signature and 256/512/1024/2048 padding for every packet type. Upstream
`permissionlesstech/bitchat` (v2.2.1, 2026-12-10) uses:

| Wire value | Meaning |
|---|---|
| `0x01` | `announce` (nickname + Noise static key + Ed25519 key + neighbours + caps) |
| `0x02` | public `message` |
| `0x03` | `leave` |
| `0x04` | `courierEnvelope` |
| `0x10` / `0x11` | `noiseHandshake` / `noiseEncrypted` |
| `0x20` | `fragment` |
| `0x21`,`0x22`,`0x23`,`0x24`,`0x25`,`0x26`,`0x27`,`0x28`,`0x29`,`0x2C` | sync, file, board, prekey, group, ping, pong, nostr carrier, voice, announceV2 |

Decisions that follow, all testable against golden vectors:

1. **Peer ID = first 8 bytes of SHA-256(Noise static public key)**, stable across
   reboots, persisted in NVS. Not random per packet.
2. **Timestamps are UNIX ms**, big-endian; freshness windows are enforced.
3. **Padding is a 256-byte stride** `{256, 512, 768, …, 2048}`, PKCS#7 with pad
   byte = pad length, applied to **Noise frames only**.
4. **Ed25519 signatures on public packets**, over upstream's padded signing
   preimage (which excludes TTL so relays can decrement it).
5. **Fragment format** follows upstream (`0x20`, fragment ID + index/total), not
   the C firmware's `{total_size, count, index, message_id}` struct.
6. Conformance gate: `docs/wire-format-test-vectors.json` from upstream must
   decode and re-encode byte-identically before any device work counts as done.

Where the C firmware remains the better reference: GATT discover/subscribe order,
MTU-508 rationale, connection-race tiebreak, stealth/monitor mode, cover traffic
and the shell-driven dissector (`04` §7).

### 1.3 Stack: `no_std` esp-hal + esp-radio + trouble, GUI as plain Rust drawing

`02` establishes that only the `no_std` path gives BLE central **and** peripheral
from one Rust codebase today, via `trouble-host` over the `esp-radio` HCI
controller. GUI options were compared and none is a clean win:

| Option | State | Verdict |
|---|---|---|
| Slint MCU backend | real S3 ports, but pins `esp-hal ~1.1.1` | revisit when it tracks 1.3 |
| LVGL via `lvgl` crate | binds LVGL 8.3.5, last release 2023 | usable but stale; not the first thing to debug |
| Custom immediate-mode UI on `embedded-graphics` + `mipidsi` | boring, ours | **start here**: a chat list, a compose bar, a status line |

A 240×320 chat screen does not need a UI toolkit; it needs dirty rectangles, a
font, and predictable memory. Revisit a toolkit after BLE and protocol are solid.

## 2. Architecture

```
┌──────────────────────────────────────────────────────────────┐
│ firmware (bin, no_std)                                       │
│   UI (embedded-graphics)  ◄── input events ── touch driver    │
│   app state machine (screens, unread, compose)                │
└───────────────┬──────────────────────────────────────────────┘
                │ typed events / commands (channels)
┌───────────────▼──────────────────────────────────────────────┐
│ mesh engine                                                  │
│   peer table · dedupe LRU · TTL/relay policy · fragment      │
│   reassembly · session manager (Noise XX per peer)            │
└───────────────┬──────────────────────────────────────────────┘
                │ framed packets (bytes)
┌───────────────▼──────────────────────────────────────────────┐
│ transport (trouble-host over esp-radio HCI)                  │
│   peripheral: advertise service UUID, accept writes+CCC       │
│   central: scan for service UUID, connect, discover, notify   │
└──────────────────────────────────────────────────────────────┘

┌──────────────────────── crates (pure, host-tested) ──────────┐
│ bitchat-proto: header/packet/TLV codec, padding, fragments    │
│ bitchat-noise: Noise XX (X25519/ChaChaPoly/SHA-256) + Ed25519 │
│ cyd-board:     pin map, display init, touch decode            │
└──────────────────────────────────────────────────────────────┘
```

Build decisions that constrain code (recorded so they are not relitigated):

- **Target is `xtensa-esp32-none-elf`, not `xtensa-esp32s3-none-elf`**: the board on
  the desk reports `esp32` rev v3.1 (4 MB flash, no PSRAM, bridge-chip USB, logs over
  UART0 at 115200). Everything S3-specific in this document — PSRAM framebuffers,
  BLE 5, USB-Serial-JTAG, the large memory budget — is hypothesis until an S3 board
  exists (see `docs/STATUS.md` §4 decision 0).
- **Linker is `rust-lld`**, not the `xtensa-esp32-elf-gcc` driver the
  `esp-generate` scaffold assumes. rust-lld ships inside the esp toolchain (MabezDev
  LLVM fork) and links both Xtensa targets, so Xtensa binutils is not needed;
  gcc-driver flags (`-nostartfiles`, which lld rejects) must stay out of `rustflags`.
  Verified 2026-12-12: the P0 skeleton links and `espflash save-image` accepts the ELF.
- **`esp-println` needs `default-features = false`**: exactly one backend (`auto` |
  `jtag-serial` | `uart` | `no-op`) may be enabled; its build script panics otherwise.
- **`esp_hal::delay` is behind esp-hal's `unstable` feature** in 1.3.0, so P0
  busy-waits on `Instant` rather than taking `unstable` this early.

Rules that keep this debuggable:

- `bitchat-proto` and `bitchat-noise` are `#![no_std]` but `cargo test`-able on
  the host behind a `std` feature. All wire-format and crypto correctness is
  proven off-target.
- The mesh engine owns *all* policy (dedupe, TTL, relay, rate limits); transports
  own none.
- The UI never touches packets; it consumes `PeerEvent`/`MessageEvent` and emits
  `Command` values.

### 2.1 Memory budget (classic ESP32: ~320 KB usable DRAM, **no PSRAM**)

| Item | Budget | Note |
|---|---|---|
| Packet scratch buffers | 2 × 2048 B + 1 × 4096 B | TX serialise + RX reassembly; keep in internal RAM (DMA-friendly) |
| Noise sessions | 4 × ~400 B | one per link, plus 1 spare for a handshake in flight |
| Peer table | 16 × (8 + 32 + 32 + 32 + counters) ≈ 2 KB | nick, peer id, noise key, sign key |
| Dedupe LRU | 256 × 32 B ≈ 8 KB | upstream uses 1000 entries/5 min on iOS; we start smaller |
| Display buffers | 2 × 240×40 RGB565 = 38 KB | partial-stripe drawing; full frame is 153.6 KB and **cannot** be buffered on this part (`08` §3) |
| Touch/UI state | < 4 KB | |
| PSRAM | ~~framebuffer spares, fonts, history log~~ | **does not exist on this board**: fonts go in flash, history is a capped RAM ring |

Full-frame 320×240 RGB565 over 40 MHz SPI is ~31 ms before overhead, ~28 fps
(`02` §5.1). Stripe updates of a chat list change far less than that.

## 3. Roadmap

Each phase has a hard acceptance test; nothing moves forward on "it seemed to
work". No durations: the risk profile (BLE stack churn, radio `unstable` feature)
makes estimates dishonest.

| Phase | Deliverable | Done when |
|---|---|---|
| **P0 — Skeleton** | repo layout, `docker/` image builds, empty firmware blinks an LED and prints over USB-Serial-JTAG | `docker compose run --rm dev` builds and flashes a binary whose log appears in `espflash monitor` |
| **P0.5 — Probe** | throwaway probe binary: `espflash board-info`, `lsusb`, I²C scan `0x08–0x77`, candidate A and B panel inits, backlight pin sweep | `docs/bringup-log.md` §1–§4 is filled in and the winning pin candidate is recorded with evidence |
| **P1 — Display** | `cyd-board` with the confirmed pin map; solid colour fills, text, a 5×7 font | colours correct (no BGR swap), full-screen fill, no tearing at 40 MHz |
| **P2 — Touch** | CST328/FT6336 driver, calibration if needed, tap→event | tap coordinates map to drawn buttons within tolerance; multi-touch ignored cleanly |
| **P3 — BLE shape** | `trouble-host` peripheral advertising `F47B5E2D-…-8E1D2C3A4B5C` with one notify/write characteristic; central scanning for the same UUID | a phone shows the service; two boards connect to each other; MTU negotiation logged |
| **P4 — Codec** | `bitchat-proto`: header, padding, TLV, fragments; golden-vector test suite | upstream `wire-format-test-vectors.json` round-trips byte-identically; fuzz target runs on host |
| **P5 — Identity & Noise** | `bitchat-noise`, X25519 static key in NVS, Ed25519 signing, announce build/parse, Noise XX as initiator and responder | handshake completes against a second board and (ideally) against a stock app in monitor mode |
| **P6 — Chat** | public channel send/receive with TTL relay, dedupe, peer list, message log in RAM | two boards exchange messages through a third as relay; a stock iPhone running bitchat sees us in the peer list |
| **P7 — UI** | screens: peer list, chat, compose, settings (nick, stealth, TTL), dissector view | usable with touch only, no serial console required |
| **P8 — Hardening** | rate limits, malformed-packet fuzzing, persistence (nick, identity, favourites), power measurement | fuzzer clean for a fixed corpus; idle current measured and documented |

Deliberately deferred: Nostr (needs TLS + TCP + a lot of flash), courier
envelopes, prekey bundles, groups, file transfer, voice frames, geohash board
posts. The phase-4 codec should still *parse* unknown types and drop them.

## 4. Interoperability plan

Interop is the whole point, so test it early and cheaply:

1. **Monitor mode first.** Our firmware advertises nothing, scans, and prints
   decoded frames. One stock iPhone with bitchat tells us our parser is right
   before we transmit anything.
2. **Golden vectors per PR.** Any change to the codec runs the upstream vectors
   plus our own captured frames.
3. **Two boards minimum** in CI-adjacent manual runs: A↔B direct, A↔C↔B relay.
   **Status 2026-12-12: two boards exist** — both classic ESP32 CYD (see
   `docs/bringup-log.md` §1), so the direct-link case is testable as soon as P3 lands;
   the three-node relay case needs a third board or a stock phone in monitor mode.
4. **A stock peer is the judge**, not our own firmware: if iOS does not render our
   message, we are wrong, whatever our logs say.

Known interop hazards to design for now: iOS connects as a central and expects
`notify + writeWithoutResponse`; the advertisement carries **only** the service
UUID (no nickname), so identity must come from an announce packet; MTU is not
guaranteed (fragment at 469 bytes, not 508); relay TTL decrement must not
invalidate signatures.

## 5. Risk register

| # | Risk | Impact | Mitigation |
|---|---|---|---|
| R1 | `esp-radio` BLE is behind `unstable` at `1.0.0-rc.0` and can change | build breaks under us | pin exact versions + `Cargo.lock`; vendor-patch if needed; `esp-idf-svc` NimBLE as fallback |
| R2 | `trouble-host` dual-role is young (maintainer-confirmed, few shipping users) | no simultaneous central+peripheral | prove P3 in week one before writing protocol code; fallback: peripheral-only "terminal" mode |
| R3 | Two connections each with a Noise session + 2 KB buffers | SRAM pressure on 512 KB | budget in §2.1; keep buffers in internal RAM, everything else in PSRAM |
| R4 | Upstream protocol keeps changing (two breaking changes in 2026) | wasted work | codec crate isolated + vectors; version-detect from `version` byte and drop unknown types gracefully |
| R5 | No maintained Rust GUI that tracks `esp-hal 1.3` | UI rework later | start with our own drawing layer; keep it behind a trait |
| R6 | Mechanical/electrical variance between "identical" CYD clones | wrong pins on a buyer's board | pin map in `cyd-board` behind a feature flag per SKU; bring-up log per board |
| R7 | Signature/Noise implementation bugs | silent non-interop, or worse | `snow` (alloc) cross-check in host tests, RustCrypto for the device build, differential tests against upstream vectors |

## 6. Decisions still open

1. **Board identity** — run `01` §10 against the board on hand and fill in
   `docs/bringup-log.md`; the pin map ships as a per-SKU feature flag either way.
   Until step 7 of the procedure (panel init) passes, no display code counts as
   done.
2. **Noise implementation** — `snow` (battle-tested, needs `alloc`) vs a hand-rolled
   `no_std` state machine on RustCrypto (no alloc, more of our own bugs). Proposal:
   `snow` behind `alloc` first, revisit only if memory forces it.
3. **Persistence** — NVS partition layout for identity, nickname, favourites,
   and the last N messages.
4. **License** — MIT/Apache-2.0 dual for our code; note that the C reference is
   BSD-3-Clause and upstream bitchat is Unlicense, so no copying obligation
   beyond attribution hygiene.

## 7. Sources

Everything here is derived from `01`–`04`; their source lists are authoritative.
Primary anchors used for this synthesis:

- Upstream protocol: <https://github.com/permissionlesstech/bitchat> — `WHITEPAPER.md` (v2.2.1), `localPackages/BitFoundation/Sources/BitFoundation/MessageType.swift`, `…/MessagePadding.swift`, `docs/wire-format-test-vectors.json`, `bitchat/Services/BLE/BLEService.swift`
- Reference C firmware: <https://github.com/hackerhouse-opensource/bitchat-esp32> (commit `db989cd`)
- Hardware: <https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display>, <https://www.waveshare.com/wiki/ESP32-S3-Touch-LCD-2.8>, <https://github.com/rzeldent/platformio-espressif32-sunton>
- Rust stack: <https://github.com/esp-rs/esp-hal>, <https://github.com/embassy-rs/trouble>, <https://github.com/almindor/mipidsi>, <https://github.com/slint-ui/slint>
