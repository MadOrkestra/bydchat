# Display driver, pin map and build flags

One page for everything about **getting pixels and touch on the glass**: the confirmed pin
map, which panel each bench board has, how the driver is selected at build time, every build
flag that touches the display/identity/flashing path, and the symptom table for "the screen is
dark / white". Written 2026-12-14.

Authorities: [`bringup-log.md`](bringup-log.md) §4b is the **only authority for pin numbers**;
§2/§3 hold the display and touch measurements; §1c–§1e the board variants and the white-screen
history. This file collects them with the build flags so the README does not have to.
`crates/cyd-board/src/pins.rs` repeats the pin map as constants so code and log cannot drift.

## 1. Confirmed pin map (classic ESP32 CYD, all bench variants share it)

Copied from `bringup-log.md` §4b; only electrically confirmed signals are listed.

| Signal | GPIO | Notes |
|---|---|---|
| LCD SCLK | **14** | SPI, 4-wire (SCLK+MOSI+CS+DC), software reset — no RST line |
| LCD MOSI | **13** | |
| LCD MISO | — | never driven; panel is write-only, pin unused |
| LCD CS | **15** | held low across init + fill |
| LCD DC | **2** | command/data framing confirmed |
| LCD backlight | **21**, active high | **inferred**, not pin-level observed: the sweep showed "lights when driven" without attributing 21-vs-27 (§2) |
| Touch SCLK | **25** | XPT2046 on its own bus (SPI3/VSPI) |
| Touch MOSI | **32** | |
| Touch MISO | **39** | full 4-wire SPI device |
| Touch CS | **33** | |
| Touch PENIRQ | **36**, active low, pull-up | low=208/high=392 samples while touching (§4b) |
| LED | **4** | P0 heartbeat blinked it, owner-confirmed 2026-12-12 |
| Strapping pins | 0 / 3 / 45 / 46 | **do not use** — the rejected S3 candidate put DC and backlight there |

## 2. Board variants and panel selection

Case colour identifies a board (owner, 2026-12-14). Full table in `bringup-log.md` §1c; the
display-relevant part:

| Board | MAC | Panel controller | Init that paints |
|---|---|---|---|
| yellow | `6c:c8:40:5c:54:fc` | ILI9341 | generic ILI9341 sequence, MADCTL 0x48 (MX\|BGR), INVOFF default |
| green | `ec:64:c9:90:f9:28` | **ST7789** (CYD2USB flavour) | CYD2USB start-up, MADCTL 0x08 (BGR), INVON-then-INVOFF — stays **white** under any ILI9341 init |
| black | `c0:cd:d6:85:75:9c` | **ST7789** (CYD2USB flavour) | same as green |

Selection is **structural, not a flag**: `panel()` in `firmware/src/bin/p5.rs` reads the
per-MAC `BOARDS` table first (`Panel::Cyd2Usb` for green/black, `Panel::Ili9341` for yellow),
so one binary cannot be built with the wrong panel any more — that was the 2026-12-14
"white screens" incident, when `BITCHAT_PANEL=cyd2usb` was a build flag that got forgotten.
`BITCHAT_PANEL` survives only as the fallback for a board the table does not know
(`cyd2usb` → `Panel::Cyd2Usb`, anything else/absent → `Panel::Ili9341`).

The controller **model** is still not read from the panel: `Display::read_id()` (RDDID 0x04)
is logged at boot (`ui: panel RDDID id=…`, `85 85 52` = ST7789); both CYD2USB boards answer
`00 00 00` with MISO on GPIO12 — TFT_MISO is often not wired on clones, so this is expected
and tracked as issue **#31 (open)**.

## 3. The display driver (`crates/cyd-board/src/display.rs`)

- Hand-rolled, **chunked writes, no framebuffer** — a full 240×320 RGB565 frame is 153.6 KB
  and the part has no PSRAM, so the driver writes stripes (`docs/research/08` §3).
