//! The `requestSync` frame payload (`MessageType.requestSync`, 0x21).
//!
//! A sync request is the GCS (Golomb-coded set) filter a peer sends when it wants to know
//! which of our packets it is missing. It is link-local by construction — upstream always
//! sends it with `ttl = 0` and refuses to answer one with a nonzero TTL
//! (`bitchat/Services/BLE/BLEService+BoardAndNoiseHandlers.swift:57-80`) — so this payload
//! is never relayed and never gossiped.
//!
//! Wire layout, from upstream `bitchat/Models/RequestSyncPacket.swift` at pinned commit
//! `669d5ea1` (read 2026-12-13), header comment lines 4-12, `encode()` lines 58-73 and
//! `decode(_:)` lines 75-119; the shared `tag(1) length(2, big-endian) value` shape is
//! `TLVLengthWidth.twoBytes` in `localPackages/BitFoundation/Sources/BitFoundation/TLVCoding.swift:37-47`:
//!
//! ```text
//! 0x01 len(2) p                Golomb-Rice parameter, 1 byte, 1..=32
//! 0x02 len(2) m                hash range, u32 big-endian, 4 bytes, > 0
//! 0x03 len(2) data             the GR bitstream, MSB-first, 0..=1024 bytes (always written)
//! 0x04 len(2) types            SyncTypeFlags, 1..=8 bytes little-endian (optional)
//! 0x05 len(2) sinceTimestamp   u64 big-endian, 8 bytes (optional)
//! 0x06 len(2) fragmentIdFilter  UTF-8, comma-separated 16-hex-char 8-byte stream IDs (optional)
//! ```
//!
//! `p`, `m` and `data` are the three required fields: `decode` returns nil without them and
//! unless `1 <= p <= GCSFilter.maxP` (= 32, `bitchat/Sync/GCSFilter.swift:48`) and `m > 0`
//! (RequestSyncPacket.swift:117). The acceptance cap on `data` is 1024 bytes
//! (`maxAcceptBytes`, RequestSyncPacket.swift:75,97) and `0x06` is silently dropped when it
//! exceeds the same cap (line 108) — an oversized filter loses that field, not the
//! request. The same 1024-byte cap and the "at most 60 IDs" bound are spelled out in
//! `docs/REQUEST_SYNC_MANAGER.md`.
//!
//! Two upstream behaviours are reproduced rather than "fixed", and both are about *not*
//! rejecting what a stock peer may send:
//!
//! - **A wrongly sized known field is ignored, not fatal.** `decode` only takes `0x01` when
//!   it is exactly one byte, `0x02`/`0x05` only at their exact width (`readBigEndian` requires
//!   `count == width`, TLVCoding.swift:23) and `0x04` only at 1..=8 bytes. For the three required
//!   fields that leaves the packet unusable, so the net outcome is the same rejection — here
//!   reported as [`Error::MissingField`] or [`Error::Malformed`]. For the optional fields it
//!   means the field is simply absent, which is what this port does too.
//! - **Unknown tags are skipped** (RequestSyncPacket.swift:111-112) and a trailing partial
//!   header ends the iteration cleanly (`allowTrailingHeaderRemainder: true`, line 85), as
//!   upstream's legacy `while offset + header <= count` loops did.
//!
//! Duplicates are *not* rejected upstream — the later value overwrites the earlier one — so
//! they are not rejected here either. That is a divergence from the private-message codec on
//! purpose: a payload we refuse where upstream accepts is a message a stock peer's request we
//! would silently drop.

use crate::tlv::{Reader16, write16};

/// `MessageType.requestSync` — the frame type this payload travels in.
pub const TYPE_REQUEST_SYNC: u8 = 0x21;

pub const TAG_P: u8 = 0x01;
pub const TAG_M: u8 = 0x02;
pub const TAG_DATA: u8 = 0x03;
pub const TAG_TYPES: u8 = 0x04;
pub const TAG_SINCE_TIMESTAMP: u8 = 0x05;
pub const TAG_FRAGMENT_ID_FILTER: u8 = 0x06;

