# 06 — Dev environment: ESP32 CYD firmware in Rust, from Docker

How to go from "empty repo + a CYD board in a drawer" to "flash and monitor from a
containerised toolchain" with the least host pollution. Written for this repository
(the single repo that also holds `docs/`). Everything here is designed so that the
host machine needs only Docker, a USB cable and udev rules.

**Status, 2026-12-13:** the container described below is built, committed and in
daily use — it compiled and flashed every phase up to P2 on the board. This note was
re-checked line by line against `docker/Dockerfile`, `docker/entrypoint.sh`,
`compose.yaml`, `compose.macos.yaml`, `dev.sh`, `flash-host.sh` and
`.github/workflows/ci.yml` on that date; where this note and those files disagree, the
files win. It is a classic **ESP32** board, not an S3 (see `08`), so every
`xtensa-esp32s3-none-elf` below would be a bug.

Versions below were read from crates.io / Docker Hub / the esp-rs docs on
2026-12-12 and re-checked against `crates.io/api/v1` on **2026-12-13** — all still
current that day, but this ecosystem moves weekly, so re-read before pinning:

| Tool | Version seen | Note |
|---|---|---|
| `espflash` / `cargo-espflash` | 4.7.0 (2026-10-29) | flashing + monitor; pinned in the image as `PIN_ESPFLASH` |
| `esp-generate` | 2.0.0 (2026-10-27) | `no_std` project generator; installed, not used any more (the tree exists) |
| `esp-hal` | 1.3.0 (2026-12-08) | HAL, stable 1.x API |
| `esp-radio` | 0.18.0 stable, 1.0.0-rc.0 pre-release (2026-12-10) | radio peripherals incl. the BLE controller; the workspace pins **1.0.0-rc.0** and its `ble` + `unstable` features |
| `esp-rtos` | 0.5.0 (2026-12-08) | task scheduler for `esp-hal` apps |
| `esp-idf-hal` / `esp-idf-svc` | 0.48.0 / 0.54.2 | std/ESP-IDF path — **not used** |
| `trouble-host` | 0.8.0 (2026-08-25) | BLE host (central+peripheral), MSRV 1.97; pinned |
| `probe-rs-tools` | 0.32.0 (2026-07-22) | optional debugger/flasher, `INSTALL_PROBE_RS=true` |
| image `espressif/idf-rust` | tags `esp32s3_latest`, `esp32s3_1.95.0.0`, … | not used: the repo builds its own image |

---

**Implemented files.** The container described in this document exists in the
repository as `docker/Dockerfile`, `docker/entrypoint.sh`,
`docker/git-credential-gh.sh`, `docker/99-espressif.rules`, `compose.yaml`,
`compose.macos.yaml`, `dev.sh` and `flash-host.sh`, with usage notes in
`docker/README.md`. The snippets below are the rationale; when they disagree, the
checked-in files win.

## 1. Decide the stack before you decide the container

Two independent toolchains exist, and the choice changes the image:

| | `no_std` route | `std` route |
|---|---|---|
| Crates | `esp-hal` 1.3 + `esp-radio` 1.0.0-rc.0 + `esp-rtos` 0.5 + `embassy-executor` 0.10 | `esp-idf-hal`/`esp-idf-svc` on ESP-IDF v5.x |
| Compiler | Xtensa fork via `espup`, target `xtensa-esp32-none-elf` (not `…s3…`) | same Xtensa toolchain + bindgen + cmake |
| BLE | `trouble-host` 0.8 on `bt-hci` over the `esp-radio` controller | NimBLE bindings (`esp32-nimble` 0.14) |
| Build | fast-ish, no C SDK | slower, builds ESP-IDF C sources |
| Fit for bitchat | good: async BLE, no allocator pressure | good: more mature BLE, more RAM overhead |

The project took the **`no_std` + `esp-hal` + `esp-radio` + `trouble-host`** route, as
recommended here, because `trouble-host` is the only Rust BLE host that gives central
*and* peripheral roles plus GATT client *and* server from one codebase — exactly
bitchat's peer model (`02` §3.3 has the risk list; `05` §1.3 has the decision). The
`std`/`esp-idf` route stays the fallback if `trouble` blocks on multi-connection
behaviour, which is still open at P3 (`08` §4).

