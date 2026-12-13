# crates/bitchat-proto

The bitchat wire format: frame header, padding, announce TLVs, peer IDs and fragments.

`#![no_std]`. Every claim in here is about bytes, so it is checked on the host against
upstream's golden vectors — see `tests/conformance.rs`.

## What is done

| Module | State |
|---|---|
| `frame` | encode/decode v1 and v2 headers, sender/recipient ids, route hops (v2), 64-byte signature; unknown flag bits preserved |
| `padding` | PKCS#7 on the 256-byte wire stride, plus the legacy `len + 16` signing-block rule |
| `tlv` | generic `tag(1) len(1) value` reader/writer; `Announce` in upstream's tag order; capabilities as minimal little-endian |
| `peer_id` | `SHA-256(public key)[0..8]` plus the full fingerprint, via `sha2` |
| `fragment` | 13-byte header (`id(8) index(u16 BE) total(u16 BE) original_type(1)`) over chunks of the *whole* inner frame, split + parse with index/total validation |
| `inner` | the inner `type(1) body(..)` envelope, with the Noise payload type table and the prerelease `0x09` private-file alias canonicalised on read, never emitted |
| `private_message` | `0x00` message id (1-byte length), `0x01` content (1 byte, ≤255) or `0x02` extended content (2 bytes, ≤16 000); unknown tags and duplicates rejected as upstream does |
| `file` | `0x01` name / `0x02` size (u32 BE) / `0x03` mime (2-byte lengths) plus `0x04` content with a **4-byte** length, legacy 2-byte content length and 8-byte size accepted, repeated content TLVs concatenated via `chunks()` |
| `peer_state` | `version(1)` + capabilities + 32-byte signing key, with duplicate, length and non-canonical-capabilities rejection |
| `request_sync` | the `0x21` payload: `0x01` p / `0x02` m (u32 BE) / `0x03` GCS bitstream (≤1024 B) / `0x04` type mask / `0x05` since-timestamp (u64 BE) / `0x06` fragment-ID filter, all with 2-byte lengths; unknown tags and duplicates tolerated exactly as upstream tolerates them |
| `courier` | the `0x04` envelope: `0x01` 16-byte recipient tag, `0x02` expiry (u64 BE ms), `0x03` ciphertext (1..=16 KiB), `0x04` copies (clamped to 1..=8, omitted when 1), `0x05` prekey id (u32 BE); pinned against upstream's published `docs/courier-test-vectors.json` envelope |
| `board` | the `0x23` payload, post and tombstone, 2-byte lengths: kind, 16-byte post id, geohash (empty = mesh-local, ≤12 base32 chars), content (1..=512 B), author key/nickname, created/expires (u64 BE, ≤7 days apart), flags, 64-byte signature, deleted-at; plus the Ed25519 preimage (`bitchat-board-v1` / `bitchat-board-del-v1`) |
| `signing` | the Ed25519 preimage: TTL zeroed, signature and RSR flag removed, payload exactly as received, padded to the *signing* bucket — plus the legacy wire-padded form a verifier must also accept |
| `ed25519` | the signature itself: `KeyPair` from a 32-byte seed, `PublicKey` verify (strict), `sign_frame` over the preimage, and `with_signature` to get the frame that goes on the wire. Two preimages are accepted on verify — the signing-bucket form and the wire-padded one iOS 2.0.0/2.1.0 produced |
| `selftest` | eleven cases in one function, behind the `selftest` feature, run by `firmware/src/bin/p4.rs` on the board and by `tests/selftest.rs` on the host |

Conformance gate — `cargo +stable test -p bitchat-proto --target <host> --features selftest`,
which is what `./dev.sh test` and CI run. **125 host tests** as of 2026-12-13, summed from the
`test result:` lines: 110 unit tests in `src/` (11 of them Ed25519), 14 in `tests/conformance.rs`,
1 in `tests/selftest.rs` (without `--features selftest` the last one does not exist, so a bare run
reports 124). What they gate:

- all three frames in `binaryProtocol.frames` decode, agree with their stated fields, and
  re-encode byte-identically — v1 public message, v1 directed+signed, and v2
  routed+RSR+signed;
- both `announcementPacket.cases` encode byte-identically from their stated fields and
  parse back into them (minimal case and the full one with neighbours, capabilities and
  bridge geohash);
- all four `peerCapabilities.cases` (`00`, `81`, `0001`, `8003`) round-trip;
- `peerID`: `SHA-256(a0a1…bf)` starts with `00e988677eecf94c` and matches the full
  fingerprint;
- `fragmentation`: splitting the 150-byte inner frame at 64 bytes reproduces upstream's
  three fragment payloads byte for byte, and parsing them reassembles it — the result then
  decodes as the type the fragment header claims;
- `privateMessagePacket`, `filePacket` and `authenticatedPeerStatePacket` parse into their
  stated fields and re-encode byte-identically;