/// Highest Golomb-Rice parameter accepted from the wire (`GCSFilter.maxP`).
pub const MAX_P: u8 = 32;
/// Bytes of GCS bitstream / filter string one request may carry (`maxAcceptBytes`).
pub const MAX_ACCEPT_BYTES: usize = 1024;
/// Bits of the `0x04` type mask that map to a message type (`SyncTypeFlags.knownTypeMask`,
/// `bitchat/Sync/SyncTypeFlags.swift:21-27`, `bitIndex(for:)` lines 29-71): bits 0..=10.
/// Courier envelopes, ping/pong, Nostr carriers, voice and announceV2 have no bit and are
/// never synced.
pub const KNOWN_TYPE_MASK: u64 = 0x7FF;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A TLV's length runs past the buffer.
    Truncated,
    /// One of the three required fields (`0x01`, `0x02`, `0x03`) is absent or not the width
    /// upstream reads it at.
    MissingField(u8),
    /// A field is present but out of range: `p` outside 1..=[`MAX_P`], or `m == 0`.
    Malformed(u8),
    /// A field exceeds this codec's cap (`0x03` over [`MAX_ACCEPT_BYTES`], or a value too long
    /// for the 2-byte length on encode).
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

/// A parsed sync request. All fields borrow the payload; nothing is copied.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RequestSync<'a> {
    /// Golomb-Rice parameter, `0x01`.
    pub p: u8,
    /// Hash range, `0x02` (u32 big-endian on the wire).
    pub m: u32,
    /// The GCS bitstream, `0x03`. May be empty: upstream encodes an empty store as `m = 1`
    /// with a zero-length `0x03`.
    pub data: &'a [u8],
    /// The `0x04` bytes exactly as received, 1..=8 of them. Kept raw so a re-encode is
    /// byte-identical even for a non-minimal field; use [`RequestSync::type_flags`] for the
    /// value.
    pub types: Option<&'a [u8]>,
    /// Filter-coverage cursor, `0x05` (u64 big-endian on the wire).
    pub since_timestamp: Option<u64>,
    /// Targeted fragment resync string, `0x06`. Validated UTF-8 because upstream builds a
    /// `String` from it and drops the field otherwise.
    pub fragment_id_filter: Option<&'a str>,
}