## 2. Container strategy

Three ways to get a reproducible build; pick one and record it in the repo.

| Option | Image | Pros | Cons |
|---|---|---|---|
| A. Plain Debian + rustup + `espup` + `espflash` | `debian:trixie-slim` | fully controlled, cached layer for the 1+ GB Xtensa toolchain | slow first build (~2–5 GB) |
| B. Official ESP-IDF Rust image | `espressif/idf-rust:esp32s3_latest` (or a pinned `esp32s3_<ver>` tag) | toolchain, `espflash`, `cargo-*` preinstalled; maintained by Espressif | large image, opinionated env, tag churn, and its targets are S3-flavoured |
| C. Host toolchain, container only for CI | – | fastest iteration | defeats the purpose here |

**A is what shipped**, extended so that the same image also runs the agent (§2.4).
B is not used anywhere — CI does not run in a container at all (§7), and its official
image pairs with the ESP-IDF/`std` route this project did not take.

### 2.1 What `docker/Dockerfile` actually builds

Read the file; this is the map of it (2026-12-13):

| Layer | Contents |
|---|---|
| base | `debian:trixie-slim` — not the `rust:*-bookworm` image the first draft assumed |
| apt | `build-essential`, `clang`/`libclang-dev`/`llvm` (the `esp-clang` the entrypoint exports, plus bindgen if the ESP-IDF route is ever taken), `git curl`, `make cmake ninja-build`, `python3`, `udev usbutils`, `jq less file` |
| GitHub CLI | `gh` from cli.github.com's apt repo, authenticating from `GH_TOKEN` at run time |
| agent | `uv` + `uv tool install mistral-vibe`, so the container can run Vibe itself |
| Rust | rustup `stable` (host tests) **and** `espup install --targets esp32s3` (the Xtensa fork) |
| flashing | `espflash`/`cargo-espflash` `${PIN_ESPFLASH}` (4.7.0), `esp-generate` `${PIN_ESP_GENERATE}` (2.0.0), `probe-rs-tools` only if `INSTALL_PROBE_RS=true` (0.32.0) |
| user | `USER_UID`/`USER_GID` ARGs (default 1000) so bind-mounted files stay yours |
| env | `CARGO_HOME` under the new user, `PATH=/home/dev/.cargo/bin:/opt/cargo/bin:…`, `CARGO_TARGET_DIR=/target`, `ESPFLASH_PORT=/dev/ttyACM0` |

Three things in there are worth knowing before editing it:

- **`espup install --targets esp32s3` still builds this board.** The Xtensa Rust fork
  is one toolchain for all Xtensa chips and `rust-src` carries `core` for
  `xtensa-esp32-none-elf` too; the target filter only trims `rust-std` downloads. The
  flag is `--targets` (checked against espup 0.19.0 in CI), not the `-x` the first
  draft of this note used. Fixing the filter to `esp32` would be tidier, not required.
- **`espup` itself is installed unpinned** (`cargo install --locked espup`), so the
  image can drift between builds of the *same* Dockerfile. CI pins nothing either but
  at least runs fresh; if a toolchain-path bug appears, check the espup version first.
- **`/target` is created and chowned in the image** because it is a named volume, and
  volumes are initialised from the image. That is the whole fix for the root-owned
  build directory (§2.2).

`espup` writes an environment script into the build-time `$HOME` (`export-rs.sh` for
the espup that built this image; newer espup releases write `export-esp.sh`, which is
what CI sources). The image copies `/root/export-rs.sh` to `/usr/local/bin/` if it
exists, but the entrypoint does **not** rely on it: it points `PATH`, `LIBCLANG_PATH`
and `CC_xtensa_esp32_none_elf` at `$RUSTUP_HOME/toolchains/esp` directly, which works
for whatever uid runs the container and needs no shell rc file. Do not reintroduce
`bash -lc 'source …'` as the only path to the toolchain.

### 2.2 `compose.yaml`: device passthrough and caches

The checked-in file, in the order the traps bite:

