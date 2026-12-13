# Rust on the ESP32-S3: SPI TFT + touch, BLE dual role, small GUI

> **Scope note (2026-12-12, extended 2026-12-13): the board on the desk is a classic ESP32,
> not an S3** — `espflash board-info`: `esp32` rev v3.1, 4 MB flash, **no PSRAM**, BLE 4.2,
> CH340-class bridge ([bringup-log.md](../bringup-log.md) §1).
>
> **Still valid, and in use:** the `no_std` stack verdict (§0, §1.1), the toolchain model
> (§2), `trouble-host` as the only dual-role host (§3.2–§3.3), and the crypto reasoning
> (§6) — the Xtensa fork, `esp-hal` line and Noise primitives are chip-independent parts of
> the same ecosystem. §2 now also records what the repository actually pins.
>
> **Not valid for this project:** PSRAM sizing and the 8-frame framebuffer arithmetic that
> depends on it (§3.1, §5.1–§5.2), BLE 5 PHYs, native USB-Serial-JTAG debugging, the S3
> part numbers and the `esp32s3` toolchain target strings. `08-classic-esp32-retarget.md`
> carries the deltas; §5 keeps a short note on what the no-PSRAM case costs.

Status as of **2026-12-12** (UTC). Versions were read from crates.io / upstream repos on that date. Unconfirmed claims are marked **UNVERIFIED** with the reason. Sections re-checked against the code on 2026-12-13 say so.

Target as written: ESP32-S3 only — Xtensa LX7 dual-core @240 MHz, 512 KB SRAM, optional in-package octal PSRAM [S48]. The target this project builds for is `xtensa-esp32-none-elf`, pinned in `.cargo/config.toml` (§2.2).

---

## 0. Verdict

The `no_std` **esp-hal** stack is the only one where all three requirements fit in one Rust binary: `esp-hal 1.3.0` (2026-12-08) + `esp-radio 1.0.0-rc.0` (2026-12-10) expose an HCI controller, and `trouble-host` runs on it through `ExternalController`, giving **simultaneous central + peripheral** (maintainer-confirmed [S36]). Display/GUI are covered by `mipidsi` plus Slint's `mcu-board-support`, which ships working ESP32-S3 board ports [S26][S27]. Risks: `esp-radio` BLE sits behind the `unstable` feature at `1.0.0-rc.0`; the crate chain pins conflicting esp-hal lines (Slint pins `~1.1.1`) [S26]; there is no maintained Rust LVGL port. The `std` **esp-idf-svc** stack is more conservative (NimBLE with GATT server *and* client) but pays with a full ESP-IDF C build, `sdkconfig`-driven cfgs and MSRV/IDF coupling.

---

## 1. Two stacks

### 1.1 `no_std`: esp-hal / esp-radio / esp-rtos (Espressif-funded)

| Item | Value (2026-12-12) | Source |
|---|---|---|
| `esp-hal` | **1.3.0**, crates.io 2026-12-08, changelog 2026-12-07 | [S2][S3] |
| `esp-hal` MSRV | **1.100.0** | [S4] |
| `esp-radio` (ex-`esp-wifi`) | **1.0.0-rc.0**, 2026-12-10 (prev. 0.18.0, 2026-04-16) | [S5] |
| `esp-rtos` (ex-`esp-hal-embassy`) | **0.5.0**, 2026-12-08, MSRV 1.100.0 | [S6][S7] |
| `esp-hal-embassy` | **0.9.1** (2025-10-14) — final release, merged into `esp-rtos` | [S8][S9] |
| S3 target | `xtensa-esp32s3-none-elf` (tier 3, Xtensa fork) | [S1][S10] |
| This repo's target | `xtensa-esp32-none-elf`, `esp-hal` feature `esp32` — same fork, same `rust-lld` linker | `.cargo/config.toml`, `firmware/Cargo.toml`, verified by building |

`esp-hal-embassy` and `esp-wifi` were merged/renamed: issue #4221 “Final release of esp-hal-embassy & esp-wifi” (2025-10-01) says the last release only points users at `esp-rtos` [S8]. `esp-rtos` is “an RTOS ... which provides the runtime necessary to run `async` code on top of esp-hal, and implements the necessary capabilities (threads, queues, etc.) required by esp-radio” [S7]. Do not start on `esp-hal-embassy 0.9.x`: it pins `esp-hal ^1.0.0-rc.0` and `embassy-executor 0.7`/`embassy-time 0.4`, two minor versions behind `esp-hal 1.3.0` (`embassy-executor 0.10`, `embassy-time 0.5`, `embassy-sync 0.9`) [S9][S4].

`esp-hal` is the Espressif-funded HAL (“with paid developer time”); the `esp-idf-*` crates are explicitly “a community effort” with “little to no paid developer time” and “are (currently) missing HIL tests” [S11]. `esp-hal` runs HIL CI.

### 1.2 `std`: esp-idf-hal / esp-idf-svc / esp-idf-sys

All three now live in one monorepo, `esp-rs/esp-idf` (the old repos are read-only redirects) [S11][S12].

| Item | Value (2026-12-12) | Source |
|---|---|---|
| `esp-idf-sys` / `esp-idf-hal` / `esp-idf-svc` | **0.39.0** / **0.48.0** / **0.54.2** (2026-11-23 … 11-26) | [S13] |
| Workspace MSRV | **1.82** | [S14] |
| Default ESP-IDF | **v5.5.5** (`$ESP_IDF_VERSION`) | [S15] |
| S3 target | `xtensa-esp32s3-espidf` | [S16] |

Build model: the `esp-idf-sys` build script downloads ESP-IDF plus its GCC toolchain and builds it with CMake/ninja on first build [S16]; the README only promises “the initial build will take a while”. **UNVERIFIED**: no official timing figure (cold builds are minutes, cached in `~/.espressif` + `target/` afterwards). The `no_std` stack compiles Rust only (no CMake, no bindgen), so incremental builds are seconds.

