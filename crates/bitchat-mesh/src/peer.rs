//! Who is on the mesh: the peer table an announce builds.
//!
//! The one rule that matters here is the identity check. An announce carries the Noise static
//! public key and an Ed25519 signing key, and the frame's `sender` field must equal
//! `SHA-256(noise key)[0..8]`. Upstream derives it the same way, which is what makes the peer
//! ID trustworthy enough to use as a key: an announce whose sender does not match its own key
//! is either broken or an attempt to impersonate, and in both cases the table should not grow.
//!
//! Storage is fixed: [`MAX_PEERS`] slots, no allocator, every field copied in. Nicknames are
//! truncated rather than rejected — a peer with a 40-byte name is still a peer.

use bitchat_proto::peer_id::PEER_ID_LEN;
use bitchat_proto::tlv::Announce;

/// Slots in the table. The classic ESP32 holds six BLE links and a handful of indirect
/// sightings; eight is generous and costs under a kilobyte.
pub const MAX_PEERS: usize = 8;
/// Bytes of nickname kept. Upstream allows 255; a 2.8" screen shows about 24.
pub const MAX_NICKNAME: usize = 24;
/// Key width, re-exported so callers do not guess.
pub const KEY_LEN: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The announce has no nickname, no Noise key, or no signing key.
    Incomplete,
    /// The frame sender is not `SHA-256(noise key)[0..8]`.
    IdMismatch,
    /// No free slot and the peer is not already known.
    TableFull,
}

/// What an upsert did, so the caller can log it rather than guess.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    New,
    /// Known peer, new details (nickname, keys or capabilities changed).
    Updated,
    /// Known peer, nothing changed — the common case, announces are periodic.
    Unchanged,
}

/// One peer, copied out of the announce that described it.
#[derive(Clone, Copy)]
pub struct Peer {
    pub id: [u8; PEER_ID_LEN],
    nickname: [u8; MAX_NICKNAME],
    nickname_len: u8,
    pub noise_key: [u8; KEY_LEN],
    pub signing_key: [u8; KEY_LEN],
    pub capabilities: u64,
    pub last_seen_ms: u64,
}

impl Peer {
    pub fn nickname(&self) -> &[u8] {
        &self.nickname[..self.nickname_len as usize]
    }

    /// True when this peer advertises the given capability bit.
    pub fn has(&self, capability: u64) -> bool {
        self.capabilities & capability != 0
    }

    fn matches(&self, other: &Peer) -> bool {
        self.id == other.id
            && self.nickname() == other.nickname()
            && self.noise_key == other.noise_key
            && self.signing_key == other.signing_key
            && self.capabilities == other.capabilities
    }
}

impl core::fmt::Debug for Peer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Peer")
            .field("id", &self.id)
            .field(
                "nickname",
                &core::str::from_utf8(self.nickname()).unwrap_or("<not utf-8>"),
            )
            .field("capabilities", &self.capabilities)
            .field("last_seen_ms", &self.last_seen_ms)
            .finish()
    }
}

#[derive(Clone, Copy)]
pub struct PeerTable {
    entries: [Option<Peer>; MAX_PEERS],
}

impl Default for PeerTable {
    fn default() -> Self {
        Self::new()
    }
}

