//! Private group messages: frame type `0x25 groupMessage` and the ChaCha20-Poly1305
//! envelope inside it.
//!
//! Wire format, pinned from upstream `permissionlesstech/bitchat` at `669d5ea1`
//! (`bitchat/Services/Groups/GroupProtocol.swift` `GroupMessageEnvelope`,
//! `GroupCrypto.swift` `sealMessage`/`openMessage`, read 2026-12-13):
//!
//! ```text
//! 0x25 frame payload = envelope, TLV with 2-byte big-endian lengths:
//!   0x01 groupID     16 bytes, cleartext — this is what a relay sees
//!   0x02 epoch       4 bytes big-endian
//!   0x03 nonce       12 bytes
//!   0x04 ciphertext  ChaCha20-Poly1305(inner) || 16-byte tag
//! AEAD key = the group's shared 32-byte key; AAD = groupID || epoch(4 BE).
//! inner = TLV, same 2-byte lengths:
//!   0x01 messageID          UTF-8
//!   0x02 senderSigningKey   32 bytes
//!   0x03 senderNickname     UTF-8
//!   0x04 timestamp          8 bytes big-endian ms
//!   0x05 content            UTF-8
//!   0x06 signature          64-byte Ed25519 over the v1 preimage
//!   0x0D signatureV2        64-byte Ed25519 over the v2 preimage
//! v1 preimage = "bitchat-group-msg-v1" || groupID || epoch || messageID || timestamp || content
//! v2 preimage = "bitchat-group-msg-v2" || groupID || epoch || len32||messageID ||
//!               len32||nickname || timestamp || len32||content   (len32 = u32 big-endian)
//! ```
//!
//! The frame itself is unsigned: the signature travels *inside* the ciphertext, which is what
//! keeps the sender secret from relays (`docs/research/03` §6 [S35]). A receiver proves the
//! payload was authored by `senderSigningKey` and checks that key against its roster — the
//! roster check is the caller's, as upstream says; this module only proves authorship.
//!
//! Group *state* (the inner `0x06` invite / `0x07` key update) is the opposite: a creator-signed
//! TLV (`GroupStatePayload` in upstream `Services/Groups/GroupProtocol.swift`, read 2026-12-14)
//! carrying groupID/name/key/epoch/roster/creatorFingerprint/signature. [`decode_state`] parses
//! it, [`verify_state`] checks the signer against the roster and the authorized-admin rules, and
//! only a state that passes both reaches the key table — issues #17/#18.

use bitchat_proto::{ed25519, frame};
use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

/// Frame type of a group message.
pub const TYPE_GROUP_MESSAGE: u8 = 0x25;
/// Length of the cleartext group ID.
pub const GROUP_ID_LEN: usize = 16;
/// Length of the shared group key.
pub const GROUP_KEY_LEN: usize = 32;
/// Length of the ChaCha20-Poly1305 nonce.
pub const NONCE_LEN: usize = 12;
/// Length of the AEAD tag.
pub const TAG_LEN: usize = 16;

const TAG_GROUP_ID: u8 = 0x01;
const TAG_EPOCH: u8 = 0x02;
const TAG_NONCE: u8 = 0x03;
const TAG_CIPHERTEXT: u8 = 0x04;

const INNER_MESSAGE_ID: u8 = 0x01;
const INNER_SENDER_KEY: u8 = 0x02;
const INNER_NICKNAME: u8 = 0x03;
const INNER_TIMESTAMP: u8 = 0x04;
const INNER_CONTENT: u8 = 0x05;
const INNER_SIGNATURE: u8 = 0x06;
const INNER_SIGNATURE_V2: u8 = 0x0D;

const DOMAIN_V1: &[u8] = b"bitchat-group-msg-v1";
const DOMAIN_V2: &[u8] = b"bitchat-group-msg-v2";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A TLV length runs past the buffer.
    Truncated,
    /// A field has a width the format fixes (group ID, key, nonce, signatures).
    BadLength,
    /// A required field is missing.
    MissingField,
    /// The AEAD tag did not verify, or the inner TLV did not parse.
    DecryptFailed,
    /// The Ed25519 signature inside did not verify against the sender key inside.
    BadSignature,
    /// A group state's signer is not an authorized admin (stored set for an existing group,
    /// creator/admin list for a new invite) — see [`verify_state`].
    Unauthorized,
    /// The destination buffer is too small.
    BufferTooSmall,
}

/// A parsed group message envelope.
#[derive(Clone, Copy, Debug)]
pub struct Envelope<'a> {
    pub group_id: &'a [u8],
    pub epoch: u32,
    pub nonce: &'a [u8],
    pub ciphertext: &'a [u8],
}

/// A decrypted, signature-checked group message.
#[derive(Clone, Debug)]
pub struct Plaintext<'a> {
    pub message_id: &'a [u8],
    pub sender_key: &'a [u8],
    pub nickname: &'a [u8],
    pub timestamp_ms: u64,
    pub content: &'a [u8],
}

fn put16(out: &mut [u8], offset: usize, tag: u8, value: &[u8]) -> Result<usize, Error> {
    let end = offset + 3 + value.len();
    if out.len() < end || value.len() > u16::MAX as usize {
        return Err(Error::BufferTooSmall);
    }
    out[offset] = tag;
    out[offset + 1] = (value.len() >> 8) as u8;
    out[offset + 2] = value.len() as u8;
    out[offset + 3..end].copy_from_slice(value);
    Ok(end)
}

fn u32_be(bytes: &[u8]) -> Option<u32> {
    if bytes.len() == 4 {
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    } else {
        None
    }
}

fn u64_be(bytes: &[u8]) -> Option<u64> {
    if bytes.len() == 8 {
        let mut b = [0u8; 8];
        b.copy_from_slice(bytes);
        Some(u64::from_be_bytes(b))
    } else {
        None
    }
}

/// Decode the envelope (the `0x25` frame payload).
pub fn decode_envelope(payload: &[u8]) -> Result<Envelope<'_>, Error> {
    let mut group_id = None;
    let mut epoch = None;
    let mut nonce = None;
    let mut ciphertext = None;
    let mut at = 0;
    while at < payload.len() {
        if payload.len() - at < 3 {
            return Err(Error::Truncated);
        }
        let tag = payload[at];
        let len = ((payload[at + 1] as usize) << 8) | payload[at + 2] as usize;
        at += 3;
        if payload.len() - at < len {
            return Err(Error::Truncated);
        }
        let value = &payload[at..at + len];
        match tag {
            TAG_GROUP_ID if len == GROUP_ID_LEN => group_id = Some(value),
            TAG_EPOCH => epoch = u32_be(value),
            TAG_NONCE if len == NONCE_LEN => nonce = Some(value),
            TAG_CIPHERTEXT if len > 0 => ciphertext = Some(value),
            _ => {}
        }
        at += len;
    }
    match (group_id, epoch, nonce, ciphertext) {
        (Some(group_id), Some(epoch), Some(nonce), Some(ciphertext)) => Ok(Envelope {
            group_id,
            epoch,
            nonce,
            ciphertext,
        }),
        _ => Err(Error::MissingField),
    }
}