Licensing: Rust crates MIT OR Apache-2.0 in both stacks [S1][S11]; ESP-IDF is Apache-2.0; `esp-radio`/`esp-hal` additionally link Espressif Wi-Fi/BLE blobs under their own terms — check provenance before shipping. **UNVERIFIED**: blob licence text not fetched.

Debugging: `std` gives FreeRTOS task introspection, ESP-IDF's panic handler and OpenOCD/GDB; `no_std` gives `defmt` + `probe-rs` RTT, better for latency work. The S3 has a built-in USB-JTAG-SERIAL peripheral, so `probe-rs` needs no external probe [S18].

### 1.3 Capability matrix on ESP32-S3

| Capability | esp-hal stack | esp-idf stack |
|---|---|---|
| SPI master + DMA + async | yes, incl. PSRAM bursts [S19] | yes (`esp-idf-hal` SPI; `esp_lcd` via FFI) |
| PSRAM | `esp_alloc::psram_allocator!`, octal [S27] | `CONFIG_SPIRAM*` |
| BLE controller | `esp-radio` `ble` (unstable) [S5] | NimBLE or Bluedroid via sdkconfig |
| BLE host in Rust | `trouble-host` (external) | built-in NimBLE wrappers [S20] |
| Wi-Fi + BLE coexist | `coex` feature [S5] | yes |
| TLS | no (RustCrypto/`snow`) | `esp-idf-svc::tls` (mbedTLS) [S21] |
| OTA / Thread / A2DP / SPP | `esp-bootloader-esp-idf` / no / no / no | all present [S20] |

On this board the PSRAM row is n/a (`psram_allocator!` would not link — there is no PSRAM), and
the BLE row is what the P3 spike is testing rather than something already proven (`08` §3, §4).

---

## 2. Toolchain setup

Xtensa is not an upstream Rust target: “Rust uses LLVM ... and LLVM does not yet support Xtensa. For this reason, we maintain custom forks of both LLVM and the Rust compiler” [S10]. The nightly platform-support list contains no `xtensa-*` target (checked 2026-12-12). The fork's branches reach `esp-1.100.0.0`, matching `esp-hal 1.3.0`'s MSRV [S22][S4].

```bash
cargo install espup --locked
espup install --targets esp32s3        # installs toolchain "esp" + Xtensa GCC linker
. $HOME/export-esp.sh                  # Unix; exports LIBCLANG_PATH etc.

cargo install espflash --locked        # 4.7.0 (2026-10-29)
cargo install probe-rs-tools --locked  # probe-rs 0.32.0 (2026-07-22, `probe-rs` crate)
cargo install esp-generate --locked    # scaffold: esp-generate --chip esp32s3 my-app
```

For the classic ESP32 the only differences are `--chip esp32` / `--targets esp32`, and that
`espflash` talks UART0 through a CH340-class bridge instead of native USB-Serial-JTAG — pin
`espflash@4.7.0`, which is what `flash-host.sh` asserts on the host and what the toolchain
image installs. `probe-rs` needs an external probe on this board: there is no USB-JTAG
peripheral to find.