```yaml
name: bitchat-cyd
services:
  dev:
    image: bitchat-cyd-dev:local
    working_dir: /work
    volumes:
      - .:/work                       # the one and only repo
      - cargo-home:/home/dev/.cargo   # crate downloads + registry cache
      - target-cache:/target          # NOT /work/target — see below
      - vibe-secrets:/home/dev/.secrets   # 0600 credentials store, outside the repo
      - vibe-cache:/home/dev/.cache
      - /dev/null:/work/.env:ro       # .env blackhole, one line per path
    environment:
      CARGO_TARGET_DIR: /target
      ESPFLASH_PORT: "${ESPFLASH_PORT:-/dev/ttyACM0}"
      VIBE_HOME: "${VIBE_HOME:-/work/.vb/.vibe}"
      GH_TOKEN:                       # `- VAR` forwards and omits when unset
      GITHUB_TOKEN:
      MISTRAL_API_KEY:
    devices:
      - "${ESPFLASH_PORT:-/dev/ttyACM0}:${ESPFLASH_PORT:-/dev/ttyACM0}"
    group_add:
      - "${DIALOUT_GID:-20}"
```

Points that are easy to get wrong:

- **Device, not privileged.** Mount only the serial node. `--privileged` is not needed
  and breaks the idea of a disposable container. Compose v2.24+ is required for
  `${VAR:-default}` inside `devices` — older Compose rejects the file.
- **The default port is wrong for this board.** `ESPFLASH_PORT` defaults to
  `/dev/ttyACM0`, which is the S3's native USB-Serial-JTAG. A classic CYD is behind a
  CH340/CP210x bridge (`/dev/ttyUSB0` on Linux, `/dev/cu.usbserial-*` on macOS).
  `dev.sh` probes `/dev/ttyACM0`, `/dev/ttyACM1`, `/dev/ttyUSB0`, `/dev/ttyUSB1` and
  passes the first that exists; set `ESPFLASH_PORT` explicitly when more than one
  serial device is attached.
- **Group.** The container needs the GID that owns the port; `dev.sh` derives it with
  `stat -c '%g'` (or `stat -f '%g'` on macOS). With raw compose you pass `DIALOUT_GID`
  yourself.
- **Hot-plug.** A container started before the board is plugged in has no device node.
  Plug in, then `docker compose run`.
- **Build directory outside the bind mount.** A named volume mounted at `/work/target`
  is created root-owned by Docker while cargo runs as the unprivileged user, so every
  build dies with `error: failed to create directory '/work/target/release'`. No host
  `chown` helps, because the container never sees that directory. `CARGO_TARGET_DIR=/target`
  (created and chowned in the image) is the fix; the symptom of a stale volume is the
  entrypoint's warning, and `docker volume rm bitchat-cyd_target-cache` clears it.
- **`.env` masking.** Every workspace `.env` is bind-mounted from `/dev/null`, so a
  project `.env` is readable but always empty inside the container. Reading one there
  tells you nothing — by design (`docs/README.md`, `AGENTS.md` §6).
