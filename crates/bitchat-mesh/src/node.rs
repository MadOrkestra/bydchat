//! The node: one frame in, one decision out.
//!
//! This is the smallest thing that behaves like a bitchat node, and it is deliberately a
//! *function of the frame* rather than a task loop: the transport layer (P3, BLE) will call
//! [`Node::on_frame`] per received frame and act on the [`Outcome`]. That keeps every rule
//! below testable on the host, with no radio and no clock of its own.
//!
//! What the rules are, and where they come from (`docs/research/03` §3):
//!
//! * **dedup first**, because a mesh that relays will see its own frames come back;
//! * **announce (0x01)** updates the peer table, but only if the sender matches the key it
//!   carries ([`crate::peer`]);
//! * **message (0x02)** is delivered when it is for us and relayed otherwise, which is what
//!   "no recipient field means public" implies;
//! * **fragment (0x20)** never reaches the app: it is reassembled, and the caller re-enters
//!   `on_frame` with the rebuilt frame, so a fragmented announce and an unfragmented one take
//!   exactly the same path;
//! * **TTL** is decremented on relay and the frame is not relayed at 1, which is the one thing
//!   the signature deliberately excludes so that this is allowed to happen.
//!
//! Unknown types are counted and ignored, not dropped silently and not rejected: a peer may
//! be newer than us, and `AGENTS.md` §4 asks for exactly that behaviour.

use bitchat_proto::frame::{self, Frame};
use bitchat_proto::inner;
use bitchat_proto::peer_id::PEER_ID_LEN;

use crate::dedup::{Key, Seen};
use crate::peer::{Change, Error as PeerError, PeerTable};
use crate::reassembly::{Complete, Reassembler};

pub const TYPE_ANNOUNCE: u8 = 0x01;
pub const TYPE_MESSAGE: u8 = 0x02;
pub const TYPE_LEAVE: u8 = 0x03;
/// Noise handshake frames (0x10) and everything encrypted (0x11) are for the crypto layer;
/// the *inner* type inside the payload is a different table (`bitchat_proto::inner`).
pub const TYPE_NOISE_HANDSHAKE: u8 = 0x10;
pub const TYPE_NOISE_ENCRYPTED: u8 = 0x11;
pub const TYPE_FRAGMENT: u8 = 0x20;

/// Why a frame did not become anything.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ignored {
    /// The bytes are not a frame this port can parse.
    Malformed,
    /// Seen within the dedup window.
    Duplicate,
    /// An announce that did not describe itself honestly, or did not fit the table.
    BadAnnounce(PeerError),
    /// A type this port does not implement. Counted, not a failure.
    UnknownType(u8),
    /// TTL reached zero: this node is the end of the line.
    TtlExpired,
    /// A fragment that completed nothing, or a set that could not be accepted.
    FragmentPending,
    FragmentRejected,
}

/// What the caller should do with the frame it just handed over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Nothing to do. The reason is for the counter and the log.
    Ignored(Ignored),
    /// The peer table changed. `relay` is the TTL to forward with, if the announce should
    /// also travel on: discovery beyond one hop depends on that, and it is the same frame.
    Peer { change: Change, relay: Option<u8> },
    /// The peer said goodbye (or we did). `relay` as above.
    Left { relay: Option<u8> },
    /// A public message. It is delivered *and* relayed: flooding is how a mesh reaches
    /// peers that are not adjacent. `payload` is still in the caller's buffer.
    Message {
        sender: [u8; PEER_ID_LEN],
        timestamp: u64,
        len: usize,
        relay: Option<u8>,
    },
    /// A private payload: only useful once a Noise session exists.
    Encrypted {
        sender: [u8; PEER_ID_LEN],
        kind: u8,
        len: usize,
    },
    /// A fragment set completed; the rebuilt frame is in `out` and should be fed back in.
    Reassembled(Complete),
    /// Forward this frame to the other links. Its TTL has already been decremented in place.
    Relay { ttl: u8 },
}

/// Counters, so a node can explain itself in one log line instead of a debugger session.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Stats {
    pub frames: u32,
    pub malformed: u32,
    pub duplicates: u32,
    pub announcements: u32,
    pub bad_announcements: u32,
    pub messages: u32,
    pub encrypted: u32,
    pub fragments: u32,
    pub reassembled: u32,
    pub unknown: u32,
    pub relayed: u32,
    pub ttl_expired: u32,
}

