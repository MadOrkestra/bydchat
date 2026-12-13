//! The bytes a sender signs, and the bytes a verifier must accept.
//!
//! From `BitchatPacket.swift` (2026-12-12):
//!
//! * the signed form has **TTL = 0** (TTL is decremented by every relay, so it cannot be
//!   part of the signature),
//! * the **signature is absent** and its flag bit cleared,
//! * the **RSR flag is cleared** (it is set per relay, not by the author),
//! * everything else — version, type, timestamp, flags, sender, recipient, route hops and
//!   the payload **exactly as received** — is included,
//! * the result is padded to the *signing* bucket (`[256, 512, 1024, 2048]`, `len + 16`
//!   rule), not the 256-byte wire stride.
//!
//! Two traps live here, both of which only fail against a real peer:
//!
//! 1. "payload exactly as received" means the compressed bytes when the frame arrived
//!    compressed. Re-inflating and re-deflating produces a different (equally valid)
//!    deflate stream and therefore a different signature.
//! 2. iOS 2.0.0 and 2.1.0 signed the *wire*-padded form when the two bucket sizes landed
//!    on the same length. A verifier must accept both forms; that is what
//!    [`verification_preimages`] is for.

use crate::frame::{self, Error as FrameError, Flags, Frame};
use crate::padding::{self, Error as PaddingError};

/// Upstream's signing-bucket maximum; a preimage never needs more than this.
pub const MAX_PREIMAGE_LEN: usize = 2048;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    Frame(FrameError),
    Padding(PaddingError),
    /// The frame is longer than a signing bucket can hold (it would be fragmented instead).
    TooLong,
}

impl From<FrameError> for Error {
    fn from(e: FrameError) -> Self {
        Error::Frame(e)
    }
}

impl From<PaddingError> for Error {
    fn from(e: PaddingError) -> Self {
        Error::Padding(e)
    }
}

/// The canonical preimage: TTL zeroed, signature and RSR bit removed, padded to the
/// signing bucket. This is what we sign and what we accept first.
pub fn preimage(frame: &Frame<'_>, out: &mut [u8]) -> Result<usize, Error> {
    let unsigned = unsigned_frame(frame);
    let written = frame::encode(&unsigned, out)?;
    pad_in_place(out, written, padding::signing_block_size(written))
}

/// The form iOS 2.0.0/2.1.0 signed: the same unsigned frame padded to the **wire** bucket.
///
/// Only meaningful when it differs from [`preimage`]'s output; callers should compare the
/// two lengths and skip the duplicate.
pub fn wire_padded_preimage(frame: &Frame<'_>, out: &mut [u8]) -> Result<usize, Error> {
    let unsigned = unsigned_frame(frame);
    let written = frame::encode(&unsigned, out)?;
    pad_in_place(out, written, padding::wire_block_size(written))
}

/// The canonical preimage alone, into `out` (at least [`MAX_PREIMAGE_LEN`] bytes).
///
/// This is [`preimage`], named for the verifier's point of view: a verifier that owns **one**
/// scratch buffer checks this form first and only rebuilds when it fails, which is half the
/// stack of [`verification_preimages`] and matters on a 37 KB task stack
/// (`docs/bringup-log.md` §6l).
pub fn canonical_preimage(frame: &Frame<'_>, out: &mut [u8]) -> Result<usize, Error> {
    preimage(frame, out)
}

/// The legacy (wire-padded) preimage, or `None` when both buckets give the same bytes.
///
/// The decision needs no scratch: it compares the two bucket ladders at the unsigned length,
/// which is what the caller would otherwise compute by building the canonical form first.
pub fn legacy_preimage(frame: &Frame<'_>, out: &mut [u8]) -> Result<Option<usize>, Error> {
    let unsigned_len = unsigned_frame(frame).encoded_len();
    if padding::wire_block_size(unsigned_len) == padding::signing_block_size(unsigned_len) {
        return Ok(None);
    }
    wire_padded_preimage(frame, out).map(Some)
}

/// Both preimages a verifier must accept, without duplicating the work when they coincide.
///
/// Returns the number of preimages written (1 or 2); `first` and `second` receive their
/// lengths, and `second` is only filled when the two forms differ.
pub fn verification_preimages(
    frame: &Frame<'_>,
    first: &mut [u8],
    second: &mut [u8],
) -> Result<(usize, Option<usize>), Error> {
    let canonical = canonical_preimage(frame, first)?;
    // The wire-padded form only exists when the two bucket sizes disagree.
    match legacy_preimage(frame, second)? {
        None => Ok((canonical, None)),
        Some(len) => Ok((canonical, Some(len))),
    }
}

