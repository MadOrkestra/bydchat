//! Typed errors. Nothing in this crate panics on bytes that came from a radio:
//! every failure path returns one of these variants (`AGENTS.md` §4).

use core::fmt;

/// Every way a handshake or transport operation can fail.
///
/// The variants carry no wire data on purpose: they are meant for `defmt` logs and
/// for a session manager that decides "drop the packet" vs. "restart the handshake".
/// Authentication failures (tampering, wrong associated data, replay, wrong key) all
/// collapse into [`Error::DecryptFailed`] so that callers cannot turn the error into
/// a decryption oracle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The caller asked this side to write when the peer owns the next message, or to
    /// read when it is this side's turn to write (see the XX pattern order).
    NotYourTurn,
    /// The handshake already produced its last message; use the [`Transport`] instead.
    ///
    /// [`Transport`]: crate::Transport
    HandshakeComplete,
    /// The handshake is still in flight, so no transport keys exist yet.
    HandshakeIncomplete,
    /// The message does not match the token the XX pattern expects at this step
    /// (too short, or a decrypted static key of the wrong length).
    UnexpectedMessage,
    /// The destination buffer cannot hold the message or the decrypted payload.
    BufferTooSmall,
    /// A message that writes the `e` token was requested without supplying the
    /// ephemeral secret first (see [`HandshakeState::set_ephemeral`]).
    ///
    /// [`HandshakeState::set_ephemeral`]: crate::HandshakeState::set_ephemeral
    MissingEphemeral,
    /// An X25519 exchange produced the all-zero shared secret (low-order public key).
    /// RFC 7748 §6.1 and the Noise spec require rejecting it.
    DegenerateDh,
    /// AEAD authentication failed: the ciphertext, the associated data (for handshake
    /// messages the handshake hash), the key or the nonce did not match.
    ///
    /// A replayed transport message lands here as well: the receive nonce has already
    /// advanced past the one the message was sealed with.
    DecryptFailed,
    /// The AEAD rejected the encryption request (message larger than the cipher's
    /// limit, i.e. far beyond any buffer this crate will ever be handed).
    EncryptFailed,
    /// The 64-bit per-direction nonce counter is exhausted (2^64 - 1 messages), the
    /// Noise spec's hard limit. Rekeying is not implemented, so the session must be
    /// re-handshaked.
    NonceExhausted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::NotYourTurn => "wrong turn for this role",
            Self::HandshakeComplete => "handshake is already complete",
            Self::HandshakeIncomplete => "handshake is not complete yet",
            Self::UnexpectedMessage => "message does not match the XX pattern",
            Self::BufferTooSmall => "destination buffer too small",
            Self::MissingEphemeral => "no ephemeral key set",
            Self::DegenerateDh => "X25519 produced an all-zero shared secret",
            Self::DecryptFailed => "AEAD authentication failed",
            Self::EncryptFailed => "AEAD encryption failed",
            Self::NonceExhausted => "nonce counter exhausted",
        };
        f.write_str(text)
    }
}

impl core::error::Error for Error {}
