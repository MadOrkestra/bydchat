//! Private message payload (`NoisePayloadType.privateMessage`, `PrivateMessagePacket`).
//!
//! Wire format, from `Packets.swift` (2026-12-12):
//!
//! ```text
//! 0x00 len(1) message_id   always 1-byte length
//! 0x01 len(1) content      ≤ 255 bytes: the form every shipped client decodes
//! 0x02 len(2) content      ≤ 16 000 bytes: extended form (also used for media markers)
//! ```
//!
//! The width belongs to the tag, not to the packet, so this is not a uniform TLV stream —
//! a generic reader with one `lengthWidth` cannot parse it. Upstream rejects an unknown
//! tag outright (older Android decoders do the same), and rejects duplicates; both rules
//! are kept here, because a payload we would encode differently from upstream is worse
//! than one we refuse.

pub const TAG_MESSAGE_ID: u8 = 0x00;
pub const TAG_CONTENT: u8 = 0x01;
pub const TAG_EXTENDED_CONTENT: u8 = 0x02;

/// Legacy 1-byte content limit.
pub const MAX_CONTENT: usize = 255;
/// Extended content limit (`maxExtendedContentUTF8Bytes` upstream).
pub const MAX_EXTENDED_CONTENT: usize = 16_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// No `0x00` message ID, or no content tag.
    MissingField,
    /// The same tag twice: upstream rejects rather than picking one.
    Duplicate(u8),
    /// A tag this port does not know. Upstream returns nil, and so do we: an unknown tag
    /// in a *text* payload means the sender expects behaviour we cannot provide.
    UnknownTag(u8),
    /// A length runs past the buffer.
    Truncated,
    /// Content did not fit the form that was used, or the destination buffer is too small.
    TooLong,
}

// There is deliberately no `From<Error> for frame::Error`: these are payload-level
// rejections (unknown tag, duplicate field), and collapsing them into a frame-level
// "truncated payload" would hide why a message was dropped from the counter that
// `AGENTS.md` §4 asks for.

/// A parsed private message. Both fields borrow the received payload.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PrivateMessage<'a> {
    pub message_id: &'a [u8],
    pub content: &'a [u8],
    /// True when the sender used the extended (`0x02`) content form.
    pub extended: bool,
}