- **macOS.** `compose.macos.yaml` resets `devices`/`group_add` with Compose `!reset`
  tags and blanks `ESPFLASH_PORT`; Docker Desktop cannot pass USB serial devices at
  all, so flashing happens on the host through `flash-host.sh` (§3.2). The `!reset`
  tag needs Compose ≥ 2.24 — verified on the owner's macOS host with Docker Compose
  **v5.8.1** (`docker compose version`, 2026-12-14; #32).

### 2.3 The wrapper: `./dev.sh`

Nobody memorises compose invocations; `dev.sh` derives the uid/gid, the port and the
port's group from the host, then dispatches:

| Command | What it runs |
|---|---|
| `./dev.sh` / `agent` | Vibe inside the container, `VIBE_HOME=/work/.vb/.vibe` |
| `./dev.sh shell` | plain bash, same container, same caches |
| `./dev.sh build` | `cargo build --release` |
| `./dev.sh flash [ELF]` | `espflash flash --monitor --port $ESPFLASH_PORT`, default ELF from the `/target` volume |
| `./dev.sh board` | `espflash board-info` (`info` is an alias) |
| `./dev.sh monitor` | `espflash monitor` |
| `./dev.sh test` | host tests for the four crates (below) |
| `./dev.sh secrets` | which credentials are persisted — names and lengths, never values |
| `./dev.sh forget-creds` | deletes the `vibe-secrets` volume (asks first; `FORCE=1` skips) |
| `./dev.sh <cmd> …` | anything else, inside the container |

Two details that look like quirks and are not:

- **`build` does not pass `+esp`.** `rust-toolchain.toml` pins `channel = "esp"`, so a
  plain `cargo` resolves the fork through the rustup shim. That also keeps working on
  an image built before the `PATH` fix, because a toolchain `cargo` ignores
  `+toolchain` but still builds the target pinned in `.cargo/config.toml`.
- **`test` passes the host triple explicitly.** `.cargo/config.toml` pins
  `xtensa-esp32-none-elf` for the whole workspace, so `dev.sh test` computes
  `rustc +stable -vV | sed -n 's/^host: //p'` inside the container and runs
  `cargo +stable test -p <crate> --target <host>` for `cyd-board`, `bitchat-proto`
  (with `--features selftest`, so the board self-test cases run on the host too),
  `bitchat-mesh` and `bitchat-noise`. Four crates, 139 tests as of 2026-12-13
  (23 / 70 / 29 / 17) — the numbers are in each crate's README and in CI's log.

There is no `Makefile`; the sketch that used to live here was what `dev.sh` replaced.

### 2.4 If the agent should build and flash too: one image, not two

The toolchain image and the agent sandbox are usually two containers, and nested
Docker is not a way out. The repository's answer is the simple one: **the agent runs
inside the dev image** (`./dev.sh` with no argument, `./dev.sh agent`), so the
compiler, `espflash` and the device node are in the same process tree the agent runs
commands in.

What the sandbox this research ran in looks like (re-measured **2026-12-13**):

- **No Docker daemon and no board.** Image builds, `docker compose`, `espflash` against
  hardware: none of it can happen from inside; they happen on the owner's host via
  `./dev.sh` / `./flash-host.sh`.
- **It does have the esp toolchain**: `cargo`/`rustc` 1.100.0-nightly as `+esp`,
  `cargo +stable` 1.100.1, `espflash` 4.7.0, `rust-lld`, and network access. So
  `cargo +esp build`, `cargo +esp clippy` and the host tests are all verifiable
  agent-side; only touching the board is out of reach. (The first version of this note
  said "no Rust toolchain" — that was true on 2026-12-12 and is not any more.)
- **`/work/target` is root-owned**, so builds from the sandbox must set
  `CARGO_TARGET_DIR=/tmp/<something>`; `cargo` otherwise fails on the first write.

Operational rules for the single image:

- **Never bake secrets in.** `MISTRAL_API_KEY`, `GH_TOKEN`, `GIT_AUTHOR_*` arrive as
  environment variables; `VIBE_HOME` stays on a mounted path so sessions survive
  rebuilds. The implementation goes one step further: credentials exported on the first
  run are captured into the `vibe-secrets` volume (`~/.secrets/env`, mode 0600, key
  whitelist, never `source`d) and reused later, so `docker compose down`, an image
  rebuild or a reboot need no environment at all. Repo `.env` files stay masked with
  `/dev/null`.
- **Pass the device at run time** (`devices:` in compose, or `--device` +
  `--group-add`). Without it the agent can compile but not flash.
- **Never `--privileged`**, and mount only the one serial node.
- Size: expect roughly 4–6 GB on disk (Xtensa toolchain ~1.5 GB plus registry and
  target caches). Keep `target/`, `~/.cargo` and `~/.rustup` as named volumes so
  rebuilds do not re-download.
- The image is a **host-controlled** artefact: `docker build` runs on the host with the
  host's network and the board stays on the host's USB bus. The agent inside gets
  exactly two new capabilities: a compiler and one char device.

If the toolchain cannot live in the agent's image, the fallback that still keeps the
agent productive is **flash from the host** — which is exactly `flash-host.sh`: build
in the container, `cat` the ELF out of the `/target` volume, flash it with the host's
`espflash`. It costs one manual step per iteration and the agent cannot read boot logs
after a crash, which is the single most useful debugging signal on this project.

## 3. Host prerequisites

### 3.1 Linux

The rule file ships in the repo — install it rather than retyping it:

```bash
sudo cp docker/99-espressif.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
sudo usermod -aG dialout "$USER"   # log out/in afterwards
```

It covers more than Espressif's own VID `303a` (which is what an S3's native
USB-Serial-JTAG uses): `1a86` CH340, `10c4` CP210x and `0403` FTDI too. The board on
the desk is a **CH340**, so a rule set that only matches `303a` — as the first version
of this note had — leaves it unreadable. The rules use `MODE="0660", GROUP="dialout",
TAG+="uaccess"`, not the `MODE="0666"` the draft used.

