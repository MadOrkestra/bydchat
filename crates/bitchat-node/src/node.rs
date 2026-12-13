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
//! A handshake is symmetric: any node may start one, and a node answers one that arrives.
//! Two slots (one outgoing, one incoming) are enough for the hardware this project has —
//! one BLE link to one peer at a time (`docs/STATUS.md` §4, decision 0a).
//!
//! Buffers: every method writes into a slice the caller owns. The payload a public message
//! delivers stays in the buffer that was passed to [`Node::on_frame`] (that is where the
//! mesh left it); a decrypted inner body is copied into `out`, because it starts one byte
//! past the inner type and moving it out of the frame's payload is the least surprising
//! thing to hand a UI.

use bitchat_mesh::node::{self as mesh, Outcome};
use bitchat_mesh::peer::Change;
use bitchat_noise::{HandshakeState, Role};
use bitchat_proto::frame::{self, Flags, Frame};
use bitchat_proto::inner::Inner;
use bitchat_proto::peer_id::PEER_ID_LEN;

use crate::identity::{Identity, MAX_NICKNAME};
use crate::session::{Error, Session};

/// Sessions kept at once. One per link, and this board has one link at a time; four leaves
/// room for a peer that re-handshakes without tearing the old session down first.
pub const MAX_SESSIONS: usize = 4;

/// TTL on the frames this node originates. Upstream's default is 7.
pub const DEFAULT_TTL: u8 = 7;

/// Largest inner plaintext this node will encrypt or accept in one call.
pub const MAX_INNER: usize = 512;

/// What [`Node::on_frame`] or one of the `send_*` methods did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// Nothing to do: malformed, duplicate, wrong type, expired TTL, a fragment still
    /// assembling. [`Node::stats`] says which.
    Ignored,
    /// A peer announced itself.
    Peer { peer: [u8; PEER_ID_LEN], new: bool },
    /// A peer said goodbye.
    Left { peer: [u8; PEER_ID_LEN] },
    /// A public message for us. The `len` bytes of payload are still in the buffer passed
    /// to [`Node::on_frame`], after the frame header.
    Public {
        from: [u8; PEER_ID_LEN],
        timestamp: u64,
        len: usize,
    },
    /// A frame to forward. Its TTL has already been decremented in place.
    Relay { ttl: u8 },
    /// We answered a handshake step: `len` bytes to send back to `peer`.
    /// `established` means this node now holds a session for it.
    Handshake {
        peer: Option<[u8; PEER_ID_LEN]>,
        len: usize,
        established: bool,
    },
    /// An encrypted payload opened: inner type `kind`, `len` bytes of body in `out`.
    Private {
        from: [u8; PEER_ID_LEN],
        kind: u8,
        len: usize,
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
}

pub struct Node {
    identity: Identity,
    mesh: mesh::Node,
    sessions: [Option<Session>; MAX_SESSIONS],
    outgoing: Option<Pending>,
    incoming: Option<Pending>,
}