- Bus clock `BUS_HZ = 40_000_000` (40 MHz): measured full repaint **168 → 106 ms** from 26 MHz;
  60 MHz is no faster (the bottleneck moved off the clock), 26 MHz was the fastest speckle-free
  setting before that (#38, closed). 10 MHz visibly crawls.
- Colour order RGB with MADCTL 0x48 on ILI9341 (no BGR swap — six colour bars passed in order,
  `bringup-log.md` §2); CYD2USB uses MADCTL 0x08 + BGR per the TFT_eSPI reference config.
- `Config::inverted = false` (INVOFF) is the working default; the panel honours INVON when asked.
- Two porting bugs died on the way (§2 of the bring-up log): `Display::fill` releasing CS after
  the init's red pre-fill (glass stayed white), and `Calibration::from_targets` deciding the
  axis swap from the total span instead of the top edge (344 px fit error on the ST7789s).

## 4. Touch (`crates/cyd-board/src/touch.rs`, `xpt2046.rs`)

- Resistive **XPT2046**, single point by design; no I²C device answers on 16/17 or 22/23, which
  rules out a capacitive controller there.
- Calibration is **measured per board with `p2`** (anchors at panel 24/216 × 24/296,
  `swap=false invert_x=true invert_y=false`; raw x counts *down* to the right):

| Board | x_min | x_max | y_min | y_max | acceptance |
|---|---|---|---|---|---|
| yellow `6c:c8:…` | 549 | 3519 | 495 | 3390 | 12/12 buttons, worst 13 px |
| green `ec:64:…` | 608 | 3494 | 484 | 3624 | 12/12, worst 15–16 px, self-check 4 px |
| black `c0:cd:…` | 481 | 3416 | 469 | 3513 | 12/12, worst 15–16 px, self-check 6 px |

- The 24 px edge dead zone seen in the P7 UI on 2026-12-14 was a **mapper artifact, not the
  panel**: `Calibration::map` clamped raw to the anchor span; `Calibration::extend_to_edges`
  extrapolates to the panel edges (host test pins it). Owner-confirmed fixed.

## 5. Build flags and environment variables

Firmware build (`cargo +esp build --release --bin p5 …`, flags are env vars read by
`option_env!` at compile time — `firmware/src/bin/p5.rs`):

| Flag | Values | Effect |
|---|---|---|
| `BITCHAT_UI` | `1` | compile in the P7 touch UI. **Without it the boot log is healthy but the glass stays dark — a build flag, not a fault** (this is what "the displays are dark again" was, 2026-12-14) |
| `BITCHAT_DEV` | `1`/`yes`/`true`/`on` | bench-only behaviour (e.g. the automatic `ack:` DM reply). Off in anything that ships |
| `BITCHAT_PANEL` | `cyd2usb` / anything else | panel init **for boards not in the `BOARDS` table**; tabled boards ignore it |
| `BITCHAT_CAL` | `x_min,x_max,y_min,y_max` | raw XPT2046 ranges for an unknown board; falls back to the table / yellow's measured values |
| `BITCHAT_NICKNAME` | string | override the nickname (table wins otherwise) |
| `BITCHAT_IDENTITY_GEN` | `0..=29` | override the identity generation (table/MAC wins otherwise); dev-seed identities are refused at runtime unless `ALLOW_DEV_IDENTITY` is set (#23) |
| `ALLOW_DEV_IDENTITY` | present | allow XX sessions on a dev-seed identity. `dev.sh` sets it for bench builds; CI and plain `cargo +esp build` do not, and such a binary logs a loud boot WARNING and holds `sessions=0` (#55) |

Flashing / host environment:

| Var | Where | Effect |
|---|---|---|
| `ESPFLASH_PORT` | `dev.sh` / `flash-host.sh` | serial device, probed as `/dev/ttyACM0/1`, `/dev/ttyUSB0/1` (Linux) or `/dev/cu.usbserial-*` (macOS); `ESPFLASH_PORT_2` picks the second board (mapped in `compose.yaml`) |
| `ELF_REL` | `flash-host.sh` | which binary to flash, e.g. `ELF_REL=/target/xtensa-esp32-none-elf/release/p5 ./flash-host.sh` (default is the P0 skeleton) |
| `CARGO_TARGET_DIR` | sandbox only | `/work/target` is root-owned here; always build with `CARGO_TARGET_DIR=/tmp/<something>` in the sandbox |
| `RUSTUP_TOOLCHAIN=stable` + `--target <host>` | host tests | `rust-toolchain.toml` pins `channel = "esp"` repo-wide; host tests run `cargo +stable test -p <crate> --target "$host"` (see README "Tests") |

Typical bench build/flash of the full node on c1:

```bash
BITCHAT_UI=1 ./dev.sh build          # dev.sh sets ALLOW_DEV_IDENTITY=1 for bench builds
ELF_REL=/target/xtensa-esp32-none-elf/release/p5 ESPFLASH_PORT=/dev/ttyUSB0 ./flash-host.sh
```

## 6. Symptom table — "the display is dark / white"

| Symptom | Cause | Check |
|---|---|---|
| Glass **dark**, boot log healthy (`node:` lines, radio up) | binary built **without `BITCHAT_UI=1`** — no UI code compiled in | `BITCHAT_UI=1` rebuild; `ui: panel init …` must appear in the boot log |
| Glass **white** (backlight on, no image) | wrong panel init: CYD2USB (ST7789) board under the ILI9341 sequence, or vice versa | per-MAC `BOARDS` table now makes this structural; `BITCHAT_PANEL=cyd2usb` only for unknown boards; `ui: panel RDDID id=…` at boot |
| No image on **any** candidate bus/init | the board is not a documented CYD wiring — see `bringup-log.md` §1d/§1e (all clean misses on the early secondary units) | `probe3` bus sweep before spending UI effort |
| Touch reads x=0/y=4095 or never moves PENIRQ | nobody touching during the window, or CS floating — the XPT2046 answers whatever CS is driven | `p2` calibration pass; `BITCHAT_CAL` with the measured ranges |
| 24 px dead zone at the edges | was the mapper's raw clamp, fixed by `Calibration::extend_to_edges` (2026-12-14) — not hardware | host test `extend_to_edges_keeps_anchors_and_unlocks_the_edges` |
| Panel model unknown | RDDID reads `00 00 00` on the CYD2USB boards (MISO not wired) — **#31 open** | `ui: panel RDDID id=…` boot line |
| Backlight pin uncertain (21 vs 27) | inferred 21; one targeted observation would settle it | `bringup-log.md` §2 |

## 7. Where things live

- Pins as constants: `crates/cyd-board/src/pins.rs` · driver: `crates/cyd-board/src/display.rs`
  (`Panel`, `BUS_HZ`, `read_id`) · touch: `touch.rs`, `xpt2046.rs`
- Flag parsing and the `BOARDS` table: `firmware/src/bin/p5.rs` (~lines 330–730)
- Measurements and probe history: `docs/bringup-log.md` §1c–§1e, §2, §3, §4b · acceptance demos:
  `firmware/src/bin/p1.rs` (display), `p2.rs` (touch), `probe.rs`/`probe3.rs` (pin sweeps)
- UI that runs on the panel: `crates/cyd-ui`, design tokens in [`design-ui.md`](design-ui.md)
