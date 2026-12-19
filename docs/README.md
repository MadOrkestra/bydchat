# bydchat — development documentation

**This tree is for the people developing the firmware.** If you want to flash and run
bitchat on a CYD, start at the root: [`../README.md`](../README.md) (project overview) and
[`../USAGE.md`](../USAGE.md) (flash and usage guide). Everything here is bench and
research material — bring-up logs, plans, status rewrites — kept in the open because the
project is public, but written for the bench, not for the end user.

---

## 1. Getting started

**Read in this order:**

1. [`AGENTS.md`](../AGENTS.md) — the working rules (layers, codec gate, sources, secrets,
   commits). They are binding on every change, human or agent.
2. [`STATUS.md`](STATUS.md) — the handoff: what exists, what is proven on hardware versus
   assumed, the open decisions, the next actions. Rewritten at the end of every session.
3. [`research/05-port-architecture-and-roadmap.md`](research/05-port-architecture-and-roadmap.md)
   — the plan of record: architecture, memory budget, the P0–P8 roadmap, risk register.
   The classic-ESP32 deltas are in [`research/08`](research/08-classic-esp32-retarget.md) —
   read it before believing any S3-era number in `01`, `02` or `05`.

### 1.1 Toolchain, one command

```bash
export GH_TOKEN=...                 # a token created for this container, for git/gh only
./dev.sh                            # first run: builds the image, captures the token
```

`./dev.sh` builds a Debian-based image (Rust + Xtensa toolchain + espflash + gh + Vibe),
passes the board's serial device into it, masks every `.env` in the workspace with
`/dev/null`, and drops you into it. Credentials exported once persist in a volume outside
the repo (`./dev.sh secrets` lists names, `./dev.sh forget-creds` deletes).

```bash
./dev.sh shell      # bash inside the container
./dev.sh build      # cargo build --release (channel "esp" via rust-toolchain.toml)
./dev.sh flash      # espflash flash --monitor
./dev.sh board      # espflash board-info
./dev.sh monitor    # espflash monitor (needs a TTY; use ./bench-mon.py from the sandbox)
./dev.sh test       # host tests for the host-testable crates
```