impl PeerTable {
    pub const fn new() -> Self {
        Self {
            entries: [None; MAX_PEERS],
        }
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|slot| slot.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = &Peer> {
        self.entries.iter().filter_map(|slot| slot.as_ref())
    }

    pub fn get(&self, id: &[u8; PEER_ID_LEN]) -> Option<&Peer> {
        self.iter().find(|peer| &peer.id == id)
    }

    /// Fold an announce into the table.
    ///
    /// `sender` is the frame's sender field, which must match the announce's own key — see
    /// the module comment for why that check is the whole point.
    pub fn upsert(
        &mut self,
        sender: &[u8],
        announce: &Announce<'_>,
        now_ms: u64,
    ) -> Result<Change, Error> {
        let noise_key = announce.noise_key.ok_or(Error::Incomplete)?;
        let signing_key = announce.signing_key.ok_or(Error::Incomplete)?;
        let nickname = announce.nickname.ok_or(Error::Incomplete)?;
        if noise_key.len() != KEY_LEN || signing_key.len() != KEY_LEN {
            return Err(Error::Incomplete);
        }

        let id = bitchat_proto::peer_id::peer_id(noise_key);
        if sender != id {
            return Err(Error::IdMismatch);
        }

        let mut peer = Peer {
            id,
            nickname: [0; MAX_NICKNAME],
            nickname_len: 0,
            noise_key: [0; KEY_LEN],
            signing_key: [0; KEY_LEN],
            capabilities: announce.capabilities.unwrap_or(0),
            last_seen_ms: now_ms,
        };
        peer.noise_key.copy_from_slice(noise_key);
        peer.signing_key.copy_from_slice(signing_key);
        let len = core::cmp::min(nickname.len(), MAX_NICKNAME);
        peer.nickname[..len].copy_from_slice(&nickname[..len]);
        peer.nickname_len = len as u8;

        // Known peer: update in place, and report whether anything actually changed.
        for slot in &mut self.entries {
            if let Some(existing) = slot
                && existing.id == id
            {
                let change = if existing.matches(&peer) {
                    Change::Unchanged
                } else {
                    Change::Updated
                };
                *slot = Some(peer);
                return Ok(change);
            }
        }

        for slot in &mut self.entries {
            if slot.is_none() {
                *slot = Some(peer);
                return Ok(Change::New);
            }
        }
        Err(Error::TableFull)
    }

    /// Forget a peer that sent `leave` (type 0x03) or has been silent past `timeout_ms`.
    pub fn remove(&mut self, id: &[u8; PEER_ID_LEN]) -> bool {
        for slot in &mut self.entries {
            if let Some(peer) = slot
                && &peer.id == id
            {
                *slot = None;
                return true;
            }
        }
        false
    }

    /// Drop peers not heard from within `timeout_ms`. Returns how many were dropped.
    pub fn expire(&mut self, now_ms: u64, timeout_ms: u64) -> usize {
        let mut dropped = 0;
        for slot in &mut self.entries {
            if let Some(peer) = slot
                && now_ms.saturating_sub(peer.last_seen_ms) > timeout_ms
            {
                *slot = None;
                dropped += 1;
            }
        }
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The golden announce from the vector file: "alice" with both keys.
    const NOISE_KEY: [u8; 32] = [
        0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae,
        0xaf, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xbb, 0xbc, 0xbd,
        0xbe, 0xbf,
    ];
    const SIGNING_KEY: [u8; 32] = [
        0x21, 0x52, 0xf8, 0xd1, 0x9b, 0x79, 0x1d, 0x24, 0x45, 0x32, 0x42, 0xe1, 0x5f, 0x2e, 0xab,
        0x6c, 0xb7, 0xcf, 0xfa, 0x7b, 0x6a, 0x5e, 0xd3, 0x00, 0x97, 0x96, 0x0e, 0x06, 0x98, 0x81,
        0xdb, 0x12,
    ];

    fn announce<'a>(nickname: &'a [u8], caps: Option<u64>) -> Announce<'a> {
        Announce {
            nickname: Some(nickname),
            noise_key: Some(&NOISE_KEY),
            signing_key: Some(&SIGNING_KEY),
            direct_neighbors: None,
            capabilities: caps,
            bridge_geohash: None,
        }
    }

    fn golden_id() -> [u8; PEER_ID_LEN] {
        bitchat_proto::peer_id::peer_id(&NOISE_KEY)
    }

