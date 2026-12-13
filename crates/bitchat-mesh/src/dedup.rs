//! "Have I seen this frame already?" — the store that stops a flood from becoming a storm.
//!
//! Upstream key: `"<sender hex>-<timestamp>-<type>-<SHA256(payload)[0:4]>"`, kept in an LRU
//! of 1 000 entries with a 300 s window. Two details matter more than the exact string:
//!
//! * the key is computed over the **payload**, not the frame, so a relay that decrements
//!   the TTL or ticks the RSR flag does not turn one message into a new one;
//! * the hash is only 4 bytes, so a collision is possible in principle. That is upstream's
//!   choice and it is safe *because* the other fields (sender, timestamp, type) are in the
//!   key: a collision needs two messages from one peer in the same millisecond with the
//!   same type.
//!
//! This is a fixed-capacity table, not a linked list: eviction is "replace the oldest
//! entry", which is the same behaviour an LRU gives when everything is inserted once and
//! read rarely, and it costs no allocation.

use bitchat_proto::frame::Frame;

/// Seconds a key stays valid. Upstream: 300 s.
pub const WINDOW_SECS: u64 = 300;
/// Entries kept. Upstream: 1 000; we keep fewer because 1 000 × 20 bytes is 20 KB of the
/// board's DRAM and a single-hop mesh will not hold that many live messages.
pub const CAPACITY: usize = 64;

/// The 16-byte identity of a message for dedup purposes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Key {
    /// Sender, exactly as it appears on the wire.
    pub sender: [u8; 8],
    pub timestamp: u64,
    pub kind: u8,
    /// `SHA-256(payload)[0..4]`.
    pub payload_tag: [u8; 4],
}

impl Key {
    pub fn for_frame(frame: &Frame<'_>) -> Self {
        let mut sender = [0u8; 8];
        let n = core::cmp::min(frame.sender.len(), sender.len());
        sender[..n].copy_from_slice(&frame.sender[..n]);
        Self {
            sender,
            timestamp: frame.timestamp,
            kind: frame.kind,
            payload_tag: payload_tag(frame.payload),
        }
    }
}

/// `SHA-256(payload)[0..4]`.
pub fn payload_tag(payload: &[u8]) -> [u8; 4] {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(payload);
    let mut tag = [0u8; 4];
    tag.copy_from_slice(&digest[..4]);
    tag
}

/// A fixed-capacity set of recently seen messages, with timestamps in milliseconds.
pub struct Seen {
    entries: [Option<(Key, u64)>; CAPACITY],
    /// Cursor for the replace-oldest policy; also where the next insert goes when full.
    next: usize,
    /// Count of insertions that evicted a still-live entry, for the log.
    evictions: u32,
}

impl Default for Seen {
    fn default() -> Self {
        Self::new()
    }
}

impl Seen {
    pub const fn new() -> Self {
        Self {
            entries: [None; CAPACITY],
            next: 0,
            evictions: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn evictions(&self) -> u32 {
        self.evictions
    }

    /// Record `key` seen at `now_ms`. Returns `true` when it was already live, i.e. when
    /// the caller should drop the frame.
    pub fn check_and_insert(&mut self, key: Key, now_ms: u64) -> bool {
        self.expire(now_ms);
        for entry in &mut self.entries {
            if let Some((existing, at)) = entry
                && *existing == key
            {
                // Refresh: a repeat inside the window is a duplicate, and it also extends
                // the window, matching an LRU touch.
                *at = now_ms;
                return true;
            }
        }
        if self.entries[self.next].is_some() {
            self.evictions = self.evictions.saturating_add(1);
        }
        self.entries[self.next] = Some((key, now_ms));
        self.next = (self.next + 1) % CAPACITY;
        false
    }

    /// Drop entries older than [`WINDOW_SECS`]. Called on every insert, so a quiet node
    /// does not hold stale keys forever once it sees traffic again.
    pub fn expire(&mut self, now_ms: u64) {
        let window_ms = WINDOW_SECS * 1000;
        for entry in &mut self.entries {
            if let Some((_, at)) = entry
                && now_ms.saturating_sub(*at) > window_ms
            {
                *entry = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitchat_proto::frame;

    fn key(kind: u8, ts: u64, payload: &[u8]) -> Key {
        Key {
            sender: [0x11; 8],
            timestamp: ts,
            kind,
            payload_tag: payload_tag(payload),
        }
    }

    #[test]
    fn a_repeat_inside_the_window_is_a_duplicate() {
        let mut seen = Seen::new();
        assert!(!seen.check_and_insert(key(0x02, 1000, b"hello"), 1000));
        assert!(seen.check_and_insert(key(0x02, 1000, b"hello"), 1000));
        assert_eq!(seen.len(), 1);
    }

    #[test]
    fn a_key_derived_from_a_relayed_frame_matches_the_original() {
        // Decode the same message at TTL 5 and TTL 4 and check the keys agree.
        let mut buf = [0u8; 64];
        let n = bitchat_proto::encode(
            &Frame {
                version: 1,
                kind: 0x02,
                ttl: 5,
                timestamp: 1_764_460_800_000,
                flags: 0,
                sender: &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
                recipient: None,
                route: None,
                payload: b"hello mesh",
                signature: None,
                consumed: 0,
            },
            &mut buf,
        )
        .unwrap();
        let (first_key, first_ttl) = {
            let first = frame::decode(&buf[..n]).unwrap();
            (Key::for_frame(&first), first.ttl)
        };
        buf[2] = 4; // a relay decremented the TTL
        let relayed = frame::decode(&buf[..n]).unwrap();
        assert_ne!(first_ttl, relayed.ttl);
        assert_eq!(first_key, Key::for_frame(&relayed));
    }

    #[test]
    fn different_payloads_are_not_duplicates() {
        let mut seen = Seen::new();
        assert!(!seen.check_and_insert(key(0x02, 1000, b"one"), 1000));
        assert!(!seen.check_and_insert(key(0x02, 1000, b"two"), 1000));
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn entries_expire_after_the_window() {
        let mut seen = Seen::new();
        assert!(!seen.check_and_insert(key(0x02, 1000, b"x"), 1000));
        let later = 1000 + WINDOW_SECS * 1000 + 1;
        seen.expire(later);
        assert!(seen.is_empty());
        // After expiry the same frame is new again, which is what upstream's TTL means: a
        // very slow duplicate is indistinguishable from a fresh message.
        assert!(!seen.check_and_insert(key(0x02, 1000, b"x"), later));
    }

    #[test]
    fn a_full_table_evicts_rather_than_growing() {
        let mut seen = Seen::new();
        for i in 0..(CAPACITY as u64 * 2) {
            seen.check_and_insert(key(0x02, 1000 + i, b"payload"), 1000 + i);
        }
        assert_eq!(seen.len(), CAPACITY);
        assert!(seen.evictions() > 0, "evictions are counted for the log");
    }
}