impl<'a> RequestSync<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let mut reader = Reader16::new(payload);
        let mut p: Option<u8> = None;
        let mut m: Option<u32> = None;
        let mut data: Option<&[u8]> = None;
        let mut types: Option<&[u8]> = None;
        let mut since_timestamp: Option<u64> = None;
        let mut fragment_id_filter: Option<&str> = None;

        // Trailing partial header: upstream passes `allowTrailingHeaderRemainder: true`.
        while let Some((tag, value)) = reader.next(true)? {
            match tag {
                // Wrongly sized known fields are ignored, exactly as upstream's `if v.count == 1`
                // guards do; the required ones then fail below as missing.
                TAG_P => {
                    if value.len() == 1 {
                        p = Some(value[0]);
                    }
                }
                TAG_M => {
                    if value.len() == 4 {
                        m = Some(u32::from_be_bytes([value[0], value[1], value[2], value[3]]));
                    }
                }
                TAG_DATA => {
                    if value.len() > MAX_ACCEPT_BYTES {
                        return Err(Error::TooLong(tag));
                    }
                    data = Some(value);
                }
                TAG_TYPES => {
                    if (1..=8).contains(&value.len()) {
                        types = Some(value);
                    }
                }
                TAG_SINCE_TIMESTAMP => {
                    if value.len() == 8 {
                        let mut bytes = [0u8; 8];
                        bytes.copy_from_slice(value);
                        since_timestamp = Some(u64::from_be_bytes(bytes));
                    }
                }
                TAG_FRAGMENT_ID_FILTER => {
                    // Ignored, not fatal, when oversized or not UTF-8 (upstream line 108).
                    if value.len() <= MAX_ACCEPT_BYTES
                        && let Ok(text) = core::str::from_utf8(value)
                    {
                        fragment_id_filter = Some(text);
                    }
                }
                // Unknown TLV: skipped for forward compatibility.
                _ => {}
            }
        }

        let p = p.ok_or(Error::MissingField(TAG_P))?;
        if !(1..=MAX_P).contains(&p) {
            return Err(Error::Malformed(TAG_P));
        }
        let m = m.ok_or(Error::MissingField(TAG_M))?;
        if m == 0 {
            return Err(Error::Malformed(TAG_M));
        }
        let data = data.ok_or(Error::MissingField(TAG_DATA))?;

        Ok(Self {
            p,
            m,
            data,
            types,
            since_timestamp,
            fragment_id_filter,
        })
    }

    /// The `0x04` value as a bitfield, little-endian, masked to the bits that name a message
    /// type. This is the *semantic* reading: upstream normalises unknown bits away in its
    /// `init(rawValue:)` (SyncTypeFlags.swift:16), so they are not kept in the returned value
    /// even though [`Self::types`] still carries the original bytes.
    pub fn type_flags(&self) -> Option<u64> {
        self.types
            .map(|raw| crate::tlv::decode_capabilities(raw) & KNOWN_TYPE_MASK)
    }

    /// Serialise in upstream's order: p, m, data, then the optional fields. The caps are
    /// enforced on the way out as well, so this port can never emit a request upstream's
    /// decoder would refuse.
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, Error> {
        if !(1..=MAX_P).contains(&self.p) {
            return Err(Error::Malformed(TAG_P));
        }
        if self.m == 0 {
            return Err(Error::Malformed(TAG_M));
        }
        if self.data.len() > MAX_ACCEPT_BYTES {
            return Err(Error::TooLong(TAG_DATA));
        }
        if let Some(types) = self.types
            && !(1..=8).contains(&types.len())
        {
            return Err(Error::Malformed(TAG_TYPES));
        }
        if let Some(filter) = self.fragment_id_filter
            && filter.len() > MAX_ACCEPT_BYTES
        {
            return Err(Error::TooLong(TAG_FRAGMENT_ID_FILTER));
        }

        let mut offset = 0;
        offset = write16(out, offset, TAG_P, &[self.p])?;
        offset = write16(out, offset, TAG_M, &self.m.to_be_bytes())?;
        offset = write16(out, offset, TAG_DATA, self.data)?;
        if let Some(types) = self.types {
            offset = write16(out, offset, TAG_TYPES, types)?;
        }
        if let Some(since) = self.since_timestamp {
            offset = write16(out, offset, TAG_SINCE_TIMESTAMP, &since.to_be_bytes())?;
        }
        if let Some(filter) = self.fragment_id_filter {
            offset = write16(out, offset, TAG_FRAGMENT_ID_FILTER, filter.as_bytes())?;
        }
        Ok(offset)
    }
}

