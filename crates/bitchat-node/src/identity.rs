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

// ---------------------------------------------------------------------------
// Dev-seed identities (#23)
// ---------------------------------------------------------------------------

/// The domain string the firmware folds a generation into for the Noise static dev seed.
/// Public by design: the point is that anyone holding this repo can derive the keys.
pub const DEV_SEED_DOMAIN_NOISE: &[u8; 32] = b"p5/cyd-noise-static-dev-seed-32b";
/// The domain string for the dev-seed Ed25519 signing seed. Public by design, as above.
pub const DEV_SEED_DOMAIN_SIGNING: &[u8; 32] = b"p5/cyd-ed25519-signing-seed-32b!";

/// The seed for one generation: the domain constant with the generation folded into its last
/// byte.
///
/// **Keep the generation under 30.** The increment lands in the seed's last byte, and X25519
/// clamping clears exactly that byte's top bit (`k[31] &= 127; k[31] |= 64`), so generations
/// 0…29 (last byte `0x62`…`0x7F`) are distinct while generation 30 (`0x80`) clamps to a scalar
/// another generation already uses — a silent key collision, verified by an independent
/// computation of the peer IDs (2026-12-13).
pub fn generation_seed(seed: [u8; 32], generation: u8) -> [u8; 32] {
    let mut seed = seed;
    seed[31] = seed[31].wrapping_add(generation);
    seed
}

/// True when `(noise_static, signing_seed)` *are* the publicly derivable dev seeds for
/// `generation`.
///
/// This — not a build flag — is what a session gate must test (#66): a dev seed is minted only
/// under `ALLOW_DEV_IDENTITY=1`, but it is then persisted to NVS and survives a reflash, so a
/// later build without the flag can still be running one. Detection by recomputing the seed
/// and comparing also catches a restored backup, and needs no new NVS record. A plain
/// equality compare is fine: the values compared against are public, so nothing about the
/// secret leaks through the branch.
pub fn is_dev_seed(noise_static: &[u8; 32], signing_seed: &[u8; 32], generation: u8) -> bool {
    noise_static == &generation_seed(*DEV_SEED_DOMAIN_NOISE, generation)
        && signing_seed == &generation_seed(*DEV_SEED_DOMAIN_SIGNING, generation)
}

/// The #23 session/DM gate: refuse when the running identity is a dev seed and the build did
/// not opt in (`ALLOW_DEV_IDENTITY`).
pub fn refuse_dev_seed_sessions(dev_seed_in_use: bool, allow: bool) -> bool {
    dev_seed_in_use && !allow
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

    // --- dev-seed detection (#23, #66) ---

    /// The two bench boards' generations (#6za in the bring-up log).
    #[test]
    fn a_minted_dev_seed_identity_is_detected_for_the_bench_generations() {
        for generation in [3u8, 4u8] {
            let noise = generation_seed(*DEV_SEED_DOMAIN_NOISE, generation);
            let signing = generation_seed(*DEV_SEED_DOMAIN_SIGNING, generation);
            assert!(is_dev_seed(&noise, &signing, generation));
        }
    }

    #[test]
    fn generations_give_distinct_seeds() {
        let a = generation_seed(*DEV_SEED_DOMAIN_NOISE, 3);
        let b = generation_seed(*DEV_SEED_DOMAIN_NOISE, 4);
        assert_ne!(a, b);
        // Generation 29 is the last safe one; 30 would clamp onto another scalar (see the
        // doc comment on `generation_seed`), so it is merely documented here, not used.
        assert_ne!(
            generation_seed(*DEV_SEED_DOMAIN_NOISE, 28),
            generation_seed(*DEV_SEED_DOMAIN_NOISE, 29)
        );
    }

    #[test]
    fn trng_or_other_keys_are_not_detected_as_dev_seeds() {
        // Fresh random keys (what identity_init stores without the opt-in) must never trip
        // the gate — and neither must one half of the pair being dev-seed and the other not.
        assert!(!is_dev_seed(&[0x11; 32], &[0x22; 32], 3));
        assert!(!is_dev_seed(
            &generation_seed(*DEV_SEED_DOMAIN_NOISE, 3),
            &[0x22; 32],
            3
        ));
        assert!(!is_dev_seed(
            &[0x11; 32],
            &generation_seed(*DEV_SEED_DOMAIN_SIGNING, 3),
            3
        ));
        // A dev seed for one generation is not one for another.
        let noise = generation_seed(*DEV_SEED_DOMAIN_NOISE, 3);
        let signing = generation_seed(*DEV_SEED_DOMAIN_SIGNING, 3);
        assert!(!is_dev_seed(&noise, &signing, 4));
    }

    #[test]
    fn the_gate_refuses_only_a_dev_seed_in_a_build_that_did_not_opt_in() {
        // The #66 bug in one line: the refusal must key off the detected key material, not
        // off the build flag, or it can never fire.
        assert!(refuse_dev_seed_sessions(true, false));
        assert!(!refuse_dev_seed_sessions(true, true));
        assert!(!refuse_dev_seed_sessions(false, false));
        assert!(!refuse_dev_seed_sessions(false, true));
    }
}
