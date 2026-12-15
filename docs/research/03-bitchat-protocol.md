# bitchat: protocol and ecosystem

Research note, 2026-12-12. Checked against the upstream tree at commit
`669d5ea1fa0ca559850b9450a91368a99fb406e9` (main, 2026-12-11) and tag `v2.2.1` (published
2026-12-10). Line references are blob anchors on that commit.

Audited **2026-12-13** against this repository's implementation: §3.1, §3.4, §3.5, §4, §6 and §7 now
also record what `crates/bitchat-proto` and `crates/bitchat-mesh` pinned down in bytes (sources
S63–S73), and where the port deviates on purpose that is said so. Upstream itself was **not** re-read
on 2026-12-13 — the Swift claims are still the 2026-12-12 reading — so a disagreement between a
sentence without an S63+ source and the current upstream tree would not show up here.

Two caveats shape everything below. First, the 2.x tree is not the protocol most write-ups describe:
message numbering, the Noise framing, the store-and-forward stack and the second transport (Nostr)
all changed between July 2025 and December 2026. Second, the repo ships a whitepaper, one real spec
document (source routing) and golden wire vectors, but no frozen, versioned wire specification.

---

## 1. What bitchat is

bitchat is a peer-to-peer messenger by Jack Dorsey ("jack"). First commit 2025-07-02 by
`jack <no@no.no>`; 1,452 commits on `main` [S1]. Canonical repository `permissionlesstech/bitchat`;
`jackjackbits/bitchat` now 301-redirects there [S2]. The same organisation publishes the official
Android client, `permissionlesstech/bitchat-android` [S3].

Repository as of 2026-12-12 (GitHub REST API): 37,329 stars, 5,911 forks, 199 open issues, created
2025-07-04, last push 2026-12-12, licence `Unlicense` (public domain, no warranty) [S4][S5]. Version
`2.2.1` is set in `Configs/Release.xcconfig` and matches release tag `v2.2.1`, 2026-12-10 [S6][S7].

The product claim is narrower than the feature list: no accounts, no phone numbers, no messaging
server; local traffic over a BLE mesh, internet traffic over Nostr relays, Tor on by default in 2.x
[S8]. Platforms:

| Platform | Implementation | Notes |
|---|---|---|
| iOS, macOS | Swift/SwiftUI universal app (App Store id6748219622) | This repo; CoreBluetooth |
| Android, Wear OS | Kotlin, `com.bitchat.droid`; 8,052 stars | states binary compatibility with iOS [S3] |
| ESP32 | third-party C/C++ (ESPChat, bitchat-esp32, bitchat-relay) | not official; §7 |
| Rust | `bitchat-protocol` crate 0.0.1 (2026-10-29), 13 downloads | framing/TLV/Noise only [S30] |

Documents that matter to implementers: `WHITEPAPER.md` ("Version 2.2.1, December 2026") [S9],
`docs/SOURCE_ROUTING.md` (v2 header spec) [S10], `docs/wire-format-test-vectors.json`
(`schemaVersion: 1`) [S11], `BRING_THE_NOISE.md` [S12]. The 2.2 tree also ships private groups,
push-to-talk, geohash boards, an ecash wallet, UWB ranging and a LoRa bridge — which explains the
packet-type sprawl in §3.

---

## 2. Transport and topology

### 2.1 BLE roles and GATT shape

Every node is simultaneously GATT central and peripheral, so links are symmetric.

- Service: `F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C` (mainnet); `DEBUG` builds use `…4B5A` ("testnet")
  — `bitchat/Services/BLE/BLEService.swift` [S13].
- One characteristic `A1B2C3D4-E5F6-4A5B-8C9D-0E1F2A3B4C5D`, properties
  `[.notify, .write, .writeWithoutResponse, .read]`, permissions readable+writeable [S14].
- Advertising carries **only** the service UUID, with no Local Name by design
  (`BLERadioController.advertisementData()`) [S15]. The same holds in v1.3.0, so "the nickname is in
  the advertisement" is wrong for iOS in every version I checked. Android differs (§8).
- Scanning filters on the service UUID; duplicate reports are allowed only while foregrounded, not
  in Low Power Mode, and not when the central-link budget is full [S15].
- Receive is a **stream** reassembler: buffer, parse the 14/16-byte header plus length, wait for the
  whole frame, resync by discarding leading padding bytes (`NotificationStreamAssembler.swift`) [S16].

### 2.2 Connection strategy

From `TransportConfig.swift` [S17] and `BLEConnectionScheduler.swift` [S18]:

| Knob | Value |
|---|---|
| Max central-role links | 6 |
| Connect rate limit | 1 attempt per 0.5 s, globally |
| Connect timeout | 8 s |
| Candidate queue | cap 100, evict lowest RSSI |
| RSSI gate | −90 dBm (dynamic) |
| Ignore after connect timeout / after link drop | 15 s / 3 s |
| Weak-link cooldown / redundant-link cooldown | 30 s / 30 s |
| Scan duty cycle | 5 s on / 10 s off (dense 3 s / 15 s) |
| Announce cadence | ~4 s isolated; 15–30 s ±jitter connected |

Peripheral-role subscribers are not explicitly capped. iOS does not expose connection-interval
control and the code calls `central.connect(peripheral, options: nil)` [S19]; the Android client never
calls `requestConnectionPriority` (grep over `app/src/main/java`). Any published "connection interval"
figure for bitchat is therefore unverified.

### 2.3 Mesh or flood?

A **controlled flood** with routing shortcuts, not a routed mesh. `RelayController.swift` [S20]:

- Origin TTL 7. Relays clamp: degree ≥ 6 → TTL ≤ 5; degree ≤ 2 → full depth; middle degrees → 6
  (announces/urgent board posts 7).
- Jitter: 10–40 ms at degree ≤ 2, 60–150 ms at 3–5, 80–180 ms at 6–9, 100–220 ms above; handshakes
  10–35 ms, directed encrypted 20–60 ms, fragments/voice 8–25 ms.
- Directed traffic (handshakes, DMs, courier envelopes) relays deterministically at TTL−1, never
  subset. Broadcasts go to a message-ID-seeded subset (~log₂ degree) excluding links and peers that
  already delivered, i.e. split horizon. Announces, fragments, sync and voice use full fanout.
- `REQUEST_SYNC` (0x21) is link-local and never relayed.

