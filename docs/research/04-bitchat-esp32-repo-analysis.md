# 04 — Source analysis: `hackerhouse-opensource/bitchat-esp32`

Analysis performed 2026-12-12 against commit `db989cd` ("License change", the only
commit in a shallow clone — history appears squashed) of
<https://github.com/hackerhouse-opensource/bitchat-esp32>.
Findings below come from reading the tree directly; each claim points at a file and
line (`src/main.c:1234` style) so it can be re-checked after an upstream force-push.

> **Status 2026-12-13.** The analysis stands and the repository it describes has not
> been re-read since; what changed is what *this* project does with it. The port now
> takes its wire format from upstream `permissionlesstech/bitchat` and implements it in
> `crates/bitchat-proto`, gated on upstream's own vector file (`03` §7). This document is
> therefore reference material for two things only: Zephyr/ESP32 BLE plumbing (§3) and
> product features (§7). Two of its rows are corrected below (§4.3 compression, §5
> Ed25519), and §7's "no conformance test" criticism now applies to nobody: the vector
> gate exists and runs on every change (`AGENTS.md` §4).

---

## 1. Repository metadata

| Field | Value | Source |
|---|---|---|
| Repo | `hackerhouse-opensource/bitchat-esp32` | GitHub API |
| Description | "An implementation of Bitchat ... on ESP32-C6 devices" | GitHub API |
| License | BSD-3-Clause | `LICENSE` |
| Created | 2026-01-22 | GitHub API |
| Last push | 2026-02-02 | GitHub API |
| Stars / forks | 25 / 4 | GitHub API, 2026-12-12 |
| Language | C (Zephyr RTOS application) | GitHub API, `CMakeLists.txt` |
| Branch | `main` | GitHub API |
| Target board | Seeed Studio XIAO **ESP32-C6** (8 MB flash, reported chip rev v0.2) | `README.md`, boot log in `README.md` |
| Toolchain | Zephyr SDK + ESP-IDF toolchain + Python 3, `west`-managed workspace | `README.md`, `west.yml` |

Two things about scope, because they change the whole plan:

1. **This is not an ESP32-S3 port.** The firmware is written and tested for the
   ESP32-C6 (`project(bitchat_esp32c6)` in `CMakeLists.txt`, Kconfig menu
   "BitChat ESP32-C6 Application"). Nothing in tree mentions S3, PSRAM, SPI
   displays or touch. Treat it as a **protocol/BLE reference**, not as code you can
   retarget by editing a board file.
2. **It is not a Rust project and not an ESP-IDF project.** It is a small Zephyr
   application using Zephyr's own Bluetooth host (`CONFIG_BT=y`, with the ESP32
   HCI driver) and PSA Crypto (mbedTLS) — `prj.conf:10-60`.

## 2. What the firmware actually does

Terminal-only application over the UART console: no display, no input other than
the Zephyr shell. It implements a *monitor-plus-chat* node:

- BLE **central + peripheral** simultaneously, up to 4 connections
  (`CONFIG_BT_MAX_CONN=4`, `prj.conf:19`).
- Passive **monitor ("stealth") mode enabled by default** — advertising off, scan
  on, so it hears other bitchat nodes without being visible (`src/main.c:78`,
  `src/main.c:4098-4106`).
- Optional **full peer mode**: advertises the bitchat service UUID, performs a
  Noise XX handshake, sends/receives encrypted messages (`src/main.c:3770-3860`).
- **Controlled flood relay**: relays `PKT_MESSAGE` packets to other connections
  with TTL−1 (`src/main.c:1965-1992`).
- **Cover traffic** thread emitting random 100-byte dummy packets every
  ~15–25 s when privacy mode is on (`src/main.c:3042-3066`).
- **Geohash** encode/derive/cache for channel identity, plus a Nostr-style
  channel hash (`src/main.c:239-379`).
