//! The `boardPost` frame payload (`MessageType.boardPost`, 0x23): a signed geohash
//! bulletin-board post or its tombstone.
//!
//! Wire layout, from upstream `bitchat/Protocols/BoardPackets.swift` at pinned commit
//! `669d5ea1` (read 2026-12-13): the header comment at lines 13-27, `BoardWireConstants` at
//! lines 29-41, the tag enums at lines 43-60, `BoardWire.encode()` at lines 152-176 and
//! `BoardWire.decode(from:)` at lines 178-275. Every TLV is `tag(1) length(2, big-endian) value`,
//! as the file itself notes at line 15 ("matching REQUEST_SYNC"):
//!
//! ```text
//! 0x01 len(2) kind              1 byte: 0x01 post, 0x02 tombstone
//! 0x02 len(2) postID            exactly 16 bytes
//! 0x03 len(2) geohash          UTF-8, empty = mesh-local board, ≤ 12 chars (always written)
//! 0x04 len(2) content          UTF-8, 1..=512 bytes        [post]
//! 0x05 len(2) authorSigningKey exactly 32 bytes
//! 0x06 len(2) authorNickname  UTF-8, ≤ 64 bytes          [post]
//! 0x07 len(2) createdAt        u64 big-endian, ms           [post]
//! 0x08 len(2) expiresAt       u64 big-endian, ms, > createdAt, ≤ createdAt + 7 days [post]
//! 0x09 len(2) flags            1 byte, bit0 = urgent       [post]
//! 0x0A len(2) signature        exactly 64 bytes
//! 0x0B len(2) deletedAt        u64 big-endian, ms           [tombstone]
//! ```
//!
//! What the decoder accepts is pinned by `decode(from:)` (lines 178-275): the three fields every
//! board payload needs are `postID`, `authorSigningKey` and `signature` (line 240); a post
//! additionally requires `kind == 0x01`, a geohash, content of 1..=512 bytes, a nickname of at
//! most 64 bytes, `createdAt`, `expiresAt` with `expiresAt > createdAt` and
//! `expiresAt - createdAt <= 7 days`, and `flags` (lines 243-263); a tombstone requires only
//! `deletedAt` (lines 264-271). Each typed tag has an exact width — a `kind` that is not one
//! byte, a `postID` that is not 16, a `createdAt` that is not 8 (Swift's `readBigEndian` needs
//! exactly the integer's width) — and any mismatch fails the whole payload. The geohash must be
//! empty or consist of the base32 alphabet `0123456789bcdefghjkmnpqrstuvwxyz`
//! (`isValidGeohashField`, lines 298-300), and the three text fields must be valid UTF-8, because
//! upstream builds `String`s from them and drops the field otherwise.
//!
//! Unknown TLVs are skipped for forward compatibility (line 234), a trailing partial header ends
//! the iteration cleanly (`allowTrailingHeaderRemainder: true`, line 182), and **duplicates are
//! not rejected** — the later value overwrites the earlier one, as in the other 2-byte codecs.
//! Signature verification is *not* part of the decode: upstream returns the packet and lets the
//! caller call `verifySignature()` (line 277). The preimage is reproduced in
//! [`Board::signing_bytes`] below, from `BoardPostPacket.signingBytes` (lines 81-115) and
//! `BoardTombstonePacket.signingBytes` (lines 130-140) with the helpers in `BoardWireEncoding`
//! (lines 303-317); the Ed25519 check itself is [`crate::ed25519`].

use crate::tlv::{Reader16, write16};

/// `MessageType.boardPost` — the frame type this payload travels in.
pub const TYPE_BOARD_POST: u8 = 0x23;

pub const TAG_KIND: u8 = 0x01;
pub const TAG_POST_ID: u8 = 0x02;
pub const TAG_GEOHASH: u8 = 0x03;
pub const TAG_CONTENT: u8 = 0x04;
pub const TAG_AUTHOR_SIGNING_KEY: u8 = 0x05;
pub const TAG_AUTHOR_NICKNAME: u8 = 0x06;
pub const TAG_CREATED_AT: u8 = 0x07;
pub const TAG_EXPIRES_AT: u8 = 0x08;
pub const TAG_FLAGS: u8 = 0x09;
pub const TAG_SIGNATURE: u8 = 0x0A;
pub const TAG_DELETED_AT: u8 = 0x0B;

/// `BoardWireKind.post`.
pub const KIND_POST: u8 = 0x01;
/// `BoardWireKind.tombstone`.
pub const KIND_TOMBSTONE: u8 = 0x02;