/// The v1 signing preimage: `domain || groupID || epoch || messageID || timestamp || content`.
pub fn signing_preimage_v1(
    group_id: &[u8],
    epoch: u32,
    message_id: &[u8],
    timestamp_ms: u64,
    content: &[u8],
    out: &mut [u8],
) -> Result<usize, Error> {
    let mut at = 0;
    let parts: [&[u8]; 6] = [
        DOMAIN_V1,
        group_id,
        &epoch.to_be_bytes(),
        message_id,
        &timestamp_ms.to_be_bytes(),
        content,
    ];
    for part in parts {
        if out.len() - at < part.len() {
            return Err(Error::BufferTooSmall);
        }
        out[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    Ok(at)
}

/// The v2 signing preimage: length-prefixed variable fields, nickname bound in.
pub fn signing_preimage_v2(
    group_id: &[u8],
    epoch: u32,
    message_id: &[u8],
    nickname: &[u8],
    timestamp_ms: u64,
    content: &[u8],
    out: &mut [u8],
) -> Result<usize, Error> {
    let mut at = 0;
    let chunk = |out: &mut [u8], at: &mut usize, part: &[u8]| -> Result<(), Error> {
        if out.len() - *at < part.len() {
            return Err(Error::BufferTooSmall);
        }
        out[*at..*at + part.len()].copy_from_slice(part);
        *at += part.len();
        Ok(())
    };
    chunk(out, &mut at, DOMAIN_V2)?;
    chunk(out, &mut at, group_id)?;
    chunk(out, &mut at, &epoch.to_be_bytes())?;
    // Upstream's v2 order: len32||messageID, len32||nickname, timestamp, len32||content.
    for field in [message_id, nickname] {
        chunk(out, &mut at, &(field.len() as u32).to_be_bytes())?;
        chunk(out, &mut at, field)?;
    }
    chunk(out, &mut at, &timestamp_ms.to_be_bytes())?;
    chunk(out, &mut at, &(content.len() as u32).to_be_bytes())?;
    chunk(out, &mut at, content)?;
    Ok(at)
}

/// What [`seal`] needs to build one group message.
pub struct SealInput<'a> {
    pub key: &'a [u8; GROUP_KEY_LEN],
    pub group_id: &'a [u8; GROUP_ID_LEN],
    pub epoch: u32,
    pub message_id: &'a [u8],
    pub nickname: &'a [u8],
    pub content: &'a [u8],
    pub timestamp_ms: u64,
    pub signer: &'a ed25519::KeyPair,
    /// Caller-supplied randomness (the board's TRNG; this crate has no RNG of its own).
    pub nonce: &'a [u8; NONCE_LEN],
}

/// Seal a group message into a `0x25` frame payload.
pub fn seal(input: &SealInput<'_>, out: &mut [u8]) -> Result<usize, Error> {
    let SealInput {
        key,
        group_id,
        epoch,
        message_id,
        nickname,
        content,
        timestamp_ms,
        signer,
        nonce,
    } = *input;
    // Inner TLV, then both signatures over their preimages.
    let mut inner = [0u8; 1024];
    let mut at = 0;
    at = put16(&mut inner, at, INNER_MESSAGE_ID, message_id)?;
    at = put16(
        &mut inner,
        at,
        INNER_SENDER_KEY,
        &signer.public_key().as_bytes(),
    )?;
    at = put16(&mut inner, at, INNER_NICKNAME, nickname)?;
    at = put16(&mut inner, at, INNER_TIMESTAMP, &timestamp_ms.to_be_bytes())?;
    at = put16(&mut inner, at, INNER_CONTENT, content)?;
    let mut preimage = [0u8; 1024];
    let n = signing_preimage_v1(
        group_id,
        epoch,
        message_id,
        timestamp_ms,
        content,
        &mut preimage,
    )?;
    let sig = signer.sign(&preimage[..n]);
    at = put16(&mut inner, at, INNER_SIGNATURE, &sig)?;
    let n2 = signing_preimage_v2(
        group_id,
        epoch,
        message_id,
        nickname,
        timestamp_ms,
        content,
        &mut preimage,
    )?;
    let sig2 = signer.sign(&preimage[..n2]);
    at = put16(&mut inner, at, INNER_SIGNATURE_V2, &sig2)?;

    // AEAD: key = group key, AAD = groupID || epoch, nonce from the caller.
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let mut aad = [0u8; GROUP_ID_LEN + 4];
    aad[..GROUP_ID_LEN].copy_from_slice(group_id);
    aad[GROUP_ID_LEN..].copy_from_slice(&epoch.to_be_bytes());
    let tag = cipher
        .encrypt_in_place_detached(Nonce::from_slice(nonce), &aad, &mut inner[..at])
        .map_err(|_| Error::DecryptFailed)?;
    let ct_len = at;

    // Envelope around it.
    let mut env = [0u8; 1280];
    let mut at = 0;
    at = put16(&mut env, at, TAG_GROUP_ID, group_id)?;
    at = put16(&mut env, at, TAG_EPOCH, &epoch.to_be_bytes())?;
    at = put16(&mut env, at, TAG_NONCE, nonce)?;
    let ct_total = ct_len + TAG_LEN;
    let ct_end = at + 3 + ct_total;
    if env.len() < ct_end {
        return Err(Error::BufferTooSmall);
    }
    env[at] = TAG_CIPHERTEXT;
    env[at + 1] = (ct_total >> 8) as u8;
    env[at + 2] = ct_total as u8;
    env[at + 3..at + 3 + ct_len].copy_from_slice(&inner[..ct_len]);
    env[at + 3 + ct_len..ct_end].copy_from_slice(tag.as_slice());
    at = ct_end;
    if out.len() < at {
        return Err(Error::BufferTooSmall);
    }
    out[..at].copy_from_slice(&env[..at]);
    Ok(at)
}

/// Open an envelope payload with the group key: AEAD first, then inner TLV, then the v1
/// signature against the sender key carried inside.
pub fn open<'a>(
    key: &[u8; GROUP_KEY_LEN],
    payload: &[u8],
    scratch: &'a mut [u8],
) -> Result<Plaintext<'a>, Error> {
    let env = decode_envelope(payload)?;
    if env.ciphertext.len() < TAG_LEN {
        return Err(Error::DecryptFailed);
    }
    let (body, tag) = env.ciphertext.split_at(env.ciphertext.len() - TAG_LEN);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let mut aad = [0u8; GROUP_ID_LEN + 4];
    aad[..GROUP_ID_LEN].copy_from_slice(env.group_id);
    aad[GROUP_ID_LEN..].copy_from_slice(&env.epoch.to_be_bytes());
    if scratch.len() < body.len() {
        return Err(Error::BufferTooSmall);
    }
    scratch[..body.len()].copy_from_slice(body);
    cipher
        .decrypt_in_place_detached(
            Nonce::from_slice(env.nonce),
            &aad,
            &mut scratch[..body.len()],
            chacha20poly1305::Tag::from_slice(tag),
        )
        .map_err(|_| Error::DecryptFailed)?;
    let inner = &scratch[..body.len()];

    let mut message_id = None;
    let mut sender_key = None;
    let mut nickname = None;
    let mut timestamp = None;
    let mut content = None;
    let mut signature = None;
    let mut at = 0;
    while at < inner.len() {
        if inner.len() - at < 3 {
            return Err(Error::Truncated);
        }
        let tag = inner[at];
        let len = ((inner[at + 1] as usize) << 8) | inner[at + 2] as usize;
        at += 3;
        if inner.len() - at < len {
            return Err(Error::Truncated);
        }
        let value = &inner[at..at + len];
        match tag {
            INNER_MESSAGE_ID => message_id = Some(value),
            INNER_SENDER_KEY if len == 32 => sender_key = Some(value),
            INNER_NICKNAME => nickname = Some(value),
            INNER_TIMESTAMP => timestamp = u64_be(value),
            INNER_CONTENT => content = Some(value),
            INNER_SIGNATURE if len == 64 => signature = Some(value),
            _ => {}
        }
        at += len;
    }
    let (message_id, sender_key, nickname, content, signature) =
        match (message_id, sender_key, nickname, content, signature) {
            (Some(a), Some(b), Some(c), Some(e), Some(f)) => (a, b, c, e, f),
            _ => return Err(Error::MissingField),
        };
    let timestamp = match timestamp {
        Some(t) => t,
        None => return Err(Error::MissingField),
    };
    // Verify the v1 signature against the sender key the payload itself carries.
    let mut preimage = [0u8; 1024];
    let n = signing_preimage_v1(
        env.group_id,
        env.epoch,
        message_id,
        timestamp,
        content,
        &mut preimage,
    )?;
    let key = ed25519::PublicKey::from_bytes(sender_key).map_err(|_| Error::BadSignature)?;
    key.verify(&preimage[..n], signature)
        .map_err(|_| Error::BadSignature)?;
    Ok(Plaintext {
        message_id,
        sender_key,
        nickname,
        timestamp_ms: timestamp,
        content,
    })
}

