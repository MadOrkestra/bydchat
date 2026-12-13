//! The `courierEnvelope` frame payload (`MessageType.courierEnvelope`, 0x04).
//!
//! A courier envelope is store-and-forward mail: a mutual favourite physically carries an
//! encrypted message to a peer who is offline right now. Everything except the routing hint is
//! opaque to the courier, which is the point — see the type comment in upstream's
//! `localPackages/BitFoundation/Sources/BitFoundation/CourierEnvelope.swift`.
//!
//! Wire layout, from `CourierEnvelope.swift` at pinned commit `669d5ea1` (read 2026-12-13):
//! the TLV type enum at lines 48-54, `encode()` lines 77-102, `decode(_:)` lines 104-144, and
//! the shared `tag(1) length(2, big-endian) value` shape from `TLVCoding.swift:37-47`:
//!
//! ```text
//! 0x01 len(2) recipientTag   exactly 16 bytes, HMAC-derived rotating hint
//! 0x02 len(2) expiry         u64 big-endian, milliseconds since the epoch
//! 0x03 len(2) ciphertext     1..=16384 bytes, one-way Noise X seal
//! 0x04 len(2) copies         1 byte, omitted when 1 (carry-only)
//! 0x05 len(2) prekeyID       u32 big-endian, 4 bytes, omitted for a v1 static-key seal
//! ```
//!
//! Decode is stricter than the other 2-byte codecs in this crate, and deliberately so: upstream
//! calls `reader.next()` **without** `allowTrailingHeaderRemainder` (line 113), so a trailing
//! partial header is a hard failure, and every known tag has an exact width — a `0x01` that is
//! not 16 bytes, a `0x02` that is not 8, a `0x04` that is not 1, an empty `0x03`, a `0x03` over
//! 16 KiB — each returns nil for the whole envelope (lines 120-134). Unknown tags are skipped
//! (line 135-137) so an old client still carries a v2 envelope it cannot open.
//!
//! Two behaviours are reproduced rather than "improved":
//!
//! - **Duplicates are not rejected** — the later value overwrites the earlier one, as in
//!   upstream's decode. Refusing here would drop an envelope a stock peer accepts.
//! - **`copies` is clamped, not trusted.** Upstream's *constructor* clamps to 1..=8
//!   (`min(max(copies, 1), maxCopies)`, line 60) and `decode` builds through it, so a wire value
//!   of 0 or 200 parses as 1 or 8 — and re-encoding writes 1 (omitted) or 8. The 8-copy ceiling
//!   exists so a hostile envelope cannot turn the courier network into an amplifier.
//!
//! `expiry` is **milliseconds** — a seconds value makes every envelope read as long expired
//! and gets it dropped at deposit with nothing logged. That trap, among others, is why upstream
//! publishes golden vectors for this payload in `docs/courier-test-vectors.json`; the one
//! envelope TLV from that file is pinned in the tests below.

use crate::tlv::{Reader16, write16};

/// `MessageType.courierEnvelope` — the frame type this payload travels in.
pub const TYPE_COURIER_ENVELOPE: u8 = 0x04;

pub const TAG_RECIPIENT_TAG: u8 = 0x01;
pub const TAG_EXPIRY: u8 = 0x02;
pub const TAG_CIPHERTEXT: u8 = 0x03;
pub const TAG_COPIES: u8 = 0x04;
pub const TAG_PREKEY_ID: u8 = 0x05;

/// `CourierEnvelope.tagLength`.
pub const TAG_LEN: usize = 16;
/// `CourierEnvelope.maxCiphertextBytes` — couriered mail is text-sized, media is out of scope.
pub const MAX_CIPHERTEXT: usize = 16 * 1024;
/// `CourierEnvelope.maxCopies`.
pub const MAX_COPIES: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A TLV's length runs past the buffer, or a partial TLV header trails the payload —
    /// upstream's decode fails on the second case too (CourierEnvelope.swift:113).
    Truncated,
    /// One of the three required fields (`0x01`, `0x02`, `0x03`) is absent.
    MissingField(u8),
    /// A known field is present but not the width upstream requires.
    Malformed(u8),
    /// `0x03` is empty or over [`MAX_CIPHERTEXT`], or a value is too long for the 2-byte
    /// length on encode.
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

/// A parsed courier envelope. Everything borrows the payload.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Envelope<'a> {
    /// Rotating recipient hint, [`TAG_LEN`] bytes.
    pub recipient_tag: &'a [u8],
    /// Milliseconds since the epoch after which the envelope must be discarded.
    pub expiry: u64,
    /// Opaque one-way Noise X ciphertext.
    pub ciphertext: &'a [u8],
    /// Remaining copy budget, clamped to 1..=[`MAX_COPIES`] on decode.
    pub copies: u8,
    /// Seal-format discriminator: `None` is a v1 static-key seal, `Some(id)` a v2 prekey seal.
    pub prekey_id: Option<u32>,
}