`./bench-mon.py` drives a bench board's console from the sandbox (where `espflash
monitor` has no TTY): it holds the serial port for the whole session, waits for the
`console: ready` banner before sending anything (bytes sent into the boot sequence
are lost silently), schedules commands as `--send "SECONDS:COMMAND"`, tees everything
to a `logs/` file, and `--reset` reboots the board cleanly over RTS. See its header
for the serial rules and why each one exists. Written 2026-12-17.

On a host where the container cannot see the USB device (Docker Desktop on macOS),
`./flash-host.sh` builds in the container, copies the ELF out and flashes from the host;
`ELF_REL=/target/xtensa-esp32-none-elf/release/<bin> ./flash-host.sh` picks a binary other
than the default. Setup detail, udev rules and failure modes:
[`../docker/README.md`](../docker/README.md) and
[`research/06-dev-environment-docker-rust.md`](research/06-dev-environment-docker-rust.md).

**Toolchain facts that bite:**

- `rust-toolchain.toml` pins `channel = "esp"` for the whole repository, so plain `cargo`
  fails anywhere that toolchain is not installed (CI, a fresh checkout). Use `cargo +esp`
  for firmware, `RUSTUP_TOOLCHAIN=stable cargo ...` (or `cargo +stable ...`) for the host
  crates.
- `.cargo/config.toml` pins `xtensa-esp32-none-elf` and rebuilds `core` and `alloc` from
  source (`build-std`), so host tests need an explicit `--target`:

  ```bash
  export PATH=/opt/cargo/bin:$PATH RUSTUP_TOOLCHAIN=stable CARGO_TARGET_DIR=/tmp/host-target
  host=$(rustc -vV | sed -n 's/^host: //p')
  cargo +stable test -p bitchat-proto --target "$host" --features selftest
  cargo +stable test -p bitchat-mesh  --target "$host"
  # …see §5 for the full matrix
  ```

- In this sandbox (`vb`), `target/` is root-owned: always set `CARGO_TARGET_DIR=/tmp/<something>`.
  The container sets it to `/target` outside the bind mount for the same reason.
- **Hardware: check the ports, never assume.** The sandbox has no Docker daemon (no
  image builds, no containers), but the bench boards are usually **attached** — verify
  with `ls /dev/ttyUSB* /dev/ttyACM*` and `espflash board-info` before claiming you
  cannot flash or test on hardware (`AGENTS.md` §2). `cargo +esp build`,
  `cargo +esp clippy`, host tests and dependency fetches always work here. Board output
  arrives as log files under `logs/` (git-ignored) — ask for a log path, not a paste.

### 1.2 Where things live

```
USAGE.md                  the public flash/usage guide (the end user starts here)
LICENSE                   dual-notice: MIT OR Apache-2.0 (+ LICENSE-MIT / LICENSE-APACHE-2.0)
AGENTS.md                 working rules: layers, codec, sources, secrets, commits
CHANGELOG.md              firmware changelog (Keep a Changelog; tags vX.Y.Z)
docs/                     this tree: status, bring-up, research (see the index in §7)
firmware/                 binary crate: the bydchat node + one demo/self-test binary per phase
  src/bin/bydchat.rs           the bitchat peer the boards run (UI, NVS, outbox, scrollback)
  src/main.rs             P0: banner, 500 ms tick, GPIO4 heartbeat
  src/bin/probe.rs        P0.5: the one-shot pin-map probe (+ probe19/20/21 SD re-runs)
  src/bin/p1.rs           P1: display acceptance
  src/bin/p2.rs           P2: touch acceptance (corners, tolerance, 12 buttons)
  src/bin/p4.rs           P4: the codec self-test, on target
  src/bin/p3.rs           P3: BLE dual-role spike (proven on the board)
  src/bin/{ui_demo,fontdemo,sdtest}.rs  UI/font/SD bench demos
crates/cyd-board/         pins, geom, font, display, touch, xpt2046, store (NVS log)
crates/cyd-ui/            P7 chat UI: layout, hit-testing, region drawing (U8g2 fonts)
crates/cyd-sd/            bit-banged SD-card core + block device (host-tested, mock card)
crates/bitchat-proto/     frame, padding, tlv, peer_id, fragment, inner, private_message,
                          file, board, courier, request_sync, peer_state, signing, ed25519
