# bitchat-cyd — bitchat on a classic ESP32 touch terminal

A from-scratch Rust implementation of [bitchat](https://github.com/permissionlesstech/bitchat)
— the serverless BLE mesh messenger — for a cheap **classic ESP32 board with a 240×320
touchscreen** (a "Cheap Yellow Display"): a pocket terminal that finds nearby bitchat users,
shows the mesh, and chats without internet, accounts or phones.

**Status (2026-12-14).** P0–P7 are implemented and hardware-tested: the board is a real
bitchat peer over BLE (Noise XX with the stock app, encrypted DMs with receipts, two
simultaneous links, group chats, the P7 touch UI). Per-phase state, open decisions and the
next actions live in [`docs/STATUS.md`](docs/STATUS.md) — read that before starting anything.
Releases and versioning are in [`CHANGELOG.md`](CHANGELOG.md) and
[`docs/releases.md`](docs/releases.md). Where each test number in this repository comes from
is recorded in the crate READMEs.

**The board is a classic ESP32, not the ESP32-S3 the research assumed.** `espflash board-info`
(2026-12-12) reports `esp32` revision v3.1, 4 MB flash, **no PSRAM**, BLE 4.2, behind a CH340
USB-serial bridge (MAC `6c:c8:40:5c:54:fc`). The development setup is that one board plus a
phone running the official bitchat app — the phone is the only peer, and the only reference
implementation we can talk to. The S3 premise is
retired in [`docs/research/08-classic-esp32-retarget.md`](docs/research/08-classic-esp32-retarget.md);
for the clock speed, flash size and USB details of this device, [`docs/bringup-log.md`](docs/bringup-log.md)
§1 is the record.

The consequence that shapes everything: a full 240×320 RGB565 frame is 153.6 KB and this part
**cannot** buffer it, so the UI draws in stripes out of ~320 KB of DRAM (`docs/research/08` §3,
`docs/research/05` §2.1). Fonts live in flash, message history is a capped RAM ring, and the
BLE controller competes for the same DRAM.

## Why this is not a fork of `bitchat-esp32`

There is an existing ESP32 port (`hackerhouse-opensource/bitchat-esp32`): a
1,000-hour Zephyr/C firmware for the **ESP32-C6**, terminal-only, no display. It is
excellent reconnaissance and a poor base:

- its packet type table (`0x01 = message`, `0x02 = ack`) matches **no published
  bitchat version** — current apps use `0x01 = announce`, `0x02 = message` (the same
  table `crates/bitchat-mesh/src/node.rs` uses);
- `sender_id` is random per packet instead of `SHA-256(Noise key)[0..8]`, so
  identity, replies and blocking cannot work;
- timestamps are uptime, not UNIX ms; there is no Ed25519 signature; the fragment
  format is its own; padding is applied to every packet type instead of Noise
  frames only.

Full line-level analysis and the list of what is still worth copying:
[`docs/research/04-bitchat-esp32-repo-analysis.md`](docs/research/04-bitchat-esp32-repo-analysis.md).

## Target hardware: the boards on the bench

Two classic-ESP32 CYD2USB boards — green `ec:64:c9:90:f9:28` (c1, `/dev/ttyUSB0`) and black
`c0:cd:d6:85:75:9c` (c2, `/dev/ttyUSB1`) — running the same `p5` binary with per-MAC identity,
plus a phone running the official bitchat app as the reference peer. (The original
`6c:c8:40:5c:54:fc` yellow board was the first touch unit; see `docs/bringup-log.md` §1c for
the case-colour table.) A CH340 bridge enumerates each board as a `/dev/ttyUSBx` port — that
string says nothing about the device, so confirm the MAC with `espflash board-info`
(`docs/bringup-log.md` §1).

The pin map is measured, not copied. [`docs/bringup-log.md`](docs/bringup-log.md) §4b is the
only authority; `crates/cyd-board/src/pins.rs` repeats it as constants so the code and the log
cannot drift apart silently. For the display driver, the per-board panel variants and **every
build flag** (`BITCHAT_UI`, `BITCHAT_PANEL`, `BITCHAT_CAL`, `ALLOW_DEV_IDENTITY`, …) see
[`docs/display-and-pins.md`](docs/display-and-pins.md):

- **LCD** on SPI: SCLK 14 / MOSI 13 / CS 15 / DC 2, no reset line (software reset is enough).
  Backlight **21**, active high — the one pin still *inferred*: the sweep showed the panel is
  GPIO-controlled and lights when 21 is driven, but pin-level attribution 21-vs-27 was never
  captured separately (§2).
- **Touch**: an **XPT2046** on its own SPI bus — SCLK 25 / MOSI 32 / MISO 39 / CS 33 /
  PENIRQ 36, no reset line. No I²C device answers on 16/17 or 22/23, which is what rules out a
  capacitive controller on those pins (§3).
- **LED 4** — the P0 heartbeat blinking it was the first electrically confirmed pin.

Touch calibration is measured too, twice, agreeing within ~90 raw counts: `x_min=549
x_max=3519 y_min=495 y_max=3390`, `x_at=(216,24) y_at=(24,296)`, `swap=false invert_x=true
invert_y=false` (raw x counts *down* to the right). Acceptance was **12/12 buttons hit on a
3×4 grid of 64 px targets, worst offset from centre 13 px** — the numbers, and the two demo bugs
that produced earlier failures, are in [`docs/bringup-log.md`](docs/bringup-log.md) §3.

Still unidentified, and nothing currently needs it: the panel *controller* model (ILI9341 vs
ST7789). The generic init with INVOFF draws correct colours and text, and the panel honours
INVON when asked, so `Config::inverted = false` is the working default (§2).

## Stack: what is written, and what is still a plan

Written and building for `xtensa-esp32-none-elf` (versions from `firmware/Cargo.toml`,
`crates/*/Cargo.toml`):

- `no_std` **esp-hal 1.3.0** (pinned 2026-12-08, `firmware/Cargo.toml`) + **esp-radio
  1.0.0-rc.0** + **esp-rtos 0.5.0** — the radio dependency set sits behind the `p3-ble`
  feature, which is on by default, and is used only by the P3 spike;
- **trouble-host 0.8.0** for BLE, the only Rust BLE host that gives central *and* peripheral
  roles with GATT client *and* server, which is exactly bitchat's peer model — wired into the
  P3 spike, not yet into anything that runs;
- a **hand-rolled display driver** in `crates/cyd-board` (chunked writes, no framebuffer) and a
  hand-rolled XPT2046 + calibration stack — `mipidsi`/`embedded-graphics` were the design
  sketch and are not in the tree;
- RustCrypto: `sha2` (peer IDs, dedup keys, Noise), `x25519-dalek` + `chacha20poly1305` (the
  Noise XX handshake and transport);
- wire format: **upstream v2.x**, conformance-gated on upstream's golden vectors
  (`crates/bitchat-proto/tests/conformance.rs`).

Not written: **Ed25519** signature verification (only the signing *preimage* exists —
`crates/bitchat-proto/src/signing.rs`), any UI above the raw display driver, and NVS
persistence. Rationale, alternatives and the memory budget:
[`docs/research/02-rust-on-esp32s3.md`](docs/research/02-rust-on-esp32s3.md) (read it against
`research/08`) and [`docs/research/05-port-architecture-and-roadmap.md`](docs/research/05-port-architecture-and-roadmap.md).

## One command to a working toolchain

```bash
export GH_TOKEN=...                 # a token created for this container, for git/gh only
./dev.sh                            # sign in to Mistral inside Vibe on its first run
```

`./dev.sh` builds a Debian-based image (Rust + Xtensa toolchain + espflash + gh +
Vibe), passes your board's serial device into it, masks every `.env` in the
workspace with `/dev/null`, and drops you (or the agent) into it.

Credentials you export once are captured into a persistent volume
(`~/.secrets/env`, mode 0600, outside the repo) — so after `docker compose down`,
an image rebuild or a reboot you restart with no environment at all:

```bash
./dev.sh                  # first run: captures GH_TOKEN
docker compose down
./dev.sh                  # loaded from the volume; nothing to re-export
./dev.sh secrets          # which keys are stored (names only)
./dev.sh forget-creds     # delete them
```

```bash
./dev.sh shell      # bash inside the container
./dev.sh build      # cargo build --release (channel "esp" via rust-toolchain.toml)
./dev.sh flash      # espflash flash --monitor
./dev.sh board      # espflash board-info
./dev.sh monitor    # espflash monitor
./dev.sh test       # host tests for the four pure crates
```

On a host where the container cannot see the USB device (Docker Desktop on macOS),
`./flash-host.sh` builds in the container, copies the ELF out and flashes from the
host; `ELF_REL=/target/xtensa-esp32-none-elf/release/<bin> ./flash-host.sh` picks a
binary other than the P0 skeleton. Per-binary detail:
[`firmware/README.md`](firmware/README.md).

Setup detail, udev rules and failure modes: [`docker/README.md`](docker/README.md)
and [`docs/research/06-dev-environment-docker-rust.md`](docs/research/06-dev-environment-docker-rust.md).

## Tests

The protocol, mesh, noise and board-support crates are host-testable and carry the
correctness claims; the firmware bins are only compile-checked (and, on the owner's desk,
run on the board). Counts as of 2026-12-13, summed from the `test result:` lines of the runs
below:

| Crate | Host tests | What they gate |
|---|---|---|
| `crates/bitchat-proto` | 80 (66 unit + 14 conformance + 1 self-test, `--features selftest`) | upstream `wire-format-test-vectors.json` round-trips byte-identically; the board self-test cases |
| `crates/bitchat-mesh` | 45 | dedup key and window, fragment reassembly bounds, announce table, node relay/drop rules, signatures on a rebuilt frame |
| `crates/bitchat-noise` | 17 (5 unit + 10 `tests/xx.rs` + 2 `tests/vectors.rs`) | XX handshake and transport; cacophony + snow transcripts byte for byte |
| `crates/bitchat-node` | 20 (11 unit + 9 `tests/loopback.rs`) | two nodes completing XX and exchanging private messages; a fragmented announce, private message and relay each delivered exactly once |
| `crates/cyd-board` | 38 | geometry, pixel packing, font bits, touch rails/median/calibration |
| `firmware` | none | seven bins, built and linted for the board only |

The workspace pins `channel = "esp"` in `rust-toolchain.toml`, so anything using plain
`cargo` needs `RUSTUP_TOOLCHAIN=stable`; `.cargo/config.toml` pins the Xtensa target (and
rebuilds `core` and `alloc` from source for the BLE stack), so host tests need an explicit
`--target`:

```bash
export PATH=/opt/cargo/bin:$PATH RUSTUP_TOOLCHAIN=stable CARGO_TARGET_DIR=/tmp/host-target
host=$(rustc -vV | sed -n 's/^host: //p')
cargo +stable test -p bitchat-proto --target "$host" --features selftest
cargo +stable test -p bitchat-mesh  --target "$host"
cargo +stable test -p bitchat-noise --target "$host"
cargo +stable test -p cyd-board    --target "$host"
```

`CARGO_TARGET_DIR` matters only inside this project's sandbox, where `target/` is root-owned;
the container sets it to `/target` outside the bind mount for a similar reason.

CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) runs two jobs on every push and
pull request: *host* (fmt, clippy, the four test suites above) and *esp32 firmware build*
(installs the Xtensa fork with `espup`, then builds and lints the bins). Both were last
confirmed green on GitHub at `6dbe968` (2026-12-13); the P3 spike (`7c3ed2b`) has been built
and linted locally only. The firmware job is the one that can fail from a toolchain download
alone, so check that step first.

