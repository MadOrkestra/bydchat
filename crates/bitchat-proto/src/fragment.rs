//! Fragmentation for payloads larger than one frame.
//!
//! Upstream (`Fragmentation.swift`) splits the **whole inner frame** — header included,
//! not just its payload — into chunks, and each fragment carries a thirteen-byte header:
//!
//! ```text
//! fragment_id(8) index(u16 BE) total(u16 BE) original_type(1) chunk(..)
//! ```
//!
//! Reassembly is "concatenate the chunks in index order", which yields a complete frame
//! that is then decoded normally. That is why the inner type has to be carried: the
//! fragment's own frame type is *fragment*, so the receiver cannot tell what it is
//! rebuilding until the last piece arrives.
//!
//! Two things the ESP32-C6 reference gets wrong and this port must not: it trusts `total`
//! when allocating, and it does not check that `index < total`. Both are validated here.

/// `fragment_id(8) + index(2) + total(2) + original_type(1)`.
pub const FRAGMENT_HEADER_LEN: usize = 13;
/// The fragment identifier is as wide as a peer ID on purpose: upstream fills it with
/// random bytes, but an ID-shaped value is easier to log alongside one.
pub const FRAGMENT_ID_LEN: usize = 8;
/// Our chunk size, not upstream's. iOS ships 469/500 bytes per fragment (482 when the
/// link limit is tighter) and Android 469; the *decoder* must therefore accept any chunk
/// size, which it does — only [`split`]'s caller picks one. 64 keeps whole fragments
/// inside one BLE notification's usable payload on this port, and the vectors use it.
pub const DEFAULT_CHUNK_SIZE: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// A fragment shorter than its own header.
    Truncated,
    /// `index >= total`, or `total == 0`: a set that can never be complete.
    BadIndex { index: u16, total: u16 },
    /// The destination slice cannot hold the fragment.
    BufferTooSmall,
}

impl From<Error> for crate::frame::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::Truncated => crate::frame::Error::TooShort,
            Error::BadIndex { .. } => crate::frame::Error::TruncatedPayload,
            Error::BufferTooSmall => crate::frame::Error::BufferTooSmall,
        }
    }
}

/// The frame type of every fragment envelope: `0x20` (upstream `MessageType.fragment`).
pub const TYPE_FRAGMENT: u8 = 0x20;

/// Write one fragment as a **complete `0x20` frame**, copying the envelope fields
/// (sender, recipient, timestamp, TTL) from `original`, the frame being fragmented.
///
/// A fragment sent as a bare 13-byte payload is not a frame at all: the peer's decoder
/// reads the first payload byte as the protocol version and drops it, so the set never
/// assembles. Upstream does the same thing — `makeFragmentPacket` builds a full
/// `BitchatPacket` of type `.fragment` with `recipientID: fragmentRecipient`
/// (`BLEOutboundFragmentPlanner.swift`), and a *directed* original keeps its recipient on
/// every fragment, which is what makes the reassembled frame still directed.
pub fn write_frame(
    out: &mut [u8],
    original: &crate::frame::Frame<'_>,
    id: &[u8; FRAGMENT_ID_LEN],
    index: u16,
    total: u16,
    chunk: &[u8],
) -> Result<usize, Error> {
    let mut payload = [0u8; FRAGMENT_HEADER_LEN + 512];
    let payload_len = write(&mut payload, id, index, total, original.kind, chunk)?;
    let frame = crate::frame::Frame {
        version: 1,
        kind: TYPE_FRAGMENT,
        ttl: original.ttl,
        timestamp: original.timestamp,
        flags: if original.recipient.is_some() {
            crate::frame::Flags::HAS_RECIPIENT
        } else {
            0
        },
        sender: original.sender,
        recipient: original.recipient,
        route: None,
        payload: &payload[..payload_len],
        signature: None,
        consumed: 0,
    };
    crate::frame::encode(&frame, out).map_err(|_| Error::BufferTooSmall)
}

/// One fragment's payload, borrowing the received buffer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fragment<'a> {
    pub id: &'a [u8],
    pub index: u16,
    pub total: u16,
    /// Frame type of the frame being reassembled.
    pub original_type: u8,
    pub chunk: &'a [u8],
}