- Identity announcements, private messages, nickname/key management, a packet
  dissector, and message queueing — all driven through shell commands
  (`src/main.c:3070-4060`).

### File map

| File | Lines | Role |
|---|---|---|
| `src/main.c` | 4270 | Everything: BLE stack glue, GATT service, scan/connect policy, packet codec, TLV codec, Noise session orchestration, geohash, shell commands |
| `src/bitchat_crypto.c` | 765 | X25519 keygen/ECDH, SHA-256, HKDF via HMAC, ChaCha20-Poly1305 AEAD, Noise XX messages 1–3, transport encrypt/decrypt — all on PSA Crypto |
| `src/bitchat_protocol.h` | 206 | Constants, packet/fragment structs, Noise state machine enums, prototypes |
| `prj.conf` | 98 | Kconfig: BLE roles, L2CAP/ACL buffer sizing, PSA algorithms, shell, heap |
| `west.yml` | 16 | Zephyr manifest (tracks `zephyr` **`main`**, not a pinned tag) |
| `build.ps1` / `setup_env.ps1` / `build.bat` | ~17k | Windows-only host build/flash helpers (Zephyr SDK 7z download, esptool) |

`west.yml` tracking Zephyr `main` is a reproducibility hazard: the 2026-02-02 tree
will not necessarily build against today's Zephyr.

## 3. BLE transport layer

### 3.1 GATT service

```c
#define BT_UUID_BITCHAT_SERVICE_VAL BT_UUID_128_ENCODE(0xF47B5E2D, 0x4A9E, 0x4C5A, 0x9B3F, 0x8E1D2C3A4B5C)
#define BT_UUID_BITCHAT_MESSAGE_VAL BT_UUID_128_ENCODE(0xA1B2C3D4, 0xE5F6, 0x4A5B, 0x8C9D, 0x0E1F2A3B4C5D)
```

Correction to the in-tree comment "official testnet UUIDs" (`src/main.c:59`): upstream uses
`…-8E1D2C3A4B5A` for **testnet/DEBUG** builds and `…-8E1D2C3A4B5C` for **mainnet**
(`bitchat/Services/BLE/BLEService.swift:18,20` at commit `669d5ea1`). This firmware hard-codes
the **mainnet** UUID, so it advertises on the production channel, not the test channel.

- Service `F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C`, single characteristic
  `A1B2C3D4-E5F6-4A5B-8C9D-0E1F2A3B4C5D` with `WRITE | WRITE_WITHOUT_RESPONSE |
  NOTIFY` and a CCC descriptor — `src/main.c:60-61`, `src/main.c:1280-1287`.
- Advertising payload is *only* flags + the 128-bit service UUID
  (`src/main.c:71-74`). No nickname, no TLV in the advertisement — the nickname
  arrives later inside the identity announcement.
- Discovery is by **scanning for the 128-bit UUID in adv data**, then connecting
  and discovering the characteristic by UUID, then writing the CCC to enable
  notifications (`scan_cb` `src/main.c:2634-2701`; `discover_func`
  `src/main.c:2558-2606`; `subscribed_func` `src/main.c:2501`).
- MTU: explicit exchange up to 508, because a full TLV handshake (nickname + 80-byte
  Noise message) must fit one ATT write (`mtu_exchange_cb` `src/main.c:2852`;
  buffer sizing rationale in `prj.conf:33-40`).

### 3.2 Connection policy (worth copying, with fixes)

- Scan is active, fast interval/window, and **never stopped** — the ESP32-C6 needs
  `CONFIG_BT_SCAN_AND_INITIATE_IN_PARALLEL=y` or `bt_le_scan_stop()` crashes
  (`prj.conf:21-23`, `src/main.c:2705-2720`).
- Peers below **RSSI −70 dBm are ignored**, as are non-connectable adv types
  (`src/main.c:2626-2628`).
