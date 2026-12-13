# 08 — Retarget: the board is a classic ESP32, not an ESP32-S3

**Written 2026-12-12**, after the first `espflash board-info` run on the real hardware.
**Updated 2026-12-13**: what §5 called a vendor hypothesis is now measured, four crates
exist, and P0/P0.5/P1/P2 plus the codec half of P4 are done (`docs/STATUS.md`); P3 is
in flight. The S3-specific rows below are still marked as retired rather than deleted,
because `01`, `02` and `05` keep their S3 reasoning as provenance and someone will
eventually ask why it does not apply.

Supersedes the hardware assumptions in `01`, `02` and `05` — those documents stay as
written, because their reasoning and sources are still the best available; what changes
is which row of each table applies.

## 0. The observation that forced this

`espflash board-info` says:

```
Chip type:         esp32 (revision v3.1)
Crystal frequency: 40 MHz
Flash size:        4MB
Features:          WiFi, BT, Dual Core, 240MHz, VRef calibration in efuse, Coding Scheme None
MAC address:       6c:c8:40:5c:54:fc
```

No PSRAM line, no `esp32s3`, BLE 4.2, and the port is a USB-serial bridge
(`/dev/cu.usbserial-21440` — a CH340 string that says nothing about the device, so
confirm the MAC before flashing). Full `board-info` output and how each row was
confirmed: `docs/bringup-log.md` §1.

Owner decision the same day, and final: **develop for this board only** — the classic
ESP32 CYD with touch. Not "support both chips", not "until an S3 arrives". One target,
one CI job, one board. Its peer for every interop test is a phone running the official
bitchat app; there is no second node, so a relay is not testable and no design may
require two links at once.

## 1. What survives, what changes

| Assumption in `01`/`02`/`05` | Verdict |
|---|---|
| `no_std` esp-hal stack, `linker = "rust-lld"`, one Rust binary | **survives** — verified: the firmware builds and links for `xtensa-esp32-none-elf`, and flashed (P0) |
| Wire format = upstream v2.x, conformance on golden vectors | **survives**, it was never hardware-dependent — the gate passes, 80 host tests |
| `trouble-host` central + peripheral in one process | **survives as a goal**, but is the top risk on this chip (§4) |
| `mipidsi` + `embedded-graphics` | **dies in practice**: both want a framebuffer. `cyd-board` writes clipped rectangles itself (§3) |
| 512 KB SRAM + 8 MB octal PSRAM, 153 KB framebuffers | **dies** — no PSRAM: chunked writes only (§3) |
| BLE 5 (extended advertising, 2M PHY) | **dies** — BLE 4.2 only (§4) |
| native USB-Serial-JTAG logs | **dies** — UART0 at 115200 through the CH340 bridge |
| 16 MB flash for fonts/history | **dies** — 4 MB, and one app partition |
| `esp-hal` feature `esp32s3`, target `xtensa-esp32s3-none-elf` | replaced by `esp32` / `xtensa-esp32-none-elf`; the firmware also enables esp-hal's `unstable` (needed for BLE) |

## 2. The chip, for planning purposes

**Observed (trust):** revision v3.1, dual core, 240 MHz max, 4 MB flash, no PSRAM,
WiFi + BT (BLE 4.2), no flash encryption or secure boot, MACs as above.

**Datasheet claims, not fetched here (UNVERIFIED — check before they constrain code):**
520 KB on-chip SRAM of which roughly 320 KB is DRAM available to the application,
ESP32-D0WD-V3 core, Bluetooth 4.2 with BR/EDR *and* BLE, a single 2.4 GHz radio shared
with WiFi. The ~320 KB figure is what `05` §2.1 budgets against; nothing on this board
has yet measured free heap with the radio up (§4).

The 4 MB flash is not a problem for this firmware: `espflash save-image --chip esp32
--flash-size 4mb` puts `bitchat-cyd` at 85,312 B and the P3 BLE spike (the biggest
binary so far) at 355,344 B, against a 4,128,768-byte app partition — 2.07 % and
8.61 % (measured 2026-12-13). What 4 MB limits is fonts, message history and any OTA
scheme, not the protocol code.

## 3. Memory: chunks, not framebuffers

`05` §2.1 assumed a PSRAM lab; the first version of this section proposed horizontal
stripes. What shipped is smaller than a stripe: `cyd-board::display` streams **clipped
rectangles in 64-px (128-byte) runs** from a stack buffer, and keeps no frame, line or
stripe buffer at all. The arithmetic that makes that the right call:

| Item | Bytes |
|---|---|
| Full frame, 240×320 RGB565 | 153,600 |
| One 40-row stripe (not allocated — for comparison) | 19,200 |
| One 128-byte chunk (**what the driver actually holds**) | 128 |
| `05` §2.1 packet scratch (2×2048 + 4096) | 8,192 |
| `bitchat-mesh` dedup table (64 × 16-byte key) | 1,024 |
| `bitchat-mesh` peer table (8 slots, nick ≤ 24 B) | ~800 |
| `bitchat-mesh` reassembly bound (4 concurrent × 4 KB ceiling) | up to 16,384 of caller scratch |

Consequences that constrain code from now on:

1. No full-screen graphics API: the driver takes rectangle windows, and an animated
   region is redrawn in place (visible as you watch — that is the trade).
2. Fonts: `cyd-board::font` is one 5×7 bitmap, written as rows of `#`/`.` and converted
   to column bitmaps at compile time (a wrong-width row fails the build). It covers
   space, `0`–`9`, `A`–`Z` and `: - .` only; lowercase waits for a real font file in the
   UI phase. It is `const` in flash, never in RAM.
3. Message history: a few hundred bytes per message, capped by a fixed ring buffer,
   not by "we have PSRAM".
4. BLE controller heap, the reassembly scratch and the UI all compete for the same
   DRAM. Measure, do not guess (`esp-alloc`), and record it in `bringup-log` §5 — that
   measurement has not been taken yet (§4).

## 4. BLE: supported, but dual role is the risk to retire first

