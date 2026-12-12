//! Authenticated peer state (`NoisePayloadType.authenticatedPeerState`).
//!
//! Why this packet exists, in upstream's own words: the public announce is signed by the
//! Ed25519 key it carries, so it cannot prove possession of the *Noise* static key it also
//! carries. Anything that pins downgrade state therefore has to arrive inside an
//! established Noise session, where possession is a fact rather than a claim.
//!
//! Wire format (`AuthenticatedPeerStatePacket`, 2026-12-12):
//!
//! ```text
//! version(1) = 0x01
//! 0x01 len(1) capabilities   canonical minimal little-endian, 1..=8 bytes
//! 0x02 len(1) signing_key    32-byte Ed25519 public key
//! ```
//!
//! The strictness here is upstream's, and it is deliberate: duplicate tags, a
//! non-canonical capabilities field, or a key that is not 32 bytes invalidate the whole
//! packet. This one is about security state, so "parse it leniently" is the wrong answer.

pub const VERSION: u8 = 1;
pub const TAG_CAPABILITIES: u8 = 0x01;
pub const TAG_SIGNING_KEY: u8 = 0x02;
/// Ed25519 public key length.
pub const SIGNING_KEY_LEN: usize = 32;
/// Capabilities are a `u64`, so at most eight encoded bytes are meaningful.
pub const MAX_CAPABILITIES_BYTES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Nothing to read.
    Empty,
    /// A version other than [`VERSION`]: a future peer, not a corrupt one.
    UnsupportedVersion(u8),
    /// A length runs past the buffer.
    Truncated,
    /// A tag we do not know. Upstream *skips* unknown tags here (forward compatibility),
    /// so this is only returned where skipping would leave the packet unusable.
    UnknownTag(u8),
    /// The same tag twice.
    Duplicate(u8),
    /// A field that is present but wrong: key length, or a non-canonical capabilities
    /// encoding (which would let two different byte strings mean the same state).
    Malformed(u8),
    /// One of the two required tags is missing.
    MissingField(u8),
}

/// A parsed authenticated peer state. Borrows the payload.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PeerState<'a> {
    pub capabilities: u64,
    pub signing_key: &'a [u8],
}

