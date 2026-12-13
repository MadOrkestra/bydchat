# bitchat-noise

`#![no_std]`, allocation-free implementation of the Noise XX handshake and transport
that bitchat uses for private messages: **`Noise_XX_25519_ChaChaPoly_SHA256`**.

- `HandshakeState` — the three XX messages (`-> e ; <- e, ee, s, es ; -> s, se`) with a
  caller-supplied prologue and ephemeral secret. `write_message` / `read_message` work
  on fixed-size caller buffers; a rejected message leaves the state untouched.
- `Transport` — `Split()`'s two directional ChaCha20-Poly1305 keys, one implicit nonce
  counter each, associated data supported, replays rejected.
- `Error` — typed failures only. No `panic!`/`unwrap` on bytes that came from a radio.

Out of scope (see the crate docs in `src/lib.rs`): PSK modes, rekeying, other handshake
patterns, Ed25519 signing, session management, and bitchat's handshake *framing* (the
`noiseHandshake` type byte and length prefix, which belong to `bitchat-proto`).

## Spec

The Noise Protocol Framework, revision 34 (2018-07-11),
<https://noiseprotocol.org/noise.html>.

## Tested on the host

The crate is a workspace member, but the workspace defaults to `firmware` and
`.cargo/config.toml` pins the Xtensa target, so both the package and the host triple have
to be named:

```
export PATH=/opt/cargo/bin:$PATH RUSTUP_TOOLCHAIN=stable CARGO_TARGET_DIR=/tmp/agent-noise-target
cargo +stable test -p bitchat-noise --target <host triple>
cargo +stable clippy -p bitchat-noise --all-targets --target <host triple> -- -D warnings
```

**17 host tests** as of 2026-12-13, summed from the `test result:` lines: 5 unit tests in
`src/primitives.rs` (AEAD round trip, HKDF, HMAC against RFC 4231, nonce layout, degenerate
DH), 10 in `tests/xx.rs`, 2 in `tests/vectors.rs`. `./dev.sh test` and CI's *host* job run
the same command; CI was green at `6dbe968` (2026-12-13).

`tests/xx.rs` covers a complete XX run with matching transport keys, transport AEAD with
associated data (tamper / wrong AD / replay), prologue mismatch, turn and lifecycle
enforcement, short messages, small buffers, and pseudo-random wire bytes. `tests/vectors.rs`
reproduces the cacophony and snow `Noise_XX_25519_ChaChaPoly_SHA256` transcripts byte for
byte — the two suites upstream bitchat embeds in `bitchatTests/Noise/NoiseTestVectors.json`
— including their `handshake_hash` and transport messages.

No-payload XX message lengths for this suite are **32, 96 and 64 bytes** (see
`XX_OVERHEAD` in `src/handshake.rs` for the arithmetic).

The library also builds for the board target without `std` or an allocator:

```
cargo +esp build -p bitchat-noise --target xtensa-esp32-none-elf -Z build-std=core
```

## Where it is wired in — and not

The crate is a **workspace member** (root `Cargo.toml`, with `firmware`, `cyd-board`,
`bitchat-proto` and `bitchat-mesh`) and `#![forbid(unsafe_code)]`.

What it is not: connected to anything. No firmware binary links it, `bitchat-mesh`'s node
still hands encrypted payloads out (`Outcome::Encrypted`) with no session to open them, and
`bitchat-proto` has no `noiseHandshake` packet (`0x10`) yet — only the inner-type table.
That wiring, plus the statics (X25519 identity persisted in NVS, Ed25519 signatures over
public frames, the announce build/parse path), is the rest of P5; `docs/STATUS.md` §4
decision 1 is the place where the `snow`-vs-hand-rolled choice is recorded, and the
hand-rolled crate is now the thing that exists.

Ephemeral keys are injected by the caller (`set_ephemeral`), never generated here: the TRNG
is firmware's business, which is what keeps this crate free of `rand`.