    #[test]
    fn a_matching_announce_creates_a_peer() {
        let mut table = PeerTable::new();
        let id = golden_id();
        assert_eq!(
            table
                .upsert(&id, &announce(b"alice", Some(896)), 1000)
                .unwrap(),
            Change::New
        );
        let peer = table.get(&id).expect("peer stored");
        assert_eq!(peer.nickname(), b"alice");
        assert_eq!(peer.noise_key, NOISE_KEY);
        assert!(peer.has(896));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn the_golden_peer_id_is_what_the_table_keys_on() {
        // a0a1..bf hashes to 00e988677eecf94c upstream; the table must agree, because the
        // sender field of every frame from this peer is that value.
        let id = golden_id();
        assert_eq!(id, [0x00, 0xe9, 0x88, 0x67, 0x7e, 0xec, 0xf9, 0x4c]);
    }

    #[test]
    fn an_announce_whose_sender_is_not_its_own_key_is_refused() {
        let mut table = PeerTable::new();
        let wrong_sender = [0xAAu8; PEER_ID_LEN];
        assert_eq!(
            table.upsert(&wrong_sender, &announce(b"mallory", None), 1000),
            Err(Error::IdMismatch)
        );
        assert!(
            table.is_empty(),
            "a spoofed announce must not populate the table"
        );
    }

    #[test]
    fn an_announce_without_keys_is_refused() {
        let mut table = PeerTable::new();
        let id = golden_id();
        let incomplete = Announce {
            signing_key: None,
            ..announce(b"bob", None)
        };
        assert_eq!(table.upsert(&id, &incomplete, 1000), Err(Error::Incomplete));
    }

    #[test]
    fn a_repeat_announce_is_unchanged_and_a_new_capability_is_updated() {
        let mut table = PeerTable::new();
        let id = golden_id();
        table
            .upsert(&id, &announce(b"alice", Some(1)), 1000)
            .unwrap();
        assert_eq!(
            table
                .upsert(&id, &announce(b"alice", Some(1)), 2000)
                .unwrap(),
            Change::Unchanged
        );
        assert_eq!(
            table
                .upsert(&id, &announce(b"alice", Some(0x80)), 3000)
                .unwrap(),
            Change::Updated
        );
        assert_eq!(
            table.get(&id).unwrap().last_seen_ms,
            3000,
            "seen time refreshes"
        );
    }

    #[test]
    fn a_long_nickname_is_truncated_not_refused() {
        let mut table = PeerTable::new();
        let id = golden_id();
        let long = [b'n'; 40];
        table.upsert(&id, &announce(&long, None), 1).unwrap();
        assert_eq!(table.get(&id).unwrap().nickname().len(), MAX_NICKNAME);
    }

    #[test]
    fn the_table_is_finite_and_reports_it() {
        let mut table = PeerTable::new();
        // Same key means same ID, so force distinct IDs by mutating the key per insert.
        for i in 0..MAX_PEERS {
            let mut key = NOISE_KEY;
            key[0] = i as u8;
            let id = bitchat_proto::peer_id::peer_id(&key);
            let announce = Announce {
                noise_key: Some(&key),
                ..announce(b"p", None)
            };
            table.upsert(&id, &announce, 1).unwrap();
        }
        assert_eq!(table.len(), MAX_PEERS);
        let mut key = NOISE_KEY;
        key[0] = 0xEE;
        let id = bitchat_proto::peer_id::peer_id(&key);
        let announce = Announce {
            noise_key: Some(&key),
            ..announce(b"p", None)
        };
        assert_eq!(table.upsert(&id, &announce, 1), Err(Error::TableFull));
    }

    #[test]
    fn silent_peers_expire_and_leave_removes_immediately() {
        let mut table = PeerTable::new();
        let id = golden_id();
        table.upsert(&id, &announce(b"alice", None), 1000).unwrap();
        assert_eq!(table.expire(2000, 5000), 0);
        assert_eq!(table.expire(7001, 5000), 1);
        assert!(table.is_empty());

        table.upsert(&id, &announce(b"alice", None), 8000).unwrap();
        assert!(table.remove(&id));
        assert!(
            !table.remove(&id),
            "removing twice is not an error, just false"
        );
    }
}