impl<'a> PeerState<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let (&version, rest) = payload.split_first().ok_or(Error::Empty)?;
        if version != VERSION {
            return Err(Error::UnsupportedVersion(version));
        }

        let mut capabilities: Option<u64> = None;
        let mut signing_key: Option<&[u8]> = None;
        let mut cursor = 0usize;

        while cursor < rest.len() {
            let tag = rest[cursor];
            let len = *rest.get(cursor + 1).ok_or(Error::Truncated)? as usize;
            let start = cursor + 2;
            let end = start.checked_add(len).ok_or(Error::Truncated)?;
            if end > rest.len() {
                return Err(Error::Truncated);
            }
            let value = &rest[start..end];
            cursor = end;

            match tag {
                TAG_CAPABILITIES => {
                    if capabilities.is_some() {
                        return Err(Error::Duplicate(tag));
                    }
                    if value.is_empty() || value.len() > MAX_CAPABILITIES_BYTES {
                        return Err(Error::Malformed(tag));
                    }
                    let decoded = crate::tlv::decode_capabilities(value);
                    // Re-encode and compare: only the shortest encoding is canonical, so
                    // a padded field is rejected rather than silently accepted.
                    let mut canonical = [0u8; MAX_CAPABILITIES_BYTES];
                    let n = crate::tlv::encode_capabilities(decoded, &mut canonical);
                    if &canonical[..n] != value {
                        return Err(Error::Malformed(tag));
                    }
                    capabilities = Some(decoded);
                }
                TAG_SIGNING_KEY => {
                    if signing_key.is_some() {
                        return Err(Error::Duplicate(tag));
                    }
                    if value.len() != SIGNING_KEY_LEN {
                        return Err(Error::Malformed(tag));
                    }
                    signing_key = Some(value);
                }
                // Skipped on purpose: forward compatibility, as upstream.
                _ => {}
            }
        }

        Ok(Self {
            capabilities: capabilities.ok_or(Error::MissingField(TAG_CAPABILITIES))?,
            signing_key: signing_key.ok_or(Error::MissingField(TAG_SIGNING_KEY))?,
        })
    }

    pub fn encode(&self, out: &mut [u8]) -> Result<usize, crate::frame::Error> {
        if self.signing_key.len() != SIGNING_KEY_LEN {
            return Err(crate::frame::Error::BufferTooSmall);
        }
        let mut caps = [0u8; MAX_CAPABILITIES_BYTES];
        let caps_len = crate::tlv::encode_capabilities(self.capabilities, &mut caps);
        let end = 1 + 2 + caps_len + 2 + SIGNING_KEY_LEN;
        if end > out.len() {
            return Err(crate::frame::Error::BufferTooSmall);
        }

        let mut cursor = 0;
        out[cursor] = VERSION;
        cursor += 1;
        out[cursor] = TAG_CAPABILITIES;
        out[cursor + 1] = caps_len as u8;
        cursor += 2;
        out[cursor..cursor + caps_len].copy_from_slice(&caps[..caps_len]);
        cursor += caps_len;
        out[cursor] = TAG_SIGNING_KEY;
        out[cursor + 1] = SIGNING_KEY_LEN as u8;
        cursor += 2;
        out[cursor..cursor + SIGNING_KEY_LEN].copy_from_slice(self.signing_key);
        Ok(cursor + SIGNING_KEY_LEN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    const KEY: [u8; SIGNING_KEY_LEN] = [0x21; SIGNING_KEY_LEN];

    #[test]
    fn round_trips() {
        let state = PeerState {
            capabilities: 896,
            signing_key: &KEY,
        };
        let mut out = [0u8; 64];
        let n = state.encode(&mut out).unwrap();
        assert_eq!(
            &out[..n],
            &{
                let mut expected = vec![VERSION, TAG_CAPABILITIES, 2, 0x80, 0x03];
                expected.extend_from_slice(&[TAG_SIGNING_KEY, 0x20]);
                expected.extend_from_slice(&KEY);
                expected
            }[..]
        );

        let parsed = PeerState::parse(&out[..n]).unwrap();
        assert_eq!(parsed.capabilities, 896);
        assert_eq!(parsed.signing_key, &KEY[..]);
    }

    #[test]
    fn wrong_version_is_rejected() {
        assert_eq!(
            PeerState::parse(&[2, TAG_CAPABILITIES, 1, 1]).unwrap_err(),
            Error::UnsupportedVersion(2)
        );
    }

    #[test]
    fn non_canonical_capabilities_are_rejected() {
        // 0x81 0x00 means the same as 0x81 but is not the shortest form.
        let mut payload = vec![VERSION, TAG_CAPABILITIES, 2, 0x81, 0x00];
        payload.extend_from_slice(&[TAG_SIGNING_KEY, 0x20]);
        payload.extend_from_slice(&KEY);
        assert_eq!(
            PeerState::parse(&payload).unwrap_err(),
            Error::Malformed(TAG_CAPABILITIES)
        );
    }

    #[test]
    fn short_signing_key_is_rejected() {
        let payload = [
            VERSION,
            TAG_CAPABILITIES,
            1,
            0x01,
            TAG_SIGNING_KEY,
            0x04,
            1,
            2,
            3,
            4,
        ];
        assert_eq!(
            PeerState::parse(&payload).unwrap_err(),
            Error::Malformed(TAG_SIGNING_KEY)
        );
    }

    #[test]
    fn duplicate_fields_are_rejected() {
        let payload = vec![
            VERSION,
            TAG_CAPABILITIES,
            1,
            0x01,
            TAG_CAPABILITIES,
            1,
            0x02,
            TAG_SIGNING_KEY,
            0x20,
        ];
        assert_eq!(
            PeerState::parse(&payload).unwrap_err(),
            Error::Duplicate(TAG_CAPABILITIES)
        );
    }

    #[test]
    fn missing_field_is_reported() {
        assert_eq!(
            PeerState::parse(&[VERSION, TAG_CAPABILITIES, 1, 0x01]).unwrap_err(),
            Error::MissingField(TAG_SIGNING_KEY)
        );
    }

    #[test]
    fn unknown_tags_are_skipped() {
        let mut payload = vec![VERSION, TAG_CAPABILITIES, 1, 0x01, 0x7E, 1, 0xAB];
        payload.extend_from_slice(&[TAG_SIGNING_KEY, 0x20]);
        payload.extend_from_slice(&KEY);
        let parsed = PeerState::parse(&payload).unwrap();
        assert_eq!(parsed.capabilities, 1);
    }
}
