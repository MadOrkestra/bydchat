# Docs — development-internal notes

**This tree is for the people developing the firmware, not for its users.** If you want to
flash and run bitchat on a CYD, start at the root: [`../USAGE.md`](../USAGE.md) (flash and
usage), [`../README.md`](../README.md) (project overview) and
[`../CHANGELOG.md`](../CHANGELOG.md) (versions). Everything below is bench and research
material — bring-up logs, plans, status rewrites — kept in the open because the project is
public, but written for the two of us hacking on the hardware.

Research, design and bring-up notes for a from-scratch Rust port of **bitchat** to the
board on the desk: a **classic ESP32** "Cheap Yellow Display" (2.8" 240×320 SPI TFT +
XPT2046 resistive touch, 4 MB flash, no PSRAM). `espflash board-info`, 2026-12-12 — the
S3 premise the research was written against is retired in `research/08`.

Every other file in this directory is listed below; this index is the only one that is
not. Versions and dates are part of the claims: the research tree was written on
**2026-12-12**, while `STATUS.md` and `bringup-log.md` are amended as work happens and carry
their own dates.

## Files

| File | What it answers |
|---|---|
| [`STATUS.md`](STATUS.md) | **Start here.** The handoff: what exists, what is proven on hardware versus assumed, the open decisions, and the next actions. Rewritten at the end of each session. |
| [`KNOWN-LIMITATIONS.md`](KNOWN-LIMITATIONS.md) | Every accepted caveat, ceiling and trade-off in one place — session cap, RAM-only outbox, BLE stack bugs, plaintext flash, toolchain pins — each with its tracking issue. Check here before "fixing" anything that was deliberate. |
| [`releases.md`](releases.md) | Firmware versioning (semver) and the release process: changelog, tag, build flags, flash, verify. Pairs with [`../CHANGELOG.md`](../CHANGELOG.md) at the repo root. |
| [`HANDOFF.md`](HANDOFF.md) | The P5 private-messaging handoff (2026-12-13): what works on hardware, the still-open offline-queue bug and its evidence, and the next steps to try. |
| [`bringup-log.md`](bringup-log.md) | The board: identity and MACs, verified pin map (§4b), display and touch measurements (§2, §3), the phase sequence log (§6). **The only authority for pin numbers.** |
| [`display-and-pins.md`](display-and-pins.md) | The display driver and pin map collected with every build flag (`BITCHAT_UI`/`BITCHAT_PANEL`/`BITCHAT_CAL`/`ALLOW_DEV_IDENTITY`/…), the per-board panel variants (ILI9341 vs CYD2USB ST7789), and the dark/white-screen symptom table. Written 2026-12-14. |
| [`design-ui.md`](design-ui.md) | The screen: bands, typography, colour tokens, bubbles, the conversation dropdown, the redraw strategy and what each host test guards. The reference for anything drawn on the panel. |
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

There is no other document here. A new file means a new row in the table above
(`AGENTS.md` §5).

## Read in this order

1. `STATUS.md` — the current state, then `05` for the plan.
2. `bringup-log.md` §1–§4b — identify the board you already have before writing any pin
   constant. It is filled in; the answers are there, not in a vendor wiki.
3. `08` — the retarget forced by `board-info`: read before believing any S3 number in `01`,
   `02` or `05`.
4. `03` + `04` — the protocol, and the trap of the existing ESP32 port.
5. `02` — the stack, and which crate will hurt first.
6. `06` — how to build and flash without polluting the host.

## Conventions used in these documents

- **Claims carry sources.** `[S12]`-style markers resolve in each document's own Sources
  section; `07` re-checks the URLs.
- **UNVERIFIED** marks something that could not be confirmed from a primary source in this
  session. It is not a guess dressed up as a fact.
- **Versions are pinned with dates** because this ecosystem moves weekly: `esp-hal`,
  `trouble`, and the bitchat wire format all changed materially within the last few months.
- Measured numbers (pins, raw touch counts, calibration) belong in `bringup-log.md` and are
  only repeated elsewhere with a link back to the section they came from.
- No emoji, no marketing prose: these are engineering documents.

## Where the code lives

The code is not in this directory. `firmware/` and five of the seven crates have a README
with what the code does and what its tests gate; `crates/cyd-ui` and `crates/cyd-sd` do
not, so their rows describe the crates instead.

| Path | State |
|---|---|
| [`firmware/`](../firmware/README.md) | binary crate with one binary per phase plus the node the boards run: `p5` (a real bitchat peer — UI, NVS identity, outbox, flash message log, scrollback), `main` (P0 skeleton), `probe` (P0.5), `p1` (display), `p2` (touch), `p4` (on-target codec self-test), `p3` (BLE dual-role spike, proven on the board), plus the `ui_demo`/`fontdemo`/`sdtest` bench demos |
| [`crates/cyd-board`](../crates/cyd-board/README.md) | board support: the confirmed pin map as constants, `geom` (clipping, pixel packing), `font` (5×7, const-evaluated), `display` and `xpt2046` behind the `hardware` feature, `touch` (rail filter, median, calibration anchored to the tapped pixels), `store` (the append-only NVS log behind identity, clock, groups, favourites). 67 host tests cover the pure parts |
| [`crates/cyd-ui`](../crates/cyd-ui/) | the P7 chat UI: layout table, hit-testing, region-based drawing on proportional U8g2 fonts through an `embedded-graphics` compatibility layer; scroll window and page math. 35 host tests |
| [`crates/cyd-sd`](../crates/cyd-sd/) | SD-card access for the classic ESP32 (no free SPI controller for SDMMC): bit-banged SPI core, block device, scripted mock card. Host-tested against the SPI-mode protocol; 12 tests (`--features mock`) |
| [`crates/bitchat-proto`](../crates/bitchat-proto/README.md) | `no_std` wire format: `frame`, `padding`, `tlv`, `peer_id`, `fragment`, `inner`, `private_message`, `file`, `board`, `courier`, `request_sync`, `peer_state`, `signing`, `ed25519`, `sha256`, `selftest`; 131 host tests including the upstream conformance gate and the fuzz-lite sweeps |
| [`crates/bitchat-node`](../crates/bitchat-node/README.md) | the glue: `identity`, `session`, `node` — handshake driving, lazy sessions, the at-least-once outbox, group verification, frame routing, rebuilt fragment sets routed like whole frames; 80 host tests including two nodes chatting on the host |
| [`crates/bitchat-mesh`](../crates/bitchat-mesh/README.md) | `no_std`, allocator-free mesh behaviour: `dedup`, `reassembly`, `peer`, `node` (signature enforcement); 53 host tests |
| [`crates/bitchat-noise`](../crates/bitchat-noise/README.md) | `no_std` Noise `XX_25519_ChaChaPoly_SHA256` handshake and both transport framings (spec + bitchat's extracted nonce); 25 host tests, including the cacophony and snow transcripts byte for byte |

The workspace root `Cargo.toml` lists those five members and defaults to `firmware`;
`rust-toolchain.toml` pins `channel = "esp"` and `.cargo/config.toml` pins
`xtensa-esp32-none-elf` plus `build-std = ["core", "alloc"]`, so host-side crates are built with an
explicit `--target` and `RUSTUP_TOOLCHAIN=stable` (the root `README.md` has the four-line
version). The architecture the layers are supposed to keep is `research/05` §2.
