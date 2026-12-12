# 06 — Dev environment plan: ESP32-S3 CYD firmware in Rust, from Docker

How to go from "empty repo + a CYD board in a drawer" to "flash and monitor from a
containerised toolchain" with the least host pollution. Written for this repository
(the single repo that also holds `docs/`). Everything here is designed so that the
host machine needs only Docker, a USB cable and udev rules.

Versions below were read from crates.io / Docker Hub / the esp-rs docs on
2026-12-12 and are the ones to pin:

| Tool | Version seen | Note |
|---|---|---|
| `espflash` / `cargo-espflash` | 4.7.0 (2026-10-29) | flashing + monitor |
| `esp-generate` | 2.0.0 (2026-10-27) | `no_std` project generator |
| `esp-hal` | 1.3.0 (2026-12-08) | HAL, stable 1.x API |
| `esp-radio` | 0.18.0 stable, 1.0.0-rc.0 pre-release (2026-12-10) | radio peripherals incl. BLE controller (BLE still behind its `unstable` feature) |
| `esp-rtos` | 0.5.0 (2026-12-08) | task scheduler for `esp-hal` apps |
| `esp-idf-hal` / `esp-idf-svc` | 0.48.0 / 0.54.2 | std/ESP-IDF path |
| `trouble-host` | 0.8.0 (2026-08-25) | BLE host (central+peripheral), MSRV 1.97 |
| `probe-rs-tools` | 0.32.0 | alternative debugger/flasher |
| image `espressif/idf-rust` | tags `esp32s3_latest`, `esp32s3_1.95.0.0`, … | official ESP-IDF Rust images |

---

**Implemented files.** The container described in this document exists in the
repository as `docker/Dockerfile`, `docker/entrypoint.sh`,
`docker/git-credential-gh.sh`, `docker/99-espressif.rules` and `compose.yaml`,
with usage notes in `docker/README.md`. The snippets below stay as the rationale;
when they disagree, the checked-in files win.

## 1. Decide the stack before you decide the container

Two independent toolchains exist, and the choice changes the image:

| | `no_std` route | `std` route |
|---|---|---|
| Crates | `esp-hal` 1.3 + `esp-radio` + `embassy`/`esp-rtos` | `esp-idf-hal`/`esp-idf-svc` on ESP-IDF v5.x |
| Compiler | Xtensa fork via `espup` (`xtensa-esp32s3-none-elf`) | same Xtensa toolchain + bindgen + cmake |
| BLE | `trouble-host` on `bt-hci` over the `esp-radio` controller | NimBLE bindings (`esp32-nimble` 0.14) |
| Build | fast-ish, no C SDK | slower, builds ESP-IDF C sources |
| Fit for bitchat | good: async BLE + no allocator pressure | good: more mature BLE, more RAM overhead |

Recommendation for this project: **`no_std` + `esp-hal` + `esp-radio` + `trouble-host`
+ `embassy`**, because `trouble-host` is the only Rust BLE host that gives you
central *and* peripheral roles plus GATT client *and* server from one codebase, which
is exactly bitchat's peer model (see `02-rust-on-esp32s3.md` for the risk list).
Keep the `std`/`esp-idf` route as the fallback if `trouble` blocks on
multi-connection behaviour.

## 2. Container strategy

Three ways to get a reproducible build; pick one and record it in the repo.

| Option | Image | Pros | Cons |
|---|---|---|---|
| A. Plain Debian + rustup + `espup` + `espflash` | `rust:1.9x-bookworm` | fully controlled, cached layer for the 1+ GB Xtensa toolchain | slow first build (~2–5 GB) |
| B. Official ESP-IDF Rust image | `espressif/idf-rust:esp32s3_latest` (or a pinned `esp32s3_<ver>` tag) | toolchain, `espflash`, `cargo-*` preinstalled; maintained by Espressif | large image, opinionated env, tag churn |
| C. Host toolchain, container only for CI | – | fastest iteration | defeats the purpose here |

