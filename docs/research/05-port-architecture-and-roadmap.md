# 05 — Port architecture, interoperability strategy and roadmap

This is the synthesis of `01`–`04`: what we build, on which board, against which
wire format, in which order, and what we deliberately leave out.

**State of the plan, 2026-12-13:** P0, P0.5, P1, P2 and the codec side of P4 are done
and recorded in `docs/bringup-log.md` §6; P3 (BLE dual role) is in flight; the P5
crate is written but not wired to the transport; P4's compressed-payload decision and
everything from P6 on is open. §3 keeps the per-phase state, `docs/STATUS.md` is the
day-to-day handoff, and `08` carries every classic-ESP32 delta from the S3 material
this document was first written against.

---

## 1. The three decisions that shape everything

### 1.1 Hardware: the board on the desk, identified before it is coded

**Resolved on hardware, 2026-12-12: classic ESP32 CYDs, no S3 — and this is the
only target the project develops for** (owner, same day). The
owner-confirmed "Sunton `ESP32-2432S028`-style board with an S3 module" was wrong;
`espflash board-info` reports **`esp32` revision v3.1, 4 MB flash, no PSRAM, USB-serial
bridge**. The project therefore targets the classic ESP32 (owner
decision, same day), and `08-classic-esp32-retarget.md` carries the consequences: no
PSRAM framebuffers (chunked writes only), BLE 4.2 with dual role as the top risk, UART0
logs, 4 MB flash. The S3 material below is kept as provenance only; it is not maintained.

What was left open by that decision — panel, touch controller, pin map — is **now
measured** on the board (`docs/bringup-log.md` §2–§4b, 2026-12-12, owner-run):

- panel: 240×320 colour TFT on 4-wire SPI (SCLK 14, MOSI 13, CS 15, DC 2, no reset
  line), driven by the generic init with INVOFF at **10 MHz**; primaries and the 5×7
  font are correct (P1). The controller *model* (ILI9341 vs ST7789) is still
  unidentified and nothing needs it yet.
- touch: **XPT2046, resistive, on its own SPI bus** (SPI3: SCLK 25, MOSI 32, MISO 39,
  CS 33, PENIRQ 36, no reset), not the capacitive I²C part the S3 variants use — no
  I²C device answered on 16/17 or 22/23.
- setup: **one board** (MAC `6c:c8:40:5c:54:fc`) plus a phone running the bitchat app. The
  phone is the only peer and the only reference implementation available. See
  `docs/bringup-log.md` §1.

The table below is kept as provenance for the branch that did not happen, i.e. what
"CYD with touch" means in the S3 family and the map to use *if* an S3 board ever
arrives. It is not maintained:

| Fact to confirm | Typical value | Reference design if it matches |
|---|---|---|
| flash / PSRAM | 16 MB + 8 MB octal (N16R8) | LCDWiki ES3C28P, Freenove FNK0104B, Waveshare 2.8" |
| panel | 240×320, ST7789 or ILI9341, SPI 4-wire | as above |
| touch | capacitive on I²C: FT6336 `0x38`, CST328 `0x1A`, CST820 `0x15` | LCDWiki/Freenove = FT6336; Waveshare = CST328 |
| USB | native USB-Serial-JTAG (VID `303a`) or CH340/CP210x bridge | bridge changes reset timing, not the app |

One constraint from identification still shapes the code: 240×320 RGB565 is 153.6 KB
per full frame, more than this part can spare (§2.1, `08` §3). The GPIO33–37
restriction in the S3 column only applies to octal-PSRAM parts and does not apply here.
Nothing is left to re-decide about the hardware: the answer was "the board on the
desk", so the README describes it as *identified on site*, not as a shopping
recommendation.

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
6. Conformance gate: upstream's `docs/wire-format-test-vectors.json`, vendored as
   `crates/bitchat-proto/tests/data/wire-format-test-vectors.json` so the gate runs
   offline and cannot drift, must decode and re-encode byte-identically before any
   device work counts as done. It does: `cargo test -p bitchat-proto --features
   selftest` is 81 host tests including the gate, and the same vectors are replayed on
   the board by `firmware/src/bin/p4.rs` (2026-12-13).

