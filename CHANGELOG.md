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

## [0.4.0] - 2026-12-19

### Added

- splash version line + a release gate that fires on merged release PRs ([#171](https://github.com/MadOrkestra/bydchat/issues/171)) ([#172](https://github.com/MadOrkestra/bydchat/issues/172))

### Changed

- STATUS for the v0.3.0 cut; fix release-publish's dated-heading gate
- STATUS — the release gate fix landed in PR [#172](https://github.com/MadOrkestra/bydchat/issues/172)
- UI screen mock-ups and the bydchat logo ([#175](https://github.com/MadOrkestra/bydchat/issues/175))
- batch multiple issues per PR to conserve CI minutes
- link every changelog issue reference to its issue

## [0.3.0] - 2026-12-16

### Added

- automated release flow + dependabot ([#153](https://github.com/MadOrkestra/bydchat/issues/153))
- boot splash — a short bydchat identity animation ([#160](https://github.com/MadOrkestra/bydchat/issues/160)) ([#165](https://github.com/MadOrkestra/bydchat/issues/165))
- rename the firmware binary to bydchat ([#152](https://github.com/MadOrkestra/bydchat/issues/152)) ([#158](https://github.com/MadOrkestra/bydchat/issues/158))
- sender name above every group/public bubble, stamp on the name row ([#159](https://github.com/MadOrkestra/bydchat/issues/159)) ([#161](https://github.com/MadOrkestra/bydchat/issues/161))

### Fixed

- release-pr must not resolve Cargo.lock offline ([#155](https://github.com/MadOrkestra/bydchat/issues/155))

### Changed

- STATUS session entry; releases.md prerequisite ([#156](https://github.com/MadOrkestra/bydchat/issues/156))
- air between the sender-name row and its bubble ([#159](https://github.com/MadOrkestra/bydchat/issues/159)) ([#162](https://github.com/MadOrkestra/bydchat/issues/162))
- build(deps): Bump actions/checkout from 4 to 7 ([#154](https://github.com/MadOrkestra/bydchat/issues/154))
- clear the panel black before the backlight comes up ([#160](https://github.com/MadOrkestra/bydchat/issues/160)) ([#166](https://github.com/MadOrkestra/bydchat/issues/166))
- research/12 — WiFi and internet transports ([#163](https://github.com/MadOrkestra/bydchat/issues/163)) ([#164](https://github.com/MadOrkestra/bydchat/issues/164))
- splash dwell to 5 s ([#160](https://github.com/MadOrkestra/bydchat/issues/160)) ([#168](https://github.com/MadOrkestra/bydchat/issues/168))
- tools: bench-mon.py — serial console driver that survives the CH340 reset traps ([#167](https://github.com/MadOrkestra/bydchat/issues/167))
- verify USB before assuming no hardware; claim issues in progress ([#157](https://github.com/MadOrkestra/bydchat/issues/157))

## [0.2.0] - 2026-12-17

The first tagged release: everything from the 0.1.0 node plus the persistence, UI and
link-stability arcs, hardware-verified on the two bench boards (c1/c2) against the stock
app. Release image (`p5`, `BITCHAT_UI=1`, release profile): **843,216 / 4,128,768 bytes of
the 4 MB app partition (20.42 %)**. The boot banner now prints the firmware version
(`board: mac=… nickname=… generation=… firmware=v0.2.0`).

### Added

- **NVS persistence**: the identity (Noise static key, Ed25519 seed, nickname) is
  generated from the TRNG on first boot and persisted to the flash's NVS partition — it
  survives reboot *and* reflash; the compiled-in dev seeds are refused unless
  `ALLOW_DEV_IDENTITY` is set ([#22](https://github.com/MadOrkestra/bydchat/issues/22), [#23](https://github.com/MadOrkestra/bydchat/issues/23)). The clock offset ([#28](https://github.com/MadOrkestra/bydchat/issues/28)), the group store ([#24](https://github.com/MadOrkestra/bydchat/issues/24))
  and favourites ([#22](https://github.com/MadOrkestra/bydchat/issues/22)) persist on the same append-only, CRC'd log.
- **The P7 touch UI** (`crates/cyd-ui`, behind `BITCHAT_UI=1`): bubbles on proportional
  U8g2 fonts, the conversation dropdown with per-room unread counts ([#29](https://github.com/MadOrkestra/bydchat/issues/29)), a settings
  screen, word wrap ([#30](https://github.com/MadOrkestra/bydchat/issues/30)), drag scrollback ([#79](https://github.com/MadOrkestra/bydchat/issues/79)) and region-based repainting.
- **Flash message history**: every shown line is appended to a CRC'd two-phase-commit
  ring in the flash's last 64 KiB and the newest twelve lines are restored at boot ([#80](https://github.com/MadOrkestra/bydchat/issues/80)).
- **An at-least-once outbox**: a DM queued while a peer is offline parks, is re-sealed
  fresh on every retry and retires on the delivered receipt ([#114](https://github.com/MadOrkestra/bydchat/issues/114), [#120](https://github.com/MadOrkestra/bydchat/issues/120)); offline
  favourites and the newest DM partners stay in the room list.
- **Lazy session establishment** ([#76](https://github.com/MadOrkestra/bydchat/issues/76)): the board no longer opens XX with every peer it
  meets — the first DM to a sessionless peer parks and triggers the handshake, and the
  session table (4 entries) evicts the stalest session, not an arbitrary one.
- **Group invites are verified, not just decoded**: creator-pinned signing keys,
  stored-admin rules, epoch non-regression and Ed25519 signatures over the v1/v2/v3
  content before any group key is stored; `0x25` senders are checked against the stored
  roster ([#17](https://github.com/MadOrkestra/bydchat/issues/17), [#18](https://github.com/MadOrkestra/bydchat/issues/18)).
- **Ed25519 signature verification** (`crates/bitchat-proto/src/ed25519.rs`) and announce
  signature enforcement in the mesh layer — a forgery is dropped and not relayed.
- **All SHA-256 on the ESP32's hardware SHA accelerator** (dedup tags, peer IDs, public
  digests, Noise HKDF), with a known-answer self-test at boot (PR [#52](https://github.com/MadOrkestra/bydchat/issues/52), [#35](https://github.com/MadOrkestra/bydchat/issues/35)).
- **SD-card groundwork** (`crates/cyd-sd` + the `sdtest`/`probe19`–`probe21` bins): a
  host-tested bit-banged SPI-mode core and block device, accepted on both bench boards
  ([#138](https://github.com/MadOrkestra/bydchat/issues/138)–[#140](https://github.com/MadOrkestra/bydchat/issues/140)).
- **Fuzz-lite sweeps**: every truncation, single-byte flip and seeded mutation across all
  codec readers — 2,390 cases, no panic, run in CI ([#20](https://github.com/MadOrkestra/bydchat/issues/20)).
- The docs split ([#83](https://github.com/MadOrkestra/bydchat/issues/83), PR [#150](https://github.com/MadOrkestra/bydchat/issues/150)): a user guide at the root (`USAGE.md`), a developer
  handbook under `docs/`, and the dual MIT OR Apache-2.0 license notice (`LICENSE`,
  tying [#69](https://github.com/MadOrkestra/bydchat/issues/69)'s license files to the whole repo).

### Changed

- Dial arbitration extended to the BLE dial (the lower-peer-id rule) plus the 10 s
  sessioned announce cadence: the phone no longer tears down board links every 15–30 s
  ([#16](https://github.com/MadOrkestra/bydchat/issues/16), PR [#133](https://github.com/MadOrkestra/bydchat/issues/133)).
- Display SPI bus 26 → 40 MHz: measured full repaint 168 → 106 ms (PR [#49](https://github.com/MadOrkestra/bydchat/issues/49)).
- Mesh relay: incomplete fragment envelopes and valid announces that only fail with a
  full peer table are relayed onward; directed Noise frames addressed to a third peer
  relay instead of being consumed; duplicate group (0x25) frames are deduped (PR [#43](https://github.com/MadOrkestra/bydchat/issues/43)).
- Security hardening: inbound frames more than ±120 s from our wall clock are dropped as
  stale, leaves require a valid signature, and XX message-1 floods from a different
  sender within 2 s are refused (PR [#44](https://github.com/MadOrkestra/bydchat/issues/44)).
- Release profile strips debug info: the `p5` ELF drops from ~11.1 MB to ~0.9 MB (PR [#46](https://github.com/MadOrkestra/bydchat/issues/46)).
- Group-store flash writes are debounced to one per 10 s status tick (PR [#45](https://github.com/MadOrkestra/bydchat/issues/45)).
- Per-link task stacks right-sized: `OUT_BUF`/`FRAME_BUF` 1088 → 680 (the worst-case
  frame is 673 bytes, pinned by a proto test) and the group-message payload is borrowed
  instead of copied to a 1280 B stack scratch (PR [#51](https://github.com/MadOrkestra/bydchat/issues/51), [#37](https://github.com/MadOrkestra/bydchat/issues/37)).
- The `p5` boot banner prints the firmware version (`firmware=v…` on the identity line),
  as `docs/releases.md` requires for identifying a flashed image.

### Fixed

- The phone↔board handshake regression ([#65](https://github.com/MadOrkestra/bydchat/issues/65)): the hardware-SHA wrapper discarded
  `ShaDigest::update`'s remainder, so every hash crossing the engine's 64-byte chunk lost
  its tail and message 2 of the XX handshake verified against a broken transcript; proven
  by replaying all 22 captured transmissions on the host and fixed by feeding the
  remainder back, with a known-answer boot test for the failing shape.
- Boot halt on both bench boards: `group_store_load()` no longer runs inside
  `node_init()` (that frame holds the 12 KiB `Node` temporary), and the group-store
  buffer is sized to its used prefix (324 B, word-aligned, direct read/write path)
  instead of a 4 KiB static that shrank the main stack to 30,688 bytes.
- c2 never completing Noise XX with the phone ("reachable on mesh" but unverified): a
  *relayed* announce (c1's, riding the phone's link) no longer condemns the link it
  arrived on — duplicate-link detection now requires the announce sender to be the link's
  own authenticated session peer.
- An incoming message in the open chat repainted the whole log band (~84 % of the panel);
  it now draws only the new bottom row when the log does not scroll.
- A message sent from the touchscreen was displayed twice in the sender's log (double
  local echo: `ui_send` pushed to `UI_LOG` and the `console_*` send path echoed again).
- The scrollback arc (PR [#118](https://github.com/MadOrkestra/bydchat/issues/118), [#117](https://github.com/MadOrkestra/bydchat/issues/117)/[#119](https://github.com/MadOrkestra/bydchat/issues/119)/[#123](https://github.com/MadOrkestra/bydchat/issues/123)): drag OOM fixed by window-only drawing, a
  rank underflow guard, the scroll window re-anchored to its bottom, and the page badge
  math corrected so no page is skipped and the scroll stops exactly at the oldest
  message.
- Audit fixes that need no hardware (commit 5a19045): `UI_LOG` is read in insertion order
  (messages no longer scramble after the 12-line ring wraps), peer expiry uses the same
  wall clock as the rest of the node, `SEEN_DM` is cleared when a stale session is
  dropped, and the flash group-store validates the stored `name_len` before slicing (a
  torn sector can no longer panic boot).

### Known issues carried into this release

- Keys at rest are plaintext flash (no ESP32 flash encryption yet — [#24](https://github.com/MadOrkestra/bydchat/issues/24)'s
  deployment-day half); the outbox is RAM-only, so rebooting the *sender* drops parked
  DMs; long soaks can exhaust the esp-radio 1.0.0-rc.0 BLE heap (a resource leak outside
  this repo) until reflash. All accepted caveats with their tracking issues:
  [`docs/KNOWN-LIMITATIONS.md`](docs/KNOWN-LIMITATIONS.md).

## [0.1.0] - 2026-12-13

First working node release: `p5` links to the stock bitchat app and to a second board,
completes Noise XX, exchanges encrypted DMs with delivered receipts, relays announces and
public digests, group chats (0x25) board-to-board, and the P7 touch UI on the CYD2USB boards.
Hardware-verified on `ec:64:c9:90:f9:28` (c1) and `c0:cd:d6:85:75:9c` (c2).

[Unreleased]: https://github.com/MadOrkestra/bydchat/compare/v0.4.0...HEAD
[0.4.0]: https://github.com/MadOrkestra/bydchat/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/MadOrkestra/bydchat/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/MadOrkestra/bitchat-cyd/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/MadOrkestra/bitchat-cyd/releases/tag/v0.1.0
