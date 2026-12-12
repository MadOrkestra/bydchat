# 08 — Retarget: the board is a classic ESP32, not an ESP32-S3

**Written 2026-12-12**, after the first `espflash board-info` run on the real hardware.
Supersedes the hardware assumptions in `01`, `02` and `05` — those documents stay
as written, because their reasoning and sources are still the best available; what
changes is which row of each table applies.

## 0. The observation that forced this

Two boards, both:

```
Chip type:         esp32 (revision v3.1)
Crystal frequency: 40 MHz
Flash size:        4MB
Features:          WiFi, BT, Dual Core, 240MHz, VRef calibration in efuse, Coding Scheme None
MAC address:       ec:64:c9:90:f9:28   (board A)
                   00:70:07:81:4b:ec   (board B)
```

No PSRAM line, no `esp32s3`, and the port is a USB-serial bridge
(`/dev/cu.usbserial-21440` on both — CH340 clones share a USB serial string, so the
port name cannot select a board).

Owner decision the same day, and final: **develop for this board only** — the
classic ESP32 CYD with touch. Not "support both chips", not "until an S3 arrives".
One target, one CI job, and the spare boards are mesh peers for interop testing
(A↔B direct, A↔B↔C relay), never a second firmware variant.

## 1. What survives, what changes

| Assumption in `01`/`02`/`05` | Verdict |
|---|---|
| `no_std` esp-hal stack, `linker = "rust-lld"`, one Rust binary | **survives** — verified: the P0 firmware builds and links for `xtensa-esp32-none-elf` |
| Wire format = upstream v2.x, conformance on golden vectors | **survives**, it was never hardware-dependent |
| `trouble-host` central + peripheral in one process | **survives as a goal**, but is the top risk on this chip (§4) |
| `mipidsi` + `embedded-graphics` | survives for ILI9341/ST7789 (which one is still unverified) |
| 512 KB SRAM + 8 MB octal PSRAM, 153 KB framebuffers | **dies** — no PSRAM: stripes only (§3) |
| BLE 5 (extended advertising, 2M PHY) | **dies** — BLE 4.2 only (§4) |
| native USB-Serial-JTAG logs | **dies** — UART0 at 115200 through the bridge |
| 16 MB flash for fonts/history | **dies** — 4 MB, and one app partition |
| `esp-hal` feature `esp32s3`, target `xtensa-esp32s3-none-elf` | replaced by `esp32` / `xtensa-esp32-none-elf` |

## 2. The chip, for planning purposes

**Observed (trust):** revision v3.1, dual core, 240 MHz max, 4 MB flash, no PSRAM,
WiFi + BT, no flash encryption or secure boot, MAC as above.

**Datasheet claims, not fetched this session (UNVERIFIED here — check before they
constrain code):** 520 KB on-chip SRAM of which roughly 320 KB is DRAM available to
the application, ESP32-D0WD-V3 core, Bluetooth 4.2 with BR/EDR *and* BLE, a single
2.4 GHz radio shared with WiFi.

The 4 MB flash is not a problem for this firmware (P0 image is 85 KB); it limits
fonts, message history and any OTA scheme, not the protocol code.

## 3. Memory: stripes, not framebuffers

`05` §2.1 assumed a PSRAM lab. The same arithmetic, cheaply:

| Item | Bytes |
|---|---|
| Full frame, 240×320 RGB565 | 153,600 |
| One 40-row stripe | 19,200 |
| Double-buffered 20-row stripes | 19,200 |
| `05` §2.1 packet scratch (2×2048 + 4096) | 8,192 |
| `05` §2.1 dedupe LRU (256 × 32) | 8,192 |
| `05` §2.1 peer table (16 peers) | ~2,048 |

So a chat UI is affordable **if** it never needs a whole frame at once: draw in
horizontal stripes, keep one or two recent stripes, and treat scroll as a redraw.
Consequences that constrain code from now on:

1. No full-screen `embedded-graphics` buffer: the display driver must accept stripe
   windows.
2. Fonts: one 5×7 and one larger face, in flash (`include_bytes!`), never in RAM.
3. Message history: a few hundred bytes per message, capped by a fixed ring buffer,
   not by "we have PSRAM".
4. BLE controller heap and the stripe buffers compete for the same DRAM. Measure,
   do not guess (`esp-alloc`), and record it in `bringup-log` §5.

## 4. BLE: supported, but dual role is the risk to retire first