Where the C firmware remains the better reference: GATT discover/subscribe order,
MTU-508 rationale, connection-race tiebreak, stealth/monitor mode, cover traffic
and the shell-driven dissector (`04` §7).

### 1.3 Stack: `no_std` esp-hal + esp-radio + trouble, GUI as plain Rust drawing

`02` establishes that only the `no_std` path gives BLE central **and** peripheral
from one Rust codebase today, via `trouble-host` over the `esp-radio` HCI
controller. The pinned set that actually builds for `xtensa-esp32-none-elf`
(`Cargo.lock`, 2026-12-13): `esp-hal` 1.3.0, `esp-radio` 1.0.0-rc.0, `esp-rtos` 0.5.0,
`esp-alloc` 0.12.0, `trouble-host` 0.8.0, `embassy-executor` 0.10.0. GUI options were
compared and none is a clean win:

| Option | State | Verdict |
|---|---|---|
| Slint MCU backend | real S3 ports, but pins `esp-hal ~1.1.1` | revisit when it tracks 1.3 |
| LVGL via `lvgl` crate | binds LVGL 8.3.5, last release 2023 | usable but stale; not the first thing to debug |
| Custom immediate-mode UI on `embedded-graphics` + `mipidsi` | boring, ours | **what shipped**: `cyd-board` writes clipped rectangles and glyph runs straight to the panel. Neither `mipidsi` nor `embedded-graphics` is a dependency — a full-frame graphics API wants a framebuffer this part does not have (`08` §3) |

A 240×320 chat screen does not need a UI toolkit; it needs dirty rectangles, a
font, and predictable memory. Revisit a toolkit after BLE and protocol are solid.

## 2. Architecture

```
┌──────────────────────────────────────────────────────────────┐
│ firmware (bin, no_std)                                       │
│   UI (cyd-board::display + screens) ◄── touch driver         │
│   app state machine (screens, unread, compose)               │
└───────────────┬──────────────────────────────────────────────┘
                │ typed events / commands (channels)
┌───────────────▼──────────────────────────────────────────────┐
│ mesh engine (crates/bitchat-mesh)                            │
│   peer table · dedupe LRU · TTL/relay policy · fragment      │
│   reassembly · session manager (Noise XX per peer)           │
└───────────────┬──────────────────────────────────────────────┘
                │ framed packets (bytes)
┌───────────────▼──────────────────────────────────────────────┐
│ transport (trouble-host over esp-radio HCI)                  │
│   peripheral: advertise service UUID, accept writes+CCC      │
│   central: scan for service UUID, connect, discover, notify  │
└──────────────────────────────────────────────────────────────┘

┌──────────────────────── crates (pure, host-tested) ──────────┐
│ bitchat-proto: header/packet/TLV codec, padding, fragments   │
│ bitchat-mesh:  dedup, reassembly, peer table, relay decision │
│ bitchat-noise: XX handshake + transport (X25519/ChaChaPoly)  │
│ cyd-board:     pin map, display init, touch decode           │
└──────────────────────────────────────────────────────────────┘
```

Build decisions that constrain code (recorded so they are not relitigated):

- **Target is `xtensa-esp32-none-elf`, not `xtensa-esp32s3-none-elf`**: the board on
  the desk reports `esp32` rev v3.1 (4 MB flash, no PSRAM, bridge-chip USB, logs over
  UART0 at 115200). Everything S3-specific in this document — PSRAM framebuffers,
  BLE 5, USB-Serial-JTAG, the large memory budget — is retired; `08` records each one
  and what replaces it, and `docs/STATUS.md` keeps the decision itself.
- **Linker is `rust-lld`**, not the `xtensa-esp32-elf-gcc` driver the
  `esp-generate` scaffold assumes. rust-lld ships inside the esp toolchain (MabezDev
  LLVM fork) and links both Xtensa targets, so Xtensa binutils is not needed;
  gcc-driver flags (`-nostartfiles`, which lld rejects) must stay out of `rustflags`.
  Verified 2026-12-12: the P0 skeleton links and `espflash save-image` accepts the ELF.
- **`esp-println` needs `default-features = false`**: exactly one backend (`auto` |
  `jtag-serial` | `uart` | `no-op`) may be enabled; its build script panics otherwise.
