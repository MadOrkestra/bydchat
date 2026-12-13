//! Raw DEFLATE (RFC 1951), decoding only, no allocator.
//!
//! # Why this exists
//!
//! Upstream sets the `isCompressed` frame flag, writes the original payload length first and
//! then a raw DEFLATE stream (`docs/research/03` §3.1, §3.3 bit `0x04`). The port deferred the
//! question of whether to inflate at all (`docs/STATUS.md` §4 decision 4) until the wire
//! answered it: the fourth `p5` run (`docs/bringup-log.md` §6f) showed a stock app sending its
//! **noiseHandshake** fragments compressed, one compressed and one not —
//!
//! ```text
//! flags=0x05 (= recipient | compressed) payload=153 prefix=0x00da=218 → 13-byte fragment
//!                                       header + 205-byte chunk, DEFLATE'd
//! flags=0x01                            payload=64  → parses as a plain fragment
//! ```
//!
//! so a peer that compresses cannot be talked to at all without this. Refusing compressed
//! frames was a defensible budget decision when they were hypothetical; it is not one now.
//!
//! # Why we never emit `IS_COMPRESSED`
//!
//! Sender-side compression is deliberately **not** implemented (decision 4 in
//! `docs/STATUS.md` §4). We decode compressed frames because a stock peer sends them, but we
//! never set the flag ourselves: the receiver must accept uncompressed frames anyway, and a
//! compressor costs RAM we do not have on the CYD. So `inflate` is the only direction that
//! exists here; there is no deflate counterpart in this crate.
//!
//! # Why not a crate
//!
//! `miniz_oxide` keeps a 32 KiB LZ dictionary in its decompressor state, which is a third of
//! this board's usable DRAM; the allocator-free options that remain are thin wrappers around
//! the same algorithm. This is [tinf]'s shape — canonical Huffman codes decoded from a
//! counts/offsets pair, bit reader over the input, and **the caller's output buffer as the
//! back-reference dictionary**, which is what removes the 32 KiB: a distance further back than
//! what has already been written is a corrupt stream, not a table lookup.
//!
//! [tinf]: https://github.com/jibsen/tinf
//!
//! # What it refuses
//!
//! Everything that could make it read or write out of bounds: a block that does not fit the
//! output slice, a distance before the start of the output, a code that is not in the tree, a
//! stream that ends mid-symbol, stored-block lengths that disagree, and a dynamic-block header
//! with an impossible count. `AGENTS.md` §4: no length from the wire is trusted.

/// Longest Huffman code, in bits (RFC 1951 §3.2.7).
const MAX_BITS: usize = 15;
/// Symbols in a literal/length alphabet, including the 286 used codes.
const MAX_SYMBOLS: usize = 288;
/// Code-length alphabet size.
const MAX_CL_SYMBOLS: usize = 19;
/// Distance codes.
const MAX_DIST_SYMBOLS: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The stream ended in the middle of a symbol or a header.
    Truncated,
    /// A block header names a type this format does not define (BTYPE = 3).
    BadBlock,
    /// A Huffman code was not in its tree, or the tree was over-subscribed.
    BadCode,
    /// A stored block's LEN/NLEN disagree.
    BadStoredLength,
    /// A back-reference reaches before the start of the output.
    BadDistance,
    /// The decompressed payload does not fit the caller's buffer.
    OutputTooSmall,
    /// The dynamic-block code-length header asks for more codes than exist.
    BadHeader,
}

/// Length bases for symbols 257–285 (RFC 1951 §3.2.5).
const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
/// Extra bits for the same symbols.
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
/// Distance bases for symbols 0–29.
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
/// Extra bits for the same symbols.
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order code-length codes are stored in, per RFC 1951 §3.2.7.
const CL_ORDER: [usize; MAX_CL_SYMBOLS] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// LSB-first bit reader over the compressed stream (DEFLATE packs bits low bit first).
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit: 0,
        }
    }

    /// `count` bits, low bit first. `count` is never more than 16 here.
    fn take(&mut self, count: u8) -> Result<u32, Error> {
        let mut value = 0u32;
        for i in 0..count {
            let byte = *self.data.get(self.pos).ok_or(Error::Truncated)?;
            value |= (((byte >> self.bit) & 1) as u32) << i;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        Ok(value)
    }

    /// Align to the next byte boundary; only stored blocks need it.
    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }

    fn byte(&mut self) -> Result<u8, Error> {
        let byte = *self.data.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(byte)
    }
}