Repo pin: `rust-toolchain.toml` with `channel = "esp"` — the fork's Rust **1.100.0**, which is
`esp-hal 1.3.0`'s MSRV [S4]. `espup` can pin the fork version (`espup install -v <ver> -t
esp32s3`) [S17].

### 2.1 Version-pinning pitfalls

| Pitfall | Detail | Source |
|---|---|---|
| MSRV cliff | `esp-hal 1.3.0` needs Rust **1.100.0**; the Xtensa fork must match, or `rust-version` fails the build | [S4][S22] |
| Half-migrated embassy | `esp-hal-embassy 0.9.1` pins `esp-hal ^1.0.0-rc.0`; pairing it with 1.3.0 pulls two `esp-sync`/`embassy-*` generations | [S9][S4] |
| Transitive pins win | Slint's S3 boards pin `esp-hal = "~1.1.1"`: “sh8601-rs ... blocks moving to esp-hal 1.2 / esp-sync 0.3 ... drags in a second esp-sync that fails to build” | [S26] |
| Scaffold drift | “Each version of `esp-generate` targets a specific version of the ecosystem crates” | [S23] |
| `std` nightly pin | `esp-idf-template` pins `nightly-2026-10-19`: “newer nightlies cannot build `std` for ESP-IDF yet” (rust-lang/rust#164555) — relevant for RISC-V, S3 uses the fork | [S24] |
| opt-level sensitivity | In 1.3.0, flash/sleep ops on C5/C6/C61/H2/H4/P4/S31 and PSRAM on C5/C61/H4 “need esp-hal built at `opt-level` 2 or 3”; 0/1 panic. S3 is not listed, but debug profiles are not automatically safe | [S2] |
| Flash transport | S3 flashes over USB-Serial-JTAG **or** UART; USB-JTAG fails under WSL2. Default baud 115200 — set `ESPFLASH_BAUD`, e.g. `--baud 921600` | [S25] |

### 2.2 What the repository pins today, and how to run what exists (checked 2026-12-13)

Reading the files rather than trusting this document: `.cargo/config.toml` sets
`target = "xtensa-esp32-none-elf"`, `linker = "rust-lld"` and `build-std = ["core", "alloc"]`;
`rust-toolchain.toml` pins `channel = "esp"`. Two consequences bite anyone running a command
from memory:

- **`rust-toolchain.toml` applies to the whole workspace, including the host crates.** A
  plain `cargo test -p bitchat-proto` tries to build for Xtensa. Host work needs
  `RUSTUP_TOOLCHAIN=stable` (or `+stable`) *and* an explicit `--target <host triple>`, which
  is exactly what `.github/workflows/ci.yml` does; `dev.sh test` bakes both in.
- **`build-std` lists `alloc` as well as `core`.** The BLE spike links `alloc` through
  `esp-radio`/`trouble-host`, so `alloc` is rebuilt from source too and no `-Z build-std`
  appears on any command line. The BLE dependency set is the `p3-ble` feature, which is a
  *default* feature (disable it with `--no-default-features` to build no BLE at all).

The four host-testable crates and the command that runs them (all default-off features, no
hardware):

```sh
export PATH=/opt/cargo/bin:$PATH RUSTUP_TOOLCHAIN=stable CARGO_TARGET_DIR=/tmp/agent-target
HOST=$(rustc -vV | sed -n 's/^host: //p')
cargo test --locked -p cyd-board    --target "$HOST"                  # 23 tests
cargo test --locked -p bitchat-proto --target "$HOST" --features selftest  # 81 tests
cargo test --locked -p bitchat-mesh --target "$HOST"                  # 36 tests
cargo test --locked -p bitchat-noise --target "$HOST"                 # 17 tests
```

Counts are from a run on 2026-12-13, not from a README. `CARGO_TARGET_DIR` must be set in a
sandbox whose `target/` is root-owned (`docs/STATUS.md` §6). Per-crate detail lives in each
crate's `README.md`; the phase state lives in `docs/STATUS.md`.

---

## 3. BLE in Rust

### 3.1 Controller

`esp-radio 1.0.0-rc.0` is the only maintained Rust BLE controller for S3. `ble::controller::BleConnector` implements `bt_hci_transport::Transport` (0.1) and `bt-hci 0.9`'s `Transport` [S5]; the `ble` feature requires the `unstable` feature (its feature sets include `__has_unstable_feature_enabled`) [S5]. rc.0 is still fixing ACL/mbuf edge cases (#6448, #6799, #6932, #6958) [S5].

The S3 adapter (`src/ble/btdm/os_adapter_esp32c3_s3.rs`) exposes `Config::max_connections`, **default 6, valid 1..=10**, mapped to `ble_max_act`; controller task stack default 8192 B; `BuilderLite` generates `with_*` setters [S28]. So the controller supports up to 10 links on S3. For reference, ESP-IDF's NimBLE Kconfig defaults `BT_NIMBLE_MAX_CONNECTIONS` to **3** (range 1–9) and points at `BT_CTRL_BLE_MAX_ACT` for S3 [S29].

### 3.2 Host stacks

| Option | Version (date) | S3 status | Roles | Note |
|---|---|---|---|---|
| **trouble-host** | 0.8.0 (2026-08-25); git main uses `bt-hci 0.11` | **yes**, `examples/esp32` [S30][S31] | peripheral + central + GATT server/client + L2CAP CoC | `no_std`, MSRV 1.97 [S30] |
| **esp-idf-svc NimBLE wrapper** | added in 0.53.0 (2026-09-25); current 0.54.2 | yes | GAP adv, GATT server, GATT client (central), L2CAP | `std`; cfg-gated by sdkconfig [S20][S32] |
| **esp32-nimble** | 0.14.0 (2026-12-04) | yes (esp-idf-svc based) | server-centric | `std`/`no_std` features [S33] |
| **bleps** | repo only, last commit 2025-06-06 | historical | peripheral | trouble “was based on `bleps`” [S34][S30] |
| **Bluedroid** (`esp-idf-svc::bt`) | — | yes | classic + BLE (SPP/A2DP) | older BLE API [S20] |
| nRF SoftDevice | — | n/a | — | Nordic-only controller; no ESP32 equivalent (general knowledge, no source) |

`esp-idf-svc` does expose GATT server *and* client plus central connect: the module tree is `ble::{gap, gatt::{client, server}, l2cap}` behind `esp_idf_bt_nimble_gatt_server` / `esp_idf_bt_nimble_gatt_client`, and `examples/ble_gatt_client.rs` is documented as “a BLE GATT client (central) using the ESP IDF NimBLE bindings ... requires `CONFIG_BT_NIMBLE_GATT_CLIENT=y`” [S32][S35]. Scanning: the NimBLE `gap.rs` I read is advertising-centric, so scan-via-NimBLE-wrapper is **UNVERIFIED**; the Bluedroid wrapper has `bt_ble_gap_scanner.rs`, and raw `sys::ble_gap_disc` FFI is always available.

### 3.3 Central + peripheral simultaneously?

**Yes, with trouble-host.** Maintainer answer, issue #683 “Support for GAP dual role” (2026-09-10) [S36]:

```rust
let mut central = stack.central();
let mut peripheral = stack.peripheral();
let runner = stack.runner();
join(runner, central_task(central), peri_task(peripheral)).await;
```

It works because `Host::new(controller, &mut HostResources<P, CONNS, CHANNELS, ADV_SETS, BONDS>)` takes the connection count as a **const generic** and keeps all per-connection state in `HostResources` — fully static, no allocator [S37]. Each link is independently central or peripheral; advertising sets are separate (`ADV_SETS`). Host budget = `CONNS`, controller budget = `max_connections` (6/10) [S28]; multiple links are exercised in `ble_bas_central_multiple.rs` [S31].

For `esp-idf-svc`, NimBLE itself supports both roles at once, bounded by `BT_NIMBLE_MAX_CONNECTIONS` [S29]; I found no Rust example doing both in one binary — **UNVERIFIED** at wrapper level. The wrapper uses `'static` C callbacks, so you merge both event streams yourself [S35].

**On the board we actually have (BLE 4.2, classic ESP32) this is the top open risk, not a
solved question.** The dual-role capability above is a property of `trouble-host` + the
`esp-radio` HCI controller; whether that controller can hold a central and a peripheral link
at the same time on `esp32`, and how many links total, is untested
(`docs/STATUS.md` decision 0a). The spike is written — `firmware/src/bin/p3.rs`, feature
`p3-ble`, dependency set `esp-radio 1.0.0-rc.0` / `esp-rtos 0.5.0` / `trouble-host 0.8.0`, as
recorded in `firmware/Cargo.toml` — and **it has not been run**, so nothing in this section
should be read as evidence about the classic ESP32's controller. It **is** compiled by CI: the
`firmware` job builds with `cargo +esp build --release --locked` and asserts six binaries
(`bitchat-cyd`, `probe`, `p1`, `p2`, `p3`, `p4`), so the spike cannot rot silently — but
compiling is all CI proves, and only the board can answer the dual-role question.
Fallback if dual role fails is role time-slicing (`08` §4).

