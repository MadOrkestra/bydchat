//! The node: one frame in, one [`Event`] out — with the sessions and the mesh behind it.
//!
//! This is the piece that did not exist: `bitchat-mesh` could decide *what* a frame means
//! and `bitchat-noise` could encrypt, but nothing drove a handshake, kept the resulting
//! session, or turned an encrypted payload back into an inner type. Everything here is
//! written to be called from one task, in order: no locks, no timers of its own, no I/O.
//!
//! What the node does with each frame it is handed:
//!
//! | Frame type | Action |
//! |---|---|
//! | `0x01` announce | mesh: id + signature check, peer table, relay |
//! | `0x10` handshake | one XX step; produces the reply frame and, when XX finishes, a [`Session`] |
//! | `0x11` encrypted | look up the session by sender, decrypt, parse the inner type |
//! | `0x02` message, `0x03` leave, `0x20` fragment, other | mesh: deliver, relay or drop |
//!
//! A `0x20` fragment is the one case that gets two passes: the mesh layer rebuilds the frame
//! into `out`, and [`Node::on_reassembled`] moves it into the receive buffer and sends it
//! through this same router, so a fragmented announce, message or handshake is decrypted,
//! verified, tabled and delivered by exactly the code an unfragmented one uses
//! (`docs/STATUS.md` §4 decision 5).
//!
//! A handshake is symmetric: any node may start one, and a node answers one that arrives.
//! Two slots (one outgoing, one incoming) are enough for the hardware this project has —
//! one BLE link to one peer at a time (`docs/STATUS.md` §4, decision 0a).
//!
//! Buffers: every method writes into a slice the caller owns. `buf` holds the frame that
//! arrived, and `received` says how much of it that is — the rest is spare capacity, which is
//! where a rebuilt frame goes, so that the frame never has to be decoded against bytes that
//! belong to an earlier one (`AGENTS.md` §4). `out` holds what the node produces: a handshake
//! reply, a decrypted inner body, or the payload of a public message, always as `out[..len]`.
//! Moving a public message's payload into `out` (instead of leaving it in the frame) is what
//! lets a caller read a reassembled message without knowing how long the rebuilt frame was.

use bitchat_mesh::node::{self as mesh, Outcome};
use bitchat_mesh::peer::Change;
use bitchat_mesh::reassembly::Complete;
use bitchat_noise::{HandshakeState, Role};
use bitchat_proto::frame::{self, Flags, Frame};
use bitchat_proto::inflate;
use bitchat_proto::inner::Inner;
use bitchat_proto::peer_id::PEER_ID_LEN;

use crate::group;
use crate::identity::{Identity, MAX_NICKNAME, Nickname};
use crate::session::{Error, Session};

/// Sessions kept at once: the board's supported number of simultaneous DM partners.
///
/// **Four is a deliberate ceiling, not a leftover** (#76): each `Session` carries two
/// cipher states plus bookkeeping in the node's fixed 12 KiB stack temporary, and the RAM
/// budget (`research/05` §2.1) is what bounds the table. A fifth DM partner evicts the
/// STALEST session (least recently used — `store`), never an arbitrary live one, and the
/// evicted partner re-establishes lazily on its next DM. Raising this needs a re-measured
/// budget, not a one-line change — see `KNOWN-LIMITATIONS.md` ("session table capacity").
pub const MAX_SESSIONS: usize = 4;
/// Minimum gap between an answered XX message 1 and a *different* sender's message 1.
const HANDSHAKE_MIN_GAP_MS: u64 = 2_000;

/// TTL on the frames this node originates. Upstream's default is 7.
pub const DEFAULT_TTL: u8 = 7;

/// One discovered user, as a USERS list row wants it (#74): the peer id (the DM target),
/// the nickname bytes the announce carried, and the presence verdict at the caller's clock.
pub struct User<'a> {
    pub id: [u8; PEER_ID_LEN],
    pub nickname: &'a [u8],
    /// Announced within [`mesh::PEER_TIMEOUT_MS`] — online, not merely seen.
    pub online: bool,
}

/// Largest inner plaintext this node will encrypt or accept in one call.
pub const MAX_INNER: usize = 512;

/// Order a USERS list in place: online first, then nickname ascending (byte-wise on
/// nicknames a peer chose — the same order the peer table itself uses; a case-fold here
/// would disagree with it for no user benefit). Unstable, and equal (online, nickname) rows
/// may reorder — the list holds one row per peer id, so ties are nickname-ties between
/// different users and either order is honest. The pure half of the USERS decision logic —
/// the firmware only draws what this ordered (#74).
pub fn order_users(users: &mut [User]) {
    users.sort_unstable_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.nickname.cmp(b.nickname))
    });
}
/// How many private groups (shared keys) a node holds.
pub const MAX_GROUPS: usize = 4;
/// Group IDs remembered from traffic we saw but could not open. The id travels in the clear in
/// a `0x25` envelope, so a group we hold no key for is still a group we know exists — that is
/// what makes it discoverable instead of invisible.
/// Four, not more: `Node` is a stack temporary on the ESP32 and the budget test in
/// `tests/loopback.rs` has only ~96 bytes of headroom (`docs/bringup-log.md` §6l — a 22.9 KB
/// node once walked the stack 21 KB past the bottom and panicked before the radio was up).
pub const MAX_SEEN_GROUPS: usize = 4;

/// What [`Node::on_frame`] or one of the `send_*` methods did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// Nothing was delivered. `reason` is the mesh layer's own verdict, named so a transport
    /// can say *why* in one log line instead of guessing — a run that only prints "ignored"
    /// cannot tell a duplicate from an unimplemented frame type, which is exactly the
    /// question the first `p5` run could not answer. `kind` is the frame's type byte when the
    /// header decoded, `None` when even that failed.
    Ignored {
        kind: Option<u8>,
        reason: mesh::Ignored,
    },
    /// A peer announced itself. `relay` is the TTL to forward the announce with, if it should
    /// travel on (discovery beyond one hop depends on it): the frame's TTL is already
    /// decremented in place in the caller's buffer.
    Peer {
        peer: [u8; PEER_ID_LEN],
        new: bool,
        relay: Option<u8>,
    },
    /// A peer said goodbye.
    Left { peer: [u8; PEER_ID_LEN] },
    /// A public message for us. Its `len` payload bytes are `out[..len]`, the same place a
    /// decrypted private body arrives — see the module docs. `relay` is the TTL to forward the
    /// whole frame with (already decremented in place in the caller's buffer): a public message
    /// is delivered *and* flooded, which is how a mesh reaches peers that are not adjacent.
    Public {
        from: [u8; PEER_ID_LEN],
        timestamp: u64,
        len: usize,
        relay: Option<u8>,
    },
    /// A decrypted private group message (frame 0x25). `len` payload bytes are in `out[..len]`
    /// as [`Plaintext`] fields borrowed from it — see [`group::open`]; the caller gets the
    /// parsed fields via `out` plus this event's ids. `relay` is the TTL to forward the whole
    /// frame with, if it should travel on (group messages are fanout, like public ones).
    Group {
        from: [u8; PEER_ID_LEN],
        group_id: [u8; group::GROUP_ID_LEN],
        nickname: [u8; 32],
        nickname_len: usize,
        len: usize,
        relay: Option<u8>,
    },
    /// A frame to forward: `len` bytes at the start of the buffer passed to
    /// [`Node::on_frame`], with its TTL already decremented in place. `len` is the received
    /// length for a frame that arrived whole, and the rebuilt length for a frame this node put
    /// back together from fragments — a transport that forwards fragments therefore gives its
    /// outbound planning the whole rebuilt frame, not the last fragment of it.
    Relay { ttl: u8, len: usize },
    /// We answered a handshake step: `len` bytes to send back to `peer`.
    /// `established` means this node now holds a session for it.
    Handshake {
        peer: Option<[u8; PEER_ID_LEN]>,
        len: usize,
        established: bool,
        /// Which message of XX this was: 1 (we answered a fresh message 1 with message 2),
        /// 2 (we dialled, this read their message 2 and message 3 left) or 3 (we answered,
        /// this read their message 3 and the session is up). The frame carries no such marker;
        /// it is what the state machine concluded, which is exactly what a report needs to say.
        step: u8,
        /// The payload length of the handshake message we received, and its first 8 bytes.
        ///
        /// XX does not state how long each message is: the length *is* the payload. A stock
        /// peer's message 2 is 96 bytes (e 32 + encrypted static 48 + encrypted payload 16), so
        /// any other length says something about how that peer pads the payload token — the
        /// difference between "our crypto is wrong" and "our framing is wrong" is not visible
        /// without these two numbers (`docs/bringup-log.md` §6k).
        in_len: usize,
        in_head: [u8; 8],
    },
    /// An encrypted payload opened: inner type `kind`, `len` bytes of body in `out`.
    Private {
        from: [u8; PEER_ID_LEN],
        kind: u8,
        len: usize,
    },
    /// A `requestSync` (0x21) arrived for us — the app's neighbourhood-resync request, which
    /// asks "tell me who you are" (#108). Link-local by construction, so there is no relay
    /// and no session needed; the payload is a `bitchat_proto::request_sync::RequestSync`
    /// and sits in `out[..len]` for the caller to parse, name in one log line, and answer
    /// per its own policy (throttled announce-RSR in bydchat). Previously these died as
    /// `Ignored::UnknownType(33)` once the answer throttle kicked in, which threw away the
    /// one recovery path a stock peer uses after a gap.
    SyncRequest { from: [u8; PEER_ID_LEN], len: usize },
    /// A group state arrived inside a session and **passed verification**: an invite (`0x06`) or
    /// a key update (`0x07`) whose signer fingerprint matches the session peer, whose
    /// creator/admin signature verified (against the pinned key for a group we already held), and
    /// whose creator/epoch did not regress. The group is now in the key table under this id with
    /// its roster stored, and `out[..name_len]` holds its name (issues #17/#18).
    GroupState {
        from: [u8; PEER_ID_LEN],
        group_id: [u8; group::GROUP_ID_LEN],
        epoch: u32,
        name_len: usize,
    },
    /// A frame that names us but cannot be handled (encrypted with no session, a handshake
    /// from a peer we were not expecting, an inner type that failed to parse).
    Unusable,
}

