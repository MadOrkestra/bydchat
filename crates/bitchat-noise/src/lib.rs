//! Noise XX for bitchat: `Noise_XX_25519_ChaChaPoly_SHA256`.
//!
//! `#![no_std]`, no allocator, no `rand`: secrets come in as bytes, messages are
//! written to caller-owned buffers, and every failure is a typed [`Error`]. The crate
//! implements Noise spec §5.3's **XX** pattern with the cipher suite bitchat announces
//! in its protocol name:
//!
//! ```text
//! XX:
//!   -> e
//!   <- e, ee, s, es
//!   -> s, se
//! ```
//!
//! # What is implemented
//!
//! - **The primitives** (§4.1 ciphers, §4.2 hash/HKDF): X25519 DH, ChaCha20-Poly1305 AEAD, SHA-256, HMAC-SHA256
//!   and HKDF. HMAC is written over `sha2` here rather than pulling in another crate
//!   (the board has no allocator and every construction is fixed-size).
//! - **The symmetric state** (§5.2): `InitializeSymmetric`, `MixHash`, `MixKey`,
//!   `EncryptAndHash`, `DecryptAndHash`, `Split`, with the 96-bit ChaChaPoly nonce laid
//!   out as 4 zero bytes followed by a little-endian `u64` counter (§12.3).
//! - **The XX handshake** (§5.3), role-symmetric: one [`HandshakeState`] for both
//!   sides, with `write_message` / `read_message` on fixed-size buffers and a caller
//!   supplied prologue mixed per §9.2.
//! - **The transport** (§5.2/§9.3): `Split()` yields the two directional keys; each
//!   direction carries its own nonce counter and supports associated data. Two wire
//!   formats are provided: [`Transport::new`] is the bare spec (implicit nonce, what
//!   the official vectors use) and `HandshakeState::into_transport_bitchat` gives the
//!   bitchat format a stock app speaks — every `0x11` payload is
//!   `[4-byte big-endian nonce][ciphertext][16-byte tag]` with empty AD and a 1024-
//!   message sliding replay window on receive (upstream `NoiseCipherState` with
//!   `useExtractedNonce: true`; `NoiseSecurityConstants.transportCiphertextOverhead
//!   == 20`). The handshake itself is plain XX in both cases.
//! - **Nonce discipline**: the receive counter only advances after a
//!   successful AEAD check, so a forged or replayed ciphertext is rejected without
//!   desynchronising the session.
//! - **Degenerate-DH rejection** (RFC 7748 §6.1, Noise §12.1): an all-zero X25519
//!   output is [`Error::DegenerateDh`], never mixed into a chaining key.
//!
//! # What is deliberately not implemented
//!
//! - **PSK modes** (`XXpsk0`–`XXpsk3`, `MixKeyAndHash`, `psk_token` handling). bitchat's
//!   XX is plain: `NoiseEncryptionService` passes no PSKs, and the vector fixtures
//!   carry `init_psks: []`.
//! - **Rekeying** (the spec's `Rekey` / `REKEY()` and "rekey after N messages"). At the
//!   2^64 - 1 nonce limit this crate returns [`Error::NonceExhausted`]; the caller is
//!   expected to run a new handshake. In practice a re-handshake is what bitchat does
//!   when a session desynchronises.
//! - **Every other handshake pattern** (N, K, X, IK, NK, KK, IKpsk2, fallback patterns,
//!   `Noise Pipes`). XX only — it is what both bitchat ends speak.
//! - **Signatures and identity binding.** XX authenticates the static X25519 keys by
//!   encrypting them; Ed25519 signing of public packets is a separate concern in this
//!   port and is not part of this crate.
//! - **Session management.** Peer tables, replay windows across sessions, rekey
//!   triggers, timeouts and handshake retransmission belong to the mesh engine. This
//!   crate holds one handshake / one transport at a time and nothing else.
//! - **Zeroization of this crate's own transcript state** (`h`, `ck`, the split keys).
//!   `x25519-dalek` is built with `zeroize`, so the static and ephemeral *secrets* are
//!   wiped when the [`HandshakeState`] is dropped.
//! - **bitchat's handshake framing.** The `noiseHandshake` packet (type `0x10`, then
//!   the length-prefixed frame body) is `bitchat-proto`'s job. This crate produces and
//!   consumes exactly the bare Noise message bytes that frame carries — no type byte,
//!   no length prefix, no padding, no payload type tagging.
//!
//! # Spec revision and deviations
//!
//! Followed: **The Noise Protocol Framework, revision 34 (2018-07-11)**,
//! <https://noiseprotocol.org/noise.html>. Consulted 2026-12-13. Test vectors come from
//! the community suites that upstream bitchat also tests against — cacophony
//! (<https://github.com/haskell-cryptography/cacophony>) and snow
//! (<https://github.com/mcginty/snow>) — as embedded in
//! `permissionlesstech/bitchat`'s test resources; they are reproduced verbatim in
//! `tests/vectors.rs` with their handshake hashes and transport ciphertexts.
//!
//! Deliberate deviations, all additive or interoperability-preserving:
//!
//! 1. **The prologue is mixed unconditionally**, including when empty. §9.2 says
//!    `MixHash(prologue)` without a conditional, and bitchat's Swift
//!    `NoiseHandshakeState` does the same; both ends agree either way, but this is the
//!    choice that matches the reference application.
//! 2. **Transport AEAD takes associated data.** Noise's `EncryptWithAd` already has an
//!    `ad` parameter; standard transport framing passes empty bytes, which is what the
//!    vectors exercise. Passing `&[]` reproduces the spec exactly.
//! 3. **The ephemeral secret is injected, not generated** (`set_ephemeral`), because
//!    `x25519-dalek` is built without `rand`. On the board, `esp-hal`'s TRNG supplies
//!    the 32 bytes; on the host, tests use fixed values (that is also how the official
//!    vectors are reproducible at all).
//! 4. **bitchat's transport framing** (not a Noise-spec feature): upstream's
//!    `NoiseCipherState` runs its post-handshake ciphers with `useExtractedNonce`,
//!    so a `0x11` payload is `[4-byte BE nonce][ciphertext][tag]`. Implemented as
//!    [`HandshakeState::into_transport_bitchat`]; `into_transport` keeps the spec
//!    framing for the official vectors.
//!
//! # Tested
//!
//! Host tests (`cargo test --target aarch64-unknown-linux-gnu`) cover a full XX run
//! with matching transport keys, transport AEAD with associated data (tamper, wrong AD,
//! replay), prologue mismatch rejection, malformed/short messages, and the exact three
//! handshake message lengths XX implies for this suite: 32, 96 and 64 bytes with empty
//! payloads (see [`XX_OVERHEAD`] for the arithmetic). `tests/vectors.rs` additionally
//! reproduces two official XX transcripts byte-for-byte, including their transport
//! messages and handshake hash.

#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

// Unit tests run on the host, where an allocator exists; the crate itself stays
// `no_std`, which the xtensa build enforces.
#[cfg(test)]
extern crate std;

mod error;
mod handshake;
mod primitives;
mod symmetric;
mod transport;

pub use error::Error;
pub use handshake::{HandshakeState, PROTOCOL_NAME, Role, XX_OVERHEAD};
pub use primitives::x25519_public;
pub use transport::{
    BITCHAT_TRANSPORT_OVERHEAD, EXTRACTED_NONCE_LEN, TRANSPORT_NONCE_LEN, Transport,
};

/// Length of each key produced by `Split()`, and of the AEAD's keys.
pub const TRANSPORT_KEY_LEN: usize = 32;

/// Length of the ChaCha20-Poly1305 authentication tag: the overhead every encrypted
/// token and every transport message carries.
pub const TAG_LEN: usize = 16;

/// Length of an X25519 public key, i.e. of the `e` and `s` tokens before encryption.
pub const DH_LEN: usize = 32;