- **`esp_hal::delay` was avoided at P0** because it sits behind esp-hal's `unstable`
  feature in 1.3.0. That feature is now on — not directly, but through the firmware's
  default `p3-ble` feature, which forwards `esp-hal/requires-unstable` because
  `esp-radio` 1.0.0-rc.0 gates the whole `BleConnector` API behind it. The P0/P1/P2
  demos still busy-wait on `Instant` by choice, not by constraint.

Rules that keep this debuggable:

- All four crates are `#![no_std]` and `cargo test`-able on the host
  (`cyd-board` behind its `hardware` feature). All wire-format and crypto correctness
  is proven off-target; `bitchat-mesh` is the same shape, one layer up.
- **Ed25519 is the one protocol dependency not in the tree yet.**
  `bitchat-proto::signing` builds the preimage a verifier must hash (TTL zeroed,
  signature and RSR flag stripped, payload as received), but nothing signs or verifies
  a signature, and `bitchat-mesh`'s node refuses to claim the signature flag on relay
  for that reason (`node.rs` test comment). Choosing the crate (`ed25519-dalek`
  `no_std`, or RustCrypto `ed25519` + `sha2`) and wiring it into announce + message
  signing is P5 work.
- The mesh engine owns *all* policy (dedupe, TTL, relay, rate limits); transports
  own none.
- The UI never touches packets; it consumes `PeerEvent`/`MessageEvent` and emits
  `Command` values.

### 2.1 Memory budget (classic ESP32: ~320 KB usable DRAM, **no PSRAM**)

**Provenance, before the numbers:** this table was written when the plan assumed an
S3 with 8 MB of octal PSRAM, and the left column still reads that way. The board on the
desk has **no PSRAM at all** — `espflash board-info` lists no PSRAM line
(`docs/bringup-log.md` §1) — so every row that would have spent PSRAM is void, and the
numbers below are a ceiling to check against, not a budget to spend from. The arithmetic
that actually governs the UI is in `08` §3; where the two disagree, `08` wins because it
was written against this part.

