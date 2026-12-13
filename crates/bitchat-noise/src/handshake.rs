//! The XX handshake (Noise spec §5.3):
//!
//! ```text
//! XX:
//!   -> e
//!   <- e, ee, s, es
//!   -> s, se
//! ```
//!
//! Both roles run the same state machine; `Role` only decides who writes which
//! message and which side of each DH token is the local key. Payloads are opaque to
//! this layer: bitchat's handshake packets carry none (the payload type byte and
//! length prefix in its framing are handled by `bitchat-proto`, not here).

use crate::Error;
use crate::primitives::{DH_LEN, TAG_LEN, dh, public_of};
use crate::symmetric::SymmetricState;
use crate::transport::Transport;
use x25519_dalek::StaticSecret;

/// The Noise protocol name, and therefore the exact suite this crate implements.
pub const PROTOCOL_NAME: &[u8] = b"Noise_XX_25519_ChaChaPoly_SHA256";

/// Which side of the connection this state machine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Writes the first message (`-> e`).
    Initiator,
    /// Writes the second message (`<- e, ee, s, es`).
    Responder,
}

impl Role {
    fn is_initiator(self) -> bool {
        matches!(self, Self::Initiator)
    }
}

/// One half of an in-flight (or just-finished) XX handshake.
///
/// Construct with [`HandshakeState::new`], inject the ephemeral secret with
/// [`HandshakeState::set_ephemeral`] before writing a message that contains the `e`
/// token, then call [`write_message`](Self::write_message) /
/// [`read_message`](Self::read_message) in pattern order. When both are done, consume
/// it with [`into_transport`](Self::into_transport).
pub struct HandshakeState {
    role: Role,
    symmetric: SymmetricState,
    /// How many of the three XX messages this side has written or read.
    step: u8,
    local_static: StaticSecret,
    local_static_public: [u8; DH_LEN],
    local_ephemeral: Option<StaticSecret>,
    local_ephemeral_public: [u8; DH_LEN],
    remote_static: Option<[u8; DH_LEN]>,
    remote_ephemeral: Option<[u8; DH_LEN]>,
    finished: bool,
}

impl HandshakeState {
    /// `InitializeSymmetric(protocol_name)` + `MixHash(prologue)`.
    ///
    /// The prologue is mixed unconditionally, exactly as the spec's handshake
    /// initialisation and bitchat's `NoiseHandshakeState(prologue:)` do, so an empty
    /// prologue still moves the handshake hash. Both ends must pass the same bytes;
    /// see the `mismatched_prologue_is_rejected` test.
    ///
    /// `local_static` is the 32-byte X25519 static secret from NVS. Nothing here
    /// generates randomness: the board's TRNG (or fixed test values) supplies secrets.
    pub fn new(role: Role, prologue: &[u8], local_static: [u8; DH_LEN]) -> Self {
        let local_static = StaticSecret::from(local_static);
        let local_static_public = public_of(&local_static);
        let mut symmetric = SymmetricState::new(PROTOCOL_NAME);
        symmetric.mix_hash(prologue);
        Self {
            role,
            symmetric,
            step: 0,
            local_static,
            local_static_public,
            local_ephemeral: None,
            local_ephemeral_public: [0u8; DH_LEN],
            remote_static: None,
            remote_ephemeral: None,
            finished: false,
        }
    }

    /// Supplies the ephemeral (session) secret for this handshake. Must be 32 bytes of
    /// CSPRNG output; must be called before the first [`write_message`](Self::write_message)
    /// on both roles.
    pub fn set_ephemeral(&mut self, secret: [u8; DH_LEN]) {
        let secret = StaticSecret::from(secret);
        self.local_ephemeral_public = public_of(&secret);
        self.local_ephemeral = Some(secret);
    }

    /// This side's role.
    pub fn role(&self) -> Role {
        self.role
    }

    /// The X25519 static public key this handshake will authenticate (and whose
    /// SHA-256 the mesh uses as the peer ID).
    pub fn local_static_public(&self) -> [u8; DH_LEN] {
        self.local_static_public
    }

