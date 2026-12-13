//! The frame header and its optional sections.
//!
//! Layout, read from upstream's `BinaryProtocol.swift` (2026-12-12) and re-checked
//! against the golden vectors:
//!
//! ```text
//! version(1) type(1) ttl(1) timestamp(8 BE) flags(1) payload_len(2 for v1, 4 for v2)
//! sender_id(8) [recipient_id(8)] [route: count(1) + count*8] payload(payload_len)
//! [signature(64)]
//! ```
//!
//! Flag bits: 0 = has recipient, 1 = has signature, 2 = payload compressed, 3 = has route
//! (v2 only), 4 = RSR. Unknown bits are preserved untouched: a frame we relay must come
//! out the far side byte-identical, so re-encoding may not "clean up" what we do not
//! understand.
//!
//! `IS_COMPRESSED` (bit 2) is the one flag this port treats asymmetrically, by decision
//! (`docs/STATUS.md` §4 decision 4, 2026-12-13): we **decode** compressed frames — a stock
//! peer sends them, and `inflate.rs` exists because the wire proved the question — but we
//! never **emit** the flag. A receiver has to accept uncompressed frames anyway, and a
//! DEFLATE compressor costs RAM we do not have on the CYD, so compression is receive-only here.

/// Header length for protocol version 1 (2-byte payload length field).
pub const V1_HEADER_LEN: usize = 14;
/// Header length for protocol version 2 (4-byte payload length field).
pub const V2_HEADER_LEN: usize = 16;
/// Sender and recipient identifiers are both this wide.
pub const ID_LEN: usize = 8;
/// Ed25519 signature.
pub const SIGNATURE_LEN: usize = 64;

/// Flag bits, named so the code below reads like the specification.
pub struct Flags;

impl Flags {
    pub const HAS_RECIPIENT: u8 = 0b0000_0001;
    pub const HAS_SIGNATURE: u8 = 0b0000_0010;
    pub const IS_COMPRESSED: u8 = 0b0000_0100;
    pub const HAS_ROUTE: u8 = 0b0000_1000;
    pub const IS_RSR: u8 = 0b0001_0000;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Fewer bytes than the fixed header requires.
    TooShort,
    /// Version other than 1 or 2. Upstream has no version 3, so this is a broken frame,
    /// not a future one.
    BadVersion(u8),
    /// Header claims a payload the buffer does not contain — the case the C reference
    /// firmware gets wrong (docs/research/04 §7).
    TruncatedPayload,
    /// Route flag set on a v1 frame, where the format has no route section.
    RouteOnV1,
    /// `payload_len` plus the sections already consumed overflows `usize`.
    LengthOverflow,
    /// The frame is longer than the caller's output buffer.
    BufferTooSmall,
    /// v1's payload length is 16 bits; a bigger payload needs v2 or fragmentation.
    PayloadTooLongForV1,
}

/// A decoded frame. Borrows the input: no copies, no allocator.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame<'a> {
    pub version: u8,
    pub kind: u8,
    pub ttl: u8,
    pub timestamp: u64,
    /// Raw flag byte, preserved on re-encode (including bits this port does not use).
    pub flags: u8,
    pub sender: &'a [u8],
    pub recipient: Option<&'a [u8]>,
    /// Route hops, `count * 8` bytes; only ever present on v2.
    pub route: Option<&'a [u8]>,
    pub payload: &'a [u8],
    pub signature: Option<&'a [u8]>,
    /// Bytes this frame occupies, i.e. where padding (if any) starts.
    pub consumed: usize,
}

impl<'a> Frame<'a> {
    pub fn has_recipient(&self) -> bool {
        self.flags & Flags::HAS_RECIPIENT != 0
    }

    pub fn is_compressed(&self) -> bool {
        self.flags & Flags::IS_COMPRESSED != 0
    }

    pub fn is_rsr(&self) -> bool {
        self.flags & Flags::IS_RSR != 0
    }

    pub fn header_len(&self) -> usize {
        if self.version == 1 {
            V1_HEADER_LEN
        } else {
            V2_HEADER_LEN
        }
    }

    /// Total length this frame encodes to.
    pub fn encoded_len(&self) -> usize {
        self.header_len()
            + ID_LEN
            + if self.recipient.is_some() { ID_LEN } else { 0 }
            + match self.route {
                Some(hops) => 1 + hops.len(),
                None => 0,
            }
            + self.payload.len()
            + if self.signature.is_some() {
                SIGNATURE_LEN
            } else {
                0
            }
    }
}

