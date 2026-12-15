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
//! * **fragment (0x20)** never reaches the app: it is reassembled into `out` and handed back
//!   as [`Outcome::Reassembled`], and the caller re-enters `on_frame` with those bytes, so a
//!   fragmented announce and an unfragmented one take exactly the same path — same dedup
//!   entry, same signature check, same peer table, same relay decision. Only one level can
//!   exist: a rebuilt frame that is itself a fragment is refused (upstream never fragments a
//!   fragment, `docs/research/03` §3.5), which is what keeps re-entry bounded.
//! * **TTL** is decremented on relay and the frame is not relayed at 1, which is the one thing
//!   the signature deliberately excludes so that this is allowed to happen. A rebuilt frame
//!   carries the TTL the sender put inside it, so it too loses exactly one hop per relay: the
//!   fragment envelopes carry their own TTLs, and those govern the fragments, not the frame
//!   they spell out. Nothing is decremented per fragment.
//! * **signatures** are checked, not assumed: an announce is verified against the signing key
//!   it carries (the announce is its own trust root), and a signed frame from a peer we know
//!   is verified against that peer's key. A frame whose signature does not verify is dropped
//!   **and not relayed** — forwarding a forgery is worse than dropping it, and a relay is where
//!   a forgery would otherwise outlive its author. Unsigned frames are still accepted (upstream
//!   clients are not obliged to sign every type) but counted, so the log says which peers we
//!   cannot check.
//!
//! Unknown types are counted and ignored, not dropped silently and not rejected: a peer may
//! be newer than us, and `AGENTS.md` §4 asks for exactly that behaviour.

use bitchat_proto::ed25519::{KeyPair, PublicKey};
use bitchat_proto::frame::{self, Flags, Frame};
use bitchat_proto::inner;
use bitchat_proto::peer_id::PEER_ID_LEN;
use bitchat_proto::signing::MAX_PREIMAGE_LEN;

use crate::dedup::{Key, Seen};
use crate::peer::{Change, Error as PeerError, PeerTable};
use crate::reassembly::{Complete, Error as ReassemblyError, Reassembler};

pub const TYPE_ANNOUNCE: u8 = 0x01;
pub const TYPE_MESSAGE: u8 = 0x02;
pub const TYPE_LEAVE: u8 = 0x03;
/// Noise handshake frames (0x10) and everything encrypted (0x11) are for the crypto layer;
/// the *inner* type inside the payload is a different table (`bitchat_proto::inner`).
pub const TYPE_NOISE_HANDSHAKE: u8 = 0x10;
pub const TYPE_NOISE_ENCRYPTED: u8 = 0x11;
pub const TYPE_FRAGMENT: u8 = 0x20;
/// `requestSync` (0x21): the neighbourhood-resync request, `bitchat_proto::request_sync`.
/// Link-local by construction — upstream always sends it with `ttl = 0` and refuses to
/// answer one with a nonzero TTL (`BLEService+BoardAndNoiseHandlers.swift:57-80`) — so it
/// is never relayed; a nonzero-TTL copy is ignored and counted, not relayed and not guessed.
pub const TYPE_REQUEST_SYNC: u8 = 0x21;

/// Why a frame did not become anything.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ignored {
    /// The bytes are not a frame this port can parse.
    Malformed,
    /// Seen within the dedup window.
    Duplicate,
    /// An announce that did not describe itself honestly, or did not fit the table.
    BadAnnounce(PeerError),
    /// The frame carries a signature that does not verify against the author's key. Dropped,
    /// never relayed: a forged frame must not travel further on our behalf.
    BadSignature,
    /// A type this port does not implement. Counted, not a failure.
    UnknownType(u8),
    /// A `requestSync` (0x21) that is not link-local (`ttl != 0`): no stock peer sends one,
    /// upstream refuses to answer it, and it never travels on (#108). Ignored on purpose,
    /// not unknown.
    SyncNotLinkLocal(u8),
    /// TTL reached zero: this node is the end of the line.
    TtlExpired,
    /// A fragment that completed nothing: it is parked, or it was the first of a set. The
    /// fields are the header it carried, because "pending" alone cannot distinguish a set that
    /// is still arriving from one whose other half we never recognised as belonging to it —
    /// which is the difference between patience and a bug (`docs/bringup-log.md` §6o).
    FragmentPending {
        id: [u8; 8],
        index: u16,
        total: u16,
        original_type: u8,
        chunk: usize,
    },
    /// A fragment set that was refused, with the reassembler's own verdict so the caller can
    /// say *which* rule failed: `BadIndex` (index ≥ total, or a second set claiming one ID with
    /// a different total), `Truncated`, `TooLarge` (a chunk or a set past the buffer), `Busy`
    /// (no free assembly slot). `docs/research/03` §3.5 — `index >= total` or `total == 0` is a
    /// malformed set, not an allocation request.
    FragmentRejected(ReassemblyError),
    /// An encrypted frame from a peer we hold no Noise session with. One cause: the session
    /// never finished. Another: it finished and was then evicted. Either way the sender thinks
    /// a session exists, so this is worth naming instead of lumping with the two failures below.
    NoSession,
    /// An encrypted frame whose ciphertext would not open under that session's key. The nonce is
    /// left untouched (`docs/bringup-log.md` §6h), so this is what a key mismatch in one
    /// direction looks like: our halves disagree about who sends with which key.
    DecryptFailed,
    /// Opened, but the bytes inside are not a `bitchat` inner payload, or do not fit the caller's
    /// buffer. The session is fine, so this points at the inner format rather than the crypto.
    BadInner,
    /// The frame's timestamp is more than ±120 s from our own clock — a replay, not live
    /// traffic (`docs/research/03` §7 point 9, upstream's freshness rule). Only enforced when
    /// the caller's clock is a wall clock, never on boot-relative milliseconds.
    Stale,
    /// A leave (`0x03`) without a valid signature. Unsigned leaves are not trusted: they would
    /// let any radio peer evict anyone from the table.
    UnsignedLeave,
    /// A `0x25` group message whose inner `senderSigningKey` is not on the group's stored roster
    /// (issues #17/#18). The AEAD tag and inner signature both checked out — authorship is proven
    /// — but the author is not a member, so the message is not displayed.
    NotGroupMember,
    /// An XX message 1 answered too soon after the last one from the same sender. Any 32-byte
    /// blob reads as a message 1, so without a throttle a flood resets the single incoming
    /// handshake slot at will and starves a real handshake.
    TooManyHandshakes,
}

