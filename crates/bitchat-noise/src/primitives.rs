//! The five primitives the Noise suite `25519_ChaChaPoly_SHA256` is built from, plus
//! the two derivation functions Noise layers on top of them.
//!
//! `HMAC-SHA256` and `HKDF` are implemented here over the workspace's single SHA-256
//! entry point ([`bitchat_proto::sha256`]) instead of pulling in the `hmac`/`hkdf`
//! crates: the board has no allocator, and both are short, fixed-size, allocation-free
//! constructions whose correctness is pinned by the Noise vectors in `tests/vectors.rs`
//! (a wrong HMAC or a wrong HKDF label cannot produce the vectors' handshake hash and
//! ciphertexts). Routing through the shared helper also means the firmware builds hash
//! with the ESP32's hardware accelerator and `sha2` is not linked at all (issue #35).

use bitchat_proto::sha256::sha256_parts;
use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce, Tag};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::Error;

/// SHA-256 output, also the Noise `HASHLEN`.
pub(crate) const HASH_LEN: usize = 32;
/// ChaCha20-Poly1305 key length.
pub(crate) const KEY_LEN: usize = 32;
/// ChaCha20-Poly1305 nonce length.
pub(crate) const NONCE_LEN: usize = 12;
/// X25519 key length (`DHLEN`) and tag length are part of the public API surface,
/// so they are defined once, at the crate root.
pub(crate) use crate::{DH_LEN, TAG_LEN};
/// SHA-256 block size, needed by HMAC.
const BLOCK_LEN: usize = 64;

/// `HASH(data)` over the concatenation of `parts`, without allocating.
pub(crate) fn hash(parts: &[&[u8]]) -> [u8; HASH_LEN] {
    sha256_parts(parts)
}

/// HMAC-SHA256, RFC 2104 / FIPS 198-1.
pub(crate) fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; HASH_LEN] {
    let mut block = [0u8; BLOCK_LEN];
    if key.len() > BLOCK_LEN {
        // `hash` always returns HASH_LEN <= BLOCK_LEN bytes.
        block[..HASH_LEN].copy_from_slice(&hash(&[key]));
    } else {
        block[..key.len()].copy_from_slice(key);
    }

    let mut inner_pad = [0x36u8; BLOCK_LEN];
    let mut outer_pad = [0x5cu8; BLOCK_LEN];
    for (i, byte) in block.iter().enumerate() {
        inner_pad[i] ^= byte;
        outer_pad[i] ^= byte;
    }

    // One HASH(inner_pad || parts...) — the parts are few and fixed by the call sites
    // (never by radio content, so the count assert cannot be triggered by a peer).
    const MAX_PARTS: usize = 16;
    assert!(parts.len() <= MAX_PARTS, "hmac: too many parts");
    let mut inner_input = [&[] as &[u8]; MAX_PARTS + 1];
    inner_input[0] = &inner_pad;
    inner_input[1..1 + parts.len()].copy_from_slice(parts);
    let inner = sha256_parts(&inner_input[..1 + parts.len()]);

    sha256_parts(&[&outer_pad, &inner])
}

/// `HKDF(ck, ikm, 2)` from Noise spec §4.2: extract with the chaining key as salt,
/// then expand with the 0x01/0x02 label bytes. `SHA256` output is 32 bytes, so only
/// two outputs are ever needed by this suite.
pub(crate) fn hkdf_2(chaining_key: &[u8; HASH_LEN], ikm: &[u8]) -> ([u8; KEY_LEN], [u8; KEY_LEN]) {
    let temp_key = hmac(chaining_key, &[ikm]);
    let first_byte = [0x01u8];
    let second_byte = [0x02u8];
    let first = hmac(&temp_key, &[&first_byte]);
    let second = hmac(&temp_key, &[&first, &second_byte]);
    (first, second)
}