/// `BoardWireConstants.postIDLength`.
pub const POST_ID_LEN: usize = 16;
/// `BoardWireConstants.signingKeyLength`.
pub const SIGNING_KEY_LEN: usize = 32;
/// `BoardWireConstants.signatureLength`.
pub const SIGNATURE_LEN: usize = 64;
/// `BoardWireConstants.contentMaxBytes`.
pub const MAX_CONTENT: usize = 512;
/// `BoardWireConstants.nicknameMaxBytes`.
pub const MAX_NICKNAME: usize = 64;
/// `BoardWireConstants.geohashMaxLength`.
pub const MAX_GEOHASH: usize = 12;
/// `BoardWireConstants.maxLifetimeMs`: a post may live at most seven days.
pub const MAX_LIFETIME_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// `BoardPostPacket.urgentFlag` — bit 0 of `0x09`.
pub const FLAG_URGENT: u8 = 0x01;

/// Signing context for a post, `BoardWireConstants.postSigningContext`.
pub const POST_SIGNING_CONTEXT: &str = "bitchat-board-v1";
/// Signing context for a tombstone, `BoardWireConstants.tombstoneSigningContext`.
pub const TOMBSTONE_SIGNING_CONTEXT: &str = "bitchat-board-del-v1";

/// The base32 geohash alphabet, `BoardWireConstants.geohashAlphabet`.
const GEOHASH_ALPHABET: &[u8] = b"0123456789bcdefghjkmnpqrstuvwxyz";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A TLV's length runs past the buffer.
    Truncated,
    /// A required field is absent, or is not the width upstream reads it at — for the optional
    /// fields that means "ignored", exactly as upstream does.
    MissingField(u8),
    /// A field is present but wrong: bad kind value, bad UTF-8, bad geohash character, wrong
    /// fixed width, `expiresAt <= createdAt`, a lifetime over [`MAX_LIFETIME_MS`].
    Malformed(u8),
    /// The `0x01` kind byte names neither a post nor a tombstone.
    UnknownKind(u8),
    /// A value exceeds this codec's cap (content, nickname, geohash) or the 2-byte length.
    TooLong(u8),
    /// The caller's output buffer is too small.
    BufferTooSmall,
}

impl From<crate::tlv::Error> for Error {
    fn from(e: crate::tlv::Error) -> Self {
        match e {
            crate::tlv::Error::Truncated => Error::Truncated,
            crate::tlv::Error::BufferTooSmall => Error::BufferTooSmall,
            crate::tlv::Error::BadLength(tag) => Error::TooLong(tag),
        }
    }
}

/// A board post, `BoardPostPacket`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Post<'a> {
    pub post_id: &'a [u8],
    /// Empty scopes the post to the mesh-local board.
    pub geohash: &'a str,
    pub content: &'a str,
    pub author_signing_key: &'a [u8],
    pub author_nickname: &'a str,
    /// Milliseconds since the epoch.
    pub created_at: u64,
    /// Milliseconds since the epoch, strictly after `created_at`.
    pub expires_at: u64,
    pub flags: u8,
    pub signature: &'a [u8],
}

/// A deletion marker, `BoardTombstonePacket`. Kept until the post's original expiry so the
/// delete outruns the post.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tombstone<'a> {
    pub post_id: &'a [u8],
    pub author_signing_key: &'a [u8],
    /// Milliseconds since the epoch.
    pub deleted_at: u64,
    pub signature: &'a [u8],
}