/// What the caller should do with the frame it just handed over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Nothing to do. The reason is for the counter and the log.
    Ignored(Ignored),
    /// The peer table changed. `from` is the frame's sender, `relay` the TTL to forward
    /// with if the announce should also travel on: discovery beyond one hop depends on that,
    /// and it is the same frame.
    Peer {
        from: [u8; PEER_ID_LEN],
        change: Change,
        relay: Option<u8>,
    },
    /// The peer said goodbye (or we did). `relay` as above.
    Left {
        from: [u8; PEER_ID_LEN],
        relay: Option<u8>,
    },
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
    /// A fragment set completed; the rebuilt frame is `out[..complete.len]` and should be fed
    /// back in with `on_frame`. Feeding it back is what makes a fragmented announce, message
    /// or leave indistinguishable from a whole one: it earns its own dedup entry (so a second
    /// completion of the same set, or the same frame arriving whole, is a duplicate), its
    /// signature is verified, and its TTL decides the relay.
    Reassembled(Complete),
    /// A `requestSync` (0x21) arrived for us. Link-local (`ttl = 0`), so there is no relay:
    /// whether and how to answer is the caller's policy (#108 — the request must reach the
    /// caller as a known type, not die as `UnknownType(33)`).
    SyncRequest { sender: [u8; PEER_ID_LEN] },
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
    /// `requestSync` (0x21) frames accepted for us (#108) — counted separately from
    /// `unknown`, which used to absorb them.
    pub sync_requests: u32,
    pub fragments: u32,
    pub reassembled: u32,
    pub unknown: u32,
    pub relayed: u32,
    pub ttl_expired: u32,
    /// Frames that arrived with a signature.
    pub signed: u32,
    /// Signatures that verified against the author's key.
    pub verified: u32,
    /// Signatures that did not verify; those frames are dropped and not relayed.
    pub bad_signatures: u32,
    /// Signed frames from a peer we have no key for. Accepted, but uncheckable.
    pub unverifiable: u32,
    /// Frames dropped by the ±120 s timestamp freshness rule.
    pub stale: u32,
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
    /// `wall_ms` is the peer-clock estimate used only for the ±120 s freshness check;
    /// `mono_ms` is a monotonic clock (uptime) used for every lifetime — dedup, reassembly,
    /// peer last_seen — so a clock re-sync can never age the whole table out at once.
    pub fn on_frame(
        &mut self,
        buf: &mut [u8],
        wall_ms: u64,
        mono_ms: u64,
        out: &mut [u8],
    ) -> Outcome {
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
        let signed = frame.flags & Flags::HAS_SIGNATURE != 0;
        if signed {
            self.stats.signed = self.stats.signed.saturating_add(1);
        }
        if self.seen.check_and_insert(key, mono_ms) {
            self.stats.duplicates = self.stats.duplicates.saturating_add(1);
            return Outcome::Ignored(Ignored::Duplicate);
        }

        // Upstream's freshness rule (±120 s, `docs/research/03` §7 point 9): a captured signed
        // frame replayed after the 300 s dedup window must not re-enter the mesh. Only
        // enforceable on a wall clock — boot-relative ms cannot be compared to a peer's stamp.
        const WALL_CLOCK_FLOOR_MS: u64 = 86_400_000; // 1 day: no real boot is that old, in ms
        if wall_ms >= WALL_CLOCK_FLOOR_MS && timestamp != 0 && timestamp.abs_diff(wall_ms) > 120_000
        {
            self.stats.stale = self.stats.stale.saturating_add(1);
            return Outcome::Ignored(Ignored::Stale);
        }

        if is_fragment {
            self.stats.fragments = self.stats.fragments.saturating_add(1);
            return match self.reassembler.accept(frame.payload, mono_ms, out) {
                Ok(Some(complete)) => {
                    // "Never fragment a fragment" (`docs/research/03` §3.5). A rebuilt frame
                    // that is itself a fragment frame would send the caller straight back into
                    // this branch, and a peer could nest that as deep as the fragment budget
                    // allows — each level costing the caller's stack, which this node has
                    // already spent 4 KB of on signing preimages. One level is all that is
                    // legitimate, so one level is all that is handed back.
                    if rebuilt_is_fragment(out, complete.len) {
                        // One level of reassembly, never two. `Truncated` is the honest label:
                        // the rebuilt frame is a fragment frame, which is not a whole frame.
                        return Outcome::Ignored(Ignored::FragmentRejected(
                            ReassemblyError::Nested,
                        ));
                    }
                    self.stats.reassembled = self.stats.reassembled.saturating_add(1);
                    Outcome::Reassembled(complete)
                }
                Ok(None) => {
                    // A fragment of a still-incomplete set: the envelope itself travels on
                    // (multi-hop fragmented traffic would die at the first relay otherwise),
                    // TTL permitting. The dedup above already stopped a second copy of the
                    // same envelope, so relaying here cannot loop a fragment back and forth.
                    self.relay_or_drop(buf, ttl)
                }
                Err(e) => Outcome::Ignored(Ignored::FragmentRejected(e)),
            };
        }

        if announces_here {
            self.stats.announcements = self.stats.announcements.saturating_add(1);
            // Announce payloads are TLVs; a patient parser here would only hide the fact that
            // the announce is checked by the same code the vector tests cover.
            return match bitchat_proto::tlv::Announce::parse(frame.payload) {
                Ok(announce) => {
                    // The announce is its own trust root: the signing key it carries is the one
                    // that must have signed it. A present-but-invalid signature is a forgery
                    // attempt or a bug, and neither deserves a table entry.
                    if signed {
                        // One `MAX_PREIMAGE_LEN` scratch, not two, and only on the signed path:
                        // this used to be 4 KB reserved at the top of `on_frame` for every frame
                        // including fragments, and on the peripheral route that spike wrote past
                        // the 37 KB task stack (`docs/bringup-log.md` §6l).
                        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
                        let checked = announce
                            .signing_key
                            .and_then(|key| PublicKey::from_bytes(key).ok())
                            .map(|key| key.verify_frame(&frame, &mut preimage));
                        match checked {
                            Some(Ok(())) => {
                                self.stats.verified = self.stats.verified.saturating_add(1);
                            }
                            Some(Err(_)) => {
                                self.stats.bad_signatures =
                                    self.stats.bad_signatures.saturating_add(1);
                                return Outcome::Ignored(Ignored::BadSignature);
                            }
                            // Signed, but the announce carries no usable signing key: it cannot
                            // be checked, so it is treated as unsigned rather than trusted.
                            None => {
                                self.stats.unverifiable = self.stats.unverifiable.saturating_add(1);
                            }
                        }
                    }
                    match self.peers.upsert(frame.sender, &announce, mono_ms) {
                        Ok(change) => {
                            // Relaying an announce is how the rest of the mesh learns about a
                            // peer, so the caller gets both facts: the table changed, and here
                            // is the TTL to forward with.
                            let relay = self.decrement_ttl(buf, ttl);
                            Outcome::Peer {
                                from: sender,
                                change,
                                relay,
                            }
                        }
                        Err(error) => {
                            if matches!(error, PeerError::TableFull) {
                                // A *valid* announce that failed only because the table is
                                // full still deserves to travel on: flooding is how a
                                // full-table node's neighbours learn the peer exists.
                                self.relay_or_drop(buf, ttl)
                            } else {
                                self.stats.bad_announcements =
                                    self.stats.bad_announcements.saturating_add(1);
                                Outcome::Ignored(Ignored::BadAnnounce(error))
                            }
                        }
                    }
                }
                Err(_) => {
                    self.stats.bad_announcements = self.stats.bad_announcements.saturating_add(1);
                    Outcome::Ignored(Ignored::BadAnnounce(PeerError::Incomplete))
                }
            };
        }

        // Everything else: if it is signed and we hold the author's key, check it before the
        // frame is either delivered or forwarded.
        if signed {
            match self.peers.get(&sender).map(|peer| peer.signing_key) {
                Some(key) => match PublicKey::from_bytes(&key) {
                    Ok(key) => {
                        // One scratch, declared here rather than at the top of the function: an
                        // unsigned frame must not cost 2 KB of a stack that has other users.
                        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
                        match key.verify_frame(&frame, &mut preimage) {
                            Ok(()) => {
                                self.stats.verified = self.stats.verified.saturating_add(1);
                            }
                            Err(_) => {
                                self.stats.bad_signatures =
                                    self.stats.bad_signatures.saturating_add(1);
                                return Outcome::Ignored(Ignored::BadSignature);
                            }
                        }
                    }
                    Err(_) => {
                        self.stats.unverifiable = self.stats.unverifiable.saturating_add(1);
                    }
                },
                None => {
                    self.stats.unverifiable = self.stats.unverifiable.saturating_add(1);
                }
            }
        }

        if !for_us {
            return self.relay_or_drop(buf, ttl);
        }

        match kind {
            TYPE_LEAVE => {
                // Signature verification above already dropped a *forged* signed leave;
                // an unsigned one is dropped here. Either way an attacker cannot evict a
                // peer from the table with one frame.
                if !signed {
                    return Outcome::Ignored(Ignored::UnsignedLeave);
                }
                self.peers.remove(&sender);
                let relay = self.decrement_ttl(buf, ttl);
                Outcome::Left {
                    from: sender,
                    relay,
                }
            }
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
            TYPE_REQUEST_SYNC => {
                // Deliberate, not unknown (#108): the app's neighbourhood-resync request. It
                // is link-local by construction — a nonzero-TTL copy is not a shape a stock
                // peer sends and not one we answer — so anything but ttl 0 is ignored and
                // counted, never relayed.
                if ttl != 0 {
                    self.stats.ttl_expired = self.stats.ttl_expired.saturating_add(1);
                    return Outcome::Ignored(Ignored::SyncNotLinkLocal(ttl));
                }
                self.stats.sync_requests = self.stats.sync_requests.saturating_add(1);
                Outcome::SyncRequest { sender }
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

    /// Dedup check only, for a frame the caller wants to *deliver* (not relay) when fresh:
    /// returns true when the frame was already seen (a duplicate), false when it is new
    /// and has just been inserted into the ring.
    pub fn dedup_only(&mut self, buf: &[u8], mono_ms: u64) -> bool {
        match frame::decode(buf) {
            Ok(f) => {
                let dup = self.seen.check_and_insert(Key::for_frame(&f), mono_ms);
                if dup {
                    self.stats.duplicates = self.stats.duplicates.saturating_add(1);
                }
                dup
            }
            Err(_) => false,
        }
    }

    /// Dedup plus forward for a frame the caller's router handles outside the mesh (a
    /// directed Noise frame addressed to someone else, or a group `0x25` fanout copy):
    /// a fresh frame with TTL to spare is relayed, a repeat is a duplicate, and a frame
    /// at its last hop is expired. The frame's TTL is decremented in place.
    pub fn relay_outside_mesh(&mut self, buf: &mut [u8], mono_ms: u64) -> Outcome {
        let (key, ttl) = match frame::decode(buf) {
            Ok(f) => (Key::for_frame(&f), f.ttl),
            Err(_) => return Outcome::Ignored(Ignored::Malformed),
        };
        if self.seen.check_and_insert(key, mono_ms) {
            self.stats.duplicates = self.stats.duplicates.saturating_add(1);
            return Outcome::Ignored(Ignored::Duplicate);
        }
        self.relay_or_drop(buf, ttl)
    }

    /// Drop peers that have gone quiet, and returns how many.
    pub fn expire_peers(&mut self, mono_ms: u64) -> usize {
        self.peers.expire(mono_ms, PEER_TIMEOUT_MS)
    }
}

/// Whether the frame that a fragment set rebuilt is itself a fragment frame.
///
/// The fragment header's `original_type` is only what the sender claimed, so this reads the
/// rebuilt frame's own header instead: that byte is what the next [`Node::on_frame`] call will
/// branch on. A frame that does not decode is not refused here — the re-entry reports
/// [`Ignored::Malformed`] for it, which is the same answer a whole frame would get.
fn rebuilt_is_fragment(rebuilt: &[u8], len: usize) -> bool {
    rebuilt
        .get(..len)
        .and_then(|frame| frame::decode(frame).ok())
        .is_some_and(|frame| frame.kind == TYPE_FRAGMENT)
}

/// The scratch buffers a signed build needs.
///
/// Two, not one: the announce TLVs and the signing preimage are both built here, and the
/// preimage must be at least [`MAX_PREIMAGE_LEN`] bytes. Passing them together keeps the
/// builders' signatures readable and makes it obvious to a firmware caller how much stack it
/// is committing to.
pub struct Scratch<'a> {
    /// Where the announce TLVs are encoded.
    pub payload: &'a mut [u8],
    /// Where the signing preimage is built; [`MAX_PREIMAGE_LEN`] bytes.
    pub preimage: &'a mut [u8],
}

/// Why a frame could not be built.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuildError {
    Frame(frame::Error),
    /// The signing preimage did not fit `preimage_scratch` (see
    /// [`bitchat_proto::signing::MAX_PREIMAGE_LEN`]).
    Signing,
}

