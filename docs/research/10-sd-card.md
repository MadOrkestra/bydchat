# 10 — Adding an SD card to the CYD bitchat port

Written **2026-12-16**; amended the same day with bench results from `probe21` (§2.1):
the slot is confirmed on both boards at the documented pins, and the two measured
lessons (bus speed, CS-during-busy) live in `bringup-log.md` §6zz-3 — read that before
writing any SD code. The question: the boards are CYD2USB (classic ESP32, 4 MB flash,
no PSRAM) — can they use the microSD slot on the back of the board, for what, and
through which software path? This document collects the hardware facts, the
controller-budget problem that dominates the design, the candidate software stacks, and
what each use case needs. Follow-up work is filed as GitHub issues (see §8).

## 1. Why an SD card at all

The persistence story today is tight by flash standards:

| Today | Limit | Where |
|---|---|---|
| Identity, nickname, groups, favourites, clock | two 4 KiB NVS sectors, append-only CRC log | `crates/cyd-board/src/store.rs`, #22/#24 |
| Message log | last 64 KiB of the 4 MB flash (`0x3F0000`), 16 sectors, restores the newest **twelve** lines | `firmware/src/bin/p5.rs` `MSG_LOG_OFFSET` |
| Scrollback on glass | drag-over-log only, bounded by that flash ring | #79/#80/#117 arc |