Fallbacks if `esp-radio`+`trouble` proves too unstable for the ship date: (1) C/ESP-IDF NimBLE behind a Rust FFI shim — boring, documented, multi-role proven, but C; (2) Zephyr + Rust — dual-role host exists, Rust integration is thin, **UNVERIFIED** in this pass; (3) split roles across two chips — highest BOM, lowest software risk.

---

## 4. Display and touch

Versions and dates from crates.io metadata [S49]; “commit” = last commit on the default branch (GitHub commit feed, 2026-12-12).

| Crate | Version (date) | Commit | Role | Verdict |
|---|---|---|---|---|
| `mipidsi` | 0.10.0 (2026-02-17) | 2026-11-14 | MIPI-DCS over SPI/parallel: ST7735, **ST7789**, ST7796, **ILI9341**, ILI9342C, GC9A01/9107, ILI9225/9486/9488, NV3007, RM67162 [S38] | **Recommended**, maintained, `batch` on by default |
| `display-interface-spi` | 0.5.0 (2024-01-12) | — | `WriteOnlyDataCommand` over `embedded-hal` SPI | stable, low churn |
| `embedded-graphics` | 0.8.2 (2026-02-15) | — | drawing primitives | good for widget-less UI |
| `u8g2-fonts` | 0.9.1 (2026-11-22) | — | bitmap fonts | active |
| `slint` | 1.19.1 (2026-11-24) | 2026-12-12 | declarative GUI + software renderer | solid for a real GUI, but its MCU ports pin `esp-hal ~1.1.1`; `05` §1.3 therefore starts with hand-rolled drawing and revisits Slint once it tracks 1.3 |
| `lvgl` / `lvgl-sys` | 0.6.2 (2023-04-02) | stale | binds **LVGL 8.3.5** (vendored C, `cc` + `bindgen 0.65`) | usable, ~3.7 years stale vs LVGL 9 [S39] |
| `xpt2046` | 0.3.0 (2022-04-21) | 2022-04-23 | resistive touch | **unmaintained**; expect to fork |
| `ft6x36` | 0.6.2 (2025-03-10) | 2025-08-06 | capacitive I²C | OK |
| `cst816s` | 1.0.1 (2025-07-30) | 2025-07-30 | capacitive I²C | OK |
| `cst328` | 1.0.4 (2026-05-06) | 2026-09-30 | capacitive I²C | OK, niche |
| `gt911` | 0.3.0 (2025-02-02) | 2025-02-02 | capacitive I²C | used by Slint BOX-3 [S27] |

No `esp-lcd` crate exists (crates.io 404). `esp-idf-hal` *does* have `lcd.rs`, but it is DSI-only — “available on ESP32-P4 and later chips” [S40] — useless for an S3 SPI panel. On `std` you either drive `mipidsi` over `esp-idf-hal` SPI, or call `esp_lcd_*` through `esp_idf_svc::sys`.

**None of the crates in the table above ended up in the repo, and the reason is worth keeping.**
`crates/cyd-board` drives the panel itself over `esp-hal` SPI in fixed chunks with no
framebuffer (`display.rs`, `hardware` feature) and decodes the XPT2046 itself
(`xpt2046.rs`, `touch.rs`). `mipidsi` would have brought its own `embedded-hal` SPI
abstraction for a panel whose controller is still unidentified, and `xpt2046 0.3.0` is two
years stale — "expect to fork" turned into "write the few hundred lines we can test": the
crate's 23 host tests cover RGB565 packing and clipping, the font, the XPT2046 rail filter,
the median, and the calibration/verification transform (including the measured taps from
the board). `embedded-graphics` is not a dependency either: the UI is not written yet (P7),
and drawing rectangles and 5×7 text into a stripe does not need it.

### 4.1 Slint on ESP32-S3: yes, with caveats

Slint's README claims support down to “microcontrollers such as STM32, ESP32, and RP2040” [S41], and `mcu-board-support` (1.20.0, `publish = false`, git-only) has S3 features: `esp32-s3-box-3`, `esp32-s3-lcd-ev-board`, `esope-sld-c-w-s3`, `waveshare-esp32-s3-touch-amoled-1-8`, `m5stack-cores3`, `m5stack-stopwatch` [S26]. The BOX-3 port is a complete reference for our exact problem [S27]:

- 240 MHz CPU, PSRAM via `esp_alloc::psram_allocator!(..., PsramMode::OctalSpi)`.
- `mipidsi` + `ILI9342CRgb565`, **blocking SPI at 40 MHz**, `SpiInterface` with a 512-byte static buffer, `ColorOrder::Bgr`, 180° rotation.
- `slint::platform::software_renderer` with `RepaintBufferType::ReusedBuffer` and a single **320-pixel `Rgb565Pixel` line buffer** (640 B) in a `StaticCell`.
- `gt911::Gt911Blocking` on I2C0 @400 kHz, including the GT911 address dance (0x14 vs 0x5D).
- Features: `slint/unsafe-single-threaded`, `slint/libm`, `renderer-software` [S26].

Slint's CHANGELOG still carries `esp-idf:` fixes through 1.19.x [S50]. Caveat: unpublished crate + a `~1.1.1` esp-hal pin that will fight yours [S26].

### 4.2 LVGL

`lvgl`/`lvgl-sys` 0.6.2 vendor LVGL **8.3.5** (verified in `vendor/lvgl/lvgl.h`: MAJOR 8, MINOR 3, PATCH 5) and build it with `cc` + `bindgen 0.65`, needing `lv_conf.h` via `DEP_LV_CONF_PATH` [S39]. It is `no_std`-capable and its `DrawBuffer`/`DisplayRefresh` types map onto an SPI flush callback, so it should build for `xtensa-esp32s3-none-elf` — but bindgen for a tier-3 target is the fragile step and the crate has had no release since LVGL 8.3. If you need LVGL, use LVGL 9 as an ESP-IDF C component (`esp_lvgl_port`) with a thin Rust shim.

