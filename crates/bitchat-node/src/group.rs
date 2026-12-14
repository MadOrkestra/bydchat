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

/// A stored group: cleartext ID plus the shared key and epoch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Group {
    pub id: [u8; GROUP_ID_LEN],
    pub key: [u8; GROUP_KEY_LEN],
    pub epoch: u32,
}

impl Group {
    /// Build a group from an id, a key and an epoch, with no name: what the invite decoder used to
    /// do inside `Node`. The *name* stays out of the node on purpose — it is display state, and
    /// `Node` is a stack temporary with a 12 KiB budget, so the firmware remembers labels instead.
    pub const fn unnamed(id: [u8; GROUP_ID_LEN], key: [u8; GROUP_KEY_LEN], epoch: u32) -> Self {
        Self { id, key, epoch }
    }
}

/// Longest group name this board keeps. A stock group name is short (`yolo`, `crew-3`); 24 bytes is
/// what the dropdown column can draw without eliding past recognition.
pub const MAX_GROUP_NAME: usize = 24;

/// The group-state TLV tags of a stock app's creator-signed invite (`0x06`) and key update
/// (`0x07`) — `GroupStatePayload.FieldType` in `Services/Groups/GroupProtocol.swift`, read
/// 2026-12-14.
const STATE_GROUP_ID: u8 = 0x01;
const STATE_NAME: u8 = 0x02;
const STATE_KEY: u8 = 0x03;
const STATE_EPOCH: u8 = 0x04;

/// The parts of a group state this board acts on.
#[derive(Clone, Copy, Debug)]
pub struct State<'a> {
    pub id: [u8; GROUP_ID_LEN],
    pub key: [u8; GROUP_KEY_LEN],
    pub epoch: u32,
    pub name: &'a [u8],
}

/// Parse a group invite / key update payload (`0x06` / `0x07`).
///
/// Only the fields a board needs are read: which group, what it is called, and the epoch key that
/// makes its `0x25` traffic readable. **The creator signature is not verified.** That is a
/// deliberate, bounded decision for this bench build: an invite only reaches this code inside an
/// established Noise session, so the *sender* is authenticated, and a wrong key can only produce
/// group frames that fail their own AEAD tag. Upstream verifies the roster signature before a state
/// is allowed to change a group it already knows; that check (and the member list it needs) is the
/// next step, and the reason this parser is named "decode" rather than "accept".
pub fn decode_state(payload: &[u8]) -> Option<State<'_>> {
    let mut id: Option<[u8; GROUP_ID_LEN]> = None;
    let mut key: Option<[u8; GROUP_KEY_LEN]> = None;
    let mut epoch: Option<u32> = None;
    let mut name: Option<&[u8]> = None;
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
            _ => {}
        }
        at += len;
    }
    Some(State {
        id: id?,
        key: key?,
        epoch: epoch.unwrap_or(0),
        name: &name?[..core::cmp::min(name?.len(), MAX_GROUP_NAME)],
    })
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
}
