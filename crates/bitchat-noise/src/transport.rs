//! The post-handshake transport: two independent cipher states from `Split()`.
//!
//! Each direction has its own key and its own nonce counter, so there is no
//! initiator/responder asymmetry left once the handshake finished.

use crate::Error;
use crate::primitives::{KEY_LEN, NONCE_LEN, TAG_LEN, aead_decrypt, aead_encrypt, nonce_bytes};

/// One direction of an established session.
struct CipherState {
    key: [u8; KEY_LEN],
    nonce: u64,
}

impl CipherState {
    fn new(key: [u8; KEY_LEN]) -> Self {
        Self { key, nonce: 0 }
    }

    fn encrypt(&mut self, plaintext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let nonce = nonce_bytes(self.nonce);
        let written = aead_encrypt(&self.key, &nonce, ad, plaintext, out)?;
        self.bump_nonce()?;
        Ok(written)
    }

    fn decrypt(&mut self, ciphertext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let nonce = nonce_bytes(self.nonce);
        let written = aead_decrypt(&self.key, &nonce, ad, ciphertext, out)?;
        self.bump_nonce()?;
        Ok(written)
    }

    fn bump_nonce(&mut self) -> Result<(), Error> {
        self.nonce = self.nonce.checked_add(1).ok_or(Error::NonceExhausted)?;
        Ok(())
    }
}

/// An established Noise session: `Split()`'s two cipher keys, one per direction.
///
/// Nonces start at zero on both sides and are implicit — they are never on the wire.
/// That is what makes a replayed ciphertext fail: the receiver's counter has already
/// moved past the nonce the message was sealed with.
pub struct Transport {
    send: CipherState,
    recv: CipherState,
}

impl Transport {
    pub(crate) fn new(send_key: [u8; KEY_LEN], recv_key: [u8; KEY_LEN]) -> Self {
        Self {
            send: CipherState::new(send_key),
            recv: CipherState::new(recv_key),
        }
    }

    /// Encrypts `plaintext` with the send key and the current send nonce, bound to
    /// `ad`. Writes `ciphertext || tag` to `out` and returns its length.
    ///
    /// Noise's `SendCipherState.EncryptWithAd` has exactly this signature; plain Noise
    /// transport framing passes empty associated data, which reproduces the official
    /// vectors byte-for-byte (`tests/vectors.rs`). bitchat may bind session metadata
    /// here instead.
    pub fn encrypt(&mut self, plaintext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        self.send.encrypt(plaintext, ad, out)
    }

    /// Decrypts `ciphertext` (`ciphertext || tag`) with the receive key and current
    /// receive nonce, verifying `ad`. The plaintext is copied to `out` and its length
    /// returned. A wrong key, a wrong `ad`, a tampered ciphertext or a replayed
    /// ciphertext all return [`Error::DecryptFailed`], and the receive nonce does not
    /// advance on failure.
    pub fn decrypt(
        &mut self,
        ciphertext: &[u8],
        ad: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        self.recv.decrypt(ciphertext, ad, out)
    }

    /// Length of the ciphertext for a given plaintext length (`plaintext + 16`).
    pub fn ciphertext_len(plaintext_len: usize) -> usize {
        plaintext_len + TAG_LEN
    }

    /// Next send nonce. Diagnostics and tests only.
    pub fn send_nonce(&self) -> u64 {
        self.send.nonce
    }

    /// Next receive nonce. Diagnostics and tests only.
    pub fn recv_nonce(&self) -> u64 {
        self.recv.nonce
    }

    /// The send key produced by `Split()`. Exposed for tests that prove both ends
    /// derived the same keys; the mesh has no reason to read it.
    pub fn send_key(&self) -> &[u8; KEY_LEN] {
        &self.send.key
    }

    /// The receive key produced by `Split()`. See [`send_key`](Self::send_key).
    pub fn recv_key(&self) -> &[u8; KEY_LEN] {
        &self.recv.key
    }
}

/// Length of one ChaCha20-Poly1305 nonce, kept public for buffer arithmetic.
pub const TRANSPORT_NONCE_LEN: usize = NONCE_LEN;
