# crates/bitchat-mesh

Mesh behaviour above the wire format, below the radio: *have I seen this frame, can I put
these fragments back together, who is this peer, should I relay it*.

`#![no_std]`, no allocator. Every store has a fixed capacity the caller can reason about,
because the board has 512 KB of DRAM and no PSRAM (`docs/research/08` §3).

| Module | State |
|---|---|
| `dedup` | upstream's key `<sender>-<timestamp>-<type>-<SHA256(payload)[0:4]>` as a 16-byte struct; fixed 64-entry table, 300 s window, duplicates counted, evictions counted |
| `reassembly` | fragment sets: 4 concurrent assemblies, 30 s timeout, 4 KB frame ceiling, `index < total` enforced, repeated fragments counted and ignored, chunks compacted into index order on completion |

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

`cargo +stable test -p bitchat-mesh --target <host>` — 12 tests, including the golden
150-byte frame reassembling byte-identically from upstream's three fragment payloads, out
of order, with a resend in the middle.

## What is next

`peer`: the announce-derived peer table (nickname, Noise key, signing key, capabilities,
last seen) keyed by the 8-byte IDs `bitchat-proto::peer_id` derives, then `node`, which is
the state machine that ties the three together and answers "relay this or drop it".
