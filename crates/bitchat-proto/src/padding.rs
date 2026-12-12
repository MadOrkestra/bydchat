//! Length hiding: PKCS#7-style padding on a 256-byte bucket stride.
//!
//! Transcribed from upstream's `MessagePadding.swift` (2026-12-12):
//!
//! * every pad byte equals the pad length (1...=255), which `unpad` verifies;
//! * wire buckets are `[256, 512, 768, 1024, 1280, 1536, 1792, 2048]` — a 256-byte stride,
//!   so a frame of 1...2048 bytes needs 0...255 bytes of padding and never lands unpadded
//!   at a bucket edge;
//! * the **signing** preimage uses the older rule (`[256, 512, 1024, 2048]` chosen so that
//!   `len + 16` fits), because iOS 1.x and Android still sign and verify with it. Getting
//!   this wrong does not fail locally — it fails against a real peer.
//!
//! Only Noise frames are padded upstream; that policy lives in the transport layer, not
//! here. This module is the mechanism.

/// Buckets for the wire (256-byte stride).
pub const WIRE_BLOCKS: [usize; 8] = [256, 512, 768, 1024, 1280, 1536, 1792, 2048];
/// Buckets for the Ed25519 signing preimage (pre-stride rule).
pub const SIGNING_BLOCKS: [usize; 4] = [256, 512, 1024, 2048];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The destination slice is smaller than the padded length.
    BufferTooSmall,
    /// The buffer does not end in valid PKCS#7 padding.
    BadPadding,
    /// Padding longer than 255 bytes cannot be expressed in a single pad byte.
    TooMuchPadding,
}

/// Smallest wire bucket that holds `len`, or `len` itself when it exceeds every bucket
/// (such frames are fragmented rather than padded).
pub fn wire_block_size(len: usize) -> usize {
    for block in WIRE_BLOCKS {
        if len <= block {
            return block;
        }
    }
    len
}

/// Smallest signing bucket for a `len`-byte preimage, using the `len + 16` rule.
pub fn signing_block_size(len: usize) -> usize {
    let wanted = len.saturating_add(16);
    for block in SIGNING_BLOCKS {
        if wanted <= block {
            return block;
        }
    }
    len
}

/// Number of pad bytes `len` needs to reach its wire bucket.
pub fn wire_padding_needed(len: usize) -> usize {
    wire_block_size(len).saturating_sub(len)
}

/// Write `input` padded to `target_len` into `out`, returning the total length.
///
/// `target_len <= input.len()` copies nothing extra and returns `input.len()` unchanged —
/// matching upstream, which only pads when the target is larger.
pub fn pad(input: &[u8], target_len: usize, out: &mut [u8]) -> Result<usize, Error> {
    if target_len <= input.len() {
        if out.len() < input.len() {
            return Err(Error::BufferTooSmall);
        }
        out[..input.len()].copy_from_slice(input);
        return Ok(input.len());
    }
    let needed = target_len - input.len();
    if needed > 255 {
        return Err(Error::TooMuchPadding);
    }
    if out.len() < target_len {
        return Err(Error::BufferTooSmall);
    }
    out[..input.len()].copy_from_slice(input);
    for byte in &mut out[input.len()..target_len] {
        *byte = needed as u8;
    }
    Ok(target_len)
}

/// Length of `buf` once valid PKCS#7 padding is removed.
///
/// A buffer without valid padding is reported as an error rather than silently accepted: a
/// relay that guesses here would corrupt the payload it forwards.
pub fn unpadded_len(buf: &[u8]) -> Result<usize, Error> {
    let Some((&last, _)) = buf.split_last() else {
        return Err(Error::BadPadding);
    };
    let padding = last as usize;
    if padding == 0 || padding > buf.len() {
        return Err(Error::BadPadding);
    }
    let start = buf.len() - padding;
    if buf[start..].iter().any(|&b| b != last) {
        return Err(Error::BadPadding);
    }
    Ok(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_buckets_follow_the_256_stride() {
        // Values from upstream's golden vector table (padding.wireBlockSizes).
        for (input, expected) in [
            (1usize, 256usize),
            (200, 256),
            (240, 256),
            (241, 256),
            (256, 256),
            (257, 512),
            (512, 512),
            (600, 768),
            (768, 768),
            (900, 1024),
            (1024, 1024),
            (1800, 2048),
            (2048, 2048),
            (2100, 2100),
        ] {
            assert_eq!(wire_block_size(input), expected, "input {input}");
        }
    }

    #[test]
    fn signing_buckets_follow_the_legacy_rule() {
        // Values from upstream's golden vector table (padding.signingBlockSizes).
        for (input, expected) in [
            (200usize, 256usize),
            (240, 256),
            (241, 512),
            (256, 512),
            (300, 512),
            (497, 1024),
            (600, 1024),
            (768, 1024),
            (900, 1024),
            (1009, 2048),
            (1100, 2048),
            (1500, 2048),
            (1800, 2048),
            (2040, 2040),
            (2100, 2100),
        ] {
            assert_eq!(signing_block_size(input), expected, "input {input}");
        }
    }

    #[test]
    fn no_bucket_needs_more_than_a_byte_of_padding() {
        // This is why the stride is 256: a pad length must fit one byte.
        for len in 1..=2048usize {
            assert!(wire_padding_needed(len) <= 255, "len {len}");
        }
    }

    #[test]
    fn pkcs7_samples_from_the_vectors() {
        let mut out = [0u8; 16];
        let n = pad(&[0x01, 0x02, 0x03], 8, &mut out).unwrap();
        assert_eq!(&out[..n], &[0x01, 0x02, 0x03, 0x05, 0x05, 0x05, 0x05, 0x05]);

        // target <= input: unchanged, exactly as upstream does.
        let n = pad(&[0xAA, 0xBB, 0xCC, 0xDD], 4, &mut out).unwrap();
        assert_eq!(&out[..n], &[0xAA, 0xBB, 0xCC, 0xDD]);
    }

    #[test]
    fn unpad_round_trips_and_rejects_lies() {
        let mut out = [0u8; 16];
        let n = pad(b"hello", 16, &mut out).unwrap();
        assert_eq!(unpadded_len(&out[..n]).unwrap(), 5);

        // A pad byte that disagrees with the others: the length marker (11) is at the
        // end, so an inner byte must match it. Corrupting the *last* byte would instead
        // describe a different, valid padding — that is why unpadding verifies every byte.
        let mut broken = out;
        broken[10] = 0x02;
        assert_eq!(unpadded_len(&broken[..n]).unwrap_err(), Error::BadPadding);
        // And the ceiling: overwriting the marker reinterprets the buffer, it does not
        // become an error.
        let mut remarkered = out;
        remarkered[15] = 0x01;
        assert_eq!(unpadded_len(&remarkered[..n]).unwrap(), 15);

        // Pad length zero is not valid padding.
        assert_eq!(unpadded_len(&[0x00]).unwrap_err(), Error::BadPadding);
        // Pad length longer than the buffer.
        assert_eq!(unpadded_len(&[0xFF]).unwrap_err(), Error::BadPadding);
        assert_eq!(unpadded_len(&[]).unwrap_err(), Error::BadPadding);
    }
}
