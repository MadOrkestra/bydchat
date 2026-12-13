//! The post-handshake transport: two independent cipher states from `Split()`.
//!
//! Each direction has its own key, so there is no initiator/responder asymmetry left
//! once the handshake finished. Two wire formats exist:
//!
//! - **Spec transport** ([`Transport::new`]): the nonce is the implicit per-direction
//!   counter, never on the wire; the message is `ciphertext || tag`. This is what the
//!   official Noise vectors (cacophony/snow, reproduced in `tests/vectors.rs`)
//!   exercise.
//! - **bitchat transport** ([`Transport::new_bitchat`]): what a stock bitchat app
//!   actually sends inside a `0x11` (`noiseEncrypted`) frame. Upstream builds its
//!   post-handshake ciphers with `useExtractedNonce: true`
//!   (`bitchat/Noise/NoiseSession.swift` `completeHandshake` →
//!   `getTransportCiphers(useExtractedNonce: true)` at pinned commit `669d5ea1`,
//!   also in released tag `v2.2.1`), so every message is
//!   `[4-byte big-endian nonce][ciphertext][16-byte tag]` — 20 bytes of overhead, which
//!   upstream `NoiseSecurityConstants.transportCiphertextOverhead` states outright —
//!   and the *receiver* reads the nonce from the payload instead of using its own
//!   counter, keeping a 1024-message sliding replay window
//!   (`NoiseCipherState.extractNonceFromCiphertextPayload` / `isValidNonce`). The
//!   associated data is empty in both modes: `NoiseSession.encrypt`/`decrypt` call
//!   the cipher without `associatedData`.

use crate::Error;
use crate::primitives::{KEY_LEN, NONCE_LEN, TAG_LEN, aead_decrypt, aead_encrypt, nonce_bytes};

/// Length of the big-endian nonce prefix bitchat puts in front of every transport
/// ciphertext (`NoiseCipherState.NONCE_SIZE_BYTES`).
pub const EXTRACTED_NONCE_LEN: usize = 4;

/// Total per-message overhead of the bitchat transport format: the extracted nonce
/// plus the Poly1305 tag (`NoiseSecurityConstants.transportCiphertextOverhead == 20`).
pub const BITCHAT_TRANSPORT_OVERHEAD: usize = EXTRACTED_NONCE_LEN + TAG_LEN;

/// Size of the sliding replay window in messages (`NoiseCipherState.REPLAY_WINDOW_SIZE`).
const REPLAY_WINDOW: u64 = 1024;

/// One direction of an established session.
struct CipherState {
    key: [u8; KEY_LEN],
    nonce: u64,
    /// bitchat mode: the nonce travels on the wire as a 4-byte big-endian prefix and
    /// the receiver keeps a replay window instead of relying on its own counter.
    extracted: bool,
    /// WireGuard-style ring for the replay window: word `(n >> 6) & 31`, bit `n & 63`.
    /// Only meaningful when `extracted` is set.
    highest_received: u64,
    replay_ring: [u64; 32],
}

impl CipherState {
    fn new(key: [u8; KEY_LEN], extracted: bool) -> Self {
        Self {
            key,
            nonce: 0,
            extracted,
            highest_received: 0,
            replay_ring: [0; 32],
        }
    }

    fn encrypt(&mut self, plaintext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        // The wire nonce is 32 bits, so the counter may not pass u32::MAX - 1
        // (upstream: `guard nonce <= UInt64(UInt32.max) - 1`).
        if self.extracted && self.nonce > u64::from(u32::MAX) - 1 {
            return Err(Error::NonceExhausted);
        }
        let nonce = nonce_bytes(self.nonce);
        let prefix = if self.extracted {
            EXTRACTED_NONCE_LEN
        } else {
            0
        };
        if out.len() < prefix + plaintext.len() + TAG_LEN {
            return Err(Error::BufferTooSmall);
        }
        if self.extracted {
            let n = self.nonce as u32;
            out[0] = (n >> 24) as u8;
            out[1] = (n >> 16) as u8;
            out[2] = (n >> 8) as u8;
            out[3] = n as u8;
        }
        let written = aead_encrypt(&self.key, &nonce, ad, plaintext, &mut out[prefix..])?;
        self.bump_nonce()?;
        Ok(prefix + written)
    }