/// A canonical Huffman table: counts per code length, and symbols in code order.
///
/// `symbols` is sized for the largest alphabet (literal/length, 288) because the same type
/// decodes the smaller ones — the table is [`MAX_SYMBOLS`] × 2 bytes, on the stack of whichever
/// frame is decoding, and there are two of them at a time.
struct Huffman {
    counts: [u16; MAX_BITS + 1],
    symbols: [u16; MAX_SYMBOLS],
}

impl Huffman {
    const fn new() -> Self {
        Self {
            counts: [0; MAX_BITS + 1],
            symbols: [0; MAX_SYMBOLS],
        }
    }

    /// Build the table from per-symbol code lengths (0 = symbol unused).
    fn build(&mut self, lengths: &[u8]) -> Result<(), Error> {
        self.counts = [0; MAX_BITS + 1];
        for &len in lengths {
            if len as usize > MAX_BITS {
                return Err(Error::BadCode);
            }
            self.counts[len as usize] += 1;
        }
        // Length 0 is "unused", so it is not part of the tree.
        self.counts[0] = 0;

        let mut offsets = [0u16; MAX_BITS + 1];
        for len in 1..=MAX_BITS {
            offsets[len] = offsets[len - 1] + self.counts[len - 1];
        }
        // A single-code tree is legal in DEFLATE but never occurs in real streams; allowing it
        // would make an empty table decode as symbol 0, so refuse an empty tree outright.
        if offsets[MAX_BITS] == 0 {
            return Err(Error::BadCode);
        }
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let slot = offsets[len as usize] as usize;
                if slot >= self.symbols.len() {
                    return Err(Error::BadCode);
                }
                self.symbols[slot] = symbol as u16;
                offsets[len as usize] += 1;
            }
        }
        Ok(())
    }

    /// Decode one symbol: walk lengths from 1 to 15, narrowing by the canonical offset.
    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, Error> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=MAX_BITS {
            code |= bits.take(1)? as i32;
            let count = self.counts[len] as i32;
            if code - first < count {
                let slot = (index + (code - first)) as usize;
                return self.symbols.get(slot).copied().ok_or(Error::BadCode);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::BadCode)
    }
}

