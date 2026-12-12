# firmware/ — ESP32 CYD firmware, phase by phase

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

It is a **one-shot scripted sequence**, not a loop, and every step prints
`PROBE t=<ms> step=N …` so the panel and the log are correlated by timestamp rather
than memory. Run it once and read the steps off:

1. `step=0` — both backlight candidates low for 5 s: is the panel dark? If it still
   glows, the backlight is hardwired.
2. `step=1` / `step=2` — GPIO21 then GPIO27 high, 5 s each, with dark gaps between:
   which one lights the panel.
3. I²C scan on 16/17 and 22/23 — a hit is a capacitive controller with an address;
   silence points at the resistive XPT2046 on SPI.
4. `step=3` — generic init with INVON=off, filling white, red, green, blue, black
   (4 s each): are the primaries correct, is the fill full-screen, is it clean?
5. `step=4` — same init with INVON=on, white then black first: do white and black
   swap? That is how the controller type is decided (ILI9341-like wants INVOFF,
   ST7789-IPS wants INVON).
6. `step=6` — XPT2046 presence test on its own bus (SPI3: SCLK 25, MOSI 32, MISO 39,
   CS 33, PENIRQ 36): idle readings, then a verdict. Constant `0x000`/`0xFFF` means no
   chip at that wiring; plausible, slightly noisy values mean the pins are right.
7. `step=7` — a 10 s window that prints `TOUCH THE PANEL NOW` then reports the spread
   of X and Y samples: a spread above 150 counts means the values track the finger.
8. `step=8` — polls PENIRQ (pull-up) for 6 s and reports whether the line moves when
   you touch and release.
9. `step=5` — rests holding magenta so the panel can be inspected at leisure.

Paste the log into the bring-up log; that is the deliverable, not the binary. (An
earlier looping version alternated passes forever, which made "which pass is on
screen" and "was it lit before the sweep" impossible to answer — hence one-shot.)

Free DRAM is deliberately not measured here — it needs an allocator and belongs with
the BLE heap at P3 (`docs/research/08` §3).

## The P1 display demo (`src/bin/p1.rs`)

Acceptance test for `crates/cyd-board`: does the driver draw what it should?

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/p1 ./flash-host.sh
```

It prints a marker per step and paints, in order: full-screen WHITE, RED, GREEN, BLUE,
BLACK (1.2 s each), then six vertical bars (RED GREEN BLUE CYAN MAGENTA YELLOW) with a
2-px white border, then text `P1 OK` / `CYD 240X320`, then a `TICK` counter that
increments once a second in place.

Read it as: wrong colours on the fills or swapped bars = BGR/MADCTL, not a broken
driver; inverted image = flip `Config::inverted` (ST7789 wants INVON, ILI9341 does
not); smearing around the counter = the panel is being written while it scans out
(there is no framebuffer to double-buffer, so keep animated regions small).

## The P2 touch demo (`src/bin/p2.rs`)

Acceptance test for the XPT2046 driver: does a tap land where it should?

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/p2 ./flash-host.sh
```

Three passes, all announced on the panel and on the serial log:

1. **Calibration** — tap each corner target in the order it appears (top-left, top-right,
   bottom-left, bottom-right). It prints `P2 <CORNER>: raw=(x, y)` for each and then a
   single `P2 calibration: x_min=… y_min=… swap=… invert_x=… invert_y=…` line. Swap and
   inversion are *derived* from where the taps landed, not assumed.
2. **Tolerance** — the same four corners again; each reports
   `target=(tx,ty) got=(x,y) dx=… dy=… err=…px`, and the run ends with the worst error.
   Under ~25 px is a pass; a large but consistent offset means the calibration span is
   short, a swap/invert error means the corner pass was mis-tapped.
3. **Live** — draw with a finger and coordinates stream as `P2 live: (x, y)`.

Nobody should have to guess x from y here: if the axes come out transposed or mirrored,
the corner pass detects it and the printed line says so.

## The P4 codec self-test (`src/bin/p4.rs`)

Answers a different question from the host tests: does the **board** turn the same
vectors into the same bytes? The host is `std` on a 64-bit little-endian CPU; the board is
`no_std` on 32-bit Xtensa. `u64` timestamps, big-endian `u16` fragment fields, shifts,
`usize` width and alignment are exactly what a host run cannot prove on the target's
behalf.

```sh
ELF_REL=/target/xtensa-esp32-none-elf/release/p4 ./flash-host.sh
./dev.sh monitor
```

The cases are not written here: they live in `bitchat-proto`'s `selftest` module, gated
behind its `selftest` feature, and `crates/bitchat-proto/tests/selftest.rs` runs the very
same function on the host. So a typo in a vector constant fails `./dev.sh test` rather
than only failing when somebody next attaches a board.

Expected output — ten cases, then a verdict:

```
P4 PASS frame_v1_public_round_trip
P4 PASS announce_full_round_trip
P4 PASS peer_id_sha256
P4 PASS fragment_split_and_reassemble
P4 PASS private_message_round_trip
P4 PASS file_packet_round_trip
P4 PASS peer_state_round_trip
P4 PASS inner_envelope_and_alias
P4 PASS capabilities_minimal_le
P4 PASS signing_preimage_foreign_frame
P4 summary: 10/10 passed
P4 RESULT: OK - board codec matches upstream vectors
```

A failure names the case and the first differing byte (`got 0x… want 0x…`), which is
usually enough to tell an endianness bug from a wrong constant without a debugger.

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