Merely adding yourself to `dialout` is not always enough on a fresh machine — the
`uaccess` tag or a full logout is needed for the container to see a writable node.

### 3.2 macOS and Windows

- macOS: no udev; `--device` is not supported by Docker Desktop at all. Build in the
  container, flash from the host: `./flash-host.sh` (it builds, copies the ELF out of
  the container volume with `cat`, then runs the host's `espflash`). Requires
  `cargo install --locked espflash@4.7.0` on the host.
- Windows: WSL2 + `usbipd-win` (`usbipd attach --wsl --busid <id>`), then Docker
  inside WSL2 with `--device=/dev/ttyUSB0`. Native Docker Desktop on Windows cannot
  pass USB serial devices.

## 4. First bring-up checklist (board-side)

For the board in the drawer this is history — it ran on 2026-12-12 and its results are
in `docs/bringup-log.md`. Keep it as the procedure for the *next* unknown CYD:

1. Identify the board revision before writing any pin constants. CYD clones differ in
   display controller, touch controller (XPT2046 on SPI vs FT6x36/CST8xx on I²C) and
   backlight pin. `01` §10 is the procedure; this board needed the probe, not a wiki.
2. `./flash-host.sh board` (or `./dev.sh board` on Linux) — confirms chip, revision,
   flash size, MAC, and which port the bridge enumerated as.
3. Flash a 10-line "hello, LED/serial" `esp-hal` binary before touching the display.
   That is `firmware/src/main.rs` (P0).
4. Then a display smoke test, then touch coordinates, then BLE advertising with the
   bitchat service UUID, then GATT connect from a phone, and only then the protocol.
   The demos that exist for the first two are `p1` and `p2`; `p3` is the BLE one.
5. Keep `docs/bringup-log.md` current with the exact SKU, MAC, flash size and the pin
   map that worked. It is the single most valuable artefact for the next person with a
   slightly different yellow board.

## 5. Repository layout as it actually is

```
/work
├── Cargo.toml            # workspace: firmware + four crates, default-members = firmware
├── Cargo.lock            # committed; CI builds with --locked
├── rust-toolchain.toml   # channel = "esp" (rustc 1.100.0-nightly)
├── .cargo/config.toml    # target xtensa-esp32-none-elf, linker rust-lld, build-std core+alloc
├── firmware/             # esp-hal binary crate (bins: bitchat-cyd, probe, p1, p2, p3, p4)
├── crates/
│   ├── bitchat-proto/    # no_std wire format: frame, padding, TLV, fragments, signing preimage
│   ├── bitchat-mesh/     # no_std mesh behaviour: dedup, reassembly, peer table, node policy
│   ├── bitchat-noise/    # no_std Noise XX handshake + transport
│   └── cyd-board/        # pins, geometry, font, display driver, touch maths, XPT2046
├── docs/                 # this research tree, STATUS.md, bringup log
├── docker/               # Dockerfile, entrypoint.sh, credential helper, udev rules, README
├── compose.yaml          # the dev service (+ compose.macos.yaml override)
├── dev.sh                # one command for build/flash/monitor/test/agent
├── flash-host.sh         # build in container, flash from host
└── .github/workflows/ci.yml
```

Why a workspace and not one crate: the protocol, mesh and Noise layers are pure logic
and must be unit-testable on the host (`cargo test` on x86/aarch64 with `std`), which
is how you avoid debugging crypto over UART on a $15 board. That is now enforced, not
aspirational — see §6 and §7.

## 6. Testing without wearing out the flash

- **Host tests, one command:** `./dev.sh test` — or the equivalent
  `docker compose run --rm dev cargo +stable test …`. It runs the four crates' tests on
  the host toolchain. Upstream's own test corpus is vendored where it is needed:
  `crates/bitchat-proto/tests/data/wire-format-test-vectors.json` (wire format) and
  the cacophony/snow XX transcripts embedded in
  `crates/bitchat-noise/tests/vectors.rs`.
- **From the sandbox or any machine with the toolchain pinned:** remember the two
  environment quirks —
  `CARGO_TARGET_DIR=/tmp/<dir>` (a root-owned `target/` is not writable) and
  `--target <host>` (`.cargo/config.toml` pins the ESP32 target for the workspace).
  `RUSTUP_TOOLCHAIN=stable` matters only where `rust-toolchain.toml`'s `channel = "esp"`
  is not installed — which is exactly the CI runner (§7).
- **On target, deliberately few runs:** `p4` replays the same codec vectors the host
  tests run, so the board is used once per codec change, not per test.
- **Phone:** the only peer there is. The bitchat app is the interop test that matters;
  nRF Connect / LightBlue are for checking the service UUID and characteristic properties
  before blaming your code. A relay or a two-link test needs a second node this setup does
  not have.
- **Sniffer:** nRF52840 dongle with the Nordic sniffer firmware, or a second `esp-hal`
  board in scan-only mode printing advertisements — the ESP32-C6 reference firmware's
  `stealth` mode is exactly this idea (`04-bitchat-esp32-repo-analysis.md` §2).
- **QEMU:** Espressif maintains a QEMU fork; radio emulation is absent, so it only
  helps for crash-hunting in non-BLE code. Whether that fork covers classic `esp32`
  as well as `esp32s3` was not checked — **UNVERIFIED**.

## 7. CI: two jobs, no container

`.github/workflows/ci.yml` runs on `ubuntu-latest` straight on the runner. It does not
use this image (or any container), which is deliberate: the host job needs only stable
Rust, and the firmware job installs the Xtensa fork itself. That is also the one place
where the two build paths can drift, so CI exists to catch it.

| Job | Steps |
|---|---|
| `host tests and lints` | `cargo fmt --all --check`; `cargo clippy --locked -p <crate> --all-targets --target <host> -- -D warnings` for the four crates; `cargo test --locked` for the four crates (`bitchat-proto` with `--features selftest`) |
| `esp32 firmware build` | `cargo +stable install espup --locked`; `espup install`; `. "$HOME/export-esp.sh"`; `cargo +esp build --release --locked` (which builds every bin in the package, `p3` included since `7c3ed2b`); `ls` all six of them — `bitchat-cyd`, `probe`, `p1`, `p2`, `p3`, `p4` — so a bin that stops building turns the job red; `cargo +esp clippy --release --locked -- -D warnings` |

Two environment variables make that work, and both exist because of this repo's pins:

- `RUSTUP_TOOLCHAIN: stable` — `rust-toolchain.toml` pins `channel = "esp"` for the
  whole repo, and a runner has only stable until `espup` has installed the fork.
  Without it *every* plain `cargo` invocation — including `cargo install espup` —
  fails with "custom toolchain 'esp' … is not installed". An explicit `+esp` still
  wins over the variable, which is how the firmware job selects the fork.
- `CARGO_TARGET_DIR: /tmp/target` — keeps build output off the checkout so the cache
  action saves the path cargo actually writes to.

Status: **green on GitHub as of commit `6dbe968`** (2026-12-13). The three commits
after it (`ae205b4`, `99f44ec`, `7c3ed2b`) were not confirmed green from here, so the
CI job is the first thing to look at after a dependency or feature change. CI cannot
flash; the flash path is a human or a self-hosted runner with a board on it.

## 8. Failure modes to expect

| Symptom | Likely cause | Fix |
|---|---|---|
| `error: no such command: '+esp'` (help: "invoke `cargo` through `rustup`") | a *real* `cargo` ahead of rustup's shim on `PATH` — the esp toolchain dir ships its own `cargo`/`rustc`, which ignore `+toolchain` and `rust-toolchain.toml` | keep `/opt/cargo/bin` (shims) first; `docker/entrypoint.sh` does this and verifies it (`cargo +esp --version`) at startup. Hit for real on 2026-12-12 |
| `custom toolchain 'esp' … is not installed` | somewhere `rust-toolchain.toml` is honoured without the fork installed (CI before `espup`; a host shell without the container) | `RUSTUP_TOOLCHAIN=stable` for the bootstrap command, or install the fork |
| `error: failed to create directory '…/target/release'` | a root-owned `target-cache` volume from an image that used `/work/target`, or a root-owned `target/` in the sandbox | `docker volume rm bitchat-cyd_target-cache`; in the sandbox `CARGO_TARGET_DIR=/tmp/<dir>` |
| `can't find crate for 'core'` / E0463 | built for the host triple without `--target` | every host command passes `--target`; `.cargo/config.toml` sets `build-std = ["core", "alloc"]` so the target build needs no `-Z` flag |
| `Failed to connect to the target` / timeout | board in a weird state, wrong port, charge-only cable, or another device holding the port | hold BOOT while resetting; check `ESPFLASH_PORT`; check `brltty`/`ModemManager` on Linux (§3.1) |
| `Permission denied: /dev/ttyUSB0` | container lacks the device or the group; or the udev rule only matches Espressif VID `303a` while the board is a CH340 | `--device`, `DIALOUT_GID`, `docker/99-espressif.rules` |
| Flashes but nothing on serial | log backend mismatch: this board has no USB-Serial-JTAG, so `esp-println` must use the `uart` backend at 115200 | `firmware/Cargo.toml`: `esp-println` with `default-features = false, features = ["uart", "esp32"]` |
| Display stays white | backlight not driven (GPIO21, active high, and only *inferred* — `docs/bringup-log.md` §2) or wrong init | drive BL; the generic init with INVOFF is what works at 10 MHz |
| Colours inverted or swapped | INVON polarity (ILI9341-class = off, ST7789-IPS = on) or MADCTL colour order | `cyd_board::display::Config::inverted`; measured default is `false` on this panel |
| Touch always (0,0) | wrong bus: XPT2046 is SPI3 (25/32/39/33) with PENIRQ on 36; a capacitive controller would be I²C and is not what is on this board | check `crates/cyd-board/src/pins.rs` against `bringup-log` §4b |
| Linker: region `dram0_0_seg` overflow | static buffers too large — the classic CYD has no PSRAM to spill into | shrink the buffers (`08` §3), not "move them to PSRAM" |

## 9. What is not verified here

- The image **was** built and used: every flash through P2 went through it on the
  owner's host. It was **not** built in this sandbox (no Docker daemon), so a rebuild
  from the tracked Dockerfile today is unverified, and `espup` is unpinned inside it.
- The publish-side of the toolchain: Docker Hub tags for `espressif/idf-rust` were
  listed on 2026-12-12 but the image is unused here, so their content is untested.
- The exact udev behaviour depends on the distro's policy for `dialout`; the `uaccess`
  tag may be preferable on desktop systems. Tested on the owner's macOS host, where
  udev does not apply at all.
- QEMU coverage of classic `esp32` (§6).
- Board-specific pin maps: `docs/bringup-log.md` §4b is the authority; nothing here
  should be used to hard-code a pin.

## 10. Sources

- esp-rs book, toolchain and template guidance: <https://docs.esp-rs.org/book/> (fetched 2026-12-13, HTTP 200)
- `espflash` (flashing/monitor): <https://github.com/esp-rs/espflash> and <https://docs.rs/espflash>
- `esp-generate` project generator: <https://docs.rs/esp-generate>
- `esp-hal` (stable 1.x): <https://github.com/esp-rs/esp-hal>, <https://docs.rs/esp-hal>
- `esp-radio`, `esp-rtos`: <https://docs.rs/esp-radio>, <https://docs.rs/esp-rtos>
- `trouble-host` BLE host incl. ESP32 controller and MSRV: <https://github.com/embassy-rs/trouble>
- `espup` (installs the Xtensa fork; `--targets` flag): <https://github.com/esp-rs/espup>
- `probe-rs`: <https://probe.rs/>
- Crate versions and dates: <https://crates.io/api/v1/crates/<name>>, re-checked 2026-12-13
- Upstream wire-format test corpus: <https://github.com/permissionlesstech/bitchat/tree/main/localPackages/BitFoundation/Tests/BitFoundationTests>
- This repository, not a URL: `docker/Dockerfile`, `docker/entrypoint.sh`,
  `compose.yaml`, `compose.macos.yaml`, `dev.sh`, `flash-host.sh`,
  `.github/workflows/ci.yml`, `.cargo/config.toml`, `rust-toolchain.toml` — all read
  2026-12-13, which is what §2, §5 and §7 describe.