Go with **A for local dev** (tiny, explicit, cacheable) and **B for CI/release**
(no drift from Espressif's supported combos). Both use the same `cargo` commands.

### 2.1 Dockerfile (option A, copy verbatim)

```dockerfile
# docker/Dockerfile
FROM rust:1.95-bookworm

# tools needed by espflash / bindgen / esp-idf builds
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config libssl-dev libudev-dev \
        python3 python3-pip python3-venv git curl ca-certificates udev \
    && rm -rf /var/lib/apt/lists/*

# Xtensa-enabled Rust toolchain (espup installs a nightly-derived `esp` toolchain)
RUN cargo install --locked espup && espup install
# `espup install --help` lists a target filter; trimming to esp32s3 only saves ~1 GB,
# but the flag name has changed between releases — check it against your espup version.

RUN . /root/export-rs.sh \
    && cargo install --locked espflash@4.7.0 cargo-espflash@4.7.0 esp-generate@2.0.0 \
    && rustup component add rustfmt clippy --toolchain esp

WORKDIR /work
ENTRYPOINT ["/bin/bash"]
```

Notes:

- `espup ... -x esp32s3` installs the `esp` toolchain and only the ESP32-S3 target.
- The image must contain the *Xtensa* toolchain; stock `rustup target add
  xtensa-esp32s3-none-elf` fails because upstream rustc has no Xtensa backend.
- `. /root/export-rs.sh` sets `PATH`/`LIBCLANG_PATH`; non-interactive `docker run`
  does not read `.bashrc`, so always source it explicitly or set `BASH_ENV`.
- If you use option B instead, skip all of the above:
  `docker run --rm -it -v "$PWD":/work -w /work --device=/dev/ttyACM0 --group-add dialout espressif/idf-rust:esp32s3_latest`.

### 2.2 Compose file with device passthrough and caches

```yaml
# docker-compose.yml
services:
  dev:
    build: { context: ., dockerfile: docker/Dockerfile }
    image: bitchat-cyd-dev
    working_dir: /work
    volumes:
      - .:/work                                  # the one and only repo
      - cargo-registry:/root/.cargo/registry      # cache crate downloads
      - cargo-git:/root/.cargo/git
      - target-cache:/target                      # keep target/ off the host FS (NOT /work/target: a named volume under the bind mount is root-owned)
    environment:
      - ESPFLASH_PORT=/dev/ttyACM0
      - CARGO_TARGET_DIR=/target
      - RUST_BACKTRACE=1
    devices:
      - /dev/ttyACM0:/dev/ttyACM0                 # ESP32-S3 native USB (USB-Serial-JTAG)
    group_add: [dialout]
    stdin_open: true
    tty: true

volumes:
  cargo-registry:
  cargo-git:
  target-cache:
```

Points that are easy to get wrong:

- **Device, not privileged.** Mount only the serial node
  (`/dev/ttyACM0` for the S3's built-in USB-Serial-JTAG, `/dev/ttyUSB0` if your
  board revision has a CH340/CP210x bridge). `--privileged` is not needed and
  breaks the idea of a disposable container.
- **Group.** On the host `ls -l /dev/ttyACM0` usually shows `dialout`; pass
  `--group-add dialout` (or the numeric GID) or the container cannot open the port.
- **Hot-plug.** A container started before the board is plugged in has no
  `/dev/ttyACM0`. Either plug in first, or run the container with
  `--device-cgroup-rule`, or restart it. Simplest: plug in, then `docker compose up`.
- **Target cache.** Bind-mounting `target/` across a container boundary works but
  is slow on macOS/Windows; use the named volume above, and `cargo clean` inside
  the container when switching toolchains.

### 2.3 A wrapper so nobody memorises the commands

The repository ships `./dev.sh` for exactly this (see `docker/README.md`); the
Makefile sketch below is kept to show what it replaces.

```make
# Makefile (excerpt)
SHELL := /bin/bash
RUN   := docker compose run --rm dev bash -lc 'source /root/export-rs.sh &&

gen:      ; $(RUN) esp-generate --chip esp32s3 firmware'
build:    ; $(RUN) cargo build --release'
flash:    ; $(RUN) espflash flash --monitor --port $$ESPFLASH_PORT target/xtensa-esp32s3-none-elf/release/bitchat-cyd'
erase:    ; $(RUN) espflash erase-region 0x0 0x8000 --port $$ESPFLASH_PORT'
size:     ; $(RUN) cargo size --release'
fmt:      ; $(RUN) cargo fmt --all -- --check'
clippy:   ; $(RUN) cargo clippy --all-targets -- -D warnings'
```

`cargo espflash flash --monitor` also works and rebuilds via cargo; using the
`espflash` binary directly on the ELF keeps flashing independent of the build.

### 2.4 If the agent (Vibe) should build and flash too: one image, not two

The toolchain image above and the agent sandbox are usually two different
containers, and nested Docker is not a way out: the `vb` sandbox this research
ran in has **no Docker binary and no Rust toolchain** (verified: Debian 13
"trixie", `uid=0`, `python3` 3.14.11, `uv`, `vibe 3.2.3` at `/root/.local/bin/vibe`,
no `docker`, no `rustc`). So "the agent flashes the board" requires the
toolchain to live **inside the same image the agent runs in**.

Two builds, one of them is right:

| Approach | Dockerfile shape | Verdict |
|---|---|---|
| Add Rust to the agent sandbox image | `FROM <vb sandbox base>` + rustup + `espup install` + `espflash` + `probe-rs` | **preferred**: keeps the agent's own runtime (python, uv, `vibe`) intact, one image to launch, `--device` passthrough available to the same process the agent runs commands in |
| Add the agent to the toolchain image | `FROM debian:trixie` + `curl … uv` + `uv tool install mistral-vibe` + rust toolchain | works, but you re-build the agent runtime yourself and must keep `vibe` upgraded |

Concretely, layering Rust onto the sandbox base (order matters: the big Xtensa
download goes late, the small, frequently-changed steps early):

```dockerfile
# docker/Dockerfile.agent-dev  — image that runs Vibe AND can flash the board
FROM <your vb sandbox base image>          # Debian trixie + python3.14 + uv + vibe

RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config libssl-dev libudev-dev udev \
    && rm -rf /var/lib/apt/lists/*

# Rust for xtensa + flash/monitor/debug tooling (largest layer, last)
RUN . /root/.cargo/env 2>/dev/null || true; \
    cargo install --locked espup && espup install && \
    cargo install --locked espflash@4.7.0 cargo-espflash@4.7.0 esp-generate@2.0.0
# esptool as a fallback flasher if espflash cannot open the port
RUN uv tool install esptool || pip install --no-cache-dir esptool
```

Operational rules for that single image:

- **Never bake secrets in.** `MISTRAL_API_KEY` (and `GH_TOKEN` if used) come from
  `--env` / `--env-file` at run time, and `VIBE_HOME` stays on a mounted volume
  (`/workspace/.vb/.vibe` in this sandbox) so keys and sessions survive rebuilds.
  The repository's implementation goes one step further: credentials exported on
  the first run are captured into a dedicated `vibe-secrets` volume
  (`~/.secrets/env`, mode 0600, key whitelist, never `source`d) and reused on later
  runs, so `docker compose down` / image rebuild / reboot do not require the
  environment again. Repo `.env` files stay masked with `/dev/null`, so the only
  ingress is the environment and the only persistence is that volume.
- **Pass the device at run time:** `--device=/dev/ttyACM0 --group-add dialout`
  (see §3 for the udev rule and the macOS/WSL caveats). Without it the agent can
  compile but not flash.
- **Never `--privileged`**, and mount only the one serial node.
- Size: expect roughly 4–6 GB on disk (Xtensa toolchain ~1.5 GB, Rust targets and
  registry caches the rest). Keep `target/`, `~/.cargo/registry` and `~/.rustup`
  as named volumes so rebuilds do not re-download.
- The image is a **host-controlled** artefact: `docker build` runs on the host
  with the host's network, and the board stays on the host's USB bus. The agent
  inside gets exactly two new capabilities: a compiler and one char device.

If you cannot add Rust to the sandbox image, the fallback that still keeps the
agent productive is **flash from the host**: the agent writes code and runs
`cargo build` in the toolchain container (no device), then a host-side `make flash`
does the USB work. It costs one manual step per iteration and removes the
agent's ability to read boot logs after a crash — which is the single most
useful debugging signal on this project.

## 3. Host prerequisites

### 3.1 Linux

```bash
# udev rule for Espressif USB devices (native USB-Serial-JTAG + USB JTAG)
sudo tee /etc/udev/rules.d/99-espressif.rules >/dev/null <<'EOF'
SUBSYSTEM=="usb", ATTRS{idVendor}=="303a", MODE="0666", GROUP="dialout"
SUBSYSTEM=="tty", ATTRS{idVendor}=="303a", MODE="0666", GROUP="dialout"
EOF
sudo udevadm control --reload-rules && sudo udevadm trigger
sudo usermod -aG dialout "$USER"   # log out/in afterwards
```

Merely adding yourself to `dialout` is not enough on a fresh machine — the
`uaccess`/`MODE` rule or a full logout is needed for the container to see a
writable node.

### 3.2 macOS and Windows

- macOS: no udev; `--device` is not supported by Docker Desktop at all. Either run
  the toolchain natively (`espflash` from crates.io) or use a Linux VM.
- Windows: WSL2 + `usbipd-win` (`usbipd attach --wsl --busid <id>`), then Docker
  inside WSL2 with `--device=/dev/ttyACM0`. Native Docker Desktop on Windows cannot
  pass USB serial devices.

## 4. First bring-up checklist (board-side)

1. Identify the board revision before writing any pin constants: ESP32-S3 CYD
   variants differ in display controller (ST7789 vs ILI9341), touch controller
   (XPT2046 on SPI, or CST820/CST328/GT911 on I2C) and backlight pin. See
   `01-hardware-esp32s3-cyd-touch.md`.
2. `espflash board-info` — confirms chip (ESP32-S3), flash size, MAC, and whether
   the USB-Serial-JTAG is the port you think it is.
3. Flash a 10-line "hello, LED/serial" `esp-hal` binary before touching the display.
4. Then a display smoke test (solid colour fills, 240×320), then touch coordinates,
   then BLE advertising with the bitchat service UUID, then GATT connect from a
   phone, and only then the protocol itself.
5. Keep a `docs/bringup-log.md` with the exact board SKU, MAC, flash size, and the
   pin map that worked. This is the single most valuable artefact for the next
   person with a slightly different yellow board.

## 5. Suggested repository layout (one repo)

```
/workspace
├── Cargo.toml            # workspace: firmware + shared crates
├── firmware/             # esp-hal binary crate (bin: bitchat-cyd)
├── crates/
│   ├── bitchat-proto/    # no_std wire format: packets, TLV, padding, fragments
│   ├── bitchat-noise/    # Noise XX over RustCrypto (or snow), no_std
│   └── cyd-board/        # pin map + display/touch init for the chosen CYD SKU
├── docs/                 # this research tree + bringup log + ADRs
├── docker/               # Dockerfile, udev rules
├── docker-compose.yml
├── Makefile
├── rust-toolchain.toml   # channel = "esp" for the Xtensa fork
└── .gitignore            # .research/, target/, sdkconfig, *.bin, *.elf
```

Why a workspace and not one crate: the protocol and Noise layers are pure logic and
must be unit-testable on the host (`cargo test` on x86 with `std`), which is how you
avoid debugging crypto over UART on a $15 board.

## 6. Testing without wearing out the flash

- **Host tests:** `crates/bitchat-proto` and `bitchat-noise` compile for
  `x86_64-unknown-linux-gnu` with `std` behind a feature flag; replay captured
  packets as fixtures. Upstream's own test vectors
  (`BitFoundationTests/WireFormatVectorTests.swift`, `BinaryProtocolTests.swift`)
  are the best corpus to port.
- **Two boards:** the cheapest interop test. One in peripheral role, one central.
- **Phone:** nRF Connect / LightBlue to verify the service UUID and characteristic
  properties before blaming your code.
- **Sniffer:** nRF52840 dongle with the Nordic sniffer firmware, or a second
  `esp-hal` board in scan-only mode printing advertisements — the ESP32-C6
  reference firmware's `stealth` mode is exactly this idea
  (`04-bitchat-esp32-repo-analysis.md`, §2).
- **QEMU:** Espressif maintains a QEMU fork with ESP32-S3 support, but radio
  emulation is absent, so it only helps for crash-hunting in non-BLE code.

## 7. CI outline

```yaml
# .github/workflows/ci.yml (sketch)
jobs:
  build:
    runs-on: ubuntu-latest
    container: espressif/idf-rust:esp32s3_latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets -- -D warnings
      - run: cargo build --release --target xtensa-esp32s3-none-elf
      - run: cargo test --workspace --exclude firmware   # host tests of proto/noise
```

CI cannot flash; keep the flash path human or self-hosted-runner only.

## 8. Failure modes to expect

| Symptom | Likely cause | Fix |
|---|---|---|
| `error: no such command: '+esp'` (help: "invoke `cargo` through `rustup`") | something put a *real* `cargo` ahead of rustup's shim on `PATH` — the esp toolchain dir ships its own `cargo`/`rustc`, which ignore `+toolchain` and `rust-toolchain.toml` | keep `/opt/cargo/bin` (shims) first; `docker/entrypoint.sh` §4 does this and now *verifies* it (`cargo +esp --version`) at startup. Hit for real on 2026-12-12. |
| `error: toolchain 'esp' is not installed` | `export-rs.sh` not sourced in the non-interactive shell | `bash -lc 'source /root/export-rs.sh && …'` |
| `can't find crate for core` / E0463 | built for host target instead of `xtensa-esp32-none-elf` | add `--target`, or set it in `.cargo/config.toml` |
| `Failed to connect to the target` / timeout | board in a weird state, wrong port, USB hub | hold BOOT while resetting, try another cable (data-capable!) |
| `Permission denied: /dev/ttyACM0` | container lacks the device or the group | `--device`, `--group-add dialout`, udev rule |
| Flashes but nothing on serial | USB-Serial-JTAG vs UART console mismatch | set the log output to the USB-Serial-JTAG (`esp-println` feature) |
| Display stays white | backlight pin not driven / wrong display controller | drive BL pin, try ILI9341 vs ST7789 init |
| Touch always (0,0) | wrong bus: XPT2046 needs SPI + IRQ pin; CST8xx needs I2C addr 0x15 | verify SKU against the hardware doc |
| Linker: region `dram0_0_seg` overflow | static buffers too large (2048-byte packet buffers, LVGL draw buffers) | move buffers to PSRAM, shrink LVGL buffer, enable `opt-level="s"` |

## 9. What I could not verify in this session

- No ESP32-S3 hardware or Xtensa toolchain is available in this sandbox, so the
  Dockerfile, Makefile and CI sketch above are **unverified**; treat them as a
  starting point and validate step 1–4 of §4 on real hardware.
- The exact udev behaviour depends on the distro's policy for `dialout`; the
  `uaccess` tag may be preferable on desktop systems.
- Board-specific pin maps are in `01-hardware-esp32s3-cyd-touch.md`; confirm against
  your silkscreen before hard-coding.

## 10. Sources

- esp-rs book, toolchain and template guidance: <https://docs.esp-rs.org/book/>
- `espflash` (flashing/monitor, USB-Serial-JTAG): <https://github.com/esp-rs/espflash> and <https://docs.rs/espflash>
- `esp-generate` project generator: <https://docs.rs/esp-generate>
- `esp-hal` (stable 1.x): <https://github.com/esp-rs/esp-hal>, <https://docs.rs/esp-hal>
- `esp-radio`, `esp-rtos`: <https://docs.rs/esp-radio>, <https://docs.rs/esp-rtos>
- `trouble-host` BLE host incl. ESP32 controller and MSRV: <https://github.com/embassy-rs/trouble>
- Official ESP-IDF Rust images and tags: <https://hub.docker.com/r/espressif/idf-rust/tags>
- `probe-rs`: <https://probe.rs/>
- espup: <https://github.com/esp-rs/espup>
- Upstream wire-format test corpus: <https://github.com/permissionlesstech/bitchat/tree/main/localPackages/BitFoundation/Tests/BitFoundationTests>