crates/bitchat-mesh/      dedup, reassembly, peer table, node rules, signatures
crates/bitchat-noise/     Noise XX handshake + both transport framings
crates/bitchat-node/      identity, sessions, outbox, frame routing (the glue)
docker/                   toolchain image, entrypoint, udev rules
compose.yaml              workspace mount, device passthrough, .env masks
compose.macos.yaml        the host-side override (no USB passthrough)
dev.sh / flash-host.sh    the two entry points (container / host flashing)
.github/workflows/ci.yml  host tests + esp32 build
Cargo.toml                workspace: the members above
rust-toolchain.toml       channel "esp" (Xtensa fork, Rust 1.100.0)
.cargo/config.toml        xtensa-esp32-none-elf, build-std=core+alloc, rust-lld, espflash runner
```

Layer boundaries (`research/05` §2) are standing rules: protocol correctness lives in the
host-tested `no_std` crates, the board only runs it, and a codec change without a vector
test is not done (`AGENTS.md` §4).

## 2. Hardware and pins

### 2.1 The board

`espflash board-info` (2026-12-12): **classic ESP32, revision v3.1, 4 MB flash, no PSRAM,
BLE 4.2**, behind a CH340 USB-serial bridge. Not the ESP32-S3 the first research assumed —
that retarget is the whole of [`research/08`](research/08-classic-esp32-retarget.md). The
consequence that shapes everything: a full 240×320 RGB565 frame is 153.6 KB and this part
**cannot** buffer it, so the UI draws in stripes out of ~320 KB of DRAM (`research/08` §3,
`research/05` §2.1). Fonts live in flash, message history is a capped RAM ring whose newest
twelve lines persist to a CRC'd flash log, and the BLE controller competes for the same DRAM.

### 2.2 Board variants on the bench

Case colour identifies a board; the full table is `bringup-log.md` §1c. Panel selection is
**structural**: `panel()` in `firmware/src/bin/bydchat.rs` reads the per-MAC `BOARDS` table, so
one binary cannot be built with the wrong panel (`BITCHAT_PANEL` is only the fallback for a
board the table does not know).

| Board | MAC | Panel controller | Init that paints |
|---|---|---|---|
| yellow | `6c:c8:40:5c:54:fc` | ILI9341 | generic ILI9341 sequence, MADCTL 0x48 (MX\|BGR), INVOFF default |
| green (c1) | `ec:64:c9:90:f9:28` | **ST7789** (CYD2USB) | CYD2USB start-up, MADCTL 0x08 (BGR) — stays **white** under any ILI9341 init |
| black (c2) | `c0:cd:d6:85:75:9c` | **ST7789** (CYD2USB) | same as green |

The panel *controller model* is still not read from the panel: RDDID (0x04) returns garbage
on both boards (MISO unreliable on these clones), so nothing depends on it (§6zq, issue #31).

A CH340 bridge enumerates each board as a `/dev/ttyUSBx` port — that string says nothing
about the device, so confirm the MAC with `espflash board-info`. (The ports have swapped
between sessions; the MAC check is the only truth.)

### 2.3 The confirmed pin map

**The only authority for pin numbers is [`bringup-log.md`](bringup-log.md) §4b** — measured
by the `probe` binary, not copied from a vendor wiki. `crates/cyd-board/src/pins.rs` repeats
it as constants so the code and the log cannot drift apart silently. Summary:

| Signal | GPIO | Notes |
|---|---|---|
| LCD SCLK / MOSI / CS / DC | **14 / 13 / 15 / 2** | SPI, 4-wire, software reset — no RST line; MISO unused, panel is write-only |
| LCD backlight | **21**, active high | the one pin still *inferred*: the sweep showed the panel is GPIO-controlled and lights when 21 is driven, but pin-level attribution 21-vs-27 was never captured separately (§2) |
| Touch SCLK / MOSI / MISO / CS / PENIRQ | **25 / 32 / 39 / 33 / 36** | XPT2046 on its own bus (SPI3); PENIRQ active low with pull-up; no I²C device answers on 16/17 or 22/23, which rules out a capacitive controller there (§3) |
| LED | **4** | the P0 heartbeat blinked it — the first electrically confirmed pin |
| SD CS / CLK / MOSI / MISO | **5 / 18 / 23 / 19** | bit-banged SPI mode (`probe21` verified both directions on both boards, §6zz-3) |
| Strapping pins | 0 / 3 / 45 / 46 | **do not use** — the rejected S3 candidate put DC and backlight there |

Touch calibration is measured too, twice, agreeing within ~90 raw counts:
`x_min=549 x_max=3519 y_min=495 y_max=3390`, `x_at=(216,24) y_at=(24,296)`,
`swap=false invert_x=true invert_y=false` (raw x counts *down* to the right). Acceptance
was **12/12 buttons hit on a 3×4 grid of 64 px targets, worst offset from centre 13 px**
— the numbers, and the two demo bugs that produced earlier failures, are in
[`bringup-log.md`](bringup-log.md) §3.

Every build flag that touches the display/identity/flashing path (`BITCHAT_UI`,
`BITCHAT_PANEL`, `BITCHAT_CAL`, `BITCHAT_NICKNAME`, `BITCHAT_IDENTITY_GEN`,
`ALLOW_DEV_IDENTITY`, `BITCHAT_DEV`), the per-board panel variants and the
dark/white-screen symptom table: [`display-and-pins.md`](display-and-pins.md).

## 3. Firmware binaries

`firmware/` is the binary crate; each phase answered a question the host tests cannot.

| Binary | Proves | Flash |
|---|---|---|
| `bydchat` | **the node the boards run**: a real bitchat peer — 512-byte GATT value, signed announce, fragmented transport, touch UI, NVS identity, outbox, flash history | `BITCHAT_UI=1 cargo +esp build --release --locked --bin bydchat` |
| `p0` (`main.rs`) | P0: the build → flash → monitor loop; tick on UART0 | `./flash-host.sh` (the default `ELF_REL`) |
| `probe` | P0.5: the pin map (one-shot scripted steps, §4b of the bring-up log) | `ELF_REL=/target/xtensa-esp32-none-elf/release/probe ./flash-host.sh` |
| `p1` | P1: fills, colour bars, border, text, counter | `ELF_REL=…/p1 ./flash-host.sh` |
| `p2` | P2: corners, tolerance, 12 buttons | `ELF_REL=…/p2 ./flash-host.sh` |
| `p3` | P3: both BLE roles at once, the MTU each link negotiates (proven on the board 2026-12-13) | `ELF_REL=…/p3 ./flash-host.sh` |
| `p4` | P4: the board's codec equals the host's (11/11 on target 2026-12-13) | `ELF_REL=…/p4 ./flash-host.sh` |

Bench bins beyond the acceptance set — `ui_demo` (panel-init/font checks), `fontdemo` (the
eight-font sheet), `sdtest` (on-target SD acceptance) and the `probe19`–`probe21` SD SPI
probes — are documented where they were used (`bringup-log.md` §6,
[`research/10-sd-card.md`](research/10-sd-card.md)), not here. Per-binary detail and the
log-line reading guide: [`firmware/README.md`](../firmware/README.md).

## 4. The crates

Seven crates; the first five are `#![no_std]` and allocator-free, and all seven host-test.