Since 2.x, version-2 packets may carry an explicit hop list, used only when a bidirectionally
confirmed path exists and all hops are v2-capable; delivery falls back to flooding on failure. Max 4
intermediate hops, 10 s confirmation window, 60 s flood-only suppression after a failure [S10][S17].

Out of range: link drops, rediscovery suppressed 3 s, reconnection when the peer re-advertises.
Packets already in flight are spooled at relays for 60 s (`noiseEncrypted`/`noiseHandshake` only,
512 entries / 2 MiB). Beyond that: per-peer outbox (100 messages, 24 h, 8 attempts), couriers with
spray-and-wait (initial 4 copies, cap 8, ≤ 3 couriers, 16 KiB / 24 h), gossip-synced public history
(6 h), Nostr mailboxes (24 h lookback) [S9 §6].

---

## 3. Packet format

### 3.1 Byte layout

`BinaryProtocol` [S21] defines v1 = 14-byte and v2 = 16-byte headers, all integers big-endian.

| Offset (v1/v2) | Size | Field |
|---|---|---|
| 0 | 1 | version (1 or 2; else rejected) |
| 1 | 1 | type |
| 2 | 1 | TTL |
| 3–10 | 8 | timestamp, ms since epoch, `UInt64` |
| 11 | 1 | flags |
| 12–13 / 12–15 | 2 / 4 | payload length, payload-only |
| 14 / 16 | 8 | sender ID (truncated/zero-padded to 8) |
| +8 | 8 | recipient ID, iff flag 0x01 |
| +8 | 1 + 8·n | source route: count byte + n hops, v2 only, flag 0x08 |
| … | `payloadLength` | payload (if compressed: 2/4-byte original size first) |
| … | 64 | Ed25519 signature, iff flag 0x02 |
| … | 0–255 | PKCS#7-style padding (Noise frames only) |

Minimum frame 22 bytes (v1) / 24 (v2). Upstream's decoder requires the frame to consume the buffer
exactly and caps `payloadLength` before allocating — whether trailing pad bytes count as "the buffer"
is the one place this gets subtle, and the next block says how the port resolved it.

**What the port's decoder actually does with that table** (`crates/bitchat-proto/src/frame.rs`,
2026-12-13 [S63]). These are the points where a peer's behaviour is constrained by a decision
that the Swift source leaves implicit:

- `consumed` is returned rather than required: the frame ends where the header says, and any
  trailing bytes are the PKCS#7 padding, which is a separate layer. Strict "nothing after the
  frame" checking belongs to whoever owns the padding rule, not here.
- A `payloadLength` larger than the buffer is `TruncatedPayload`, never a slice; `payload_len +
  section offsets` overflowing `usize` is `LengthOverflow`. This is the rule the ESP32-C6
  reference gets wrong (`04` §7).
- **`hasRoute` (0x08) on a v1 frame is an error, not "ignored"** — the format has no route
  section there, so a v1 frame carrying the bit cannot be parsed unambiguously. Upstream's
  wording ("ignored on v1", §3.3) and the port's behaviour differ deliberately; a peer never
  emits it, because only the v2 encoder writes routes.
- Flag bits above 0x10 are preserved untouched on re-encode. A relay must reproduce a frame it
  does not fully understand byte for byte, so "clean up unknown flags" is a bug here.
- Encoding a v1 frame with more than 65,535 payload bytes is refused (`PayloadTooLongForV1`);
  v2 exists for that, and real payloads that size fragment anyway.
- Any version byte other than 1 or 2 is `BadVersion` — upstream has no version 3, so this is a
  broken frame rather than a future one.

### 3.2 Types

`MessageType.swift` [S22]; the comment records consolidation "from the original 24 wire types".

| Type | Name | Type | Name |
|---|---|---|---|
| 0x01 | announce (signed identity) | 0x21 | requestSync (link-local) |
| 0x02 | message (public chat) | 0x22 | fileTransfer |
| 0x03 | leave | 0x23 | boardPost |
| 0x04 | courierEnvelope | 0x24 | prekeyBundle |
| 0x10 | noiseHandshake | 0x25 | groupMessage |
| 0x11 | noiseEncrypted (all private payloads) | 0x26/0x27 | ping / pong |
| 0x20 | fragment | 0x28 | nostrCarrier |
| | | 0x29 | voiceFrame |
| | | 0x2C | announceV2 (rotating-ID presence, not emitted yet) |

0x05–0x0F are burned (0x05 was recycled twice: announce → bulkTransferResponse → fragmentStart, so
old peers would misparse it); 0x2A/0x2B are reserved for courier spray-acks [S22].

Two notes this port acts on (2026-12-13). **There is no delete or retraction type anywhere in
this table** — a message posted to the public channel cannot be withdrawn from a peer's chat, so
anything the board posts is permanent. And `0x21 requestSync` is what a stock app sends at us when
it wants its neighbourhood to identify itself; `p5` answers it with an announce
(`sync: peer asked for a sync …`). That the announce is the expected answer is **UNVERIFIED** —
it is the only reading of "link-local sync request" that the type table supports, and the app
did not complain, but nobody has decoded the frame's payload (the third `p5` run printed it
through a bug that read the whole receive buffer, fixed afterwards).

**Correction to the brief.** "0x01 message, 0x02 delivery ack, 0x03 read receipt" matches no current
build. Delivery and read acks are `noiseEncrypted` payloads whose first decrypted byte is 0x03/0x02,
not packet types. The initial July 2025 commit was JSON with `handshake 0x01, message 0x02, ack 0x03,
relay 0x04, announce 0x05, keyExchange 0x06`; today's numbering appears from 1.7.x [S1].

### 3.3 Flags [S21]

| Bit | Name | Meaning |
|---|---|---|
| 0x01 | hasRecipient | 8-byte recipient ID follows sender |
| 0x02 | hasSignature | 64-byte Ed25519 signature at end |
| 0x04 | isCompressed | original-size prefix + DEFLATE body |
| 0x08 | hasRoute | source route present; only written on v2 — this port rejects the bit on a v1 frame (§3.1) |
| 0x10 | isRSR | request-sync **response** marker |

There is no "relay" or "private" flag: privacy is implied by type 0x11, relaying is decided locally.

### 3.4 Signatures