| Item | Budget | Note |
|---|---|---|
| Packet scratch buffers | 2 × 2048 B + 1 × 4096 B | TX serialise + RX reassembly; keep in internal RAM (DMA-friendly) |
| Noise sessions | 4 × ~400 B | one per link, plus 1 spare for a handshake in flight |
| Peer table | 8 slots (as implemented) ≈ 1 KB | nick ≤ 24 B, peer id, noise key, sign key, caps — `bitchat-mesh::peer`; upstream-scale 16 is the ceiling if DRAM allows |
| Dedupe LRU | 64 × 16 B = 1 KB | `bitchat-mesh::dedup`, 300 s window; upstream runs 1000 entries/5 min on iOS |
| Fragment reassembly | 4 concurrent, 4 KB frames | `bitchat-mesh::reassembly`; a peer claiming more gets `Error::TooLarge` before a byte is written |
| Display buffers | **0 B**: one 128-byte chunk | `cyd-board::display` streams clipped rectangles in 64-px (128-byte) runs; there is no line or stripe buffer, let alone a frame (`08` §3) |
| Message log (flash, #80 step 2) | 64 KB **flash** at `0x3F0000` (last 16 sectors of the 4 MB part), ~190 records of ≤ 512 B payload | `cyd-board::msglog` — a CRC'd, two-phase-commit ring; the app binary ends below `0xD3000`, so the tail is free (checked against the release ELF map, 2026-12-17). RAM cost at runtime is one ~320 B record encode + the append path; the boot scan holds a ~3 KB index and runs in `main` while the frame is shallow. Decided 2026-12-16 with the owner (step 2 + #79 budget) |
| Touch/UI state | < 4 KB | 5-sample median per axis plus the calibration span |
| PSRAM | ~~framebuffer spares, fonts, history log~~ | **does not exist on this board**: fonts are `const` in flash, history is a capped RAM ring |
| Ed25519 basepoint table | 30,720 B **flash** (`.rodata`, not DRAM) | `curve25519-dalek` u32 backend `fast` feature. Measured 2026-12-14 (#36): dropping it saves 39,824 B of ELF (~1 % of the 4 MB part) and host verify is only ~13 % slower without it (35.4 vs 40.9 µs, x86_64) — kept; on Xtensa the table is the faster path. Confirmed in `.rodata`, not `.data` |

The 153.6 KB full frame is why the driver is chunked rather than double-buffered;
`08` §3 has the arithmetic. The "~31 ms, ~28 fps at 40 MHz" figure from `02` §5.1 is
arithmetic for an S3-class bus: the driver that passed P1 and P2 on this board runs the
LCD at **10 MHz** (`firmware/src/bin/p1.rs`, `p2.rs`), so treat 40 MHz as unmeasured
headroom, not as the working clock.

## 3. Roadmap

Each phase has a hard acceptance test; nothing moves forward on "it seemed to
work". No durations: the risk profile (BLE stack churn, radio `unstable` feature)
makes estimates dishonest. The last column is state, not a plan — it is what
`docs/bringup-log.md` §6 records, and every "done" row there was run on the board
unless it says host-only.

| Phase | Deliverable | Done when | State 2026-12-13 |
|---|---|---|---|
| **P0 — Skeleton** | repo layout, `docker/` image builds, empty firmware blinks an LED and prints over UART0 (there is no USB-Serial-JTAG on this part) | a build flashes and its log appears in `espflash monitor` | **done** — flashed through the CH340 bridge, tick visible at 115200 |
| **P0.5 — Probe** | throwaway probe binary: `espflash board-info`, `lsusb`, I²C scan `0x08–0x77`, candidate panel inits, backlight pin sweep, XPT2046 presence | `docs/bringup-log.md` §1–§4b is filled in and the winning pins are recorded with evidence | **done** — pin map in §4b, touch identified as XPT2046 |
| **P1 — Display** | `cyd-board` with the confirmed pin map; solid colour fills, text, a 5×7 font | colours correct (no BGR swap), full-screen fill, clean text at the clock used | **done** — six bars in the right order, font readable, 10 MHz |
| **P2 — Touch** | XPT2046 driver (resistive, own SPI bus), rail filter + median, calibration derived from four corner taps | tap coordinates map to drawn buttons within tolerance; multi-touch ignored cleanly | **done** — 12/12 buttons, worst offset 13 px on 64 px targets |
| **P3 — BLE shape** | `trouble-host` peripheral advertising `F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C` with one notify/write characteristic; central scanning for the same UUID, both roles live at once | the bitchat app on a phone sees the service and connects; the negotiated ATT MTU is logged | **done on the board (2026-12-13)** — app connected as peripheral, ATT MTU 251, real packets received (`bringup-log.md` §6b); **two simultaneous links proven 2026-12-13** — two peripheral slots served at once, one to c1 and one to the phone (§6zc) |
| **P4 — Codec** | `bitchat-proto`: header, padding, TLV, fragments, Ed25519 sign/verify; golden-vector test suite | upstream `wire-format-test-vectors.json` round-trips byte-identically; a fuzz target runs on host | **done 2026-12-13** — 110 unit + 14 golden-vector tests, gate green; inflate on receive, never compress on send (decision recorded in `frame.rs`/`inflate.rs`), and the `0x21`/`0x04`/`0x23` payload codecs implemented and pinned to upstream `669d5ea1`; malformed-input coverage via the fuzz-lite suites — `bitchat-proto/tests/fuzz_lite.rs` + `bitchat-node/tests/fuzz_lite.rs` (#20) |
| **P5 — Identity & Noise** | `bitchat-noise` (XX + transport), X25519 static key in NVS, **Ed25519 signing** (not started), announce build/parse, Noise XX as initiator and responder | handshake completes against the stock app on the phone | **wired and proven on the board** — XX completes with the stock app and with the second board; DMs round-trip board↔board and board↔phone with delivered receipts; two peripheral slots at once (§6zc). Open: NVS identity, flooding policy, relay traffic |
| **P6 — Chat** | public channel send/receive with TTL relay, dedupe, peer list, message log in RAM; **channel selection** and **group chats** (owner requirement, 2026-12-13) | a stock iPhone running bitchat sees us in the peer list and messages round-trip with it. Channel selection: a public post carries its channel as a hashtag in the (raw UTF-8, signed) message text — `mesh #bluetooth` is the local mesh (`03` §6) — so sending means choosing the hashtag and receiving means parsing it out of the body to attribute the message to a channel; the app filters its chat by that hashtag. Group chats: `0x25 groupMessage` frames (cleartext group ID + ChaCha20-Poly1305 body, sender signature inside the ciphertext, `03` §6 [S35]) with the group key distributed over sessions as inner `0x06` invite / `0x07` key update; needs a ChaCha20-Poly1305 codec (reusable from `bitchat-noise`) and a small group-key table. Acceptance: a stock app in a shared group reads our group post, and our board posts into — and receives from — a hashtag channel the app has selected | in progress: public messages round-trip with the phone on the wire (`bringup-log.md` §6c–§6z); relay now testable with two boards; channels/groups not started |
| **P7 — UI** | screens: peer list, chat, compose, settings (nick, stealth, TTL), dissector view | usable with touch only, no serial console required | **first version done 2026-12-13** (`BITCHAT_UI=1` build of `p5`): peer list, message log, on-screen keyboard, SND = DM to tapped peer or public digest; settings screen and channel/group pickers remain |
| **P8 — Hardening** | rate limits, malformed-packet fuzzing, persistence (nick, identity, favourites), power measurement | fuzzer clean for a fixed corpus; idle current measured and documented | in progress 2026-12-14: fuzz-lite landed at proto + router level (#20 — 2,390 mutated/truncated cases per run, no panic, runs in CI as an ordinary test); rate limits and power measurement still open |

Both halves of the build are checked without a board: `.github/workflows/ci.yml` runs
the host tests and lints for the four crates in one job and builds + lints the ESP32
bins in another (green on GitHub as of `6dbe968`). It cannot flash; flashing stays a
human action on a desk with a board.

Deliberately deferred: Nostr (needs TLS + TCP + a lot of flash), courier
envelopes, prekey bundles, file transfer, voice frames, geohash board
posts. Groups moved into P6 by owner requirement (2026-12-13). The phase-4
codec should still *parse* unknown types and drop them.

## 4. Interoperability plan

Interop is the whole point, so test it early and cheaply:

1. **Monitor mode first.** Our firmware advertises nothing, scans, and prints
   decoded frames. One stock iPhone with bitchat tells us our parser is right
   before we transmit anything.
2. **Golden vectors per PR.** Any change to the codec runs the upstream vectors
   plus our own captured frames.
3. **One board, one phone, one link.** There is no second board and none is planned, so a
   relay (three nodes) or two simultaneous links cannot be tested at all: every acceptance
   run is the board against the bitchat app on the phone, and the design must work with a
   single link at a time (`docs/bringup-log.md` §6b).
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
| R1 | `esp-radio` BLE is behind `unstable` at `1.0.0-rc.0` and can change | build breaks under us | pin exact versions + `Cargo.lock`; the firmware already opts into `esp-hal/requires-unstable` for `BleConnector`; `esp-idf-svc` NimBLE as fallback |
| R2 | `trouble-host` dual-role is young (maintainer-confirmed, few shipping users) | no simultaneous central+peripheral | settle it with the P3 spike *before* protocol work depends on it (decision 0a); fallback: peripheral-only "terminal" mode or role time-slicing |
| R3 | Two connections, each with a Noise session and its buffers | DRAM pressure on a part with **no PSRAM** | budget in §2.1 checked against `08` §3; everything stays in internal RAM, and `esp-alloc`'s free heap is logged, not assumed |
| R4 | Upstream protocol keeps changing (two breaking changes in 2026) | wasted work | codec crate isolated + vectors; version-detect from `version` byte and drop unknown types gracefully |
| R5 | No maintained Rust GUI that tracks `esp-hal 1.3` | UI rework later | start with our own drawing layer; keep it behind a trait |
| R6 | Mechanical/electrical variance between "identical" CYD clones | wrong pins on a buyer's board | pin map behind a per-SKU feature flag in `cyd-board`; a bring-up log per board; the panel is functionally an ST7789 (RDDID reads garbage on these clones, `bringup-log.md` §6zq), so no panel-specific init is hard-coded from an ID read |
| R7 | Signature/Noise implementation bugs | silent non-interop, or worse | what exists: upstream's `NoiseTestVectors.json` plus cacophony/snow transcripts reproduced byte for byte in `bitchat-noise` host tests, and the upstream wire vectors in `bitchat-proto`. A `snow` differential cross-check is **still worth adding** — `snow` is not a dependency yet — and Ed25519 has no implementation at all (§2) |

## 6. Decisions still open

State as of 2026-12-13; `docs/STATUS.md` keeps the same list with the day-to-day
detail, and a decision moves here only once someone has to code around it.

1. **BLE dual role on the classic ESP32 controller — answered 2026-12-13.** The controller
   allows 2 ACLs; `p5` advertises and scans at once and now serves two peripheral connections
   simultaneously (one to c2, one to the phone), both with Noise sessions (`bringup-log.md`
   §6zc). Role time-slicing is not needed.
2. **Persistence** — NVS partition layout for identity, nickname, favourites, and the
   last N messages, on 4 MB of flash shared with the app.
3. **Ed25519** — which crate (`ed25519-dalek` with `no_std`, or RustCrypto `ed25519`)
   and where the static signing key lives. Nothing signs yet (§2); the preimage is
   already built and tested.
4. **Compressed payloads — answered 2026-12-13, both directions.** Decode yes
   (`crates/bitchat-proto/src/inflate.rs`, pinned by real zlib vectors): a stock app sends
   compressed handshake fragments. Emit no: the receiver must accept uncompressed frames
   anyway, and a compressor costs RAM the CYD does not have. Recorded in `frame.rs` /
   `inflate.rs`. The `0x21`/`0x04`/`0x23` payload codecs are implemented too (`STATUS.md` §4
   item 6).
5. **License files** — MIT/Apache-2.0 dual for our code; the C reference is
   BSD-3-Clause and upstream bitchat is Unlicense, so no copying obligation beyond
   attribution hygiene. Still no `LICENSE` in a repo that now has code.

Decided, recorded so they are not reopened: hardware (classic ESP32 CYD only, `08`),
wire format (upstream v2.x, §1.2), Noise implementation (hand-rolled `no_std` on
RustCrypto, not `snow`: the crate needs no allocator and already reproduces upstream's
vectors — `crates/bitchat-noise`), and the display path (chunked rectangles, no
framebuffer, `08` §3).

## 7. Sources

Everything here is derived from `01`–`04`; their source lists are authoritative.
Primary anchors used for this synthesis:

- Upstream protocol: <https://github.com/permissionlesstech/bitchat> — `WHITEPAPER.md` (v2.2.1), `localPackages/BitFoundation/Sources/BitFoundation/MessageType.swift`, `…/MessagePadding.swift`, `docs/wire-format-test-vectors.json`, `bitchat/Services/BLE/BLEService.swift`
- Reference C firmware: <https://github.com/hackerhouse-opensource/bitchat-esp32> (commit `db989cd`)
- Hardware: <https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display>, <https://www.waveshare.com/wiki/ESP32-S3-Touch-LCD-2.8>, <https://github.com/rzeldent/platformio-espressif32-sunton>
- Rust stack: <https://github.com/esp-rs/esp-hal>, <https://github.com/embassy-rs/trouble>, <https://github.com/almindor/mipidsi>, <https://github.com/slint-ui/slint>

What this document now also rests on, and where to re-check it:

- Board facts (chip, flash, PSRAM, pin map, touch calibration): `docs/bringup-log.md`
  §1–§4b, measured on the board 2026-12-12. It, not this file, is the authority.
- Phase state and the test counts quoted above: `docs/STATUS.md` and the crates
  themselves. The counts were re-measured on 2026-12-13 with
  `cargo +stable test -p <crate> --target <host>` (23 `cyd-board`, 70
  `bitchat-proto --features selftest`, 29 `bitchat-mesh`, 17 `bitchat-noise`).
- Pinned versions in §1.3: `Cargo.lock` in the working tree, read 2026-12-13.
- CI: `.github/workflows/ci.yml`, green on GitHub at `6dbe968`.
- The Noise vectors `bitchat-noise` reproduces are embedded in upstream's
  `bitchatTests/Noise/NoiseTestVectors.json`; the spec revision is Noise rev 34
  (2018-07-11), <https://noiseprotocol.org/noise.html>, fetched 2026-12-13.
