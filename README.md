# bitchat-cyd — bitchat on an ESP32-S3 touch terminal

A from-scratch Rust implementation of [bitchat](https://github.com/permissionlesstech/bitchat)
— the serverless BLE mesh messenger — for a cheap **ESP32-S3 board with a 240×320
touchscreen**: a pocket terminal that finds nearby bitchat users, shows the mesh,
and chats without internet, accounts or phones.

**Status: research complete, phase P0 skeleton written and built (not yet flashed).**
Current state and next actions: [`docs/STATUS.md`](docs/STATUS.md). The repository
holds the research and design work (`docs/`), the development container (`docker/`,
`compose.yaml`, `dev.sh`, `flash-host.sh` for hosts where USB passthrough is
unavailable), and the first firmware crate (`firmware/` — boot banner plus heartbeat,
whose only job is to prove the flash loop on real hardware; see
[`firmware/README.md`](firmware/README.md)). Read
[`docs/research/05-port-architecture-and-roadmap.md`](docs/research/05-port-architecture-and-roadmap.md)
for the plan; P0.5, the board probe, is the next artifact.

**The board on the desk is a classic ESP32, not an ESP32-S3.** `espflash board-info`
(2026-12-12) reports `esp32` revision v3.1, 4 MB flash, no PSRAM, behind a USB-serial
bridge. The research below was written against an S3 CYD, so PSRAM framebuffers, BLE 5
and USB-JTAG are hypotheses rather than facts: [`docs/bringup-log.md`](docs/bringup-log.md)
§1 and [`docs/STATUS.md`](docs/STATUS.md) §4 carry the consequence and the open
decision.

---

## Why this is not a fork of `bitchat-esp32`

There is an existing ESP32 port (`hackerhouse-opensource/bitchat-esp32`): a
1,000-hour Zephyr/C firmware for the **ESP32-C6**, terminal-only, no display. It is
excellent reconnaissance and a poor base:

- its packet type table (`0x01 = message`, `0x02 = ack`) matches **no published
  bitchat version** — current apps use `0x01 = announce`, `0x02 = message`;
- `sender_id` is random per packet instead of `SHA-256(Noise key)[0..8]`, so
  identity, replies and blocking cannot work;
- timestamps are uptime, not UNIX ms; there is no Ed25519 signature; the fragment
  format is its own; padding is applied to every packet type instead of Noise
  frames only.

Full line-level analysis and the list of what is still worth copying:
[`docs/research/04-bitchat-esp32-repo-analysis.md`](docs/research/04-bitchat-esp32-repo-analysis.md).

## Target hardware: the board on hand

**Three classic-ESP32 CYDs ("Cheap Yellow Display"), measured 2026-12-12:**
`espflash board-info` reports `esp32` revision v3.1, 4 MB flash, **no PSRAM**, BLE 4.2,
USB-serial bridge on all three. **Board C is the touch unit and the only development target** — no
S3 variant, no chip-selection feature. A and B are mesh peers for interop testing
(A↔B direct, A↔B↔C relay) and run the same firmware. The S3 premise the research was
written against is retired: [`docs/research/08-classic-esp32-retarget.md`](docs/research/08-classic-esp32-retarget.md).

What remains is identifying the **panel and touch controller**, because the CYD label
still covers ILI9341 vs ST7789 and XPT2046 (resistive, SPI) vs an I²C capacitive part,
on different pins.

- Procedure: [`docs/research/01-hardware-esp32s3-cyd-touch.md`](docs/research/01-hardware-esp32s3-cyd-touch.md) §10 — eleven steps, no soldering, ~an hour (silkscreen, `espflash board-info`, `lsusb`, panel init per candidate, I²C scan for the touch chip).
- Results go in [`docs/bringup-log.md`](docs/bringup-log.md) — the only authority for pin numbers in this repository.

What is known without identification: 240×320 RGB565 is 153.6 KB per full frame,
which this part **cannot** buffer — the UI draws in stripes out of ~320 KB of DRAM
(see `docs/research/08` §3). Fonts live in flash, message history is a capped RAM
ring, and the BLE controller competes for the same DRAM.

## Stack (as designed, none of it written yet)

- `no_std` **esp-hal 1.3** + **esp-radio** + **esp-rtos**
- **trouble-host** for BLE — the only Rust BLE host that gives central *and*
  peripheral roles with GATT client *and* server, which is exactly bitchat's peer
  model
- `mipidsi` + `embedded-graphics` for the display, a hand-rolled immediate-mode
  chat UI (no toolkit until BLE is proven)
- RustCrypto for X25519 / ChaCha20-Poly1305 / SHA-256 / Ed25519
- wire format: **upstream v2.x**, conformance-gated on upstream's golden vectors

Rationale, alternatives and the memory budget:
[`docs/research/02-rust-on-esp32s3.md`](docs/research/02-rust-on-esp32s3.md) and
[`docs/research/05-port-architecture-and-roadmap.md`](docs/research/05-port-architecture-and-roadmap.md).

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
./dev.sh build      # cargo +esp build --release
./dev.sh flash      # espflash flash --monitor
./dev.sh board      # espflash board-info
./dev.sh test       # host-side unit tests
```

Setup detail, udev rules and failure modes: [`docker/README.md`](docker/README.md)
and [`docs/research/06-dev-environment-docker-rust.md`](docs/research/06-dev-environment-docker-rust.md).

## Repository layout

```
docs/                     research and design (see docs/README.md)
docs/research/            01 hardware · 02 rust · 03 protocol · 04 repo analysis
                          05 plan · 06 dev env · 07 sources & verification
docker/Dockerfile         toolchain image (Rust, Xtensa, espflash, gh, vibe)
docker/entrypoint.sh      capability report + env-only credentials
compose.yaml              workspace mount, device passthrough, .env masks
dev.sh                    the one command
```

Planned, not yet created: `firmware/` (binary crate), `crates/bitchat-proto`,
`crates/bitchat-noise`, `crates/cyd-board`.

## Interoperability, honestly

The bitchat wire format is **not frozen**: it had at least two breaking changes in
2026 (packet type renumbering; the Nostr seal change), and there is no versioned
specification — golden test vectors in the upstream repository are the only
conformance artefact. This project therefore treats "matches upstream vectors" as
a build gate, parses unknown packet types defensively, and expects to chase
protocol changes. See [`docs/research/03-bitchat-protocol.md`](docs/research/03-bitchat-protocol.md).

## Relationship to upstream

Not affiliated with the bitchat authors or with the ESP32-C6 port. Upstream bitchat
is released into the public domain (Unlicense); the ESP32-C6 reference firmware is
BSD-3-Clause. This repository's own code is intended to be MIT OR Apache-2.0
(licence files land with the first code).