    /// The peer's static public key, once its `s` token has been decrypted.
    pub fn remote_static(&self) -> Option<[u8; DH_LEN]> {
        self.remote_static
    }

    /// The transcript hash `h` (spec §5.2). Equal on both sides after a successful
    /// handshake; usable for key confirmation or channel binding.
    pub fn handshake_hash(&self) -> [u8; 32] {
        self.symmetric.handshake_hash()
    }

    /// True once all three XX messages have been processed.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Writes the next handshake message into `out` and returns its length.
    ///
    /// `out` must be at least `payload.len()` plus the overhead of the pattern's next
    /// message; a too-small buffer is [`Error::BufferTooSmall`], never a panic.
    pub fn write_message(&mut self, payload: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        if self.finished {
            return Err(Error::HandshakeComplete);
        }
        if !self.is_write_turn() {
            return Err(Error::NotYourTurn);
        }

        let saved = self.snapshot();
        let result = self.write_message_inner(payload, out);
        if result.is_err() {
            self.restore(saved);
        }
        result
    }

    fn write_message_inner(&mut self, payload: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let mut msg = MsgWriter::new(out);
        match (self.role, self.step) {
            // -> e
            (Role::Initiator, 0) => {
                self.write_ephemeral(&mut msg)?;
            }
            // <- e, ee, s, es
            (Role::Responder, 1) => {
                self.write_ephemeral(&mut msg)?;
                let remote_ephemeral = self.remote_ephemeral.ok_or(Error::UnexpectedMessage)?;
                let ee = dh(self.local_ephemeral()?, &remote_ephemeral)?;
                self.symmetric.mix_key(&ee);
                self.write_static(&mut msg)?;
                // `es`: initiator's ephemeral with the responder's static key.
                let es = dh(&self.local_static, &remote_ephemeral)?;
                self.symmetric.mix_key(&es);
            }
            // -> s, se
            (Role::Initiator, 2) => {
                self.write_static(&mut msg)?;
                // `se`: initiator's static key with the responder's ephemeral.
                let remote_ephemeral = self.remote_ephemeral.ok_or(Error::UnexpectedMessage)?;
                let se = dh(&self.local_static, &remote_ephemeral)?;
                self.symmetric.mix_key(&se);
            }
            _ => return Err(Error::UnexpectedMessage),
        }

        let region = msg.tail()?;
        let written = self.symmetric.encrypt_and_hash(payload, region)?;
        msg.advance(written)?;
        self.finish_step();
        Ok(msg.written())
    }

    /// Reads the peer's next handshake message and copies its payload to `payload_out`,
    /// returning the payload length.
    ///
    /// Every length is validated against the bytes actually received: a truncated or
    /// oversized message is a typed error, and a failed AEAD check cannot be told
    /// apart from a tampered one.
    ///
    /// A rejected message leaves the handshake state exactly as it was, so dropping a
    /// corrupt packet does not desynchronise the session (the snapshot is ~100 bytes of
    /// stack, no allocator involved).
    pub fn read_message(&mut self, message: &[u8], payload_out: &mut [u8]) -> Result<usize, Error> {
        if self.finished {
            return Err(Error::HandshakeComplete);
        }
        if self.is_write_turn() {
            return Err(Error::NotYourTurn);
        }

        let saved = self.snapshot();
        let result = self.read_message_inner(message, payload_out);
        if result.is_err() {
            self.restore(saved);
        }
        result
    }

