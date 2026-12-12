//! The inner (Noise-encrypted) payload envelope.
//!
//! Everything that travels inside an established Noise session is `type(1) body(..)`
//! (`NoisePayloadType` in `BitchatProtocol.swift`, 2026-12-12). The types below are the
//! ones a peer may send us; the ones we do not implement still have to be *recognised*
//! enough to be counted and dropped, because silently mis-parsing them as something else
//! would be worse than ignoring them.
//!
//! Note that inner types are a different namespace from frame types
//! (`MessageType.swift`): `0x20` is a private file here and a plain fragment in a frame
//! header, and `0x22` is a Nostr route exchange here but a file transfer there. Mixing
//! the two tables up is a real bug class, so they live in separate modules.

/// Private chat message body; see [`crate::private_message`].
pub const TYPE_PRIVATE_MESSAGE: u8 = 0x01;
/// Read receipt (body: the message ID).
pub const TYPE_READ_RECEIPT: u8 = 0x02;
/// Delivery receipt (body: the message ID).
pub const TYPE_DELIVERED: u8 = 0x03;
/// Creator-signed group state (invite).
pub const TYPE_GROUP_INVITE: u8 = 0x06;
/// Creator-signed group state (key rotation / roster update).
pub const TYPE_GROUP_KEY_UPDATE: u8 = 0x07;
/// One live voice-burst packet.
pub const TYPE_VOICE_FRAME: u8 = 0x08;
/// Finalised private media; see [`crate::file`].
pub const TYPE_PRIVATE_FILE: u8 = 0x20;
/// Versioned peer state authenticated by the surrounding session; see
/// [`crate::peer_state`].
pub const TYPE_AUTHENTICATED_PEER_STATE: u8 = 0x21;
/// Signed Nostr routing key exchange.
pub const TYPE_NOSTR_ROUTE_EXCHANGE: u8 = 0x22;
/// Verification challenge.
pub const TYPE_VERIFY_CHALLENGE: u8 = 0x10;
/// Verification response.
pub const TYPE_VERIFY_RESPONSE: u8 = 0x11;
/// Batch of vouch attestations.
pub const TYPE_VOUCH: u8 = 0x12;

/// `0x09` was used for private files by brief prerelease builds. It must be accepted and
/// canonicalised to [`TYPE_PRIVATE_FILE`], and never emitted.
pub const TYPE_PRERELEASE_PRIVATE_FILE: u8 = 0x09;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Nothing at all, not even a type byte.
    Empty,
}

/// A parsed inner payload: the type byte plus everything after it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Inner<'a> {
    /// Canonicalised type: the prerelease private-file alias becomes [`TYPE_PRIVATE_FILE`].
    pub kind: u8,
    /// The type byte exactly as received, so a relay can reproduce the original bytes.
    pub wire_kind: u8,
    pub body: &'a [u8],
}

impl<'a> Inner<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let (&wire_kind, body) = payload.split_first().ok_or(Error::Empty)?;
        let kind = if wire_kind == TYPE_PRERELEASE_PRIVATE_FILE {
            TYPE_PRIVATE_FILE
        } else {
            wire_kind
        };
        Ok(Self {
            kind,
            wire_kind,
            body,
        })
    }

    /// Write `type(1) body(..)` into `out`, returning its length. Uses the wire type, so
    /// a payload parsed from a prerelease peer re-emits what it was given.
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, crate::frame::Error> {
        let end = 1 + self.body.len();
        if end > out.len() {
            return Err(crate::frame::Error::BufferTooSmall);
        }
        out[0] = self.wire_kind;
        out[1..end].copy_from_slice(self.body);
        Ok(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_and_body_split() {
        let inner = Inner::parse(&[TYPE_PRIVATE_MESSAGE, 1, 2, 3]).unwrap();
        assert_eq!(inner.kind, TYPE_PRIVATE_MESSAGE);
        assert_eq!(inner.body, &[1, 2, 3]);
    }

    #[test]
    fn empty_payload_is_an_error_not_a_panic() {
        assert_eq!(Inner::parse(&[]).unwrap_err(), Error::Empty);
    }

    #[test]
    fn prerelease_file_alias_canonicalises_but_re_emits_its_wire_value() {
        let inner = Inner::parse(&[TYPE_PRERELEASE_PRIVATE_FILE, 0xAA]).unwrap();
        assert_eq!(inner.kind, TYPE_PRIVATE_FILE);
        assert_eq!(inner.wire_kind, TYPE_PRERELEASE_PRIVATE_FILE);

        let mut out = [0u8; 4];
        let n = inner.encode(&mut out).unwrap();
        assert_eq!(&out[..n], &[TYPE_PRERELEASE_PRIVATE_FILE, 0xAA]);
    }
}