/// Width of a member fingerprint (the full SHA-256 of a Noise static key — `peer_id.rs`).
pub const FINGERPRINT_LEN: usize = bitchat_proto::peer_id::FINGERPRINT_LEN;
/// Width of an Ed25519 signing key / signature.
pub const SIGNING_KEY_LEN: usize = ed25519::PUBLIC_KEY_LEN;
pub const SIGNATURE_LEN: usize = ed25519::SIGNATURE_LEN;

/// Longest group name this board keeps. A stock group name is short (`yolo`, `crew-3`); 24 bytes is
/// what the dropdown column can draw without eliding past recognition. This is a *display* limit —
/// the signature covers the full wire name, so decoding never truncates (see [`State::name`]).
pub const MAX_GROUP_NAME: usize = 24;
/// Upstream name limits (`BitchatGroup.maxNameLength` / `maxNameUTF8Bytes`, GroupModels.swift):
/// a state whose name exceeds either is dropped before it can touch the key table.
pub const MAX_STATE_NAME_CHARS: usize = 40;
pub const MAX_STATE_NAME_BYTES: usize = 160;

/// The group-state TLV tags of a stock app's creator-signed invite (`0x06`) and key update
/// (`0x07`) — `GroupStatePayload.FieldType` in `Services/Groups/GroupProtocol.swift` at the pinned
/// commit, read 2026-12-14.
const STATE_GROUP_ID: u8 = 0x01;
const STATE_NAME: u8 = 0x02;
const STATE_KEY: u8 = 0x03;
const STATE_EPOCH: u8 = 0x04;
const STATE_ROSTER: u8 = 0x05;
const STATE_CREATOR_FP: u8 = 0x06;
const STATE_SIGNATURE: u8 = 0x07;
const STATE_MEMBER_ROUTING: u8 = 0x08;
const STATE_ADMIN_FPS: u8 = 0x09;
const STATE_SIGNER_FP: u8 = 0x0A;
const STATE_CREW_MODE: u8 = 0x0B;
const STATE_SIGNATURE_V3: u8 = 0x0C;

/// Signing domains for group state (upstream `GroupStatePayload.signingDomain*V*`).
const STATE_DOMAIN_V1: &[u8] = b"bitchat-group-v1";
const STATE_DOMAIN_V2: &[u8] = b"bitchat-group-v2";
const STATE_DOMAIN_V3: &[u8] = b"bitchat-group-v3";

/// Roster size cap from upstream (`BitchatGroup.maxMembers`). A state naming more members than
/// this is refused outright, before any signature work.
pub const MAX_ROSTER_WIRE: usize = 64;
/// How many admin fingerprints a state may carry. The v2 signature hashes all of them joined, so
/// the parse buffer is bounded by this; a creator-only group carries exactly one. Bench limit —
/// upstream allows `maxMembers`.
pub const MAX_ADMINS: usize = 8;
/// How many admin fingerprints are *stored* per group (the wire may carry up to [`MAX_ADMINS`]).
pub const MAX_ADMINS_STORED: usize = 4;
/// How many roster members are *stored* per group, for the `0x25` sender check. A group with more
/// members than this is still accepted — the signature covers the whole roster blob — but only the
/// first [`MAX_MEMBERS_PER_GROUP`] members' messages pass the membership check. Six covers the
/// bench (phone + two boards) with room; `Node`'s stack budget is the reason it is not 64.
pub const MAX_MEMBERS_PER_GROUP: usize = 6;

/// One roster member, as stored in a [`Group`] or read from a wire roster blob.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Member {
    pub fingerprint: [u8; FINGERPRINT_LEN],
    pub signing_key: [u8; SIGNING_KEY_LEN],
}

/// A stored group: cleartext ID plus the shared key, epoch, and the *verified* roster that came
/// with the accepted invite. The roster is what lets the node (a) pin the signer of the next key
/// update to the stored key, (b) require a new state to carry the same creator, and (c) check that
/// the `senderSigningKey` inside an opened `0x25` belongs to the group before displaying it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Group {
    pub id: [u8; GROUP_ID_LEN],
    pub key: [u8; GROUP_KEY_LEN],
    pub epoch: u32,
    /// The creator's fingerprint and signing key, pinned when the invite was accepted. All-zero
    /// means "joined by key, not by invite" (the console `gjoin` path); the creator pin is then
    /// unknown and skipped, not matched against zeros.
    pub creator_fp: [u8; FINGERPRINT_LEN],
    pub creator_key: [u8; SIGNING_KEY_LEN],
    pub admins: [[u8; FINGERPRINT_LEN]; MAX_ADMINS_STORED],
    pub admin_count: usize,
    pub members: [Member; MAX_MEMBERS_PER_GROUP],
    pub member_count: usize,
}

impl Group {
    /// Build a group from an id, a key and an epoch, with no roster: the console `gjoin` path.
    /// The *name* stays out of the node on purpose — it is display state, and `Node` is a stack
    /// temporary with a 13 KiB budget, so the firmware remembers labels instead.
    pub const fn unnamed(id: [u8; GROUP_ID_LEN], key: [u8; GROUP_KEY_LEN], epoch: u32) -> Self {
        Self {
            id,
            key,
            epoch,
            creator_fp: [0u8; FINGERPRINT_LEN],
            creator_key: [0u8; SIGNING_KEY_LEN],
            admins: [[0u8; FINGERPRINT_LEN]; MAX_ADMINS_STORED],
            admin_count: 0,
            members: [Member {
                fingerprint: [0u8; FINGERPRINT_LEN],
                signing_key: [0u8; SIGNING_KEY_LEN],
            }; MAX_MEMBERS_PER_GROUP],
            member_count: 0,
        }
    }

    /// Build the stored form of a *verified* state: roster and admin list truncated to the
    /// storage caps (the signature was checked over the full wire blobs before this runs).
    pub fn from_state(state: &State<'_>) -> Self {
        let mut g = Self::unnamed(state.id, state.key, state.epoch);
        g.creator_fp = state.creator_fp;
        if let Some(creator) = roster_find(state.roster, &state.creator_fp) {
            g.creator_key = creator.signing_key;
        }
        let admin_count = core::cmp::min(state.admin_count, MAX_ADMINS_STORED);
        g.admins[..admin_count].copy_from_slice(&state.admins[..admin_count]);
        g.admin_count = admin_count;
        let count = roster_count(state.roster).unwrap_or(0);
        let stored = core::cmp::min(count, MAX_MEMBERS_PER_GROUP);
        for (i, member) in roster_iter(state.roster).take(stored).enumerate() {
            g.members[i] = Member {
                fingerprint: member.fingerprint,
                signing_key: member.signing_key,
            };
        }
        g.member_count = stored;
        g
    }