/// Parse one frame from `buf`.
///
/// Trailing bytes are allowed and reported through [`Frame::consumed`]: on the wire a frame
/// may be followed by PKCS#7 padding (see [`crate::padding`]), and the padding is not part
/// of the frame.
pub fn decode(buf: &[u8]) -> Result<Frame<'_>, Error> {
    if buf.len() < 3 {
        return Err(Error::TooShort);
    }
    let version = buf[0];
    let header_len = match version {
        1 => V1_HEADER_LEN,
        2 => V2_HEADER_LEN,
        other => return Err(Error::BadVersion(other)),
    };
    if buf.len() < header_len {
        return Err(Error::TooShort);
    }

    let kind = buf[1];
    let ttl = buf[2];
    let mut ts = [0u8; 8];
    ts.copy_from_slice(&buf[3..11]);
    let timestamp = u64::from_be_bytes(ts);
    let flags = buf[11];

    let payload_len = if version == 1 {
        u16::from_be_bytes([buf[12], buf[13]]) as usize
    } else {
        u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]) as usize
    };

    let mut offset = header_len;
    let sender = take(buf, &mut offset, ID_LEN)?;
    let recipient = if flags & Flags::HAS_RECIPIENT != 0 {
        Some(take(buf, &mut offset, ID_LEN)?)
    } else {
        None
    };

    let route = if flags & Flags::HAS_ROUTE != 0 {
        if version < 2 {
            return Err(Error::RouteOnV1);
        }
        let count = *buf.get(offset).ok_or(Error::TooShort)? as usize;
        offset += 1;
        Some(take(buf, &mut offset, count * ID_LEN)?)
    } else {
        None
    };

    // The rule: a length from the wire is checked against the buffer before slicing.
    let payload = take(buf, &mut offset, payload_len).map_err(|e| match e {
        Error::TooShort => Error::TruncatedPayload,
        other => other,
    })?;

    let signature = if flags & Flags::HAS_SIGNATURE != 0 {
        Some(take(buf, &mut offset, SIGNATURE_LEN)?)
    } else {
        None
    };

    Ok(Frame {
        version,
        kind,
        ttl,
        timestamp,
        flags,
        sender,
        recipient,
        route,
        payload,
        signature,
        consumed: offset,
    })
}

fn take<'a>(buf: &'a [u8], offset: &mut usize, len: usize) -> Result<&'a [u8], Error> {
    let end = offset.checked_add(len).ok_or(Error::LengthOverflow)?;
    if end > buf.len() {
        return Err(Error::TooShort);
    }
    let slice = &buf[*offset..end];
    *offset = end;
    Ok(slice)
}