    fn read_message_inner(
        &mut self,
        message: &[u8],
        payload_out: &mut [u8],
    ) -> Result<usize, Error> {
        let mut msg = MsgReader::new(message);
        match (self.role, self.step) {
            // -> e
            (Role::Responder, 0) => {
                self.read_ephemeral(&mut msg)?;
            }
            // <- e, ee, s, es
            (Role::Initiator, 1) => {
                self.read_ephemeral(&mut msg)?;
                let remote_ephemeral = self.remote_ephemeral.ok_or(Error::UnexpectedMessage)?;
                let ee = dh(self.local_ephemeral()?, &remote_ephemeral)?;
                self.symmetric.mix_key(&ee);
                self.read_static(&mut msg)?;
                // `es`: initiator's ephemeral with the responder's static key.
                let remote_static = self.remote_static.ok_or(Error::UnexpectedMessage)?;
                let es = dh(self.local_ephemeral()?, &remote_static)?;
                self.symmetric.mix_key(&es);
            }
            // -> s, se
            (Role::Responder, 2) => {
                self.read_static(&mut msg)?;
                // `se`: initiator's static key with the responder's ephemeral.
                let remote_static = self.remote_static.ok_or(Error::UnexpectedMessage)?;
                let se = dh(self.local_ephemeral()?, &remote_static)?;
                self.symmetric.mix_key(&se);
            }
            _ => return Err(Error::UnexpectedMessage),
        }

        let written = self.symmetric.decrypt_and_hash(msg.rest(), payload_out)?;
        self.finish_step();
        Ok(written)
    }

    /// `Split()` into a spec [`Transport`], consuming the handshake state (and
    /// zeroizing the static secret held in it, since `x25519-dalek` is built with
    /// `zeroize`).
    ///
    /// Initiator→responder traffic uses `Split()`'s first key, responder→initiator the
    /// second, so each side's send key is the other's receive key. The transport uses
    /// implicit nonces, which is what the official Noise vectors expect; a stock
    /// bitchat app speaks the extracted-nonce format instead — use
    /// [`into_transport_bitchat`](Self::into_transport_bitchat) for that.
    pub fn into_transport(self) -> Result<Transport, Error> {
        let (send, recv) = self.split_keys()?;
        Ok(Transport::new(send, recv))
    }

    /// `Split()` into a bitchat [`Transport`]: same two keys, but every message is
    /// `[4-byte big-endian nonce][ciphertext][tag]` and the receive side reads the
    /// nonce from the payload with a 1024-message replay window. This is the wire
    /// format of a `0x11` (`noiseEncrypted`) frame's payload in a stock app
    /// (`NoiseSession.completeHandshake` → `getTransportCiphers(useExtractedNonce:
    /// true)`, upstream `bitchat/Noise/NoiseProtocol.swift` at commit `669d5ea1`,
    /// also in tag `v2.2.1`).
    pub fn into_transport_bitchat(self) -> Result<Transport, Error> {
        let (send, recv) = self.split_keys()?;
        Ok(Transport::new_bitchat(send, recv))
    }

    fn split_keys(self) -> Result<([u8; 32], [u8; 32]), Error> {
        if !self.finished {
            return Err(Error::HandshakeIncomplete);
        }
        let (initiator_to_responder, responder_to_initiator) = self.symmetric.split();
        Ok(match self.role {
            Role::Initiator => (initiator_to_responder, responder_to_initiator),
            Role::Responder => (responder_to_initiator, initiator_to_responder),
        })
    }

