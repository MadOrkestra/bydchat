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

```
export PATH=/opt/cargo/bin:$PATH RUSTUP_TOOLCHAIN=stable CARGO_TARGET_DIR=/tmp/agent-noise-target
cargo +stable test --target aarch64-unknown-linux-gnu
cargo +stable clippy --all-targets --target aarch64-unknown-linux-gnu -- -D warnings
```

`tests/xx.rs` covers a complete XX run with matching transport keys, transport AEAD with
associated data (tamper / wrong AD / replay), prologue mismatch, turn and lifecycle
enforcement, short messages, small buffers, and pseudo-random wire bytes. `tests/vectors.rs`
reproduces the cacophony and snow `Noise_XX_25519_ChaChaPoly_SHA256` transcripts byte for
byte, including their `handshake_hash` and transport messages.

No-payload XX message lengths for this suite are **32, 96 and 64 bytes** (see
`XX_OVERHEAD` in `src/handshake.rs` for the arithmetic).

The library also builds for the board target without `std` or an allocator:

```
cargo +esp build --target xtensa-esp32-none-elf -Z build-std=core
```

## Not yet a workspace member

The crate is a standalone package; adding it to the root `Cargo.toml`'s `members` is a
separate step. Cargo refuses to build a package that sits inside a workspace directory
without being listed, so until it is registered, build it through a mirror or after
registration.