Ed25519 (CryptoKit `Curve25519.Signing`) [S23]. Preimage = canonical re-encoding with `signature=nil`,
`ttl=0`, `isRSR=false`, padded to the smallest of 256/512/1024/2048 ≥ `len+16` [S24]. TTL is excluded
so relays can decrement; the route is included, so routers must not rewrite it. Verifiers accept both
padded and unpadded preimages for iOS 2.0.0/2.1.0 compatibility [S25].

Three details that only bite against a real peer, all pinned by
`crates/bitchat-proto/src/{signing,padding}.rs` [S64][S65]:

1. **Two bucket ladders, not one.** The *wire* pads on a 256-byte stride
   `{256, 512, 768, 1024, 1280, 1536, 1792, 2048}`, while the *preimage* uses the older
   `{256, 512, 1024, 2048}` chosen so that `len+16` fits. They agree for most lengths, and the
   cases where they disagree are exactly the ones a single-ladder implementation gets wrong:
   the "both preimages" rule above is really "accept the signing-bucket form *and* the
   wire-bucket form", not "accept padded and unpadded".
2. **An impossible pad means no padding.** When the signing bucket would need more than 255
   pad bytes it cannot be expressed in one byte, and `MessagePadding.padInPlace` silently
   returns the data **unpadded**. A 252-byte unsigned frame therefore signs at 252 bytes while
   its wire form is padded to 256. The affected unsigned lengths are 241–256, 497–768,
   1009–1792 and 2033–2048 bytes — the second pair only for frames near the 2 KB ceiling, but
   nothing prevents a peer from sending one. Reproducing the refusal is mandatory for signature
   compatibility — "tidying" it up breaks every signature in those ranges. Above 2,048 bytes the
   preimage has no bucket at all and the port reports `TooLong` instead of inventing one.
3. **The payload is included as received.** When the compressed flag is set, the preimage
   carries the DEFLATE bytes, not the plaintext: re-inflating and re-deflating yields an
   equally valid but different stream and therefore a different signature. Same reason a
   relay decrements TTL in place instead of re-encoding (`crates/bitchat-mesh` does exactly
   that).

### 3.5 Deduplication and fragments

Dedup key `"<sender hex>-<timestamp>-<type>-<SHA256(payload)[0:4]>"`, LRU 1,000 entries, 300 s TTL
[S26][S17]. The ingress registry also tracks which links delivered a message ID so relays exclude all
of them.

The *key* is the interoperable part and the port keeps it bit for bit (as a 16-byte struct: sender,
timestamp, type, 4-byte payload tag). The **capacity is not**: 1,000 entries is 20 KB of a board with
no PSRAM, so `crates/bitchat-mesh` keeps 64 entries over the same 300 s window, evicting the oldest
and counting evictions [S71]. Consequence to know before debugging a duplicate: on a dense mesh a
frame older than ~64 distinct messages will be relayed again rather than suppressed.

Fragment (0x20) payload: `[8-byte random ID][2-byte index][2-byte total][1-byte original type][slice]`
— 13 bytes overhead, so chunk = `max(64, linkLimit − (14+8+8+13))` = 469 for a 512-byte write limit,
matching `bleDefaultFragmentSize` [S27][S17]. Fragments are unsigned, never re-fragmented, paced 30 ms
apart (25 ms directed); reassembly bounds 128 concurrent, 30 s, 1 MiB. Android uses the same 512/469
numbers [S28]. The port *sends* 64-byte chunks (one BLE notification's worth, and what the golden
vector uses) and *accepts any* chunk size, because 469 / 482 / 500 / 64 are all legal on the wire
[S70]. Its reassembly budget is smaller than upstream's — 4 concurrent sets, 30 s, a 4 KB frame
ceiling — and `index >= total` or `total == 0` is a malformed set, not an allocation request.

How a *rebuilt* frame is treated is this port's decision, because the sources do not say
(`docs/STATUS.md` §4 decision 5; audited 2026-12-13). The rebuilt frame is put through the same
path a whole frame takes — announce id + signature check, peer table, message delivery,
decryption, dedup and TTL — and a set that rebuilds into another `0x20` frame is refused, which
is what "never fragment a fragment" costs a receiver. The TTL that governs forwarding is the one
*inside* the rebuilt frame, decremented once; whether upstream decrements that inner TTL before
splitting is **UNVERIFIED**, and this port assumes it does not, so a receiver sees the same hop
count either way.

---

## 4. Payload encoding

**TLV convention.** 1-byte type, 1-byte length (2- and 4-byte variants for large fields), value;
unknown types skipped (`TLVCoding.swift`) [S29]; values big-endian.

**Announce (0x01)** — `AnnouncementPacket` [S31]:

| Tag | Field | Encoding |
|---|---|---|
| 0x01 | nickname | UTF-8, ≤ 255 B |
| 0x02 | Noise static public key | 32 B |
| 0x03 | Ed25519 signing public key | 32 B |
| 0x04 | direct neighbors | ≤ 10 × 8 B (multiple of 8) |
| 0x05 | capabilities | minimal little-endian bitfield, trailing zeros dropped |
| 0x06 | bridge geohash | UTF-8 ≤ 12 B |

Nickname and both keys are mandatory. Capability bits: `prekeys 1<<0, wifiBulk 1<<1, gateway 1<<2,
groups 1<<3, board 1<<4, vouch 1<<5, meshDiagnostics 1<<6, bridge 1<<7, privateMedia 1<<8,
privateMediaReceipts 1<<9, reserved 1<<10, uwbRanging 1<<11, loraBridge 1<<12` [S32]. Golden vector:
`0105 616c696365 0220 a0a1…bebf 0320 2152…db12` = nickname "alice" plus both 32-byte keys in
cleartext [S11] — exactly the exposure the whitepaper admits [S9 §3].

**Private message** (inside Noise): `0x00` message ID (1-B len), `0x01` content (1-B len, ≤ 255 B, the
universally supported form), `0x02` extended content (2-B len, ≤ 16,000 B, only for Nostr media
markers so old clients never silently drop long text) [S31].

**Which length width, exactly** (read from `TLVCoding.swift` + the call sites, 2026-12-12) [S29]:
the width is a property of the *codec* (and, for files, of the tag), not of "TLV" in general. A
generic parser with one fixed width silently mis-parses the rest:

| Codec | Tag | Width |
|---|---|---|
| announce | all | 1 byte |
| private message | 0x00 message id, 0x01 content | 1 byte |
| private message | 0x02 extended content | 2 bytes |
| file (`BitchatFilePacket`) | 0x01 name, 0x02 size, 0x03 mime | 2 bytes |
| file | 0x04 content | **4 bytes** (canonical; a legacy 2-byte length is accepted on read) |
| file | 0x02 size value | u32 BE, 4 bytes (8-byte legacy accepted on read) |
| authenticated peer state | all, after a version byte | 1 byte |
| request sync, courier envelope, board post | all | 2 bytes |

**What each codec validates, as pinned by `crates/bitchat-proto`** [S66][S67][S68][S69]. Every one
of these is a decode rule a peer can hit; the reason to list them is that "skip unknown tags" is
*not* a property of TLV in general — the codecs disagree on purpose:

| Codec | Rule |
|---|---|
| announce (0x01) | tags 0x02/0x03 must be exactly 32 B and 0x04 a multiple of 8, else the payload is malformed; unknown tags are skipped *and preserved* by a relay; capabilities of all zeros encodes as a single `0x00` byte (never an empty value), and bytes past the first eight are ignored rather than rejected |
| private message | unknown tag ⇒ the whole payload is rejected (upstream returns nil); a duplicate tag ⇒ rejected; extended content (0x02) is capped at 16,000 B *before* the slice; a trailing byte too short for a TLV header **stops parsing cleanly**, because real senders have emitted one |
| file | at least one `0x04` content byte is required; `0x02` must be 4 or 8 bytes; repeated content accumulates and the total is capped at 1 MiB; unknown tags skipped on read and never emitted |
| authenticated peer state | version byte must be 1; both tags are required; duplicates rejected; capabilities must be the **shortest** encoding (re-encode and compare), so two byte strings cannot mean the same state; unknown tags *are* skipped here (forward compatibility), the opposite of the private-message rule |
| request sync / courier / board | implemented 2026-12-13 in `crates/bitchat-proto` (`src/request_sync.rs`, `src/courier.rs`, `src/board.rs`); all use 2-byte lengths, formats pinned from `669d5ea1` (cited per module) |

**Frame types and inner (Noise) types are different tables.** `0x20` is a *fragment* in a frame
header and a *private file* inside an established session; `0x22` is a *file transfer* frame and a
*Nostr route exchange* inner payload. Nothing in the wire marks which table applies — only whether
the bytes arrived after decryption — so an implementation that shares one enum between the two will
mis-route traffic [S70].

**File packet** (`BitchatFilePacket.swift`) [S61]: `0x01` name (2-B len), `0x02` size (2-B len,
u32 BE value), `0x03` mime (2-B len), `0x04` content (4-B len). Repeated `0x04` TLVs *concatenate*
on decode, which is how a streamed file arrives; the ceiling is 1 MiB
(`FileTransferLimits.maxPayloadBytes` [S62]). Unknown tags are skipped on read but must never be emitted:
Android clients reject packets carrying tags they do not know.

**Fragment chunk size is platform-, not protocol-, defined**: the 13-byte header
(`id(8) index(u16 BE) total(u16 BE) original_type(1)`) is fixed, but the chunk is 469 B on Android,
469/500 B on iOS (482 B under a tight link limit), and `PacketPayloadLimits` [S62] caps a whole fragment
payload at 1,280 B. Never assume a chunk size when parsing; only pick one when sending.
An `index >= total` or `total == 0` fragment is a malformed set, not something to allocate for.

**Noise payload types** — first byte after decryption (`NoisePayloadType`) [S33]:

| Byte | Payload | Byte | Payload |
|---|---|---|---|
| 0x01 | private message | 0x20 | private file (0x09 was a prerelease alias) |
| 0x02 / 0x03 | read receipt / delivery ack | 0x21 | authenticated peer state |
| 0x06 / 0x07 | group invite / key update | 0x22 | Nostr route exchange |
| 0x08 | live voice frame | 0x23–0x25 | UWB handshake, Wi-Fi offer/accept |
| 0x10 / 0x11 | verify challenge / response | 0x12 | vouch attestations |

Handshake packets (0x10) carry **no** TLV — the payload is the raw Noise message and the XX step comes
from session state [S34]. Public messages (0x02) are raw UTF-8 text, signed; the nickname comes from
the author's announce, not the payload [S35].

**The prerelease private-file type `0x09`** was shipped by brief pre-2.x builds. It must be decoded as
a private file and never *originated*, but a relay must preserve the original byte rather than
rewriting it — which is why the port carries both a canonical type and the wire byte
(`crates/bitchat-proto/src/inner.rs` [S70]). Canonicalise on read, reproduce on forward.

**Compression** is DEFLATE/zlib via Apple `Compression` (`COMPRESSION_ZLIB`), threshold 100 B, with a
unique-byte heuristic to skip ciphertext and per-type ratio caps against zip bombs; the original
length is prefixed inside `payloadLength` [S36]. README still says "LZ4 message compression", but
`grep -ri lz4` matches only `README.md` — there is no LZ4 in the Swift sources. Because DEFLATE output
differs across Apple/Java/Rust encoders, decoded packets retain the received bytes so signature
verification and relay reproduce the signed encoding [S21][S25].

---

## 5. Security

**Live sessions.** `Noise_XX_25519_ChaChaPoly_SHA256`, implemented from scratch
(`NoiseProtocol.swift`, 3-message XX) [S37][S12]. Two details break stock Noise libraries: transport
ciphertexts are framed as `[4-byte BE nonce][ciphertext][16-byte tag]` with a WireGuard-style
1,024-bit replay window (`useExtractedNonce: true`), and limits are 24 h / 1e9 messages per session,
10 handshakes/min and 100 messages/s per peer, 30/500 globally, 10 s and 20 s handshake timeouts
[S37][S38][S39].

**Seals.** Courier mail uses one-way Noise `X` with prologues `"bitchat-courier-v1"` and
`"bitchat-prekey-v1" || prekeyID_BE(4)`; only the one-time-prekey variant gives forward secrecy, and
only after the prekey is consumed (48 h grace). The static-key fallback has none [S40][S9 §5.2].

