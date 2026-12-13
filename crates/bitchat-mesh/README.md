# crates/bitchat-mesh

Mesh behaviour above the wire format, below the radio: *have I seen this frame, can I put
these fragments back together, who is this peer, should I relay it*.

`#![no_std]`, no allocator. Every store has a fixed capacity the caller can reason about,
because the board has 512 KB of DRAM and no PSRAM (`docs/research/08` §3).

| Module | State |
|---|---|
| `dedup` | upstream's key `<sender>-<timestamp>-<type>-<SHA256(payload)[0:4]>` as one fixed-size `Key` (`sender` 8 bytes, `timestamp` 8, `type` 1, first four bytes of the payload hash); fixed 64-entry table, 300 s window, duplicates counted, evictions counted |
| `reassembly` | fragment sets: 4 concurrent assemblies, 30 s timeout, 4 KB frame ceiling, `index < total` enforced, repeated fragments counted and ignored, chunks compacted into index order on completion |
| `peer` | the announce-derived table: 8 slots, nickname truncated at 24 bytes, keys and capabilities copied in, and the one check that matters — the frame's sender must equal `SHA-256(noise key)[0..8]` or the announce is refused |
| `node` | one frame in, one decision out: dedup, announce → table, leave (`0x03`) → drop the peer, message → deliver *and* flood, fragment → reassemble then re-enter, TTL decremented in place, unknown types counted and relayed. `Stats` counters for a single log line |

## Why the key is not the whole frame

Upstream excludes TTL and the RSR flag from the signature precisely so a relay can
decrement the TTL (`docs/research/03` §3.4). The dedup key follows the same rule: it is
built from sender, timestamp, type and a payload hash, so a frame we just forwarded does
not look like a new message when a peer sends it back to us. There is a test for exactly
that (`a_key_derived_from_a_relayed_frame_matches_the_original`).

## Why reassembly does not place chunks by index

`index * chunk_len` only works if you already know the chunk length, and a peer is not
obliged to tell you: iOS sends 469-byte chunks, Android 469, the golden vector 64, and the
last chunk of any set is shorter. Chunks are therefore appended in arrival order, with a
per-index offset and length, and compacted into index order only when the set completes —
into the caller's buffer, so the assemble step costs no extra memory.

The bounds are the point: a peer claiming `total = 60000` gets `Error::TooLarge` before
anything is written, and a fifth concurrent assembly gets `Error::Busy`. Nothing here can
be made to allocate.

## Tests

`cargo +stable test -p bitchat-mesh --target <host>` (what `./dev.sh test` and CI run).
**29 host tests** as of 2026-12-13, counted from the `test result:` line of that run:
5 dedup, 9 node, 8 peer, 7 reassembly. They gate the golden 150-byte frame reassembling
byte-identically from upstream's three fragment payloads (out of order, with a resend in the
middle), a fragmented announce taking the same path as a whole one, the announce whose
sender is not its own key being refused, TTL 1 stopping a frame, and the bounds
(`TooLarge`, `Busy`, eviction, expiry).

## The shape of `node`

`Node::on_frame(buf, now_ms, out) -> Outcome` is a pure function of the frame plus the
node's tables, which is why every rule in it is a host test. The transport (BLE, P3) owns
the loop; this crate never touches a radio or a clock.

Two decisions worth knowing:

- **A public message is delivered *and* relayed.** Flooding is how a mesh reaches peers that
  are not adjacent; dropping after delivery would leave two-hop peers deaf. So `Outcome`
  carries the TTL to forward with alongside the payload for the UI.
- **The TTL is decremented in the caller's buffer**, because the frame that goes out is the
  frame that came in with one byte changed — re-encoding risks a different (equally valid)
  byte string, and the signature covers everything else.

## What is next

`noise` exists now: `crates/bitchat-noise` is the XX handshake and transport
(`Noise_XX_25519_ChaChaPoly_SHA256`, `no_std`, no allocator, 17 host tests). It is **not
wired to this crate yet** — `node` still hands encrypted payloads out as
`Outcome::Encrypted { sender, kind, len }` without a session to open them, and there is no
session table or handshake driver here. That wiring is P5, and it needs the transport (P3)
underneath to be a mesh end to end. Everything below the crypto — framing, dedup, fragments,
peers, relay policy — is host-tested already.