impl<'a> PrivateMessage<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let mut message_id: Option<&[u8]> = None;
        let mut content: Option<&[u8]> = None;
        let mut extended = false;

        let mut cursor = 0usize;
        while cursor < payload.len() {
            // Upstream stops cleanly on a trailing byte shorter than a TLV header rather
            // than rejecting the message, and real senders have emitted that.
            if payload.len() - cursor < 2 {
                break;
            }
            let tag = payload[cursor];
            cursor += 1;

            let length = match tag {
                TAG_MESSAGE_ID | TAG_CONTENT => {
                    let len = payload[cursor] as usize;
                    cursor += 1;
                    len
                }
                TAG_EXTENDED_CONTENT => {
                    if payload.len() - cursor < 2 {
                        return Err(Error::Truncated);
                    }
                    let len = u16::from_be_bytes([payload[cursor], payload[cursor + 1]]) as usize;
                    cursor += 2;
                    if len > MAX_EXTENDED_CONTENT {
                        return Err(Error::TooLong);
                    }
                    extended = true;
                    len
                }
                other => return Err(Error::UnknownTag(other)),
            };

            let end = cursor.checked_add(length).ok_or(Error::Truncated)?;
            if end > payload.len() {
                return Err(Error::Truncated);
            }
            let value = &payload[cursor..end];
            cursor = end;

            match tag {
                TAG_MESSAGE_ID => {
                    if message_id.is_some() {
                        return Err(Error::Duplicate(tag));
                    }
                    message_id = Some(value);
                }
                _ => {
                    if content.is_some() {
                        return Err(Error::Duplicate(tag));
                    }
                    content = Some(value);
                }
            }
        }

        Ok(Self {
            message_id: message_id.ok_or(Error::MissingField)?,
            content: content.ok_or(Error::MissingField)?,
            extended,
        })
    }

    /// Encode with the smaller form that fits: `0x01` when content is ≤ 255 bytes,
    /// `0x02` (2-byte length) otherwise.
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, Error> {
        if self.message_id.len() > MAX_CONTENT {
            return Err(Error::TooLong);
        }
        let extended = self.content.len() > MAX_CONTENT;
        if extended && self.content.len() > MAX_EXTENDED_CONTENT {
            return Err(Error::TooLong);
        }
        let content_header = if extended { 3 } else { 2 };
        let end = 2 + self.message_id.len() + content_header + self.content.len();
        if end > out.len() {
            return Err(Error::TooLong);
        }

        let mut cursor = 0;
        out[cursor] = TAG_MESSAGE_ID;
        cursor += 1;
        out[cursor] = self.message_id.len() as u8;
        cursor += 1;
        out[cursor..cursor + self.message_id.len()].copy_from_slice(self.message_id);
        cursor += self.message_id.len();

        if extended {
            out[cursor] = TAG_EXTENDED_CONTENT;
            cursor += 1;
            out[cursor..cursor + 2].copy_from_slice(&(self.content.len() as u16).to_be_bytes());
            cursor += 2;
        } else {
            out[cursor] = TAG_CONTENT;
            cursor += 1;
            out[cursor] = self.content.len() as u8;
            cursor += 1;
        }
        out[cursor..cursor + self.content.len()].copy_from_slice(self.content);
        cursor += self.content.len();
        Ok(cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_content_round_trips_in_the_legacy_form() {
        let message = PrivateMessage {
            message_id: b"msg-1",
            content: b"hello",
            extended: false,
        };
        let mut out = [0u8; 32];
        let n = message.encode(&mut out).unwrap();
        assert_eq!(&out[..n], b"\x00\x05msg-1\x01\x05hello");

        let parsed = PrivateMessage::parse(&out[..n]).unwrap();
        assert_eq!(parsed.content, b"hello");
        assert!(!parsed.extended);
    }

    #[test]
    fn long_content_switches_to_the_extended_form() {
        let content = [b'x'; 256];
        let message = PrivateMessage {
            message_id: b"m",
            content: &content,
            extended: false,
        };
        let mut out = [0u8; 512];
        let n = message.encode(&mut out).unwrap();
        assert_eq!(out[3], TAG_EXTENDED_CONTENT, "tag");
        assert_eq!(&out[4..6], &(256u16).to_be_bytes(), "2-byte length");
        let parsed = PrivateMessage::parse(&out[..n]).unwrap();
        assert!(parsed.extended);
        assert_eq!(parsed.content.len(), 256);
    }

    #[test]
    fn unknown_tag_is_rejected() {
        assert_eq!(
            PrivateMessage::parse(b"\x00\x01m\x07\x01x").unwrap_err(),
            Error::UnknownTag(0x07)
        );
    }

    #[test]
    fn duplicate_tags_are_rejected() {
        assert_eq!(
            PrivateMessage::parse(b"\x00\x01m\x01\x01a\x01\x01b").unwrap_err(),
            Error::Duplicate(TAG_CONTENT)
        );
    }

    #[test]
    fn missing_content_is_rejected() {
        assert_eq!(
            PrivateMessage::parse(b"\x00\x01m").unwrap_err(),
            Error::MissingField
        );
    }

    #[test]
    fn length_past_the_buffer_is_rejected() {
        assert_eq!(
            PrivateMessage::parse(b"\x00\x01m\x01\x09ab").unwrap_err(),
            Error::Truncated
        );
    }

    #[test]
    fn trailing_partial_header_stops_cleanly() {
        // A lone byte after a complete message is not an error; upstream tolerates it.
        let parsed = PrivateMessage::parse(b"\x00\x01m\x01\x01x\x07").unwrap();
        assert_eq!(parsed.content, b"x");
    }
}