/// Encodes the Noise nonce: `n` as a little-endian `u64`, zero-padded on the left to
/// 12 bytes (Noise spec §12.3).
pub(crate) fn nonce_bytes(n: u64) -> [u8; NONCE_LEN] {
    let mut out = [0u8; NONCE_LEN];
    out[4..].copy_from_slice(&n.to_le_bytes());
    out
}

/// `ChaCha20-Poly1305` encryption with associated data. Writes `ciphertext || tag` to
/// `out` and returns its length. `out.len()` must be at least `plaintext.len() + 16`.
pub(crate) fn aead_encrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    ad: &[u8],
    plaintext: &[u8],
    out: &mut [u8],
) -> Result<usize, Error> {
    let text_len = plaintext.len();
    let total = text_len.checked_add(TAG_LEN).ok_or(Error::BufferTooSmall)?;
    if out.len() < total {
        return Err(Error::BufferTooSmall);
    }
    let out = out.get_mut(..total).ok_or(Error::BufferTooSmall)?;
    let (body, tag_slot) = out.split_at_mut(text_len);
    body.copy_from_slice(plaintext);

    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let tag = cipher
        .encrypt_in_place_detached(&Nonce::from(*nonce), ad, body)
        .map_err(|_| Error::EncryptFailed)?;
    tag_slot.copy_from_slice(&tag);
    Ok(total)
}

/// `ChaCha20-Poly1305` decryption with associated data. `ciphertext` is
/// `ciphertext || tag`; the plaintext is copied to `out`. On authentication failure
/// `out` is left untouched apart from the copied ciphertext and
/// [`Error::DecryptFailed`] is returned.
pub(crate) fn aead_decrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    ad: &[u8],
    ciphertext: &[u8],
    out: &mut [u8],
) -> Result<usize, Error> {
    let total = ciphertext.len();
    if total < TAG_LEN {
        // Shorter than a tag: not a ciphertext this suite can have produced.
        return Err(Error::UnexpectedMessage);
    }
    let text_len = total - TAG_LEN;
    if out.len() < text_len {
        return Err(Error::BufferTooSmall);
    }

    let (body, tag_bytes) = ciphertext
        .split_at_checked(text_len)
        .ok_or(Error::UnexpectedMessage)?;
    let out = out.get_mut(..text_len).ok_or(Error::BufferTooSmall)?;
    out.copy_from_slice(body);

    let mut tag = [0u8; TAG_LEN];
    tag.copy_from_slice(tag_bytes);

    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    cipher
        .decrypt_in_place_detached(&Nonce::from(*nonce), ad, out, &Tag::from(tag))
        .map_err(|_| Error::DecryptFailed)?;
    Ok(text_len)
}

/// `DH(secret, public)` with the Noise requirement that a degenerate (all-zero) result
/// is a hard error rather than a contributor to the chaining key (RFC 7748 §6.1).
pub(crate) fn dh(secret: &StaticSecret, public: &[u8; DH_LEN]) -> Result<[u8; DH_LEN], Error> {
    let shared = secret.diffie_hellman(&PublicKey::from(*public));
    let bytes = shared.to_bytes();
    if bytes.iter().all(|byte| *byte == 0) {
        return Err(Error::DegenerateDh);
    }
    Ok(bytes)
}

/// Clamp-and-multiply helper: the public key of a secret.
pub(crate) fn public_of(secret: &StaticSecret) -> [u8; DH_LEN] {
    PublicKey::from(secret).to_bytes()
}

