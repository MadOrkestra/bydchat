//! One established Noise session: decrypt what arrives, seal what leaves.
//!
//! A [`Session`] exists only *after* XX has completed — the handshake itself is driven by
//! [`crate::node::Node`], which owns the three-message exchange and the ephemeral secrets.
//! Keeping the two apart is deliberate: the handshake is stateful and short-lived, the
//! session is stateless apart from its two nonce counters and lives as long as the link.
//!
//! Wire format: bitchat's stock app builds its post-handshake ciphers with
//! `useExtractedNonce: true` (upstream `NoiseSession.completeHandshake` →
//! `getTransportCiphers(useExtractedNonce: true)`, `bitchat/Noise/NoiseSession.swift:127`
//! at pinned commit `669d5ea1`, also in released tag `v2.2.1`), so every `0x11` payload is
//! `[4-byte big-endian nonce][ciphertext][16-byte tag]` — 20 bytes of overhead — and the
//! receiver reads the nonce from the payload behind a 1024-message replay window. The
//! associated data is empty: `NoiseSession.encrypt`/`decrypt` never pass any (verified
//! against the same source). The API still takes `ad` as a parameter so a future peer
//! that binds session metadata here can be accommodated without an API break.

use bitchat_noise::Transport;
use bitchat_proto::peer_id::PEER_ID_LEN;

/// Why a session operation failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The Noise layer rejected the bytes (bad tag, replayed nonce, wrong AD).
    Noise(bitchat_noise::Error),
    /// The plaintext does not start with an inner type byte.
    Inner(bitchat_proto::inner::Error),
    /// The caller's buffer cannot hold the result.
    BufferTooSmall,
    /// No session for that peer (yet).
    NoSession,
    /// The fixed session table has no free slot.
    TableFull,
    /// The frame was well-formed but not something this layer handles.
    NotForUs,
    /// An XX handshake with this peer is already in flight (#100): a second initiation
    /// would overwrite the half-open state and the two sides would never converge. Retry
    /// once the in-flight window passes or the handshake completes.
    HandshakeInFlight,
}

impl From<bitchat_noise::Error> for Error {
    fn from(e: bitchat_noise::Error) -> Self {
        Error::Noise(e)
    }
}

impl From<bitchat_proto::inner::Error> for Error {
    fn from(e: bitchat_proto::inner::Error) -> Self {
        Error::Inner(e)
    }
}

/// An established session with one peer.
pub struct Session {
    remote_static: [u8; 32],
    peer: [u8; PEER_ID_LEN],
    transport: Transport,
    /// Wall clock when the handshake completed, stamped by the adopter (#100): a decrypt
    /// failure on a *young* session is an in-flight straggler from the previous epoch —
    /// the frame goes, the session stays. On an old session the same failure means the
    /// peer's epoch really changed and the session must be dropped and re-handshaked.
    established_at: u64,
    /// Monotonic clock of the last successful seal or open — what "stalest" means for the
    /// session table's eviction (#76). `0` until the first use after establishment.
    last_used_ms: u64,
}

impl Session {
    /// Wrap the transport `Split()` produced for `remote_static`.
    pub fn new(remote_static: [u8; 32], transport: Transport) -> Self {
        Self {
            remote_static,
            peer: bitchat_proto::peer_id::peer_id(&remote_static),
            transport,
            established_at: 0,
            last_used_ms: 0,
        }
    }

    /// Stamp when this session was established (#100); `0` = never (unknown age).
    pub fn stamp_established(&mut self, now_ms: u64) {
        self.established_at = now_ms;
    }

    /// When the handshake completed; `0` = unknown.
    pub fn established_at(&self) -> u64 {
        self.established_at
    }

    /// The peer's X25519 static public key, as authenticated by the handshake.
    pub fn remote_static(&self) -> [u8; 32] {
        self.remote_static
    }

    /// The peer ID derived from that key — the only identity worth trusting here, because
    /// XX proved the peer holds the private half.
    pub fn peer_id(&self) -> [u8; PEER_ID_LEN] {
        self.peer
    }

    /// Encrypt `plaintext` for the peer. `out` receives `[nonce BE][ciphertext || tag]`
    /// (the bitchat transport format), `len` bytes of it.
    pub fn seal(&mut self, plaintext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        if out.len() < self.transport.ciphertext_len(plaintext.len()) {
            return Err(Error::BufferTooSmall);
        }
        Ok(self.transport.encrypt(plaintext, ad, out)?)
    }

    /// Decrypt a payload from the peer into `out`, returning the plaintext length.
    ///
    /// The receive nonce only advances when the AEAD check succeeds, so a forged payload
    /// leaves the session usable — the noise crate guarantees that, and the test here pins
    /// it because a desynchronised counter would silently drop every later message.
    pub fn open(&mut self, ciphertext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        Ok(self.transport.decrypt(ciphertext, ad, out)?)
    }

    /// Stamp the session as used at monotonic `now_ms` (#76) — the node calls this after
    /// every successful seal/open it knows the clock for; the session itself cannot (its
    /// caller owns the clock). `stamp_established` seeds the floor so a session that has
    /// never carried traffic still has an eviction age.
    pub fn stamp_used(&mut self, now_ms: u64) {
        self.last_used_ms = now_ms.max(self.last_used_ms);
    }

    /// The monotonic clock of the last use, or establishment when never used (#76).
    pub fn last_used(&self) -> u64 {
        if self.last_used_ms != 0 {
            self.last_used_ms
        } else {
            self.established_at
        }
    }

    /// Next nonce each way. Diagnostics and tests only.
    pub fn nonces(&self) -> (u64, u64) {
        (self.transport.send_nonce(), self.transport.recv_nonce())
    }
}

impl core::fmt::Debug for Session {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (send, recv) = self.nonces();
        f.debug_struct("Session")
            .field("peer", &self.peer)
            .field("send_nonce", &send)
            .field("recv_nonce", &recv)
            .finish()
    }
}