pub struct Node {
    pub id: [u8; PEER_ID_LEN],
    pub peers: PeerTable,
    seen: Seen,
    reassembler: Reassembler,
    stats: Stats,
}

/// Peer silence that drops it from the table. Announces are periodic; 30 s is several
/// missed announces, which keeps a flapping peer from cluttering a six-link radio.
pub const PEER_TIMEOUT_MS: u64 = 30_000;

impl Node {
    pub fn new(id: [u8; PEER_ID_LEN]) -> Self {
        Self {
            id,
            peers: PeerTable::new(),
            seen: Seen::new(),
            reassembler: Reassembler::new(),
            stats: Stats::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Handle one received frame.
    ///
    /// `buf` is mutated in exactly one case: a frame that will be relayed gets its TTL
    /// decremented in place, which is what makes it safe to hand the same buffer straight to
    /// the transport. `out` is only written when a fragment set completes.
    pub fn on_frame(&mut self, buf: &mut [u8], now_ms: u64, out: &mut [u8]) -> Outcome {
        self.stats.frames = self.stats.frames.saturating_add(1);

        let frame = match frame::decode(buf) {
            Ok(frame) => frame,
            Err(_) => {
                self.stats.malformed = self.stats.malformed.saturating_add(1);
                return Outcome::Ignored(Ignored::Malformed);
            }
        };

        // Cheap fields first, so the borrow on `buf` ends before anything mutates it.
        let key = Key::for_frame(&frame);
        let kind = frame.kind;
        let ttl = frame.ttl;
        let timestamp = frame.timestamp;
        let payload_len = frame.payload.len();
        let mut sender = [0u8; PEER_ID_LEN];
        let sender_len = core::cmp::min(frame.sender.len(), PEER_ID_LEN);
        sender[..sender_len].copy_from_slice(&frame.sender[..sender_len]);
        let for_us = match frame.recipient {
            Some(recipient) => recipient == self.id,
            None => true,
        };
        let announces_here = kind == TYPE_ANNOUNCE;
        let is_fragment = kind == TYPE_FRAGMENT;
        let is_leave = kind == TYPE_LEAVE;

        if self.seen.check_and_insert(key, now_ms) {
            self.stats.duplicates = self.stats.duplicates.saturating_add(1);
            return Outcome::Ignored(Ignored::Duplicate);
        }

        if is_fragment {
            self.stats.fragments = self.stats.fragments.saturating_add(1);
            return match self.reassembler.accept(frame.payload, now_ms, out) {
                Ok(Some(complete)) => {
                    self.stats.reassembled = self.stats.reassembled.saturating_add(1);
                    Outcome::Reassembled(complete)
                }
                Ok(None) => Outcome::Ignored(Ignored::FragmentPending),
                Err(_) => Outcome::Ignored(Ignored::FragmentRejected),
            };
        }

        if is_leave {
            self.peers.remove(&sender);
            let relay = self.decrement_ttl(buf, ttl);
            return match relay {
                Some(_) => Outcome::Left { relay },
                None => Outcome::Left { relay: None },
            };
        }

        if announces_here {
            self.stats.announcements = self.stats.announcements.saturating_add(1);
            // Announce payloads are TLVs; a patient parser here would only hide the fact that
            // the announce is checked by the same code the vector tests cover.
            return match bitchat_proto::tlv::Announce::parse(frame.payload) {
                Ok(announce) => match self.peers.upsert(frame.sender, &announce, now_ms) {
                    Ok(change) => {
                        // Relaying an announce is how the rest of the mesh learns about a
                        // peer, so the caller gets both facts: the table changed, and here
                        // is the TTL to forward with.
                        let relay = self.decrement_ttl(buf, ttl);
                        Outcome::Peer { change, relay }
                    }
                    Err(error) => {
                        self.stats.bad_announcements =
                            self.stats.bad_announcements.saturating_add(1);
                        Outcome::Ignored(Ignored::BadAnnounce(error))
                    }
                },
                Err(_) => {
                    self.stats.bad_announcements = self.stats.bad_announcements.saturating_add(1);
                    Outcome::Ignored(Ignored::BadAnnounce(PeerError::Incomplete))
                }
            };
        }

        if !for_us {
            return self.relay_or_drop(buf, ttl);
        }

        match kind {
            TYPE_MESSAGE => {
                self.stats.messages = self.stats.messages.saturating_add(1);
                let relay = self.decrement_ttl(buf, ttl);
                Outcome::Message {
                    sender,
                    timestamp,
                    len: payload_len,
                    relay,
                }
            }
            TYPE_NOISE_HANDSHAKE | TYPE_NOISE_ENCRYPTED => {
                self.stats.encrypted = self.stats.encrypted.saturating_add(1);
                // The inner type only exists once the payload is decrypted, which needs the
                // Noise session. Until then the envelope's own type byte is all we know.
                let inner_kind = inner::Inner::parse(frame.payload)
                    .map(|inner| inner.kind)
                    .unwrap_or(kind);
                Outcome::Encrypted {
                    sender,
                    kind: inner_kind,
                    len: payload_len,
                }
            }
            other => {
                self.stats.unknown = self.stats.unknown.saturating_add(1);
                // A type we do not implement is data, not a fault: relay it if we may.
                match self.relay_or_drop(buf, ttl) {
                    Outcome::Relay { ttl } => Outcome::Relay { ttl },
                    _ => Outcome::Ignored(Ignored::UnknownType(other)),
                }
            }
        }
    }

    /// Decrement the TTL in place, returning the value to forward with, or `None` when the
    /// frame must not travel further. A TTL of 1 means this node is the end of the line.
    fn decrement_ttl(&mut self, buf: &mut [u8], ttl: u8) -> Option<u8> {
        if ttl <= 1 {
            self.stats.ttl_expired = self.stats.ttl_expired.saturating_add(1);
            return None;
        }
        let next = ttl - 1;
        buf[2] = next;
        self.stats.relayed = self.stats.relayed.saturating_add(1);
        Some(next)
    }

    /// For a frame that is not for us: relay it, or report it expired.
    fn relay_or_drop(&mut self, buf: &mut [u8], ttl: u8) -> Outcome {
        match self.decrement_ttl(buf, ttl) {
            Some(ttl) => Outcome::Relay { ttl },
            None => Outcome::Ignored(Ignored::TtlExpired),
        }
    }

    /// Drop peers that have gone quiet, and returns how many.
    pub fn expire_peers(&mut self, now_ms: u64) -> usize {
        self.peers.expire(now_ms, PEER_TIMEOUT_MS)
    }
}

/// Build a public message frame for `sender`. Used by the tests here and, later, by the UI.
pub fn build_message<'a>(
    sender: &'a [u8; PEER_ID_LEN],
    timestamp: u64,
    ttl: u8,
    payload: &'a [u8],
    out: &'a mut [u8],
) -> Result<usize, frame::Error> {
    let frame = Frame {
        version: 1,
        kind: TYPE_MESSAGE,
        ttl,
        timestamp,
        flags: 0,
        sender,
        recipient: None,
        route: None,
        payload,
        signature: None,
        consumed: 0,
    };
    frame::encode(&frame, out)
}

/// Build an announce frame whose sender is derived from its own Noise key, which is what a
/// well-behaved peer sends and what [`Node::on_frame`] checks.
pub fn build_announce(
    noise_key: &[u8; 32],
    announce: &bitchat_proto::tlv::Announce<'_>,
    timestamp: u64,
    ttl: u8,
    payload_scratch: &mut [u8],
    out: &mut [u8],
) -> Result<usize, frame::Error> {
    let len = announce
        .encode(payload_scratch)
        .map_err(|_| frame::Error::BufferTooSmall)?;
    let id = bitchat_proto::peer_id::peer_id(noise_key);
    let frame = Frame {
        version: 1,
        kind: TYPE_ANNOUNCE,
        ttl,
        timestamp,
        // No signature yet: Ed25519 arrives with the crypto layer. Claiming the flag
        // without the 64 bytes would make the frame undecodable, which is a bug the tests
        // caught by decoding what we just encoded.
        flags: 0,
        sender: &id,
        recipient: None,
        route: None,
        payload: &payload_scratch[..len],
        signature: None,
        consumed: 0,
    };
    frame::encode(&frame, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitchat_proto::frame::Flags;
    use bitchat_proto::tlv::Announce;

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
    const ME_ID: [u8; PEER_ID_LEN] = [0x99; PEER_ID_LEN];

    fn node() -> Node {
        Node::new(ME_ID)
    }

    fn announce<'a>(nickname: &'a [u8]) -> Announce<'a> {
        Announce {
            nickname: Some(nickname),
            noise_key: Some(&NOISE_KEY),
            signing_key: Some(&SIGNING_KEY),
            direct_neighbors: None,
            capabilities: Some(896),
            bridge_geohash: None,
        }
    }