    /// Whether the roster is known (invite path). A key-only join has no roster and the `0x25`
    /// membership check is skipped for it — the console `gjoin` bench path.
    pub fn has_roster(&self) -> bool {
        self.member_count > 0
    }

    /// Whether `signing_key` belongs to a stored roster member (the `0x25` sender check, #18).
    pub fn is_member_key(&self, signing_key: &[u8]) -> bool {
        self.members[..self.member_count]
            .iter()
            .any(|m| m.signing_key[..] == *signing_key)
    }

    /// The stored signing key pinned for `fingerprint`, if the stored roster has it. An existing
    /// group requires the next state's signer to match this key exactly (upstream
    /// `pinnedSignerSigningKey`).
    pub fn signer_key(&self, fingerprint: &[u8; FINGERPRINT_LEN]) -> Option<[u8; SIGNING_KEY_LEN]> {
        self.members[..self.member_count]
            .iter()
            .find(|m| &m.fingerprint == fingerprint)
            .map(|m| m.signing_key)
    }

    /// Whether `fingerprint` is an authorized admin of the *stored* group: creator or in the
    /// stored admin list.
    pub fn is_admin_fp(&self, fingerprint: &[u8; FINGERPRINT_LEN]) -> bool {
        self.creator_fp == *fingerprint || self.admins[..self.admin_count].contains(fingerprint)
    }

    /// Upstream `hasSameCreator`: same creator fingerprint AND same creator signing key. A
    /// key-only join (zeroed creator) has no pin, so it matches anything — documented bench
    /// behaviour, not a verification bypass: the signature itself is still checked.
    pub fn has_same_creator(
        &self,
        creator_fp: &[u8; FINGERPRINT_LEN],
        creator_key: &[u8; SIGNING_KEY_LEN],
    ) -> bool {
        if self.creator_fp == [0u8; FINGERPRINT_LEN] {
            return true;
        }
        &self.creator_fp == creator_fp && &self.creator_key == creator_key
    }
}

/// The parts of a creator-signed group state (`0x06` invite / `0x07` key update).
///
/// Every field the upstream signature covers is kept — the raw roster blob included, because the
/// signature is over `SHA-256(rosterBlob)`, not over a re-encoding of it. `name` is the full wire
/// name, never truncated: the signature covers it too.
#[derive(Clone, Copy, Debug)]
pub struct State<'a> {
    pub id: [u8; GROUP_ID_LEN],
    pub key: [u8; GROUP_KEY_LEN],
    pub epoch: u32,
    pub name: &'a [u8],
    pub roster: &'a [u8],
    pub creator_fp: [u8; FINGERPRINT_LEN],
    /// Defaults to `creator_fp` when the optional TLV `0x0A` is absent.
    pub signer_fp: [u8; FINGERPRINT_LEN],
    pub admins: [[u8; FINGERPRINT_LEN]; MAX_ADMINS],
    pub admin_count: usize,
    pub signature: [u8; SIGNATURE_LEN],
    pub signature_v3: Option<[u8; SIGNATURE_LEN]>,
    /// Raw TLV `0x08` value, present only when the state carries member routing.
    pub member_routing: Option<&'a [u8]>,
    pub crew_mode: bool,
}

impl State<'_> {
    /// Upstream `usesV2Signing`: anything but a creator-only, non-crew state is signed with the
    /// v2 content (which binds the admin list, signer and crew flag).
    pub fn uses_v2_signing(&self) -> bool {
        self.signer_fp != self.creator_fp
            || self.crew_mode
            || self.admin_count != 1
            || self.admins[0] != self.creator_fp
    }

    fn admins_contain(&self, fp: &[u8; FINGERPRINT_LEN]) -> bool {
        self.admins[..self.admin_count].contains(fp)
    }
}

/// One member of a wire roster blob, borrowed.
#[derive(Clone, Copy, Debug)]
pub struct RosterMember<'a> {
    pub fingerprint: [u8; FINGERPRINT_LEN],
    pub signing_key: [u8; SIGNING_KEY_LEN],
    pub nickname: &'a [u8],
}

/// Validate a roster blob's framing and return the member count. The blob is
/// `count(1) || per member: fingerprint(32) || signingKey(32) || nickLen(1) || nick(nickLen)`
/// (`GroupRosterCoding`, upstream GroupProtocol.swift).
pub fn roster_count(blob: &[u8]) -> Option<usize> {
    let count = *blob.first()? as usize;
    if count == 0 || count > MAX_ROSTER_WIRE {
        return None;
    }
    let mut at = 1usize;
    for _ in 0..count {
        if blob.len() - at < FINGERPRINT_LEN + SIGNING_KEY_LEN + 1 {
            return None;
        }
        let nick_len = blob[at + FINGERPRINT_LEN + SIGNING_KEY_LEN] as usize;
        at += FINGERPRINT_LEN + SIGNING_KEY_LEN + 1;
        if blob.len() - at < nick_len {
            return None;
        }
        at += nick_len;
    }
    if at != blob.len() {
        return None;
    }
    Some(count)
}

/// Iterate a roster blob. The caller should have checked [`roster_count`]; iteration stops at the
/// first malformed entry rather than reading past the buffer.
pub fn roster_iter(blob: &[u8]) -> RosterIter<'_> {
    RosterIter {
        blob,
        at: if blob.is_empty() { 0 } else { 1 },
    }
}

pub struct RosterIter<'a> {
    blob: &'a [u8],
    at: usize,
}

impl<'a> Iterator for RosterIter<'a> {
    type Item = RosterMember<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let b = self.blob;
        let fp_start = self.at;
        let key_start = fp_start + FINGERPRINT_LEN;
        let nick_len_at = key_start + SIGNING_KEY_LEN;
        if nick_len_at >= b.len() || nick_len_at + 1 > b.len() {
            return None;
        }
        let nick_len = b[nick_len_at] as usize;
        let nick_start = nick_len_at + 1;
        if nick_start + nick_len > b.len() {
            return None;
        }
        let mut fingerprint = [0u8; FINGERPRINT_LEN];
        fingerprint.copy_from_slice(&b[fp_start..key_start]);
        let mut signing_key = [0u8; SIGNING_KEY_LEN];
        signing_key.copy_from_slice(&b[key_start..nick_len_at]);
        let member = RosterMember {
            fingerprint,
            signing_key,
            nickname: &b[nick_start..nick_start + nick_len],
        };
        self.at = nick_start + nick_len;
        Some(member)
    }
}

/// Find the roster member with `fingerprint`, if the blob is well-framed and contains it.
pub fn roster_find<'a>(
    blob: &'a [u8],
    fingerprint: &[u8; FINGERPRINT_LEN],
) -> Option<RosterMember<'a>> {
    roster_count(blob)?;
    roster_iter(blob).find(|m| &m.fingerprint == fingerprint)
}

/// Lowercase hex of `src` into `out`; returns the bytes written (2×`src.len()`).
fn hex_lower(src: &[u8], out: &mut [u8]) -> usize {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, byte) in src.iter().enumerate() {
        out[2 * i] = HEX[(byte >> 4) as usize];
        out[2 * i + 1] = HEX[(byte & 0x0f) as usize];
    }
    2 * src.len()
}

