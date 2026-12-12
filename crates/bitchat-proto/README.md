# crates/bitchat-proto

The bitchat wire format: frame header, padding, and (next) TLVs.

`#![no_std]`, no dependencies. Every claim in here is about bytes, so it is checked on the
host against upstream's golden vectors — see `tests/conformance.rs`.

## What is done

| Module | State |
|---|---|
| `frame` | encode/decode v1 and v2 headers, sender/recipient ids, route hops (v2), 64-byte signature; unknown flag bits preserved |
| `padding` | PKCS#7 on the 256-byte wire stride, plus the legacy `len + 16` signing-block rule |

Conformance gate (`cargo +stable test -p bitchat-proto --target <host>`): all three frames
in `binaryProtocol.frames` decode, agree with their stated fields, and re-encode
byte-identically — v1 public message, v1 directed+signed, and v2 routed+RSR+signed.

## What is next

1. **TLV sections** of the announce payload (name, noise key, signing key, capabilities,
   direct neighbours, bridge geohash) against `announcementPacket.cases`.
2. **Peer ID**: `SHA-256(noise static key)[0..8]`, checked against `peerID` vectors; needs
   a SHA-256 implementation, which is the first real dependency decision for this crate.
3. **Fragments** (`0x20`), against `fragmentation`.
4. **Noise payload inner types** and the DEFLATE/compressed-payload flag path
   (`binaryProtocol` + `noisePayload` vectors).

## Vector provenance

`tests/data/wire-format-test-vectors.json` is a verbatim copy of upstream
`permissionlesstech/bitchat` `docs/wire-format-test-vectors.json` (public domain /
Unlicense per upstream's file headers), vendored so the gate runs offline and cannot drift
when the clone in `.research/` is refreshed. Update it deliberately, not incidentally.
