//! One established Noise session: decrypt what arrives, seal what leaves.
//!
//! A [`Session`] exists only *after* XX has completed — the handshake itself is driven by
//! [`crate::node::Node`], which owns the three-message exchange and the ephemeral secrets.
//! Keeping the two apart is deliberate: the handshake is stateful and short-lived, the
//! session is stateless apart from its two nonce counters and lives as long as the link.
//!
//! Associated data: bitchat's `NoiseEncryptionService` calls `encrypt`/`decrypt` with no
//! additional data, and the reference implementation's vectors reproduce with empty AD. The
//! API takes it as a parameter anyway, because binding the peer ID here is the obvious
//! hardening step **if** a real peer ever sends non-empty AD — that is UNVERIFIED against a
//! stock client and is recorded as such in `docs/STATUS.md`.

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
}

impl Session {
    /// Wrap the transport `Split()` produced for `remote_static`.
    pub fn new(remote_static: [u8; 32], transport: Transport) -> Self {
        Self {
            remote_static,
            peer: bitchat_proto::peer_id::peer_id(&remote_static),
            transport,
        }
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

    /// Encrypt `plaintext` for the peer. `out` receives `ciphertext || tag`.
    pub fn seal(&mut self, plaintext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        if out.len() < Transport::ciphertext_len(plaintext.len()) {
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