**What is not hidden.** No cover traffic (stated in the code header) [S33]. Padding applies only to
`noiseHandshake`/`noiseEncrypted`; announces, public messages, board posts, fragments, files and voice
go out at natural length [S41]. The 8-byte sender ID is a permanent identifier (first 8 bytes of
SHA-256 of the Noise static key), announces publish both public keys, the nickname and up to ten
neighbour IDs, and origin packets leave at full TTL so hop count identifies the originator — the
whitepaper calls metadata "the weakest part of this design" and lists rotating on-air identity as
future work [S9 §3, §8, §9][S42].

**Padding.** Buckets 256…2048 in 256-byte steps, PKCS#7-style with pad byte = pad length (1–255), so
every frame ≤ 2,048 B lands exactly on a bucket; larger frames go unpadded (they fragment anyway) [S24].

**Vulnerability history.** July 2025: Alex Radocea's MITM against the identity handling; Trail of Bits
called the flaws real while noting a buffer overflow was fixed in under four hours and that bitchat
moved to Noise on 2025-07-15 [S43]. January 2026: `BCH-01-00x` audit fixes (file-storage DoS,
announce fingerprinting/rate limiting, keychain error handling, Noise spec compliance, timestamp
validation, notification blocking bypass, app-switcher snapshots) [S44]. June 2026: PR #1345, "3
critical, 7 high", including a NIP-17 seal-signing fix that is a breaking wire change [S45]. No GitHub
advisories are published (`security-advisories` returns `[]`) [S46]; `SECURITY.md` lists documented
design properties (public announces, BLE proximity, mesh flooding) as out of scope [S47].

**Panic wipe.** `panicClearAllData()` latches recovery, stops network/location work, suspends the
mesh, drops queued media and PoW work, clears conversations and Tor state, deletes outbox, courier
mail, keys, dedup state and media, then reopens services after the durable commit; it also removes iOS
app-switcher snapshots (finding BCH-01-013) [S48]. Entry points: Settings, plus a triple-tap on the top
bar (confirmation alert) in Stealth Mode and for 1.x upgrades until the mode is chosen [S8][S49].
Screenshot detection survives only for the open 1:1 DM — public channels deliberately no longer
announce it, because outing someone documenting a protest is the worse harm; DM notices are debounced
at 1.5 s [S50].

---

## 6. Identity, channels, relay visibility

**Peer ID** = lowercase hex of the first 8 bytes of SHA-256 over the Noise static public key: 16 hex
chars, 8 raw bytes on the wire [S51]. Golden vector: `a0a1…bebf` → `00e988677eecf94c` [S11]. Favourites
pin the full 32-byte key so identity survives the truncation; QR verification binds nickname to
fingerprint in person [S9 §3]. Blocks are keyed by fingerprint, so a nickname change does not evade
them [S52].

Because the ID is *derived* rather than asserted, an announce can be checked: the frame's `sender`
field must equal `SHA-256(noise key)[0..8]` from its own TLV 0x02, or the announce is a
misrepresentation and must be dropped. `crates/bitchat-mesh/src/peer.rs` enforces exactly that before
a peer enters the table [S72]; a transport that trusts the sender field instead lets any node claim
any identity for the price of one frame.

**Channels.** `mesh #bluetooth` is the local mesh. Geohash channels are a *Nostr* feature: kind 20000
ephemeral chat tagged `["g", geohash]`, kind 20001 presence, under a per-geohash derived identity
[S9 §7][S53]. Relay choice is geographic — `relays/online_relays_gps.csv` (343 relays with lat/lon,
periodically refreshed) and `GeoRelayDirectory.closestRelays(toGeohash:count:)` pick up to 5 relays
nearest the geohash centre by great-circle distance [S54]. Presence is limited to coarse precisions
(2/4/5) at 40–80 s randomised cadence [S53].

**Private messages** try, in order: live Noise session over BLE → Nostr NIP-17 → courier envelope →
outbox [S9 §6].

**What a relay sees.** Public messages, announces, board posts, pings and public voice frames are
cleartext (signed, not encrypted). `noiseEncrypted`/`noiseHandshake` are opaque: a relay learns a
sender ID, an optional recipient ID, TTL and a bucket-sized length. `groupMessage` (0x25) exposes a
cleartext group ID with a ChaCha20-Poly1305 body and the sender's Ed25519 signature inside the
ciphertext [S35].

---

## 7. Interoperability reality check

**Versioning status.** The frame has a version byte (1/2) with documented differences [S10];
application evolution relies on TLV skipping, capability bits and burned type values [S22][S32]. There
is no frozen spec, no protocol-version negotiation and no compatibility matrix. Two breaks since 1.x:
the 24→~18 type consolidation (announce moved 0x05 → 0x01) and the June 2026 NIP-17 seal-signing
change, whose PR states old and new peers will *reject each other's* DMs and requires a coordinated
release [S45]. The nearest thing to a conformance suite is the golden vector file, checked by both iOS
and Android tests [S11]. This repository now runs that file as a gate rather than as reading material:
`cargo test -p bitchat-proto --features selftest` executes 81 host tests (count from a run on
2026-12-13), of which the vector cases must decode, agree with their stated fields **and** re-encode
byte-identically — every to-the-byte claim in §3 and §4 above is one of them, and `AGENTS.md` §4 makes
a codec change without that gate not-done [S73]. The same vector subset is replayed on the board by
`firmware/src/bin/p4.rs`, which as of 2026-12-13 has not run on hardware (`docs/STATUS.md` §3).

**Third-party implementations** (all 1.x-era framing; verify types before trusting):

| Project | Lang | Notes |
|---|---|---|
| `permissionlesstech/bitchat-android` | Kotlin | official; same UUIDs, 512/469, MTU 517 [S3][S28] |
| `valerio-vaccaro/ESPChat` | C | ESP32-S3/WT32-SC01 touch messenger; 0 stars [S55] |
| `hackerhouse-opensource/bitchat-esp32` | C | ESP32-C6; 25 stars, last push 2026-02-02 [S56] |
| `fvolcic/bitchat-relay` | C++ | ESP relay; 13 stars, 2025-08-09 [S57] |
| `jooray/MeshCore-BitChat` | C | MeshCore firmware with bitchat bridge; 111 stars [S58] |
| `bitchat-protocol` (crates.io) | Rust | 0.0.1, 2026-10-29, 13 downloads [S30] |

**Minimum to interoperate** (each point verified in the Swift tree):

