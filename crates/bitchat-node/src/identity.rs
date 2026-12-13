//! Who this node is: two secrets, a nickname, and the ID derived from one of them.
//!
//! An announce states the X25519 **public** key and the Ed25519 **public** key, and the
//! frame's sender must equal `SHA-256(x25519 public)[0..8]` (`crates/bitchat-mesh/src/peer.rs`).
//! So the identity owns the secret halves and derives everything a peer can see:
//!
//! | Field | Secret | Public form | Where it goes |
//! |---|---|---|---|
//! | Noise static | `["noise_static"]`, 32 bytes | `x25519_public` | announce TLV `0x02` |
//! | Signing | `["signing"]`, 32-byte seed | `signing.public_key()` | announce TLV `0x03` |
//! | Peer ID | derived | `SHA-256(noise public)[0..8]` | frame `sender` |
//!
//! Both secrets live in NVS in production (`docs/STATUS.md` §5). Nothing here generates
//! them: `Identity::new` takes bytes, exactly like the Noise ephemerals, so a test can pin
//! them and a board reads them from flash.

use bitchat_noise::x25519_public;
use bitchat_proto::ed25519::KeyPair;
use bitchat_proto::peer_id::{PEER_ID_LEN, peer_id};

/// Bytes of nickname kept. Upstream allows 255; a 2.8" screen shows about 24.
pub const MAX_NICKNAME: usize = 24;

/// A UTF-8 nickname truncated to [`MAX_NICKNAME`] bytes on a character boundary.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Nickname {
    bytes: [u8; MAX_NICKNAME],
    len: u8,
}

impl Nickname {
    /// Truncate `text` to the longest prefix that fits *and* is valid UTF-8, so a peer never
    /// receives half a character.
    pub fn new(text: &str) -> Self {
        let mut end = core::cmp::min(text.len(), MAX_NICKNAME);
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0u8; MAX_NICKNAME];
        bytes[..end].copy_from_slice(&text.as_bytes()[..end]);
        Self {
            bytes,
            len: end as u8,
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    pub fn as_str(&self) -> &str {
        // Safe by construction: `new` only stores a validated UTF-8 prefix.
        core::str::from_utf8(self.as_bytes()).unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl core::fmt::Debug for Nickname {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The node's long-term identity.
#[derive(Clone)]
pub struct Identity {
    /// X25519 static secret (Noise `s`), from NVS.
    pub noise_static: [u8; 32],
    /// Ed25519 signing key pair, seed from NVS.
    pub signing: KeyPair,
    pub nickname: Nickname,
}

impl Identity {
    pub fn new(noise_static: [u8; 32], signing_seed: &[u8; 32], nickname: &str) -> Self {
        Self {
            noise_static,
            signing: KeyPair::from_seed(signing_seed),
            nickname: Nickname::new(nickname),
        }
    }

    /// The X25519 public key an announce carries.
    pub fn noise_public(&self) -> [u8; 32] {
        x25519_public(self.noise_static)
    }

    /// Our peer ID: `SHA-256(noise public)[0..8]`, the value peers key their tables on.
    pub fn peer_id(&self) -> [u8; PEER_ID_LEN] {
        peer_id(&self.noise_public())
    }

    /// The announce this identity produces. The caller supplies the signing scratch.
    pub fn announce<'a>(
        &self,
        noise_public: &'a [u8; 32],
        signing_public: &'a [u8; 32],
        scratch: &'a mut [u8; MAX_NICKNAME],
    ) -> bitchat_proto::tlv::Announce<'a> {
        scratch[..self.nickname.len as usize].copy_from_slice(self.nickname.as_bytes());
        bitchat_proto::tlv::Announce {
            nickname: Some(&scratch[..self.nickname.len as usize]),
            noise_key: Some(noise_public),
            signing_key: Some(signing_public),
            direct_neighbors: None,
            // The same bits the upstream default carries: bit 7 and 8 (0x0180 + 0x0200
            // in the golden announce is 896 = 0x380, so copy that rather than invent).
            capabilities: Some(896),
            bridge_geohash: None,
        }
    }
}

impl core::fmt::Debug for Identity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never print the secrets.
        f.debug_struct("Identity")
            .field("peer_id", &self.peer_id())
            .field("nickname", &self.nickname)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Identity {
        Identity::new([0x11; 32], &[0x22; 32], "cyd")
    }

    #[test]
    fn the_peer_id_is_derived_from_the_noise_public_key() {
        let id = identity();
        assert_eq!(id.peer_id(), peer_id(&id.noise_public()));
        // And it is 8 bytes, which is what the frame field holds.
        assert_eq!(id.peer_id().len(), PEER_ID_LEN);
    }

    #[test]
    fn the_announce_states_both_public_keys_and_the_nickname() {
        let identity = identity();
        let noise_public = identity.noise_public();
        let signing_public = identity.signing.public_key().as_bytes();
        let mut scratch = [0u8; MAX_NICKNAME];
        let announce = identity.announce(&noise_public, &signing_public, &mut scratch);

        assert_eq!(announce.nickname, Some(&b"cyd"[..]));
        assert_eq!(announce.noise_key, Some(&noise_public[..]));
        assert_eq!(announce.signing_key, Some(&signing_public[..]));
        // The derived id must be the one the mesh checks against the noise key.
        assert_eq!(identity.peer_id(), peer_id(&noise_public));
    }

    #[test]
    fn a_long_nickname_is_cut_on_a_character_boundary() {
        // 23 ASCII bytes then a 2-byte character: the cut must fall before it.
        let long = "aaaaaaaaaaaaaaaaaaaaaaaé";
        let nickname = Nickname::new(long);
        assert_eq!(nickname.as_bytes().len(), 23);
        assert!(core::str::from_utf8(nickname.as_bytes()).is_ok());
        assert_eq!(nickname.as_str(), "aaaaaaaaaaaaaaaaaaaaaaa");
    }

    #[test]
    fn an_empty_nickname_is_allowed_but_reported() {
        let nickname = Nickname::new("");
        assert!(nickname.is_empty());
        assert_eq!(nickname.as_bytes(), b"");
    }
}