impl<'a> Envelope<'a> {
    pub fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        let mut reader = Reader16::new(payload);
        let mut recipient_tag: Option<&[u8]> = None;
        let mut expiry: Option<u64> = None;
        let mut ciphertext: Option<&[u8]> = None;
        let mut copies: u8 = 1;
        let mut prekey_id: Option<u32> = None;

        // Strict: no trailing header remainder is tolerated, as upstream.
        while let Some((tag, value)) = reader.next(false)? {
            match tag {
                TAG_RECIPIENT_TAG => {
                    if value.len() != TAG_LEN {
                        return Err(Error::Malformed(tag));
                    }
                    recipient_tag = Some(value);
                }
                TAG_EXPIRY => {
                    if value.len() != 8 {
                        return Err(Error::Malformed(tag));
                    }
                    let mut bytes = [0u8; 8];
                    bytes.copy_from_slice(value);
                    expiry = Some(u64::from_be_bytes(bytes));
                }
                TAG_CIPHERTEXT => {
                    if value.is_empty() || value.len() > MAX_CIPHERTEXT {
                        return Err(Error::TooLong(tag));
                    }
                    ciphertext = Some(value);
                }
                TAG_COPIES => {
                    if value.len() != 1 {
                        return Err(Error::Malformed(tag));
                    }
                    // Clamped exactly where upstream clamps it: in the constructor the decode
                    // goes through, so 0 becomes 1 and 200 becomes 8.
                    copies = value[0].clamp(1, MAX_COPIES);
                }
                TAG_PREKEY_ID => {
                    if value.len() != 4 {
                        return Err(Error::Malformed(tag));
                    }
                    prekey_id = Some(u32::from_be_bytes([value[0], value[1], value[2], value[3]]));
                }
                // Unknown TLV: skipped, so a v2 envelope still travels through an old client.
                _ => {}
            }
        }