1. Advertise `F47B5E2D-…4B5C` connectably in ADV_IND and scan for it; no nickname in the adv.
2. Publish that service with characteristic `A1B2C3D4-…4C5D` supporting at least Notify + Write
   (bitchat declares notify/write/writeWithoutResponse/read).
3. Run both roles: write to the peer's characteristic, notify from your own.
4. Stream-frame: one frame per write in the common case, but buffer partial frames and tolerate
   length fields spanning notifications [S16].
5. Emit v1 frames with big-endian fields, 8-byte sender ID, `payloadLength` = payload only, and the
   original-size prefix when the compressed flag is set [S21].
6. Sign announces, public messages and leaves with Ed25519 over the padded canonical preimage with
   TTL = 0; never mutate the route; only decrement TTL [S25].
7. Announce immediately (then ~4 s isolated, 15–30 s connected) with TLVs 0x01–0x03 at minimum
   [S31][S17].
8. Answer Noise XX in either role with `Noise_XX_25519_ChaChaPoly_SHA256`, then use the 4-byte
   nonce-prefixed transport framing [S37][S38].
9. Deduplicate on `sender-timestamp-type-payloaddigest[0:4]` and drop timestamps more than ±120 s
   from local time [S17][S26].
10. Fragment at `limit − 43` with the 8-byte ID and index/total header; never fragment a fragment
    [S27].
11. Check that an announce's frame `sender` equals `SHA-256(noise key)[0..8]` from its own TLV 0x02
    before believing it (§6); an unverified announce is an identity claim, not an identity.
12. Accept the prerelease inner type `0x09` as a private file and never originate it (§4).

Point 6 is **met** as of 2026-12-13, in two layers. `crates/bitchat-proto` builds the signing
preimage (`signing.rs`, two accepted preimages including the wire-padded iOS one) **and** signs and
verifies it (`ed25519.rs`, `ed25519-dalek 3.0`, `no_std`, no alloc, seed injected by the caller);
`crates/bitchat-mesh` wires it in — `build_announce`/`build_message` sign, an announce is verified
against the key TLV it carries, every other type against the peer table's key, a forgery is dropped
**and not relayed**, and an unsigned frame is tolerated but counted (`Stats{bad_signatures,
unverifiable}`). Both layers are host-tested. What is still missing is that the *transport* feeds
the seed from flash: `bitchat-node` takes it as a constructor argument and `firmware/src/bin/p5.rs`
passes a compiled-in constant until `crates/cyd-board/src/store.rs` is given an `esp-storage`
`impl` (`docs/STATUS.md` §4 decision 2).

Point 9 has a consequence this port had to answer as of 2026-12-13: the frame timestamp is a
correctness requirement, and the board has no RTC. It also applies to **every** frame the node
originates, not just announces and messages: `bitchat-node` used to stamp `noiseHandshake` and
`noiseEncrypted` frames with `0`, and a stock app silently discarded a well-formed XX message 1
that said 1970 (`docs/bringup-log.md` §6e). All four builders now take the caller's clock, and
`handshake_and_private_frames_carry_the_callers_clock` pins it. `bitchat_node::Clock` learns `peer_ms −
boot_ms` from the stamps on received frames (one announce is enough) and shifts ours into the
peer's ±120 s window; unsynced it reports so instead of pretending. The argument and its tests are
in `crates/bitchat-node/src/clock.rs`.