/// A handshake in progress.
struct Pending {
    handshake: HandshakeState,
    /// Who we are talking to, once known: the peer we dialled, or the sender of message 1.
    peer: Option<[u8; PEER_ID_LEN]>,
    /// Wall clock when this half-open state began (#100): a handshake that has not
    /// completed within [`HANDSHAKE_IN_FLIGHT_MS`] is dead — the link dropped mid-flight —
    /// and re-initiating past this age is the recovery, not a collision.
    started_ms: u64,
}

/// How long a half-open handshake is considered in flight (#100). A full XX round on a
/// live link takes well under a second; the stock app restarts a stalled handshake on its
/// own (§6i), so 15 s is several restart cycles of grace before re-initiation is allowed
/// to overwrite the state.
const HANDSHAKE_IN_FLIGHT_MS: u64 = 15_000;

pub struct Node {
    identity: Identity,
    mesh: mesh::Node,
    sessions: [Option<Session>; MAX_SESSIONS],
    /// Private groups we hold the shared key for (frame 0x25).
    groups: [Option<group::Group>; MAX_GROUPS],
    /// Group IDs seen on the wire, key or no key (`docs/research/03` §6: the id is cleartext).
    seen_groups: [[u8; group::GROUP_ID_LEN]; MAX_SEEN_GROUPS],
    seen_count: usize,
    outgoing: Option<Pending>,
    incoming: Option<Pending>,
    /// Last answered XX message 1: (sender, at). A fresh message 1 from a *different* sender
    /// inside the gap is a flood — any 32-byte blob resets the single incoming slot otherwise.
    last_handshake_answer: Option<([u8; PEER_ID_LEN], u64)>,
    /// Compressed frames expanded since construction. Not mesh policy — the mesh never learns a
    /// frame was compressed — so it is counted here, where the work happens.
    inflated: u32,
}

impl Node {
    pub fn new(identity: Identity) -> Self {
        let id = identity.peer_id();
        Self {
            identity,
            mesh: mesh::Node::new(id),
            sessions: [const { None }; MAX_SESSIONS],
            groups: [const { None }; MAX_GROUPS],
            seen_groups: [[0u8; group::GROUP_ID_LEN]; MAX_SEEN_GROUPS],
            seen_count: 0,
            outgoing: None,
            incoming: None,
            last_handshake_answer: None,
            inflated: 0,
        }
    }

    /// How many compressed frames this node has inflated. Zero on a link whose peers do not
    /// compress, which is the interesting number when a peer's frames stop being understood.
    pub fn inflated_count(&self) -> u32 {
        self.inflated
    }