Evidence that BLE exists for this chip in our stack: `esp-radio 1.0.0-rc.0`'s
`ble` feature pulls `esp-wifi-sys-esp32?/bt` alongside the S3/C-series variants
(read from the crate's `Cargo.toml`, 2026-12-12). So the HCI controller path that
`trouble-host` needs is present for `esp32`.

Open, and deliberately not guessed:

| Question | Why it matters | How to settle it |
|---|---|---|
| Can the controller hold **central + peripheral** links at once? | bitchat is simultaneous peer and scanner; if not, we must time-slice roles and accept latency | P3 spike: one board advertises while scanning and connecting to the other, log both links |
| How many concurrent links? (ESP-IDF's BTDM default is often 3, UNVERIFIED) | mesh fan-out, relay duty | same spike, third board or a phone |
| Legacy advertising enough? | bitchat advertises a 128-bit service UUID; 3 (flags) + 18 (UUID) = 21 bytes fits the 31-byte legacy payload | P3: does a stock phone see the service? |
| MTU / data-length negotiation | `04` §7 documents the C port's MTU-508 rationale; ESP32 supports DLE, but the negotiated value must be logged, not assumed | P3: log the negotiated MTU on both sides |

If dual role turns out to be impossible on this controller, the fallback is
**role time-slicing** (advertise for N seconds, scan for M seconds), which is
wire-compatible but adds discovery latency — a product decision, not a protocol one.

## 5. Display and touch: which candidate is live

`docs/bringup-log.md` §4a now has exactly one live hypothesis, the classic CYD map
(candidate B): ILI9341 on SPI (SCLK 14, MOSI 13, MISO 12, CS 15, DC 2, BL 21) and
XPT2046 resistive touch on its own SPI bus (25/32/39/33/36). Everything in it is a
**vendor-derived hypothesis** until the P0.5 probe runs: panel controller
(ILI9341 vs ST7789), backlight polarity, whether touch is resistive at all (a
capacitive variant would put FT6x36/CST8xx on I²C).

Unchanged by the chip: P1's acceptance test (correct colours, full-screen fill, no
tearing) and P2's (tap coordinates map to drawn buttons), except that "40 MHz SPI"
must be re-verified — the classic CYD's panel is often happier at lower clocks.

## 6. Toolchain deltas (all already in the repo)

| File | Value | Note |
|---|---|---|
| `.cargo/config.toml` | `target = "xtensa-esp32-none-elf"`, `linker = "rust-lld"` | rust-lld from the esp toolchain links both Xtensa targets; no gcc/binutils needed |
| `firmware/Cargo.toml` | `esp-hal`/`esp-bootloader-esp-idf` feature `esp32`; `esp-println` backend `uart` | `uart` because there is no USB-Serial-JTAG; 115200 matches `espflash monitor` |
| `flash-host.sh`, `dev.sh` | ELF path `target/xtensa-esp32-none-elf/release/bitchat-cyd` | |
| `espflash` | `--chip esp32`, 4 MB partition table assumed until `flash_id`/board marking says otherwise | |

`espup install --targets esp32s3` (in `docker/Dockerfile`) still installs a toolchain
that can build `esp32`: the Xtensa Rust fork is one toolchain for all Xtensa chips,
and `rust-src` provides `core` for `xtensa-esp32-none-elf` too. Verified by building.

## 7. Phase-by-phase delta

| Phase | Change |
|---|---|
| **P0** | Done for classic ESP32: builds, links, clippy clean, image accepted for a 4 MB table. Flash still pending on hardware. |
| **P0.5 probe** | Target `esp32`; the panel/touch sweep is now only candidate B; add a "read the module marking" and "measure free DRAM" step |
| **P1 display** | Stripe drawing from the start; verify SPI clock ceiling empirically |
| **P2 touch** | Likely XPT2046 (SPI, needs its own CS + IRQ) rather than an I²C controller — different driver shape |
| **P3 BLE** | **Move the dual-role spike to the very start of P3**; everything else depends on the answer (§4) |
| **P4/P5 codec, Noise** | Unaffected — pure `no_std` crates, host-tested |
| **P6 chat** | Two boards exist, so A↔B direct is testable; relay needs a third node or a phone |
| **P7 UI** | No PSRAM: no images, no per-message widgets; text and rectangles only |
| **P8 hardening** | Add "free DRAM after 1h with BLE up" to the measurements |

## 8. Risks, in the order they should be retired

1. **Dual role on ESP32's controller** (§4) — if it fails, the architecture changes.
2. **Touch/panel identity mismatch** — the pin map is still a vendor hypothesis.
3. **DRAM exhaustion** once BLE + stripes + history coexist.
4. **BLE 4.2 throughput** for file/voice features — deferred anyway.
5. **4 MB flash** if we ever want OTA both-slot updates (a single app slot is fine now).

## 9. UNVERIFIED list for this document

- 520 KB SRAM / ~320 KB application DRAM, ESP32-D0WD-V3 part number, BLE 4.2 with
  BR/EDR, single shared 2.4 GHz radio — Espressif datasheet claims not fetched in
  this session.
- Maximum simultaneous BLE links and dual-role behaviour of the `esp-radio` controller
  on `esp32`.
- Whether the panel is ILI9341 or ST7789, and whether touch is resistive XPT2046.
- Whether `espflash`'s default partition table is the right one for this 4 MB part.

## 10. Evidence used

- `espflash board-info` output for both boards, pasted in §0 (owner run, 2026-12-12).
- `esp-radio 1.0.0-rc.0` `Cargo.toml` feature graph (`ble` → `esp-wifi-sys-esp32?/bt`),
  read from the extracted crate in `.research/` on 2026-12-12.
- Build/link/clippy/image results for `xtensa-esp32-none-elf`: `docs/STATUS.md` §3.
- `01` for the CYD family map and the classic-CYD pin table; `02` for the stack
  reasoning; `05` for the budget arithmetic this document reuses.
