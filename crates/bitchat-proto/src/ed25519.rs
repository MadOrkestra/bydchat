//! Ed25519 over the frame preimage: the signature itself.
//!
//! [`crate::signing`] decides *what* is signed (TTL zeroed, signature absent, RSR bit
//! cleared, payload as received, padded to the signing bucket); this module does the
//! signing and the verification, and nothing else.
//!
//! Two properties of the wire format shape the API:
//!
//! * A signature is 64 bytes **inside the frame**, after the payload, and its presence is
//!   the `0x02` flag bit. Since [`Frame`] borrows its buffer, the caller owns the storage:
//!   sign into a `[u8; 64]`, then [`with_signature`] hands back the frame that goes on the
//!   wire.
//! * A verifier must accept **two** preimages, not one: the signing-bucket form and the
//!   form iOS 2.0.0/2.1.0 signed on the wire bucket when the two disagreed
//!   ([`crate::signing::verification_preimages`]). So verification takes two scratch
//!   buffers and tries both.
//!
//! Keys are injected, never generated here: the same rule as the Noise ephemerals. On the
//! board the 32-byte seed comes from NVS; on the host, from a test constant. Nothing in
//! this module touches an RNG, the clock, or an allocator — Ed25519 signing is
//! deterministic, which is exactly what makes it testable against published vectors.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use crate::frame::{Flags, Frame};
use crate::signing;

/// Ed25519 seed (private key) length.
pub const SEED_LEN: usize = 32;
/// Ed25519 public key length.
pub const PUBLIC_KEY_LEN: usize = 32;
/// Ed25519 signature length: also [`frame::SIGNATURE_LEN`].
pub const SIGNATURE_LEN: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The frame could not be turned into a preimage.
    Signing(signing::Error),
    /// A public key was not 32 bytes, or was not a valid point on the curve.
    BadPublicKey,
    /// A signature was not 64 bytes.
    BadSignatureLength,
    /// The signature does not verify against this key and message.
    Invalid,
}

impl From<signing::Error> for Error {
    fn from(e: signing::Error) -> Self {
        Error::Signing(e)
    }
}

/// A signing key pair. `Clone` is cheap and there is no `Debug`: printing a secret key is
/// how secrets end up in logs.
#[derive(Clone)]
pub struct KeyPair {
    key: SigningKey,
}

impl KeyPair {
    /// The Ed25519 key pair for `seed` (32 bytes, as stored in NVS).
    pub fn from_seed(seed: &[u8; SEED_LEN]) -> Self {
        Self {
            key: SigningKey::from_bytes(seed),
        }
    }

    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.key.verifying_key())
    }

    /// Sign `message` directly. Frames go through [`KeyPair::sign_frame`]; this is for
    /// payloads that carry their own signature (a private message's inner body) and for
    /// tests that must match a published vector.
    ///
    /// Infallible by construction: Ed25519 signing is deterministic and its only failure
    /// mode is a malformed key, which [`KeyPair::from_seed`] cannot produce from 32 bytes.
    /// Nothing from the radio reaches this function — frames are verified, not signed.
    pub fn sign(&self, message: &[u8]) -> [u8; SIGNATURE_LEN] {
        self.key.sign(message).to_bytes()
    }

    /// Sign `frame` the way the protocol defines it.
    ///
    /// `scratch` holds the preimage while it is being built and must be at least
    /// [`signing::MAX_PREIMAGE_LEN`] bytes; the preimage is padded, so a smaller buffer is
    /// an error (`Error::Signing(signing::Error::Frame(BufferTooSmall))`) rather than a
    /// truncated signature.
    pub fn sign_frame(
        &self,
        frame: &Frame<'_>,
        scratch: &mut [u8],
    ) -> Result<[u8; SIGNATURE_LEN], Error> {
        let len = signing::preimage(frame, scratch)?;
        Ok(self.sign(&scratch[..len]))
    }
}

/// A peer's Ed25519 public key (the 32-byte key an announce carries in its key TLV).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PublicKey(VerifyingKey);