/// Parse a group invite / key update payload (`0x06` / `0x07`) into every field the upstream
/// signature covers. Returns `None` on any framing error, wrong field width, duplicate `0x0C`,
/// roster blob that does not parse, an oversized admin list, or a name that is not UTF-8 within
/// the upstream limits — a state this returns `Some` for is *well-formed*, not yet *verified*;
/// [`verify_state`] is the check that matters (issues #17/#18).
pub fn decode_state(payload: &[u8]) -> Option<State<'_>> {
    let mut id = None;
    let mut key = None;
    let mut epoch = None;
    let mut name: Option<&[u8]> = None;
    let mut roster = None;
    let mut creator_fp = None;
    let mut signature = None;
    let mut signature_v3 = None;
    let mut member_routing = None;
    let mut admins: Option<([[u8; FINGERPRINT_LEN]; MAX_ADMINS], usize)> = None;
    let mut signer_fp = None;
    let mut crew_mode = false;
    let mut at = 0usize;
    while at < payload.len() {
        // Every field is `tag(1) length(2, big endian) value(len)`; a length that runs past the
        // buffer ends the parse rather than being trusted (AGENTS.md §4).
        if payload.len() - at < 3 {
            return None;
        }
        let tag = payload[at];
        let len = ((payload[at + 1] as usize) << 8) | payload[at + 2] as usize;
        at += 3;
        if payload.len() - at < len {
            return None;
        }
        let value = &payload[at..at + len];
        match tag {
            STATE_GROUP_ID if len == GROUP_ID_LEN => {
                let mut out = [0u8; GROUP_ID_LEN];
                out.copy_from_slice(value);
                id = Some(out);
            }
            STATE_KEY if len == GROUP_KEY_LEN => {
                let mut out = [0u8; GROUP_KEY_LEN];
                out.copy_from_slice(value);
                key = Some(out);
            }
            STATE_EPOCH if len == 4 => {
                epoch = Some(u32::from_be_bytes([value[0], value[1], value[2], value[3]]));
            }
            STATE_NAME if !value.is_empty() => name = Some(value),
            STATE_ROSTER if roster.is_none() => roster = Some(value),
            STATE_CREATOR_FP if len == FINGERPRINT_LEN => {
                let mut out = [0u8; FINGERPRINT_LEN];
                out.copy_from_slice(value);
                creator_fp = Some(out);
            }
            STATE_SIGNATURE if len == SIGNATURE_LEN => {
                let mut out = [0u8; SIGNATURE_LEN];
                out.copy_from_slice(value);
                signature = Some(out);
            }
            STATE_MEMBER_ROUTING if member_routing.is_none() => member_routing = Some(value),
            STATE_ADMIN_FPS if admins.is_none() => {
                // `count(1) || count × fingerprint(32)`; `decodeAdminFingerprints` upstream.
                let count = *value.first()? as usize;
                if count == 0 || count > MAX_ADMINS || value.len() != 1 + count * FINGERPRINT_LEN {
                    return None;
                }
                let mut fps = [[0u8; FINGERPRINT_LEN]; MAX_ADMINS];
                for i in 0..count {
                    fps[i].copy_from_slice(
                        &value[1 + i * FINGERPRINT_LEN..1 + (i + 1) * FINGERPRINT_LEN],
                    );
                }
                admins = Some((fps, count));
            }
            STATE_SIGNER_FP if len == FINGERPRINT_LEN => {
                let mut out = [0u8; FINGERPRINT_LEN];
                out.copy_from_slice(value);
                signer_fp = Some(out);
            }
            STATE_CREW_MODE if len == 1 => crew_mode = value[0] == 0x01,
            STATE_SIGNATURE_V3 if len == SIGNATURE_LEN => {
                if signature_v3.is_some() {
                    return None; // upstream rejects a duplicate 0x0C
                }
                let mut out = [0u8; SIGNATURE_LEN];
                out.copy_from_slice(value);
                signature_v3 = Some(out);
            }
            _ => {}
        }
        at += len;
    }
    let id = id?;
    let key = key?;
    let epoch = epoch?;
    let creator_fp = creator_fp?;
    let signature = signature?;
    let roster = roster?;
    roster_count(roster)?; // the blob must frame, and be non-empty (upstream: members non-empty)
    let name = name?;
    let name_str = core::str::from_utf8(name).ok()?;
    let trimmed = name_str.trim_matches(|c: char| c.is_whitespace());
    if trimmed.is_empty()
        || name_str.chars().count() > MAX_STATE_NAME_CHARS
        || name.len() > MAX_STATE_NAME_BYTES
    {
        return None;
    }
    // A routing field is only well-formed if it is `count(1) || count × (fp 32 || key 32)` and a
    // v3 signature is present to bind it (upstream rejects TLV 0x08 without 0x0C).
    if let Some(routing) = member_routing {
        let count = *routing.first()? as usize;
        if count == 0 || count > MAX_ROSTER_WIRE || routing.len() != 1 + count * 2 * FINGERPRINT_LEN
        {
            return None;
        }
        signature_v3?;
    }
    let (admin_fps, admin_count) = admins.unwrap_or_else(|| {
        let mut fps = [[0u8; FINGERPRINT_LEN]; MAX_ADMINS];
        fps[0] = creator_fp;
        (fps, 1)
    });
    Some(State {
        id,
        key,
        epoch,
        name,
        roster,
        creator_fp,
        signer_fp: signer_fp.unwrap_or(creator_fp),
        admins: admin_fps,
        admin_count,
        signature,
        signature_v3,
        member_routing,
        crew_mode,
    })
}

