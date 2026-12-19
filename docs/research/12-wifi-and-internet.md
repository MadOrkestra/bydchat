# WiFi and bitchat over the internet: what the radio next door could do

**Written 2026-12-16; addendum 2026-12-19 (§7).** Status: **tabled by owner decision
2026-12-19** — no phase is committed, no dependency is added. This document answers the
question the mesh's biggest limitation raises: the BLE mesh ends at radio range (~10–30 m),
and the board has a **WiFi radio sitting idle next to the BLE one** (`espflash board-info`:
`Features: WiFi, BT`). What would it take to carry bitchat traffic over the internet, the
way the stock app does?

Companion documents: `03-bitchat-protocol.md` (the wire formats, including the internet
ones upstream already defines), `09-threat-model.md` (what a new transport does to the
threat surface), `08-classic-esp32-retarget.md` (the DRAM budget everything dies against).

---

## 1. What upstream already does

The stock bitchat app is **dual-transport** [S1][S2]:

- **Local**: the BLE mesh we port (announces, Noise XX, flood + directed relay).
- **Internet**: **Nostr relays** as mailboxes. Mutual favourites automatically switch to
  Nostr when one side leaves the mesh; envelopes are **NIP-17 private direct messages**
  (gift-wrapped per NIP-59, encrypted per NIP-44 v2), interoperable with stock Nostr
  clients (Damus, Primal, Amethyst); on reconnect, clients re-subscribe with a
  **24-hour lookback**, which is upstream's store-and-forward for the both-offline case
  [S1][S2]. Tor is on by default in 2.x [S3 §"local over BLE, internet over Nostr"].
- **Couriers** complement the mailboxes: `courierEnvelope` (frame `0x04`, one-way Noise
  `X` with the `"bitchat-courier-v1"` prologue — `03` §"Seals") spray-and-wait through
  up to 3 couriers, 16 KiB / 24 h per peer [S3 §6].
- **The wire has the internet frames already**: `0x28 nostrCarrier`, `0x22` Nostr route
  exchange, `0x04` courierEnvelope, `0x24` prekeyBundle (`03` §4 table; `0x04` and
  `0x21`/`0x23` codecs are implemented in `crates/bitchat-proto` since 2026-12-13).

So "bitchat via internet" is not one design decision but a stack of them: **link
(WiFi) → socket (TCP/TLS or WS) → mailbox protocol (Nostr vs courier) → the crypto the
mailbox demands**.

## 2. What the chip can do (and what it costs)

**The link exists.** esp-radio 1.0.0-rc.0 (our pinned radio crate) carries a WiFi
station/AP implementation with the `embassy-net` integration and a **`coex` feature for
WiFi+BLE coexistence** — verified present in its feature graph when `02` was written
[S5]. The classic ESP32 runs WiFi and BLE off **one radio**: ESP-IDF's coexistence
framework time-slices the RF between WiFi, BT classic and BLE, with per-period slices
and priorities [S4]. esp-rs exposes BLE (HCI) and WiFi but **not classic BT** — our BLE
mesh is exactly the exposed half [S6].

**The cost is DRAM, and DRAM is the thing this board does not have.** The current `p5`…`bydchat`
build runs the BLE controller, the node and the UI out of a **24,576-byte heap**, measured
17.4 KB used at idle (status line, `logs/monitor-159b-c2.log`). Community figures for a
no_std WiFi station — **UNVERIFIED against our build, they are ranges from other boards
and stacks** [S7][S8]:

| component | heap | note |
|---|---|---|
| esp-radio WiFi stack + buffers | ~8–32 KB | grows with throughput/sockets |
| embassy-net TCP socket | ~1.5–4 KB each | defaults ~1.5 KB |
| TLS client session | ~8–16 KB+ | cipher suite and cert size dependent |
| BT coexistence tables | small | but adds scheduling overhead on the shared radio |

A WiFi+TLS client on this part is therefore **a rebuild of the DRAM budget, not an
addition**: BLE's controller blob, the node's statics and the WiFi buffers cannot all
fit the ~320 KB DRAM at current allocations without trade-offs. The honest options, in
the order they should be tried:

1. **Coexist with a smaller WiFi footprint** — one TCP socket, no TLS on the first
   spike, the smallest RX/TX buffers esp-radio allows. Prove the `coex` feature keeps
   the BLE mesh alive (it is the feature's whole job; **UNVERIFIED on esp-radio
   1.0.0-rc.0 + classic ESP32 — nothing in our bench has ever run it**).
2. **Alternate roles, not concurrency** — WiFi on a duty cycle (join, sync, sleep the
   radio, back to BLE), or WiFi only when plugged into power. The board is a pocket
   terminal; "syncs when docked" is a defensible product shape.
3. **A WiFi-first build** — a separate bin that speaks the internet transports and no
   BLE, for a board used at home. Cheapest to build, least interesting as a product.

**One free win regardless of transport**: WiFi enables **SNTP**, which retires the
board's ugliest piece of plumbing — the clock adopted from whatever peer happens to
stamp a frame first (`bydchat`'s `clock: adopted the peer's time`), the ±120 s freshness
window rejections before any peer is heard, and the whole `clock=unsynced` class. That
alone justifies a WiFi spike.

## 3. Transport options, ranked for this board

### Option A — Nostr, the full upstream route (heaviest)

What it needs: a WebSocket client to a relay, **NIP-44 v2 encryption** and **NIP-59
gift wrap**, and **secp256k1 + BIP340 Schnorr** (Nostr identities are secp256k1
keys) — none of which exist in the tree; `bitchat-noise` is X25519/Ed25519
(curve25519) only. `k256` builds `no_std` but is a real flash+RAM addition; NIP-44's
ChaCha20-Poly1305... **UNVERIFIED**: NIP-44 v2 is actually ChaCha20-based (it shares
the primitives we already ship), but the schnorr key path is unavoidable for Nostr
identity. RAM for TLS on top of that (§2) makes this the option that forces the DRAM
rebuild hardest. What it buys: full interop with the stock app's internet path
(mutual favourites keep chatting when the phone leaves the mesh), and upstream
compatibility for free.

### Option B — courier envelopes over a simple TCP transport (middle)

`courierEnvelope` (`0x04`) is already implemented in `bitchat-proto`; it is **one-way
Noise `X`** — a mode `bitchat-noise` does not implement yet (only XX) but with no new
crypto dependency (same curve, same ciphers). A courier is just a store-and-forward
mailbox; it does not have to be a Nostr relay — any TCP endpoint that stores blobs
works, including a self-hosted one. MQTT (a ~few-KB `no_std` client) over plain TCP is
the lightest socket story; TLS can wait or run only on a WiFi-docked build. What it
buys: DM reachability beyond radio range **between our own boards** with the least new
crypto, at the price of no interop with the phone (the phone speaks Nostr, not our
courier) — **UNVERIFIED** whether upstream's courier server protocol is public enough
to reuse; check `03` §"Seals" citations before building.

### Option C — WiFi for the clock only (smallest, first anyway)

Join WiFi, run SNTP, persist the offset (the NVS `Key::Clock` path already exists),
leave. No bitchat traffic over IP at all. This is the spike that proves the `coex`
feature and measures the real DRAM cost, and it fixes a daily annoyance (clock) with
zero protocol work. It is the recommended first phase whatever comes after.

## 4. Rules this feature inherits (non-negotiable)

- **Public traffic carries digests, never content** (`AGENTS.md` §4). An internet
  transport is a *public* channel by every definition that matters — our emissions rule
  applies with added force when the frames leave the room. Group/public content over
  the internet stays hash-verified; only DM-class (Noise-encrypted) traffic may carry
  plaintext, exactly as upstream structures it.
- **Keys at rest are plaintext flash** (#24, open). A board that also holds Nostr
  identity keys (secp256k1) adds secrets to the same unencrypted flash — #24's
  deployment-day scope grows with this feature.
- **Threat model** (`research/09`): a WiFi station broadcasts its presence to a new
  network; relay operators see connection metadata (Nostr's Tor-on-default in upstream
  2.x exists for a reason [S3]); the `ALLOW_DEV_IDENTITY` gate must refuse an internet
  transport on a dev-seed identity even harder than the mesh does.
- **The wire is not frozen** (`README` §"Interoperability"): `0x28`/`0x22` are the
  frames most likely to move upstream; the conformance gate needs vectors for anything
  implemented.

## 5. Proposed phasing (for an owner decision, not committed)

| phase | content | gate |
|---|---|---|
| P9a | WiFi station + SNTP + persist; `coex` proven with the BLE mesh live; DRAM measured | both boards keep `links=2, sessions=2` with WiFi up |
| P9b | one-way Noise `X` + courierEnvelope over TCP/MQTT to a self-hosted courier | a DM delivered through the courier while the peer is off-mesh |
| P9c | Nostr: secp256k1 identity, NIP-44/59, WebSocket + TLS | a DM delivered to the stock app over Nostr |

P9a is small and pays for itself (clock); P9b is the interesting middle; P9c is the
interop endgame and the DRAM reckoning. Nothing here starts before the current
`0.3.x` bench items close.

## 6. Sources

- [S1] permissionlesstech/bitchat README — dual transport, mutual favourites switch to
  Nostr, NIP-17 interop, 24 h lookback. https://github.com/permissionlesstech/bitchat (read 2026-12-16)
- [S2] bitchat WHITEPAPER.md — transport architecture, mailboxes, couriers.
  https://github.com/permissionlesstech/bitchat/blob/main/WHITEPAPER.md (read 2026-12-16)
- [S3] `docs/research/03-bitchat-protocol.md` — `0x28`/`0x22`/`0x04`/`0x24` frames, courier
  spray-and-wait numbers, Noise `X` prologues (pinned upstream commit `669d5ea1`).
- [S4] ESP-IDF RF Coexistence guide — single-radio time slicing, `CONFIG_SW_COEXIST_ENABLE`.
  https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-guides/coexist.html (read 2026-12-16)
- [S5] `docs/research/02-rust-on-esp32s3.md` §stack table — esp-radio `coex` feature
  (verified in the crate's feature graph, 2026-12-12).
- [S6] esp-rs/esp-hal issue #6750 (Bluetooth feature completeness) — esp-radio exposes
  BLE HCI only, no classic BT. https://github.com/esp-rs/esp-hal/issues/6750 (read 2026-12-16)
- [S7] Community heap figures for no_std WiFi/TLS on ESP32 (Derek Molloy's embassy-net
  writeup; esp-hal issue #6698 on WiFi throughput/defaults).
  https://derekmolloy.ie/an-async-wifi-web-server-on-the-esp32-c3-with-embassy-and-no_std-rust-9/
  https://github.com/esp-rs/esp-hal/issues/6698 — **UNVERIFIED for this board**; §2 says how to measure.
- [S8] esp-hal-mbedtls — an esp-hal TLS integration option.
  https://github.com/iobewi/esp-hal-mbedtls (read 2026-12-16)

---

## 7. Addendum 2026-12-19 — owner decision: tabled, and the option-A reality check

**Decision.** On 2026-12-19 the owner **tabled both WiFi features**: internet chatting
(this document's subject, issue #163) and OTA firmware updates (issue #171, feasibility
recorded in `13-ota-firmware-updates.md`). No P9 phase is committed; the P9a–P9c sketch in
§5 is a parked proposal, not a plan. Resuming either feature is a fresh owner decision.

**Option A (Nostr) reality check, from the same session.** Asked whether full Nostr is at
all realistic on this board, the memory math says no for the concurrent shape:

- The BLE build idles at **17.4 KB of a 24,576-byte heap — ~7 KB free** (§2, measured).
- Option A adds WiFi stack + buffers (~8–32 KB, community ranges), TCP sockets (~1.5–4 KB
  each), a **TLS session at ~23–30 KB** (ecosystem field reports, esp-rs/mbedtls-rs
  discussion #82 — worse than §2's 8–16 KB estimate; **UNVERIFIED on our stack**), plus
  secp256k1/BIP340 and a WebSocket client, none of which exist in the tree.
- Conclusion: BLE mesh + Nostr + TLS concurrently on the classic ESP32 does not close.
  The realistic shapes are a **WiFi-first separate binary** (no BLE — a different product),
  **duty-cycled roles** (WiFi only when docked/powered), or **different hardware** — this
  project's original ESP32-S3 target (`08`) has 512 KB SRAM where the classic part has
  ~320 KB DRAM shared with everything else.
- Option A is therefore not plannable as a phase on this board; at most it is a
  "measure first" item that a P9a-style spike would settle with our own numbers instead of
  community ranges.