Evidence that BLE exists for this chip in our stack: `esp-radio 1.0.0-rc.0`'s `ble`
feature pulls `esp-wifi-sys-esp32?/bt` alongside the S3/C-series variants (read from the
crate's `Cargo.toml`, 2026-12-12), and the workspace pins `esp-radio` 1.0.0-rc.0 with
`features = ["esp32", "ble", "unstable"]` behind the firmware's default `p3-ble` feature
(`firmware/Cargo.toml`, 2026-12-13). `firmware/src/bin/p3.rs` **builds** — it is a
default bin since `7c3ed2b`, and a plain `cargo +esp build --release` here produced all
six binaries — so the open question is no longer whether the code compiles, it is what
the controller does when it runs. That has not happened yet: no flash, no log.

One hazard worth knowing before touching the dependency set: `esp-radio`'s `ble`
feature depends on `bt-hci ^0.9` while `trouble-host` 0.8 depends on `bt-hci ^0.10`, so
`Cargo.lock` carries **two** `bt-hci` versions (0.9.0 and 0.10.1). Our code only uses
0.10.1; the controller side implements esp-radio's 0.9 trait set plus
`bt-hci-transport` 0.1's `Transport`. That is legal, not a bug — but a version bump of
either side can break the bridge, so pin both.

Open, and deliberately not guessed:

| Question | Why it matters | How to settle it |
|---|---|---|
| Can the controller hold **central + peripheral** links at once? | bitchat is simultaneous peer and scanner; if not, we must time-slice roles and accept latency | P3 spike: one board advertises while scanning and connecting to the other, log both links |
| How many concurrent links? (ESP-IDF's BTDM default is often 3, UNVERIFIED) | mesh fan-out, relay duty | same spike, third board or a phone |
| Legacy advertising enough? | bitchat advertises a 128-bit service UUID; 3 (flags) + 18 (UUID) = 21 bytes fits the 31-byte legacy payload | P3: does a stock phone see the service? |
| MTU / data-length negotiation | `04` §7 documents the C port's MTU-508 rationale; ESP32 supports DLE, but the negotiated value must be logged, not assumed | P3: log the negotiated MTU on both sides (`p3` already reads `Connection::att_mtu`) |
| Free DRAM with the radio up | §3 is arithmetic until someone logs `esp-alloc`'s free heap on target | P3 status line, then `bringup-log` §5 |

If dual role turns out to be impossible on this controller, the fallback is
**role time-slicing** (advertise for N seconds, scan for M seconds), which is
wire-compatible but adds discovery latency — a product decision, not a protocol one.

## 5. Display and touch: measured, not hypothesised

`docs/bringup-log.md` §4b is the authority. What was a "vendor-derived hypothesis" on
2026-12-12 is now measured on the board:

| Signal | GPIO | Confidence |
|---|---|---|
| LCD SCLK / MOSI / CS / DC | 14 / 13 / 15 / 2 | confirmed — the panel draws through them |
| LCD reset | none used | software reset (0x01) was enough |
| LCD backlight | 21, active high | **inferred** from a two-candidate sweep (21 lit, 27 did not); pin-level attribution not reported |
| Touch (XPT2046, SPI3) | SCLK 25 / MOSI 32 / MISO 39 / CS 33 / PENIRQ 36 | confirmed — plausible ADC values, PENIRQ moves on touch |
| Touch reset | none | probe never drove one |
| Discrete LED | 4 | P0 heartbeat, owner-observed |

Panel: 240×320, 4-wire SPI, `Config::inverted = false` (INVOFF) with MADCTL 0x48 gives
correct colours and readable text — the generic init, no model-specific sequence. The
**controller model is still unidentified** (no ID register read) and nothing needs it.
The SPI clock that passed P1 and P2 is **10 MHz** (`firmware/src/bin/p1.rs`, `p2.rs`),
not the 40 MHz `02` assumed; treat higher clocks as unmeasured headroom.

Touch is resistive, single-point, and calibrated from four corner taps rather than
assumed: `x_min=549 x_max=3519 y_min=495 y_max=3390 x_at=(216,24) y_at=(24,296)
swap=false invert_x=true invert_y=false` — raw x counts *down* to the right.
Acceptance: **12/12 buttons hit on a 3×4 grid of 64 px targets, worst offset from a
button centre 13 px** (`bringup-log` §3). Raw samples do reach the rails, so the driver
rejects rail values and takes a median of five before anything else sees them.

Unchanged by the chip: P1's acceptance test (correct colours, full-screen fill, clean
text) and P2's (tap coordinates map to drawn buttons).

## 6. Toolchain deltas (all already in the repo)

| File | Value | Note |
|---|---|---|
| `.cargo/config.toml` | `target = "xtensa-esp32-none-elf"`, `linker = "rust-lld"`, `build-std = ["core", "alloc"]`, `runner = "espflash flash --monitor --chip esp32"` | rust-lld from the esp toolchain links both Xtensa targets; no gcc/binutils needed. `alloc` joined the list with P3 (the BLE stack links it), so no `-Z build-std` is ever needed on the command line |
| `rust-toolchain.toml` | `channel = "esp"` (rustc 1.100.0-nightly) | plain `cargo` resolves the fork through the rustup shim; no `+esp` needed |
| `firmware/Cargo.toml` | `esp-hal` 1.3.0 feature `esp32`; `esp-bootloader-esp-idf` 0.7.0 `esp32`; `esp-println` 0.18.0 backend `uart`; default feature `p3-ble` | `uart` because there is no USB-Serial-JTAG; 115200 matches `espflash monitor`. `p3-ble` is what turns on `esp-hal/unstable` (via `requires-unstable`) and pulls the whole BLE stack, so `--no-default-features` is the way to build without `alloc` |
| `firmware/Cargo.toml` (P3 deps, all optional) | `esp-radio` 1.0.0-rc.0, `esp-rtos` 0.5.0, `esp-alloc` 0.12.0, `trouble-host` 0.8.0, `embassy-executor` 0.10.0, `bt-hci` 0.10.1, `bt-hci-transport` 0.1.0, `esp-sync` 0.4.0, `static_cell` 2.1.1 | enabled by `p3-ble`; compiled into every build, linked only into `p3` |
| `dev.sh`, `flash-host.sh` | ELF path `target/xtensa-esp32-none-elf/release/<bin>` (`/target/…` inside the container) | `ELF_REL=` picks a bin |
| `espflash` | `--chip esp32`, 4 MB partition table assumed until `flash_id`/board marking says otherwise | `save-image --flash-size 4mb` accepts the image |

`espup install --targets esp32s3` (in `docker/Dockerfile`) still installs a toolchain
that builds `esp32`: the Xtensa Rust fork is one toolchain for all Xtensa chips, and
`rust-src` provides `core` for `xtensa-esp32-none-elf` too. Verified by building.

## 7. Phase-by-phase delta

State on 2026-12-13; `05` §3 has the acceptance criteria, `docs/STATUS.md` the next
actions.

| Phase | Change |
|---|---|
| **P0** | **Done on hardware**: builds, links, clippy clean, 85 KB image accepted for a 4 MB table, flashed through the CH340 bridge, tick on UART0 at 115200. |
| **P0.5 probe** | **Done.** Targeted `esp32`, swept one candidate map, added the "measure free DRAM" step to a later phase (it needs the allocator, i.e. P3). |
| **P1 display** | **Done.** Chunked drawing from the first commit, 10 MHz — the SPI clock ceiling above that is still unmeasured. |
| **P2 touch** | **Done.** XPT2046 on its own SPI bus rather than an I²C controller; calibration derived from tapped pixels, rail filter + median in host tests. |
| **P3 BLE** | Spike (`firmware/src/bin/p3.rs`) **run once on the board, 2026-12-13**: stack boots, advertises + scans at once, the phone's bitchat app connects as the peripheral link, ATT MTU 251, real packets received (`docs/bringup-log.md` §6b). Two links at once is untestable here. |
| **P4 codec** | **Done except the compressed-payload decision** — 80 host tests including the upstream gate and Ed25519 sign/verify; `p4` replays eleven cases on the target once the owner runs it. |
| **P5 Noise** | `bitchat-noise` written and host-tested (17 tests, upstream vectors byte for byte) but **not wired** to node/transport. Ed25519 signing/verification exists in `bitchat-proto::ed25519` (host-verified against an OpenSSL-produced signature), not yet wired into the node either. |
| **P6 chat** | Not started. `bitchat-mesh` already holds the host-tested policy half (dedup, reassembly, peer table, relay decision). Acceptance is the board ↔ the bitchat app on the phone; relaying needs a second node and cannot be exercised here. |
| **P7 UI** | Not started. No PSRAM: no images, no per-message widgets; text and rectangles only, redrawn in place. |
| **P8 hardening** | Not started. Add "free DRAM after 1 h with BLE up" to the measurements. |

## 8. Risks, in the order they should be retired

1. **Dual role on ESP32's controller** (§4) — if it fails, the architecture changes.
2. **DRAM exhaustion** once BLE + reassembly + history coexist — still arithmetic, not
   a measurement (§4, last row).
3. **Panel model / backlight pin** — the pin map is confirmed except that the backlight
   pin is inferred (21) and the controller model is unknown. Neither blocks the UI;
   both would bite a panel-specific init.
4. **BLE 4.2 throughput** for file/voice features — deferred anyway.
5. **4 MB flash** if we ever want OTA both-slot updates (a single app slot is fine now).

## 9. UNVERIFIED list for this document

- 520 KB SRAM / ~320 KB application DRAM, ESP32-D0WD-V3 part number, BLE 4.2 with
  BR/EDR, single shared 2.4 GHz radio — Espressif datasheet claims not fetched here.
  (BLE 4.2 itself is repeated in `bringup-log` §1 from the owner's `board-info` run;
  the SRAM split is not measured.)
- Maximum simultaneous BLE links and dual-role behaviour of the `esp-radio` controller
  on `esp32`; free DRAM with the radio up.
- Panel controller model (ILI9341 vs ST7789). Whether touch is resistive XPT2046 is
  **no longer** on this list — it is measured.
- Whether `espflash`'s default partition table is the layout we want: on a 4 MB part it
  gives a 4,128,768-byte app partition (measured), but whether the remaining space is
  split the way NVS + identity + a future OTA slot would need is unchecked.
- Whether `firmware/src/bin/p3.rs` holds two links at once — it runs (2026-12-13), but
  one board and one phone give one link, so the link-count question stays open forever
  unless a second peer appears. See §4.

## 10. Evidence used

- `espflash board-info`, pasted in §0 (`docs/bringup-log.md` §1, owner run, 2026-12-12).
- `esp-radio 1.0.0-rc.0` `Cargo.toml` feature graph (`ble` → `esp-wifi-sys-esp32?/bt`),
  read from the extracted crate in `.research/esp-hal/` on 2026-12-12; the pinned
  feature set is visible in `firmware/Cargo.toml` and `Cargo.lock`.
- Measured pin map, touch calibration and the 12/12 acceptance run:
  `docs/bringup-log.md` §2–§4b, the board, 2026-12-12.
- Memory and clock facts: `crates/cyd-board/src/{display,geom,touch}.rs`,
  `crates/bitchat-mesh/src/*.rs` (the capacities in §3 are those constants),
  `firmware/src/bin/{p1,p2}.rs` (10 MHz LCD, 1 MHz touch).
- Build/link/clippy/image results for `xtensa-esp32-none-elf`: `docs/STATUS.md` §3;
  `.github/workflows/ci.yml` (green at `6dbe968`); and `cargo +esp build --release` run
  in this sandbox on 2026-12-13, which produced all six bins including `p3`.
- `01` for the CYD family map and the classic-CYD pin table; `02` for the stack
  reasoning; `05` for the budget arithmetic this document reuses.