    fn decrypt(&mut self, ciphertext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        if self.extracted {
            // [4-byte BE nonce][ciphertext][16-byte tag]; the nonce comes from the
            // payload, so out-of-order delivery decrypts fine and a replay is caught
            // by the window, not by a desynchronised counter.
            if ciphertext.len() < EXTRACTED_NONCE_LEN + TAG_LEN {
                return Err(Error::DecryptFailed);
            }
            let n = (u64::from(ciphertext[0]) << 24)
                | (u64::from(ciphertext[1]) << 16)
                | (u64::from(ciphertext[2]) << 8)
                | u64::from(ciphertext[3]);
            if !self.is_valid_nonce(n) {
                return Err(Error::DecryptFailed);
            }
            let nonce = nonce_bytes(n);
            let written = aead_decrypt(
                &self.key,
                &nonce,
                ad,
                &ciphertext[EXTRACTED_NONCE_LEN..],
                out,
            )?;
            self.mark_nonce_seen(n);
            self.bump_nonce()?;
            Ok(written)
        } else {
            let nonce = nonce_bytes(self.nonce);
            let written = aead_decrypt(&self.key, &nonce, ad, ciphertext, out)?;
            self.bump_nonce()?;
            Ok(written)
        }
    }

    /// BCH-01-010 in upstream: the replay window is only marked *after* the AEAD check
    /// passed, so a forged payload cannot burn a nonce.
    fn is_valid_nonce(&self, n: u64) -> bool {
        if self.highest_received >= REPLAY_WINDOW
            && n <= self.highest_received.wrapping_sub(REPLAY_WINDOW)
        {
            return false; // too old, outside the window
        }
        if n > self.highest_received {
            return true; // always accept newer nonces
        }
        let word = ((n >> 6) & 31) as usize;
        let bit = 1u64 << (n & 63);
        (self.replay_ring[word] & bit) == 0
    }

    fn mark_nonce_seen(&mut self, n: u64) {
        if n > self.highest_received {
            let old_word = self.highest_received >> 6;
            let new_word = n >> 6;
            let delta = new_word.wrapping_sub(old_word);
            if delta >= 32 {
                self.replay_ring = [0; 32];
            } else {
                let mut w = old_word.wrapping_add(1);
                while w <= new_word {
                    self.replay_ring[(w & 31) as usize] = 0;
                    w = w.wrapping_add(1);
                }
            }
            self.highest_received = n;
            self.replay_ring[(new_word & 31) as usize] |= 1u64 << (n & 63);
        } else if self.highest_received < REPLAY_WINDOW
            || n > self.highest_received.wrapping_sub(REPLAY_WINDOW)
        {
            self.replay_ring[((n >> 6) & 31) as usize] |= 1u64 << (n & 63);
        }
    }

    fn bump_nonce(&mut self) -> Result<(), Error> {
        self.nonce = self.nonce.checked_add(1).ok_or(Error::NonceExhausted)?;
        Ok(())
    }
}

/// An established Noise session: `Split()`'s two cipher keys, one per direction.
///
/// Construct it with [`Transport::new_bitchat`] to speak to a stock bitchat app;
/// [`Transport::new`] reproduces the bare Noise spec (and its official vectors).
pub struct Transport {
    send: CipherState,
    recv: CipherState,
}

impl Transport {
    /// Spec transport: implicit per-direction nonce counters, never on the wire.
    /// A replayed ciphertext fails because the receiver's counter has moved past
    /// the nonce the message was sealed with.
    pub(crate) fn new(send_key: [u8; KEY_LEN], recv_key: [u8; KEY_LEN]) -> Self {
        Self {
            send: CipherState::new(send_key, false),
            recv: CipherState::new(recv_key, false),
        }
    }