## Repository layout

```
AGENTS.md                 working rules: layers, codec, sources, secrets, commits
docs/                     research, design, handoff (see docs/README.md)
docs/research/            01 hardware · 02 rust · 03 protocol · 04 repo analysis
                          05 plan · 06 dev env · 07 sources · 08 classic-ESP32 retarget
docs/STATUS.md            the handoff: state, open decisions, next actions
docs/bringup-log.md       the board: identity, confirmed pin map, measurements
docs/display-and-pins.md  display driver, board variants, pin map + all build flags
firmware/                 binary crate: P0 skeleton + one binary per phase
  src/main.rs             P0: banner, 500 ms tick, GPIO4 heartbeat
  src/bin/probe.rs        P0.5: the one-shot pin-map probe
  src/bin/p1.rs           P1: display acceptance
  src/bin/p2.rs           P2: touch acceptance (corners, tolerance, 12 buttons)
  src/bin/p4.rs           P4: the codec self-test, on target
  src/bin/p3.rs           P3: BLE dual-role spike (written, never run)
crates/cyd-board/         pins, geom, font, display, touch, xpt2046
crates/bitchat-proto/     frame, padding, tlv, peer_id, fragment, inner, signing
crates/bitchat-mesh/      dedup, reassembly, peer table, node rules, signatures
crates/bitchat-noise/     Noise XX handshake + Split transport
crates/bitchat-node/      identity, sessions, frame routing (the glue)
docker/                   toolchain image, entrypoint, udev rules
compose.yaml              workspace mount, device passthrough, .env masks
compose.macos.yaml        the host-side override (no USB passthrough)
dev.sh / flash-host.sh    the two entry points (container / host flashing)
.github/workflows/ci.yml  host tests + esp32 build
Cargo.toml                workspace: the members above
rust-toolchain.toml       channel "esp" (Xtensa fork, Rust 1.100.0)
.cargo/config.toml        xtensa-esp32-none-elf, build-std=core+alloc, rust-lld, espflash runner
```