impl From<frame::Error> for BuildError {
    fn from(e: frame::Error) -> Self {
        BuildError::Frame(e)
    }
}

/// Build a *signed* public message frame.
///
/// Upstream signs public messages as well as announces, and a peer that verifies will drop an
/// unsigned one, so there is no unsigned variant: `keys` is the author, and `preimage_scratch`
/// must be [`MAX_PREIMAGE_LEN`] bytes.
pub fn build_message<'a>(
    keys: &KeyPair,
    sender: &'a [u8; PEER_ID_LEN],
    timestamp: u64,
    ttl: u8,
    payload: &'a [u8],
    preimage_scratch: &mut [u8],
    out: &'a mut [u8],
) -> Result<usize, BuildError> {
    let unsigned = Frame {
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
    encode_signed(keys, &unsigned, preimage_scratch, out)
}

/// Sign `unsigned`, then encode it with the signature attached.
///
/// The preimage is built from the frame *before* the signature is attached, which is the same
/// thing a verifier reconstructs from the frame on the wire, so the two cannot disagree.
fn encode_signed(
    keys: &KeyPair,
    unsigned: &Frame<'_>,
    preimage_scratch: &mut [u8],
    out: &mut [u8],
) -> Result<usize, BuildError> {
    let signature = keys
        .sign_frame(unsigned, preimage_scratch)
        .map_err(|_| BuildError::Signing)?;
    let wire = bitchat_proto::ed25519::with_signature(unsigned, &signature);
    Ok(frame::encode(&wire, out)?)
}

/// Build an announce frame whose sender is derived from its own Noise key, which is what a
/// well-behaved peer sends and what [`Node::on_frame`] checks.
pub fn build_announce(
    keys: &KeyPair,
    noise_key: &[u8; 32],
    announce: &bitchat_proto::tlv::Announce<'_>,
    timestamp: u64,
    ttl: u8,
    scratch: Scratch<'_>,
    out: &mut [u8],
) -> Result<usize, BuildError> {
    let Scratch { payload, preimage } = scratch;
    let len = announce
        .encode(payload)
        .map_err(|_| BuildError::Frame(frame::Error::BufferTooSmall))?;
    let id = bitchat_proto::peer_id::peer_id(noise_key);
    let unsigned = Frame {
        version: 1,
        kind: TYPE_ANNOUNCE,
        ttl,
        timestamp,
        flags: 0,
        sender: &id,
        recipient: None,
        route: None,
        payload: &payload[..len],
        signature: None,
        consumed: 0,
    };
    encode_signed(keys, &unsigned, preimage, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peer::MAX_PEERS;
    use bitchat_proto::fragment;
    use bitchat_proto::frame::Flags;
    use bitchat_proto::request_sync;
    use bitchat_proto::tlv::Announce;

    const NOISE_KEY: [u8; 32] = [
        0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae,
        0xaf, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xbb, 0xbc, 0xbd,
        0xbe, 0xbf,
    ];
    const ME_ID: [u8; PEER_ID_LEN] = [0x99; PEER_ID_LEN];

    /// A deterministic Ed25519 identity for the tests. 0x21 repeated is not a secret.
    const SEED: [u8; 32] = [0x21; 32];

    fn keys() -> KeyPair {
        KeyPair::from_seed(&SEED)
    }

    fn node() -> Node {
        Node::new(ME_ID)
    }

    /// An announce that carries the public half of [`keys`], i.e. what `build_announce` signs.
    fn announce<'a>(nickname: &'a [u8], signing_key: &'a [u8; 32]) -> Announce<'a> {
        Announce {
            nickname: Some(nickname),
            noise_key: Some(&NOISE_KEY),
            signing_key: Some(signing_key),
            direct_neighbors: None,
            capabilities: Some(896),
            bridge_geohash: None,
        }
    }

    /// Build a signed announce from [`keys`] and return its length.
    fn build(keys: &KeyPair, nickname: &[u8], timestamp: u64, ttl: u8, out: &mut [u8]) -> usize {
        let public = keys.public_key().as_bytes();
        let mut payload = [0u8; 128];
        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
        build_announce(
            keys,
            &NOISE_KEY,
            &announce(nickname, &public),
            timestamp,
            ttl,
            Scratch {
                payload: &mut payload,
                preimage: &mut preimage,
            },
            out,
        )
        .unwrap()
    }

    #[test]
    fn an_announce_from_a_well_behaved_peer_enters_the_table() {
        let mut node = node();
        let mut buf = [0u8; 256];
        let mut out = [0u8; 128];
        let n = build(&keys(), b"alice", 1000, 7, &mut buf);
        match node.on_frame(&mut buf[..n], 1000, 1000, &mut out) {
            Outcome::Peer {
                change: Change::New,
                relay: Some(6),
                ..
            } => {}
            other => panic!("expected a new peer to relay with ttl 6, got {other:?}"),
        }
        assert_eq!(node.peers.len(), 1);
        assert_eq!(node.peers.iter().next().unwrap().nickname(), b"alice");
    }

    #[test]
    fn a_spoofed_announce_is_counted_and_ignored() {
        // An *unsigned* announce is the only way to reach the id check: with a signature, the
        // sender field is inside the preimage, so a rewritten sender fails verification first.
        let mut node = node();
        let public = keys().public_key().as_bytes();
        let mut payload = [0u8; 128];
        let len = announce(b"alice", &public).encode(&mut payload).unwrap();
        let id = bitchat_proto::peer_id::peer_id(&NOISE_KEY);
        let frame = Frame {
            version: 1,
            kind: TYPE_ANNOUNCE,
            ttl: 7,
            timestamp: 1000,
            flags: 0,
            sender: &id,
            recipient: None,
            route: None,
            payload: &payload[..len],
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 256];
        let n = frame::encode(&frame, &mut buf).unwrap();
        let mut out = [0u8; 128];
        // The sender no longer equals SHA-256(noise key)[0..8].
        buf[14..22].copy_from_slice(&[0x77; 8]);
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Ignored(Ignored::BadAnnounce(PeerError::IdMismatch))
        );
        assert!(node.peers.is_empty());
        assert_eq!(node.stats().bad_announcements, 1);
    }

    #[test]
    fn a_public_message_is_delivered_and_not_relayed_to_us() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let mut buf = [0u8; 256];
        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
        let n = build_message(
            &keys(),
            &sender,
            1000,
            2,
            b"hello mesh",
            &mut preimage,
            &mut buf,
        )
        .unwrap();
        let mut out = [0u8; 64];
        match node.on_frame(&mut buf[..n], 1000, 1000, &mut out) {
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
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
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
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Ignored(Ignored::TtlExpired)
        );
        assert_eq!(buf[2], 1, "a dropped frame is left as it arrived");
        assert_eq!(node.stats().ttl_expired, 1);
    }

    #[test]
    fn the_same_frame_twice_is_a_duplicate() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let mut buf = [0u8; 256];
        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
        let n = build_message(&keys(), &sender, 1000, 5, b"once", &mut preimage, &mut buf).unwrap();
        let mut out = [0u8; 64];
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Message { .. }
        ));
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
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
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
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
            node.on_frame(&mut buf, 1000, 1000, &mut out),
            Outcome::Ignored(Ignored::Malformed)
        );
        assert_eq!(node.stats().malformed, 1);
    }

    #[test]
    fn a_fragmented_announce_reaches_the_same_place_as_a_whole_one() {
        // The point of reassembly: the app path must not care how the frame arrived.
        let mut node = node();
        let mut whole = [0u8; 256];
        let n = build(&keys(), b"alice", 1000, 7, &mut whole);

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
            last = Some(node.on_frame(&mut buf[..written], 1000, 1000, &mut out));
        }
        let complete = match last {
            Some(Outcome::Reassembled(complete)) => complete,
            other => panic!("expected the set to complete, got {other:?}"),
        };
        assert_eq!(complete.kind, TYPE_ANNOUNCE);
        assert_eq!(&out[..complete.len], &whole[..n]);

        // Feeding the rebuilt frame back in takes the ordinary announce path.
        match node.on_frame(&mut out[..complete.len], 2000, 2000, &mut [0u8; 256]) {
            Outcome::Peer {
                change: Change::New,
                ..
            } => {}
            other => panic!("expected a new peer, got {other:?}"),
        }
        assert_eq!(node.peers.len(), 1);
    }

    // --- reassembly re-entry -------------------------------------------------
    //
    // A fragment set is only half the story: the rebuilt frame has to take the path a whole
    // frame takes. These four tests pin that, including the two properties that stop it from
    // being a loop or a second delivery: the rebuilt frame's own dedup key, and the refusal to
    // rebuild a fragment.

    /// Wrap one fragment payload in a `0x20` frame, as a peer would, and hand it over.
    fn feed_fragment(node: &mut Node, payload: &[u8], timestamp: u64, out: &mut [u8]) -> Outcome {
        let sender = [0x11u8; 8];
        let wire = Frame {
            version: 1,
            kind: TYPE_FRAGMENT,
            ttl: 7,
            timestamp,
            flags: 0,
            sender: &sender,
            recipient: None,
            route: None,
            payload,
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 128];
        let n = frame::encode(&wire, &mut buf).expect("fragment frame");
        node.on_frame(&mut buf[..n], timestamp, timestamp, out)
    }

    /// Split `frame` into 64-byte fragments, feed all of them, and return the last outcome
    /// together with a copy of the rebuilt frame — i.e. the bytes the caller re-enters with.
    fn reassemble(
        node: &mut Node,
        frame: &[u8],
        id: [u8; fragment::FRAGMENT_ID_LEN],
    ) -> (Outcome, std::vec::Vec<u8>) {
        let mut pieces = [[0u8; fragment::FRAGMENT_HEADER_LEN + 64]; 8];
        let mut lens = [0usize; 8];
        let original = frame::decode(frame)
            .expect("the frame to fragment decodes")
            .kind;
        let total = fragment::split(frame, 64, |index, total, chunk| {
            let len = fragment::write(
                &mut pieces[index as usize],
                &id,
                index,
                total,
                original,
                chunk,
            )?;
            lens[index as usize] = len;
            Ok(())
        })
        .expect("the frame splits");
        let mut out = [0u8; 512];
        let mut last = Outcome::Ignored(Ignored::FragmentPending {
            id: [0; 8],
            index: 0,
            total: 1,
            original_type: 0,
            chunk: 0,
        });
        for i in 0..total {
            last = feed_fragment(node, &pieces[i][..lens[i]], 1000 + i as u64, &mut out);
        }
        let len = match last {
            Outcome::Reassembled(complete) => complete.len,
            _ => 0,
        };
        (last, out[..len].to_vec())
    }

    /// The same frame, whole and in fragments, must end in the same outcome — the fragmentation
    /// is the transport's business, not the application's. "Exactly once" is the dedup layer's
    /// answer: the rebuilt frame is keyed like any other, so a re-delivered set is a duplicate.
    #[test]
    fn a_rebuilt_frame_produces_the_same_outcome_as_a_whole_one_exactly_once() {
        let mut buf = [0u8; 256];
        let n = build(&keys(), b"alice", 1000, 7, &mut buf);
        // `on_frame` decrements the TTL of a frame in the caller's buffer, so both paths start
        // from their own copy of the same bytes.
        let whole = buf[..n].to_vec();
        let mut scratch = [0u8; 128];

        let mut fragmented = node();
        let (completion, rebuilt) = reassemble(&mut fragmented, &whole, [0xA1; 8]);
        assert!(
            matches!(completion, Outcome::Reassembled(_)),
            "the set completes, got {completion:?}"
        );
        // The fragment envelopes themselves relayed on the way in (multi-hop fragmentation);
        // the rebuilt frame must add exactly what a whole frame adds.
        let envelope_relays = fragmented.stats().relayed;
        assert_eq!(
            &rebuilt[..],
            &whole[..],
            "the rebuilt frame is the frame that was fragmented"
        );

        let mut whole_node = node();
        let mut whole = whole;
        let whole_outcome = whole_node.on_frame(&mut whole, 1000, 1000, &mut scratch);
        assert!(
            matches!(
                whole_outcome,
                Outcome::Peer {
                    change: Change::New,
                    relay: Some(6),
                    ..
                }
            ),
            "the whole announce tables the peer and relays at ttl 6, got {whole_outcome:?}"
        );
        assert_eq!(
            fragmented.stats().announcements,
            0,
            "a fragment set is not an announce until it is rebuilt and re-entered"
        );

        // The caller's re-entry: same path, same outcome — the peer is tabled, verified and
        // given the same relay TTL a whole announce would get.
        let mut rebuilt = rebuilt;
        let outcome = fragmented.on_frame(&mut rebuilt, 1000, 1000, &mut scratch);
        assert_eq!(outcome, whole_outcome);
        assert_eq!(fragmented.peers.len(), 1);
        assert_eq!(fragmented.stats().announcements, 1);
        assert_eq!(fragmented.stats().verified, 1);
        assert_eq!(
            fragmented.stats().relayed,
            envelope_relays + whole_node.stats().relayed,
            "envelopes relayed on the way in, then the rebuilt frame exactly once"
        );

        // Feed the rebuilt frame again, and the frame whole: both are the same message, so the
        // dedup entry the re-entry created catches them. No second delivery, no second relay.
        let relayed = fragmented.stats().relayed;
        assert_eq!(
            fragmented.on_frame(&mut rebuilt, 2000, 2000, &mut scratch),
            Outcome::Ignored(Ignored::Duplicate)
        );
        let mut copy = whole.clone();
        assert_eq!(
            fragmented.on_frame(&mut copy, 3000, 3000, &mut scratch),
            Outcome::Ignored(Ignored::Duplicate),
            "the same frame whole and in fragments is one message"
        );
        assert_eq!(fragmented.stats().announcements, 1);
        assert_eq!(fragmented.stats().relayed, relayed);
    }

    /// Fragments are unsigned, so the rebuilt frame is the first thing a signature can be
    /// checked on — and it is checked, with the same answer a whole forgery gets: dropped, not
    /// forwarded.
    #[test]
    fn a_forged_announce_in_fragments_is_dropped_and_not_relayed() {
        let mut forged = [0u8; 256];
        let n = build(&keys(), b"alice", 1000, 7, &mut forged);
        // One byte inside the nickname TLV: the signature covers it.
        forged[22] ^= 0x01;

        let mut node = node();
        let (completion, rebuilt) = reassemble(&mut node, &forged[..n], [0xB1; 8]);
        assert!(
            matches!(completion, Outcome::Reassembled(_)),
            "the fragment set itself is intact and unsigned, got {completion:?}"
        );

        let envelope_relays = node.stats().relayed;
        let mut rebuilt = rebuilt;
        let mut scratch = [0u8; 128];
        assert_eq!(
            node.on_frame(&mut rebuilt, 1000, 1000, &mut scratch),
            Outcome::Ignored(Ignored::BadSignature)
        );
        assert_eq!(node.stats().bad_signatures, 1);
        assert_eq!(node.stats().verified, 0);
        assert_eq!(
            node.stats().relayed,
            envelope_relays,
            "only the unsigned envelopes travelled; the forged frame itself is not forwarded"
        );
        assert!(node.peers.is_empty(), "and it does not enter the table");
        assert_eq!(
            rebuilt[2], 7,
            "the TTL of a dropped frame is left as its author sent it"
        );
    }

    /// The hop count of a rebuilt frame is the TTL the sender put inside it: one decrement per
    /// relay, not one per fragment. The fragments' own TTLs governed the fragments, which are
    /// gone by now.
    #[test]
    fn a_rebuilt_frame_loses_exactly_one_hop() {
        let sender = [0x11u8; 8];
        let recipient = [0x22u8; 8];
        let payload = [0x42u8; 100];
        let wire = Frame {
            version: 1,
            kind: TYPE_MESSAGE,
            ttl: 4,
            timestamp: 2000,
            flags: Flags::HAS_RECIPIENT,
            sender: &sender,
            recipient: Some(&recipient),
            route: None,
            payload: &payload,
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 256];
        let n = frame::encode(&wire, &mut buf).expect("message frame");

        let mut node = node();
        let (completion, rebuilt) = reassemble(&mut node, &buf[..n], [0xC1; 8]);
        let fragments = match completion {
            Outcome::Reassembled(_) => 3,
            other => panic!("expected a completed set, got {other:?}"),
        };
        assert_eq!(fragments, 3, "a 138-byte frame at 64 bytes per fragment");

        let mut rebuilt = rebuilt;
        let mut scratch = [0u8; 64];
        assert_eq!(
            node.on_frame(&mut rebuilt, 2000, 2000, &mut scratch),
            Outcome::Relay { ttl: 3 },
            "three fragments still cross one hop"
        );
        assert_eq!(
            rebuilt[2], 3,
            "the TTL is decremented in place for the caller"
        );

        // A retry of the same message in a fresh set reassembles again but is a duplicate, so
        // the message is neither delivered nor relayed a second time — only the retry's own
        // envelopes (a different fragment id) crossed.
        let before_retry = node.stats().relayed;
        let (retry, retry_rebuilt) = reassemble(&mut node, &buf[..n], [0xC2; 8]);
        assert!(matches!(retry, Outcome::Reassembled(_)));
        let mut retry_rebuilt = retry_rebuilt;
        assert_eq!(
            node.on_frame(&mut retry_rebuilt, 3000, 3000, &mut scratch),
            Outcome::Ignored(Ignored::Duplicate)
        );
        assert!(
            node.stats().relayed <= before_retry + fragments,
            "the retry added at most its envelopes, never a second relay of the message"
        );
    }

    /// One level of reassembly, never two (`docs/research/03` §3.5, "never fragment a
    /// fragment"): a set that rebuilds into a fragment frame is refused, which is what bounds
    /// the caller's re-entry to a single pass.
    #[test]
    fn a_rebuilt_frame_that_is_itself_a_fragment_is_refused() {
        // A real fragment frame, then fragmented again: the outer set rebuilds into `0x20`.
        let mut inner = [0u8; 128];
        let n = feed_shape(&mut inner);
        assert_eq!(
            frame::decode(&inner[..n]).map(|frame| frame.kind),
            Ok(TYPE_FRAGMENT)
        );

        let mut node = node();
        let (completion, _) = reassemble(&mut node, &inner[..n], [0xD1; 8]);
        assert_eq!(
            completion,
            Outcome::Ignored(Ignored::FragmentRejected(ReassemblyError::Nested)),
            "a fragment of a fragment is not a frame this node puts together"
        );
        assert_eq!(node.stats().reassembled, 0);
    }

    /// A `0x20` frame with a real fragment payload in it, and its length.
    fn feed_shape(buf: &mut [u8]) -> usize {
        let mut payload = [0u8; 32];
        let len = fragment::write(&mut payload, &[0x11; 8], 0, 1, TYPE_ANNOUNCE, &[0x22; 16])
            .expect("fragment payload");
        let wire = Frame {
            version: 1,
            kind: TYPE_FRAGMENT,
            ttl: 5,
            timestamp: 4000,
            flags: 0,
            sender: &[0x33u8; 8],
            recipient: None,
            route: None,
            payload: &payload[..len],
            signature: None,
            consumed: 0,
        };
        frame::encode(&wire, buf).expect("fragment frame")
    }

    /// Missing, out-of-order and repeated fragments must not produce a delivery, and the one
    /// that completes the set must. The mesh layer is the only place that can be asserted: a
    /// half-assembled set never becomes an `Outcome` at all.
    #[test]
    fn a_set_with_a_hole_delivers_nothing_until_it_is_complete() {
        let mut whole = [0u8; 256];
        let n = build(&keys(), b"alice", 1000, 7, &mut whole);
        let mut pieces = [[0u8; fragment::FRAGMENT_HEADER_LEN + 64]; 8];
        let mut lens = [0usize; 8];
        let total = fragment::split(&whole[..n], 64, |index, total, chunk| {
            let len = fragment::write(
                &mut pieces[index as usize],
                &[0xE1; 8],
                index,
                total,
                TYPE_ANNOUNCE,
                chunk,
            )?;
            lens[index as usize] = len;
            Ok(())
        })
        .expect("splits");
        assert_eq!(total, 3);

        let mut node = node();
        let mut out = [0u8; 512];
        // Index 0 and 2 with index 1 missing.
        // Incomplete sets relay the envelope onward (multi-hop fragmentation), TTL 7 -> 6.
        assert!(matches!(
            feed_fragment(&mut node, &pieces[0][..lens[0]], 1, &mut out),
            Outcome::Relay { ttl: 6 }
        ));
        assert!(matches!(
            feed_fragment(&mut node, &pieces[2][..lens[2]], 2, &mut out),
            Outcome::Relay { ttl: 6 }
        ));
        // A byte-for-byte repeat of index 0 is stopped by dedup before the reassembler sees
        // it. A repeat that differs only in its timestamp gets past dedup and is caught by the
        // reassembler instead (`Reassembler::duplicates`, covered next to the reassembler);
        // either way the set keeps its place and delivers nothing early.
        assert_eq!(
            feed_fragment(&mut node, &pieces[0][..lens[0]], 1, &mut out),
            Outcome::Ignored(Ignored::Duplicate)
        );
        assert_eq!(node.stats().duplicates, 1);
        assert!(matches!(
            feed_fragment(&mut node, &pieces[0][..lens[0]], 3, &mut out),
            Outcome::Relay { ttl: 6 }
        ));
        assert_eq!(
            node.stats().duplicates,
            1,
            "a resend is not a second duplicate"
        );
        assert_eq!(node.peers.len(), 0, "nothing is tabled from a partial set");
        assert_eq!(node.stats().announcements, 0);

        // The hole filled late still completes, and in index order.
        let completion = feed_fragment(&mut node, &pieces[1][..lens[1]], 4, &mut out);
        let complete = match completion {
            Outcome::Reassembled(complete) => complete,
            other => panic!("expected the set to complete, got {other:?}"),
        };
        assert_eq!(&out[..complete.len], &whole[..n]);
    }

    // --- signatures ---------------------------------------------------------

    #[test]
    fn a_signed_announce_verifies_and_is_counted() {
        let mut node = node();
        let mut buf = [0u8; 256];
        let n = build(&keys(), b"alice", 1000, 7, &mut buf);
        assert_eq!(
            frame::decode(&buf[..n]).unwrap().signature.map(|s| s.len()),
            Some(64),
            "build_announce produces the 64 signature bytes"
        );

        let mut out = [0u8; 128];
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Peer {
                change: Change::New,
                ..
            }
        ));
        assert_eq!(node.stats().signed, 1);
        assert_eq!(node.stats().verified, 1);
        assert_eq!(node.stats().bad_signatures, 0);
    }

    /// The announce is its own trust root, so a signature that does not match the key it
    /// carries must be refused — and refused *before* the table grows.
    #[test]
    fn an_announce_with_a_broken_signature_is_dropped() {
        let mut node = node();
        let mut buf = [0u8; 256];
        let n = build(&keys(), b"alice", 1000, 7, &mut buf);
        // Flip a payload bit (inside the nickname TLV): the signature covers it.
        buf[20] ^= 0x01;

        let mut out = [0u8; 128];
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Ignored(Ignored::BadSignature)
        );
        assert!(node.peers.is_empty(), "a forgery must not enter the table");
        assert_eq!(node.stats().bad_signatures, 1);
    }

    /// Another key's signature over the same frame is not this peer's signature.
    #[test]
    fn an_announce_signed_by_the_wrong_key_is_dropped() {
        let mut node = node();
        let other = KeyPair::from_seed(&[0x77u8; 32]);
        let mut buf = [0u8; 256];
        let n = build(&other, b"alice", 1000, 7, &mut buf);
        // Rewrite the signing key TLV to our own key: the frame now claims a key that did
        // not sign it.
        let public = keys().public_key().as_bytes();
        let key_at = buf[..n]
            .windows(32)
            .position(|w| w == other.public_key().as_bytes())
            .expect("the announce carries the signer's key");
        buf[key_at..key_at + 32].copy_from_slice(&public);

        let mut out = [0u8; 128];
        assert_eq!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Ignored(Ignored::BadSignature)
        );
        assert_eq!(node.stats().bad_signatures, 1);
    }

    /// A message from a peer in the table: verified, delivered, relayed as usual.
    #[test]
    fn a_signed_message_from_a_known_peer_verifies() {
        let mut node = node();
        let keys = keys();
        let mut buf = [0u8; 256];
        let n = build(&keys, b"alice", 1000, 7, &mut buf);
        let mut out = [0u8; 128];
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Peer { .. }
        ));

        let sender = bitchat_proto::peer_id::peer_id(&NOISE_KEY);
        let mut msg = [0u8; 256];
        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
        let m = build_message(
            &keys,
            &sender,
            2000,
            3,
            b"hello mesh",
            &mut preimage,
            &mut msg,
        )
        .unwrap();
        assert!(matches!(
            node.on_frame(&mut msg[..m], 2000, 2000, &mut out),
            Outcome::Message { relay: Some(2), .. }
        ));
        assert_eq!(node.stats().verified, 2, "the announce and the message");
        assert_eq!(node.stats().bad_signatures, 0);
    }

    /// A forged message from a known peer is dropped *and* not relayed, which is the case
    /// that matters: otherwise a relay would carry a forgery onward under our name.
    #[test]
    fn a_forged_message_from_a_known_peer_is_dropped_not_relayed() {
        let mut node = node();
        let keys = keys();
        let mut buf = [0u8; 256];
        let n = build(&keys, b"alice", 1000, 7, &mut buf);
        let mut out = [0u8; 128];
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Peer { .. }
        ));

        let sender = bitchat_proto::peer_id::peer_id(&NOISE_KEY);
        let mut msg = [0u8; 256];
        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
        let m = build_message(
            &keys,
            &sender,
            2000,
            4,
            b"hello mesh",
            &mut preimage,
            &mut msg,
        )
        .unwrap();
        // Change one payload byte after signing.
        let last = m - 64 - 1;
        msg[last] ^= 0x80;

        // The announce above was relayed, so count relays from here.
        let relayed_before = node.stats().relayed;
        assert_eq!(
            node.on_frame(&mut msg[..m], 2000, 2000, &mut out),
            Outcome::Ignored(Ignored::BadSignature)
        );
        assert_eq!(node.stats().bad_signatures, 1);
        assert_eq!(
            node.stats().relayed,
            relayed_before,
            "a forgery must not be forwarded"
        );
        assert_eq!(msg[2], 4, "the TTL of a dropped frame is left alone");
    }

    /// A signature we cannot check is accepted but counted: refusing every signed frame from
    /// an unknown peer would make the first contact after a restart impossible.
    #[test]
    fn a_signed_message_from_an_unknown_peer_is_accepted_but_counted() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let mut msg = [0u8; 256];
        let mut preimage = [0u8; MAX_PREIMAGE_LEN];
        let n = build_message(
            &keys(),
            &sender,
            1000,
            3,
            b"nobody",
            &mut preimage,
            &mut msg,
        )
        .unwrap();
        let mut out = [0u8; 64];
        assert!(matches!(
            node.on_frame(&mut msg[..n], 1000, 1000, &mut out),
            Outcome::Message { .. }
        ));
        assert_eq!(node.stats().unverifiable, 1);
        assert_eq!(node.stats().verified, 0);
    }

    /// Unsigned frames stay acceptable — an old client, or a type upstream does not sign —
    /// but they are not counted as verified.
    #[test]
    fn an_unsigned_frame_is_accepted_and_not_counted_as_verified() {
        let mut node = node();
        let sender = [0x11u8; 8];
        let frame = Frame {
            version: 1,
            kind: TYPE_MESSAGE,
            ttl: 3,
            timestamp: 1000,
            flags: 0,
            sender: &sender,
            recipient: None,
            route: None,
            payload: b"plain",
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 64];
        let n = frame::encode(&frame, &mut buf).unwrap();
        let mut out = [0u8; 64];
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1000, 1000, &mut out),
            Outcome::Message { .. }
        ));
        assert_eq!(node.stats().signed, 0);
        assert_eq!(node.stats().verified, 0);
    }

    #[test]
    fn an_incomplete_fragment_envelope_is_relayed_until_the_ttl_runs_out() {
        let mut node = node();
        let mut out = [0u8; 512];
        // One fragment of a two-part set, TTL 7: the envelope must travel on (ttl 6).
        let mut frag = [0u8; 96];
        let plen = fragment::write(&mut frag, &[7u8; 8], 0, 2, TYPE_MESSAGE, b"part-one")
            .expect("fragment");
        let payload = &frag[..plen];
        let outcome = feed_fragment(&mut node, payload, 1000, &mut out);
        assert!(
            matches!(outcome, Outcome::Relay { ttl: 6 }),
            "a pending fragment relays with the TTL decremented: {outcome:?}"
        );
        // The same envelope at TTL 1 is not relayed.
        let sender = [0x11u8; 8];
        let wire = Frame {
            version: 1,
            kind: TYPE_FRAGMENT,
            ttl: 1,
            timestamp: 1001,
            flags: 0,
            sender: &sender,
            recipient: None,
            route: None,
            payload,
            signature: None,
            consumed: 0,
        };
        let mut buf = [0u8; 128];
        let n = frame::encode(&wire, &mut buf).unwrap();
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1001, 1001, &mut out),
            Outcome::Ignored(Ignored::TtlExpired)
        ));
    }

    #[test]
    fn a_valid_announce_that_fails_only_with_table_full_is_relayed_on() {
        let mut node = node();
        let mut out = [0u8; 256];
        // Fill all MAX_PEERS slots with valid announces. The peer id is SHA-256 of the
        // *noise* key, so each announce needs its own.
        let build_with_noise = |i: u8, out: &mut [u8]| {
            let seed = [i; 32];
            let keys = KeyPair::from_seed(&seed);
            let mut noise = [0u8; 32];
            noise[0] = i;
            let public = keys.public_key().as_bytes();
            let mut payload = [0u8; 128];
            let mut preimage = [0u8; MAX_PREIMAGE_LEN];
            let a = Announce {
                nickname: Some(b"peer"),
                noise_key: Some(&noise),
                signing_key: Some(&public),
                direct_neighbors: None,
                capabilities: Some(896),
                bridge_geohash: None,
            };
            let id = bitchat_proto::peer_id::peer_id(&noise);
            let plen = a.encode(&mut payload).unwrap();
            let unsigned = Frame {
                version: 1,
                kind: TYPE_ANNOUNCE,
                ttl: 7,
                timestamp: 1000 + i as u64,
                flags: 0,
                sender: &id,
                recipient: None,
                route: None,
                payload: &payload[..plen],
                signature: None,
                consumed: 0,
            };
            encode_signed(&keys, &unsigned, &mut preimage, out).expect("signed announce")
        };
        for i in 0..MAX_PEERS as u8 {
            let n = build_with_noise(i, &mut out);
            let mut buf = [0u8; 256];
            buf[..n].copy_from_slice(&out[..n]);
            match node.on_frame(&mut buf[..n], 1000 + i as u64, 1000 + i as u64, &mut out) {
                Outcome::Peer { .. } => {}
                other => panic!("slot {i} should have tabled: {other:?}"),
            }
        }
        // The next valid announce cannot be tabled — but it is not ours to drop.
        let n = build_with_noise(0xEE, &mut out);
        let mut buf = [0u8; 256];
        buf[..n].copy_from_slice(&out[..n]);
        assert!(
            matches!(
                node.on_frame(&mut buf[..n], 2000, 2000, &mut out),
                Outcome::Relay { ttl: 6 }
            ),
            "a TableFull announce is flooded, not dropped"
        );
    }

    /// Upstream's ±120 s freshness rule: a replayed frame (stamp far from our wall clock) is
    /// dropped as stale; a fresh one passes; and the rule is inert on a boot-relative clock.
    #[test]
    fn a_stale_frame_is_dropped_and_a_fresh_one_passes() {
        let now: u64 = 1_766_000_000_000; // a wall clock
        let sender = [0x11u8; 8];
        let make = |timestamp: u64| {
            let wire = Frame {
                version: 1,
                kind: TYPE_MESSAGE,
                ttl: 7,
                timestamp,
                flags: 0,
                sender: &sender,
                recipient: None,
                route: None,
                payload: b"ping",
                signature: None,
                consumed: 0,
            };
            let mut buf = [0u8; 64];
            let n = frame::encode(&wire, &mut buf).unwrap();
            buf[..n].to_vec()
        };
        let mut node = node();
        let mut out = [0u8; 64];
        // 200 s old: stale.
        let mut stale = make(now - 200_000);
        assert!(matches!(
            node.on_frame(&mut stale, now, now, &mut out),
            Outcome::Ignored(Ignored::Stale)
        ));
        // 60 s old: fine.
        let mut fresh = make(now - 60_000);
        assert!(matches!(
            node.on_frame(&mut fresh, now, now, &mut out),
            Outcome::Message { .. }
        ));
        // Same old stamp on a boot-relative clock (5 s uptime): no wall clock, no rule.
        let mut boot = make(999_999_999);
        assert!(matches!(
            node.on_frame(&mut boot, 5_000, 5_000, &mut out),
            Outcome::Message { .. }
        ));
    }

    /// A leave must be signed and verify: unsigned leaves are dropped, signed ones evict.
    #[test]
    fn an_unsigned_leave_is_ignored_and_a_signed_one_evicts() {
        let mut node = node();
        let mut out = [0u8; 256];
        // Table alice.
        let n = build(&keys(), b"alice", 1_000, 7, &mut out);
        let mut buf = [0u8; 256];
        buf[..n].copy_from_slice(&out[..n]);
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1_000, 1_000, &mut out),
            Outcome::Peer { .. }
        ));
        let alice = bitchat_proto::peer_id::peer_id(&NOISE_KEY);
        let sender = alice;
        let leave = |signed: bool, timestamp: u64, out: &mut [u8]| {
            let wire = Frame {
                version: 1,
                kind: TYPE_LEAVE,
                ttl: 7,
                timestamp,
                flags: if signed { Flags::HAS_SIGNATURE } else { 0 },
                sender: &sender,
                recipient: None,
                route: None,
                payload: b"",
                signature: None,
                consumed: 0,
            };
            if signed {
                let mut preimage = [0u8; MAX_PREIMAGE_LEN];
                encode_signed(&keys(), &wire, &mut preimage, out).unwrap()
            } else {
                frame::encode(&wire, out).unwrap()
            }
        };
        // Unsigned: ignored, alice stays.
        let mut buf = [0u8; 256];
        let n = leave(false, 2_000, &mut buf);
        assert!(matches!(
            node.on_frame(&mut buf[..n], 2_000, 2_000, &mut out),
            Outcome::Ignored(Ignored::UnsignedLeave)
        ));
        assert_eq!(node.peers.len(), 1, "an unsigned leave evicts nobody");
        // Signed by alice: evicts and relays.
        let mut buf = [0u8; 256];
        let n = leave(true, 3_000, &mut buf);
        assert!(matches!(
            node.on_frame(&mut buf[..n], 3_000, 3_000, &mut out),
            Outcome::Left { relay: Some(6), .. }
        ));
        assert!(node.peers.is_empty(), "a signed leave evicts");
    }

    /// A plaintext `requestSync` (0x21) frame from a sender id, with an empty GCS filter —
    /// the shape the phone's small variants carry (#108: 18–20 B payloads, flags 0x03).
    fn sync_request(timestamp: u64, ttl: u8, out: &mut [u8]) -> usize {
        let mut payload = [0u8; 64];
        let len = request_sync::RequestSync {
            p: 1,
            m: 1,
            data: &[],
            types: Some(&[0x07, 0x00]),
            since_timestamp: None,
            fragment_id_filter: None,
        }
        .encode(&mut payload)
        .unwrap();
        let sender = bitchat_proto::peer_id::peer_id(&NOISE_KEY);
        let wire = Frame {
            version: 1,
            kind: TYPE_REQUEST_SYNC,
            ttl,
            timestamp,
            flags: Flags::HAS_SIGNATURE,
            sender: &sender,
            recipient: None,
            route: None,
            payload: &payload[..len],
            signature: None,
            consumed: 0,
        };
        // A sync request travels plain (it precedes any session); the flags bit only says the
        // envelope shape upstream emits. Encode unsigned: the mesh dispatch under test does
        // not consult the signature for this type.
        let mut wire = wire;
        wire.flags = 0;
        frame::encode(&wire, out).unwrap()
    }

    #[test]
    fn a_link_local_sync_request_is_a_sync_request_not_an_unknown_type() {
        let mut node = node();
        let mut buf = [0u8; 256];
        let mut out = [0u8; 128];
        let n = sync_request(1_000, 0, &mut buf);
        match node.on_frame(&mut buf[..n], 1_000, 1_000, &mut out) {
            Outcome::SyncRequest { sender } => {
                assert_eq!(sender, bitchat_proto::peer_id::peer_id(&NOISE_KEY));
            }
            other => panic!("expected a sync request, got {other:?}"),
        }
        assert_eq!(node.stats().sync_requests, 1);
        assert_eq!(node.stats().unknown, 0, "0x21 is a known type now (#108)");
    }

    #[test]
    fn a_nonzero_ttl_sync_request_is_ignored_on_purpose_and_never_relayed() {
        // Upstream always sends ttl=0 and refuses to answer a nonzero-TTL copy
        // (BLEService+BoardAndNoiseHandlers.swift:57-80); so do we — ignored and counted,
        // and the frame must not travel on either.
        let mut node = node();
        let mut buf = [0u8; 256];
        let mut out = [0u8; 128];
        let n = sync_request(1_000, 4, &mut buf);
        assert!(matches!(
            node.on_frame(&mut buf[..n], 1_000, 1_000, &mut out),
            Outcome::Ignored(Ignored::SyncNotLinkLocal(4))
        ));
        assert_eq!(node.stats().sync_requests, 0);
        assert_eq!(node.stats().relayed, 0, "a sync request is never relayed");
    }
}