Point 8's second half was the missing piece for private messages, found 2026-12-13 after twelve board
flashes that completed XX on our side but never saw a single `0x11` decrypt: the official
Noise vectors prove the *handshake* and the *spec* transport, but a stock app frames every
`noiseEncrypted` payload as `[4-byte BE nonce][ciphertext][16-byte tag]` and reads the nonce back
from the payload behind a 1,024-message replay window (`NoiseCipherState` with
`useExtractedNonce: true`, set by `NoiseSession.completeHandshake` →
`getTransportCiphers(useExtractedNonce: true)`; present at pinned commit `669d5ea1` **and** in
released tag `v2.2.1`, and `NoiseSecurityConstants.transportCiphertextOverhead == 20`). Plain
spec transport — implicit nonces, `ciphertext || tag` only — can never decrypt such a payload, in
either direction. Implemented as `HandshakeState::into_transport_bitchat` in `bitchat-noise`
(used by `bitchat-node`'s session), pinned by `bitchat_transport_is_the_vector_ciphertext_with_a_nonce_prefix`:
against the cacophony transcript, every bitchat-mode message is `BE32(nonce) ++ <the vector's
spec ciphertext>`, byte for byte.

---

## 8. Gotchas for non-Apple implementations

- **Advertisements differ.** iOS sends only the service UUID and never reads service data
  (`CBAdvertisementDataServiceDataKey` appears nowhere in the Swift tree). Android also puts the first
  8 bytes of its peer ID in the scan-response service data for MAC-rotation dedup [S28]. iOS ignores
  that field; Android still finds iOS because the service UUID is the real identity.
- **No early nickname.** Everything human-readable arrives in the announce (iOS fires one 50 ms after
  a central subscribes), so scan-time UI stays empty.
- **MTU is negotiated.** iOS asks `maximumWriteValueLength(for: .withoutResponse)` per link; the
  `bleMaxMTU = 512` constant is only a planning default. A 512-byte ATT MTU gives a 509-byte value,
  so writing 512-byte values truncates. Safe payload is `limit − 43`; Android requests MTU 517 and
  then assumes 512 [S28].
- **Not notification-only.** Each side writes into the other's characteristic; a Notify-only
  peripheral cannot be messaged by an iOS central.
- **Write-without-response dominates** (`writeValue(..., type: .withoutResponse)` whenever the stack
  allows), with a 1 MB pending-write buffer on the sender and a 128-item, 25 ms-retry notification
  queue on the peripheral [S59][S17]. Build for backpressure (`peripheralIsReady`,
  `onNotificationSent`), not for errors.
- **Connection parameters are not yours.** CoreBluetooth owns them and Android never requests a
  priority; media transfer relies on 30 ms pacing.
- **Privacy addresses.** CoreBluetooth exposes a per-app identifier UUID, not a MAC; bitchat keys
  state on that UUID and deliberately does not stabilise an address [S60]. Dedup-by-MAC will break.
- **Padding is asymmetric.** Only Noise types are padded, and the receiver un-pads by validating the
  PKCS#7 tail before falling back to the raw length: emit padded frames, accept unpadded ones.
- **Never re-sign relayed traffic**, and preserve the compressed bytes: the signature covers the
  canonical encoding, not the decompressed payload [S25].
- **Announce rate limits are enforced on the receive side**: minimum 2 s per central, exponential
  backoff to 30 s, 5 attempts per 60 s window — exceeding them means being ignored [S17].
- **Read receipts are a phone-side privacy setting, not a protocol behaviour.** The inner `0x02`
  READ (§4) is emitted by the app only when *all* of these hold [S50]: the app is in the foreground
  (`isAppActive`), the conversation is the selected one, an established Noise session can carry it
  (`MessageRouter.sendReadReceipt` → `BLEService.sendReadReceipt`, `BLENoisePayloadFactory.readReceipt`)
  [S74], and **"Send Read Receipts" is on** — a Settings toggle (`PrivacyModeSettings.shouldSendReadReceipts`)
  that defaults to **true in Everyday Mode** and is **always false in Stealth Mode**, where the read
  is recorded as withheld so it is never sent retroactively either [S49]. The delivered ACK (inner
  `0x03`) is *not* gated by that toggle. Bench consequence (2026-12-16, issue #106): a phone with the
  toggle off answers every DM with a delivered ACK and nothing else, so the receiving side's READ
  state is unreachable and its checkmarks stop at "delivered" — that is correct behaviour, not a bug.
  The route itself is proven by upstream's own simulation tests (`BLEReceiptRoutingTests`, since
  2026-11-27), which also pin that READs flow to **non-favourite mesh peers** [S75].

---

## 9. Sources

1. S1 — `git log` over a blobless clone of permissionlesstech/bitchat: first commit 2025-07-02 `jack <no@no.no>`, 1,452 commits. https://github.com/permissionlesstech/bitchat
2. S2 — `curl -I https://github.com/jackjackbits/bitchat` → `301 https://github.com/permissionlesstech/bitchat`
3. S3 — https://github.com/permissionlesstech/bitchat-android
4. S4 — https://api.github.com/repos/permissionlesstech/bitchat
5. S5 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/LICENSE
6. S6 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/Configs/Release.xcconfig
7. S7 — https://api.github.com/repos/permissionlesstech/bitchat/releases
8. S8 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/README.md
9. S9 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/WHITEPAPER.md
10. S10 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/docs/SOURCE_ROUTING.md
11. S11 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/docs/wire-format-test-vectors.json
12. S12 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/BRING_THE_NOISE.md
13. S13 — .../bitchat/Services/BLE/BLEService.swift#L17-L31
14. S14 — .../bitchat/Services/BLE/BLEService%2BLinkLayerPeripheralRole.swift#L395-L402
15. S15 — .../bitchat/Services/BLE/BLERadioController.swift#L85-L116
16. S16 — .../bitchat/Services/NotificationStreamAssembler.swift
17. S17 — .../bitchat/Services/TransportConfig.swift
18. S18 — .../bitchat/Services/BLE/BLEConnectionScheduler.swift
19. S19 — .../bitchat/Services/BLE/BLERadioController.swift#L340-L365
20. S20 — .../bitchat/Services/RelayController.swift
21. S21 — .../localPackages/BitFoundation/Sources/BitFoundation/BinaryProtocol.swift
22. S22 — .../localPackages/BitFoundation/Sources/BitFoundation/MessageType.swift
23. S23 — .../bitchat/Services/NoiseEncryptionService.swift#L500-L535
24. S24 — .../localPackages/BitFoundation/Sources/BitFoundation/MessagePadding.swift
25. S25 — .../localPackages/BitFoundation/Sources/BitFoundation/BitchatPacket.swift#L125-L169
26. S26 — .../bitchat/Services/BLE/BLEIngressLinkRegistry.swift#L181-L185
27. S27 — .../bitchat/Services/BLE/BLEOutboundFragmentPlanner.swift#L138-L205
28. S28 — https://github.com/permissionlesstech/bitchat-android/blob/main/app/src/main/java/com/bitchat/android/util/AppConstants.kt ; .../mesh/BluetoothGattServerManager.kt ; .../mesh/BluetoothGattClientManager.kt (`requestMtu(517)`)
29. S29 — .../localPackages/BitFoundation/Sources/BitFoundation/TLVCoding.swift
30. S30 — https://crates.io/api/v1/crates/bitchat-protocol (repo: https://github.com/hedwig-corp/bitchat-to-sonar)
31. S31 — .../bitchat/Protocols/Packets.swift
32. S32 — .../localPackages/BitFoundation/Sources/BitFoundation/PeerCapabilities.swift
33. S33 — .../bitchat/Protocols/BitchatProtocol.swift
34. S34 — .../bitchat/Noise/NoiseSession.swift#L103-L146
35. S35 — .../bitchat/Services/BLE/BLEService%2BMessagingAPI.swift#L764-L845
36. S36 — .../localPackages/BitFoundation/Sources/BitFoundation/CompressionUtil.swift
37. S37 — .../bitchat/Noise/NoiseProtocol.swift#L130-L300
38. S38 — .../bitchat/Noise/NoiseSession.swift#L146-L160
39. S39 — .../bitchat/Noise/NoiseSecurityConstants.swift#L12-L82
40. S40 — .../bitchat/Services/NoiseEncryptionService.swift#L352-L410
41. S41 — .../bitchat/Services/BLE/BLEOutboundPacketPolicy.swift#L16-L38
42. S42 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/docs/PEER-ID-ROTATION.md
43. S43 — https://blog.trailofbits.com/2025/07/18/building-secure-messaging-is-hard-a-nuanced-take-on-the-bitchat-security-debate/
44. S44 — `git log --since=2026-01-11 --until=2026-01-13`: `BCH-01-002/004/009/010/011/012/013` fixes
45. S45 — https://github.com/permissionlesstech/bitchat/pull/1345
46. S46 — https://api.github.com/repos/permissionlesstech/bitchat/security-advisories (empty, 2026-12-12)
47. S47 — https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/SECURITY.md
48. S48 — .../bitchat/ViewModels/Extensions/ChatViewModel%2BPanicWipe.swift
49. S49 — .../bitchat/Services/PrivacyModeSettings.swift
50. S50 — .../bitchat/ViewModels/ChatLifecycleCoordinator.swift#L183-L210 ; #L244-L360 (`markPrivateMessagesAsRead`, the READ gating loop, read 2026-12-16)
51. S51 — .../localPackages/BitFoundation/Sources/BitFoundation/PeerID.swift#L184-L196
52. S52 — .../bitchat/ViewModels/Extensions/ChatViewModel%2BChannelAndPeerActions.swift (`identityManager.isBlocked(fingerprint:)`)
53. S53 — .../docs/GeohashPresenceSpec.md
54. S54 — .../bitchat/Nostr/GeoRelayDirectory.swift#L334-L400 and `relays/online_relays_gps.csv`
55. S55 — https://github.com/valerio-vaccaro/ESPChat
56. S56 — https://github.com/hackerhouse-opensource/bitchat-esp32
57. S57 — https://github.com/fvolcic/bitchat-relay
58. S58 — https://github.com/jooray/MeshCore-BitChat
59. S59 — .../bitchat/Services/BLE/BLEService%2BLinkEventsAndReception.swift#L323-L348
60. S60 — .../docs/privacy-assessment.md
61. S61 — .../bitchat/Protocols/BitchatFilePacket.swift (read 2026-12-12)
62. S62 — .../localPackages/BitFoundation/Sources/BitFoundation/PacketPayloadLimits.swift ; .../FileTransferLimits.swift (read 2026-12-12)

Sources S63–S73 are **this repository** — the Rust port's own files, which are where the byte-level
decisions in §3.1, §3.4, §3.5, §4, §6 and §7 were pinned and tested (read 2026-12-13):

63. S63 — `crates/bitchat-proto/src/frame.rs` (header encode/decode, flag bits, error cases)
64. S64 — `crates/bitchat-proto/src/padding.rs` (wire vs signing buckets, PKCS#7, unpad validation)
65. S65 — `crates/bitchat-proto/src/signing.rs` (canonical preimage, legacy wire-padded form, the impossible-pad refusal)
66. S66 — `crates/bitchat-proto/src/tlv.rs` (announce tags, capabilities minimal little-endian, length validation)
67. S67 — `crates/bitchat-proto/src/private_message.rs` (per-tag length widths, unknown/duplicate rejection)
68. S68 — `crates/bitchat-proto/src/file.rs` (4-byte content length, legacy forms, concatenating chunks)
69. S69 — `crates/bitchat-proto/src/peer_state.rs` (version byte, canonical capabilities, duplicate rejection)
70. S70 — `crates/bitchat-proto/src/{inner,fragment,peer_id}.rs` (inner-type namespace and the `0x09` alias, 13-byte fragment header and chunk-size policy, `SHA-256(pubkey)[0..8]` + full fingerprint)
71. S71 — `crates/bitchat-mesh/src/{dedup,reassembly}.rs` (16-byte dedup key, 64 entries / 300 s, 4 concurrent assemblies / 30 s / 4 KB)
72. S72 — `crates/bitchat-mesh/src/peer.rs` (announce table; sender must equal the announce's own peer ID)
73. S73 — `crates/bitchat-proto/tests/conformance.rs` and `tests/data/wire-format-test-vectors.json` (the gate; the vector file is a verbatim copy of upstream's)
74. S74 — .../bitchat/Services/BLE/BLEService%2BMessagingAPI.swift#L411-L417 (`sendReadReceipt`, read 2026-12-16) ; .../bitchat/Services/MessageRouter.swift#L721-L738 (`sendReadReceipt` transport selection)
75. S75 — .../bitchatTests/Simulation/BLEReceiptRoutingTests.swift (READ routing over an established BLE session, first committed 2026-11-27 #1912, read 2026-12-16)

Relative source paths in S13–S62 are under
`https://github.com/permissionlesstech/bitchat/blob/669d5ea1fa0ca559850b9450a91368a99fb406e9/`
unless the entry names another repository. S63–S73 are paths inside **this** repository, relative to
its root, and are the only sources here that describe our code rather than upstream's (S74–S75 are
upstream again).

### Verified by reading source, and what remains uncertain

Verified in code rather than prose: the 14/16-byte headers and field order; flags
0x01/0x02/0x04/0x08/0x10; type numbers and the burn rationale; announce, private-message and
capability TLV tags; 8-byte sender-ID derivation; the fragment header and 469/512 numbers; padding
buckets and the `len+16` signing rule; zlib-only compression (no LZ4 in code); the 4-byte nonce prefix;
session timeouts and rate limits; GATT UUIDs, characteristic properties and advertisement contents;
the 6-link cap, 8 s connect timeout, 5/10 s duty cycle and −90 dBm gate; relay jitter and TTL clamps;
the dedup key format; that `[0x01, 0x02, 0x03]` ack packet types do not exist.

Since 2026-12-13 those readings have a second witness: the port's conformance gate re-derives the same
bytes from upstream's vector file without trusting the prose (`00e988677eecf94c` as the peer ID of
`a0a1…bebf`, the 150-byte frame splitting into upstream's three fragments at chunk size 64, the signing
preimage of a foreign frame). Where the gate and this document disagree, the gate is right and this
document is what gets fixed.

Uncertain / UNVERIFIED:

- Any CVE identifier for bitchat — none found in the sources I could query.
- Third-party blog reports of a January 2026 "cache poisoning" bug and an Android "zero-click mesh
  DoS". The repo does contain matching hardening commits around that date (announce-verification
  ordering, subscription announce rate limiting) but publishes no advisory, so scope is unconfirmed.
- Real-world BLE connection interval/latency (neither client requests parameters).
- Whether `announceV2` (0x2C) keeps this layout when it ships; the type comment says it is not emitted
  or consumed by the shipping mesh yet.
- Whether the author intends a frozen specification: none exists as of 2026-12-12.
- **Compressed payloads are not decoded by this port.** The vector file carries one raw-DEFLATE stored
  block and it is used for the *signing preimage* only; whether to inflate at all is open decision 4 in
  `docs/STATUS.md`, because a `no_std` inflater is a real dependency and refusing compressed frames
  costs interop with any peer that sends them.
- The `requestSync`/courier/board-post payload layouts in the width table are transcribed from
  `TLVCoding.swift` and the call sites, not from this repo's code — nothing implements them yet (§4
  row 5, S63–S73 do not cover them).
