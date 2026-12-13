//! Tag-length-value sections.
//!
//! Upstream's `TLVCoding.swift` writes `tag(1) length(1) value` (a two-byte length and a
//! four-byte length variant exist for other sections; announce uses one byte). The reader
//! validates every length against the buffer it was given, so a malformed TLV is an error
//! rather than an over-read.

/// Announce payload tags, in the order upstream writes them.
pub const TAG_NICKNAME: u8 = 1;
pub const TAG_NOISE_KEY: u8 = 2;
pub const TAG_SIGNING_KEY: u8 = 3;
pub const TAG_DIRECT_NEIGHBORS: u8 = 4;
pub const TAG_CAPABILITIES: u8 = 5;
pub const TAG_BRIDGE_GEOHASH: u8 = 6;

/// Length of a Curve25519 / Ed25519 public key.
pub const KEY_LEN: usize = 32;
/// Direct-neighbour entries are peer IDs, concatenated without separators.
pub const NEIGHBOR_LEN: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A TLV claims more value bytes than remain.
    Truncated,
    /// The destination slice is too small for what was asked.
    BufferTooSmall,
    /// A tag that this port types (a key, a neighbour list) has the wrong length. Treated
    /// as malformed because a short key cannot be used for anything but confusion.
    BadLength(u8),
}

impl From<Error> for crate::frame::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Truncated => crate::frame::Error::TruncatedPayload,
            Error::BufferTooSmall => crate::frame::Error::BufferTooSmall,
            Error::BadLength(_) => crate::frame::Error::TruncatedPayload,
        }
    }
}

/// Encode a capabilities bitfield the way upstream does: little-endian, with no leading
/// (i.e. high) zero bytes. Zero still occupies one byte, because an empty value would be
/// indistinguishable from a missing tag.
pub fn encode_capabilities(value: u64, out: &mut [u8]) -> usize {
    let mut len = 1;
    while len < 8 && (value >> (8 * len)) != 0 {
        len += 1;
    }
    if out.len() < len {
        return 0;
    }
    for (i, byte) in out.iter_mut().take(len).enumerate() {
        *byte = (value >> (8 * i)) as u8;
    }
    len
}

/// Decode a capabilities value. Bytes beyond the first eight are ignored: the field is a
/// `u64` upstream, so a longer value is malformed but not worth rejecting a peer over.
pub fn decode_capabilities(value: &[u8]) -> u64 {
    let mut caps = 0u64;
    for (i, byte) in value.iter().take(8).enumerate() {
        caps |= (*byte as u64) << (8 * i);
    }
    caps
}

/// Iterate `tag, value` pairs over a payload.
///
/// Unknown tags are yielded like any other: deciding what to ignore is the caller's job,
/// and a relay must be able to copy through what it does not understand.
pub struct Reader<'a> {
    buf: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    pub const fn new(buf: &'a [u8]) -> Self {
        Self { buf, offset: 0 }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<(u8, &'a [u8])>, Error> {
        if self.offset >= self.buf.len() {
            return Ok(None);
        }
        let tag = self.buf[self.offset];
        let len = *self.buf.get(self.offset + 1).ok_or(Error::Truncated)? as usize;
        let start = self.offset + 2;
        let end = start.checked_add(len).ok_or(Error::Truncated)?;
        if end > self.buf.len() {
            return Err(Error::Truncated);
        }
        self.offset = end;
        Ok(Some((tag, &self.buf[start..end])))
    }
}

/// Append one TLV to `out` at `offset`, returning the new offset.
pub fn write(out: &mut [u8], offset: usize, tag: u8, value: &[u8]) -> Result<usize, Error> {
    if value.len() > u8::MAX as usize {
        return Err(Error::BadLength(tag));
    }
    let end = offset
        .checked_add(2 + value.len())
        .ok_or(Error::BufferTooSmall)?;
    if end > out.len() {
        return Err(Error::BufferTooSmall);
    }
    out[offset] = tag;
    out[offset + 1] = value.len() as u8;
    out[offset + 2..end].copy_from_slice(value);
    Ok(end)
}