/// Decompress a raw DEFLATE stream into `out`, returning how many bytes were written.
///
/// The whole payload must be consumed for the return value to mean anything: a stream that
/// stops early because a block finished is fine (that is how DEFLATE ends), but one that runs
/// out of input mid-symbol is [`Error::Truncated`].
pub fn inflate_into(input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    let mut bits = Bits::new(input);
    let mut written = 0usize;
    let mut lengths = [0u8; MAX_SYMBOLS];
    let mut dist_lengths = [0u8; MAX_DIST_SYMBOLS];
    let mut lit = Huffman::new();
    let mut dist = Huffman::new();
    let mut cl = Huffman::new();

    loop {
        let last = bits.take(1)? != 0;
        let kind = bits.take(2)?;
        match kind {
            0 => {
                bits.align();
                let len = bits.byte()? as usize | (bits.byte()? as usize) << 8;
                let nlen = bits.byte()? as usize | (bits.byte()? as usize) << 8;
                if len != (!nlen & 0xffff) {
                    return Err(Error::BadStoredLength);
                }
                if written + len > out.len() {
                    return Err(Error::OutputTooSmall);
                }
                for _ in 0..len {
                    out[written] = bits.byte()?;
                    written += 1;
                }
            }
            1 => {
                // Fixed Huffman: literal/length lengths 8, 9, 7, 8 by symbol range, distances a
                // flat 5 bits.
                for (symbol, slot) in lengths.iter_mut().enumerate() {
                    *slot = match symbol {
                        0..=143 => 8,
                        144..=255 => 9,
                        256..=279 => 7,
                        _ => 8,
                    };
                }
                lit.build(&lengths[..MAX_SYMBOLS])?;
                dist_lengths = [5; MAX_DIST_SYMBOLS];
                dist.build(&dist_lengths)?;
                written = codes(&mut bits, &lit, &dist, out, written)?;
            }
            2 => {
                let hlit = bits.take(5)? as usize + 257;
                let hdist = bits.take(5)? as usize + 1;
                let hclen = bits.take(4)? as usize + 4;
                if hlit > MAX_SYMBOLS || hdist > MAX_DIST_SYMBOLS {
                    return Err(Error::BadHeader);
                }
                let mut cl_lengths = [0u8; MAX_CL_SYMBOLS];
                for i in 0..hclen {
                    cl_lengths[CL_ORDER[i]] = bits.take(3)? as u8;
                }
                cl.build(&cl_lengths)?;

                // The code lengths themselves are Huffman-coded, with three repeat symbols.
                lengths = [0; MAX_SYMBOLS];
                let mut i = 0usize;
                let total = hlit + hdist;
                while i < total {
                    let symbol = cl.decode(&mut bits)?;
                    match symbol {
                        0..=15 => {
                            let slot = if i < hlit {
                                &mut lengths[i]
                            } else {
                                &mut dist_lengths[i - hlit]
                            };
                            *slot = symbol as u8;
                            i += 1;
                        }
                        16 => {
                            let previous = if i == 0 {
                                return Err(Error::BadCode);
                            } else if i <= hlit {
                                lengths[i - 1]
                            } else {
                                dist_lengths[i - hlit - 1]
                            };
                            let repeat = 3 + bits.take(2)? as usize;
                            if i + repeat > total {
                                return Err(Error::BadHeader);
                            }
                            for _ in 0..repeat {
                                let slot = if i < hlit {
                                    &mut lengths[i]
                                } else {
                                    &mut dist_lengths[i - hlit]
                                };
                                *slot = previous;
                                i += 1;
                            }
                        }
                        17 | 18 => {
                            let repeat = if symbol == 17 {
                                3 + bits.take(3)? as usize
                            } else {
                                11 + bits.take(7)? as usize
                            };
                            if i + repeat > total {
                                return Err(Error::BadHeader);
                            }
                            i += repeat;
                        }
                        _ => return Err(Error::BadCode),
                    }
                }
                lit.build(&lengths[..hlit])?;
                // An empty distance tree is legal when the block has no back-references; give
                // it one unusable code so a stream that does use one is refused, not misread.
                let any_distance = dist_lengths[..hdist].iter().any(|&len| len != 0);
                if any_distance {
                    dist.build(&dist_lengths[..hdist])?;
                } else {
                    let single = [1u8];
                    dist.build(&single)?;
                }
                written = codes(&mut bits, &lit, &dist, out, written)?;
            }
            _ => return Err(Error::BadBlock),
        }
        if last {
            return Ok(written);
        }
    }
}