    pub fn peer_id(&self) -> [u8; PEER_ID_LEN] {
        self.identity.peer_id()
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    pub fn stats(&self) -> mesh::Stats {
        self.mesh.stats()
    }

    pub fn session_count(&self) -> usize {
        self.sessions.iter().filter(|slot| slot.is_some()).count()
    }

    /// The peer ids of the live sessions, in slot order (`None` where a slot is empty) —
    /// a diagnostics read for the firmware log: a refused `0x11` next to this says whether
    /// the sender's session evaporated, was never adopted, or belongs to the other peer.
    pub fn session_peer_ids(&self) -> [Option<[u8; PEER_ID_LEN]>; MAX_SESSIONS] {
        let mut ids = [const { None }; MAX_SESSIONS];
        for (slot, id) in self.sessions.iter().zip(ids.iter_mut()) {
            if let Some(session) = slot {
                *id = Some(session.peer_id());
            }
        }
        ids
    }

    pub fn session(&self, peer: &[u8; PEER_ID_LEN]) -> Option<&Session> {
        self.sessions
            .iter()
            .flatten()
            .find(|session| &session.peer_id() == peer)
    }

    /// Drop the session with `peer`, if any. Used when a ciphertext from that peer will not
    /// open: after a link drop the peer may have re-handshaken into a *new* session (an
    /// initiator establishes by writing message 3, which can be lost to us), so our retained
    /// session is stale and every frame in both directions fails to decrypt. Dropping it makes
    /// the next frame a `NoSession`, which is what the caller's re-handshake trigger keys on —
    /// the same recovery the stock app performs ("Failed to decrypt … clearing session and
    /// re-initiating handshake", `BLENoisePacketHandler.handleEncrypted`).
    /// When the session with `peer` was established (`established_at`, #100): `None` when
    /// no session exists or the adopter never stamped it. A decrypt failure on a *young*
    /// session is an in-flight straggler from the previous epoch — the frame goes, the
    /// session stays; on an old session the peer's epoch really changed.
    pub fn session_established_at(&self, peer: &[u8; PEER_ID_LEN]) -> Option<u64> {
        self.sessions
            .iter()
            .flatten()
            .find(|session| &session.peer_id() == peer)
            .map(|session| session.established_at())
    }

    pub fn drop_session(&mut self, peer: &[u8; PEER_ID_LEN]) -> bool {
        let mut dropped = false;
        for slot in self.sessions.iter_mut() {
            if slot.as_ref().is_some_and(|s| &s.peer_id() == peer) {
                *slot = None;
                dropped = true;
            }
        }
        dropped
    }

    /// Our own announce, signed. `out` receives the frame.
    ///
    /// The two scratch buffers are explicit because both are large: `preimage` must be
    /// [`MAX_PREIMAGE_LEN`] and only the signing step touches it.
    pub fn announce(
        &mut self,
        timestamp: u64,
        preimage: &mut [u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        self.announce_with(timestamp, DEFAULT_TTL, 0, preimage, out)
    }

    /// An announce as a *reply to a sync request*, which is a different frame on the wire.
    ///
    /// Upstream's `RequestSyncManager` only accepts a response that is marked `isRSR` (flag
    /// `0x10`) and carries `ttl = 0`; an unsolicited or unmarked one is rejected
    /// (`docs/REQUEST_SYNC_MANAGER.md`: "Unsolicited RSR packets are rejected"). Without this,
    /// every answer we give a peer's `requestSync` is discarded and the peer simply asks again —
    /// one `p5` run logged 26 of them. The signature is unaffected: the signing preimage clears
    /// both `HAS_SIGNATURE` and `IS_RSR` (`bitchat_proto::signing::unsigned_frame`), which is
    /// exactly why a relay may re-mark a frame without breaking it.
    pub fn announce_rsr(
        &mut self,
        timestamp: u64,
        preimage: &mut [u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        self.announce_with(timestamp, 0, Flags::IS_RSR, preimage, out)
    }

    fn announce_with(
        &mut self,
        timestamp: u64,
        ttl: u8,
        flags: u8,
        preimage: &mut [u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let noise_public = self.identity.noise_public();
        let signing_public = self.identity.signing.public_key().as_bytes();
        let mut nickname = [0u8; MAX_NICKNAME];
        let announce = self
            .identity
            .announce(&noise_public, &signing_public, &mut nickname);

        let mut payload = [0u8; 192];
        let payload_len = announce
            .encode(&mut payload)
            .map_err(|_| Error::BufferTooSmall)?;
        let id = self.peer_id();
        let unsigned = Frame {
            version: 1,
            kind: mesh::TYPE_ANNOUNCE,
            ttl,
            timestamp,
            flags,
            sender: &id,
            recipient: None,
            route: None,
            payload: &payload[..payload_len],
            signature: None,
            consumed: 0,
        };
        let signature = self
            .identity
            .signing
            .sign_frame(&unsigned, preimage)
            .map_err(|_| Error::BufferTooSmall)?;
        let wire = bitchat_proto::ed25519::with_signature(&unsigned, &signature);
        frame::encode(&wire, out).map_err(|_| Error::BufferTooSmall)
    }

    /// Start an XX handshake with `peer`; `out` receives the first handshake frame.
    ///
    /// `ephemeral` is 32 bytes of CSPRNG output from the caller (the board's TRNG; fixed
    /// bytes in a test). The frame is addressed to `peer`, so a relay will not treat it as
    /// public.
    pub fn begin_handshake(
        &mut self,
        peer: &[u8; PEER_ID_LEN],
        ephemeral: [u8; 32],
        now_ms: u64,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        // #100: the one colliding case is an XX we are *answering* — their message 1
        // arrived, our message 2 left, message 3 is awaited (`incoming`). Initiating our
        // own XX with that peer anyway is what kept the board and the stock phone from
        // ever converging: the board re-initiated on every freshness-due announce while
        // the phone's handshake was mid-flight, the phone restarted on our stray message 1
        // (§6i), which overwrote the answered state, and the two sides chased each other's
        // handshakes for minutes — every DM of the churn window decrypt-failed into
        // oblivion. A fresh answered handshake with this peer means *their* handshake is
        // running: let it finish. (Re-initiating while only our own `outgoing` is pending
        // stays allowed — a lost message 1 with no reply is exactly when a retry with a
        // fresh ephemeral is the recovery, §6i.) Past the window the answered state is
        // dead (the link dropped mid-flight) and initiating is the recovery, not a
        // collision.
        if self.incoming.as_ref().is_some_and(|pending| {
            pending.peer.as_ref() == Some(peer)
                && now_ms.saturating_sub(pending.started_ms) < HANDSHAKE_IN_FLIGHT_MS
        }) {
            return Err(Error::HandshakeInFlight);
        }
        let mut handshake = HandshakeState::new(Role::Initiator, &[], self.identity.noise_static);
        handshake.set_ephemeral(ephemeral);
        let mut message = [0u8; 128];
        let len = handshake.write_message(&[], &mut message)?;
        self.outgoing = Some(Pending {
            handshake,
            peer: Some(*peer),
            started_ms: now_ms,
        });
        self.encode_handshake(peer, &message[..len], now_ms, out)
    }

    /// Encrypt an inner payload for a peer we have a session with.
    pub fn send_private(
        &mut self,
        peer: &[u8; PEER_ID_LEN],
        kind: u8,
        body: &[u8],
        ttl: u8,
        now_ms: u64,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        if body.len() + 1 > MAX_INNER {
            return Err(Error::BufferTooSmall);
        }
        let mut plaintext = [0u8; MAX_INNER];
        plaintext[0] = kind;
        plaintext[1..body.len() + 1].copy_from_slice(body);

        let session = self
            .sessions
            .iter_mut()
            .flatten()
            .find(|session| &session.peer_id() == peer)
            .ok_or(Error::NoSession)?;

        // + 20, not + 16: the bitchat transport prefixes a 4-byte nonce to the
        // 16-byte-tag ciphertext (NoiseSecurityConstants.transportCiphertextOverhead).
        let mut ciphertext = [0u8; MAX_INNER + bitchat_noise::BITCHAT_TRANSPORT_OVERHEAD];
        let len = session.seal(&plaintext[..body.len() + 1], &[], &mut ciphertext)?;
        // A used session is a live one: this stamp is what the table's stalest-eviction
        // measures (#76).
        session.stamp_used(now_ms);

        let id = self.peer_id();
        let frame = Frame {
            version: 1,
            kind: mesh::TYPE_NOISE_ENCRYPTED,
            ttl,
            timestamp: now_ms,
            flags: Flags::HAS_RECIPIENT,
            sender: &id,
            recipient: Some(peer),
            route: None,
            payload: &ciphertext[..len],
            signature: None,
            consumed: 0,
        };
        frame::encode(&frame, out).map_err(|_| Error::BufferTooSmall)
    }

    /// Drop peers that have gone quiet, returning how many. The window is the mesh layer's
    /// rule (`bitchat_mesh::node::PEER_TIMEOUT_MS`); a transport only has to call it on a
    /// timer, with the same clock it passes to [`Node::on_frame`].
    pub fn expire_peers(&mut self, mono_ms: u64) -> usize {
        self.mesh.expire_peers(mono_ms)
    }

    /// Our own public message, signed. `out` receives the frame.
    ///
    /// The payload is **raw UTF-8 text**, not an inner payload: `docs/research/03` §4 records
    /// that a public message (`0x02`) carries the text itself and that the author's nickname
    /// comes from the announce, not from the frame [S35]. Upstream signs these as well as
    /// announces (§7 point 6), so there is no unsigned variant to fall back to.
    ///
    /// `preimage` must be [`MAX_PREIMAGE_LEN`] and is only touched while signing, for the same
    /// reason as [`Node::announce`]: it is the one large scratch this crate needs.
    pub fn send_public(
        &mut self,
        body: &[u8],
        timestamp: u64,
        ttl: u8,
        preimage: &mut [u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let id = self.peer_id();
        mesh::build_message(
            &self.identity.signing,
            &id,
            timestamp,
            ttl,
            body,
            preimage,
            out,
        )
        .map_err(|_| Error::BufferTooSmall)
    }

    /// Handle one received frame.
    ///
    /// `buf[..received]` is the frame as it arrived; `buf[received..]` is spare capacity the
    /// node may use for a rebuilt frame, which is why the length is explicit: decoding a
    /// short write against whatever the buffer held before is how a length from the wire gets
    /// trusted, and `AGENTS.md` §4 forbids that.
    ///
    /// `buf` is mutated only where the protocol allows it: a relayed frame's TTL is
    /// decremented in place, and a rebuilt frame replaces the fragments that carried it.
    /// Payloads that have to be moved are copied into `out`.
    ///
    /// `ephemeral` is used only when a handshake step needs an ephemeral secret from this
    /// side (answering message 1). It is ignored otherwise, so a caller can pass a fresh one
    /// on every call.
    /// `wall_ms` feeds the ±120 s freshness check against peer stamps; `mono_ms` (uptime)
    /// feeds every lifetime the mesh keeps — dedup, reassembly, peer last_seen — so a clock
    /// re-sync never ages the peer table out in one jump (bench: header count flapped to
    /// 0/0 whenever the offset was re-adopted, 2026-12-14).
    pub fn on_frame(
        &mut self,
        buf: &mut [u8],
        received: usize,
        wall_ms: u64,
        mono_ms: u64,
        ephemeral: [u8; 32],
        out: &mut [u8],
    ) -> Event {
        let frame = match buf.get(..received) {
            Some(frame) => frame,
            // A length past the buffer is the caller's error, not the peer's; either way it
            // is not a frame.
            None => {
                return Event::Ignored {
                    kind: None,
                    reason: mesh::Ignored::Malformed,
                };
            }
        };
        let kind = match frame::decode(frame) {
            Ok(frame) => frame.kind,
            Err(_) => {
                return Event::Ignored {
                    kind: None,
                    reason: mesh::Ignored::Malformed,
                };
            }
        };

        // A compressed payload is inflated and the frame is rebuilt before anything else looks
        // at it, so every layer above sees plain bytes: a compressed *fragment* puts its
        // fragment header inside the DEFLATE stream (that is what a stock peer sends —
        // `docs/bringup-log.md` §6f), and a compressed message or announce is one too. Doing it
        // here rather than in each handler is the only way one place can be wrong.
        if frame::decode(&buf[..received])
            .map(|header| header.is_compressed())
            .unwrap_or(false)
        {
            return match self.inflate_frame(buf, received, out) {
                Some(len) => self.on_frame(buf, len, wall_ms, mono_ms, ephemeral, out),
                None => Event::Unusable,
            };
        }

        match kind {
            mesh::TYPE_NOISE_HANDSHAKE | mesh::TYPE_NOISE_ENCRYPTED | group::TYPE_GROUP_MESSAGE => {
                // A directed frame addressed to someone else is relayed, not consumed —
                // otherwise a multi-hop DM dies at the first relay. Group fanout (0x25)
                // additionally gets the mesh dedup, so the same group frame arriving on
                // two links is delivered once. 0x10/0x11 addressed to *us* are deliberately
                // not deduped here: a retransmitted handshake step or DM must be answered
                // again (the receipt goes out on every copy), which a dedup drop would stop.
                let directed_elsewhere = frame::decode(&buf[..received])
                    .ok()
                    .filter(|f| f.recipient.is_some())
                    .is_some_and(|f| {
                        let r = f.recipient.unwrap_or(&[]);
                        let n = core::cmp::min(r.len(), PEER_ID_LEN);
                        r.len() != PEER_ID_LEN || r[..n] != self.peer_id()[..n]
                    });
                if directed_elsewhere {
                    return match self.mesh.relay_outside_mesh(buf, mono_ms) {
                        mesh::Outcome::Relay { ttl } => Event::Relay { ttl, len: received },
                        mesh::Outcome::Ignored(reason) => Event::Ignored {
                            kind: Some(kind),
                            reason,
                        },
                        _ => Event::Ignored {
                            kind: Some(kind),
                            reason: mesh::Ignored::Malformed,
                        },
                    };
                }
                // Group fanout is delivered when fresh and dropped as a duplicate when a
                // second link carries the same frame — without this, one group message
                // arriving on two links is displayed twice.
                if kind == group::TYPE_GROUP_MESSAGE
                    && self.mesh.dedup_only(&buf[..received], mono_ms)
                {
                    return Event::Ignored {
                        kind: Some(kind),
                        reason: mesh::Ignored::Duplicate,
                    };
                }
                match kind {
                    mesh::TYPE_NOISE_HANDSHAKE => {
                        self.on_handshake(&mut buf[..received], ephemeral, wall_ms, mono_ms, out)
                    }
                    mesh::TYPE_NOISE_ENCRYPTED => {
                        self.on_encrypted(&mut buf[..received], out, mono_ms)
                    }
                    _ => self.on_group(buf, received, out),
                }
            }
            _ => self.on_mesh_frame(buf, received, wall_ms, mono_ms, ephemeral, out),
        }
    }

    /// The group IDs we hold a key for.
    pub fn group_ids(&self) -> impl Iterator<Item = &[u8; group::GROUP_ID_LEN]> {
        self.groups.iter().flatten().map(|g| &g.id)
    }

    /// Every group ID seen on the wire, whether or not we can open its traffic: readable
    /// groups first (with `true`), then ones we only know exist (with `false`). This is group
    /// *discovery* — a board that cannot decrypt a group still knows the room exists.
    pub fn seen_group_ids(&self) -> impl Iterator<Item = (&[u8; group::GROUP_ID_LEN], bool)> {
        self.group_ids().map(|id| (id, true)).chain(
            self.seen_groups[..self.seen_count]
                .iter()
                .filter_map(|id| match self.group_key(id) {
                    // Already listed above: the key table is the first half of this list.
                    Some(_) => None,
                    None => Some((id, false)),
                }),
        )
    }

    /// Note a group ID seen in a `0x25` envelope, key or no key. The envelope carries the id
    /// in the clear, so seeing a group is not the same as being able to read it.
    fn remember_group(&mut self, id: &[u8; group::GROUP_ID_LEN]) {
        if self.group_key(id).is_some()
            || self.seen_groups[..self.seen_count].iter().any(|g| g == id)
            || self.seen_count >= MAX_SEEN_GROUPS
        {
            return;
        }
        self.seen_groups[self.seen_count] = *id;
        self.seen_count += 1;
    }

    /// The peers we have tabled from announces: (peer id, nickname bytes). Ourselves is never
    /// listed: a relayed copy of our own announce upserts our own id into the mesh table, and a
    /// board must not offer itself as a chat in the dropdown (seen on c1+c2, 2026-12-14).
    pub fn peers(&self) -> impl Iterator<Item = ([u8; PEER_ID_LEN], &[u8])> {
        let own = self.identity.peer_id();
        self.mesh
            .peers
            .iter()
            .filter(move |p| p.id != own)
            .map(|p| (p.id, p.nickname()))
    }

    /// (active, total) peers in the table at `now_ms`: active = announced within
    /// [`mesh::PEER_TIMEOUT_MS`]. Total includes stale entries until `expire_peers` removes
    /// them, which is exactly the active/total split a room header wants to show.
    pub fn peer_counts(&self, mono_ms: u64) -> (usize, usize) {
        let mut active = 0;
        let mut total = 0;
        for p in self.mesh.peers.iter() {
            total += 1;
            if mono_ms.saturating_sub(p.last_seen_ms) <= mesh::PEER_TIMEOUT_MS {
                active += 1;
            }
        }
        (active, total)
    }

    /// One discovered user for a USERS list (#74): peer id, nickname bytes, and whether they
    /// are online (announced within [`mesh::PEER_TIMEOUT_MS`]) or only "seen" (tabled, stale).
    /// Ourselves is never listed, same rule as [`Node::peers`].
    pub fn users(&self, mono_ms: u64) -> impl Iterator<Item = User<'_>> {
        let own = self.identity.peer_id();
        self.mesh
            .peers
            .iter()
            .filter(move |p| p.id != own)
            .map(move |p| User {
                id: p.id,
                nickname: p.nickname(),
                online: mono_ms.saturating_sub(p.last_seen_ms) <= mesh::PEER_TIMEOUT_MS,
            })
    }

    /// Is this peer active at `now_ms` (announced within the timeout)?
    pub fn peer_active(&self, id: &[u8; PEER_ID_LEN], mono_ms: u64) -> bool {
        self.mesh
            .peers
            .get(id)
            .map(|p| mono_ms.saturating_sub(p.last_seen_ms) <= mesh::PEER_TIMEOUT_MS)
            .unwrap_or(false)
    }

    /// (active, total) members of a group we hold, at `now_ms`: total is the stored roster
    /// size, active counts roster members whose peer id is fresh in the peer table.
    /// `None` when the group is unknown or was joined by key only (no roster to count).
    pub fn group_counts(
        &self,
        id: &[u8; group::GROUP_ID_LEN],
        mono_ms: u64,
    ) -> Option<(usize, usize)> {
        let g = self.group_key(id)?;
        if !g.has_roster() {
            return None;
        }
        let mut active = 0;
        for m in &g.members[..g.member_count] {
            let pid = bitchat_proto::peer_id::peer_id(&m.signing_key);
            if self.peer_active(&pid, mono_ms) {
                active += 1;
            }
        }
        Some((active, g.member_count))
    }

    /// The nickname our announces carry (the settings screen edits this, #21).
    pub fn nickname(&self) -> &str {
        self.identity.nickname.as_str()
    }

    /// Replace the nickname, truncated to `MAX_NICKNAME` on a character boundary. The peer id
    /// does not change (it hashes the Noise key, not the name); the next announce carries the
    /// new one, which is why the caller re-announces.
    pub fn set_nickname(&mut self, nick: &str) {
        self.identity.nickname = Nickname::new(nick);
    }

    /// Store a group's shared key. Returns false when the table is full.
    pub fn join_group(&mut self, g: group::Group) -> bool {
        if let Some(slot) = self.groups.iter_mut().find(|s| s.is_none()) {
            *slot = Some(g);
            true
        } else {
            false
        }
    }

    /// The shared key for a group ID, if we hold it.
    pub fn group_key(&self, id: &[u8; group::GROUP_ID_LEN]) -> Option<&group::Group> {
        self.groups.iter().flatten().find(|g| &g.id == id)
    }

    /// Build an unsigned `0x25` group frame: seal `content` for `group_id` and wrap it.
    /// `nonce` is caller randomness (the board's TRNG; this crate has none).
    pub fn send_group(
        &mut self,
        group_id: &[u8; group::GROUP_ID_LEN],
        content: &[u8],
        ttl: u8,
        now_ms: u64,
        nonce: &[u8; group::NONCE_LEN],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let group = self
            .groups
            .iter()
            .flatten()
            .find(|g| &g.id == group_id)
            .copied()
            .ok_or(Error::NoSession)?;
        let nickname = self.identity.nickname.as_bytes();
        let mut payload = [0u8; 1280];
        // message id: 16 hex chars of the timestamp, the same UTF-8 shape a DM's id has
        let payload_len = group::seal(
            &group::SealInput {
                key: &group.key,
                group_id: &group.id,
                epoch: group.epoch,
                message_id: &hex16(now_ms),
                nickname,
                content,
                timestamp_ms: now_ms,
                signer: &self.identity.signing,
                nonce,
            },
            &mut payload,
        )
        .map_err(|_| Error::BufferTooSmall)?;
        let id = self.peer_id();
        group::build_frame(&id, ttl, now_ms, &payload[..payload_len], out)
            .map_err(|_| Error::BufferTooSmall)
    }

    /// A `0x25` frame arrived: decrypt with the group key if we hold it, verify the inner
    /// signature, deliver the content, and say whether to relay the frame onward.
    fn on_group(&mut self, buf: &mut [u8], received: usize, out: &mut [u8]) -> Event {
        let (sender, ttl, payload_len) = match frame::decode(&buf[..received]) {
            Ok(f) => {
                let mut sender = [0u8; PEER_ID_LEN];
                sender.copy_from_slice(f.sender);
                (sender, f.ttl, f.payload.len())
            }
            Err(_) => {
                return Event::Ignored {
                    kind: Some(group::TYPE_GROUP_MESSAGE),
                    reason: mesh::Ignored::Malformed,
                };
            }
        };
        // Fanout like a public message: decrement the TTL in place (byte 2 of the header) and
        // relay unless it has reached 1. This happens *before* the payload is borrowed so the
        // borrow checker is happy and so the payload is never copied out of `buf` — the header
        // (byte 2 included) never overlaps the payload, which `frame::decode` guarantees starts
        // after it.
        if payload_len > received {
            return Event::Unusable;
        }
        let payload_start = received - payload_len;
        let relay = if ttl > 1 {
            buf[2] = ttl - 1;
            Some(ttl - 1)
        } else {
            None
        };
        if payload_start < 3 {
            return Event::Unusable;
        }
        let payload = &buf[payload_start..received];
        let envelope = match group::decode_envelope(payload) {
            Ok(e) => e,
            Err(_) => {
                return Event::Ignored {
                    kind: Some(group::TYPE_GROUP_MESSAGE),
                    reason: mesh::Ignored::Malformed,
                };
            }
        };
        let mut id = [0u8; group::GROUP_ID_LEN];
        id.copy_from_slice(envelope.group_id);
        // Discovery first: this id is a group that exists, whether or not we can open it.
        self.remember_group(&id);
        let Some(g) = self.group_key(&id).copied() else {
            return Event::Ignored {
                kind: Some(group::TYPE_GROUP_MESSAGE),
                reason: mesh::Ignored::UnknownType(group::TYPE_GROUP_MESSAGE),
            };
        };
        let mut scratch = [0u8; 1280];
        let plain = match group::open(&g.key, payload, &mut scratch) {
            Ok(p) => p,
            Err(_) => {
                return Event::Ignored {
                    kind: Some(group::TYPE_GROUP_MESSAGE),
                    reason: mesh::Ignored::Malformed,
                };
            }
        };
        // Roster check (#18): the AEAD tag and the inner signature both passed, which proves the
        // payload was authored by `sender_key` — now that key must be on the group's stored
        // roster. A key-only join (`gjoin`, no invite) has no roster and skips this check.
        if g.has_roster() && !g.is_member_key(plain.sender_key) {
            return Event::Ignored {
                kind: Some(group::TYPE_GROUP_MESSAGE),
                reason: mesh::Ignored::NotGroupMember,
            };
        }
        // `plain` borrows `scratch`; copy what the event and `out` need before returning.
        let mut nickname = [0u8; 32];
        let nickname_len = core::cmp::min(plain.nickname.len(), nickname.len());
        nickname[..nickname_len].copy_from_slice(&plain.nickname[..nickname_len]);
        let len = plain.content.len();
        if out.len() < len {
            return Event::Unusable;
        }
        out[..len].copy_from_slice(plain.content);
        Event::Group {
            from: sender,
            group_id: id,
            nickname,
            nickname_len,
            len,
            relay,
        }
    }

    /// Everything the mesh layer decides.
    ///
    /// `buf` is the caller's whole receive buffer and `received` the length of the frame in
    /// it, not a slice, because a completed fragment set has to be moved into that buffer
    /// before it can be routed again (see [`Node::on_reassembled`]).
    fn on_mesh_frame(
        &mut self,
        buf: &mut [u8],
        received: usize,
        wall_ms: u64,
        mono_ms: u64,
        ephemeral: [u8; 32],
        out: &mut [u8],
    ) -> Event {
        let frame = match buf.get_mut(..received) {
            Some(frame) => frame,
            None => {
                return Event::Ignored {
                    kind: None,
                    reason: mesh::Ignored::Malformed,
                };
            }
        };
        // The type byte is only for the caller's log line; the mesh decides, and a frame that
        // does not decode is one it will reject anyway.
        let kind = frame::decode(frame).ok().map(|decoded| decoded.kind);
        match self.mesh.on_frame(frame, wall_ms, mono_ms, out) {
            Outcome::Ignored(reason) => Event::Ignored { kind, reason },
            Outcome::Peer {
                from,
                change,
                relay,
            } => Event::Peer {
                peer: from,
                new: matches!(change, Change::New),
                relay,
            },
            Outcome::Left { from, relay } => match relay {
                Some(ttl) => Event::Relay { ttl, len: received },
                None => Event::Left { peer: from },
            },
            // A public message is both delivered and flooded; the relay is the caller's to
            // perform, with the TTL the mesh already wrote into `buf`.
            Outcome::Message {
                sender,
                timestamp,
                len,
                relay,
            } => {
                // The mesh leaves the payload in the frame it read; move it to `out` so that
                // every delivered body this crate reports lives in the same place and the
                // caller never has to re-decode a frame whose length it may not know (a
                // rebuilt one is longer than the fragments that carried it).
                let payload = match buf
                    .get(..received)
                    .and_then(|frame| frame::decode(frame).ok())
                {
                    Some(frame) => frame.payload,
                    None => return Event::Unusable,
                };
                if payload.len() != len || out.len() < len {
                    return Event::Unusable;
                }
                out[..len].copy_from_slice(&payload[..len]);
                Event::Public {
                    from: sender,
                    timestamp,
                    len,
                    relay,
                }
            }
            Outcome::Relay { ttl } => Event::Relay { ttl, len: received },
            Outcome::SyncRequest { sender } => {
                // Hand the payload over the same way a public message travels: decoded once,
                // copied to `out`, length reported — the caller never re-decodes a frame
                // whose length it may not know.
                let payload = match buf
                    .get(..received)
                    .and_then(|frame| frame::decode(frame).ok())
                {
                    Some(frame) => frame.payload,
                    None => return Event::Unusable,
                };
                if out.len() < payload.len() {
                    return Event::Unusable;
                }
                out[..payload.len()].copy_from_slice(payload);
                Event::SyncRequest {
                    from: sender,
                    len: payload.len(),
                }
            }
            Outcome::Reassembled(complete) => {
                self.on_reassembled(buf, complete, wall_ms, mono_ms, ephemeral, out)
            }
            // Unreachable through this router: a `0x11` frame goes to `on_encrypted` above, so
            // the mesh layer only sees one when it rebuilds a ciphertext frame from fragments,
            // and the rebuilt frame is routed from the top for exactly that reason. Kept as
            // `Unusable` rather than a wildcard so a future frame type cannot vanish silently.
            Outcome::Encrypted { .. } => Event::Unusable,
        }
    }

    /// Inflate a compressed frame in place: the payload is replaced by its expanded bytes and the
    /// flag is cleared, so the frame is then indistinguishable from one that was never
    /// compressed. Returns the new frame length, or `None` if the stream or the space is bad.
    ///
    /// The DEFLATE stream is preceded by the original payload length, two bytes on v1 and four
    /// on v2 (`docs/research/03` §3.1). That prefix is *not* trusted: it is skipped, and the
    /// decoder counts what it actually wrote. `out` is the caller's scratch — the same buffer a
    /// decrypted body goes into — so an expansion bigger than the buffers a transport lent this
    /// node is refused rather than truncated.
    fn inflate_frame(&mut self, buf: &mut [u8], received: usize, out: &mut [u8]) -> Option<usize> {
        let header = frame::decode(&buf[..received]).ok()?;
        let prefix = if header.version == 1 { 2 } else { 4 };
        let body = header.payload.get(prefix..)?;
        let inflated = inflate::inflate_into(body, out).ok()?;

        // Everything the header borrows from `buf` has to survive the re-encode, so it is copied
        // out first — the header pieces are small, a route is at most a few hops, and a
        // signature is only present on signed frames (never on the fragments that need this).
        let mut sender = [0u8; PEER_ID_LEN];
        let n = core::cmp::min(header.sender.len(), PEER_ID_LEN);
        sender[..n].copy_from_slice(&header.sender[..n]);
        let mut recipient = [0u8; PEER_ID_LEN];
        let has_recipient = header.recipient.is_some();
        if let Some(bytes) = header.recipient {
            let n = core::cmp::min(bytes.len(), PEER_ID_LEN);
            recipient[..n].copy_from_slice(&bytes[..n]);
        }
        let mut signature = [0u8; frame::SIGNATURE_LEN];
        let has_signature = header.signature.is_some();
        if let Some(bytes) = header.signature {
            let n = core::cmp::min(bytes.len(), frame::SIGNATURE_LEN);
            signature[..n].copy_from_slice(&bytes[..n]);
        }
        // A v2 source route is count(1) + count*8 bytes and the rebuild must carry it whole:
        // the old 8-byte scratch silently truncated any route longer than one hop, changing
        // the frame on relay. 8 hops is the sane bound; anything longer is refused (None),
        // never truncated.
        const MAX_ROUTE_BYTES: usize = 8 * 8;
        let mut route = [0u8; MAX_ROUTE_BYTES];
        let has_route = header.route.is_some();
        let route_len = header.route.map(|r| r.len()).unwrap_or(0);
        if route_len > MAX_ROUTE_BYTES {
            return None;
        }
        if let Some(bytes) = header.route {
            route[..route_len].copy_from_slice(&bytes[..route_len]);
        }
        let (version, kind, ttl, timestamp) =
            (header.version, header.kind, header.ttl, header.timestamp);

        let rebuilt = Frame {
            version,
            kind,
            ttl,
            timestamp,
            flags: header.flags & !Flags::IS_COMPRESSED,
            sender: &sender,
            recipient: if has_recipient {
                Some(&recipient)
            } else {
                None
            },
            route: if has_route {
                Some(&route[..route_len])
            } else {
                None
            },
            payload: &out[..inflated],
            signature: if has_signature {
                Some(&signature)
            } else {
                None
            },
            consumed: 0,
        };
        let len = frame::encode(&rebuilt, buf).ok()?;
        self.inflated = self.inflated.saturating_add(1);
        Some(len)
    }

    /// A fragment set completed: put the rebuilt frame through the path a directly received
    /// frame takes.
    ///
    /// The mesh layer rebuilt it into `out`, and the router needs the frame and the scratch
    /// buffer to be different buffers, so the frame moves into `buf[..len]` (the capacity the
    /// caller left beyond `received`) and the router runs again from the top: same dedup
    /// entry, same signature check, same peer table, same decryption, same TTL. Two
    /// properties keep that from being a loop or a double count:
    ///
    /// * the rebuilt frame is now itself a received frame, so it earns *its own* dedup key —
    ///   a second completion of the same set, or the same frame arriving whole, is a
    ///   `Ignored::Duplicate` and is neither delivered nor relayed twice;
    /// * the mesh layer refuses a rebuilt frame that is a fragment, so this method cannot
    ///   recurse: exactly one level of reassembly exists, and the stack cost of re-entry is
    ///   one extra router frame — the 4 KB of signing preimages belongs to the mesh call that
    ///   has already returned.
    ///
    /// What it deliberately does *not* do: retable the peer, verify, decrement or relay
    /// anything itself. All of that happens once, in the code above, on a frame that is now
    /// indistinguishable from one that arrived in a single write.
    fn on_reassembled(
        &mut self,
        buf: &mut [u8],
        complete: Complete,
        wall_ms: u64,
        mono_ms: u64,
        ephemeral: [u8; 32],
        out: &mut [u8],
    ) -> Event {
        let len = complete.len;
        // Both buffers, because the frame is in one and has to fit in the other. A peer
        // cannot make this node grow: the reassembler's ceiling is already static, and a
        // rebuilt frame larger than what the caller lent is refused, not allocated around.
        if len > buf.len() || len > out.len() {
            return Event::Unusable;
        }
        buf[..len].copy_from_slice(&out[..len]);
        self.on_frame(buf, len, wall_ms, mono_ms, ephemeral, out)
    }

    /// One XX step.
    fn on_handshake(
        &mut self,
        buf: &mut [u8],
        ephemeral: [u8; 32],
        now_ms: u64,
        mono_ms: u64,
        out: &mut [u8],
    ) -> Event {
        let frame = match frame::decode(buf) {
            Ok(frame) => frame,
            Err(_) => {
                return Event::Ignored {
                    kind: None,
                    reason: mesh::Ignored::Malformed,
                };
            }
        };
        let mut sender = [0u8; PEER_ID_LEN];
        let n = core::cmp::min(frame.sender.len(), PEER_ID_LEN);
        sender[..n].copy_from_slice(&frame.sender[..n]);
        let in_len = frame.payload.len();
        let mut in_head = [0u8; 8];
        let head_len = core::cmp::min(in_len, in_head.len());
        in_head[..head_len].copy_from_slice(&frame.payload[..head_len]);

        // An empty payload token, which is what the stock app sends: its XX message 2 measured
        // exactly 96 bytes on the wire (`e` 32 + encrypted static 48 + a 16-byte tag), so it
        // pads nothing and neither should we. A padded token was tried for one flash and
        // changed nothing (`docs/bringup-log.md` §6m).

        let mut message = [0u8; 128];
        let mut reply = [0u8; 128];

        // Which message of XX this is cannot be read off the frame: all three are a payload of
        // opaque bytes. The state decides, and the state is a guess until it is confirmed — so
        // each candidate is *tried*, and a read failure falls through to the next rather than
        // killing the handshake. A peer that restarts XX while we still hold a half-open state
        // (a stock app does exactly that: `docs/bringup-log.md` §6i) sends message 1 again, and
        // treating it as message 3 loses the frame and the state with it.

        // (a) We dialled: this should be message 2, and message 3 leaves.
        if let Some(pending) = self.outgoing.take() {
            if pending.peer.map(|peer| peer == sender).unwrap_or(true) {
                let mut handshake = pending.handshake;
                if handshake.read_message(frame.payload, &mut message).is_ok()
                    && let Ok(len) = handshake.write_message(&[], &mut reply)
                {
                    // XX ends here for the initiator: message 3 was just written.
                    let established = self.adopt(handshake, now_ms, mono_ms);
                    if let Ok(written) = self.encode_handshake(&sender, &reply[..len], now_ms, out)
                    {
                        return Event::Handshake {
                            peer: Some(sender),
                            len: written,
                            established,
                            step: 2,
                            in_len,
                            in_head,
                        };
                    }
                    return Event::Unusable;
                }
                // Not a message 2 for this state: the peer probably restarted. The state is dead
                // either way, and dropping it is what lets the fall-through below answer.
            } else {
                // A handshake from someone else while we are mid-handshake with `peer`.
                self.outgoing = Some(pending);
            }
        }

        // (b) We answered: this should be message 3, and nothing leaves.
        if let Some(pending) = self.incoming.take() {
            let mut handshake = pending.handshake;
            if handshake.read_message(frame.payload, &mut message).is_ok() {
                let established = self.adopt(handshake, now_ms, mono_ms);
                return Event::Handshake {
                    peer: Some(sender),
                    len: 0,
                    established,
                    step: 3,
                    in_len,
                    in_head,
                };
            }
        }

        // (c) A fresh message 1: answer with message 2 and wait for message 3.
        //
        // Only exactly 32 bytes of payload gets this far. XX message 1 is `e` plus an optional
        // payload and has no MAC to check, so *any* blob of 32 bytes or more "reads" as a valid
        // message 1 — a 96-byte message 2 included. Constraining it is what keeps this last
        // resort from answering garbage: the stock app writes message 1 with no payload, and
        // this code writes the same (research/03 §7 point 8). A longer message 1 from some
        // future peer is refused as `Unusable` rather than guessed at.
        if frame.payload.len() != 32 {
            return Event::Unusable;
        }
        // Throttle: a fresh message 1 from a sender other than the one we last answered,
        // inside the gap, is a flood — it would reset the single incoming slot. Only on a
        // wall clock (boot-relative ms cannot measure a gap), and a restart from the last
        // answered peer is always allowed (a stock app restarts XX, §6i).
        const WALL_CLOCK_FLOOR_MS: u64 = 86_400_000;
        let throttled = now_ms >= WALL_CLOCK_FLOOR_MS
            && match self.last_handshake_answer {
                Some((peer, at)) => {
                    peer != sender && now_ms.saturating_sub(at) < HANDSHAKE_MIN_GAP_MS
                }
                None => false,
            };
        if throttled {
            return Event::Ignored {
                kind: Some(mesh::TYPE_NOISE_HANDSHAKE),
                reason: mesh::Ignored::TooManyHandshakes,
            };
        }
        let mut handshake = HandshakeState::new(Role::Responder, &[], self.identity.noise_static);
        handshake.set_ephemeral(ephemeral);
        if handshake.read_message(frame.payload, &mut message).is_err() {
            return Event::Unusable;
        }
        let len = match handshake.write_message(&[], &mut reply) {
            Ok(len) => len,
            Err(_) => return Event::Unusable,
        };
        self.incoming = Some(Pending {
            handshake,
            peer: Some(sender),
            started_ms: now_ms,
        });
        self.last_handshake_answer = Some((sender, now_ms));
        match self.encode_handshake(&sender, &reply[..len], now_ms, out) {
            Ok(written) => Event::Handshake {
                peer: Some(sender),
                len: written,
                established: false,
                step: 1,
                in_len,
                in_head,
            },
            Err(_) => Event::Unusable,
        }
    }

    /// An encrypted payload: open it with the session for its sender, then parse the inner
    /// envelope.
    fn on_encrypted(&mut self, buf: &mut [u8], out: &mut [u8], mono_ms: u64) -> Event {
        let frame = match frame::decode(buf) {
            Ok(frame) => frame,
            Err(_) => {
                return Event::Ignored {
                    kind: None,
                    reason: mesh::Ignored::Malformed,
                };
            }
        };
        let mut sender = [0u8; PEER_ID_LEN];
        let n = core::cmp::min(frame.sender.len(), PEER_ID_LEN);
        sender[..n].copy_from_slice(&frame.sender[..n]);

        let session = match self
            .sessions
            .iter_mut()
            .flatten()
            .find(|session| session.peer_id() == sender)
        {
            Some(session) => session,
            None => {
                return Event::Ignored {
                    kind: Some(mesh::TYPE_NOISE_ENCRYPTED),
                    reason: mesh::Ignored::NoSession,
                };
            }
        };
        // The peer's Noise static key, authenticated by the handshake. Its full SHA-256 is the
        // fingerprint the group-state checks compare against (upstream `meshFingerprint`).
        let remote_static = session.remote_static();

        let mut plaintext = [0u8; MAX_INNER];
        let len = match session.open(frame.payload, &[], &mut plaintext) {
            Ok(len) => {
                // A used session is a live one: this stamp is what the table's
                // stalest-eviction measures (#76).
                session.stamp_used(mono_ms);
                len
            }
            Err(_) => {
                return Event::Ignored {
                    kind: Some(mesh::TYPE_NOISE_ENCRYPTED),
                    reason: mesh::Ignored::DecryptFailed,
                };
            }
        };
        let inner = match Inner::parse(&plaintext[..len]) {
            Ok(inner) => inner,
            Err(_) => {
                return Event::Ignored {
                    kind: Some(mesh::TYPE_NOISE_ENCRYPTED),
                    reason: mesh::Ignored::BadInner,
                };
            }
        };
        if out.len() < inner.body.len() {
            return Event::Ignored {
                kind: Some(mesh::TYPE_NOISE_ENCRYPTED),
                reason: mesh::Ignored::BadInner,
            };
        }
        out[..inner.body.len()].copy_from_slice(inner.body);
        // A group invite (`0x06`) or key update (`0x07`) is creator-signed group state, and the
        // only way a board ever learns a group's name, key and roster. It arrives inside a
        // session, but any radio peer can open an XX — so the session authenticates the sender,
        // and `on_group_state` verifies the rest (issues #17/#18).
        let is_group_state = inner.kind == bitchat_proto::inner::TYPE_GROUP_INVITE
            || inner.kind == bitchat_proto::inner::TYPE_GROUP_KEY_UPDATE;
        if is_group_state {
            return self.on_group_state(sender, remote_static, inner.body, out);
        }
        Event::Private {
            from: sender,
            kind: inner.kind,
            len: inner.body.len(),
        }
    }

    /// A group invite (`0x06`) or key update (`0x07`) from an established session with
    /// `remote_static`. The full upstream check set (`ChatGroupCoordinator.applyGroupState`,
    /// read 2026-12-14) before the key table is touched:
    ///
    /// 1. the session peer's fingerprint (SHA-256 of its Noise static key) must equal the state's
    ///    `signerFingerprint` — the session peer must *be* the signer;
    /// 2. for a group we already hold, the signer must be an admin of the *stored* group
    ///    (creator ∪ stored admins) and the stored roster's key for that signer is the pinned key
    ///    the signature must verify against; for a brand-new invite the signer must be the
    ///    creator or in the state's own admin list;
    /// 3. the creator/admin Ed25519 signature over the state TLV must verify
    ///    (`group::verify_state`);
    /// 4. for an existing group: same creator (fingerprint AND signing key), no epoch regression,
    ///    and the deterministic equal-epoch tie-break (keep the lexicographically smaller key).
    ///
    /// Anything that fails is `Ignored` — never stored, never relayed, never shown. Not
    /// implemented from upstream: the removal branch (a signed roster that no longer includes us
    /// tears the group down) — a verified state without us still updates the key here, which only
    /// the real creator can trigger.
    fn on_group_state(
        &mut self,
        sender: [u8; PEER_ID_LEN],
        remote_static: [u8; 32],
        body: &[u8],
        out: &mut [u8],
    ) -> Event {
        let reject = |reason: mesh::Ignored| Event::Ignored {
            kind: Some(mesh::TYPE_NOISE_ENCRYPTED),
            reason,
        };
        let Some(state) = group::decode_state(body) else {
            return reject(mesh::Ignored::BadInner);
        };
        let sender_fp = bitchat_proto::peer_id::fingerprint(&remote_static);
        if sender_fp != state.signer_fp {
            // The session peer is not who the state names as its signer.
            return reject(mesh::Ignored::BadSignature);
        }
        let existing = self
            .groups
            .iter()
            .flatten()
            .find(|g| g.id == state.id)
            .copied();
        let (authorized, pinned) = match &existing {
            Some(g) => (
                Some((&g.creator_fp, &g.admins[..g.admin_count])),
                g.signer_key(&state.signer_fp),
            ),
            None => (None, None),
        };
        if existing.is_some() && pinned.is_none() {
            // The signer is not in the stored roster at all (upstream drops this too).
            return reject(mesh::Ignored::BadSignature);
        }
        if group::verify_state(&state, authorized, pinned.as_ref()).is_err() {
            return reject(mesh::Ignored::BadSignature);
        }
        if let Some(g) = &existing {
            let creator_key = group::roster_find(state.roster, &state.creator_fp)
                .map(|c| c.signing_key)
                .unwrap_or([0u8; group::SIGNING_KEY_LEN]);
            if !g.has_same_creator(&state.creator_fp, &creator_key)
                || state.epoch < g.epoch
                || (state.epoch == g.epoch && state.key != g.key && state.key > g.key)
            {
                return reject(mesh::Ignored::BadSignature);
            }
        }
        let new_group = group::Group::from_state(&state);
        // The event carries the name for display, truncated to the label column width; the
        // signature was verified over the full wire name.
        let mut name_len = core::cmp::min(state.name.len(), group::MAX_GROUP_NAME);
        if out.len() < name_len {
            name_len = out.len();
        }
        out[..name_len].copy_from_slice(&state.name[..name_len]);
        match self
            .groups
            .iter_mut()
            .find(|slot| slot.as_ref().map(|g| g.id == state.id).unwrap_or(false))
        {
            Some(slot) => *slot = Some(new_group),
            None => {
                self.join_group(new_group);
            }
        }
        Event::GroupState {
            from: sender,
            group_id: state.id,
            epoch: state.epoch,
            name_len,
        }
    }

    /// Finish an XX handshake and store the session, if it is finished.
    fn adopt(&mut self, handshake: HandshakeState, now_ms: u64, mono_ms: u64) -> bool {
        if !handshake.is_finished() {
            return false;
        }
        let remote = match handshake.remote_static() {
            Some(remote) => remote,
            None => return false,
        };
        // bitchat's transport framing: every 0x11 payload is
        // [4-byte BE nonce][ciphertext][tag], which the app's NoiseCipherState
        // produces with useExtractedNonce=true (upstream NoiseSession.swift:127).
        // The spec framing would decrypt nothing the app sends.
        match handshake.into_transport_bitchat() {
            Ok(transport) => {
                let mut session = Session::new(remote, transport);
                session.stamp_established(now_ms);
                // The eviction age starts at establishment, in the MONOTONIC domain —
                // `established_at` is wall clock (#100) and must never be compared
                // against `last_used_ms` (#76).
                session.stamp_used(mono_ms);
                self.store(session)
            }
            Err(_) => false,
        }
    }

    /// Store `session`, replacing any session for the same peer.
    ///
    /// Replacing matters: a re-handshake after a desynchronised session must supersede the
    /// old one, otherwise `session(peer)` keeps returning the session whose counters no
    /// longer match the peer's and every later frame is refused.
    fn store(&mut self, session: Session) -> bool {
        let peer = session.peer_id();
        if let Some(slot) = self
            .sessions
            .iter_mut()
            .find(|slot| slot.as_ref().is_some_and(|s| s.peer_id() == peer))
        {
            *slot = Some(session);
            return true;
        }
        for slot in self.sessions.iter_mut() {
            if slot.is_none() {
                *slot = Some(session);
                return true;
            }
        }
        // No room: evict the STALEST session — least recently used, establishment as the
        // floor — never "the first slot". The first-slot rule (#76's finding) evicted an
        // arbitrary live conversation: the fifth user in a room killed whichever session
        // sat in slot 0 mid-conversation, whose next DM then failed and re-handshaked —
        // churn the phone's rate limiter then throttled. `MAX_SESSIONS` stays 4 (the
        // supported simultaneous-DM-partner count; RAM budget, research/05 §2.1); a busy
        // room trades the stalest partner's session for the newcomer's, and the stalest
        // re-establishes lazily on its next DM — the same path that created it.
        let mut stalest = 0;
        let mut oldest = u64::MAX;
        for (index, slot) in self.sessions.iter().enumerate() {
            let used = slot.as_ref().map_or(u64::MAX, |s| s.last_used());
            if used < oldest {
                oldest = used;
                stalest = index;
            }
        }
        self.sessions[stalest] = Some(session);
        true
    }

    /// Wrap a Noise handshake message in a `0x10` frame addressed to `peer`.
    fn encode_handshake(
        &self,
        peer: &[u8; PEER_ID_LEN],
        message: &[u8],
        now_ms: u64,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let id = self.peer_id();
        let frame = Frame {
            version: 1,
            kind: mesh::TYPE_NOISE_HANDSHAKE,
            ttl: DEFAULT_TTL,
            // Not 0. A stock peer drops frames whose stamp is more than ±120 s from its own
            // clock (research/03 §7 point 9), and 0 is 1970: the first `p5` run sent a
            // well-formed 62-byte XX message 1 and the app never answered it. Every frame the
            // node originates is stamped with the caller's clock for that reason; the transport
            // learns the peer's clock from its announces (`bitchat_node::Clock`).
            timestamp: now_ms,
            flags: Flags::HAS_RECIPIENT,
            sender: &id,
            recipient: Some(peer),
            route: None,
            payload: message,
            signature: None,
            consumed: 0,
        };
        // **Unpadded**, and that is a measurement, not a preference. The app's own handshake
        // frames are padded to the 256-byte bucket before they are fragmented, so padding ours
        // looked right — but the tenth flash settled it: with our frames padded, the app
        // answered *none* of four XX message 1s; with them bare, it answered every one. Its
        // receiver evidently does not strip a PKCS#7 tail the way its sender writes one, and a
        // padded frame is the only shape it has ever ignored outright
        // (`docs/bringup-log.md` §6o).
        frame::encode(&frame, out).map_err(|_| Error::BufferTooSmall)
    }
}

/// 16 lowercase hex chars of a u64 — the message-id shape a stock app expects (UTF-8 UUID-like).
fn hex16(value: u64) -> [u8; 16] {
    let hex = b"0123456789abcdef";
    let mut out = [0u8; 16];
    for (i, byte) in value.to_be_bytes().iter().enumerate() {
        out[2 * i] = hex[(byte >> 4) as usize];
        out[2 * i + 1] = hex[(byte & 0x0f) as usize];
    }
    out
}