Upstream bitchat keeps 1,337 messages per conversation and a store-and-forward courier
(issue #80 tracks the gap). A removable, wear-immune, gigabyte-scale medium changes the
class of things the node can keep:

1. **Full message history** — the #80 flash ring is capped by wear and size; on SD the
   cap disappears and the on-glass scrollback (#79) can page from it.
2. **Store-and-forward / courier** — `0x04 courierEnvelope` is already decoded
   (`bitchat-proto` `courier.rs`); an SD-backed queue is the natural relay store.
3. **Bench capture** — every radio frame currently lives only in serial logs; an
   SD ring of raw frames would make over-air debugging reproducible offline.
4. **Log export** — firmware logs (the `logs/*.log` flow) could be written to the card
   instead of only UART, which matters because the boards are usually untethered.

## 2. Hardware on the board

**The slot itself.** The ESP32-2432S028 (both USB flavours) carries a microSD slot on
the board's back edge. For the two-USB variant the community pinout agrees:
**CS GPIO 5, MISO GPIO 19, MOSI GPIO 23, CLK GPIO 18** — the native IOMUX pads of
SPI3/VSPI [S1][S2][S3]. This repo's §4a candidate B lists exactly that set
(`bringup-log.md` §4a), transcribed from `witnessmenow/ESP32-Cheap-Yellow-Display`.

**Not yet verified on our boards:**

- ~~UNVERIFIED — that the slot is populated and wired to 5/18/23/19 on *our* two
  CYD2USB units.~~ **Verified 2026-12-16 (`probe21`, both boards):** SD SPI-mode init
  (CMD0/CMD8/ACMD41/CMD58) passes at exactly these pins, CID/CSD read (no-name 8 GB
  SDHC cards, 7680 MiB), blocks written and verified byte-identically both with and
  without a preceding erase — `bringup-log.md` §4b is filled and §6zz-3 holds the
  measured lessons. Two of them constrain everything downstream:
  1. **CS must stay low through the entire write-busy phase, plus 8 trailing clocks
     with CS low** — deselecting between the response token and busy caused every
     write-path failure in the first runs.
  2. **The bit-banged bus is honest only at the identification clock**
     (~300-500 kbit/s at 240 MHz); 512-byte reads failed at ~5-10 MHz while CID/CSD
     reads always worked. Plenty for a message log; revisit with a scope before
     promising more.
- **UNVERIFIED** — pull-ups on CMD/MISO. Init and data both succeed with only the
  ESP32's internal pull-up on MISO (GPIO 19), so the board either has pull-ups or the
  card drives firmly enough; measured working, design assumes nothing more.
- GPIO 5 is a strapping pin (SDIO timing on the ESP32). Boot was undisturbed with a
  card seated across eight probe flashes on both boards (2026-12-16).

**Power.** The slot runs from the 3.3 V rail; a writing card draws peaks of
100–200 mA. The CYD's on-board 3.3 V regulator is sized for the panel plus more, and
the bench runs from USB power — not a concern at our write rates. UNVERIFIED for a
specific card; watch for brown-outs in the first write test.

## 3. The controller-budget problem (the real constraint)

A classic ESP32 has exactly three SPI controllers:

| Controller | Used by this project | Pins |
|---|---|---|
| SPI1 | flash cache — never available | — |
| SPI2 (HSPI) | **display**, confirmed | SCLK 14 / MOSI 13 / CS 15 / DC 2 (`bringup-log.md` §4b, `p2.rs`: "Display: HSPI (SPI2)") |
| SPI3 (VSPI) | **touch**, confirmed | SCLK 25 / MOSI 32 / MISO 39 / CS 33 (`p2.rs`: "Touch: VSPI (SPI3)") |

The SD slot is wired to SPI3's *native IOMUX* pins (18/19/23/5), but our touch driver
has GPIO-matrix-routed SPI3 to 25/32/39. **Both general-purpose SPI controllers are
taken, and one controller can drive only one pin set at a time.** This, not the card,
is what decides the design.

### Rejected paths

- **Native SDMMC (1-bit or 4-bit).** esp-hal 1.3.0 does have an `sdmmc` host driver
  with classic-ESP32 support [S4] — but on the classic ESP32 the SDMMC controller's
  slots are **IOMUX-only**: `esp-metadata` for `esp32` says `has_gpio_matrix = false`,
  both slots "routed exclusively through the IO_MUX (fixed HS1_*/HS2_* pads)" [S5].
  Those pads are CLK 14 / CMD 15 / D0 2 / D1 4 / D2 12 / D3 13 [S6] — which collide
  with the display (14, 15, 2, 13) on every one of the four wired signals. The slot's
  wiring (18/23/19/5) cannot reach the SDMMC controller at all. Rejected.
- **Re-routing SPI3 between touch and SD per transaction.** esp-hal's `Spi` consumes
  its pins at construction; runtime GPIO-matrix re-routing is not part of its model.
  Rejected as unsupported hackery.
- **Sharing the display's SPI2.** Different pins than the slot's; same objection as
  above. Rejected.

### The two live options

**Option C — bit-banged SPI for the SD card (proven on hardware).** Implement the
`embedded-hal` `SpiBus` trait in software over GPIO 18/23/19 with CS on GPIO 5, and
feed a standard SD-SPI stack with it. Zero conflict with the display and touch code;
the SD slot's pins are otherwise unused. Measured on the bench (2026-12-16): honest
clock ≈ 300-500 kbit/s at the identification speed (see §2.1 lesson 2), which is
thousands of log lines per second — orders of magnitude above what a message log or
frame capture needs. Card init must start ≤ 400 kHz (spec requirement), which
bit-banging does trivially.

**Option D — move touch to bit-banged GPIO, give SPI3 to the SD card.** The XPT2046 is
a slow, latency-tolerant device (≤ 2.5 MHz, a few reads per second while touched), and
its controller SPI3 is precisely the one whose IOMUX pins the SD slot occupies: SPI3
with SCK 18 / MISO 19 / MOSI 23 (IOMUX) and CS 5 (GPIO matrix) is the exact Arduino-era
wiring the board was designed for. A hardware-SPI SD at 10–20 MHz is then 1–2 orders
of magnitude faster than option C. Cost: rewriting the touch path as bit-banged GPIO
(`xpt2046.rs` takes an `Spi` today), which is a contained crate-internal refactor but
touches the calibration-verified input path — do it only if throughput actually
matters (it does not, for §1 use cases 1–3).

Sequencing: **C first** (prove the slot, ship the use cases), **D only if** a use case
appears that needs real throughput (e.g. audio, bulk export while the mesh is live).

## 4. Software stack

Two shapes, both no-alloc-compatible:

**4.1 FAT via `embedded-sdmmc` 0.9.0.** `#![no_std]`, no `alloc`, no collections [S7];
needs an `embedded_hal::spi::SpiBus` (the bit-bang impl of option C) plus a
`TimeSource` — trivially satisfied by our clock once synced (the node already gates
sends on `clock=synced`, #28). Gives PC-readable files: a card pulled from a board
opens in any OS, which is exactly what the bench-capture use case wants. Cost: a
512-byte sector buffer plus FAT bookkeeping — comfortably inside the memory budget.

**4.2 Raw blocks reusing the store log.** `cyd_board::store` defines a `Flash` trait
(read/write/erase/len over byte offsets) with 17 host tests, and p5's message log is
already an append-only CRC'd two-phase-commit ring built on that shape. An SD
block device (512-byte erase-free blocks) maps onto that trait — erase can be a
no-op or a block fill — and the whole host-tested record format carries over
unchanged. No FAT, no new dependency for the format; the card is opaque to a PC
without tooling. This is the natural fit for use cases 1–2 (machine-written history),
where PC readability is not required.

Recommendation: **4.1 for capture/export (files humans read), 4.2 for the node's own
stores** (message history, courier queue). They can coexist on one card, or start with
whichever use case ships first.

Not used: any DMA path (SD-SPI does not need it at these rates), and the `sdmmc`
native driver (rejected in §3).

## 5. Memory and CPU budget

- Sector buffer: 512 B (4.1) or reuse the existing pattern's 4 KiB sector static is
  *not* needed — SD blocks are 512 B, so the raw-block path can stay at 512 B too.
- Bit-bang SPI: no extra RAM; CPU only during transfers (option C). The touch path is
  unaffected in option C.
- The p5 image has headroom (image ~600 KB of 4 MB; the DRAM constraint is heap, and
  neither stack adds heap pressure) — but every new static must still pass the budget
  guard pattern used for `Node` (§2.1 of `05`, the budget test in `p5`).
- Option D additionally frees nothing in RAM but moves touch CPU cost to software.

## 6. Security and repo rules that bind this feature

- **SD contents are public.** The card is removable media: it can be read by anyone
  who takes it. The public-traffic digest rule (`AGENTS.md` §4) therefore extends to
  everything we *store*: message history on SD must be encrypted per-session the way
  transport is (decrypted plaintext never touches the card), or holds only what a
  public frame already carries. **Never write identity keys, Noise statics, session
  keys or group keys to the card** — that is #24's plaintext-at-rest problem with
  worse odds (NVS at least stays on the board).
- Bench frame capture (use case 3) writes raw frames: these are already public on the
  air, so capture is fine — but captured DM ciphertext stays ciphertext, same rule.
- A card can be tampered with between sessions: anything read back from SD is
  untrusted input and takes the same typed-error, length-validated path as radio data
  (`AGENTS.md` §4 "never trust a length from the wire").
- Conformance gate: any new codec on this path (none is proposed) would need vector
  tests; the store-log reuse in 4.2 inherits its existing tests.

## 7. Acceptance sketch

1. ~~**Probe (issue A).**~~ **Done 2026-12-16** — `probe21` verified the slot on both
   boards and filled `bringup-log.md` §4b / §6zz-3 (issue #138).
2. **Storage layer (issue B).** The chosen stack behind a small trait in `cyd-board`
   (or a new `cyd-sd` crate if `cyd-board` must stay display/touch-only), host-tested
   against a mock block device, plus a `p4`-style on-target self-test bin. Inherits the
   §6zz-3 rules: CS low through busy, trailing clocks, honest-clock ceiling, drain-busy
   on every failure path (a card left mid-write by a board reset wedges until a power
   cycle — measured).
3. **First use case (issue C).** Bench frame capture to an SD ring (simplest, no
   protocol risk), then the #80 message-history migration once the ring format on SD
   is proven.

## 8. Issues filed

| Issue | What it asks for |
|---|---|
| [#138](https://github.com/MadOrkestra/bitchat-cyd/issues/138) | probe/bring-up: verify the slot on both CYD2USB boards, fill §4b — **done 2026-12-16** (`probe21`, §6zz-3) |
| [#139](https://github.com/MadOrkestra/bitchat-cyd/issues/139) | decision + storage layer: bit-bang SPI driver + stack choice (4.1/4.2), host-tested |
| [#140](https://github.com/MadOrkestra/bitchat-cyd/issues/140) | first integration: frame-capture ring, then #80 history on SD |

## Sources

- [S1] Mischianti, "ESP32-2432S028 (Cheap Yellow Display): high-resolution pinout,
  datasheet, schema and specs" — SD on CS 5 / MISO 19 / MOSI 23 / CLK 18.
  https://mischianti.org/esp32-2432s028-cheap-yellow-display-high-resolution-pinout-datasheet-schema-and-specs/ (read 2026-12-16)
- [S2] Random Nerd Tutorials, "ESP32 CYD: Use Display, Touchscreen and MicroSD Card
  Simultaneously" — display, resistive touch and SD coexisting on the two-USB board.
  https://randomnerdtutorials.com/esp32-cyd-display-touchscreen-microsd-card/ (read 2026-12-16)
- [S3] `witnessmenow/ESP32-Cheap-Yellow-Display`, `PINS.md` — the SD row transcribed
  into `bringup-log.md` §4a. https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display (read 2026-12-16)
- [S4] esp-hal 1.3.0, `src/sdmmc/mod.rs` / `src/sdmmc/esp32.rs` — SDMMC host driver,
  `BusWidth::Bit1` default, per-chip shims; classic ESP32 present
  (`crates.io` esp-hal-1.3.0 source, read 2026-12-16).
- [S5] esp-hal 1.3.0, `esp-metadata/devices/esp32/soc.toml` —
  `[device.sdmmc] has_gpio_matrix = false`, "Both slots are routed exclusively through
  the IO_MUX (fixed HS1_*/HS2_* pads)", support status `partial` (issue esp-rs/esp-hal#6774).
  https://github.com/esp-rs/esp-hal/blob/esp-hal-v1.3.0/esp-metadata/devices/esp32/soc.toml (read 2026-12-16)
- [S6] espressif/arduino-esp32 `libraries/SD_MMC/README.md` — ESP32 SDMMC slot 1 pads:
  CLK 14, CMD 15, D0 2, D1 4, D2 12, D3 13.
  https://github.com/espressif/arduino-esp32/blob/master/libraries/SD_MMC/README.md (read 2026-12-16)
- [S7] embedded-sdmmc 0.9.0 — `#![no_std]`, no `alloc`, FAT12/16/32, `TimeSource` trait.
  https://docs.rs/embedded-sdmmc/0.9.0 (read 2026-12-16)

In-repo authorities referenced: `docs/bringup-log.md` §4a/§4b (pin map), §1c (board
variants); `docs/research/05` §2.1 (memory budget); `docs/STATUS.md` (#80 message-log
state); `crates/cyd-board/src/store.rs` (`Flash` trait); `firmware/src/bin/p2.rs` and
`p5.rs` (SPI controller assignment, `MSG_LOG_OFFSET`).
