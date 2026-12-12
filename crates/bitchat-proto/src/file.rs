//! File payload (`NoisePayloadType.privateFile`, `BitchatFilePacket`).
//!
//! Wire format, from `BitchatFilePacket.swift` (2026-12-12), which mirrors the Android
//! client so both platforms interoperate:
//!
//! ```text
//! 0x01 len(2) file_name       UTF-8, optional
//! 0x02 len(2) file_size       u32 BE, 4 bytes (8-byte legacy accepted on decode)
//! 0x03 len(2) mime_type       UTF-8, optional
//! 0x04 len(4) content         the only 4-byte length in this packet
//! ```
//!
//! Two decoder behaviours matter and are reproduced deliberately:
//!
//! - the content length is *preferred* as 4 bytes but a legacy 2-byte length is accepted
//!   when the 4-byte read does not fit the buffer (`BitchatFilePacket.decode`);
//! - repeated content TLVs concatenate, which is how a streamed file arrives.
//!
//! Because of the second point, [`FilePacket::parse`] reports the total content length and
//! hands the bytes back through [`FilePacket::chunks`] instead of pretending content is
//! one slice: the firmware has 512 KB of RAM, not 1 MB of file buffer.

pub const TAG_FILE_NAME: u8 = 0x01;
pub const TAG_FILE_SIZE: u8 = 0x02;
pub const TAG_MIME_TYPE: u8 = 0x03;
pub const TAG_CONTENT: u8 = 0x04;

/// Upstream's ceiling for any file payload (`FileTransferLimits.maxPayloadBytes`).
pub const MAX_PAYLOAD: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A length, tag or size runs past the buffer.
    Truncated,
    /// A TLVs' declared lengths do not add up to the payload.
    Malformed,
    /// Content exceeds [`MAX_PAYLOAD`], or the caller's buffer is too small.
    TooLong,
    /// A `file_size` TLV whose length is neither 4 nor 8 bytes.
    BadFileSize,
    /// Nothing to send: upstream requires at least one content byte.
    EmptyContent,
}

/// The file header. Content is not held here; use [`FilePacket::chunks`] on the payload.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FilePacket<'a> {
    pub file_name: Option<&'a [u8]>,
    /// The declared size, when present. Historically absent on some senders.
    pub file_size: Option<u64>,
    pub mime_type: Option<&'a [u8]>,
    /// Total bytes of content across every `0x04` TLV, in wire order.
    pub content_len: usize,
}