    /// Everything a half-processed message can change. The local secrets and role are
    /// not touched by either direction, so they stay out of the snapshot.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            symmetric: self.symmetric.clone(),
            step: self.step,
            remote_static: self.remote_static,
            remote_ephemeral: self.remote_ephemeral,
            finished: self.finished,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.symmetric = snapshot.symmetric;
        self.step = snapshot.step;
        self.remote_static = snapshot.remote_static;
        self.remote_ephemeral = snapshot.remote_ephemeral;
        self.finished = snapshot.finished;
    }

    fn is_write_turn(&self) -> bool {
        let initiator_writes = self.step.is_multiple_of(2);
        initiator_writes == self.role.is_initiator()
    }

    fn finish_step(&mut self) {
        self.step = self.step.saturating_add(1);
        self.finished = self.step >= 3;
    }

    fn local_ephemeral(&self) -> Result<&StaticSecret, Error> {
        self.local_ephemeral.as_ref().ok_or(Error::MissingEphemeral)
    }

    fn write_ephemeral(&mut self, msg: &mut MsgWriter<'_>) -> Result<(), Error> {
        self.local_ephemeral()?;
        let public = self.local_ephemeral_public;
        msg.push(&public)?;
        self.symmetric.mix_hash(&public);
        Ok(())
    }

    fn read_ephemeral(&mut self, msg: &mut MsgReader<'_>) -> Result<(), Error> {
        let token = msg.take(DH_LEN)?;
        let mut public = [0u8; DH_LEN];
        public.copy_from_slice(token);
        self.remote_ephemeral = Some(public);
        self.symmetric.mix_hash(&public);
        Ok(())
    }

    fn write_static(&mut self, msg: &mut MsgWriter<'_>) -> Result<(), Error> {
        let len = self.symmetric.ciphertext_len(DH_LEN);
        let region = msg.region(len)?;
        let written = self
            .symmetric
            .encrypt_and_hash(&self.local_static_public, region)?;
        if written != len {
            return Err(Error::UnexpectedMessage);
        }
        msg.advance(written)
    }

    fn read_static(&mut self, msg: &mut MsgReader<'_>) -> Result<(), Error> {
        let len = self.symmetric.ciphertext_len(DH_LEN);
        let token = msg.take(len)?;
        let mut ciphertext = [0u8; DH_LEN + TAG_LEN];
        let ciphertext = ciphertext.get_mut(..len).ok_or(Error::UnexpectedMessage)?;
        ciphertext.copy_from_slice(token);

        let mut public = [0u8; DH_LEN];
        let written = self.symmetric.decrypt_and_hash(ciphertext, &mut public)?;
        if written != DH_LEN {
            return Err(Error::UnexpectedMessage);
        }
        self.remote_static = Some(public);
        Ok(())
    }
}

/// Rollback point for a message that failed halfway through.
struct Snapshot {
    symmetric: SymmetricState,
    step: u8,
    remote_static: Option<[u8; DH_LEN]>,
    remote_ephemeral: Option<[u8; DH_LEN]>,
    finished: bool,
}

/// Cursor over the output buffer. All bounds are checked; the cursor never indexes
/// past the slice it was given.
struct MsgWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> MsgWriter<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        let region = self.region(data.len())?;
        region.copy_from_slice(data);
        self.advance(data.len())
    }

    fn region(&mut self, len: usize) -> Result<&mut [u8], Error> {
        let end = self.pos.checked_add(len).ok_or(Error::BufferTooSmall)?;
        self.buf.get_mut(self.pos..end).ok_or(Error::BufferTooSmall)
    }

    fn tail(&mut self) -> Result<&mut [u8], Error> {
        self.buf.get_mut(self.pos..).ok_or(Error::BufferTooSmall)
    }

    fn advance(&mut self, len: usize) -> Result<(), Error> {
        let end = self.pos.checked_add(len).ok_or(Error::BufferTooSmall)?;
        if end > self.buf.len() {
            return Err(Error::BufferTooSmall);
        }
        self.pos = end;
        Ok(())
    }

    fn written(&self) -> usize {
        self.pos
    }
}

/// Cursor over a received message. Reads are bounded by the message itself, which is
/// the only length authority Noise gives us.
struct MsgReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> MsgReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(len).ok_or(Error::UnexpectedMessage)?;
        let slice = self
            .buf
            .get(self.pos..end)
            .ok_or(Error::UnexpectedMessage)?;
        self.pos = end;
        Ok(slice)
    }

    fn rest(&mut self) -> &'a [u8] {
        let slice = self.buf.get(self.pos..).unwrap_or(&[]);
        self.pos = self.buf.len();
        slice
    }
}

/// Overhead the XX pattern adds to each message for this suite, ignoring the payload:
/// `e` is a raw 32-byte key, `s` is a 32-byte key plus a 16-byte tag once a key is
/// mixed in, and the payload gets a 16-byte tag once a key is mixed in.
///
/// - message 1 `-> e`: 32 (nothing is encrypted yet, so the payload is cleartext)
/// - message 2 `<- e, ee, s, es`: 32 + (32 + 16) + 16 = 96
/// - message 3 `-> s, se`: (32 + 16) + 16 = 64
pub const XX_OVERHEAD: [usize; 3] = [
    DH_LEN,
    DH_LEN + (DH_LEN + TAG_LEN) + TAG_LEN,
    (DH_LEN + TAG_LEN) + TAG_LEN,
];
