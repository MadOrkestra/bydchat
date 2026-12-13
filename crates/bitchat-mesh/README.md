# crates/bitchat-mesh

Mesh behaviour above the wire format, below the radio: *have I seen this frame, can I put
these fragments back together, who is this peer, should I relay it*.

`#![no_std]`, no allocator. Every store has a fixed capacity the caller can reason about,
because the board has 520 KB of SRAM, ~320 KB of it usable DRAM, and no PSRAM
(`docs/research/08` §3).

| Module | State |
|---|---|
| `dedup` | upstream's key `<sender>-<timestamp>-<type>-<SHA256(payload)[0:4]>` as one fixed-size `Key` (`sender` 8 bytes, `timestamp` 8, `type` 1, first four bytes of the payload hash); fixed 64-entry table, 300 s window, duplicates counted, evictions counted |
| `reassembly` | fragment sets: 4 concurrent assemblies, 30 s timeout, 1 KB frame ceiling (twice the largest frame a 512-byte GATT value can carry), `index < total` enforced, repeated fragments counted and ignored, chunks compacted into index order on completion |
| `peer` | the announce-derived table: 8 slots, nickname truncated at 24 bytes, keys and capabilities copied in, and the one check that matters — the frame's sender must equal `SHA-256(noise key)[0..8]` or the announce is refused |
| `node` | one frame in, one decision out: dedup, **signature check**, announce → table, leave (`0x03`) → drop the peer, message → deliver *and* flood, fragment → reassemble then re-enter, TTL decremented in place, unknown types counted and relayed. `Stats` counters for a single log line, and `build_announce`/`build_message` produce *signed* frames (`Scratch` carries the two buffers a build needs) |

## Signatures: checked, and never relayed when wrong

An announce is its own trust root — it carries its Ed25519 signing key, so it is verified
against exactly that key — and any other signed frame is verified against the author's key
from the peer table. Three outcomes, and the middle one is the interesting one:

| Case | What happens |
|---|---|
| Signature verifies | the frame is delivered/relayed as usual, `stats.verified` increments |
| Signature present but wrong | **dropped and not relayed** (`Ignored::BadSignature`, `stats.bad_signatures`). Forwarding a forgery is worse than dropping it: a relay is where a forgery would outlive its author |
| Signed, but we hold no key for the sender | accepted and counted (`stats.unverifiable`). Refusing would make first contact after a restart impossible, and the announce that establishes the key is itself unverified until seen |

Unsigned frames are still accepted (upstream does not oblige every type to be signed), but
they never count as verified, so the log distinguishes "trusted" from "tolerated". The
verification preimages are the two `bitchat-proto::signing` defines, and `Node::on_frame`
keeps the signing preimage (`MAX_PREIMAGE_LEN`, ~2 KB) on the stack for them; the firmware
sizes its buffers and task stack accordingly.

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
**45 host tests** as of 2026-12-13, counted from the `test result:` line of that run:
5 dedup, 21 node, 8 peer, 11 reassembly. They gate the golden 150-byte frame reassembling
byte-identically from upstream's three fragment payloads (out of order, with a resend in the
middle), a rebuilt frame producing the same `Outcome` a whole one does — exactly once, with
its signature checked and its TTL decremented once — a rebuilt frame that is itself a
fragment being refused, the announce whose sender is not its own key being refused, TTL 1
stopping a frame, and the bounds (`TooLarge`, `Busy`, eviction, expiry, a chunk or an index
beyond the buffer).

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