/// The frame as the author signed it: no signature, no RSR, TTL 0. Borrows everything else.
fn unsigned_frame<'a>(frame: &Frame<'a>) -> Frame<'a> {
    Frame {
        version: frame.version,
        kind: frame.kind,
        ttl: 0,
        timestamp: frame.timestamp,
        // Clearing these two bits is what stops `encode` from writing a signature section
        // and what keeps a relayed frame's RSR flag out of the hash.
        flags: frame.flags & !(Flags::HAS_SIGNATURE | Flags::IS_RSR),
        sender: frame.sender,
        recipient: frame.recipient,
        route: frame.route,
        payload: frame.payload,
        signature: None,
        consumed: frame.consumed,
    }
}

/// Write PKCS#7 padding over `buf[written..target]`, in place.
///
/// When the pad would exceed 255 bytes there is no way to express it in a single byte, and
/// upstream's `MessagePadding.padInPlace` **silently leaves the data unpadded** in that
/// case. That is not an edge case to tidy away: it is what produced the signatures real
/// peers verify. Concretely, a 252-byte unsigned frame asks for the 512 signing bucket,
/// would need 260 pad bytes, and therefore signs at 252 bytes — while its wire form is
/// padded to 256. Reproducing the refusal is the only way to agree with those signatures.
fn pad_in_place(buf: &mut [u8], written: usize, target: usize) -> Result<usize, Error> {
    if target > MAX_PREIMAGE_LEN {
        return Err(Error::TooLong);
    }
    if target <= written {
        return Ok(written);
    }
    let needed = target - written;
    if needed > 255 {
        return Ok(written);
    }
    if buf.len() < target {
        return Err(Error::Frame(FrameError::BufferTooSmall));
    }
    for byte in &mut buf[written..target] {
        *byte = needed as u8;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENDER: [u8; 8] = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    const SIG: [u8; 64] = [0xAB; 64];

    fn frame<'a>(payload: &'a [u8]) -> Frame<'a> {
        Frame {
            version: 1,
            kind: 0x02,
            ttl: 5,
            timestamp: 1_764_460_800_000,
            flags: Flags::HAS_SIGNATURE | Flags::IS_COMPRESSED,
            sender: &SENDER,
            recipient: None,
            route: None,
            payload,
            signature: Some(&SIG),
            consumed: 0,
        }
    }

    #[test]
    fn preimage_zeroes_ttl_and_drops_the_signature() {
        let payload = [0xAA; 32];
        let mut out = [0u8; 512];
        let n = preimage(&frame(&payload), &mut out).unwrap();

        assert_eq!(out[0], 1, "version");
        assert_eq!(out[1], 0x02, "type");
        assert_eq!(out[2], 0, "ttl must be zero");
        assert_eq!(
            out[11],
            Flags::IS_COMPRESSED,
            "signature and RSR bits cleared"
        );
        assert_eq!(&out[22..22 + 32], &payload, "payload as received");
        // 256 is the first signing bucket that fits 22 + 32 bytes, so the pad is 202.
        assert_eq!(n, 256);
        assert_eq!(out[n - 1], (256 - 54) as u8, "pad byte equals pad count");
        assert_eq!(padding::unpadded_len(&out[..n]).unwrap(), 54);
    }

    #[test]
    fn wire_padded_form_differs_when_buckets_disagree() {
        // 22 + 100 = 122 bytes: signing bucket 256 (122 + 16 <= 256), wire bucket 256 too,
        // so the two forms coincide here.
        let payload = [0x5A; 100];
        let mut canonical = [0u8; 2048];
        let mut wire = [0u8; 2048];
        let a = preimage(&frame(&payload), &mut canonical).unwrap();
        let b = wire_padded_preimage(&frame(&payload), &mut wire).unwrap();
        assert_eq!(a, b);
        assert_eq!(canonical[..a], wire[..b]);

        // 22 + 230 = 252 bytes: the signing rule wants 252 + 16 = 268, so it picks the 512
        // bucket, which would need 260 pad bytes — impossible, and upstream then leaves the
        // preimage unpadded at 252. The wire stride, meanwhile, pads it to 256. So the two
        // preimages differ here, and this is the only range where a verifier needs both.
        let payload = [0x5A; 230];
        let canonical_len = preimage(&frame(&payload), &mut canonical).unwrap();
        let wire_len = wire_padded_preimage(&frame(&payload), &mut wire).unwrap();
        assert_eq!(
            canonical_len, 252,
            "an impossible pad means no padding at all"
        );
        assert_eq!(wire_len, 256, "the wire form is still a 256 stride");

        let mut second = [0u8; 2048];
        let (first_len, second_len) =
            verification_preimages(&frame(&payload), &mut canonical, &mut second).unwrap();
        assert_eq!(first_len, 252);
        assert_eq!(second_len, Some(256));
    }

    #[test]
    fn small_frame_reports_a_single_preimage() {
        let payload = [0x01; 10];
        let mut a = [0u8; 2048];
        let mut b = [0u8; 2048];
        let (first, second) = verification_preimages(&frame(&payload), &mut a, &mut b).unwrap();
        assert_eq!(first, 256);
        assert_eq!(second, None);
    }
}