**Recommendation:** Slint (git) for declarative UI; `embedded-graphics` + `u8g2-fonts` for a handful of screens with zero extra deps; LVGL only if the design is already LVGL-shaped. Touch: I²C capacitive (GT911 / CST816S / CST328) — maintained crates, 2 pins; avoid XPT2046 unless you accept owning the driver. **On this board the XPT2046 is not optional** — it is what the hardware has — so that cost was paid up front instead of deferred, and it is the one row of this section that is settled by code rather than by opinion (`crates/cyd-board`, `docs/bringup-log.md` §3). The GUI question stayed open the other way: no toolkit is a dependency yet, because P7 (UI) has not started (`05` §3, `05` §1.3).

---

## 5. Performance and limits

Datasheet v2.2: LX7 **dual-core up to 240 MHz**, **1329.92 CoreMark** at 240 MHz, **512 KB SRAM** + 16 KB RTC SRAM, 45 GPIOs, GDMA 5×TX/5×RX, in-package octal PSRAM 8 or 16 MB [S48]. Octal PSRAM: 80 MHz default, 120 MHz via `CONFIG_SPIRAM_SPEED` [S42]. None of that is the board in the repo: classic ESP32, no PSRAM, and the classic numbers are in `08` §2 (which marks them UNVERIFIED). The arithmetic below is still the right arithmetic — it is just the *no-PSRAM* column that matters now, §5.2.

### 5.1 Framebuffer arithmetic (derived, not measured)

`time = w*h*2*8 / f`, zero CPU cost for rendering:

| Panel | Frame bytes | @40 MHz | @80 MHz |
|---|---|---|---|
| 240×240 (1.3" ST7789) | 115,200 | 23.0 ms (43 fps) | 11.5 ms (87 fps) |
| 320×240 (ILI9342C / 2.8" ST7789) | 153,600 | 30.7 ms (33 fps) | 15.4 ms (65 fps) |
| 480×320 (ILI9488, 18-bit) | 307,200 | 61.4 ms (16 fps) | 30.7 ms (33 fps) |

Add fixed per-transaction overhead: ESP-IDF documents **20 + 8n/Fspi µs** per interrupt-driven transaction [S43]. A 640-byte line at 40 MHz is 128 + 20 = 148 µs; ×240 lines = 35.5 ms (≈28 fps) — line-at-a-time flushing wastes ~15 % of the bus. Hence: prefer few large DMA chunks; keep DMA buffers in internal RAM (PSRAM bursts work [S19] but share the SPI0/1 path with flash); above 40 MHz note the GPIO-matrix vs IOMUX caveat [S43].

### 5.2 Buffer strategies

| Strategy | RAM | Note |
|---|---|---|
| Full frame 320×240 RGB565 | 153.6 KB | only with PSRAM; competes with BLE heap — **unavailable on this board** |
| Half frame ×2 (double buffer) | 76.8 KB each | render/flush overlap, needs DMA — no PSRAM to put it in |
| **N-line buffer** (Slint) | 640 B per 320-px line | streaming, `RepaintBufferType::ReusedBuffer`, no tearing control |
| LVGL-style ~1/10 screen | ~15 KB | comparable trade-off |
| **Chunked writes, no buffer** (what `crates/cyd-board` does) | a 128-byte SPI chunk plus a stack scratch row | every operation is a clipped rectangle streamed through a window (`0x2A`/`0x2B`), RGB565 packed big-endian on the fly; a full-screen fill is therefore *visible as it is written*. The stripe budget in `08` §3 is the plan for scrolling |

Published, reproducible FPS for Rust GUIs on S3 + ST7789: **UNVERIFIED** — none found. Slint ships `SLINT_DEBUG_PERFORMANCE` [S41]; measure. My estimate from the arithmetic: line-buffered 320×240 with mostly-static screens and small dirty rects lands at 20–30 fps at 40 MHz. **Also UNVERIFIED for our board**: P1 and P2 ran visibly on hardware (owner-observed, 2026-12-12) but no frame time was instrumented, so there is no measured number here and none should be quoted.

---

## 6. Crypto

| Need | Crate (version) | `no_std` |
|---|---|---|
| X25519 | `x25519-dalek` 3.0.0 (2026-07-06) | yes; defaults `precomputed-tables`+`zeroize` [S44] |
| Ed25519 | `ed25519-dalek` 3.0.0 (2026-07-06) | yes; `alloc` optional [S44] |
| ChaCha20-Poly1305 | `chacha20poly1305` 0.11.0 (2026-06-28) | yes with `default-features = false` [S44] |
| SHA-2 | `sha2` 0.11.3 (2026-11-30) | yes with `default-features = false` [S44] |
| Noise | `snow` 0.10.3 (2026-12-01) | **yes, needs `alloc`**: “Snow can be used in `no_std` environments if `alloc` is provided”; must disable defaults and pick `use-chacha20poly1305`/`use-curve25519`/`use-sha2` [S45] |

Heap: `snow` allocates per handshake/transport state. With a 72 KB radio heap (the trouble S3 example uses `esp_alloc::heap_allocator!(size: 72 * 1024)` [S31]), budget a few KB per session and keep one long-lived session. **UNVERIFIED**: exact `snow` stack/heap numbers — undocumented upstream; measure with `esp-alloc`.

**The repo answered the `snow`-vs-hand-rolled question in code, not in this table: there is no
`snow`, and no allocator.** `crates/bitchat-noise` implements
`Noise_XX_25519_ChaChaPoly_SHA256` on `x25519-dalek` **2.x**, `chacha20poly1305` **0.10.x**
and `sha2` **0.11.x** (`default-features = false` in each case) — the *previous* majors of
`x25519-dalek` and `chacha20poly1305` compared with the newest rows in the table above, pinned
deliberately in the manifest rather than resolved by accident; bumping them is a separate, testable
change, not a documentation one. The crate is `#![no_std]`, `#![forbid(unsafe_code)]`,
allocation-free, and takes ephemeral secrets as inputs instead of owning a TRNG. Its 17 host tests
reproduce the two `Noise_XX_25519_ChaChaPoly_SHA256` transcripts (cacophony and snow) that upstream's
`bitchatTests/Noise/NoiseTestVectors.json` embeds, byte for byte — so "no alloc" cost nothing
in conformance. Consequence for the risk register below: the `alloc` requirement that made
`snow` awkward on this board is gone, and `docs/STATUS.md` decision 1 ("`snow` first") is
superseded by `crates/bitchat-noise`.

Hardware: the S3 has AES (incl. `aes::gcm::AesGcmContext`, added for S3 in 1.3.0), SHA, RSA and ECC accelerators, all behind esp-hal's `unstable` feature [S2][S46]. The S3 block diagram lists AES, SHA, RSA, HMAC and DS accelerators only [S48] — there is **no** X25519/Ed25519 accelerator, so dalek crates run in software; if handshake throughput matters prefer **P-256 ECDH (hardware ECC)** and **AES-128-GCM (hardware)** over X25519/ChaCha20 — the inverse of the usual Cortex-M advice. Versus mbedTLS through `esp-idf-svc::tls`: mbedTLS is already IDF-accelerated and best-tested, but costs `std` + the IDF build. RustCrypto cycle counts on LX7: **UNVERIFIED**, must be measured.

---

## 7. Async runtime and concurrency

`esp-rtos` provides (1) interrupt-mode executor, (2) multicore-aware thread-mode embassy executor, (3) embassy time driver, (4) timer waiter queue [S47]. It is a preemptive RTOS underneath (required by `esp-radio`'s Wi-Fi/BLE tasks), so priorities *and* `async` are available — unlike executor-only `esp-hal-embassy`.

```text
core 0: esp-rtos scheduler
  ├─ BLE controller task (esp-radio internal, 8192 B stack)
  └─ UI/display: embassy thread-mode executor, blocks on SPI flush
core 1: BLE host: join(runner, central_task, peripheral_task)
shared: heapless / embassy-sync Channel<UiCmd> and Channel<BleEvent>
```

Pitfalls:

- **`esp-hal` async drivers are `!Send`** (“they register interrupts on the current core”); to move one across cores, send the `Blocking` version and call `into_async` on the target core [S47].
- **Static allocation is mandatory**: `StaticCell` for SPI/DMA and render buffers (Slint does exactly this) [S27]; `HostResources<...>` for BLE [S37]; `esp_alloc::heap_allocator!` for radio and `snow`.
- **Never flush SPI inside a BLE callback**; the host is driven by the runner future — hand work to the UI task through a `Channel`.
- `embassy-executor 0.10` tasks are statically allocated at start; keep the `Spawner` (or static pools) for later spawns [S47].
- RTIC is **not** available on S3 (“only ESP32-C3 and ESP32-C6 are supported”) [S47].

On `std`, the equivalent is FreeRTOS tasks (`esp-idf-svc::thread`) with NimBLE in its own task and callbacks marshalled over `std::sync::mpsc` — simpler, but you inherit IDF task priorities and stack sizing.

---

## 8. Recommendation and risks

**Primary: `no_std` esp-hal stack** — `esp-hal 1.3.0` + `esp-rtos 0.5` + `esp-radio 1.0.0-rc.0` (`ble`, `unstable`) + `trouble-host` (git, `bt-hci 0.11` via `ExternalController`) + `mipidsi 0.10` + Slint `mcu-board-support` (git) or `embedded-graphics`. It is the only combination that satisfies central+peripheral in one Rust binary today, and it has an upstream, working S3 GUI reference.

**What was actually taken from that recommendation** (2026-12-13, read from the manifests):
`esp-hal 1.3.0` with feature `esp32`, `esp-bootloader-esp-idf 0.7.0`, `esp-println 0.18.0`
(UART backend); for the P3 spike `esp-radio 1.0.0-rc.0` (`ble`, `unstable`), `esp-rtos 0.5.0`,
`trouble-host 0.8.0` behind the `p3-ble` feature. **Not** taken: `mipidsi`, Slint,
`embedded-graphics`, `snow` — the display, touch and Noise layers are hand-written in
`crates/cyd-board` and `crates/bitchat-noise`. `trouble-host` here is the released 0.8.0 and
`bt-hci 0.10.1`, not the git/0.11 combination above; `esp-radio`'s own `bt-hci 0.9` copy is
still in the tree, which is legal because they are different semver ranges (the comment in
`firmware/Cargo.toml` spells this out).

| Option | Pros | Cons | Risk | Effort (est.) |
|---|---|---|---|---|
| **A** esp-hal + esp-radio + trouble + Slint/mipidsi | one language/build; dual role proven; tiny RAM; fast incremental builds; HW AES/SHA | BLE = `unstable` rc; Slint git-only and pins `~1.1.1`; no mbedTLS | **High** | 3–5 wk MVP, +2 wk hardening |
| **B** same, but `embedded-graphics` | removes Slint pin conflict; smallest footprint | you write widgets/layout | Medium | 3–4 wk |
| **C** esp-idf-svc (std) + NimBLE + mipidsi over IDF SPI | GATT server+client in-tree; mbedTLS/OTA; proven IDF BLE | long cold builds; sdkconfig cfg matrix; MSRV/IDF pins; `std` RAM | Medium-low technical | 2–4 wk + CI cache |
| **D** esp-idf-svc + LVGL 9 C component | best widget set; `esp_lvgl_port` handles DMA/tearing | C build + FFI; two languages | Medium | 4–6 wk |
| **E** C/ESP-IDF firmware, Rust for logic | maximum BLE maturity | defeats the purpose | Low technical | 2–3 wk |
| **F** Zephyr + Rust / two-chip split | qualified BLE host | **UNVERIFIED** Rust maturity; new toolchain | Unknown | 6+ wk |

Risks, ordered by expected pain:

1. **`esp-radio` BLE is `unstable` + rc** (four BLE fixes in rc.0 alone [S5]). Mitigation: pin exact versions; put BLE behind a trait so a C fallback is a swap.
2. **Pin collision** between `esp-hal 1.3.0` and Slint's `~1.1.1` [S26]. Mitigation: prototype Slint on 1.1.1 first, else option B.
3. **Toolchain drift**: MSRV 1.100.0 on a forked compiler; CI must pin the `esp` toolchain, not “latest” [S4][S22].
4. **SPI bandwidth vs UI ambition**: 320×240 full-screen animation cannot exceed ~33 fps at 40 MHz (≈28 fps practical). Set an animation budget early; 80 MHz + IOMUX pins helps.
5. **No maintained LVGL Rust port** → plan option D if the design assumes LVGL 9.
6. **Touch/crypto rot**: avoid XPT2046; hardware-accelerate P-256/AES, not X25519. **Half of this risk is now ours whatever we prefer**: the board has an XPT2046, the driver is written and accepted on hardware (12/12 taps, `crates/cyd-board`), so the cost is paid rather than avoided. The crypto half still holds — X25519/ChaCha20 run in software on this chip family, and no cycle counts have been measured.

Risks that this document did not list, now visible: **the BLE controller on a classic ESP32**
(decision 0a — dual role untested, §3.3) and **DRAM** (no PSRAM: BLE heap and display chunks
compete for the same internal SRAM, `08` §3, `08` §8).

---

## 9. Sources

- [S1] esp-rs/esp-hal README (devices, S3 target, licence) — https://github.com/esp-rs/esp-hal/blob/main/README.md
- [S2] esp-hal CHANGELOG (1.3.0 = 2026-12-07; MSRV bump; opt-level note; AES-GCM on S3) — https://github.com/esp-rs/esp-hal/blob/main/esp-hal/CHANGELOG.md
- [S3] crates.io `esp-hal` 1.3.0 — https://crates.io/crates/esp-hal
- [S4] esp-hal `Cargo.toml` (`rust-version = "1.100.0"`) — https://github.com/esp-rs/esp-hal/blob/main/esp-hal/Cargo.toml
- [S5] esp-radio CHANGELOG + `Cargo.toml` (bt-hci 0.9, `ble`+`unstable`) — https://github.com/esp-rs/esp-hal/blob/main/esp-radio/CHANGELOG.md
- [S6] crates.io `esp-rtos` 0.5.0 — https://crates.io/crates/esp-rtos
- [S7] esp-rtos README — https://github.com/esp-rs/esp-hal/blob/main/esp-rtos/README.md
- [S8] esp-hal issue #4221 (2025-10-01) — https://github.com/esp-rs/esp-hal/issues/4221
- [S9] crates.io `esp-hal-embassy` 0.9.1 deps — https://crates.io/crates/esp-hal-embassy/0.9.1
- [S10] Rust on ESP Book, Hardware Overview — https://github.com/esp-rs/book/blob/main/src/introduction/hardware-overview.md
- [S11] esp-rs/esp-idf monorepo README — https://github.com/esp-rs/esp-idf
- [S12] esp-idf-sys README (repo moved) — https://github.com/esp-rs/esp-idf-sys
- [S13] crates.io `esp-idf-sys`/`esp-idf-hal`/`esp-idf-svc` — https://crates.io/crates/esp-idf-svc
- [S14] esp-rs/esp-idf workspace `Cargo.toml` (MSRV 1.82) — https://github.com/esp-rs/esp-idf/blob/master/Cargo.toml
- [S15] esp-idf-sys BUILD-OPTIONS.md (`esp_idf_version` → v5.5.5) — https://github.com/esp-rs/esp-idf/blob/master/esp-idf-sys/BUILD-OPTIONS.md
- [S16] esp-idf-sys README (build downloads IDF; target table) — https://github.com/esp-rs/esp-idf-sys/blob/master/README.md
- [S17] espup README — https://github.com/esp-rs/espup
- [S18] Book: `probe-rs` (USB-JTAG-SERIAL on S3) — https://github.com/esp-rs/book/blob/main/src/getting-started/tooling/probe-rs.md
- [S19] esp-hal 1.3.0 SPI master docs — https://docs.espressif.com/projects/rust/esp-hal/1.3.0/esp32s3/esp_hal/spi/master/index.html
- [S20] esp-idf-svc CHANGELOG 0.53.0 (NimBLE wrappers) — https://github.com/esp-rs/esp-idf-svc/blob/master/CHANGELOG.md
- [S21] esp-idf-svc `tls.rs` — https://github.com/esp-rs/esp-idf-svc/blob/master/src/tls.rs
- [S22] esp-rs/rust branches (`esp-1.100.0.0` …) — https://github.com/esp-rs/rust/branches/all
- [S23] Book: `esp-generate` — https://github.com/esp-rs/book/blob/main/src/getting-started/tooling/esp-generate.md
- [S24] esp-idf-template README (`nightly-2026-10-19`, rust#164555) — https://github.com/esp-rs/esp-idf-template
- [S25] espflash README (USB-JTAG, WSL2, baud, runner) — https://github.com/esp-rs/espflash/blob/main/espflash/README.md
- [S26] Slint `mcu-board-support/Cargo.toml` (S3 features, `~1.1.1` pin comment) — https://github.com/slint-ui/slint/blob/master/examples/mcu-board-support/Cargo.toml
- [S27] Slint ESP32-S3-BOX-3 board (ILI9342C, 40 MHz SPI, 512 B SPI buf, 320-px line buf, octal PSRAM, GT911) — https://github.com/slint-ui/slint/blob/master/examples/mcu-board-support/esp32_s3_box_3/esp32_s3_box_3.rs
- [S28] esp-radio 1.0.0-rc.0 `src/ble/btdm/os_adapter_esp32c3_s3.rs` (`max_connections` 6, 1..=10, `ble_max_act`, 8192 B stack) — https://crates.io/crates/esp-radio/1.0.0-rc.0
- [S29] ESP-IDF NimBLE Kconfig (`BT_NIMBLE_MAX_CONNECTIONS`) — https://github.com/espressif/esp-idf/blob/master/components/bt/host/nimble/Kconfig.in
- [S30] Trouble README (hardware support, roles, MSRV 1.97) — https://github.com/embassy-rs/trouble
- [S31] Trouble `examples/esp32` (esp-hal 1.1.0, esp-radio beta via git rev, `ExternalController<_, 20>`, 72 KB heap) — https://github.com/embassy-rs/trouble/tree/main/examples/esp32
- [S32] esp-idf-svc `src/ble.rs`, `src/ble/{gap,gatt,l2cap}` — https://github.com/esp-rs/esp-idf-svc/tree/master/src/ble
- [S33] crates.io `esp32-nimble` 0.14.0 — https://crates.io/crates/esp32-nimble
- [S34] bjoernQ/bleps (last commit 2025-06-06) — https://github.com/bjoernQ/bleps
- [S35] esp-idf-svc `examples/ble_gatt_client.rs` (central via NimBLE) — https://github.com/esp-rs/esp-idf-svc/blob/master/examples/ble_gatt_client.rs
- [S36] Trouble issue #683 “Support for GAP dual role” (2026-09-10) — https://github.com/embassy-rs/trouble/issues/683
- [S37] Trouble `host/src/lib.rs` (`HostResources<…>`, `Host::new`, `Stack::build`) — https://github.com/embassy-rs/trouble/blob/main/host/src/lib.rs
- [S38] mipidsi README (model list, `batch`) — https://github.com/almindor/mipidsi
- [S39] `lvgl-sys` 0.6.2 (LVGL 8.3.5, `cc` + `bindgen 0.65`, `DEP_LV_CONF_PATH`) — https://crates.io/crates/lvgl-sys/0.6.2
- [S40] esp-idf-hal `src/lcd.rs` (DSI-only, P4+) — https://github.com/esp-rs/esp-idf/blob/master/esp-idf-hal/src/lcd.rs
- [S41] Slint README + `slint` 1.19.1 feature docs — https://github.com/slint-ui/slint/blob/master/api/rs/slint/README.md , https://docs.rs/slint/1.19.1/slint/platform/software_renderer/index.html
- [S42] ESP-IDF External SPI RAM (`CONFIG_SPIRAM_SPEED` 120 MHz, octal) — https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/api-guides/external-ram.html
- [S43] ESP-IDF SPI master (20+8n/Fspi µs; GPIO matrix ≤40 MHz) — https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/api-reference/peripherals/spi_master.html
- [S44] crates.io features: x25519-dalek 3.0.0, ed25519-dalek 3.0.0, chacha20poly1305 0.11.0, sha2 0.11.3 — https://crates.io/crates/x25519-dalek , https://crates.io/crates/chacha20poly1305 , https://crates.io/crates/sha2
- [S45] snow README, “`no_std` support and feature selection” — https://github.com/mcginty/snow
- [S46] esp-hal `src/{ecc.rs,rsa,aes,sha.rs}` — https://github.com/esp-rs/esp-hal/tree/main/esp-hal/src
- [S47] Book: Async Options (esp-rtos capabilities, `!Send` drivers, RTIC C3/C6) — https://github.com/esp-rs/book/blob/main/src/application-development/async.md
- [S48] ESP32-S3 Datasheet v2.2 — https://www.espressif.com/sites/default/files/documentation/esp32-s3_datasheet_en.pdf
- [S49] crates.io release metadata for all versions/dates cited in tables — https://crates.io
- [S50] Slint CHANGELOG (1.19.1 = 2026-11-24; `esp-idf:` entries) — https://github.com/slint-ui/slint/blob/master/CHANGELOG.md
- [S51] This repository, read 2026-12-13: `.cargo/config.toml`, `rust-toolchain.toml`, `Cargo.toml`, `firmware/Cargo.toml`, `.github/workflows/ci.yml`, `dev.sh`, `flash-host.sh`, `crates/{cyd-board,bitchat-proto,bitchat-mesh,bitchat-noise}/{Cargo.toml,src,tests}`, `docs/STATUS.md`, `docs/bringup-log.md`. Everything above that describes *this* project rather than the ecosystem comes from here, including the four test counts, which were produced by running the suites on 2026-12-13.

Two notes on the links above, checked 2026-12-13 with a browser user agent:

- Every `crates.io/crates/<name>` URL ([S3][S6][S9][S13][S28][S33][S39][S44]) answers **404 to
  non-browser clients** — crates.io's frontend is a single-page app. The machine-checkable
  forms are `https://crates.io/api/v1/crates/<name>` (200) and `https://docs.rs/<name>/<version>`
  (3xx). This is the same finding as `07-sources-and-verification.md` §3, not new breakage, and
  the URLs are left in place because they work in a browser.
- The Espressif PDFs ([S11][S48]) and every GitHub link still resolve.

### UNVERIFIED

- Cold build wall-clock for `esp-idf-sys` (minutes) — no published figure.
- Measured FPS of Rust GUIs on S3 SPI panels — all §5.1 numbers are arithmetic. None has been measured on our board either (§5.2).
- RustCrypto/`snow` cycle counts on Xtensa LX7 — must be measured. (The repo's Noise crate has no measured cost on target; it has only been host-tested.)
- `snow` heap/stack footprint — undocumented. Moot for this repo, which does not use `snow`.
- Scanning through esp-idf-svc's NimBLE wrapper — `gap.rs` is advertising-centric; may need FFI/Bluedroid.
- Zephyr + Rust dual-role viability — not investigated.
- Licence text of the Espressif radio blobs linked by `esp-radio`.
- Whether the classic ESP32's `esp-radio` controller supports central + peripheral at once, and how many links — the P3 spike exists but has not run (`docs/STATUS.md` decision 0a).