/// Serialise `frame` into `out`, returning the number of bytes written.
///
/// Lengths are checked against `out` first, so this cannot write past the buffer.
pub fn encode(frame: &Frame<'_>, out: &mut [u8]) -> Result<usize, Error> {
    let header_len = frame.header_len();
    if frame.version == 1 && frame.payload.len() > u16::MAX as usize {
        return Err(Error::PayloadTooLongForV1);
    }
    let total = frame.encoded_len();
    if out.len() < total {
        return Err(Error::BufferTooSmall);
    }

    out[0] = frame.version;
    out[1] = frame.kind;
    out[2] = frame.ttl;
    out[3..11].copy_from_slice(&frame.timestamp.to_be_bytes());
    out[11] = frame.flags;
    if frame.version == 1 {
        out[12..14].copy_from_slice(&(frame.payload.len() as u16).to_be_bytes());
    } else {
        out[12..16].copy_from_slice(&(frame.payload.len() as u32).to_be_bytes());
    }

    let mut offset = header_len;
    out[offset..offset + ID_LEN].copy_from_slice(frame.sender);
    offset += ID_LEN;
    if let Some(recipient) = frame.recipient {
        out[offset..offset + ID_LEN].copy_from_slice(recipient);
        offset += ID_LEN;
    }
    if let Some(route) = frame.route {
        out[offset] = (route.len() / ID_LEN) as u8;
        offset += 1;
        out[offset..offset + route.len()].copy_from_slice(route);
        offset += route.len();
    }
    out[offset..offset + frame.payload.len()].copy_from_slice(frame.payload);
    offset += frame.payload.len();
    if let Some(signature) = frame.signature {
        out[offset..offset + SIGNATURE_LEN].copy_from_slice(signature);
        offset += SIGNATURE_LEN;
    }

    debug_assert_eq!(offset, total);
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENDER: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];

    fn minimal() -> Frame<'static> {
        Frame {
            version: 1,
            kind: 2,
            ttl: 7,
            timestamp: 1_764_460_800_000,
            flags: 0,
            sender: &SENDER,
            recipient: None,
            route: None,
            payload: b"hello mesh",
            signature: None,
            consumed: 0,
        }
    }

    #[test]
    fn round_trip_minimal_frame() {
        let frame = minimal();
        let mut out = [0u8; 64];
        let n = encode(&frame, &mut out).unwrap();
        assert_eq!(n, 32);
        let decoded = decode(&out[..n]).unwrap();
        assert_eq!(decoded.version, 1);
        assert_eq!(decoded.kind, 2);
        assert_eq!(decoded.ttl, 7);
        assert_eq!(decoded.timestamp, 1_764_460_800_000);
        assert_eq!(decoded.sender, SENDER);
        assert_eq!(decoded.payload, b"hello mesh");
        assert_eq!(decoded.consumed, n);
    }

    /// The rule that the C reference firmware breaks: a payload length larger than the
    /// buffer is an error, not a slice.
    #[test]
    fn lying_payload_length_is_rejected() {
        let frame = minimal();
        let mut out = [0u8; 64];
        let n = encode(&frame, &mut out).unwrap();
        // Claim 4095 bytes of payload in a 32-byte frame.
        out[12] = 0x0F;
        out[13] = 0xFF;
        assert_eq!(decode(&out[..n]).unwrap_err(), Error::TruncatedPayload);
    }

    #[test]
    fn truncated_input_is_rejected() {
        assert_eq!(decode(&[]).unwrap_err(), Error::TooShort);
        assert_eq!(decode(&[1, 2, 7]).unwrap_err(), Error::TooShort);
        let frame = minimal();
        let mut out = [0u8; 64];
        let n = encode(&frame, &mut out).unwrap();
        // Lop off the payload: header alone must not decode.
        assert_eq!(decode(&out[..n - 1]).unwrap_err(), Error::TruncatedPayload);
    }

    #[test]
    fn unknown_version_is_rejected() {
        assert_eq!(decode(&[3u8; 32]).unwrap_err(), Error::BadVersion(3));
    }

    #[test]
    fn route_flag_on_v1_is_rejected() {
        let frame = minimal();
        let mut out = [0u8; 64];
        let n = encode(&frame, &mut out).unwrap();
        out[11] = Flags::HAS_ROUTE;
        assert_eq!(decode(&out[..n]).unwrap_err(), Error::RouteOnV1);
    }

    #[test]
    fn unknown_flag_bits_survive_a_round_trip() {
        let mut frame = minimal();
        frame.flags = 0b1110_0000; // bits this port knows nothing about
        let mut out = [0u8; 64];
        let n = encode(&frame, &mut out).unwrap();
        let decoded = decode(&out[..n]).unwrap();
        assert_eq!(decoded.flags, 0b1110_0000);
        let mut again = [0u8; 64];
        let m = encode(&decoded, &mut again).unwrap();
        assert_eq!(&out[..n], &again[..m]);
    }

    #[test]
    fn recipient_and_signature_are_written_in_order() {
        let recipient = [0x99u8; 8];
        let signature = [0xAAu8; 64];
        let frame = Frame {
            flags: Flags::HAS_RECIPIENT | Flags::HAS_SIGNATURE,
            recipient: Some(&recipient),
            signature: Some(&signature),
            ..minimal()
        };
        let mut out = [0u8; 128];
        let n = encode(&frame, &mut out).unwrap();
        assert_eq!(n, 14 + 8 + 8 + 10 + 64);
        let decoded = decode(&out[..n]).unwrap();
        assert_eq!(decoded.recipient, Some(&recipient[..]));
        assert_eq!(decoded.signature, Some(&signature[..]));
        assert_eq!(decoded.payload, b"hello mesh");
    }

    #[test]
    fn output_buffer_bounds_are_respected() {
        let frame = minimal();
        let mut small = [0u8; 8];
        assert_eq!(
            encode(&frame, &mut small).unwrap_err(),
            Error::BufferTooSmall
        );
    }
}