    #[test]
    fn an_announce_from_a_well_behaved_peer_enters_the_table() {
        let mut node = node();
        let mut scratch = [0u8; 128];
        let mut buf = [0u8; 128];
        let mut out = [0u8; 128];
        let n = build_announce(
            &NOISE_KEY,
            &announce(b"alice"),
            1000,
            7,
            &mut scratch,
            &mut buf,
        )
        .unwrap();
        match node.on_frame(&mut buf[..n], 1000, &mut out) {
            Outcome::Peer {
                change: Change::New,
                relay: Some(6),
            } => {}
            other => panic!("expected a new peer to relay with ttl 6, got {other:?}"),
        }
        assert_eq!(node.peers.len(), 1);
        assert_eq!(node.peers.iter().next().unwrap().nickname(), b"alice");
    }

    #[test]
    fn a_spoofed_announce_is_counted_and_ignored() {
        let mut node = node();
        let mut scratch = [0u8; 128];
        let mut buf = [0u8; 128];
        let mut out = [0u8; 128];
        let n = build_announce(
            &NOISE_KEY,
            &announce(b"alice"),
            1000,
            7,
            &mut scratch,
            &mut buf,
        )
        .unwrap();
        // Rewrite the sender to someone else's ID: the key no longer matches.
        buf[14..22].copy_from_slice(&[0x77; 8]);
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, &mut out),
            Outcome::Ignored(Ignored::BadAnnounce(PeerError::IdMismatch))
        );
        assert!(node.peers.is_empty());
        assert_eq!(node.stats().bad_announcements, 1);
    }

    #[test]
    fn a_public_message_is_delivered_and_not_relayed_to_us() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let mut buf = [0u8; 64];
        let n = build_message(&sender, 1000, 2, b"hello mesh", &mut buf).unwrap();
        let mut out = [0u8; 64];
        match node.on_frame(&mut buf[..n], 1000, &mut out) {
            Outcome::Message {
                sender: got,
                timestamp,
                len,
                relay: Some(1),
            } => {
                assert_eq!(got, sender);
                assert_eq!(timestamp, 1000);
                assert_eq!(len, 10);
            }
            other => panic!("expected a message, got {other:?}"),
        }
    }

    #[test]
    fn a_message_for_someone_else_is_relayed_with_a_decremented_ttl() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let recipient = [0x22u8; 8];
        let payload = b"not for you";
        let frame = Frame {
            version: 1,
            kind: TYPE_MESSAGE,
            ttl: 3,
            timestamp: 1000,
            flags: Flags::HAS_RECIPIENT,
            sender: &sender,
            recipient: Some(&recipient),
            route: None,
            payload,
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 64];
        let n = frame::encode(&frame, &mut buf).unwrap();
        let mut out = [0u8; 64];
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, &mut out),
            Outcome::Relay { ttl: 2 }
        );
        assert_eq!(
            buf[2], 2,
            "the TTL in the caller's buffer is decremented in place"
        );
    }

    #[test]
    fn a_frame_at_ttl_one_stops_here() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let recipient = [0x22u8; 8];
        let frame = Frame {
            version: 1,
            kind: TYPE_MESSAGE,
            ttl: 1,
            timestamp: 1000,
            flags: Flags::HAS_RECIPIENT,
            sender: &sender,
            recipient: Some(&recipient),
            route: None,
            payload: b"end of the line",
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 64];
        let n = frame::encode(&frame, &mut buf).unwrap();
        let mut out = [0u8; 64];
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, &mut out),
            Outcome::Ignored(Ignored::TtlExpired)
        );
        assert_eq!(buf[2], 1, "a dropped frame is left as it arrived");
        assert_eq!(node.stats().ttl_expired, 1);
    }

    #[test]
    fn the_same_frame_twice_is_a_duplicate() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let mut buf = [0u8; 64];
        let n = build_message(&sender, 1000, 5, b"once", &mut buf).unwrap();
        let mut out = [0u8; 64];
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1000, &mut out),
            Outcome::Message { .. }
        ));
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, &mut out),
            Outcome::Ignored(Ignored::Duplicate)
        );
        assert_eq!(node.stats().duplicates, 1);
    }

    #[test]
    fn an_unknown_type_is_counted_and_relayed() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let frame = Frame {
            version: 1,
            kind: 0x25, // groupMessage: a type this port does not implement
            ttl: 4,
            timestamp: 1000,
            flags: 0,
            sender: &sender,
            recipient: None,
            route: None,
            payload: b"opaque",
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 64];
        let n = frame::encode(&frame, &mut buf).unwrap();
        let mut out = [0u8; 64];
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, &mut out),
            Outcome::Relay { ttl: 3 }
        );
        assert_eq!(node.stats().unknown, 1);
    }

    #[test]
    fn garbage_is_malformed_not_a_panic() {
        let mut node = node();
        let mut buf = [0xFFu8; 8];
        let mut out = [0u8; 64];
        assert_eq!(
            node.on_frame(&mut buf, 1000, &mut out),
            Outcome::Ignored(Ignored::Malformed)
        );
        assert_eq!(node.stats().malformed, 1);
    }

    #[test]
    fn a_fragmented_announce_reaches_the_same_place_as_a_whole_one() {
        // The point of reassembly: the app path must not care how the frame arrived.
        let mut node = node();
        let mut scratch = [0u8; 128];
        let mut whole = [0u8; 128];
        let n = build_announce(
            &NOISE_KEY,
            &announce(b"alice"),
            1000,
            7,
            &mut scratch,
            &mut whole,
        )
        .unwrap();

        let mut out = [0u8; 256];
        let id = [0xABu8; 8];
        let mut count = 0u16;
        let mut pieces = [[0u8; 64 + 13]; 4];
        let total = bitchat_proto::fragment::split(&whole[..n], 64, |index, total, chunk| {
            let len = bitchat_proto::fragment::write(
                &mut pieces[index as usize],
                &id,
                index,
                total,
                TYPE_ANNOUNCE,
                chunk,
            )?;
            count = total;
            assert!(len > 13);
            Ok(())
        })
        .unwrap();
        assert_eq!(total, count as usize);

        let mut last = None;
        for (i, piece) in pieces.iter().enumerate().take(total) {
            let len = 13 + core::cmp::min(64, n - i * 64);
            let mut buf = [0u8; 128];
            let payload = &piece[..len];
            // Wrap the fragment payload in a frame, as a real peer would.
            let frame = Frame {
                version: 1,
                kind: TYPE_FRAGMENT,
                ttl: 7,
                timestamp: 1000 + i as u64,
                flags: 0,
                sender: &[0x11u8; 8],
                recipient: None,
                route: None,
                payload,
                signature: None,
                consumed: 0,
            };
            let written = frame::encode(&frame, &mut buf).unwrap();
            last = Some(node.on_frame(&mut buf[..written], 1000, &mut out));
        }
        let complete = match last {
            Some(Outcome::Reassembled(complete)) => complete,
            other => panic!("expected the set to complete, got {other:?}"),
        };
        assert_eq!(complete.kind, TYPE_ANNOUNCE);
        assert_eq!(&out[..complete.len], &whole[..n]);

        // Feeding the rebuilt frame back in takes the ordinary announce path.
        match node.on_frame(&mut out[..complete.len], 2000, &mut [0u8; 256]) {
            Outcome::Peer {
                change: Change::New,
                ..
            } => {}
            other => panic!("expected a new peer, got {other:?}"),
        }
        assert_eq!(node.peers.len(), 1);
    }
}