- **Connection-race tiebreak**: only the device with the *numerically lower* BLE
  address initiates; the higher one waits to be connected to
  (`src/main.c:2720-2743`; disabled in stealth mode).
- 5 s rate limit between connect attempts, one in-flight attempt, and the actual
  `bt_conn_le_create()` is deferred to a work item with a 40 ms delay
  (`src/main.c:2745-2794`, `connect_work_handler` `src/main.c:2801-2850`), with one
  retry on `-EBUSY`. Every one of those is an ESP32-specific controller workaround.

## 4. Wire format as implemented

### 4.1 Packet layout used

```
offset  size  field
0       1     version (=1)
1       1     type
2       1     ttl (clamped to 7)
3       8     timestamp, big-endian (!!! see 4.3)
11      1     flags
12      2     payload length, big-endian
14      8     sender_id
22      8     recipient_id (only if flag HAS_RECIPIENT 0x01)
..      n     payload
..      pad   PKCS#7-style padding to 256/512/1024/2048
```

Serialiser: `bitchat_serialize_packet` `src/main.c:501-545`; padding
`src/main.c:599-623`; header struct `src/bitchat_protocol.h:63-68`.

Flags defined (`src/bitchat_protocol.h:52-56`): `HAS_RECIPIENT 0x01`,
`HAS_SIGNATURE 0x02`, `IS_COMPRESSED 0x04`, `IS_RELAY 0x08`, `IS_PRIVATE 0x10` —
but only `HAS_RECIPIENT` is ever acted on. **No signature is ever produced or
verified**, and compression is never used.

### 4.2 Packet types declared vs upstream

The header's type table (`src/bitchat_protocol.h:33-45`) is:

| ESP32 value | ESP32 meaning | Upstream `MessageType` (v1.1 … v2.2.1) |
|---|---|---|
| `0x01` | `PKT_MESSAGE` | `announce` |
| `0x02` | `PKT_DELIVERY_ACK` | `message` |
| `0x03` | `PKT_READ_RECEIPT` | `leave` |
| `0x10` | `PKT_NOISE_HANDSHAKE` | `noiseHandshake` ✔ |
| `0x11` | `PKT_NOISE_ENCRYPTED` | `noiseEncrypted` ✔ |
| `0x20` | `PKT_FRAGMENT` | `fragment` ✔ |

Upstream enumeration verified at tag `v1.1` and at `main`/`v2.2.1`:
`announce 0x01, message 0x02, leave 0x03, courierEnvelope 0x04, noiseHandshake 0x10,
noiseEncrypted 0x11, fragment 0x20, requestSync 0x21, fileTransfer 0x22,
boardPost 0x23, prekeyBundle 0x24, groupMessage 0x25, ping 0x26, pong 0x27,
nostrCarrier 0x28, voiceFrame 0x29, announceV2 0x2C`
(`localPackages/BitFoundation/Sources/BitFoundation/MessageType.swift`).
The original July-2025 protocol had yet another table (`handshake 0x01, message 0x02,
ack 0x03, relay 0x04, announce 0x05, keyExchange 0x06, leave 0x07,
privateMessage 0x08`, commit `20ebaa109c`).

So `0x01 = message` matches **no published upstream version** — it is this author's
own dialect. Consequence: a stock bitchat app receiving a `0x01` frame parses it as
an *announce*; the firmware receiving a stock app's `0x02` public chat parses it as
an *ack* (visible in the README log as `[ACK] type=2 ... hacker fantastic says
hello`). The identity announcement *payload* is, however, laid out exactly like the
modern announce TLV sequence (nickname `0x01`, noise public key `0x02` 32 bytes,
signing public key `0x03` 32 bytes — `src/main.c:2405-2424`), which is why partial
interop happens at all. See §7.

### 4.3 Other deviations from the spec