impl<'a> FilePacket<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let mut packet = Self::default();
        let mut seen_content = false;
        let mut cursor = 0usize;

        while cursor < payload.len() {
            let tag = payload[cursor];
            cursor += 1;
            let (value_start, value_len) = read_header(payload, tag, cursor)?;
            let end = value_start.checked_add(value_len).ok_or(Error::Truncated)?;
            if end > payload.len() {
                return Err(Error::Truncated);
            }
            let value = &payload[value_start..end];
            cursor = end;

            match tag {
                TAG_FILE_NAME => packet.file_name = Some(value),
                TAG_FILE_SIZE => {
                    // 4-byte canonical, 8-byte legacy; anything else is not a size.
                    let size = match value.len() {
                        4 | 8 => {
                            let mut size = 0u64;
                            for byte in value {
                                size = (size << 8) | *byte as u64;
                            }
                            size
                        }
                        _ => return Err(Error::BadFileSize),
                    };
                    packet.file_size = Some(size);
                }
                TAG_MIME_TYPE => packet.mime_type = Some(value),
                TAG_CONTENT => {
                    // Repeated content TLVs concatenate: that is how a streamed file
                    // arrives. The total is bounded here rather than trusted.
                    let total = packet.content_len + value.len();
                    if total > MAX_PAYLOAD {
                        return Err(Error::TooLong);
                    }
                    packet.content_len = total;
                    seen_content = true;
                }
                // Unknown tags are skipped on read, as upstream does. We still never
                // emit one: Android clients reject packets carrying tags they do not
                // know.
                _ => {}
            }
        }

        if !seen_content {
            return Err(Error::EmptyContent);
        }
        Ok(packet)
    }

    /// Iterate the content bytes in wire order. Multiple `0x04` TLVs concatenate.
    pub fn chunks(payload: &'a [u8]) -> Chunks<'a> {
        Chunks { payload, cursor: 0 }
    }

    /// Encode with a single content TLV, 4-byte content length, and the header fields in
    /// upstream order.
    pub fn encode(&self, content: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        if content.is_empty() {
            return Err(Error::EmptyContent);
        }
        if content.len() > MAX_PAYLOAD {
            return Err(Error::TooLong);
        }
        let size = self.file_size.unwrap_or(content.len() as u64);
        if size > u32::MAX as u64 {
            return Err(Error::TooLong);
        }

        let mut cursor = 0usize;
        if let Some(name) = self.file_name {
            cursor = write_tlv(out, cursor, TAG_FILE_NAME, name)?;
        }
        cursor = write_tlv(out, cursor, TAG_FILE_SIZE, &(size as u32).to_be_bytes())?;
        if let Some(mime) = self.mime_type {
            cursor = write_tlv(out, cursor, TAG_MIME_TYPE, mime)?;
        }

        // Content: tag, 4-byte length, bytes. The 4-byte length is what makes this a
        // "v2 canonical" file packet; the 2-byte form only ever arrives in decodes.
        let end = cursor + 5 + content.len();
        if end > out.len() {
            return Err(Error::TooLong);
        }
        out[cursor] = TAG_CONTENT;
        out[cursor + 1..cursor + 5].copy_from_slice(&(content.len() as u32).to_be_bytes());
        cursor += 5;
        out[cursor..cursor + content.len()].copy_from_slice(content);
        Ok(cursor + content.len())
    }
}

/// Iterator over content TLVs; see [`FilePacket::chunks`].
pub struct Chunks<'a> {
    payload: &'a [u8],
    cursor: usize,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        while self.cursor < self.payload.len() {
            let tag = self.payload[self.cursor];
            let (value_start, value_len) = read_header(self.payload, tag, self.cursor + 1).ok()?;
            let end = value_start.checked_add(value_len)?;
            if end > self.payload.len() {
                return None;
            }
            self.cursor = end;
            if tag == TAG_CONTENT {
                return Some(&self.payload[value_start..end]);
            }
        }
        None
    }
}

/// Read a TLV header, returning `(value_start, value_len)`.
///
/// `tag` decides the length width: content prefers a 4-byte length and falls back to the
/// legacy 2-byte form when the 4-byte reading does not fit the buffer, exactly as
/// upstream's `decode` does; every other tag is 2 bytes.
fn read_header(payload: &[u8], tag: u8, cursor: usize) -> Result<(usize, usize), Error> {
    if tag == TAG_CONTENT
        && let Some(canonical) = read_u32(payload, cursor)
    {
        let value_start = cursor + 4;
        if (canonical as usize) <= payload.len() - value_start {
            return Ok((value_start, canonical as usize));
        }
    }
    let hi = *payload.get(cursor).ok_or(Error::Truncated)?;
    let lo = *payload.get(cursor + 1).ok_or(Error::Truncated)?;
    Ok((cursor + 2, u16::from_be_bytes([hi, lo]) as usize))
}