/// Number of fragments needed for `len` bytes at `chunk_size` per chunk.
pub const fn count(len: usize, chunk_size: usize) -> usize {
    if len == 0 || chunk_size == 0 {
        return 0;
    }
    len.div_ceil(chunk_size)
}

/// Write fragment `index` of `total` into `out`, returning its length.
///
/// `chunk` must be the slice of the inner frame that belongs to this index; computing
/// that is the caller's job because only it knows the chunk size it promised.
pub fn write(
    out: &mut [u8],
    id: &[u8],
    index: u16,
    total: u16,
    original_type: u8,
    chunk: &[u8],
) -> Result<usize, Error> {
    if id.len() != FRAGMENT_ID_LEN {
        return Err(Error::Truncated);
    }
    let end = FRAGMENT_HEADER_LEN + chunk.len();
    if end > out.len() {
        return Err(Error::BufferTooSmall);
    }
    out[..FRAGMENT_ID_LEN].copy_from_slice(id);
    out[8..10].copy_from_slice(&index.to_be_bytes());
    out[10..12].copy_from_slice(&total.to_be_bytes());
    out[12] = original_type;
    out[FRAGMENT_HEADER_LEN..end].copy_from_slice(chunk);
    Ok(end)
}

/// Split `inner` into chunks of `chunk_size` bytes, calling `emit` per chunk.
///
/// A callback keeps the caller in charge of buffers: the firmware has a small pool and
/// wants to send each fragment as it is built rather than hold them all. The fragment ID
/// is not passed here because it is the caller's own constant — it supplies it to
/// [`write`] inside the callback.
pub fn split<'a, F>(inner: &'a [u8], chunk_size: usize, mut emit: F) -> Result<usize, Error>
where
    F: FnMut(u16, u16, &'a [u8]) -> Result<(), Error>,
{
    if chunk_size == 0 {
        return Err(Error::BadIndex { index: 0, total: 0 });
    }
    let total = count(inner.len(), chunk_size);
    if total > u16::MAX as usize {
        return Err(Error::BadIndex {
            index: 0,
            total: u16::MAX,
        });
    }
    for index in 0..total {
        let start = index * chunk_size;
        let end = core::cmp::min(start + chunk_size, inner.len());
        emit(index as u16, total as u16, &inner[start..end])?;
    }
    Ok(total)
}

pub fn parse(payload: &[u8]) -> Result<Fragment<'_>, Error> {
    if payload.len() < FRAGMENT_HEADER_LEN {
        return Err(Error::Truncated);
    }
    let index = u16::from_be_bytes([payload[8], payload[9]]);
    let total = u16::from_be_bytes([payload[10], payload[11]]);
    if total == 0 || index >= total {
        return Err(Error::BadIndex { index, total });
    }
    Ok(Fragment {
        id: &payload[..FRAGMENT_ID_LEN],
        index,
        total,
        original_type: payload[12],
        chunk: &payload[FRAGMENT_HEADER_LEN..],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    #[test]
    fn count_rounds_up() {
        assert_eq!(count(150, 64), 3);
        assert_eq!(count(128, 64), 2);
        assert_eq!(count(0, 64), 0);
        assert_eq!(count(10, 0), 0);
    }

    fn original_frame<'a>(
        sender: &'a [u8; 8],
        recipient: Option<&'a [u8; 8]>,
        kind: u8,
    ) -> crate::frame::Frame<'a> {
        crate::frame::Frame {
            version: 1,
            kind,
            ttl: 7,
            timestamp: 0x0102_0304_0506_0708,
            flags: if recipient.is_some() {
                crate::frame::Flags::HAS_RECIPIENT
            } else {
                0
            },
            sender,
            recipient: recipient.map(|r| &r[..]),
            route: None,
            payload: b"the inner frame bytes",
            signature: None,
            consumed: 0,
        }
    }

    #[test]
    fn write_frame_produces_a_decodable_fragment_frame_that_keeps_the_recipient() {
        let sender = [0xaa; 8];
        let recipient = [0xbb; 8];
        let original = original_frame(&sender, Some(&recipient), 0x10);
        let chunk = [0x5c; 40];

        let mut out = [0u8; 128];
        let len = write_frame(&mut out, &original, &ID, 1, 3, &chunk).unwrap();

        // It is a whole frame, not a bare payload: the first byte is the version.
        let frame = crate::frame::decode(&out[..len]).expect("fragment must decode as a frame");
        assert_eq!(frame.version, 1);
        assert_eq!(frame.kind, TYPE_FRAGMENT);
        assert_eq!(frame.sender, &sender);
        assert_eq!(frame.recipient, Some(&recipient[..]));
        assert_eq!(frame.timestamp, 0x0102_0304_0506_0708);
        assert_eq!(frame.ttl, 7);

        let fragment = parse(frame.payload).unwrap();
        assert_eq!(fragment.id, &ID);
        assert_eq!(fragment.index, 1);
        assert_eq!(fragment.total, 3);
        assert_eq!(fragment.original_type, 0x10);
        assert_eq!(fragment.chunk, &chunk);
    }

    #[test]
    fn write_frame_of_a_broadcast_original_has_no_recipient_flag() {
        let sender = [0xaa; 8];
        let original = original_frame(&sender, None, 0x02);
        let mut out = [0u8; 128];
        let len = write_frame(&mut out, &original, &ID, 0, 1, b"hi").unwrap();
        let frame = crate::frame::decode(&out[..len]).unwrap();
        assert_eq!(frame.recipient, None);
        assert!(!frame.has_recipient());
        let fragment = parse(frame.payload).unwrap();
        assert_eq!(fragment.original_type, 0x02);
    }

    #[test]
    fn split_then_parse_round_trips() {
        // 150 bytes at 64 per chunk: three fragments, so the last one is short.
        let mut inner = [0u8; 150];
        for (i, byte) in inner.iter_mut().enumerate() {
            *byte = i as u8;
        }

        let mut pieces = [[0u8; FRAGMENT_HEADER_LEN + 64]; 3];
        let mut lens = [0usize; 3];
        let total = split(&inner, 64, |index, total, chunk| {
            let n = write(&mut pieces[index as usize], &ID, index, total, 2, chunk)?;
            lens[index as usize] = n;
            Ok(())
        })
        .unwrap();
        assert_eq!(total, 3);

        let mut rebuilt = [0u8; 150];
        let mut offset = 0;
        for i in 0..3 {
            let fragment = parse(&pieces[i][..lens[i]]).unwrap();
            assert_eq!(fragment.id, &ID);
            assert_eq!(fragment.index as usize, i);
            assert_eq!(fragment.total, 3);
            assert_eq!(fragment.original_type, 2);
            assert_eq!(fragment.chunk.len(), lens[i] - FRAGMENT_HEADER_LEN);
            rebuilt[offset..offset + fragment.chunk.len()].copy_from_slice(fragment.chunk);
            offset += fragment.chunk.len();
        }
        assert_eq!(offset, inner.len());
        assert_eq!(rebuilt, inner, "reassembly must be byte-identical");
    }

    #[test]
    fn index_past_total_is_rejected() {
        let mut buf = [0u8; 32];
        let n = write(&mut buf, &ID, 3, 3, 2, &[0u8; 8]).unwrap();
        assert_eq!(
            parse(&buf[..n]).unwrap_err(),
            Error::BadIndex { index: 3, total: 3 }
        );
    }

    #[test]
    fn zero_total_is_rejected() {
        let mut buf = [0u8; 32];
        let n = write(&mut buf, &ID, 0, 0, 2, &[0u8; 8]).unwrap();
        assert_eq!(
            parse(&buf[..n]).unwrap_err(),
            Error::BadIndex { index: 0, total: 0 }
        );
    }

    #[test]
    fn short_payload_is_rejected() {
        assert_eq!(parse(&[0u8; 12]).unwrap_err(), Error::Truncated);
    }

    #[test]
    fn short_buffer_is_rejected() {
        let mut buf = [0u8; 16];
        assert_eq!(
            write(&mut buf, &ID, 0, 1, 2, &[0u8; 8]).unwrap_err(),
            Error::BufferTooSmall
        );
    }
}