/// The X25519 public key for a 32-byte secret.
///
/// Exposed because the node needs it without a handshake in progress: the peer ID is
/// `SHA-256(public key)[0..8]`, and an announce states the public key, so both ends have to
/// be able to go from the secret in NVS to the identity they advertise.
pub fn x25519_public(secret: [u8; DH_LEN]) -> [u8; DH_LEN] {
    public_of(&StaticSecret::from(secret))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn hex(text: &str) -> Vec<u8> {
        let cleaned: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        assert!(cleaned.len().is_multiple_of(2));
        cleaned
            .chunks(2)
            .map(|pair| {
                let s = core::str::from_utf8(pair).unwrap();
                u8::from_str_radix(s, 16).unwrap()
            })
            .collect()
    }

    /// RFC 4231 §4 test cases 1 and 2: pins HMAC-SHA256 itself, so a broken HMAC can
    /// never be blamed on the Noise wiring when a vector fails.
    #[test]
    fn hmac_sha256_matches_rfc4231() {
        let case1_key = [0x0bu8; 20];
        assert_eq!(
            hmac(&case1_key, &[b"Hi There"]).as_slice(),
            hex("b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7").as_slice()
        );

        let case2 = hmac(b"Jefe", &[b"what do ya want for nothing?"]);
        assert_eq!(
            case2.as_slice(),
            hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843").as_slice()
        );
    }

    /// A nonce is 4 zero bytes followed by the little-endian counter: the payload of
    /// the first transported message therefore starts with `00 00 00 00 01 00 …`
    /// nowhere, while `n = 1` must produce the byte at index 4. Pinned because the
    /// ChaChaPoly nonce encoding (spec §12.3) is the easiest detail to get backwards.
    #[test]
    fn nonce_is_little_endian_in_the_low_eight_bytes() {
        assert_eq!(nonce_bytes(0), [0u8; 12]);
        let n1 = nonce_bytes(1);
        assert_eq!(&n1[..4], &[0, 0, 0, 0]);
        assert_eq!(&n1[4..], &[1, 0, 0, 0, 0, 0, 0, 0]);
        let big = nonce_bytes(0x0102_0304_0506_0708);
        assert_eq!(&big[4..], &[0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
    }

    #[test]
    fn aead_roundtrip_and_failure_modes() {
        let key = [7u8; 32];
        let nonce = nonce_bytes(3);
        let mut sealed = [0u8; 5 + TAG_LEN];
        let n = aead_encrypt(&key, &nonce, b"ad", b"hello", &mut sealed).unwrap();
        assert_eq!(n, sealed.len());

        let mut opened = [0u8; 5];
        assert_eq!(
            aead_decrypt(&key, &nonce, b"ad", &sealed, &mut opened).unwrap(),
            5
        );
        assert_eq!(&opened, b"hello");

        let mut opened = [0u8; 5];
        assert_eq!(
            aead_decrypt(&key, &nonce, b"other", &sealed, &mut opened),
            Err(Error::DecryptFailed)
        );
        sealed[0] ^= 0x01;
        assert_eq!(
            aead_decrypt(&key, &nonce, b"ad", &sealed, &mut opened),
            Err(Error::DecryptFailed)
        );
        assert_eq!(
            aead_decrypt(&key, &nonce, b"ad", &sealed[..TAG_LEN - 1], &mut opened),
            Err(Error::UnexpectedMessage)
        );
    }

    #[test]
    fn dh_rejects_the_all_zero_shared_secret() {
        // An all-zero X25519 public key is a low-order point: the shared secret is
        // the all-zero string, which Noise forbids as a chaining-key contributor.
        let secret = StaticSecret::from([9u8; 32]);
        assert_eq!(dh(&secret, &[0u8; 32]), Err(Error::DegenerateDh));
        assert!(dh(&secret, &public_of(&StaticSecret::from([11u8; 32]))).is_ok());
    }

    #[test]
    fn hkdf_2_is_deterministic_and_distinct_per_output() {
        let ck = [0x42u8; 32];
        let (k1, k2) = hkdf_2(&ck, &[0x01, 0x02, 0x03]);
        assert_ne!(k1, k2);
        assert_eq!((k1, k2), hkdf_2(&ck, &[0x01, 0x02, 0x03]));
        assert_ne!(k1, hkdf_2(&ck, &[0x01, 0x02, 0x04]).0);
    }
}