| Item | ESP32 repo | Upstream (v2.2.1) | Impact |
|---|---|---|---|
| `timestamp` | `k_uptime_get()`, i.e. ms **since boot** (`src/main.c:583`) | UNIX ms | Peer history ordering/freshness checks break; the spec's 6 h acceptance window and dedupe keys are time-based |
| `sender_id` | `sys_rand32_get()` — random per packet, 4 bytes of entropy in 8 bytes (`src/main.c:575`) | first 8 bytes of SHA-256(Noise static key) | Peers cannot track a node; dedupe and replies by peer ID fail |
| Padding targets | always `{256, 512, 1024, 2048}` for **every** packet type (`src/main.c:599-618`) | 256-byte stride `{256,512,…,2048}`, **only** `noiseHandshake`/`noiseEncrypted` padded | Extra bytes on public messages; a stock peer may reject an over-long non-Noise frame (upstream caps non-Noise payloads) |
| Signature | absent | Ed25519, over a padded preimage that excludes TTL | Peers that verify signatures will drop unsigned public messages |
| Fragment format | `{u16 total_size, u8 count, u8 index, u32 message_id}` inside payload `0x20` (`src/bitchat_protocol.h:76-81`) | fragment ID + index/total header, ~469-byte chunks | Not interoperable; reassembly in repo is `__attribute__((unused))` **and buggy** (fixed 500-byte offset assumption, `src/main.c:867-876`) |
| Compression | none | DEFLATE/zlib only — the README says "LZ4", but `grep -ri lz4` matches only `README.md` in the Swift tree (`03` §4) | none |

### 4.4 TLV payload encoding

Single-byte type, single-byte length, value (`parse_tlv_payload`
`src/main.c:1322-1422`). Types as used here (`src/bitchat_protocol.h:58-68`):
`0x01 nickname, 0x02 noise init/static key, 0x03 noise resp/signing key,
0x04 noise finish, 0x05 text, 0x06 encrypted, 0x07 channel, 0x08 geohash,
0x09 nostr pubkey`.

The code dual-purposes `0x02`/`0x03` by length: 32 bytes ⇒ static public key
(identity announcement), other lengths ⇒ handshake message
(`src/main.c:1389-1412`). This mirrors the pre-2.x wire reality only loosely;
upstream's current announce TLV set is
`nickname 0x01, noisePublicKey 0x02, signingPublicKey 0x03, directNeighbors 0x04,
capabilities 0x05, bridgeGeohash 0x06`
(`bitchat/Protocols/Packets.swift:34-39`).

Hardening that is present: iteration cap of 50 TLVs, length validation, printable-ASCII
checks on nickname/channel (`src/main.c:1330-1360`).

## 5. Crypto

`src/bitchat_crypto.c` implements Noise `XX_25519_ChaChaPoly_SHA256` **on top of PSA
Crypto** (`psa_crypto_init()` in `main`):

- X25519 keypair generation and ECDH via `psa_raw_key_agreement(PSA_ALG_ECDH, …)` with
  `PSA_ECC_FAMILY_MONTGOMERY` keys (`src/bitchat_crypto.c:24-100`).
- Noise HKDF implemented as two HMAC-SHA-256 iterations over a chaining key
  (`noise_hkdf`, `src/bitchat_crypto.c:120-172`).
- AEAD = `PSA_ALG_CHACHA20_POLY1305` with 12-byte nonce built from a 64-bit counter
  (`src/bitchat_crypto.c:203-300`).
- Handshake messages 1–3 plus a non-standard
  `noise_complete_ephemeral_handshake()` compatibility path for an Android peer that
  sends a 32-byte "RESP" (`src/bitchat_protocol.h:186-188`, dispatch in
  `handshake_process_work_handler` `src/main.c:2080-2316`).
- Keys are **ephemeral per boot**, not persisted: "Generate ephemeral keypairs on
  boot (not persisted)" (`src/main.c:4188-4197`).