    /// bitchat transport: every message is `[4-byte BE nonce][ciphertext][tag]` and the
    /// receive side extracts the nonce from the payload, with a 1024-message sliding
    /// replay window. This is the format a `0x11` frame's payload has on the wire.
    pub(crate) fn new_bitchat(send_key: [u8; KEY_LEN], recv_key: [u8; KEY_LEN]) -> Self {
        Self {
            send: CipherState::new(send_key, true),
            recv: CipherState::new(recv_key, true),
        }
    }

    /// True when this transport uses bitchat's extracted-nonce wire format.
    pub fn is_bitchat(&self) -> bool {
        self.send.extracted
    }

    /// Encrypts `plaintext` with the send key and the current send nonce, bound to
    /// `ad`. In bitchat mode `out` receives `[nonce BE][ciphertext || tag]`; in spec
    /// mode just `ciphertext || tag`. Returns the number of bytes written.
    pub fn encrypt(&mut self, plaintext: &[u8], ad: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        self.send.encrypt(plaintext, ad, out)
    }

    /// Decrypts a transport message with the receive key, verifying `ad`.
    ///
    /// In bitchat mode the nonce is read from the payload's 4-byte prefix and checked
    /// against the replay window; in spec mode the current receive nonce is used. The
    /// receive nonce only advances when the AEAD check succeeds, so a forged payload
    /// leaves the session usable.
    pub fn decrypt(
        &mut self,
        ciphertext: &[u8],
        ad: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        self.recv.decrypt(ciphertext, ad, out)
    }