| Crate | State |
|---|---|
| [`crates/cyd-board`](../crates/cyd-board/README.md) | board support: the confirmed pin map as constants, `geom` (clipping, pixel packing), `font` (5×7, const-evaluated), `display` and `xpt2046` behind the `hardware` feature, `touch` (rail filter, median, calibration anchored to the tapped pixels), `store` (the append-only NVS log behind identity, clock, groups, favourites). 67 host tests |
| [`crates/cyd-ui`](../crates/cyd-ui/) | the P7 chat UI: layout table, hit-testing, region-based drawing on proportional U8g2 fonts through an `embedded-graphics` compatibility layer; scroll window and page math. 35 host tests. The design system: [`design-ui.md`](design-ui.md) |
| [`crates/cyd-sd`](../crates/cyd-sd/) | SD-card access for the classic ESP32 (no free SPI controller for SDMMC): bit-banged SPI core, block device, scripted mock card. Host-tested against the SPI-mode protocol; 12 tests (`--features mock`) |
| [`crates/bitchat-proto`](../crates/bitchat-proto/README.md) | `no_std` wire format: `frame`, `padding`, `tlv`, `peer_id`, `fragment`, `inner`, `private_message`, `file`, `board`, `courier`, `request_sync`, `peer_state`, `signing`, `ed25519`, `sha256`, `selftest`; 131 host tests including the upstream conformance gate and the fuzz-lite sweeps |
| [`crates/bitchat-noise`](../crates/bitchat-noise/README.md) | `no_std` Noise `XX_25519_ChaChaPoly_SHA256` handshake and both transport framings (spec + bitchat's extracted nonce); 25 host tests, including the cacophony and snow transcripts byte for byte |
| [`crates/bitchat-mesh`](../crates/bitchat-mesh/README.md) | `no_std`, allocator-free mesh behaviour: `dedup`, `reassembly`, `peer`, `node` (signature enforcement — a forgery is dropped and *not* relayed); 53 host tests |
| [`crates/bitchat-node`](../crates/bitchat-node/README.md) | the glue: `identity`, `session`, `node` — handshake driving, lazy sessions, the at-least-once outbox, group verification, frame routing, rebuilt fragment sets routed like whole frames; 80 host tests including two nodes chatting on the host |

Stack choices, with dates: `no_std` esp-hal 1.3.0 (pinned 2026-12-08) + esp-radio
1.0.0-rc.0 + esp-rtos 0.5.0 behind the default `p3-ble` feature; trouble-host 0.8.0 for BLE
(central *and* peripheral roles with GATT client *and* server — exactly bitchat's peer
model, running in `bydchat`); a hand-rolled display driver (chunked writes, no framebuffer) and
hand-rolled XPT2046 stack — `mipidsi` never made it in; RustCrypto `x25519-dalek`,
`chacha20poly1305`, `ed25519-dalek`; every SHA-256 in the firmware runs on the ESP32's
hardware SHA accelerator with a boot-time known-answer self-test. Rationale, alternatives
and the memory budget: [`research/02`](research/02-rust-on-esp32s3.md) (read against
`research/08`) and [`research/05`](research/05-port-architecture-and-roadmap.md).

## 5. Testing and CI

Counts as of 2026-12-17, summed from the `test result:` lines of the runs below:

| Crate | Host tests | What they gate |
|---|---|---|
| `crates/bitchat-proto` | 131 (113 unit + 15 conformance + 1 fuzz-lite + 1 maxframe + 1 selftest, `--features selftest`) | upstream `wire-format-test-vectors.json` round-trips byte-identically; truncation/flip/mutation sweeps; the board self-test cases |
| `crates/bitchat-mesh` | 53 | dedup key and window, fragment reassembly bounds, announce table, node relay/drop rules, signatures on a rebuilt frame |
| `crates/bitchat-noise` | 25 (12 unit + 10 `tests/xx.rs` + 3 `tests/vectors.rs`) | XX handshake and transport; cacophony + snow transcripts byte for byte |
| `crates/bitchat-node` | 80 (31 unit + 47 `tests/loopback.rs` + 1 fuzz-lite + 1 doc-test) | two nodes completing XX and exchanging private messages; fragments, outbox, group verification and relay delivered exactly once |
| `crates/cyd-board` | 67 (59 unit + 8 `tests/sd_flash.rs`) | geometry, pixel packing, font bits, touch rails/median/calibration, the NVS store log, the SD Flash adapter |
| `crates/cyd-ui` | 35 (29 unit + 6 in `tests/`) | layout table, hit-testing, region repaint, scroll page math |
| `crates/cyd-sd` | 12 (`tests/card.rs`, `--features mock`) | the SPI-mode card protocol against a scripted mock |
| `firmware` | none | twelve bins, built and linted for the board only |

CI ([`.github/workflows/ci.yml`](../.github/workflows/ci.yml)) runs two jobs on every push
and pull request: *host* (fmt, clippy, the host test suites) and *esp32 firmware build*
(installs the Xtensa fork with `espup`, then builds and lints the bins). Both were last
confirmed green on GitHub at the `#149` merge (2026-12-16). The firmware job is the one
that can fail from a toolchain download alone, so check that step first.

## 6. Protocol and upstream

- **Sources of truth.** The bitchat wire format is upstream
  [`permissionlesstech/bitchat`](https://github.com/permissionlesstech/bitchat) at a pinned
  commit (`MessageType.swift`, `Packets.swift`, `BitFoundation` tests,
  `docs/wire-format-test-vectors.json`). Rust API claims come from docs.rs for the exact
  pinned version, never memory. **Do not** use `hackerhouse-opensource/bitchat-esp32` as a
  wire-format authority — its type table, sender IDs, timestamps, padding, signatures and
  fragments all diverge; the line-level analysis is
  [`research/04`](research/04-bitchat-esp32-repo-analysis.md). It is a good reference for
  Zephyr BLE plumbing and product features only.
- **The wire format is not frozen** (two breaking changes in 2026; no versioned spec), so
  "matches upstream golden vectors" is the conformance gate
  (`crates/bitchat-proto/tests/conformance.rs`), unknown packet types are parsed, ignored
  and counted by design, and compressed payloads are decoded (a stock peer compresses its
  handshake fragments) but never emitted.
- **Public traffic carries digests, never content** — a board publishes
  `SHA-256(content)` as lowercase hex and nothing else, nickname included. The rule and its
  tests: `AGENTS.md` §4.
- The stock app's post-handshake transport framing (extracted nonce, `useExtractedNonce:
  true`) and other interop hazards: [`research/03`](research/03-bitchat-protocol.md) §7–8.

## 7. File index

Every other file in this directory is listed below; this index is the only one that is
not. Versions and dates are part of the claims: the research tree was written on
**2026-12-12**, while `STATUS.md` and `bringup-log.md` are amended as work happens and carry
their own dates.

| File | What it answers |
|---|---|
| [`STATUS.md`](STATUS.md) | **Start here.** The handoff: what exists, what is proven on hardware versus assumed, the open decisions, and the next actions. Rewritten at the end of each session. |
| [`KNOWN-LIMITATIONS.md`](KNOWN-LIMITATIONS.md) | Every accepted caveat, ceiling and trade-off in one place — session cap, RAM-only outbox, BLE stack bugs, plaintext flash, toolchain pins — each with its tracking issue. Check here before "fixing" anything that was deliberate. |
| [`releases.md`](releases.md) | Firmware versioning (semver) and the release process: changelog, tag, build flags, flash, verify. Pairs with [`../CHANGELOG.md`](../CHANGELOG.md) at the repo root. |
| [`HANDOFF.md`](HANDOFF.md) | The P5 private-messaging handoff (2026-12-13): what works on hardware, the still-open offline-queue bug and its evidence, and the next steps to try. |
| [`bringup-log.md`](bringup-log.md) | The board: identity and MACs, verified pin map (§4b), display and touch measurements (§2, §3), the phase sequence log (§6). **The only authority for pin numbers.** |
| [`display-and-pins.md`](display-and-pins.md) | The display driver and pin map collected with every build flag (`BITCHAT_UI`/`BITCHAT_PANEL`/`BITCHAT_CAL`/`ALLOW_DEV_IDENTITY`/…), the per-board panel variants (ILI9341 vs CYD2USB ST7789), and the dark/white-screen symptom table. Written 2026-12-14. |
| [`design-ui.md`](design-ui.md) | The screen: bands, typography, colour tokens, bubbles, the conversation dropdown, the redraw strategy and what each host test guards. The reference for anything drawn on the panel. |
| [`img/`](img/) | The UI mock-ups and the logo used by the user-facing docs — generated (`img/generate.py`) from `cyd-ui`'s layout constants and colour tokens, so they match the device. `README.md` and `../USAGE.md` embed them. |
| [`research/01-hardware-esp32s3-cyd-touch.md`](research/01-hardware-esp32s3-cyd-touch.md) | What "CYD" really is, which boards are ESP32-S3, pin maps for the S3 touch boards, PSRAM/strapping-pin traps, which board to buy — written against the S3, so read it through `08` |
| [`research/02-rust-on-esp32s3.md`](research/02-rust-on-esp32s3.md) | Rust on the S3: `esp-hal`/`esp-radio` vs `esp-idf-*`, BLE dual role via `trouble-host`, display/touch crates, GUI options, crypto, measured budgets |
| [`research/03-bitchat-protocol.md`](research/03-bitchat-protocol.md) | The bitchat protocol from the source of truth: packet types, header layout, padding, TLVs, Noise XX, flood control, store-and-forward, Nostr, interop hazards |
| [`research/04-bitchat-esp32-repo-analysis.md`](research/04-bitchat-esp32-repo-analysis.md) | Line-level analysis of `hackerhouse-opensource/bitchat-esp32` (Zephyr, ESP32-C6): what to keep, what is wrong, why it is not a v2 wire-compatible base |
| [`research/05-port-architecture-and-roadmap.md`](research/05-port-architecture-and-roadmap.md) | The synthesis: hardware choice, wire-format decision, stack choice, architecture, memory budget, the P0–P8 roadmap, risk register, open questions |
| [`research/06-dev-environment-docker-rust.md`](research/06-dev-environment-docker-rust.md) | Containerised toolchain: images, caches, udev, USB passthrough, failure modes, and the one-command flow (`./dev.sh`) |
| [`research/07-sources-and-verification.md`](research/07-sources-and-verification.md) | How the sources were checked, what failed, and what is still unverified |
| [`research/08-classic-esp32-retarget.md`](research/08-classic-esp32-retarget.md) | **The board is a classic ESP32, not an S3**: what that retires, the no-PSRAM memory budget, BLE 4.2 dual-role risk, toolchain deltas, phase-by-phase changes |
| [`research/09-threat-model.md`](research/09-threat-model.md) | Dev-seed bench identities are publicly derivable (#23): the attack, the `ALLOW_DEV_IDENTITY` runtime gate, and the NVS fix plan |
| [`research/10-sd-card.md`](research/10-sd-card.md) | Adding the microSD slot: why (history, courier, capture), the controller-budget problem (no free SPI; native SDMMC impossible on classic ESP32), the bit-bang vs touch-refactor options, FAT vs raw-block stacks, and the security rules the feature inherits. Written 2026-12-16. |
| [`research/11-images-and-voice.md`](research/11-images-and-voice.md) | Pictures and voice, researched not planned: the file-packet and voice-burst wire formats (codecs already exist in `bitchat-proto`), upstream's downsample/validation policy, and the port's caveats — no audio hardware, no PSRAM (stream to SD), radio time, and the public-emissions rule. Written 2026-12-16. |
| [`research/12-wifi-and-internet.md`](research/12-wifi-and-internet.md) | WiFi and bitchat over the internet, researched not planned: what upstream's Nostr/courier transports are, what the classic ESP32's WiFi + `coex` feature can and cannot do against the DRAM budget, the three transport options ranked (Nostr / courier envelopes / SNTP-only), the rules the feature inherits, and a P9a–P9c phase sketch. Written 2026-12-16; addendum 2026-12-19: **tabled by owner decision**, plus the option-A (Nostr) memory reality check. |
| [`research/13-ota-firmware-updates.md`](research/13-ota-firmware-updates.md) | OTA firmware updates over WiFi, feasibility-assessed and **tabled 2026-12-19**: the pinned `esp-bootloader-esp-idf` 0.7.0 already ships OTA slot machinery + a working example, the release `.bin` format is already the slot-write format, the standard `otadata` offset collides with our NVS log (0xD000/0xE000), update-mode-with-BLE-off sidesteps `coex`, TLS is skippable behind Ed25519 verify-before-switch, the rollback gap, and the de-risked 4-step order. Answers issue #171's "is this possible". Written 2026-12-19. |

There is no other document here. A new file means a new row in the table above
(`AGENTS.md` §5).

## 8. Conventions used in these documents

- **Claims carry sources.** `[S12]`-style markers resolve in each document's own Sources
  section; `07` re-checks the URLs.
- **UNVERIFIED** marks something that could not be confirmed from a primary source in this
  session. It is not a guess dressed up as a fact.
- **Versions are pinned with dates** because this ecosystem moves weekly: `esp-hal`,
  `trouble`, and the bitchat wire format all changed materially within the last few months.
- Measured numbers (pins, raw touch counts, calibration) belong in `bringup-log.md` and are
  only repeated elsewhere with a link back to the section they came from.
- No emoji, no marketing prose: these are engineering documents.