- The Ed25519 signing key pair is generated with the *same X25519 routine* and then
  duplicated from the Noise key — i.e. **not an Ed25519 key** and never used to sign
  anything (`src/bitchat_crypto.c:748`, `src/main.c:2417-2421` TODO comment).

Implication for a Rust port: the Noise part is the interesting, reusable design
(and PSA/mbedTLS is a legitimate choice), but upstream v2.x requires real Ed25519
signatures and prekey bundles, so a spec-compliant implementation must add
`ed25519-dalek` (or mbedTLS' EdDSA) and the signing preimage rules.

Where this port got to (2026-12-13, read from the manifests and sources): the Noise part is done
**without** PSA and without an allocator — `crates/bitchat-noise` is
`XX_25519_ChaChaPoly_SHA256` on `x25519-dalek` / `chacha20poly1305` / `sha2`, reproducing upstream's
transcripts byte for byte. The signing part is **half done**: `crates/bitchat-proto/src/signing.rs`
builds the exact preimage upstream signs (including the legacy wire-padded form a verifier must also
accept) — and `bitchat-proto::ed25519` now signs and verifies with `ed25519-dalek 3.0`, though nothing calls it yet; `crates/bitchat-mesh`
notes it in `build_announce` and frames leave with `flags = 0`. Prekey bundles are not started. That is
the largest remaining correctness gap in the port, and it is a code gap, not a decision anyone
recorded: nothing in `docs/STATUS.md` §4 lists it.

## 6. Concurrency model

FreeRTOS tasks under Zephyr, all in one file:

- `main` sets everything up then idles (`src/main.c:4151-4268`).
- Dedicated BLE work queue, 4 KB stack, priority 5 (`src/main.c:23-27`), used so that
  nothing heavy runs in the Bluetooth RX callback context; handshake replies,
  identity broadcasts, message sends and packet processing are all deferred there.
- System work queue for the debug dissector.
- `cover_traffic_thread` as its own 4 KB thread (`src/main.c:3066`).
- Shell thread from Zephyr.
- A UART mutex serialises printk (`src/main.c:30`).

Single-buffer design: exactly one `packet_work_item` and one `handshake_work_item`,
so a second packet arriving while processing the first is dropped by the
`k_work_busy_get()` guard (`src/main.c:1994-2005`, `src/main.c:700-720`).

## 7. Assessment: what to keep, what to fix

Keep / learn from:

1. **Zephyr BLE plumbing recipe** for ESP32: scan+initiate in parallel, ACL/L2CAP
   buffer sizing to reach 508-byte MTU, adv UUID matching, CCC subscribe, explicit
   MTU exchange, connection-race tiebreak, deferred connect work item.
2. **PSA Crypto mapping** of Noise primitives (HKDF via HMAC, AEAD nonce layout) — a
   useful cross-check if you implement Noise in Rust with `snow` or by hand.
3. **Use upstream's golden wire vectors as the conformance corpus**, not this repo's
   behaviour: `docs/wire-format-test-vectors.json` and
   `localPackages/BitFoundation/Tests/BitFoundationTests/WireFormatVectorTests.swift`
   in `permissionlesstech/bitchat`.
4. **Product features** worth reproducing on a touchscreen: stealth/monitor mode,
   cover traffic, peer list with fingerprints, dissector view, channel switching.

Must fix or replace for our project:

| Problem | Evidence | Consequence |
|---|---|---|
| Packet type table matches no upstream version | §4.2 | Cannot claim bitchat interoperability; needs a real conformance test against v2.2.1 wire vectors |
| `sender_id` random per packet | `src/main.c:575` | Identity, replies, dedupe, blocking all broken |
| `timestamp` = uptime | `src/main.c:583` | Peers drop frames as stale/future |
| No Ed25519 signature | `src/main.c:2417-2421` | Stock peers may reject; no authenticity |
| Fragmentation incompatible + sender path leaks | `src/main.c:748-825` | Any >MTU payload silently breaks cross-implementation |
| `payload_len` from header is trusted when parsing TLVs; `recipient_id` skip is unchecked | `src/main.c:1760-1778`, `src/main.c:1322` | Attacker-controlled lengths can read past the 2048-byte buffer — must validate before parse |
| Relay re-pads and re-sends the *whole* packet including padding | `src/main.c:1965-1990` | Wastes airtime; TTL decrement inside padding-covered bytes is fine but sizes differ from origin |
| Ephemeral identity, no persistence | `src/main.c:4188` | No stable peer identity, no favourites, no offline mail |
| Zephyr `main` in `west.yml`, Windows-only build scripts | `west.yml:8` | Unbuildable today on Linux without pinning |
| No tests, no CI, no protocol conformance vectors | tree | Everything is validated by "it printed a message once" |

Blunt summary: the repo is a **credible protocol reconnaissance artifact and a
useful Zephyr-on-ESP32 BLE recipe**, but it is not a base to fork for a v2.x-compatible
product. Our port should take its GATT UUIDs, transport behaviour and feature ideas,
and take its **wire format** instead from upstream `permissionlesstech/bitchat`
(`MessageType.swift`, `Packets.swift`, `BinaryProtocol.swift`, `MessagePadding.swift`).

## 8. Prior art in Rust (same problem, different platform)

`ShilohEye/bitchat-terminal` (Rust, ~518★) reimplements worker-side bitchat for
Linux/macOS using `btleplug` for BLE and `x25519-dalek`/`ed25519-dalek`/`aes-gcm`
for crypto, with `lz4_flex` compression — `Cargo.toml` at
<https://github.com/ShilohEye/bitchat-terminal>. It confirms the service UUID
`f47b5e2d-…` and characteristic `a1b2c3d4-…` and the 2048-byte padding ladder, and
its own README warns of security flaws ("Private messages and channels are pending
external audit"). It does **not** implement the Noise XX state machine (no `snow`,
no `chacha20poly1305` dependency), so it is a codec/transport reference only, not a
correctness reference.

A second Rust client, `vaibhav-mattoo/bitchat-tui` (~381★), exists; both are
host-BLE projects: neither solves the embedded-Rust BLE problem we face. See
`02-rust-on-esp32s3.md` — written for an S3 target, and its stack reasoning is what the port
followed; the chip deltas are in `08-classic-esp32-retarget.md`.

## 9. Sources

- Repo: <https://github.com/hackerhouse-opensource/bitchat-esp32> (commit `db989cd`; files cited inline)
- GitHub REST metadata for the repo (created/pushed/stars/license) — `api.github.com/repos/hackerhouse-opensource/bitchat-esp32`, fetched 2026-12-12
- Upstream protocol source of truth: <https://github.com/permissionlesstech/bitchat> — `localPackages/BitFoundation/Sources/BitFoundation/{MessageType,BitchatPacket,MessagePadding,TLVCoding}.swift`, `bitchat/Protocols/{BitchatProtocol,Packets}.swift`, tag `v1.1` and commit `20ebaa109c` for older type tables
- Upstream whitepaper v2.2.1 (December 2026): <https://github.com/permissionlesstech/bitchat/blob/main/WHITEPAPER.md>
- Rust prior art: <https://github.com/ShilohEye/bitchat-terminal>, <https://github.com/vaibhav-mattoo/bitchat-tui>
- This repository, read 2026-12-13, for every statement about what the port has done: `crates/bitchat-proto/src/signing.rs`, `crates/bitchat-mesh/src/node.rs` (`build_announce`), `crates/bitchat-noise/{Cargo.toml,README.md}`, `crates/bitchat-proto/tests/conformance.rs`, `docs/STATUS.md` §2/§4. Upstream's `MessageType.swift` and `Packets.swift` were **not** re-read on 2026-12-13; the protocol claims are the 2026-12-12 reading and are cross-checked against `03` rather than re-fetched.