Not in the repository yet: `LICENSE`/`LICENSE-APACHE` (the intended MIT OR Apache-2.0 has
no files, which is overdue now that there is code — `docs/STATUS.md` §4, decision 3), any UI
above the display driver, and NVS persistence.

## Interoperability, honestly

The bitchat wire format is **not frozen**: it had at least two breaking changes in
2026 (packet type renumbering; the Nostr seal change), and there is no versioned
specification — golden test vectors in the upstream repository are the only
conformance artefact. This project therefore treats "matches upstream vectors" as
a build gate, parses unknown packet types defensively, and expects to chase
protocol changes. See [`docs/research/03-bitchat-protocol.md`](docs/research/03-bitchat-protocol.md).

Two interop questions are still open decisions, not code: whether to inflate raw-DEFLATE
payloads at all (`crates/bitchat-proto/README.md`, "What is next") and whether the classic
controller can hold a central and a peripheral link at once (P3) — both in
[`docs/STATUS.md`](docs/STATUS.md) §4.

## Relationship to upstream

Not affiliated with the bitchat authors or with the ESP32-C6 port. Upstream bitchat
is released into the public domain (Unlicense); the ESP32-C6 reference firmware is
BSD-3-Clause. This repository's own code is intended to be MIT OR Apache-2.0; the licence
files are still missing (`docs/STATUS.md` §4, decision 3).
