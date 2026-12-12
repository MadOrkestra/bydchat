//! Peer identity derivation.
//!
//! Upstream derives a peer's short ID as `SHA-256(publicKey)[0..8]` (`PeerID.swift`,
//! 2026-12-12) and uses those eight bytes everywhere a peer is named: the frame sender
//! field, announce direct-neighbour lists, route hops. The full fingerprint (all 32
//! bytes) is only ever shown to a human.
//!
//! Note which key: the **Noise** static public key is the one that identifies a peer.
//! The Ed25519 signing key travels beside it in the announce, so a signature can be
//! checked, but it is not the ID.
//!
//! The vector (`peerID` in the golden file) is what makes this a test rather than a
//! guess: key `a0a1…bf` → `00e988677eecf94c`.

use crate::frame::ID_LEN;

/// Width of a peer ID on the wire.
pub const PEER_ID_LEN: usize = ID_LEN;
/// Width of the full SHA-256 fingerprint.
pub const FINGERPRINT_LEN: usize = 32;

/// A peer's eight-byte ID: the first bytes of the SHA-256 of its Noise public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PeerId(pub [u8; PEER_ID_LEN]);

impl PeerId {
    pub fn from_public_key(public_key: &[u8]) -> Self {
        Self(peer_id(public_key))
    }

    pub fn as_bytes(&self) -> &[u8; PEER_ID_LEN] {
        &self.0
    }
}

/// The full fingerprint, as hex would be shown to a human. Used to display and to compare
/// peers exactly; identity comparisons on the wire use the short ID.
pub fn fingerprint(public_key: &[u8]) -> [u8; FINGERPRINT_LEN] {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(public_key);
    let mut out = [0u8; FINGERPRINT_LEN];
    out.copy_from_slice(&digest);
    out
}

/// `SHA-256(public_key)[0..8]`.
pub fn peer_id(public_key: &[u8]) -> [u8; PEER_ID_LEN] {
    let full = fingerprint(public_key);
    let mut out = [0u8; PEER_ID_LEN];
    out.copy_from_slice(&full[..PEER_ID_LEN]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> [u8; 32] {
        let mut key = [0u8; 32];
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = 0xa0 + i as u8;
        }
        key
    }

    #[test]
    fn peer_id_is_the_first_eight_bytes_of_the_fingerprint() {
        // Upstream vector: key a0a1..bf -> peer ID 00e988677eecf94c.
        let id = peer_id(&key());
        assert_eq!(id, [0x00, 0xe9, 0x88, 0x67, 0x7e, 0xec, 0xf9, 0x4c]);
        assert_eq!(&fingerprint(&key())[..PEER_ID_LEN], &id);
    }

    #[test]
    fn different_keys_give_different_ids() {
        let mut other = key();
        other[31] ^= 0x01;
        assert_ne!(peer_id(&key()), peer_id(&other));
    }
}
