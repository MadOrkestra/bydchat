# Changelog

All notable changes to this project are documented in this file.

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html) for the **firmware
binaries** (`firmware/src/bin/*`) as described in [`docs/releases.md`](docs/releases.md).
The project is in **beta**: versions are `0.x.y`, where a MINOR bump covers new features *and*
any wire-format change (semver allows anything in `0.x`), and a PATCH bump is a fix that
changes nothing on the air. `1.0.0` starts when the wire format is stable against the stock
app.

Host crates (`crates/*`) are versioned independently in their own `Cargo.toml`; the firmware
version is the version of the flashed image, recorded in the boot banner and in git tags
(`vX.Y.Z`).

## [Unreleased]

### Documentation

- Repository split for two audiences (issue #83): the public flash/usage guide is the new
  root `USAGE.md` (hardware requirements, flashing a release, building from source, build
  flags, first-run identity, usage, troubleshooting) and `docs/` is marked
  development-internal in `docs/README.md`; the release flow (`CHANGELOG.md` +
  `docs/releases.md`) is wired into the public docs.
- Root `LICENSE` notice added: the repository is dual-licensed `MIT OR Apache-2.0` (the
  two full texts and the per-crate `license` keys have been in place since PR #46); the
  README's "license files still missing" claim is corrected.

### Fixed

- Boot halt on both bench boards: `group_store_load()` no longer runs inside `node_init()`
  (that frame holds the 12 KiB `Node` temporary), and the group-store buffer is sized to its
  used prefix (324 B, word-aligned, `read_nor`/`write_nor` direct path) instead of a 4 KiB
  static that shrank the main stack to 30,688 bytes and overflowed it inside `Node::new`.
- c2 never completing Noise XX with the phone ("reachable on mesh" but unverified): a
  *relayed* announce (c1's, riding the phone's link) no longer condemns the link it arrived
  on — duplicate-link detection now requires the announce sender to be the link's own
  authenticated session peer.
- Incoming message in the open chat repainted the whole log band (~84% of the panel); it now
  draws only the new bottom row when the log does not scroll.
- A message sent from the touchscreen was displayed twice in the sender's log (double local
  echo: `ui_send` pushed to `UI_LOG` and the `console_*` send path echoed again).

### Added

- Group-store persistence across reflash uses a word-aligned sector buffer sized
  `GROUP_STORE_USED` = 324 bytes.

### Fixed

- Audit fixes that need no hardware (commit 5a19045): `UI_LOG` is read in insertion order
  (messages no longer scramble after the 12-line ring wraps), peer expiry uses the same
  wall clock as the rest of the node, `SEEN_DM` is cleared when a stale session is dropped,
  and the flash group-store validates the stored `name_len` before slicing (a torn sector
  can no longer panic boot).

### Documentation

- This changelog and the release process in `docs/releases.md` (beta versioning: `0.x.y`,
  MINOR covers wire changes until 1.0.0).
- 39 audit issues filed on GitHub and labelled by category (ui/p5/node/mesh/proto/noise/
  security/performance/size/docs/release).

### Changed

- Mesh relay: incomplete fragment envelopes and valid announces that only fail with a full
  peer table are now relayed onward; directed Noise frames addressed to a third peer relay
  instead of being consumed; duplicate group (0x25) frames are deduped (PR #43).
- Security hardening: inbound frames more than ±120 s from our wall clock are dropped as
  stale, leaves require a valid signature, and XX message-1 floods from a different sender
  within 2 s are refused (PR #44).
- Release profile strips debug info: the `p5` ELF drops from ~11.1 MB to ~0.9 MB (PR #46).
- Group-store flash writes are debounced to one per 10 s status tick (PR #45).
- Added LICENSE-MIT / LICENSE-APACHE-2.0 and `license = "MIT OR Apache-2.0"` in all manifests
  (PR #46).
- Chat log word-wraps long messages instead of eliding them (PR #48).
- Display SPI bus 26 -> 40 MHz: full repaint 168 -> 106 ms measured on hardware (PR #49).
- The boot log now prints the panel RDDID (PR #50).
- Every SHA-256 in the firmware (dedup tags, peer IDs, public digests, Noise
  HKDF) now runs on the ESP32's hardware SHA accelerator; the software `sha2`
  code is no longer linked (ELF −11 KB). A NIST known-answer self-test runs at
  boot before the radio starts (PR #52, #35).
- Per-link task stacks right-sized: `OUT_BUF`/`FRAME_BUF` 1088 -> 680 (worst-case
  frame is 673 bytes, pinned by a proto test) and the group-message payload is
  borrowed instead of copied to a 1280 B stack scratch (PR #51, #37).

## [0.1.0] - 2026-12-13

First working node release: `p5` links to the stock bitchat app and to a second board,
completes Noise XX, exchanges encrypted DMs with delivered receipts, relays announces and
public digests, group chats (0x25) board-to-board, and the P7 touch UI on the CYD2USB boards.
Hardware-verified on `ec:64:c9:90:f9:28` (c1) and `c0:cd:d6:85:75:9c` (c2).

[Unreleased]: https://github.com/MadOrkestra/bitchat-cyd/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/MadOrkestra/bitchat-cyd/releases/tag/v0.1.0
