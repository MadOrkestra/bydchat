# crates/bitchat-node

The glue: **identity, Noise sessions, and the frames that carry them.** This is the crate
that turns three proven components into a conversation.

| Crate | Question it answers |
|---|---|
| `bitchat-proto` | *what bytes are these?* |
| `bitchat-noise` | *can these two talk privately?* |
| `bitchat-mesh` | *who is this, and should I relay it?* |
| **`bitchat-node`** | *do all three, in the order the protocol needs, for one frame at a time* |

`#![no_std]`, no allocator, no RNG, no clock of its own: secrets arrive as bytes, time
arrives as `now_ms`, and every output is written into a buffer the caller owns.

| Module | State |
|---|---|
| `identity` | the node's long-term identity: X25519 static secret + Ed25519 seed + nickname. Derives the two public keys an announce states and the peer ID (`SHA-256(x25519 public)[0..8]`) that everything else keys on. Nicknames are truncated on a character boundary |
| `session` | one established Noise session: `seal` / `open` with the split keys, and the peer ID derived from the static key XX authenticated — the only identity worth trusting, because the peer proved it holds the private half |
| `node` | the frame router: `0x01` announce → mesh (id + signature check), `0x10` handshake → one XX step, `0x11` encrypted → session decrypt → inner type, `0x02`/`0x03`/`0x20`/other → mesh. Two handshake slots (one outgoing, one incoming), four sessions |

## The frame flow

```text
  received frame
     │  frame::decode
     ├─ 0x01 announce ───────────────► mesh: id + signature check, peer table, relay
     ├─ 0x10 handshake ──────────────► handshake slot ──► Split() ──► Session
     ├─ 0x11 encrypted ──────────────► Session::open ──► inner type + body
     └─ 0x02 / 0x03 / 0x20 / other ──► mesh: deliver, relay or drop
```

`Node::on_frame` returns one `Event` — `Peer`, `Public`, `Private`, `Relay`, `Handshake`,
`Left`, `Unusable`, `Ignored` — so a transport acts on a decision instead of re-reading
state. Payloads stay where they already are: a public message's bytes remain in the buffer
that was passed in (the mesh left them there), a decrypted inner body is copied into `out`
so a UI gets it without knowing the envelope.

## What the handshake actually does

XX is three messages, and the node is symmetric — either side may dial, and either side
answers:

| Message | Initiator | Responder |
|---|---|---|
| 1 | `-> e` | (receives, dials back with) |
| 2 | `<- e, ee, s, es` | sends it, keeps the pending state |
| 3 | `-> s, se` — and now has a session | receives it, now has a session |

`begin_handshake` needs an ephemeral secret from the caller; `on_frame` takes one too,
because answering message 1 needs this side's ephemeral. Both are 32 bytes of CSPRNG
output on the board and fixed bytes in a test, which is what makes the whole crate
deterministic off-target.

A handshake frame is *addressed* (`recipient` set), so a relay treats it as private rather
than public, and its payload is the raw Noise message with no inner type byte
(`docs/research/03` §3.6).

## What the loopback test proves

`tests/loopback.rs` runs two nodes against each other through plain buffers — no radio, no
threads, no clock:

- XX completes in three messages and **both** sides end up with a session;
- the session's peer ID equals the ID the *announce* derives, which is the invariant the
  mesh keys peers on;
- an inner private message round-trips in both directions (so the split keys are the right
  way round);
- a tampered ciphertext is refused **and the receive nonce does not advance** — a forgery
  cannot desynchronise a session, which is exactly what the AEAD counter discipline buys;
- a frame that was sealed but never delivered *does* desynchronise the two ends, and the
  recovery is a new handshake, which the test performs and then uses (the new session
  supersedes the old one rather than piling up);
- a private message with no session is `Error::NoSession`, and an encrypted frame arriving
  with no session is `Event::Unusable` — never a panic, never a misread;
- an announce travels through the node into the mesh layer, signature verified.

## What is still missing (deliberately)

- **The BLE transport.** `p3` proves advertising + scanning + one link and an ATT MTU of
  251; this crate is what that transport will feed. Nothing here knows about GATT.
- **Persistence.** The two secrets are `Identity` fields; NVS is the next step, so for now
  they are injected.
- **Fragmentation of outgoing frames.** Incoming fragments are handled (the mesh
  reassembles), but a payload larger than one frame is not yet split on the way out.
- **Timers.** Handshake retransmission, peer expiry and rekey thresholds stay with the
  caller: `on_frame` takes `now_ms` and does nothing with the clock itself.
- **Association data.** Sessions use empty AD, which is what the reference implementation
  and its vectors do. Binding the peer ID into the AD is the obvious hardening step and is
  UNVERIFIED against a stock client, so it is not on by default.

## Tests

`cargo +stable test -p bitchat-node --target <host>` — **8 host tests** as of 2026-12-13:
4 in `identity`, 4 in `tests/loopback.rs`.