/// A decoded board payload: either a live post or a tombstone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Board<'a> {
    Post(Post<'a>),
    Tombstone(Tombstone<'a>),
}

impl<'a> Board<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let mut reader = Reader16::new(payload);
        let mut kind: Option<u8> = None;
        let mut post_id: Option<&[u8]> = None;
        let mut geohash: Option<&str> = None;
        let mut content: Option<&str> = None;
        let mut author_signing_key: Option<&[u8]> = None;
        let mut author_nickname: Option<&str> = None;
        let mut created_at: Option<u64> = None;
        let mut expires_at: Option<u64> = None;
        let mut flags: Option<u8> = None;
        let mut signature: Option<&[u8]> = None;
        let mut deleted_at: Option<u64> = None;

        // Upstream passes `allowTrailingHeaderRemainder: true` here (line 182).
        while let Some((tag, value)) = reader.next(true)? {
            match tag {
                TAG_KIND => {
                    if value.len() != 1 {
                        return Err(Error::Malformed(tag));
                    }
                    kind = Some(value[0]);
                }
                TAG_POST_ID => {
                    if value.len() != POST_ID_LEN {
                        return Err(Error::Malformed(tag));
                    }
                    post_id = Some(value);
                }
                TAG_GEOHASH => {
                    if value.len() > MAX_GEOHASH {
                        return Err(Error::TooLong(tag));
                    }
                    let text = core::str::from_utf8(value).map_err(|_| Error::Malformed(tag))?;
                    if !text.is_empty() && !text.bytes().all(|b| GEOHASH_ALPHABET.contains(&b)) {
                        return Err(Error::Malformed(tag));
                    }
                    geohash = Some(text);
                }
                TAG_CONTENT => {
                    if value.len() > MAX_CONTENT {
                        return Err(Error::TooLong(tag));
                    }
                    content = Some(core::str::from_utf8(value).map_err(|_| Error::Malformed(tag))?);
                }
                TAG_AUTHOR_SIGNING_KEY => {
                    if value.len() != SIGNING_KEY_LEN {
                        return Err(Error::Malformed(tag));
                    }
                    author_signing_key = Some(value);
                }
                TAG_AUTHOR_NICKNAME => {
                    if value.len() > MAX_NICKNAME {
                        return Err(Error::TooLong(tag));
                    }
                    author_nickname =
                        Some(core::str::from_utf8(value).map_err(|_| Error::Malformed(tag))?);
                }
                TAG_CREATED_AT => {
                    if value.len() != 8 {
                        return Err(Error::Malformed(tag));
                    }
                    let mut bytes = [0u8; 8];
                    bytes.copy_from_slice(value);
                    created_at = Some(u64::from_be_bytes(bytes));
                }
                TAG_EXPIRES_AT => {
                    if value.len() != 8 {
                        return Err(Error::Malformed(tag));
                    }
                    let mut bytes = [0u8; 8];
                    bytes.copy_from_slice(value);
                    expires_at = Some(u64::from_be_bytes(bytes));
                }
                TAG_FLAGS => {
                    if value.len() != 1 {
                        return Err(Error::Malformed(tag));
                    }
                    flags = Some(value[0]);
                }
                TAG_SIGNATURE => {
                    if value.len() != SIGNATURE_LEN {
                        return Err(Error::Malformed(tag));
                    }
                    signature = Some(value);
                }
                TAG_DELETED_AT => {
                    if value.len() != 8 {
                        return Err(Error::Malformed(tag));
                    }
                    let mut bytes = [0u8; 8];
                    bytes.copy_from_slice(value);
                    deleted_at = Some(u64::from_be_bytes(bytes));
                }
                // Unknown TLV: skipped for forward compatibility (upstream line 234).
                _ => {}
            }
        }

        let post_id = post_id.ok_or(Error::MissingField(TAG_POST_ID))?;
        let author_signing_key =
            author_signing_key.ok_or(Error::MissingField(TAG_AUTHOR_SIGNING_KEY))?;
        let signature = signature.ok_or(Error::MissingField(TAG_SIGNATURE))?;

        match kind {
            Some(KIND_POST) => {
                let geohash = geohash.ok_or(Error::MissingField(TAG_GEOHASH))?;
                let content = content.ok_or(Error::MissingField(TAG_CONTENT))?;
                if content.is_empty() {
                    // Upstream requires `contentBytes >= 1` (line 246).
                    return Err(Error::Malformed(TAG_CONTENT));
                }
                let author_nickname =
                    author_nickname.ok_or(Error::MissingField(TAG_AUTHOR_NICKNAME))?;
                let created_at = created_at.ok_or(Error::MissingField(TAG_CREATED_AT))?;
                let expires_at = expires_at.ok_or(Error::MissingField(TAG_EXPIRES_AT))?;
                let flags = flags.ok_or(Error::MissingField(TAG_FLAGS))?;
                if expires_at <= created_at {
                    return Err(Error::Malformed(TAG_EXPIRES_AT));
                }
                if expires_at - created_at > MAX_LIFETIME_MS {
                    return Err(Error::Malformed(TAG_EXPIRES_AT));
                }
                Ok(Board::Post(Post {
                    post_id,
                    geohash,
                    content,
                    author_signing_key,
                    author_nickname,
                    created_at,
                    expires_at,
                    flags,
                    signature,
                }))
            }
            Some(KIND_TOMBSTONE) => {
                let deleted_at = deleted_at.ok_or(Error::MissingField(TAG_DELETED_AT))?;
                Ok(Board::Tombstone(Tombstone {
                    post_id,
                    author_signing_key,
                    deleted_at,
                    signature,
                }))
            }
            // Upstream's `case nil: return nil` (line 272) covers both an absent kind and one
            // that maps to no `BoardWireKind`.
            Some(other) => Err(Error::UnknownKind(other)),
            None => Err(Error::MissingField(TAG_KIND)),
        }
    }

    /// Serialise in upstream's order, post fields first then the tombstone's. The invariants
    /// decode enforces are enforced here too, so this port cannot emit a board payload that
    /// upstream would refuse.
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, Error> {
        match self {
            Board::Post(post) => {
                if post.post_id.len() != POST_ID_LEN {
                    return Err(Error::Malformed(TAG_POST_ID));
                }
                if post.geohash.len() > MAX_GEOHASH
                    || (!post.geohash.is_empty()
                        && !post.geohash.bytes().all(|b| GEOHASH_ALPHABET.contains(&b)))
                {
                    return Err(Error::Malformed(TAG_GEOHASH));
                }
                if post.content.is_empty() || post.content.len() > MAX_CONTENT {
                    return Err(Error::Malformed(TAG_CONTENT));
                }
                if post.author_signing_key.len() != SIGNING_KEY_LEN {
                    return Err(Error::Malformed(TAG_AUTHOR_SIGNING_KEY));
                }
                if post.author_nickname.len() > MAX_NICKNAME {
                    return Err(Error::TooLong(TAG_AUTHOR_NICKNAME));
                }
                if post.signature.len() != SIGNATURE_LEN {
                    return Err(Error::Malformed(TAG_SIGNATURE));
                }
                if post.expires_at <= post.created_at
                    || post.expires_at - post.created_at > MAX_LIFETIME_MS
                {
                    return Err(Error::Malformed(TAG_EXPIRES_AT));
                }

                let mut offset = 0;
                offset = write16(out, offset, TAG_KIND, &[KIND_POST])?;
                offset = write16(out, offset, TAG_POST_ID, post.post_id)?;
                // Always written, even when empty: an empty geohash is the mesh-local board.
                offset = write16(out, offset, TAG_GEOHASH, post.geohash.as_bytes())?;
                offset = write16(out, offset, TAG_CONTENT, post.content.as_bytes())?;
                offset = write16(out, offset, TAG_AUTHOR_SIGNING_KEY, post.author_signing_key)?;
                offset = write16(
                    out,
                    offset,
                    TAG_AUTHOR_NICKNAME,
                    post.author_nickname.as_bytes(),
                )?;
                offset = write16(out, offset, TAG_CREATED_AT, &post.created_at.to_be_bytes())?;
                offset = write16(out, offset, TAG_EXPIRES_AT, &post.expires_at.to_be_bytes())?;
                offset = write16(out, offset, TAG_FLAGS, &[post.flags])?;
                offset = write16(out, offset, TAG_SIGNATURE, post.signature)?;
                Ok(offset)
            }
            Board::Tombstone(tombstone) => {
                if tombstone.post_id.len() != POST_ID_LEN {
                    return Err(Error::Malformed(TAG_POST_ID));
                }
                if tombstone.author_signing_key.len() != SIGNING_KEY_LEN {
                    return Err(Error::Malformed(TAG_AUTHOR_SIGNING_KEY));
                }
                if tombstone.signature.len() != SIGNATURE_LEN {
                    return Err(Error::Malformed(TAG_SIGNATURE));
                }

                let mut offset = 0;
                offset = write16(out, offset, TAG_KIND, &[KIND_TOMBSTONE])?;
                offset = write16(out, offset, TAG_POST_ID, tombstone.post_id)?;
                offset = write16(
                    out,
                    offset,
                    TAG_AUTHOR_SIGNING_KEY,
                    tombstone.author_signing_key,
                )?;
                offset = write16(
                    out,
                    offset,
                    TAG_DELETED_AT,
                    &tombstone.deleted_at.to_be_bytes(),
                )?;
                offset = write16(out, offset, TAG_SIGNATURE, tombstone.signature)?;
                Ok(offset)
            }
        }
    }

    /// The bytes an Ed25519 signature over this payload must cover — upstream's
    /// `BoardWire.encode`-side `signingBytes`. Context string, then `postID`, the variable-length
    /// fields as `u16 big-endian length + bytes`, the fixed-width key, the two timestamps and the
    /// flags byte, in that order (`BoardWireEncoding`, lines 303-317).
    pub fn signing_bytes(&self, out: &mut [u8]) -> Result<usize, Error> {
        match self {
            Board::Post(post) => {
                let mut offset = 0;
                offset = append_context(POST_SIGNING_CONTEXT, out, offset)?;
                offset = append_raw(post.post_id, out, offset)?;
                offset = append_len_prefixed(TAG_GEOHASH, post.geohash.as_bytes(), out, offset)?;
                offset = append_len_prefixed(TAG_CONTENT, post.content.as_bytes(), out, offset)?;
                offset = append_raw(post.author_signing_key, out, offset)?;
                offset = append_len_prefixed(
                    TAG_AUTHOR_NICKNAME,
                    post.author_nickname.as_bytes(),
                    out,
                    offset,
                )?;
                offset = append_raw(&post.created_at.to_be_bytes(), out, offset)?;
                offset = append_raw(&post.expires_at.to_be_bytes(), out, offset)?;
                offset = append_raw(&[post.flags], out, offset)?;
                Ok(offset)
            }
            Board::Tombstone(tombstone) => {
                let mut offset = 0;
                offset = append_context(TOMBSTONE_SIGNING_CONTEXT, out, offset)?;
                offset = append_raw(tombstone.post_id, out, offset)?;
                offset = append_raw(&tombstone.deleted_at.to_be_bytes(), out, offset)?;
                Ok(offset)
            }
        }
    }
}

