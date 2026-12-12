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

Conformance gate (`cargo +stable test -p bitchat-proto --target <host>`), 34 tests:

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
  decodes as the type the fragment header claims.

## Dependency decision

`sha2` (`default-features = false`) is the only runtime dependency. Peer IDs are *defined*
as a SHA-256 prefix, so the vector cannot be satisfied without a SHA-256 implementation,
and pulling one in is less risky than hand-rolling it. `no_std` is verified by building
the crate for `xtensa-esp32-none-elf`. Nothing else is pulled in: no allocator, no JSON
parser on the target (`serde_json` is a dev-dependency only).

## What is next

1. **Noise payload inner types** and the DEFLATE/compressed-payload flag path
   (`binaryProtocol` + `noisePayload` vectors).
2. **Private message and file packets** (`privateMessagePacket`, `filePacket`), including
   the 4-byte-length TLV variant those sections use.
3. An on-device codec self-test (`firmware/src/bin/p4.rs`) so the same vectors can be
   replayed on the board over UART when hardware is next available.

## Vector provenance

`tests/data/wire-format-test-vectors.json` is a verbatim copy of upstream
`permissionlesstech/bitchat` `docs/wire-format-test-vectors.json` (public domain /
Unlicense per upstream's file headers), vendored so the gate runs offline and cannot drift
when the clone in `.research/` is refreshed. Update it deliberately, not incidentally.
