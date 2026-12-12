# firmware/ — Phase P0 skeleton

A deliberately boring binary whose only job is to prove the **build → flash →
monitor** loop works on the real board. It is not bitchat yet: no display, no
touch, no BLE, no protocol. Acceptance criterion is the roadmap's (docs/research/05
§3, P0): the log appears in `espflash monitor`.

## The board it targets (read this first)

`espflash board-info`, 2026-12-12:

```
Chip type: esp32 (revision v3.1)   Flash size: 4MB   Features: WiFi, BT, Dual Core, 240MHz
```

**Classic ESP32, not ESP32-S3** — no USB-Serial-JTAG, no PSRAM, 4 MB flash, BLE 4.2.
Consequences baked into this crate and `.cargo/config.toml`:

| S3 assumption | Reality here |
|---|---|
| target `xtensa-esp32s3-none-elf` | `xtensa-esp32-none-elf` |
| logs over USB-Serial-JTAG | logs over **UART0 at 115200** through the CH34x/CP210x bridge (`esp-println` backend `uart`) |
| 8/16 MB flash, PSRAM for framebuffers | 4 MB, no PSRAM: the RGB565 framebuffer budget in `05` §2.1 does not apply |
| BLE 5, dual-role comfortable | BLE 4.2; dual-role needs a fresh look (see STATUS §4) |

## What it does

```
bitchat-cyd P0 skeleton v0.1.0
chip: classic ESP32 (4 MB flash, no PSRAM)
heartbeat GPIO4 every 500ms
if you can read this, flashing and monitor work
tick 0
tick 1
…
```

* One line per 500 ms. Tick numbers are monotonic per boot: watching them restart
  distinguishes "the app reset" from "the monitor reconnected" — the cheap crash
  detector, and the reason the log is the acceptance criterion rather than the LED.
* GPIO4 is toggled in the same loop: in the classic CYD map (bringup log §4a
  candidate B) it is one of the discrete RGB LEDs, so on this board it should
  actually blink. It is still a *hypothesis* until P0.5 confirms the pin map, which
  is why nothing else is driven yet.
* Panics print a `PANIC: …` line (with file:line) and halt instead of vanishing.

## The P0.5 probe (`src/bin/probe.rs`)

A second, throwaway binary in the same package. It exists to turn "a Sunton-style
CYD" into a pin map, and it is deleted once `docs/bringup-log.md` §2–§4b are filled.

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/probe ./flash-host.sh
```

It prints one `PROBE …` line per step and expects you to watch the panel:

1. I²C scan on two pin pairs (16/17 and 22/23) — a hit means a capacitive controller
   with an address; silence points at the resistive XPT2046 on SPI;
2. backlight candidates GPIO21, then GPIO27, high for 3 s each — which one lights the
   panel;
3. generic ILI9341/ST7789 init on SCLK 14 / MOSI 13 / CS 15 / DC 2, filling magenta
   then red, green, blue, white for 3–5 s each, with INVON alternating per attempt.

How to read it: garbled or offset image = wrong pins or too fast a clock; correct
shapes but wrong colours = BGR/INV setting; blank = wrong controller or no backlight.
Paste the log into the bring-up log; that is the deliverable, not the binary.

Free DRAM is deliberately not measured here — it needs an allocator and belongs with
the BLE heap at P3 (`docs/research/08` §3).

## Build, flash, monitor

Build in the dev container, flash from the host (Docker on macOS cannot pass the USB
serial device into a container):

```sh
./flash-host.sh            # build in the container, copy ELF out, flash + monitor
./flash-host.sh board      # espflash board-info (read-only, ~10 s)
./flash-host.sh monitor    # just the log
```

On Linux, where passthrough works, `./dev.sh build` / `./dev.sh flash` do the same
thing. The agent cannot do any of this: no board is attached to the sandbox. Both
arches are compiler-verified here — `xtensa-esp32` (current target) and
`xtensa-esp32s3` (before the board turned out to be a classic ESP32).

## What success and failure look like

| Symptom | Meaning |
|---|---|
| banner + rising `tick N` | P0 passed, move to P0.5 (the probe) |
| boot ROM text, then nothing | app did not start: wrong chip/target flashed, or monitor on the wrong port |
| `PANIC: …` | reported at the panic site |
| ticks restart from 0 repeatedly | brownout or watchdog reset — record it in the bring-up log |
| `espflash` sees no port | the bridge driver, `brltty`/`ModemManager` (Linux), or set `ESPFLASH_PORT` |
| `error: failed to create directory '…/target/release'` | a stale, root-owned `target-cache` volume from an image that used `/work/target`: `docker volume rm bitchat-cyd_target-cache`, then rebuild. `CARGO_TARGET_DIR` is `/target` now (outside the bind mount) exactly so this cannot happen |
| `error: no such command: '+esp'` | a real `cargo` precedes rustup's shims on `PATH`; rebuild the image (`./dev.sh build`) — `docker/entrypoint.sh` now puts `/opt/cargo/bin` first and verifies it at startup |
| garbage characters | baud mismatch: `espflash monitor` defaults to 115200, which matches |

## Build decisions worth knowing (2026-12-12)

* **`linker = "rust-lld"`.** rust-lld ships inside the esp toolchain (MabezDev LLVM
  fork) and links Xtensa, so the separate `xtensa-esp32-elf-gcc` binutils package is
  not required. Consequence: no gcc-driver flags — the `esp-generate` scaffold's
  `-nostartfiles` is rejected by lld ("unknown argument"), and startup is handled by
  `linkall.x` anyway.
* **No `esp_hal::delay`**: it sits behind esp-hal's `unstable` feature in 1.3.0, so
  the skeleton busy-waits on `Instant`: fine at 500 ms, revisit for P1.
* **`esp-println` with `default-features = false`**: its build script panics if more
  than one backend is enabled, and the default `auto` counts as one.
* **Version pins**: esp-hal 1.3.0, esp-bootloader-esp-idf 0.7.0, esp-println 0.18.0;
  `Cargo.lock` is committed, as `docs/research/02` requires.

## Verified, and not

Verified here (container, no board): `cargo build --release`, `cargo clippy
--release -- -D warnings` and `cargo fmt --check` pass, the ELF is a
`Tensilica Xtensa` binary, and `espflash save-image --chip esp32 --flash-size 4mb`
accepts it (85 KB app, 2.07 % of the table).

Verified on hardware too: **P0 passed on 2026-12-12** — this binary was flashed on
board C through the CH340 bridge and its tick line appeared on UART0 at 115200 in
`espflash monitor` (`docs/bringup-log.md` §6). What is *not* recorded is whether the
GPIO4 heartbeat is visible on the board: that is a pin-map question for P0.5, not a
P0 one.