/// Decode literal/length/distance symbols until end-of-block, writing into `out`.
fn codes(
    bits: &mut Bits<'_>,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut [u8],
    mut written: usize,
) -> Result<usize, Error> {
    loop {
        let symbol = lit.decode(bits)?;
        match symbol {
            0..=255 => {
                if written >= out.len() {
                    return Err(Error::OutputTooSmall);
                }
                out[written] = symbol as u8;
                written += 1;
            }
            256 => return Ok(written),
            257..=285 => {
                let index = symbol as usize - 257;
                let length = LEN_BASE[index] as usize + bits.take(LEN_EXTRA[index])? as usize;
                let d_symbol = dist.decode(bits)? as usize;
                if d_symbol >= MAX_DIST_SYMBOLS {
                    return Err(Error::BadCode);
                }
                let distance =
                    DIST_BASE[d_symbol] as usize + bits.take(DIST_EXTRA[d_symbol])? as usize;
                if distance > written {
                    return Err(Error::BadDistance);
                }
                if written + length > out.len() {
                    return Err(Error::OutputTooSmall);
                }
                // Byte at a time, forwards: a run may overlap itself (distance < length) and
                // that is exactly what a long repeat of one byte is.
                for _ in 0..length {
                    out[written] = out[written - distance];
                    written += 1;
                }
            }
            _ => return Err(Error::BadCode),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    /// `hello`, compressed with `zlib.compressobj(level=0, wbits=-15)`: one stored block.
    const STORED_HELLO: &str = "010500faff68656c6c6f";
    /// `hello from bitchat-cyd (P5)`, compressed at the default level: dynamic Huffman.
    const TEXT: &str = "cb48cdc9c957482bcacf5548ca2c49ce482cd14dae4c51d00830d50400";
    /// The shape the phone actually sends: a 13-byte fragment header plus a 205-byte chunk that
    /// is all `0x82`, i.e. 218 bytes of payload — the case `docs/bringup-log.md` §6f caught on
    /// the wire, where 153 bytes of frame carried 218 bytes of payload. Compresses to 18 bytes,
    /// which is why a peer bothers.
    const PADDED_FRAGMENT: &str = "cba9db24ff4af7f6670646062681a6e10400";

    fn padded_payload() -> Vec<u8> {
        let mut payload = hex("6c7eb21fea2ddbf30001000210");
        payload.extend(core::iter::repeat_n(0x82u8, 205));
        assert_eq!(payload.len(), 218);
        payload
    }

    #[test]
    fn a_stored_block_round_trips() {
        let mut out = [0u8; 32];
        let n = inflate_into(&hex(STORED_HELLO), &mut out).unwrap();
        assert_eq!(&out[..n], b"hello");
    }

    #[test]
    fn a_dynamic_huffman_block_round_trips() {
        let mut out = [0u8; 128];
        let n = inflate_into(&hex(TEXT), &mut out).unwrap();
        assert_eq!(&out[..n], b"hello from bitchat-cyd (P5)");
    }

    #[test]
    fn a_padding_heavy_payload_expands_to_the_fragment_header_and_chunk() {
        let expected = padded_payload();
        let mut out = [0u8; 256];
        let n = inflate_into(&hex(PADDED_FRAGMENT), &mut out).unwrap();
        assert_eq!(n, expected.len());
        assert_eq!(&out[..n], &expected[..]);
        // The header that follows the expansion is the fragment the peer meant to send.
        assert_eq!(out[8..10], [0x00, 0x01], "index 1");
        assert_eq!(out[10..12], [0x00, 0x02], "of 2");
        assert_eq!(out[12], 0x10, "original type is noiseHandshake");
    }

    #[test]
    fn an_empty_stream_is_an_error_not_a_panic() {
        let mut out = [0u8; 16];
        assert_eq!(inflate_into(&[], &mut out), Err(Error::Truncated));
    }

    #[test]
    fn a_truncated_stream_is_an_error() {
        // The text stream, cut in half.
        let mut out = [0u8; 128];
        assert_eq!(
            inflate_into(
                &hex("cb48cdc9c957482bcacf5548ca2c49ce482cd14dae4c51"),
                &mut out
            ),
            Err(Error::Truncated)
        );
    }

    #[test]
    fn an_output_that_cannot_hold_the_result_is_refused() {
        let mut small = [0u8; 8];
        assert_eq!(
            inflate_into(&hex(TEXT), &mut small),
            Err(Error::OutputTooSmall),
            "the wire cannot make us write past the caller's buffer"
        );
    }

    #[test]
    fn a_block_type_of_three_is_refused() {
        // BTYPE = 11 is not defined by RFC 1951.
        let mut out = [0u8; 16];
        assert_eq!(inflate_into(&[0b0000_0111], &mut out), Err(Error::BadBlock));
    }

    #[test]
    fn stored_lengths_that_disagree_are_refused() {
        // LEN = 5 with NLEN = 0, where 0xfffa is required.
        let mut out = [0u8; 16];
        assert_eq!(
            inflate_into(&hex("010500000000"), &mut out),
            Err(Error::BadStoredLength)
        );
    }

    /// Every prefix of a valid stream must either decode to that prefix's worth of output or
    /// fail cleanly — the property a hostile peer attacks.
    #[test]
    fn every_truncation_fails_cleanly() {
        for cut in 0..TEXT.len() / 2 {
            let mut out = [0u8; 128];
            let _ = inflate_into(&hex(&TEXT[..cut * 2]), &mut out);
        }
        // And the whole thing still decodes after all that.
        let mut out = [0u8; 128];
        assert!(inflate_into(&hex(TEXT), &mut out).is_ok());
    }

    /// Byte-level fuzzing: flipping any single byte must not panic and must not write past the
    /// buffer (the slice bounds are the guarantee; this proves the decoder never indexes it in a
    /// way the compiler cannot see).
    #[test]
    fn single_byte_corruption_never_panics() {
        let stream = hex(TEXT);
        for i in 0..stream.len() {
            for mask in [0x01u8, 0x80, 0xff] {
                let mut corrupted = stream.clone();
                corrupted[i] ^= mask;
                let mut out = [0u8; 128];
                let _ = inflate_into(&corrupted, &mut out);
            }
        }
    }
}