impl PublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let array: [u8; PUBLIC_KEY_LEN] = bytes.try_into().map_err(|_| Error::BadPublicKey)?;
        VerifyingKey::from_bytes(&array)
            .map(PublicKey)
            .map_err(|_| Error::BadPublicKey)
    }

    pub fn as_bytes(&self) -> [u8; PUBLIC_KEY_LEN] {
        self.0.to_bytes()
    }

    /// Verify `signature` (64 bytes) over `message`.
    ///
    /// `verify_strict` rejects the two malleability variants that plain RFC 8032
    /// verification accepts (non-canonical `R`, small-order keys). Upstream uses CryptoKit,
    /// which is strict, so being stricter here cannot reject a frame a real peer produced.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        let bytes: &[u8; SIGNATURE_LEN] = signature
            .try_into()
            .map_err(|_| Error::BadSignatureLength)?;
        let signature = Signature::from_bytes(bytes);
        self.0
            .verify_strict(message, &signature)
            .map_err(|_| Error::Invalid)
    }

    /// Verify the signature a frame arrived with, accepting both preimage forms.
    ///
    /// `first` and `second` are scratch; both must hold [`signing::MAX_PREIMAGE_LEN`] bytes.
    /// The second is only used for frames whose signing and wire buckets disagree.
    pub fn verify_frame(
        &self,
        frame: &Frame<'_>,
        first: &mut [u8],
        second: &mut [u8],
    ) -> Result<(), Error> {
        let signature = frame.signature.ok_or(Error::Invalid)?;
        let (canonical_len, legacy_len) = signing::verification_preimages(frame, first, second)?;
        if self.verify(&first[..canonical_len], signature).is_ok() {
            return Ok(());
        }
        match legacy_len {
            Some(len) => self.verify(&second[..len], signature),
            None => Err(Error::Invalid),
        }
    }
}