/// Iterate `tag(1) length(2, big-endian) value` pairs — the width the request-sync, courier
/// and board payloads use (`TLVLengthWidth.twoBytes` in `TLVCoding.swift`, lines 37-47).
///
/// Unknown tags are yielded like any other; skipping them is the caller's decision.
pub struct Reader16<'a> {
    buf: &'a [u8],
    offset: usize,
}

impl<'a> Reader16<'a> {
    pub const fn new(buf: &'a [u8]) -> Self {
        Self { buf, offset: 0 }
    }

    /// Read the next entry. With `allow_trailing_header_remainder` set, fewer than three
    /// trailing bytes end the iteration cleanly instead of failing — upstream's
    /// `TLVReader.next(allowTrailingHeaderRemainder:)` (TLVCoding.swift:131-141), which some
    /// decoders pass and others do not. A value shorter than its length is always
    /// [`Error::Truncated`].
    #[allow(clippy::should_implement_trait)]
    pub fn next(
        &mut self,
        allow_trailing_header_remainder: bool,
    ) -> Result<Option<(u8, &'a [u8])>, Error> {
        let remaining = self.buf.len() - self.offset;
        if remaining == 0 {
            return Ok(None);
        }
        if remaining < 3 {
            // Too short for a full header: a clean stop where upstream allows it, a typed
            // error where it does not — never an index past the buffer.
            return if allow_trailing_header_remainder {
                Ok(None)
            } else {
                Err(Error::Truncated)
            };
        }
        let tag = self.buf[self.offset];
        let len = u16::from_be_bytes([self.buf[self.offset + 1], self.buf[self.offset + 2]]);
        let start = self.offset + 3;
        let end = start.checked_add(len as usize).ok_or(Error::Truncated)?;
        if end > self.buf.len() {
            return Err(Error::Truncated);
        }
        self.offset = end;
        Ok(Some((tag, &self.buf[start..end])))
    }
}

/// Append one `tag(1) length(2, big-endian) value` TLV to `out` at `offset`, returning the new
/// offset. A value longer than 65,535 bytes does not fit the width and is
/// [`Error::BadLength`], never silently truncated.
pub fn write16(out: &mut [u8], offset: usize, tag: u8, value: &[u8]) -> Result<usize, Error> {
    if value.len() > u16::MAX as usize {
        return Err(Error::BadLength(tag));
    }
    let end = offset
        .checked_add(3 + value.len())
        .ok_or(Error::BufferTooSmall)?;
    if end > out.len() {
        return Err(Error::BufferTooSmall);
    }
    out[offset] = tag;
    out[offset + 1..offset + 3].copy_from_slice(&(value.len() as u16).to_be_bytes());
    out[offset + 3..end].copy_from_slice(value);
    Ok(end)
}

/// The announce payload, parsed into its known fields.
///
/// Everything is optional because an announce from a peer we do not understand is still
/// worth reading: the fields we cannot use are ignored, not fatal.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Announce<'a> {
    pub nickname: Option<&'a [u8]>,
    pub noise_key: Option<&'a [u8]>,
    pub signing_key: Option<&'a [u8]>,
    /// Concatenated 8-byte peer IDs.
    pub direct_neighbors: Option<&'a [u8]>,
    pub capabilities: Option<u64>,
    pub bridge_geohash: Option<&'a [u8]>,
}