    /// Length of the transport message for a given plaintext length: `plaintext +
    /// tag`, plus the 4-byte nonce prefix in bitchat mode.
    pub fn ciphertext_len(&self, plaintext_len: usize) -> usize {
        let overhead = if self.send.extracted {
            BITCHAT_TRANSPORT_OVERHEAD
        } else {
            TAG_LEN
        };
        plaintext_len + overhead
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

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> ([u8; KEY_LEN], [u8; KEY_LEN]) {
        let mut a = [0u8; KEY_LEN];
        let mut b = [0u8; KEY_LEN];
        for i in 0..KEY_LEN {
            a[i] = i as u8;
            b[i] = 0xa0 ^ i as u8;
        }
        (a, b)
    }

    #[test]
    fn bitchat_message_is_spec_message_with_a_big_endian_nonce_prefix() {
        let (send, recv) = keys();
        let mut spec = Transport::new(send, recv);
        let mut bc = Transport::new_bitchat(send, recv);
        let mut spec_wire = [0u8; 128];
        let mut bc_wire = [0u8; 128];
        let plain = b"private hello";

        for k in 0..3u64 {
            let ls = spec.encrypt(plain, &[], &mut spec_wire).unwrap();
            let lb = bc.encrypt(plain, &[], &mut bc_wire).unwrap();
            // same body, 4-byte prefix carrying the current nonce in big endian
            assert_eq!(lb, ls + EXTRACTED_NONCE_LEN);
            assert_eq!(&bc_wire[..4], &k.to_be_bytes()[4..]);
            assert_eq!(&bc_wire[4..lb], &spec_wire[..ls]);
        }
    }

    #[test]
    fn bitchat_decrypt_reads_the_nonce_from_the_wire_out_of_order() {
        let (send, recv) = keys();
        let mut sender = Transport::new_bitchat(send, recv);
        let mut receiver = Transport::new_bitchat(recv, send);
        let mut opened = [0u8; 128];

        // seal messages 0, 1, 2, then deliver 2 before 0 and 1
        let mut sealed = [(0usize, [0u8; 128]); 3];
        for (i, slot) in sealed.iter_mut().enumerate() {
            let msg = [b'a' + i as u8; 8];
            slot.0 = sender.encrypt(&msg, &[], &mut slot.1).unwrap();
        }
        let len = receiver
            .decrypt(&sealed[2].1[..sealed[2].0], &[], &mut opened)
            .unwrap();
        assert_eq!(&opened[..len], &[b'c'; 8]);
        let len = receiver
            .decrypt(&sealed[0].1[..sealed[0].0], &[], &mut opened)
            .unwrap();
        assert_eq!(&opened[..len], &[b'a'; 8]);
    }

    #[test]
    fn bitchat_replay_is_rejected_by_the_window_not_the_counter() {
        let (send, recv) = keys();
        let mut sender = Transport::new_bitchat(send, recv);
        let mut receiver = Transport::new_bitchat(recv, send);
        let mut wire = [0u8; 128];
        let mut opened = [0u8; 128];
        let len = sender.encrypt(b"once", &[], &mut wire).unwrap();
        assert!(receiver.decrypt(&wire[..len], &[], &mut opened).is_ok());
        // same bytes again: nonce 0 is already in the window
        assert_eq!(
            receiver.decrypt(&wire[..len], &[], &mut opened),
            Err(Error::DecryptFailed)
        );
        // and the next genuine message still opens: the failure did not burn nonce 1
        let len = sender.encrypt(b"twice", &[], &mut wire).unwrap();
        let n = receiver.decrypt(&wire[..len], &[], &mut opened).unwrap();
        assert_eq!(&opened[..n], b"twice");
    }

    #[test]
    fn bitchat_window_rejects_a_nonce_older_than_1024() {
        let (send, recv) = keys();
        let mut receiver = Transport::new_bitchat(recv, send);
        let mut opened = [0u8; 128];

        // seal nonce 2000 directly with the receive key: the receiver cannot tell
        // how the sender's counter got there, it only sees the wire nonce
        let mut msg = [0u8; EXTRACTED_NONCE_LEN + 4 + TAG_LEN];
        msg[..4].copy_from_slice(&2000u32.to_be_bytes());
        aead_encrypt(
            &send,
            &nonce_bytes(2000),
            &[],
            b"jump",
            &mut msg[EXTRACTED_NONCE_LEN..],
        )
        .unwrap();
        assert!(receiver.decrypt(&msg, &[], &mut opened).is_ok());

        // nonce 2000 - 1024 = 976 is now outside the sliding window, even though its
        // AEAD tag is valid
        let mut old = [0u8; EXTRACTED_NONCE_LEN + 4 + TAG_LEN];
        old[..4].copy_from_slice(&976u32.to_be_bytes());
        aead_encrypt(
            &send,
            &nonce_bytes(976),
            &[],
            b"old!",
            &mut old[EXTRACTED_NONCE_LEN..],
        )
        .unwrap();
        assert_eq!(
            receiver.decrypt(&old, &[], &mut opened),
            Err(Error::DecryptFailed)
        );
    }

    #[test]
    fn bitchat_send_nonce_is_capped_at_the_32_bit_wire_limit() {
        let (send, recv) = keys();
        let mut t = Transport::new_bitchat(send, recv);
        t.send.nonce = u64::from(u32::MAX) - 1;
        let mut wire = [0u8; 64];
        assert!(t.encrypt(b"ok", &[], &mut wire).is_ok());
        // the next nonce would not fit the 4-byte prefix
        assert_eq!(t.encrypt(b"no", &[], &mut wire), Err(Error::NonceExhausted));
    }

    #[test]
    fn the_two_modes_do_not_read_each_others_messages() {
        let (send, recv) = keys();
        let mut bc_sender = Transport::new_bitchat(send, recv);
        let mut spec_receiver = Transport::new(recv, send);
        let mut wire = [0u8; 128];
        let mut opened = [0u8; 128];
        let len = bc_sender.encrypt(b"bitchat only", &[], &mut wire).unwrap();
        // spec receiver tries nonce 0 over the whole buffer including the prefix
        assert_eq!(
            spec_receiver.decrypt(&wire[..len], &[], &mut opened),
            Err(Error::DecryptFailed)
        );
    }

    #[test]
    fn ciphertext_len_counts_the_prefix_in_bitchat_mode() {
        let (send, recv) = keys();
        let spec = Transport::new(send, recv);
        let bc = Transport::new_bitchat(send, recv);
        assert_eq!(spec.ciphertext_len(10), 10 + TAG_LEN);
        assert_eq!(bc.ciphertext_len(10), 10 + BITCHAT_TRANSPORT_OVERHEAD);
    }
}