        Ok(Self {
            recipient_tag: recipient_tag.ok_or(Error::MissingField(TAG_RECIPIENT_TAG))?,
            expiry: expiry.ok_or(Error::MissingField(TAG_EXPIRY))?,
            ciphertext: ciphertext.ok_or(Error::MissingField(TAG_CIPHERTEXT))?,
            copies,
            prekey_id,
        })
    }

    /// `isExpired(at:)` (CourierEnvelope.swift:73-75): the envelope dies when the current
    /// millisecond timestamp reaches `expiry`.
    pub fn is_expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expiry
    }

    /// Serialise in upstream's order. `copies == 1` and a `None` prekey id are omitted, which
    /// is what keeps carry-only v1 envelopes byte-identical to the pre-spray format
    /// (CourierEnvelope.swift:89-99). The caps are enforced on the way out too, so this port
    /// cannot emit an envelope upstream would refuse.
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, Error> {
        if self.recipient_tag.len() != TAG_LEN {
            return Err(Error::Malformed(TAG_RECIPIENT_TAG));
        }
        if self.ciphertext.is_empty() || self.ciphertext.len() > MAX_CIPHERTEXT {
            return Err(Error::TooLong(TAG_CIPHERTEXT));
        }
        if self.copies == 0 {
            return Err(Error::Malformed(TAG_COPIES));
        }

        let mut offset = 0;
        offset = write16(out, offset, TAG_RECIPIENT_TAG, self.recipient_tag)?;
        offset = write16(out, offset, TAG_EXPIRY, &self.expiry.to_be_bytes())?;
        offset = write16(out, offset, TAG_CIPHERTEXT, self.ciphertext)?;
        if self.copies > 1 {
            offset = write16(out, offset, TAG_COPIES, &[self.copies])?;
        }
        if let Some(prekey_id) = self.prekey_id {
            offset = write16(out, offset, TAG_PREKEY_ID, &prekey_id.to_be_bytes())?;
        }
        Ok(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::format;
    use std::vec::Vec;

    const TAG: [u8; TAG_LEN] = [
        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E,
        0x0F,
    ];

    fn sample() -> Envelope<'static> {
        Envelope {
            recipient_tag: &TAG,
            expiry: 1_800_000_000_000,
            ciphertext: b"courier-vector-ciphertext-0001",
            copies: 4,
            prekey_id: Some(0x1122_3344),
        }
    }

    #[test]
    fn round_trips_byte_identical() {
        let envelope = sample();
        let mut out = [0u8; 128];
        let n = envelope.encode(&mut out).unwrap();
        // Pinned byte for byte, independently of the encoder above.
        let mut expected: Vec<u8> = Vec::new();
        expected.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x10]);
        expected.extend_from_slice(&TAG);
        expected.extend_from_slice(&[TAG_EXPIRY, 0x00, 0x08]);
        expected.extend_from_slice(&1_800_000_000_000u64.to_be_bytes());
        expected.extend_from_slice(&[TAG_CIPHERTEXT, 0x00, 0x1E]);
        expected.extend_from_slice(b"courier-vector-ciphertext-0001");
        expected.extend_from_slice(&[TAG_COPIES, 0x00, 0x01, 4]);
        expected.extend_from_slice(&[TAG_PREKEY_ID, 0x00, 0x04, 0x11, 0x22, 0x33, 0x44]);
        assert_eq!(&out[..n], &expected[..]);

        let parsed = Envelope::parse(&out[..n]).unwrap();
        assert_eq!(parsed, envelope);
        let mut again = [0u8; 128];
        let n2 = parsed.encode(&mut again).unwrap();
        assert_eq!(&again[..n2], &out[..n]);
    }

    /// The envelope TLV from upstream's published golden vectors,
    /// `docs/courier-test-vectors.json` → `envelopeTLV.encoded` (74 bytes) at commit
    /// `669d5ea1`. Pinned as bytes so the layout is checked against upstream's own encoder,
    /// not against this crate's.
    #[test]
    fn upstream_published_vector_parses_and_reencodes_byte_identical() {
        let hex = "010010000102030405060708090a0b0c0d0e0f\
                   020008000001a3185c5000\
                   03001e636f75726965722d766563746f722d636970686572746578742d30303031\
                   040001 04\
                   050004 11223344";
        let mut payload: Vec<u8> = Vec::with_capacity(74);
        let mut chars = hex.chars().filter(|c| !c.is_whitespace());
        while let (Some(hi), Some(lo)) = (chars.next(), chars.next()) {
            payload.push(u8::from_str_radix(&format!("{hi}{lo}"), 16).unwrap());
        }
        assert_eq!(payload.len(), 74, "the published vector is 74 bytes");

        let envelope = Envelope::parse(&payload).unwrap();
        assert_eq!(envelope.recipient_tag, &TAG[..]);
        assert_eq!(envelope.expiry, 1_800_000_000_000);
        assert_eq!(envelope.ciphertext, b"courier-vector-ciphertext-0001");
        assert_eq!(envelope.copies, 4);
        assert_eq!(envelope.prekey_id, Some(287_454_020)); // 0x11223344
        assert!(!envelope.is_expired(1_799_999_999_999));
        assert!(envelope.is_expired(1_800_000_000_000));

        let mut out = [0u8; 128];
        let n = envelope.encode(&mut out).unwrap();
        assert_eq!(&out[..n], &payload[..]);
    }

    #[test]
    fn truncation_is_rejected() {
        let envelope = sample();
        let mut out = [0u8; 128];
        let n = envelope.encode(&mut out).unwrap();
        for cut in 0..n {
            let _ = Envelope::parse(&out[..cut]);
        }
        // Losing the last byte of the ciphertext value.
        assert_eq!(
            Envelope::parse(&out[..n - 1]).unwrap_err(),
            Error::Truncated
        );
        // A trailing lone tag byte is a partial header, which upstream also refuses here.
        let mut payload: Vec<u8> = out[..n].to_vec();
        payload.push(0x7F);
        assert_eq!(Envelope::parse(&payload).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn length_running_past_the_buffer_is_rejected() {
        // 0x03 claims 16384 bytes, only four follow.
        let payload = [TAG_CIPHERTEXT, 0x40, 0x00, 1, 2, 3, 4];
        assert_eq!(Envelope::parse(&payload).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn empty_or_oversized_ciphertext_is_rejected() {
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x10]);
        payload.extend_from_slice(&TAG);
        payload.extend_from_slice(&[TAG_EXPIRY, 0x00, 0x08]);
        payload.extend_from_slice(&1u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_CIPHERTEXT, 0x00, 0x00]);
        assert_eq!(
            Envelope::parse(&payload).unwrap_err(),
            Error::TooLong(TAG_CIPHERTEXT)
        );

        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x10]);
        payload.extend_from_slice(&TAG);
        payload.extend_from_slice(&[TAG_EXPIRY, 0x00, 0x08]);
        payload.extend_from_slice(&1u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_CIPHERTEXT, 0x40, 0x01]); // 16385
        payload.extend(std::iter::repeat_n(0u8, MAX_CIPHERTEXT + 1));
        assert_eq!(
            Envelope::parse(&payload).unwrap_err(),
            Error::TooLong(TAG_CIPHERTEXT)
        );
    }

    #[test]
    fn wrong_width_known_fields_are_rejected() {
        let mut base: Vec<u8> = Vec::new();
        base.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x10]);
        base.extend_from_slice(&TAG);
        base.extend_from_slice(&[TAG_EXPIRY, 0x00, 0x04]); // four bytes, not eight
        base.extend_from_slice(&1u32.to_be_bytes());
        base.extend_from_slice(&[TAG_CIPHERTEXT, 0x00, 0x01, b'x']);
        assert_eq!(
            Envelope::parse(&base).unwrap_err(),
            Error::Malformed(TAG_EXPIRY)
        );

        // A 15-byte recipient tag.
        let mut base: Vec<u8> = Vec::new();
        base.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x0F]);
        base.extend_from_slice(&TAG[..15]);
        base.extend_from_slice(&[TAG_EXPIRY, 0x00, 0x08]);
        base.extend_from_slice(&1u64.to_be_bytes());
        base.extend_from_slice(&[TAG_CIPHERTEXT, 0x00, 0x01, b'x']);
        assert_eq!(
            Envelope::parse(&base).unwrap_err(),
            Error::Malformed(TAG_RECIPIENT_TAG)
        );
    }

    #[test]
    fn duplicate_tags_are_not_rejected_last_wins_like_upstream() {
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x10]);
        payload.extend_from_slice(&[0x11; TAG_LEN]);
        payload.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x10]);
        payload.extend_from_slice(&TAG);
        payload.extend_from_slice(&[TAG_EXPIRY, 0x00, 0x08]);
        payload.extend_from_slice(&1u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_CIPHERTEXT, 0x00, 0x01, b'x']);
        let envelope = Envelope::parse(&payload).unwrap();
        assert_eq!(envelope.recipient_tag, &TAG[..]);
    }

    #[test]
    fn unknown_tags_are_skipped() {
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[0x7F, 0x00, 0x02, 0xDE, 0xAD]);
        let envelope = sample();
        let mut out = [0u8; 128];
        let n = envelope.encode(&mut out).unwrap();
        payload.extend_from_slice(&out[..n]);
        let parsed = Envelope::parse(&payload).unwrap();
        assert_eq!(parsed.ciphertext, envelope.ciphertext);
    }

    #[test]
    fn copies_are_clamped_on_decode_and_omitted_when_one() {
        // Wire value 0 → the constructor clamps to 1 → the TLV is omitted on re-encode.
        let mut payload: Vec<u8> = Vec::new();
        payload.extend_from_slice(&[TAG_RECIPIENT_TAG, 0x00, 0x10]);
        payload.extend_from_slice(&TAG);
        payload.extend_from_slice(&[TAG_EXPIRY, 0x00, 0x08]);
        payload.extend_from_slice(&1u64.to_be_bytes());
        payload.extend_from_slice(&[TAG_CIPHERTEXT, 0x00, 0x01, b'x']);
        payload.extend_from_slice(&[TAG_COPIES, 0x00, 0x01, 0]);
        let envelope = Envelope::parse(&payload).unwrap();
        assert_eq!(envelope.copies, 1);
        let mut out = [0u8; 128];
        let n = envelope.encode(&mut out).unwrap();
        // 3 + 16 tag, 3 + 8 expiry, 3 + 1 ciphertext: no 0x04 TLV is present at all.
        assert_eq!(n, 3 + TAG_LEN + 3 + 8 + 3 + 1);
        assert_eq!(Envelope::parse(&out[..n]).unwrap().copies, 1);

        // Wire value 200 → clamped to 8.
        payload.truncate(payload.len() - 1);
        payload.push(200);
        let envelope = Envelope::parse(&payload).unwrap();
        assert_eq!(envelope.copies, MAX_COPIES);
    }

    #[test]
    fn two_byte_length_boundary() {
        // Exactly 65535 bytes of ciphertext fits the width but not the codec cap.
        let big = std::vec![0xA5u8; u16::MAX as usize];
        let envelope = Envelope {
            ciphertext: &big,
            ..sample()
        };
        let mut out = [0u8; 64];
        assert_eq!(
            envelope.encode(&mut out).unwrap_err(),
            Error::TooLong(TAG_CIPHERTEXT)
        );

        // The width boundary itself, through the shared writer.
        let mut out = [0u8; 3 + u16::MAX as usize];
        assert!(crate::tlv::write16(&mut out, 0, TAG_CIPHERTEXT, &big).is_ok());
        let too_big = std::vec![0u8; u16::MAX as usize + 1];
        assert_eq!(
            crate::tlv::write16(&mut out, 0, TAG_CIPHERTEXT, &too_big).unwrap_err(),
            crate::tlv::Error::BadLength(TAG_CIPHERTEXT)
        );
        // And a length of 0xFFFF that does not fit the buffer is a truncation, not an over-read.
        let header = [TAG_CIPHERTEXT, 0xFF, 0xFF, 0x00];
        assert_eq!(Envelope::parse(&header).unwrap_err(), Error::Truncated);
    }
}
