# Docs

Research and design notes for a from-scratch Rust port of **bitchat** to an
**ESP32-S3 touch terminal** (240×320 SPI TFT + capacitive touch).

Everything here was researched on **2026-12-12**; versions and dates matter and
are part of the claims. Sources are numbered inside each document and re-checked
in `research/07-sources-and-verification.md`.

## Start here

[`STATUS.md`](STATUS.md) — the handoff: what exists, what is proven, open
decisions, and the next three actions. Read it before anything else; it is
rewritten at the end of each session.

## Research tree

| File | What it answers |
|---|---|
| [`research/01-hardware-esp32s3-cyd-touch.md`](research/01-hardware-esp32s3-cyd-touch.md) | What "CYD" really is, which boards are ESP32-S3, pin maps for the S3 touch boards, PSRAM/strapping-pin traps, which board to buy |
| [`research/02-rust-on-esp32s3.md`](research/02-rust-on-esp32s3.md) | Rust on S3: `esp-hal`/`esp-radio` vs `esp-idf-*`, BLE dual role via `trouble-host`, display/touch crates, GUI options, crypto, measured budgets |
| [`research/03-bitchat-protocol.md`](research/03-bitchat-protocol.md) | The bitchat protocol from the source of truth: packet types, header layout, padding, TLVs, Noise XX, flood control, store-and-forward, Nostr, interop hazards |
| [`research/04-bitchat-esp32-repo-analysis.md`](research/04-bitchat-esp32-repo-analysis.md) | Line-level analysis of `hackerhouse-opensource/bitchat-esp32` (Zephyr, ESP32-C6): what to keep, what is wrong, why it is not a v2 wire-compatible base |
| [`research/05-port-architecture-and-roadmap.md`](research/05-port-architecture-and-roadmap.md) | The synthesis: hardware choice, wire-format decision, stack choice, architecture, memory budget, 9-phase roadmap, risk register, open questions |
| [`research/06-dev-environment-docker-rust.md`](research/06-dev-environment-docker-rust.md) | Containerised toolchain: images, caches, udev, USB passthrough, failure modes, and the one-command flow (`./dev.sh`) |
| [`research/07-sources-and-verification.md`](research/07-sources-and-verification.md) | How the sources were checked, what failed, and what is still unverified |
| [`research/08-classic-esp32-retarget.md`](research/08-classic-esp32-retarget.md) | **The board is a classic ESP32, not an S3**: what that retires, the no-PSRAM memory budget, BLE 4.2 dual-role risk, toolchain deltas, phase-by-phase changes |
| [`bringup-log.md`](bringup-log.md) | The board on the desk: identity, verified pin map, power/RF measurements, bring-up sequence. **The only authority for pin numbers.** |

## Read in this order

1. `05` — the plan (15 minutes, no hardware needed).
2. `01` §10 + `bringup-log.md` — identify the board you already have before
   writing any pin constant.
3. `08` — the retarget forced by `board-info`: read before believing any S3 number
   in `01`, `02` or `05`.
4. `03` + `04` — the protocol, and the trap of the existing ESP32 port.
5. `02` — the stack, and which crate will hurt first.
6. `06` — how to build and flash without polluting the host.

## Conventions used in these documents

- **Claims carry sources.** `[S12]`-style markers resolve in each document's own
  Sources section; the verification note re-checks the URLs.
- **UNVERIFIED** marks something that could not be confirmed from a primary
  source in this session. It is not a guess dressed up as a fact.
- **Versions are pinned with dates** because this ecosystem moves weekly:
  `esp-hal`, `trouble`, and the bitchat wire format all changed materially within
  the last few months.
- No emoji, no marketing prose: these are engineering documents.

## Where the code lives

The repository is one project: `firmware/` (binary crate: P0 skeleton, the P0.5
`probe`, and the P1 `p1` display demo — see its `README.md`), `crates/cyd-board`
(pin map, display driver, eventually touch; the pure parts are host-tested),
`crates/bitchat-proto` (frame + padding done, TLVs next — see its `README.md`),
`crates/bitchat-noise` (P5, not started), `docs/` (this tree plus the bring-up log),
`docker/` (the dev image). Workspace root `Cargo.toml`, `.cargo/config.toml` and
`rust-toolchain.toml` pin the ESP32-S3 target. See `research/05` §2 and the root
`README.md`.
