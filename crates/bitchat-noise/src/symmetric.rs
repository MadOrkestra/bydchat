//! The Noise `SymmetricState` (spec §5.2): chaining key, handshake hash, optional
//! cipher key and nonce. Every operation works on borrowed slices, so a handshake
//! needs no allocator.

use crate::Error;
use crate::primitives::{
    HASH_LEN, KEY_LEN, TAG_LEN, aead_decrypt, aead_encrypt, hash, hkdf_2, nonce_bytes,
};

#[derive(Clone)]
pub(crate) struct SymmetricState {
    chaining_key: [u8; HASH_LEN],
    handshake_hash: [u8; HASH_LEN],
    key: Option<[u8; KEY_LEN]>,
    nonce: u64,
}

impl SymmetricState {
    /// `InitializeSymmetric(protocol_name)` (spec §5.2, §9.2). The name used by this
    /// crate is 37 bytes, longer than `HASHLEN`, so `ck` and `h` are both
    /// `HASH(protocol_name)`; the shorter-name branch is kept because it is two lines
    /// and the spec makes it normative.
    pub(crate) fn new(protocol_name: &[u8]) -> Self {
        let mut chaining_key = [0u8; HASH_LEN];
        if protocol_name.len() <= HASH_LEN {
            chaining_key[..protocol_name.len()].copy_from_slice(protocol_name);
        } else {
            chaining_key = hash(&[protocol_name]);
        }
        Self {
            chaining_key,
            handshake_hash: chaining_key,
            key: None,
            nonce: 0,
        }
    }

    /// `MixHash(data)`: `h = HASH(h || data)`.
    pub(crate) fn mix_hash(&mut self, data: &[u8]) {
        self.handshake_hash = hash(&[&self.handshake_hash, data]);
    }

    /// `MixKey(ikm)`: derive a new chaining key and cipher key, reset the nonce.
    /// `HKDF(ck, ikm, 2)` in spec §4.2.
    pub(crate) fn mix_key(&mut self, ikm: &[u8]) {
        let (chaining_key, key) = hkdf_2(&self.chaining_key, ikm);
        self.chaining_key = chaining_key;
        self.key = Some(key);
        self.nonce = 0;
    }

    /// Length of `encrypt_and_hash`'s output for a given plaintext length.
    pub(crate) fn ciphertext_len(&self, plaintext_len: usize) -> usize {
        if self.key.is_some() {
            plaintext_len.saturating_add(TAG_LEN)
        } else {
            plaintext_len
        }
    }

    /// `EncryptAndHash(plaintext)` (spec §5.2). Writes the ciphertext (or the plaintext
    /// when no key is set yet, which in XX happens only for the first message) to `out`
    /// and mixes the result into `h`.
    pub(crate) fn encrypt_and_hash(
        &mut self,
        plaintext: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        match self.key {
            Some(key) => {
                let nonce = nonce_bytes(self.nonce);
                let written = aead_encrypt(&key, &nonce, &self.handshake_hash, plaintext, out)?;
                let ciphertext = out.get(..written).ok_or(Error::BufferTooSmall)?;
                self.mix_hash(ciphertext);
                self.bump_nonce()?;
                Ok(written)
            }
            None => {
                let slot = out
                    .get_mut(..plaintext.len())
                    .ok_or(Error::BufferTooSmall)?;
                slot.copy_from_slice(plaintext);
                self.mix_hash(slot);
                Ok(plaintext.len())
            }
        }
    }

    /// `DecryptAndHash(ciphertext)` (spec §5.2). The plaintext goes to `out`.
    pub(crate) fn decrypt_and_hash(
        &mut self,
        ciphertext: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        match self.key {
            Some(key) => {
                let nonce = nonce_bytes(self.nonce);
                let written = aead_decrypt(&key, &nonce, &self.handshake_hash, ciphertext, out)?;
                self.mix_hash(ciphertext);
                self.bump_nonce()?;
                Ok(written)
            }
            None => {
                let slot = out
                    .get_mut(..ciphertext.len())
                    .ok_or(Error::BufferTooSmall)?;
                slot.copy_from_slice(ciphertext);
                self.mix_hash(ciphertext);
                Ok(ciphertext.len())
            }
        }
    }

    /// `Split()` (spec §5.2): two cipher keys, `(initiator_to_responder,
    /// responder_to_initiator)`. The chaining key is not used again afterwards.
    pub(crate) fn split(&self) -> ([u8; KEY_LEN], [u8; KEY_LEN]) {
        hkdf_2(&self.chaining_key, &[])
    }

    /// The handshake hash `h`: a commitment to the whole transcript, used by Noise
    /// applications for channel binding / key confirmation.
    pub(crate) fn handshake_hash(&self) -> [u8; HASH_LEN] {
        self.handshake_hash
    }

    fn bump_nonce(&mut self) -> Result<(), Error> {
        self.nonce = self.nonce.checked_add(1).ok_or(Error::NonceExhausted)?;
        Ok(())
    }
}
