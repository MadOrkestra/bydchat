# bydchat — bitchat on a classic ESP32 touch terminal

<p align="center">
  <img src="docs/img/logo.svg" alt="bydchat — the boot splash: pixel speech-bubble mark with radio arcs, Boutique wordmark, version" width="480">
</p>

A from-scratch Rust implementation of [bitchat](https://github.com/permissionlesstech/bitchat)
— the serverless BLE mesh messenger — for a cheap **classic ESP32 board with a 240×320
touchscreen** (a "Cheap Yellow Display"): a pocket terminal that finds nearby bitchat users,
shows the mesh, and chats without internet, accounts or phones.

## What it does today

**Status: beta (0.x), hardware-tested on real boards.** The board is a real bitchat peer
over BLE:

- encrypted private messages (Noise XX) with the stock bitchat app and with other boards,
  with delivered/read receipts — one checkmark beside the timestamp, colour-coded;
- public `#channels` and group chats (creator-signed, epoch-checked invites);
- a touch UI: conversation list, bubbles, on-screen keyboard, drag scrollback;
- an identity generated from the hardware RNG on first boot and persisted in flash —
  it survives reboot and reflash;
- message history persisted in flash and restored at boot; DMs queued while a peer was
  offline are sent when it comes back;
- mesh relay: boards forward frames for peers that are not directly connected.

What is **not** done yet, honestly: the wire format is still chasing upstream (bitchat has
no frozen spec — see [Interoperability](#interoperability-honestly)), a third board's worth
of three-hop relays is unproven, keys sit in plaintext flash (no ESP32 flash encryption
yet), and a long soak can exhaust the BLE stack's memory (a known esp-radio issue).
Per-phase state: [`docs/STATUS.md`](docs/STATUS.md); every accepted caveat with its
tracking issue: [`docs/KNOWN-LIMITATIONS.md`](docs/KNOWN-LIMITATIONS.md).

## Hardware you need

- A **classic ESP32 CYD** — 240×320 SPI TFT + XPT2046 resistive touch (Sunton
  `ESP32-2432S028`-style), 4 MB flash. Not the S3, not the C6.
- Known-working panel variants: **CYD2USB** (ST7789) and the yellow **ILI9341** board.
- A USB-serial bridge to flash and watch the log (the CH340 these boards ship with works).
- A phone running the official bitchat app is the easiest first peer — but two boards talk
  to each other directly.

## Flash it

```bash
# from a release: download bydchat-vX.Y.Z.bin from the Releases page, then
espflash flash --port /dev/ttyUSB0 --flash-size 4mb bydchat-v0.2.0.bin
espflash monitor --port /dev/ttyUSB0

# or build from source (Docker container with the full toolchain):
./dev.sh build
espflash flash --port /dev/ttyUSB0 target/xtensa-esp32-none-elf/release/bydchat
```

Build `bydchat` with `BITCHAT_UI=1` — without that flag the board runs fine but the screen
stays dark. First boot generates the identity and nickname automatically; change the
nickname in the on-screen settings. Full instructions, all build flags, first-run details
and troubleshooting: **[`USAGE.md`](USAGE.md)**.

## Using it

Tap the header chevron for the conversation list; tap a peer, type, SEND. `#hashtag` in
the text selects a public channel — boards running this firmware publish only the SHA-256
digest of a public message, never its text, because a public frame is a broadcast. Group
invites from the stock app are verified before a key is stored. Everything on screen is
also logged over the serial console (115200 baud) with a reason for every dropped frame.

- [`USAGE.md`](USAGE.md) — the full user guide: hardware, flashing, flags, usage, troubleshooting
- [`CHANGELOG.md`](CHANGELOG.md) — what changed between firmware versions
- [`docs/releases.md`](docs/releases.md) — how releases are cut and versioned
- [`LICENSE`](LICENSE) — the repository is dual-licensed MIT OR Apache-2.0

## Interoperability, honestly

The bitchat wire format is **not frozen**: it had at least two breaking changes in 2026,
and there is no versioned specification — golden test vectors in the upstream repository
are the only conformance artefact. This project treats "matches upstream vectors" as a
build gate (`crates/bitchat-proto/tests/conformance.rs`), parses unknown packet types
defensively, and expects to chase protocol changes.

Not affiliated with the bitchat authors or with any other ESP32 port. Upstream bitchat is
public domain (Unlicense); this repository's own code is MIT OR Apache-2.0.

## For developers

Everything aimed at building, hacking on and verifying this firmware lives in
**[`docs/README.md`](docs/README.md)** — the development documentation: getting started
with the toolchain, hardware and pin information, the crate map, testing and CI, and the
research index. [`AGENTS.md`](AGENTS.md) holds the working rules for editing this
repository, and [`docs/STATUS.md`](docs/STATUS.md) is the always-current handoff.