- all five `noisePayload.cases` round-trip through the type-byte envelope, and each body is
  then decoded by the codec its type byte selects (private message, file, peer state) and
  re-encoded to the same bytes — the check that the two tables cannot drift apart;
- `legacyPrivateFileAliasHex` (`09…`) canonicalises to a private file while keeping its
  wire byte;
- `wirePayloadInterop.cases[0]`: the signing preimage of the as-arrived frame **and** of the
  relayed frame (TTL decremented, RSR set) both equal upstream's `signingPreimageHex`
  byte for byte — the one vector that ties header, flags, padding and "payload as received"
  together;
- the ten `selftest` cases pass, which is the same code `firmware/src/bin/p4.rs` prints on
  the board (it has not run on target yet — `docs/STATUS.md` §3).
- the three 2-byte-length payloads round-trip byte-identically, reject truncation, an
  over-long length, an oversized field and a trailing partial header where upstream does, and
  each is pinned to bytes computed independently of this crate's encoders; the courier envelope
  is additionally pinned to the 74-byte TLV published in upstream
  `docs/courier-test-vectors.json` (`envelopeTLV.encoded` at commit `669d5ea1`).

CI runs this crate's suite (with `--features selftest`) in its *host* job alongside clippy,
and builds it for `xtensa-esp32-none-elf` in the *firmware* job; both were green at `6dbe968`
(2026-12-13).

## Dependency decision

`sha2` (`default-features = false`) is the only runtime dependency. Peer IDs are *defined*
as a SHA-256 prefix, so the vector cannot be satisfied without a SHA-256 implementation,
and pulling one in is less risky than hand-rolling it. `no_std` is verified by building
the crate for `xtensa-esp32-none-elf`. Nothing else is pulled in: no allocator, no JSON
parser on the target (`serde_json` is a dev-dependency only).

## Version notes worth keeping

- `TLVLengthWidth` is a property of the *codec*, not of a packet: announce and private
  message read 1-byte lengths, file and request-sync read 2-byte ones, and the file
  content TLV alone reads 4. A generic "TLV parser" with one width silently mis-parses
  two of those, which is why `tlv` is typed as 1-byte and the rest are explicit.
- The private-file alias `0x09` must be decoded and never emitted (upstream #1434).
- **An impossible pad means no padding.** When the signing bucket would need more than 255
  pad bytes, upstream's `padInPlace` silently returns the data unpadded; a 252-byte unsigned
  frame therefore signs at 252 bytes while its wire form is padded to 256. Reproducing the
  refusal is required for signature compatibility, so `signing::pad_in_place` does the same
  and `padding::pad` (which errors) is only used where the 256 stride guarantees it fits.

## What is next

1. ~~**The compressed-payload path**~~ — **done**, because a peer forced it: the app sends its
   `noiseHandshake` fragments with the `isCompressed` flag (`docs/bringup-log.md` §6f), so a
   node that cannot inflate cannot answer a handshake. `src/inflate.rs` is a hand-written RFC
   1951 decoder — no `no_std` dependency, no allocator, and the caller's output buffer serves
   as the back-reference dictionary (which is what removes miniz's 32 KiB LZ table). It is
   pinned by real `zlib` output, including the 218-byte padding-heavy payload that shape
   produced, plus a truncation sweep and a single-byte-corruption sweep.~~
   What is still open: *compressing* what we send. Nothing here writes DEFLATE, and the port
   sends everything uncompressed, which a peer accepts — that is now a recorded decision, not
   an omission: see the `IS_COMPRESSED` note at the top of `src/frame.rs` and
   `src/inflate.rs` (`docs/STATUS.md` §4 decision 4).
2. ~~`requestSync` / courier / board payloads~~ — **done** (2026-12-13): `src/request_sync.rs`,
   `src/courier.rs` and `src/board.rs`, all 2-byte-length TLVs, read from upstream at pinned
   commit `669d5ea1` (`bitchat/Models/RequestSyncPacket.swift`,
   `localPackages/BitFoundation/.../CourierEnvelope.swift`, `bitchat/Protocols/BoardPackets.swift`).
   Not wired into `bitchat-mesh`/`bitchat-node` yet: nothing here sends or answers a sync
   request, carries a courier envelope, or posts to a board.

3. ~~**Wiring the signature into the node.**~~ — **done** (commit `e237598`): `bitchat-mesh`
   signs announces and public messages, verifies announces against their own key TLV and other
   types against the peer table, drops a forgery without relaying it.

Done since this section was written: the on-device codec self-test
(`firmware/src/bin/p4.rs` replays `selftest::run` over UART0, so the same bytes are checked
on the ESP32 as on the host) and Ed25519 itself, verified against a signature produced by
OpenSSL rather than by this crate.

## Vector provenance

`tests/data/wire-format-test-vectors.json` is a verbatim copy of upstream
`permissionlesstech/bitchat` `docs/wire-format-test-vectors.json` (public domain /
Unlicense per upstream's file headers), vendored so the gate runs offline and cannot drift
when the clone in `.research/` is refreshed. Update it deliberately, not incidentally.