fn read_u32(buf: &[u8], offset: usize) -> Option<u32> {
    let bytes = buf.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn write_tlv(out: &mut [u8], offset: usize, tag: u8, value: &[u8]) -> Result<usize, Error> {
    if value.len() > u16::MAX as usize {
        return Err(Error::TooLong);
    }
    let end = offset + 3 + value.len();
    if end > out.len() {
        return Err(Error::TooLong);
    }
    out[offset] = tag;
    out[offset + 1..offset + 3].copy_from_slice(&(value.len() as u16).to_be_bytes());
    out[offset + 3..end].copy_from_slice(value);
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;
    use std::vec::Vec;

    fn encoded() -> ([u8; 64], usize) {
        let packet = FilePacket {
            file_name: Some(b"photo.jpg"),
            file_size: None,
            mime_type: Some(b"image/jpeg"),
            content_len: 4,
        };
        let mut out = [0u8; 64];
        let n = packet.encode(&[0xDE, 0xAD, 0xBE, 0xEF], &mut out).unwrap();
        (out, n)
    }

    #[test]
    fn encode_matches_the_canonical_layout() {
        let (out, n) = encoded();
        let mut expected = Vec::new();
        expected.extend_from_slice(&[TAG_FILE_NAME, 0x00, 0x09]);
        expected.extend_from_slice(b"photo.jpg");
        expected.extend_from_slice(&[TAG_FILE_SIZE, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04]);
        expected.extend_from_slice(&[TAG_MIME_TYPE, 0x00, 0x0A]);
        expected.extend_from_slice(b"image/jpeg");
        expected.extend_from_slice(&[TAG_CONTENT, 0x00, 0x00, 0x00, 0x04]);
        expected.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(&out[..n], &expected[..]);
    }

    #[test]
    fn parse_round_trips_header_and_content() {
        let (out, n) = encoded();
        let packet = FilePacket::parse(&out[..n]).unwrap();
        assert_eq!(packet.file_name, Some(&b"photo.jpg"[..]));
        assert_eq!(packet.mime_type, Some(&b"image/jpeg"[..]));
        assert_eq!(packet.file_size, Some(4));
        assert_eq!(packet.content_len, 4);

        let mut collected = [0u8; 4];
        let mut offset = 0;
        for chunk in FilePacket::chunks(&out[..n]) {
            collected[offset..offset + chunk.len()].copy_from_slice(chunk);
            offset += chunk.len();
        }
        assert_eq!(&collected[..], &[0xDE, 0xAD, 0xBE, 0xEF]);
    }

    #[test]
    fn repeated_content_tlvs_concatenate() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&[TAG_CONTENT, 0x00, 0x00, 0x00, 0x02, 0xAA, 0xBB]);
        payload.extend_from_slice(&[TAG_CONTENT, 0x00, 0x00, 0x00, 0x01, 0xCC]);
        let packet = FilePacket::parse(&payload).unwrap();
        assert_eq!(packet.content_len, 3);
        let joined: Vec<u8> = FilePacket::chunks(&payload).flatten().copied().collect();
        assert_eq!(joined, vec![0xAA, 0xBB, 0xCC]);
    }

    #[test]
    fn legacy_two_byte_content_length_is_accepted() {
        // Tag, 2-byte length 2, then content; a 4-byte read would overrun the buffer.
        let payload = [TAG_CONTENT, 0x00, 0x02, 0xAA, 0xBB];
        let packet = FilePacket::parse(&payload).unwrap();
        assert_eq!(packet.content_len, 2);
        let joined: Vec<u8> = FilePacket::chunks(&payload).flatten().copied().collect();
        assert_eq!(joined, vec![0xAA, 0xBB]);
    }

    #[test]
    fn eight_byte_file_size_is_accepted() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&[TAG_FILE_SIZE, 0x00, 0x08, 0, 0, 0, 0, 0, 0, 0x10, 0]);
        payload.extend_from_slice(&[TAG_CONTENT, 0x00, 0x00, 0x00, 0x01, 0x7F]);
        let packet = FilePacket::parse(&payload).unwrap();
        assert_eq!(packet.file_size, Some(0x1000));
    }

    #[test]
    fn missing_content_is_rejected() {
        let payload = [TAG_MIME_TYPE, 0x00, 0x01, b'x'];
        assert_eq!(
            FilePacket::parse(&payload).unwrap_err(),
            Error::EmptyContent
        );
    }

    #[test]
    fn truncated_content_is_rejected() {
        let payload = [TAG_CONTENT, 0x00, 0x00, 0x00, 0x09, 0xAA];
        assert_eq!(FilePacket::parse(&payload).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn bad_file_size_length_is_rejected() {
        let payload = [TAG_FILE_SIZE, 0x00, 0x02, 0x00, 0x01];
        assert_eq!(FilePacket::parse(&payload).unwrap_err(), Error::BadFileSize);
    }
}