/// The shared prefix of every state signing content:
/// `domain || groupID || epoch || SHA-256(key) || SHA-256(rosterBlob) || SHA-256(name)` — only
/// the domain differs between v1/v2/v3 (upstream `signingContent*V*`).
fn state_content_base(
    domain: &[u8],
    id: &[u8; GROUP_ID_LEN],
    epoch: u32,
    key: &[u8; GROUP_KEY_LEN],
    roster: &[u8],
    name: &[u8],
    out: &mut [u8],
) -> Result<usize, Error> {
    let key_hash = bitchat_proto::sha256::sha256(key);
    let roster_hash = bitchat_proto::sha256::sha256(roster);
    let name_hash = bitchat_proto::sha256::sha256(name);
    let parts: [&[u8]; 6] = [
        domain,
        id,
        &epoch.to_be_bytes(),
        &key_hash,
        &roster_hash,
        &name_hash,
    ];
    let mut at = 0;
    for part in parts {
        if out.len() - at < part.len() {
            return Err(Error::BufferTooSmall);
        }
        out[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    Ok(at)
}

/// Append `SHA-256(lowercase-hex(fingerprint))` to the content — upstream hashes the *hex string*,
/// not the raw bytes (`Data(signerFingerprint.utf8).sha256Hash()`).
fn append_fp_hash(fp: &[u8; FINGERPRINT_LEN], out: &mut [u8], at: &mut usize) -> Result<(), Error> {
    let mut hex = [0u8; 2 * FINGERPRINT_LEN];
    hex_lower(fp, &mut hex);
    let hash = bitchat_proto::sha256::sha256(&hex);
    if out.len() - *at < hash.len() {
        return Err(Error::BufferTooSmall);
    }
    out[*at..*at + hash.len()].copy_from_slice(&hash);
    *at += hash.len();
    Ok(())
}

/// Append the `SHA-256(admins sorted, joined ",")` term of the v2/v3 content. Sorting the raw
/// 32-byte fingerprints is the same order as sorting their lowercase hex strings (each nibble
/// maps to an increasing ASCII char), which is what upstream sorts.
fn append_admins_hash(
    admins: &[[u8; FINGERPRINT_LEN]],
    out: &mut [u8],
    at: &mut usize,
) -> Result<(), Error> {
    let mut sorted = [[0u8; FINGERPRINT_LEN]; MAX_ADMINS];
    sorted[..admins.len()].copy_from_slice(admins);
    sorted[..admins.len()].sort_unstable();
    let mut joined = [0u8; MAX_ADMINS * (2 * FINGERPRINT_LEN + 1)];
    let mut jat = 0usize;
    for (i, fp) in sorted[..admins.len()].iter().enumerate() {
        if i > 0 {
            joined[jat] = b',';
            jat += 1;
        }
        jat += hex_lower(fp, &mut joined[jat..]);
    }
    let hash = bitchat_proto::sha256::sha256(&joined[..jat]);
    if out.len() - *at < hash.len() {
        return Err(Error::BufferTooSmall);
    }
    out[*at..*at + hash.len()].copy_from_slice(&hash);
    *at += hash.len();
    Ok(())
}

/// The v2 content: the shared fields under `"bitchat-group-v2"`, then
/// `SHA-256(admins joined) || SHA-256(signer hex) || crew byte` — upstream `signingContentV2`.
fn state_content_v2(state: &State, out: &mut [u8]) -> Result<usize, Error> {
    let mut at = state_content_base(
        STATE_DOMAIN_V2,
        &state.id,
        state.epoch,
        &state.key,
        state.roster,
        state.name,
        out,
    )?;
    append_admins_hash(&state.admins[..state.admin_count], out, &mut at)?;
    append_fp_hash(&state.signer_fp, out, &mut at)?;
    if out.len() - at < 1 {
        return Err(Error::BufferTooSmall);
    }
    out[at] = if state.crew_mode { 0x01 } else { 0x00 };
    at += 1;
    Ok(at)
}

/// The v3 content: the shared fields under `"bitchat-group-v3"`, then
/// `SHA-256(creator hex) || SHA-256(admins joined) || SHA-256(signer hex) || crew byte ||
/// SHA-256(memberRouting || empty)` — upstream `signingContentV3` (note the creator hash comes
/// *before* the admins hash).
fn state_content_v3(state: &State, out: &mut [u8]) -> Result<usize, Error> {
    let mut at = state_content_base(
        STATE_DOMAIN_V3,
        &state.id,
        state.epoch,
        &state.key,
        state.roster,
        state.name,
        out,
    )?;
    append_fp_hash(&state.creator_fp, out, &mut at)?;
    append_admins_hash(&state.admins[..state.admin_count], out, &mut at)?;
    append_fp_hash(&state.signer_fp, out, &mut at)?;
    if out.len() - at < 1 {
        return Err(Error::BufferTooSmall);
    }
    out[at] = if state.crew_mode { 0x01 } else { 0x00 };
    at += 1;
    let routing_hash = bitchat_proto::sha256::sha256(state.member_routing.unwrap_or(&[]));
    if out.len() - at < routing_hash.len() {
        return Err(Error::BufferTooSmall);
    }
    out[at..at + routing_hash.len()].copy_from_slice(&routing_hash);
    at += routing_hash.len();
    Ok(at)
}

/// Verify a decoded group state the way upstream's `verifyAuthorizedSignature` does
/// (`GroupProtocol.swift`, read 2026-12-14; the call site is `ChatGroupCoordinator.applyGroupState`):
///
/// 1. the signer named by the state (`signer_fp`, default the creator) must be a member of the
///    state's own roster — the roster pins the signer's Ed25519 key;
/// 2. when `authorized_admins` is given (an existing group), the signer must be in that stored
///    set; for a brand-new invite the signer must be the creator or in the state's admin list;
/// 3. when `pinned_signer_key` is given (an existing group), the roster's key for the signer must
///    equal it, and the signature verifies against the *pinned* key;
/// 4. the legacy signature (`0x07`) verifies over the v1 or v2 content (chosen by
///    [`State::uses_v2_signing`]);
/// 5. if member routing (`0x08`) is present, a v3 signature must be present and verify over the v3
///    content with that blob; a v3 signature without routing verifies over the empty blob.
///
/// This is the check that was missing when invites were accepted on session authentication alone
/// (issues #17/#18): without it any peer with a Noise session could replace a group's key.
pub fn verify_state(
    state: &State<'_>,
    authorized_admins: Option<(&[u8; FINGERPRINT_LEN], &[[u8; FINGERPRINT_LEN]])>,
    pinned_signer_key: Option<&[u8; SIGNING_KEY_LEN]>,
) -> Result<(), Error> {
    let signer = roster_find(state.roster, &state.signer_fp).ok_or(Error::BadSignature)?;
    match authorized_admins {
        Some((creator_fp, admins)) => {
            if &state.signer_fp != creator_fp && !admins.contains(&state.signer_fp) {
                return Err(Error::Unauthorized);
            }
        }
        None => {
            if state.signer_fp != state.creator_fp && !state.admins_contain(&state.signer_fp) {
                return Err(Error::Unauthorized);
            }
        }
    }
    let verification_key = match pinned_signer_key {
        Some(pinned) => {
            if &signer.signing_key != pinned {
                return Err(Error::BadSignature);
            }
            *pinned
        }
        None => signer.signing_key,
    };
    let key = ed25519::PublicKey::from_bytes(&verification_key).map_err(|_| Error::BadSignature)?;
    let mut content = [0u8; 512];
    let n = if state.uses_v2_signing() {
        state_content_v2(state, &mut content)?
    } else {
        state_content_base(
            STATE_DOMAIN_V1,
            &state.id,
            state.epoch,
            &state.key,
            state.roster,
            state.name,
            &mut content,
        )?
    };
    key.verify(&content[..n], &state.signature)
        .map_err(|_| Error::BadSignature)?;
    match state.member_routing {
        Some(_) => {
            let v3 = state.signature_v3.ok_or(Error::BadSignature)?;
            let n3 = state_content_v3(state, &mut content)?;
            key.verify(&content[..n3], &v3)
                .map_err(|_| Error::BadSignature)?;
        }
        None => {
            if let Some(v3) = state.signature_v3 {
                let n3 = state_content_v3(state, &mut content)?;
                key.verify(&content[..n3], &v3)
                    .map_err(|_| Error::BadSignature)?;
            }
        }
    }
    Ok(())
}

/// What [`seal_state`] needs to build one signed group state (upstream `makeSigned`).
pub struct StateInput<'a> {
    pub id: &'a [u8; GROUP_ID_LEN],
    pub name: &'a [u8],
    pub key: &'a [u8; GROUP_KEY_LEN],
    pub epoch: u32,
    /// Roster members, creator first (the blob is count-prefixed and order-preserved).
    pub members: &'a [RosterEntry<'a>],
    pub creator_fp: &'a [u8; FINGERPRINT_LEN],
    pub signer: &'a ed25519::KeyPair,
    /// Defaults to `creator_fp`. Set together with `admins`/`crew_mode` to produce a v2/v3 state.
    pub signer_fp: Option<[u8; FINGERPRINT_LEN]>,
    /// Defaults to `[creator_fp]`.
    pub admins: Option<&'a [[u8; FINGERPRINT_LEN]]>,
    pub crew_mode: bool,
}

/// One roster entry for [`seal_state`]: fingerprint, signing key, nickname.
pub struct RosterEntry<'a> {
    pub fingerprint: [u8; FINGERPRINT_LEN],
    pub signing_key: [u8; SIGNING_KEY_LEN],
    pub nickname: &'a [u8],
}