impl<'a> Announce<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let mut announce = Self::default();
        let mut reader = Reader::new(payload);
        while let Some((tag, value)) = reader.next()? {
            match tag {
                TAG_NICKNAME => announce.nickname = Some(value),
                TAG_NOISE_KEY => {
                    if value.len() != KEY_LEN {
                        return Err(Error::BadLength(tag));
                    }
                    announce.noise_key = Some(value);
                }
                TAG_SIGNING_KEY => {
                    if value.len() != KEY_LEN {
                        return Err(Error::BadLength(tag));
                    }
                    announce.signing_key = Some(value);
                }
                TAG_DIRECT_NEIGHBORS => {
                    if !value.len().is_multiple_of(NEIGHBOR_LEN) {
                        return Err(Error::BadLength(tag));
                    }
                    announce.direct_neighbors = Some(value);
                }
                TAG_CAPABILITIES => {
                    // "Minimal little-endian": the wire carries only the significant
                    // bytes, so 896 is 0x80 0x03, not 0x00 0x00 0x03 0x80.
                    announce.capabilities = Some(decode_capabilities(value));
                }
                TAG_BRIDGE_GEOHASH => announce.bridge_geohash = Some(value),
                _ => {} // unknown tag: ignored, and preserved by whoever copies the payload
            }
        }
        Ok(announce)
    }

    /// Serialise in upstream's tag order: nickname, noise key, signing key, neighbours,
    /// capabilities, geohash.
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, Error> {
        let mut offset = 0;
        if let Some(nickname) = self.nickname {
            offset = write(out, offset, TAG_NICKNAME, nickname)?;
        }
        if let Some(key) = self.noise_key {
            offset = write(out, offset, TAG_NOISE_KEY, key)?;
        }
        if let Some(key) = self.signing_key {
            offset = write(out, offset, TAG_SIGNING_KEY, key)?;
        }
        if let Some(neighbors) = self.direct_neighbors {
            offset = write(out, offset, TAG_DIRECT_NEIGHBORS, neighbors)?;
        }
        if let Some(caps) = self.capabilities {
            let mut bytes = [0u8; 8];
            let len = encode_capabilities(caps, &mut bytes);
            offset = write(out, offset, TAG_CAPABILITIES, &bytes[..len])?;
        }
        if let Some(geohash) = self.bridge_geohash {
            offset = write(out, offset, TAG_BRIDGE_GEOHASH, geohash)?;
        }
        Ok(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_round_trip_as_minimal_little_endian() {
        // 896 = 0x380 on the wire is `80 03`.
        let announce = Announce {
            capabilities: Some(896),
            ..Default::default()
        };
        let mut out = [0u8; 16];
        let n = announce.encode(&mut out).unwrap();
        assert_eq!(&out[..n], &[TAG_CAPABILITIES, 2, 0x80, 0x03]);
        assert_eq!(Announce::parse(&out[..n]).unwrap().capabilities, Some(896));

        // Zero still needs one byte to be visible at all.
        let zero = Announce {
            capabilities: Some(0),
            ..Default::default()
        };
        let n = zero.encode(&mut out).unwrap();
        assert_eq!(&out[..n], &[TAG_CAPABILITIES, 1, 0x00]);
    }

    #[test]
    fn oversized_tlv_is_rejected_rather_than_truncated() {
        let value = [0u8; 256];
        let mut out = [0u8; 300];
        assert_eq!(
            write(&mut out, 0, TAG_NICKNAME, &value).unwrap_err(),
            Error::BadLength(TAG_NICKNAME)
        );
    }

    #[test]
    fn short_output_buffer_is_rejected() {
        let mut out = [0u8; 3];
        assert_eq!(
            write(&mut out, 0, TAG_NOISE_KEY, &[0u8; 32]).unwrap_err(),
            Error::BufferTooSmall
        );
    }

    #[test]
    fn truncated_tlv_value_is_rejected() {
        // Tag says 5 bytes, only 2 present.
        let payload = [TAG_NICKNAME, 5, b'a', b'b'];
        assert_eq!(Announce::parse(&payload).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn wrong_key_length_is_rejected() {
        let payload = [TAG_NOISE_KEY, 4, 1, 2, 3, 4];
        assert_eq!(
            Announce::parse(&payload).unwrap_err(),
            Error::BadLength(TAG_NOISE_KEY)
        );
    }

    #[test]
    fn unknown_tags_are_skipped_not_fatal() {
        let payload = [0x7F, 2, 0xDE, 0xAD, TAG_NICKNAME, 2, b'h', b'i'];
        let announce = Announce::parse(&payload).unwrap();
        assert_eq!(announce.nickname, Some(&b"hi"[..]));
    }
}