fn append_raw(value: &[u8], out: &mut [u8], offset: usize) -> Result<usize, Error> {
    let end = offset
        .checked_add(value.len())
        .ok_or(Error::BufferTooSmall)?;
    if end > out.len() {
        return Err(Error::BufferTooSmall);
    }
    out[offset..end].copy_from_slice(value);
    Ok(end)
}

/// `BoardWireEncoding.appendContext`: one length byte (capped at 255) then the context bytes.
fn append_context(context: &str, out: &mut [u8], offset: usize) -> Result<usize, Error> {
    let bytes = context.as_bytes();
    let len = bytes.len().min(u8::MAX as usize);
    let offset = append_raw(&[len as u8], out, offset)?;
    append_raw(&bytes[..len], out, offset)
}

/// `BoardWireEncoding.appendLengthPrefixed`: `u16` big-endian length then the bytes.
fn append_len_prefixed(
    tag: u8,
    value: &[u8],
    out: &mut [u8],
    offset: usize,
) -> Result<usize, Error> {
    if value.len() > u16::MAX as usize {
        return Err(Error::TooLong(tag));
    }
    let offset = append_raw(&(value.len() as u16).to_be_bytes(), out, offset)?;
    append_raw(value, out, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    const POST_ID: [u8; POST_ID_LEN] = [
        0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E,
        0x1F,
    ];
    const KEY: [u8; SIGNING_KEY_LEN] = [0x21; SIGNING_KEY_LEN];
    const SIG: [u8; SIGNATURE_LEN] = [0x77; SIGNATURE_LEN];

    fn sample_post() -> Board<'static> {
        Board::Post(Post {
            post_id: &POST_ID,
            geohash: "9q8yy",
            content: "water point at the north gate",
            author_signing_key: &KEY,
            author_nickname: "ranger",
            created_at: 1_700_000_000_000,
            expires_at: 1_700_000_000_000 + 24 * 60 * 60 * 1000,
            flags: FLAG_URGENT,
            signature: &SIG,
        })
    }

    fn sample_tombstone() -> Board<'static> {
        Board::Tombstone(Tombstone {
            post_id: &POST_ID,
            author_signing_key: &KEY,
            deleted_at: 1_700_000_100_000,
            signature: &SIG,
        })
    }

    #[test]
    fn post_round_trips_byte_identical() {
        let board = sample_post();
        let mut out = [0u8; 256];
        let n = board.encode(&mut out).unwrap();
        // Pinned byte for byte, independently of the encoder above.
        let mut expected: Vec<u8> = Vec::new();
        expected.extend_from_slice(&[TAG_KIND, 0x00, 0x01, KIND_POST]);
        expected.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        expected.extend_from_slice(&POST_ID);
        expected.extend_from_slice(&[TAG_GEOHASH, 0x00, 0x05]);
        expected.extend_from_slice(b"9q8yy");
        expected.extend_from_slice(&[TAG_CONTENT, 0x00, 0x1D]);
        expected.extend_from_slice(b"water point at the north gate");
        expected.extend_from_slice(&[TAG_AUTHOR_SIGNING_KEY, 0x00, 0x20]);
        expected.extend_from_slice(&KEY);
        expected.extend_from_slice(&[TAG_AUTHOR_NICKNAME, 0x00, 0x06]);
        expected.extend_from_slice(b"ranger");
        expected.extend_from_slice(&[TAG_CREATED_AT, 0x00, 0x08]);
        expected.extend_from_slice(&1_700_000_000_000u64.to_be_bytes());
        expected.extend_from_slice(&[TAG_EXPIRES_AT, 0x00, 0x08]);
        expected.extend_from_slice(&(1_700_000_000_000u64 + 86_400_000).to_be_bytes());
        expected.extend_from_slice(&[TAG_FLAGS, 0x00, 0x01, FLAG_URGENT]);
        expected.extend_from_slice(&[TAG_SIGNATURE, 0x00, 0x40]);
        expected.extend_from_slice(&SIG);
        assert_eq!(&out[..n], &expected[..]);

        let parsed = Board::parse(&out[..n]).unwrap();
        assert_eq!(parsed, board);
        let mut again = [0u8; 256];
        let n2 = parsed.encode(&mut again).unwrap();
        assert_eq!(&again[..n2], &out[..n]);
    }

    #[test]
    fn tombstone_round_trips_byte_identical() {
        let board = sample_tombstone();
        let mut out = [0u8; 256];
        let n = board.encode(&mut out).unwrap();
        let mut expected: Vec<u8> = Vec::new();
        expected.extend_from_slice(&[TAG_KIND, 0x00, 0x01, KIND_TOMBSTONE]);
        expected.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        expected.extend_from_slice(&POST_ID);
        expected.extend_from_slice(&[TAG_AUTHOR_SIGNING_KEY, 0x00, 0x20]);
        expected.extend_from_slice(&KEY);
        expected.extend_from_slice(&[TAG_DELETED_AT, 0x00, 0x08]);
        expected.extend_from_slice(&1_700_000_100_000u64.to_be_bytes());
        expected.extend_from_slice(&[TAG_SIGNATURE, 0x00, 0x40]);
        expected.extend_from_slice(&SIG);
        assert_eq!(&out[..n], &expected[..]);
        assert_eq!(Board::parse(&out[..n]).unwrap(), board);
    }

    #[test]
    fn truncation_is_rejected() {
        for board in [sample_post(), sample_tombstone()] {
            let mut out = [0u8; 256];
            let n = board.encode(&mut out).unwrap();
            for cut in 0..n {
                let _ = Board::parse(&out[..cut]);
            }
            // Cutting the last byte of the signature value.
            assert!(Board::parse(&out[..n - 1]).is_err());
        }
    }

    #[test]
    fn length_running_past_the_buffer_is_rejected() {
        // 0x04 claims 512 bytes, only two follow.
        let payload = [TAG_CONTENT, 0x02, 0x00, b'a', b'b'];
        assert_eq!(Board::parse(&payload).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn oversized_content_and_nickname_are_rejected() {
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_KIND, 0x00, 0x01, KIND_POST]);
        payload.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        payload.extend_from_slice(&POST_ID);
        payload.extend_from_slice(&[TAG_GEOHASH, 0x00, 0x00]);
        payload.extend_from_slice(&[TAG_CONTENT, 0x02, 0x01]); // 513
        payload.extend(std::iter::repeat_n(b'x', MAX_CONTENT + 1));
        assert_eq!(
            Board::parse(&payload).unwrap_err(),
            Error::TooLong(TAG_CONTENT)
        );

        // Exactly 512 bytes is accepted (upstream's `maxed` case).
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_KIND, 0x00, 0x01, KIND_POST]);
        payload.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        payload.extend_from_slice(&POST_ID);
        payload.extend_from_slice(&[TAG_GEOHASH, 0x00, 0x00]);
        payload.extend_from_slice(&[TAG_CONTENT, 0x02, 0x00]);
        payload.extend(std::iter::repeat_n(b'x', MAX_CONTENT));
        payload.extend_from_slice(&[TAG_AUTHOR_SIGNING_KEY, 0x00, 0x20]);
        payload.extend_from_slice(&KEY);
        payload.extend_from_slice(&[TAG_AUTHOR_NICKNAME, 0x00, 0x01]);
        payload.extend_from_slice(b"r");
        payload.extend_from_slice(&[TAG_CREATED_AT, 0x00, 0x08]);
        payload.extend_from_slice(&1u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_EXPIRES_AT, 0x00, 0x08]);
        payload.extend_from_slice(&2u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_FLAGS, 0x00, 0x01, 0]);
        payload.extend_from_slice(&[TAG_SIGNATURE, 0x00, 0x40]);
        payload.extend_from_slice(&SIG);
        let Board::Post(post) = Board::parse(&payload).unwrap() else {
            panic!("expected a post");
        };
        assert_eq!(post.content.len(), MAX_CONTENT);
    }

    #[test]
    fn post_invariants_are_enforced() {
        let base = match sample_post() {
            Board::Post(post) => post,
            Board::Tombstone(_) => unreachable!(),
        };
        let mut out = [0u8; 256];
        let mut encode = |post: Post<'_>| Board::Post(post).encode(&mut out);

        // expiresAt before createdAt (upstream's `inverted` case).
        let inverted = Post {
            expires_at: base.created_at - 1,
            ..base
        };
        assert_eq!(
            encode(inverted).unwrap_err(),
            Error::Malformed(TAG_EXPIRES_AT)
        );
        // Eight days of lifetime (upstream's `tooLong` case).
        let too_long = Post {
            expires_at: base.created_at + MAX_LIFETIME_MS + 1,
            ..base
        };
        assert_eq!(
            encode(too_long).unwrap_err(),
            Error::Malformed(TAG_EXPIRES_AT)
        );
        // Exactly seven days is fine.
        let seven_days = Post {
            expires_at: base.created_at + MAX_LIFETIME_MS,
            ..base
        };
        assert!(encode(seven_days).is_ok());
        // An empty geohash is the mesh-local board and is legal.
        let mesh_local = Post {
            geohash: "",
            ..base
        };
        assert!(encode(mesh_local).is_ok());
        // A geohash character outside the base32 alphabet is refused (upstream's `9q8yA` case).
        let bad_geohash = Post {
            geohash: "9q8yA",
            ..base
        };
        assert_eq!(
            encode(bad_geohash).unwrap_err(),
            Error::Malformed(TAG_GEOHASH)
        );
        // An empty content is refused on both paths.
        let empty_content = Post {
            content: "",
            ..base
        };
        assert_eq!(
            encode(empty_content).unwrap_err(),
            Error::Malformed(TAG_CONTENT)
        );
    }

    #[test]
    fn duplicate_tags_are_not_rejected_last_wins_like_upstream() {
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_KIND, 0x00, 0x01, KIND_POST]);
        payload.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        payload.extend_from_slice(&[0x00; POST_ID_LEN]);
        payload.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        payload.extend_from_slice(&POST_ID);
        payload.extend_from_slice(&[TAG_GEOHASH, 0x00, 0x00]);
        payload.extend_from_slice(&[TAG_CONTENT, 0x00, 0x01]);
        payload.extend_from_slice(b"x");
        payload.extend_from_slice(&[TAG_AUTHOR_SIGNING_KEY, 0x00, 0x20]);
        payload.extend_from_slice(&KEY);
        payload.extend_from_slice(&[TAG_AUTHOR_NICKNAME, 0x00, 0x01]);
        payload.extend_from_slice(b"r");
        payload.extend_from_slice(&[TAG_CREATED_AT, 0x00, 0x08]);
        payload.extend_from_slice(&1u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_EXPIRES_AT, 0x00, 0x08]);
        payload.extend_from_slice(&2u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_FLAGS, 0x00, 0x01, 0]);
        payload.extend_from_slice(&[TAG_SIGNATURE, 0x00, 0x40]);
        payload.extend_from_slice(&SIG);
        let Board::Post(post) = Board::parse(&payload).unwrap() else {
            panic!("expected a post");
        };
        assert_eq!(post.post_id, &POST_ID[..]);
    }

    #[test]
    fn unknown_tags_are_skipped_and_a_trailing_byte_is_tolerated() {
        let board = sample_post();
        let mut out = [0u8; 256];
        let n = board.encode(&mut out).unwrap();
        let mut payload: Vec<u8> = out[..n].to_vec();
        // Upstream's own test appends an unknown TLV and a lone trailing byte.
        payload.extend_from_slice(&[0x7F, 0x00, 0x02, 0xDE, 0xAD]);
        payload.push(0x7F);
        assert_eq!(Board::parse(&payload).unwrap(), board);
    }

    #[test]
    fn missing_and_unknown_kinds_are_typed_errors() {
        assert_eq!(
            Board::parse(&[]).unwrap_err(),
            Error::MissingField(TAG_POST_ID)
        );
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_KIND, 0x00, 0x01, 0x03]); // no kind maps to 0x03
        payload.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        payload.extend_from_slice(&POST_ID);
        payload.extend_from_slice(&[TAG_AUTHOR_SIGNING_KEY, 0x00, 0x20]);
        payload.extend_from_slice(&KEY);
        payload.extend_from_slice(&[TAG_SIGNATURE, 0x00, 0x40]);
        payload.extend_from_slice(&SIG);
        assert_eq!(
            Board::parse(&payload).unwrap_err(),
            Error::UnknownKind(0x03)
        );
        // A tombstone without its deletedAt.
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_KIND, 0x00, 0x01, KIND_TOMBSTONE]);
        payload.extend_from_slice(&[TAG_POST_ID, 0x00, 0x10]);
        payload.extend_from_slice(&POST_ID);
        payload.extend_from_slice(&[TAG_AUTHOR_SIGNING_KEY, 0x00, 0x20]);
        payload.extend_from_slice(&KEY);
        payload.extend_from_slice(&[TAG_SIGNATURE, 0x00, 0x40]);
        payload.extend_from_slice(&SIG);
        assert_eq!(
            Board::parse(&payload).unwrap_err(),
            Error::MissingField(TAG_DELETED_AT)
        );
    }

    #[test]
    fn two_byte_length_boundary() {
        // 512 bytes of content is the cap, so the 2-byte width boundary itself is checked
        // through the shared writer: 65535 fits, 65536 does not.
        let big = std::vec![b'x'; u16::MAX as usize];
        let mut out = [0u8; 3 + u16::MAX as usize];
        assert!(crate::tlv::write16(&mut out, 0, TAG_CONTENT, &big).is_ok());
        let too_big = std::vec![b'x'; u16::MAX as usize + 1];
        assert_eq!(
            crate::tlv::write16(&mut out, 0, TAG_CONTENT, &too_big).unwrap_err(),
            crate::tlv::Error::BadLength(TAG_CONTENT)
        );
        // And a length of 0xFFFF that does not fit the buffer is a truncation, not an over-read.
        let header = [TAG_CONTENT, 0xFF, 0xFF, 0x00];
        assert_eq!(Board::parse(&header).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn signing_bytes_match_the_upstream_preimage() {
        // Hand-computed from `BoardPostPacket.signingBytes` (lines 81-115) and
        // `BoardWireEncoding` (lines 303-317), independently of the code above.
        let board = sample_post();
        let mut out = [0u8; 256];
        let n = board.signing_bytes(&mut out).unwrap();
        let mut expected: Vec<u8> = Vec::new();
        expected.extend_from_slice(&[16]); // context length byte
        expected.extend_from_slice(b"bitchat-board-v1");
        expected.extend_from_slice(&POST_ID);
        expected.extend_from_slice(&5u16.to_be_bytes()); // geohash length
        expected.extend_from_slice(b"9q8yy");
        expected.extend_from_slice(&29u16.to_be_bytes()); // content length
        expected.extend_from_slice(b"water point at the north gate");
        expected.extend_from_slice(&KEY);
        expected.extend_from_slice(&6u16.to_be_bytes()); // nickname length
        expected.extend_from_slice(b"ranger");
        expected.extend_from_slice(&1_700_000_000_000u64.to_be_bytes());
        expected.extend_from_slice(&(1_700_000_000_000u64 + 86_400_000).to_be_bytes());
        expected.push(FLAG_URGENT);
        assert_eq!(&out[..n], &expected[..]);

        let board = sample_tombstone();
        let n = board.signing_bytes(&mut out).unwrap();
        let mut expected: Vec<u8> = Vec::new();
        expected.extend_from_slice(&[20]);
        expected.extend_from_slice(b"bitchat-board-del-v1");
        expected.extend_from_slice(&POST_ID);
        expected.extend_from_slice(&1_700_000_100_000u64.to_be_bytes());
        assert_eq!(&out[..n], &expected[..]);
    }

    #[test]
    fn a_signed_post_verifies_with_ed25519() {
        // Structural, not a vector: the signature is produced by this crate's own Ed25519, so
        // this pins the preimage end to end (parse → signing_bytes → verify) rather than the
        // signature value. Upstream publishes no board-post signature vector.
        let pair = crate::ed25519::KeyPair::from_seed(&[0x42; crate::ed25519::SEED_LEN]);
        let public = pair.public_key();
        let mut post = match sample_post() {
            Board::Post(post) => post,
            Board::Tombstone(_) => unreachable!(),
        };
        let public_bytes = public.as_bytes();
        post.author_signing_key = &public_bytes;
        let board = Board::Post(post);
        let mut preimage = [0u8; 256];
        let n = board.signing_bytes(&mut preimage).unwrap();
        let sig = pair.sign(&preimage[..n]);
        let board = match board {
            Board::Post(mut post) => {
                post.signature = &sig;
                Board::Post(post)
            }
            Board::Tombstone(_) => unreachable!(),
        };
        let mut out = [0u8; 256];
        let len = board.encode(&mut out).unwrap();
        let parsed = Board::parse(&out[..len]).unwrap();
        let mut preimage2 = [0u8; 256];
        let n2 = parsed.signing_bytes(&mut preimage2).unwrap();
        assert_eq!(&preimage2[..n2], &preimage[..n]);
        match parsed {
            Board::Post(p) => {
                crate::ed25519::PublicKey::from_bytes(p.author_signing_key)
                    .unwrap()
                    .verify(&preimage2[..n2], p.signature)
                    .unwrap();
            }
            _ => unreachable!(),
        }
        // A tampered content fails verification.
        let tampered = Board::Post(Post {
            content: "water point at the south gate",
            ..post
        });
        let mut preimage3 = [0u8; 256];
        let n3 = tampered.signing_bytes(&mut preimage3).unwrap();
        assert!(
            crate::ed25519::PublicKey::from_bytes(post.author_signing_key)
                .unwrap()
                .verify(&preimage3[..n3], post.signature)
                .is_err()
        );
    }
}