/// Encode a sync-type bitfield the way upstream's `SyncTypeFlags.toData()` does
/// (SyncTypeFlags.swift:156-169): little-endian with trailing zero bytes trimmed, and a zero
/// mask producing **no bytes at all** — upstream returns nil there, so the `0x04` TLV is
/// omitted rather than written with length zero.
///
/// Returns the number of bytes written, which is 0 when `bits & KNOWN_TYPE_MASK` is 0.
pub fn encode_type_flags(bits: u64, out: &mut [u8]) -> usize {
    let masked = bits & KNOWN_TYPE_MASK;
    if masked == 0 {
        // Upstream's `toData()` returns nil for a zero mask, so the 0x04 TLV is omitted
        // entirely rather than written with length zero.
        return 0;
    }
    crate::tlv::encode_capabilities(masked, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// The shape a stock app sends for a periodic "announce + message" round:
    /// `RequestSyncPacket(p: 4, m: 1, data: [], types: .publicMessages)` encoded by upstream
    /// (`bitchatTests/BLEServiceCoreTests.swift:394`).
    fn stock_like() -> RequestSync<'static> {
        RequestSync {
            p: 4,
            m: 1,
            data: &[],
            types: Some(&[0x03]),
            since_timestamp: None,
            fragment_id_filter: None,
        }
    }

    #[test]
    fn round_trips_byte_identical() {
        let request = RequestSync {
            p: 7,
            m: 1 << 20,
            data: &[0xDE, 0xAD, 0xBE, 0xEF],
            types: Some(&[0x24, 0x01]),
            since_timestamp: Some(1_750_000_000_000),
            fragment_id_filter: Some("0011223344556677,89abcdef00112233"),
        };
        let mut out = [0u8; 128];
        let n = request.encode(&mut out).unwrap();
        // Layout pinned byte for byte, independently of the encoder above.
        let mut expected: Vec<u8> = Vec::new();
        expected.extend_from_slice(&[TAG_P, 0x00, 0x01, 7]);
        expected.extend_from_slice(&[TAG_M, 0x00, 0x04, 0x00, 0x10, 0x00, 0x00]);
        expected.extend_from_slice(&[TAG_DATA, 0x00, 0x04, 0xDE, 0xAD, 0xBE, 0xEF]);
        expected.extend_from_slice(&[TAG_TYPES, 0x00, 0x02, 0x24, 0x01]);
        expected.extend_from_slice(&[TAG_SINCE_TIMESTAMP, 0x00, 0x08]);
        expected.extend_from_slice(&1_750_000_000_000u64.to_be_bytes());
        expected.extend_from_slice(&[TAG_FRAGMENT_ID_FILTER, 0x00, 0x21]);
        expected.extend_from_slice(b"0011223344556677,89abcdef00112233");
        assert_eq!(&out[..n], &expected[..]);

        let parsed = RequestSync::parse(&out[..n]).unwrap();
        assert_eq!(parsed, request);
        let mut again = [0u8; 128];
        let n2 = parsed.encode(&mut again).unwrap();
        assert_eq!(&again[..n2], &out[..n]);
    }

    #[test]
    fn truncation_is_rejected() {
        let request = stock_like();
        let mut out = [0u8; 64];
        let n = request.encode(&mut out).unwrap();
        for cut in 0..n {
            // Any cut inside a TLV header or value is either a clean stop or a typed error,
            // never a panic and never a slice past the buffer.
            let _ = RequestSync::parse(&out[..cut]);
        }
        // The last byte removed: the 0x03 TLV loses its value.
        assert!(RequestSync::parse(&out[..n - 1]).is_err());
    }

    #[test]
    fn length_running_past_the_buffer_is_rejected() {
        // 0x03 claims 1024 bytes, only two follow.
        let payload = [TAG_DATA, 0x04, 0x00, 0xAA, 0xBB];
        assert_eq!(RequestSync::parse(&payload).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn oversized_data_field_is_rejected() {
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_P, 0x00, 0x01, 4]);
        payload.extend_from_slice(&[TAG_M, 0x00, 0x04, 0, 0, 0, 1]);
        payload.extend_from_slice(&[TAG_DATA, 0x04, 0x01]); // 1025
        payload.extend(std::iter::repeat_n(0u8, MAX_ACCEPT_BYTES + 1));
        assert_eq!(
            RequestSync::parse(&payload).unwrap_err(),
            Error::TooLong(TAG_DATA)
        );
    }

    #[test]
    fn duplicate_tags_are_not_rejected_last_wins_like_upstream() {
        // Upstream's decode assigns and never checks for a repeat, so the second value wins;
        // refusing here would drop a request a stock peer accepts.
        let payload = [
            TAG_P, 0x00, 0x01, 4, // p = 4
            TAG_P, 0x00, 0x01, 9, // p = 9
            TAG_M, 0x00, 0x04, 0, 0, 0, 1, TAG_DATA, 0x00, 0x00,
        ];
        let parsed = RequestSync::parse(&payload).unwrap();
        assert_eq!(parsed.p, 9);
    }

    #[test]
    fn unknown_tags_are_skipped() {
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[0x7F, 0x00, 0x02, 0xDE, 0xAD]);
        let request = stock_like();
        let mut out = [0u8; 64];
        let n = request.encode(&mut out).unwrap();
        payload.extend_from_slice(&out[..n]);
        let parsed = RequestSync::parse(&payload).unwrap();
        assert_eq!(parsed.p, request.p);
        assert_eq!(parsed.types, Some(&[0x03][..]));
    }

    #[test]
    fn trailing_partial_header_stops_cleanly() {
        let request = stock_like();
        let mut out = [0u8; 64];
        let n = request.encode(&mut out).unwrap();
        let mut payload: Vec<u8> = out[..n].to_vec();
        payload.push(0x7F); // one byte: too short for a 3-byte header
        let parsed = RequestSync::parse(&payload).unwrap();
        assert_eq!(parsed, request);
        payload.push(0x00); // two bytes: still a header remainder
        assert!(RequestSync::parse(&payload).is_ok());
    }

    #[test]
    fn two_byte_length_boundary() {
        // A value of exactly 65535 bytes fits the 2-byte length; 65536 does not.
        let data = std::vec![0xA5u8; u16::MAX as usize];
        let request = RequestSync {
            p: 1,
            m: 2,
            data: &data,
            ..stock_like()
        };
        // 65535 > MAX_ACCEPT_BYTES, so the cap fires first — that is upstream's rule too.
        let mut out = [0u8; 128];
        assert_eq!(
            request.encode(&mut out).unwrap_err(),
            Error::TooLong(TAG_DATA)
        );

        // The width boundary itself, checked through the shared writer.
        let mut out = [0u8; 3 + u16::MAX as usize];
        assert!(crate::tlv::write16(&mut out, 0, TAG_DATA, &data).is_ok());
        let too_big = std::vec![0u8; u16::MAX as usize + 1];
        assert_eq!(
            crate::tlv::write16(&mut out, 0, TAG_DATA, &too_big).unwrap_err(),
            crate::tlv::Error::BadLength(TAG_DATA)
        );
        // And a length of 0xFFFF that does not fit the buffer is a truncation, not an over-read.
        let header = [TAG_DATA, 0xFF, 0xFF, 0x00];
        assert_eq!(RequestSync::parse(&header).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn missing_or_invalid_required_fields_are_typed_errors() {
        // Nothing at all.
        assert_eq!(
            RequestSync::parse(&[]).unwrap_err(),
            Error::MissingField(TAG_P)
        );
        // p = 0 is out of range, m = 0 is out of range.
        let payload = [
            TAG_P, 0x00, 0x01, 0, TAG_M, 0x00, 0x04, 0, 0, 0, 1, TAG_DATA, 0x00, 0x00,
        ];
        assert_eq!(
            RequestSync::parse(&payload).unwrap_err(),
            Error::Malformed(TAG_P)
        );
        let payload = [
            TAG_P, 0x00, 0x01, 4, TAG_M, 0x00, 0x04, 0, 0, 0, 0, TAG_DATA, 0x00, 0x00,
        ];
        assert_eq!(
            RequestSync::parse(&payload).unwrap_err(),
            Error::Malformed(TAG_M)
        );
        // A p of 33 is past GCSFilter.maxP.
        let payload = [
            TAG_P, 0x00, 0x01, 33, TAG_M, 0x00, 0x04, 0, 0, 0, 1, TAG_DATA, 0x00, 0x00,
        ];
        assert_eq!(
            RequestSync::parse(&payload).unwrap_err(),
            Error::Malformed(TAG_P)
        );
    }

    #[test]
    fn type_flags_decode_little_endian_and_mask_unknown_bits() {
        let request = RequestSync {
            types: Some(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]),
            ..stock_like()
        };
        // Every bit set on the wire, but only bits 0..=10 name a type.
        assert_eq!(request.type_flags(), Some(KNOWN_TYPE_MASK));

        // .publicMessages = announce(bit 0) | message(bit 1) = 0x03, one byte, minimal.
        let mut encoded = [0u8; 8];
        assert_eq!(encode_type_flags(0x03, &mut encoded), 1);
        assert_eq!(&encoded[..1], &[0x03]);
        // Bit 8 (boardPost) is 1 << 8 = 256, which little-endian widens the field to two
        // bytes: 0x00 0x01.
        assert_eq!(encode_type_flags(1 << 8, &mut encoded), 2);
        assert_eq!(&encoded[..2], &[0x00, 0x01]);
        // A zero mask writes nothing, so the caller omits the TLV.
        assert_eq!(encode_type_flags(0, &mut encoded), 0);
        assert_eq!(encode_type_flags(1 << 40, &mut encoded), 0);
    }
}