impl Node {
    pub fn new(identity: Identity) -> Self {
        let id = identity.peer_id();
        Self {
            identity,
            mesh: mesh::Node::new(id),
            sessions: [const { None }; MAX_SESSIONS],
            outgoing: None,
            incoming: None,
        }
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

    pub fn session(&self, peer: &[u8; PEER_ID_LEN]) -> Option<&Session> {
        self.sessions
            .iter()
            .flatten()
            .find(|session| &session.peer_id() == peer)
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
            ttl: DEFAULT_TTL,
            timestamp,
            flags: 0,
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
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let mut handshake = HandshakeState::new(Role::Initiator, &[], self.identity.noise_static);
        handshake.set_ephemeral(ephemeral);
        let mut message = [0u8; 128];
        let len = handshake.write_message(&[], &mut message)?;
        self.outgoing = Some(Pending {
            handshake,
            peer: Some(*peer),
        });
        self.encode_handshake(peer, &message[..len], out)
    }

    /// Encrypt an inner payload for a peer we have a session with.
    pub fn send_private(
        &mut self,
        peer: &[u8; PEER_ID_LEN],
        kind: u8,
        body: &[u8],
        ttl: u8,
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

        let mut ciphertext = [0u8; MAX_INNER + 16];
        let len = session.seal(&plaintext[..body.len() + 1], &[], &mut ciphertext)?;

        let id = self.peer_id();
        let frame = Frame {
            version: 1,
            kind: mesh::TYPE_NOISE_ENCRYPTED,
            ttl,
            timestamp: 0,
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

    /// Handle one received frame.
    ///
    /// `buf` is mutated only where the protocol allows it: a relayed frame's TTL is
    /// decremented in place. Payloads that have to be moved are copied into `out`.
    ///
    /// `ephemeral` is used only when a handshake step needs an ephemeral secret from this
    /// side (answering message 1). It is ignored otherwise, so a caller can pass a fresh one
    /// on every call.
    pub fn on_frame(
        &mut self,
        buf: &mut [u8],
        now_ms: u64,
        ephemeral: [u8; 32],
        out: &mut [u8],
    ) -> Event {
        let kind = match frame::decode(buf) {
            Ok(frame) => frame.kind,
            Err(_) => return Event::Ignored,
        };

        match kind {
            mesh::TYPE_NOISE_HANDSHAKE => self.on_handshake(buf, ephemeral, out),
            mesh::TYPE_NOISE_ENCRYPTED => self.on_encrypted(buf, out),
            _ => self.on_mesh_frame(buf, now_ms, out),
        }
    }

    /// Everything the mesh layer decides.
    fn on_mesh_frame(&mut self, buf: &mut [u8], now_ms: u64, out: &mut [u8]) -> Event {
        match self.mesh.on_frame(buf, now_ms, out) {
            Outcome::Ignored(_) => Event::Ignored,
            Outcome::Peer { from, change, .. } => Event::Peer {
                peer: from,
                new: matches!(change, Change::New),
            },
            Outcome::Left { from, relay } => match relay {
                Some(ttl) => Event::Relay { ttl },
                None => Event::Left { peer: from },
            },
            // A public message is both delivered and flooded; the relay is the caller's to
            // perform, with the TTL the mesh already wrote into `buf`.
            Outcome::Message {
                sender,
                timestamp,
                len,
                ..
            } => Event::Public {
                from: sender,
                timestamp,
                len,
            },
            Outcome::Relay { ttl } => Event::Relay { ttl },
            // The rebuilt frame is in `out`; feeding it back in is the caller's loop.
            Outcome::Reassembled(_) => Event::Unusable,
            Outcome::Encrypted { .. } => Event::Unusable,
        }
    }

    /// One XX step.
    fn on_handshake(&mut self, buf: &mut [u8], ephemeral: [u8; 32], out: &mut [u8]) -> Event {
        let frame = match frame::decode(buf) {
            Ok(frame) => frame,
            Err(_) => return Event::Ignored,
        };
        let mut sender = [0u8; PEER_ID_LEN];
        let n = core::cmp::min(frame.sender.len(), PEER_ID_LEN);
        sender[..n].copy_from_slice(&frame.sender[..n]);

        let mut message = [0u8; 128];
        let mut reply = [0u8; 128];

        // The side that dialled: message 2 arrives, message 3 leaves, then Split().
        if self.outgoing.is_some() {
            let pending = match self.outgoing.take() {
                Some(pending) => pending,
                None => return Event::Ignored,
            };
            if let Some(peer) = pending.peer
                && peer != sender
            {
                // A handshake from someone else while we are mid-handshake with `peer`:
                // not our business yet. Put the pending state back and drop the frame.
                self.outgoing = Some(pending);
                return Event::Unusable;
            }
            let mut handshake = pending.handshake;
            if handshake.read_message(frame.payload, &mut message).is_err() {
                // A bad message 2 kills the handshake: there is nothing to recover, and
                // keeping the state would let a peer stall us forever.
                return Event::Unusable;
            }
            let len = match handshake.write_message(&[], &mut reply) {
                Ok(len) => len,
                Err(_) => return Event::Unusable,
            };
            // XX ends here for the initiator: message 3 was just written.
            let established = self.adopt(handshake);
            let written = match self.encode_handshake(&sender, &reply[..len], out) {
                Ok(written) => written,
                Err(_) => return Event::Unusable,
            };
            return Event::Handshake {
                peer: Some(sender),
                len: written,
                established,
            };
        }

        // The side that answered, finishing: message 3 arrives and XX is done. There is no
        // reply to send, so the caller gets an empty frame (`len == 0`).
        if let Some(pending) = self.incoming.take() {
            let mut handshake = pending.handshake;
            if handshake.read_message(frame.payload, &mut message).is_err() {
                return Event::Unusable;
            }
            let established = self.adopt(handshake);
            return Event::Handshake {
                peer: Some(sender),
                len: 0,
                established,
            };
        }

        // The side that answered, starting: message 1 arrives, message 2 leaves.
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
        });
        match self.encode_handshake(&sender, &reply[..len], out) {
            Ok(written) => Event::Handshake {
                peer: Some(sender),
                len: written,
                established: false,
            },
            Err(_) => Event::Unusable,
        }
    }

    /// An encrypted payload: open it with the session for its sender, then parse the inner
    /// envelope.
    fn on_encrypted(&mut self, buf: &mut [u8], out: &mut [u8]) -> Event {
        let frame = match frame::decode(buf) {
            Ok(frame) => frame,
            Err(_) => return Event::Ignored,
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
            None => return Event::Unusable,
        };

        let mut plaintext = [0u8; MAX_INNER];
        let len = match session.open(frame.payload, &[], &mut plaintext) {
            Ok(len) => len,
            Err(_) => return Event::Unusable,
        };
        let inner = match Inner::parse(&plaintext[..len]) {
            Ok(inner) => inner,
            Err(_) => return Event::Unusable,
        };
        if out.len() < inner.body.len() {
            return Event::Unusable;
        }
        out[..inner.body.len()].copy_from_slice(inner.body);
        Event::Private {
            from: sender,
            kind: inner.kind,
            len: inner.body.len(),
        }
    }

    /// Finish an XX handshake and store the session, if it is finished.
    fn adopt(&mut self, handshake: HandshakeState) -> bool {
        if !handshake.is_finished() {
            return false;
        }
        let remote = match handshake.remote_static() {
            Some(remote) => remote,
            None => return false,
        };
        match handshake.into_transport() {
            Ok(transport) => self.store(Session::new(remote, transport)),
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
        // No room: replace the first slot. Only reachable after four peers handshaked
        // without a disconnect, and this board has one link at a time.
        self.sessions[0] = Some(session);
        true
    }

    /// Wrap a Noise handshake message in a `0x10` frame addressed to `peer`.
    fn encode_handshake(
        &self,
        peer: &[u8; PEER_ID_LEN],
        message: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let id = self.peer_id();
        let frame = Frame {
            version: 1,
            kind: mesh::TYPE_NOISE_HANDSHAKE,
            ttl: DEFAULT_TTL,
            timestamp: 0,
            flags: Flags::HAS_RECIPIENT,
            sender: &id,
            recipient: Some(peer),
            route: None,
            payload: message,
            signature: None,
            consumed: 0,
        };
        frame::encode(&frame, out).map_err(|_| Error::BufferTooSmall)
    }
}