/// The frame as it goes on the wire: signature flag set, 64 bytes attached.
///
/// This is a view, not a copy — the caller keeps the signature alive:
///
/// ```ignore
/// let signature = keys.sign_frame(&frame, &mut scratch)?;
/// let wire = ed25519::with_signature(&frame, &signature);
/// let n = frame::encode(&wire, &mut buf)?;
/// ```
pub fn with_signature<'a>(frame: &Frame<'a>, signature: &'a [u8; SIGNATURE_LEN]) -> Frame<'a> {
    Frame {
        flags: frame.flags | Flags::HAS_SIGNATURE,
        signature: Some(&signature[..]),
        ..*frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame;
    use crate::padding;

    /// RFC 8032 §7.1 TEST 1: the seed and the public key it must produce.
    const RFC8032_SEED: [u8; SEED_LEN] = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ];
    const RFC8032_PUBLIC: [u8; PUBLIC_KEY_LEN] = [
        0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7, 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64, 0x07,
        0x3a, 0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25, 0xaf, 0x02, 0x1a, 0x68, 0xf7, 0x07,
        0x51, 0x1a,
    ];

    /// Message and signature produced by **OpenSSL 3.5.10** (`openssl pkeyutl -sign -rawin`)
    /// from the RFC seed above, so this vector does not come from the library under test.
    const OPENSSL_MESSAGE: &[u8] = b"bitchat-cyd ed25519 vector";
    const OPENSSL_SIGNATURE: [u8; SIGNATURE_LEN] = [
        0x45, 0x47, 0xe4, 0x6a, 0x44, 0xcc, 0x84, 0x96, 0x39, 0x57, 0xb0, 0x3d, 0x41, 0x27, 0x40,
        0x13, 0xe2, 0x00, 0x57, 0xff, 0x15, 0x00, 0x25, 0x26, 0x75, 0xa5, 0x4b, 0x86, 0xed, 0xb8,
        0x7a, 0x79, 0x51, 0x9d, 0xd1, 0xa7, 0x50, 0xb3, 0x5b, 0xac, 0xd6, 0x1a, 0x09, 0x30, 0xd1,
        0x8c, 0x03, 0x8c, 0x82, 0xcf, 0x2c, 0x95, 0xe8, 0xb5, 0xfb, 0xfc, 0x8f, 0x97, 0x63, 0x9d,
        0xd7, 0xaa, 0x0b, 0x0d,
    ];

    const SENDER: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];

    fn keypair() -> KeyPair {
        KeyPair::from_seed(&RFC8032_SEED)
    }

    fn frame<'a>(payload: &'a [u8]) -> Frame<'a> {
        Frame {
            version: 1,
            kind: 0x02,
            ttl: 5,
            timestamp: 1_764_460_800_000,
            flags: 0,
            sender: &SENDER,
            recipient: None,
            route: None,
            payload,
            signature: None,
            consumed: 0,
        }
    }

    #[test]
    fn seed_produces_the_published_public_key() {
        let keys = keypair();
        assert_eq!(keys.public_key().as_bytes(), RFC8032_PUBLIC);
    }

    #[test]
    fn signatures_match_an_independent_implementation() {
        let keys = keypair();
        assert_eq!(keys.sign(OPENSSL_MESSAGE), OPENSSL_SIGNATURE);
        keys.public_key()
            .verify(OPENSSL_MESSAGE, &OPENSSL_SIGNATURE)
            .unwrap();
    }

    #[test]
    fn a_flipped_bit_fails_verification() {
        let keys = keypair();
        let mut signature = OPENSSL_SIGNATURE;
        signature[0] ^= 0x01;
        assert_eq!(
            keys.public_key().verify(OPENSSL_MESSAGE, &signature),
            Err(Error::Invalid)
        );
        assert_eq!(
            keys.public_key()
                .verify(b"bitchat-cyd ed25519 vectoR", &OPENSSL_SIGNATURE),
            Err(Error::Invalid)
        );
    }

    #[test]
    fn wrong_lengths_and_keys_are_typed_errors() {
        assert!(PublicKey::from_bytes(&[0u8; 31]).is_err_and(|e| e == Error::BadPublicKey));
        assert!(PublicKey::from_bytes(&[0u8; 33]).is_err_and(|e| e == Error::BadPublicKey));

        let keys = keypair();
        assert_eq!(
            keys.public_key().verify(OPENSSL_MESSAGE, &[0u8; 63]),
            Err(Error::BadSignatureLength)
        );

        // A well-formed signature from the *wrong* key is Invalid, not a length error.
        let other = KeyPair::from_seed(&[0x42u8; SEED_LEN]);
        assert_eq!(
            other
                .public_key()
                .verify(OPENSSL_MESSAGE, &OPENSSL_SIGNATURE),
            Err(Error::Invalid)
        );
    }

    #[test]
    fn a_signed_frame_verifies_on_the_wire_form() {
        let keys = keypair();
        let payload = [0xABu8; 40];
        let unsigned = frame(&payload);

        let mut scratch = [0u8; signing::MAX_PREIMAGE_LEN];
        let signature = keys.sign_frame(&unsigned, &mut scratch).unwrap();
        let wire = with_signature(&unsigned, &signature);

        let mut buf = [0u8; 256];
        let n = frame::encode(&wire, &mut buf).unwrap();
        assert_eq!(n, 14 + 8 + 40 + SIGNATURE_LEN);

        // Decode what a peer would receive, then verify it.
        let received = frame::decode(&buf[..n]).unwrap();
        assert_eq!(received.signature, Some(&signature[..]));
        let mut first = [0u8; signing::MAX_PREIMAGE_LEN];
        let mut second = [0u8; signing::MAX_PREIMAGE_LEN];
        keys.public_key()
            .verify_frame(&received, &mut first, &mut second)
            .unwrap();
    }

    /// TTL is decremented by every relay, so it cannot be inside the signature: a frame
    /// that travelled one hop must still verify.
    #[test]
    fn a_decremented_ttl_still_verifies() {
        let keys = keypair();
        let payload = [0x5Au8; 64];
        let mut scratch = [0u8; signing::MAX_PREIMAGE_LEN];
        let signature = keys.sign_frame(&frame(&payload), &mut scratch).unwrap();
        let wire = with_signature(&frame(&payload), &signature);

        let relayed = Frame { ttl: 3, ..wire };
        let mut first = [0u8; signing::MAX_PREIMAGE_LEN];
        let mut second = [0u8; signing::MAX_PREIMAGE_LEN];
        keys.public_key()
            .verify_frame(&relayed, &mut first, &mut second)
            .expect("a relayed frame keeps its author's signature valid");
    }

    #[test]
    fn a_changed_payload_breaks_the_signature() {
        let keys = keypair();
        let payload = [0x11u8; 32];
        let mut scratch = [0u8; signing::MAX_PREIMAGE_LEN];
        let signature = keys.sign_frame(&frame(&payload), &mut scratch).unwrap();

        let mut tampered = payload;
        tampered[7] ^= 0x80;
        let wire = with_signature(&frame(&tampered), &signature);
        let mut first = [0u8; signing::MAX_PREIMAGE_LEN];
        let mut second = [0u8; signing::MAX_PREIMAGE_LEN];
        assert_eq!(
            keys.public_key()
                .verify_frame(&wire, &mut first, &mut second),
            Err(Error::Invalid)
        );
    }

    /// 22 + 230 = 252 bytes: the signing rule wants the 512 bucket, which would need a
    /// 260-byte pad, so upstream leaves the preimage unpadded while the wire form pads to
    /// 256. A signature over *that* wire form must still verify — it is what iOS 2.0.0 and
    /// 2.1.0 produced.
    #[test]
    fn the_legacy_wire_padded_signature_is_accepted() {
        let keys = keypair();
        let payload = [0x77u8; 230];
        let unsigned = frame(&payload);

        let mut canonical = [0u8; signing::MAX_PREIMAGE_LEN];
        let mut wire = [0u8; signing::MAX_PREIMAGE_LEN];
        let canonical_len = signing::preimage(&unsigned, &mut canonical).unwrap();
        let wire_len = signing::wire_padded_preimage(&unsigned, &mut wire).unwrap();
        assert_eq!(canonical_len, 252);
        assert_eq!(wire_len, 256);
        assert_ne!(canonical[..canonical_len], wire[..wire_len]);

        let legacy_signature = keys.sign(&wire[..wire_len]);
        let signed = with_signature(&unsigned, &legacy_signature);

        let mut first = [0u8; signing::MAX_PREIMAGE_LEN];
        let mut second = [0u8; signing::MAX_PREIMAGE_LEN];
        keys.public_key()
            .verify_frame(&signed, &mut first, &mut second)
            .expect("the wire-padded form is one of the two accepted preimages");

        // The canonical form of the same frame is what we produce ourselves.
        let own = keys.sign_frame(&unsigned, &mut canonical).unwrap();
        assert_ne!(own, legacy_signature);
        let signed = with_signature(&unsigned, &own);
        keys.public_key()
            .verify_frame(&signed, &mut first, &mut second)
            .unwrap();
    }

    #[test]
    fn the_padding_bucket_is_the_signing_one_not_the_wire_stride() {
        // 22 + 100 = 122 bytes: bucket 256 for the signature, and the pad byte says 134.
        let payload = [0x01u8; 100];
        let mut scratch = [0u8; signing::MAX_PREIMAGE_LEN];
        let len = signing::preimage(&frame(&payload), &mut scratch).unwrap();
        assert_eq!(len, 256);
        assert_eq!(padding::unpadded_len(&scratch[..len]).unwrap(), 122);
    }

    #[test]
    fn an_unsigned_frame_cannot_be_verified() {
        let keys = keypair();
        let mut first = [0u8; signing::MAX_PREIMAGE_LEN];
        let mut second = [0u8; signing::MAX_PREIMAGE_LEN];
        assert_eq!(
            keys.public_key()
                .verify_frame(&frame(&[0u8; 8]), &mut first, &mut second),
            Err(Error::Invalid)
        );
    }

    #[test]
    fn with_signature_sets_the_flag_and_keeps_the_rest() {
        let signature = [0x42u8; SIGNATURE_LEN];
        let unsigned = frame(&[0x01u8; 16]);
        let wire = with_signature(&unsigned, &signature);
        assert_eq!(wire.flags, Flags::HAS_SIGNATURE);
        assert_eq!(wire.signature, Some(&signature[..]));
        assert_eq!(wire.payload, unsigned.payload);
        assert_eq!(wire.ttl, unsigned.ttl);
    }
}