/// Encode a roster blob (`GroupRosterCoding.encode`): `count(1) || per member fp(32) || key(32) ||
/// nickLen(1) || nick`.
pub fn encode_roster(members: &[RosterEntry<'_>], out: &mut [u8]) -> Result<usize, Error> {
    if members.is_empty() || members.len() > MAX_ROSTER_WIRE {
        return Err(Error::BadLength);
    }
    if out.is_empty() {
        return Err(Error::BufferTooSmall);
    }
    let mut at = 1usize;
    out[0] = members.len() as u8;
    for m in members {
        if m.nickname.len() > u8::MAX as usize {
            return Err(Error::BadLength);
        }
        let need = FINGERPRINT_LEN + SIGNING_KEY_LEN + 1 + m.nickname.len();
        if out.len() - at < need {
            return Err(Error::BufferTooSmall);
        }
        out[at..at + FINGERPRINT_LEN].copy_from_slice(&m.fingerprint);
        at += FINGERPRINT_LEN;
        out[at..at + SIGNING_KEY_LEN].copy_from_slice(&m.signing_key);
        at += SIGNING_KEY_LEN;
        out[at] = m.nickname.len() as u8;
        at += 1;
        out[at..at + m.nickname.len()].copy_from_slice(m.nickname);
        at += m.nickname.len();
    }
    Ok(at)
}

/// Build a creator-signed group state payload (upstream `GroupStatePayload.encode` +
/// `makeSigned`): the legacy signature in TLV `0x07` (v1 or v2 content, whichever
/// [`State::uses_v2_signing`] selects for these fields) plus a v3 signature in TLV `0x0C`, both
/// over the exact roster blob emitted. Used by the host tests to produce invites a verifier must
/// accept — and by anything that later sends invites from the board.
pub fn seal_state(input: &StateInput<'_>, out: &mut [u8]) -> Result<usize, Error> {
    let signer_fp = input.signer_fp.unwrap_or(*input.creator_fp);
    let mut roster = [0u8; 1 + MAX_ROSTER_WIRE * (FINGERPRINT_LEN + SIGNING_KEY_LEN + 1 + 64)];
    let roster_len = encode_roster(input.members, &mut roster)?;
    let roster_blob = &roster[..roster_len];

    // Assemble a State to reuse the content builders and the v2 selector.
    let mut admins = [[0u8; FINGERPRINT_LEN]; MAX_ADMINS];
    let admin_count = match input.admins {
        Some(list) if !list.is_empty() && list.len() <= MAX_ADMINS => {
            admins[..list.len()].copy_from_slice(list);
            list.len()
        }
        _ => {
            admins[0] = *input.creator_fp;
            1
        }
    };
    let state = State {
        id: *input.id,
        key: *input.key,
        epoch: input.epoch,
        name: input.name,
        roster: roster_blob,
        creator_fp: *input.creator_fp,
        signer_fp,
        admins,
        admin_count,
        signature: [0u8; SIGNATURE_LEN],
        signature_v3: None,
        member_routing: None,
        crew_mode: input.crew_mode,
    };
    let mut content = [0u8; 512];
    let n = if state.uses_v2_signing() {
        state_content_v2(&state, &mut content)?
    } else {
        state_content_base(
            STATE_DOMAIN_V1,
            input.id,
            input.epoch,
            input.key,
            roster_blob,
            input.name,
            &mut content,
        )?
    };
    let signature = input.signer.sign(&content[..n]);
    let n3 = state_content_v3(&state, &mut content)?;
    let signature_v3 = input.signer.sign(&content[..n3]);

    // Encode the TLV in upstream's order.
    let mut at = 0usize;
    macro_rules! put {
        ($tag:expr, $value:expr) => {
            at = put16(out, at, $tag, $value).map_err(|_| Error::BufferTooSmall)?
        };
    }
    put!(STATE_GROUP_ID, input.id);
    put!(STATE_NAME, input.name);
    put!(STATE_KEY, input.key);
    put!(STATE_EPOCH, &input.epoch.to_be_bytes());
    put!(STATE_ROSTER, roster_blob);
    put!(STATE_CREATOR_FP, input.creator_fp);
    put!(STATE_SIGNATURE, &signature);
    if state.uses_v2_signing() {
        let mut admins_blob = [0u8; 1 + MAX_ADMINS * FINGERPRINT_LEN];
        admins_blob[0] = admin_count as u8;
        for i in 0..admin_count {
            admins_blob[1 + i * FINGERPRINT_LEN..1 + (i + 1) * FINGERPRINT_LEN]
                .copy_from_slice(&admins[i]);
        }
        put!(
            STATE_ADMIN_FPS,
            &admins_blob[..1 + admin_count * FINGERPRINT_LEN]
        );
        put!(STATE_SIGNER_FP, &signer_fp);
        put!(STATE_CREW_MODE, &[if input.crew_mode { 1 } else { 0 }]);
    }
    put!(STATE_SIGNATURE_V3, &signature_v3);
    Ok(at)
}

/// Build an unsigned `0x25` frame around an envelope payload.
pub fn build_frame(
    sender: &[u8; 8],
    ttl: u8,
    timestamp: u64,
    payload: &[u8],
    out: &mut [u8],
) -> Result<usize, frame::Error> {
    let wire = frame::Frame {
        version: 1,
        kind: TYPE_GROUP_MESSAGE,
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
    frame::encode(&wire, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keypair() -> ed25519::KeyPair {
        ed25519::KeyPair::from_seed(&[7u8; 32])
    }

    fn seal_one(input: &SealInput<'_>, payload: &mut [u8]) -> usize {
        seal(input, payload).unwrap()
    }

    #[test]
    fn envelope_round_trips_byte_identically() {
        let key = [9u8; GROUP_KEY_LEN];
        let id = [3u8; GROUP_ID_LEN];
        let mut payload = [0u8; 1280];
        let signer = keypair();
        let n = seal_one(
            &SealInput {
                key: &key,
                group_id: &id,
                epoch: 4,
                message_id: b"msgid-1",
                nickname: b"c1",
                content: b"hello group",
                timestamp_ms: 1_766_000_000_000,
                signer: &signer,
                nonce: &[5u8; NONCE_LEN],
            },
            &mut payload,
        );
        let mut scratch = [0u8; 1280];
        let plain = open(&key, &payload[..n], &mut scratch).unwrap();
        assert_eq!(plain.content, b"hello group");
        assert_eq!(plain.nickname, b"c1");
        assert_eq!(plain.message_id, b"msgid-1");
        assert_eq!(plain.timestamp_ms, 1_766_000_000_000);
        assert_eq!(plain.sender_key, keypair().public_key().as_bytes());
    }

    #[test]
    fn wrong_key_is_rejected() {
        let key = [9u8; GROUP_KEY_LEN];
        let id = [3u8; GROUP_ID_LEN];
        let mut payload = [0u8; 1280];
        let signer = keypair();
        let n = seal_one(
            &SealInput {
                key: &key,
                group_id: &id,
                epoch: 0,
                message_id: b"m",
                nickname: b"c1",
                content: b"x",
                timestamp_ms: 1,
                signer: &signer,
                nonce: &[0u8; NONCE_LEN],
            },
            &mut payload,
        );
        let mut scratch = [0u8; 1280];
        assert!(matches!(
            open(&[8u8; GROUP_KEY_LEN], &payload[..n], &mut scratch),
            Err(Error::DecryptFailed)
        ));
    }

    #[test]
    fn a_tampered_ciphertext_is_rejected() {
        let key = [9u8; GROUP_KEY_LEN];
        let id = [3u8; GROUP_ID_LEN];
        let mut payload = [0u8; 1280];
        let signer = keypair();
        let n = seal_one(
            &SealInput {
                key: &key,
                group_id: &id,
                epoch: 0,
                message_id: b"m",
                nickname: b"c1",
                content: b"body",
                timestamp_ms: 1,
                signer: &signer,
                nonce: &[1u8; NONCE_LEN],
            },
            &mut payload,
        );
        let mut tampered = payload;
        let last = n - 1;
        tampered[last] ^= 0x01;
        let mut scratch = [0u8; 1280];
        assert!(matches!(
            open(&key, &tampered[..n], &mut scratch),
            Err(Error::DecryptFailed)
        ));
    }

    #[test]
    fn a_length_past_the_buffer_is_rejected_not_read() {
        let mut payload = [0u8; 8];
        payload[0] = TAG_GROUP_ID;
        payload[1] = 0xff;
        payload[2] = 0xff;
        assert!(matches!(decode_envelope(&payload), Err(Error::Truncated)));
    }

    #[test]
    fn a_frame_carries_the_envelope_unsigned() {
        let sender = [1u8; 8];
        let mut out = [0u8; 128];
        let n = build_frame(&sender, 7, 42, b"payload-bytes", &mut out).unwrap();
        let decoded = frame::decode(&out[..n]).unwrap();
        assert_eq!(decoded.kind, TYPE_GROUP_MESSAGE);
        assert_eq!(decoded.payload, b"payload-bytes");
        assert_eq!(
            decoded.flags & bitchat_proto::frame::Flags::HAS_SIGNATURE,
            0
        );
    }

    // --- creator-signed group state (issues #17/#18) ---

    use bitchat_proto::peer_id;

    fn state_input<'a>(
        id: &'a [u8; GROUP_ID_LEN],
        name: &'a [u8],
        key: &'a [u8; GROUP_KEY_LEN],
        epoch: u32,
        creator: &'a ed25519::KeyPair,
        creator_fp: &'a [u8; FINGERPRINT_LEN],
        members: &'a [RosterEntry<'a>],
    ) -> StateInput<'a> {
        StateInput {
            id,
            name,
            key,
            epoch,
            members,
            creator_fp,
            signer: creator,
            signer_fp: None,
            admins: None,
            crew_mode: false,
        }
    }

    fn creator_keypair() -> ed25519::KeyPair {
        ed25519::KeyPair::from_seed(&[3u8; 32])
    }

    fn creator_fp() -> [u8; FINGERPRINT_LEN] {
        // Any fixed 32 bytes; the roster pins the matching signing key.
        peer_id::fingerprint(&[0xC1; 32])
    }

    fn roster_entries(creator: &ed25519::KeyPair) -> [RosterEntry<'static>; 1] {
        [RosterEntry {
            fingerprint: creator_fp(),
            signing_key: creator.public_key().as_bytes(),
            nickname: b"creator",
        }]
    }

    #[test]
    fn a_signed_state_decodes_and_verifies() {
        let creator = creator_keypair();
        let fp = creator_fp();
        let id = [0x7A; GROUP_ID_LEN];
        let key = [0x42; GROUP_KEY_LEN];
        let members = roster_entries(&creator);
        let mut buf = [0u8; 1024];
        let n = seal_state(
            &state_input(&id, b"yolo", &key, 1, &creator, &fp, &members),
            &mut buf,
        )
        .unwrap();
        let state = decode_state(&buf[..n]).expect("decodes");
        assert!(!state.uses_v2_signing(), "creator-only state is v1-signed");
        assert_eq!(state.signer_fp, fp);
        assert_eq!(state.name, b"yolo");
        verify_state(&state, None, None).expect("verifies");
    }

    #[test]
    fn a_v2_state_signed_by_a_co_admin_verifies_and_a_wrong_pin_fails() {
        let creator = creator_keypair();
        let admin = ed25519::KeyPair::from_seed(&[4u8; 32]);
        let admin_fp = peer_id::fingerprint(&[0xA0; 32]);
        let fp = creator_fp();
        let id = [0x7A; GROUP_ID_LEN];
        let key = [0x42; GROUP_KEY_LEN];
        let members = [
            RosterEntry {
                fingerprint: fp,
                signing_key: creator.public_key().as_bytes(),
                nickname: b"creator",
            },
            RosterEntry {
                fingerprint: admin_fp,
                signing_key: admin.public_key().as_bytes(),
                nickname: b"admin",
            },
        ];
        let admins = [fp, admin_fp];
        let mut input = state_input(&id, b"yolo", &key, 5, &admin, &fp, &members);
        input.signer = &admin;
        input.signer_fp = Some(admin_fp);
        input.admins = Some(&admins);
        let mut buf = [0u8; 1024];
        let n = seal_state(&input, &mut buf).unwrap();
        let state = decode_state(&buf[..n]).expect("decodes");
        assert!(state.uses_v2_signing(), "co-admin state is v2-signed");
        // New-invite rule: signer must be creator or in the state's admin list.
        verify_state(&state, None, None).expect("verifies as a new invite");
        // Existing-group rule: the stored admin set must contain the signer, and the pinned key
        // must match the roster's key for that signer.
        let pinned = admin.public_key().as_bytes();
        verify_state(&state, Some((&fp, &admins[..])), Some(&pinned)).expect("pinned verifies");
        let wrong_pin = creator.public_key().as_bytes();
        assert!(matches!(
            verify_state(&state, Some((&fp, &admins[..])), Some(&wrong_pin)),
            Err(Error::BadSignature)
        ));
        // The stored admin set (creator only) does not contain the co-admin signer.
        let stranger = [0x99; FINGERPRINT_LEN];
        assert!(matches!(
            verify_state(&state, Some((&fp, &admins[..1])), None),
            Err(Error::Unauthorized)
        ));
        let _ = stranger;
    }

    #[test]
    fn a_forged_signature_fails_verification() {
        let creator = creator_keypair();
        let fp = creator_fp();
        let id = [0x7A; GROUP_ID_LEN];
        let key = [0x42; GROUP_KEY_LEN];
        let members = roster_entries(&creator);
        let mut buf = [0u8; 1024];
        let n = seal_state(
            &state_input(&id, b"yolo", &key, 1, &creator, &fp, &members),
            &mut buf,
        )
        .unwrap();
        // Flip a byte inside the legacy signature TLV (tag 0x07 value): find it by parsing.
        let mut state = decode_state(&buf[..n]).unwrap();
        state.signature[0] ^= 0x01;
        assert!(matches!(
            verify_state(&state, None, None),
            Err(Error::BadSignature)
        ));
        // A signer that is not in the roster at all is refused for the same reason.
        let mut state = decode_state(&buf[..n]).unwrap();
        state.signer_fp = [0x77; FINGERPRINT_LEN];
        assert!(matches!(
            verify_state(&state, None, None),
            Err(Error::BadSignature)
        ));
    }

    #[test]
    fn a_malformed_roster_or_name_is_rejected_at_decode() {
        let creator = creator_keypair();
        let fp = creator_fp();
        let id = [0x7A; GROUP_ID_LEN];
        let key = [0x42; GROUP_KEY_LEN];
        let members = roster_entries(&creator);
        let mut buf = [0u8; 1024];
        let n = seal_state(
            &state_input(&id, b"yolo", &key, 1, &creator, &fp, &members),
            &mut buf,
        )
        .unwrap();
        // Truncate inside the roster blob: decode must fail, not read past the buffer.
        assert!(decode_state(&buf[..n - 10]).is_none());
        // A name over the upstream byte limit is refused.
        let long_name = [b'a'; MAX_STATE_NAME_BYTES + 1];
        let mut big = [0u8; 1200];
        let big_n = seal_state(
            &state_input(&id, &long_name, &key, 1, &creator, &fp, &members),
            &mut big,
        )
        .unwrap();
        assert!(decode_state(&big[..big_n]).is_none());
        // A truncated roster blob does not frame.
        assert!(roster_count(&[2, 0, 0]).is_none());
        let state = decode_state(&buf[..n]).unwrap();
        assert_eq!(roster_count(state.roster), Some(1));
    }
}
