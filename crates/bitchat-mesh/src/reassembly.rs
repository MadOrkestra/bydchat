//! Putting fragments back together — the place where a hostile peer would try to make you
//! allocate.
//!
//! Upstream bounds reassembly at 128 concurrent assemblies, 30 s and 1 MiB. This board has
//! 512 KB of DRAM and no PSRAM, so the bounds here are deliberately smaller and — more
//! importantly — *static*: every slot owns a fixed buffer, so a peer cannot make the node
//! grow by claiming a big frame. The claim is checked against the buffer before anything
//! is written (AGENTS.md §4: never trust a length from the wire).
//!
//! A fragment carries `id(8) index(u16 BE) total(u16 BE) original_type(1) chunk`. Two rules
//! the ESP32-C6 reference firmware gets wrong and this does not: `index < total` is
//! required, and the total assembled size is bounded by the buffer rather than by `total`.

use bitchat_proto::fragment;

/// Concurrent assemblies. Upstream allows 128; this is 8, and the number is not arbitrary:
/// a stock app sends a whole *wave* of first fragments and only then the wave of second
/// fragments (observed on the wire, `docs/bringup-log.md` §6z — 35 `index: 0` notifications in a
/// row, then the matching `index: 1`s), and each set's slot must survive the first wave or
/// its second half is dropped (a later fragment for an unknown ID never evicts, `accept`).
/// The app re-sends queued messages with fresh fragment IDs each round, so completing the
/// newest few copies of a set at the tail of a wave is enough. Eight also keeps
/// `MAX_CONCURRENT × MAX_FRAME` at the size the node's stack budget allows (loopback test).
pub const MAX_CONCURRENT: usize = 8;
/// Largest frame that can be reassembled here. Above this the frame has to be rejected:
/// there is no allocator to grow into.
///
/// 512: a frame arrives one notification at a time (248 value bytes at ATT MTU 251) and is
/// fragmented precisely because it does not fit one, so the reassembled whole is larger than
/// any single write — but this board's GATT value is 512 bytes and the DRAM budget is hard
/// (`.bss` and the main stack share one region, `firmware/src/bin/p5.rs` HEAP_BYTES comment),
/// so 512 covers a full-size text message and anything larger is `Error::TooLarge`, logged.
/// The ceiling is not free — every slot owns `MAX_FRAME` bytes of `.bss` on a board with no
/// PSRAM (and, on the first `p5` boot, a `.bss` large enough to make the node's own
/// construction overflow the stack).
pub const MAX_FRAME: usize = 512;
/// Fragments one assembly may have. 512 / 64 = 8, so this matches the buffer at our own
/// chunk size and still bounds the bookkeeping: a peer using 205-byte chunks (the phone's,
/// at our MTU) needs three.
pub const MAX_FRAGMENTS: usize = MAX_FRAME / 64;
/// Assemblies older than this are dropped. Upstream: 30 s.
pub const TIMEOUT_MS: u64 = 30_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The fragment is shorter than its own header.
    Truncated,
    /// `index >= total` or `total == 0`: a set that can never complete.
    BadIndex,
    /// More fragments than [`MAX_FRAGMENTS`], or a chunk that overruns the buffer.
    TooLarge,
    /// Reserved: a slot is always reclaimable now, so this is never returned (kept so the
    /// error type stays exhaustive for callers matching on it).
    Busy,
    /// The set completed, but what it rebuilt is itself a fragment frame: `docs/research/03`
    /// §3.5, one level of reassembly and never two.
    Nested,
}

#[derive(Clone, Copy)]
struct Slot {
    id: [u8; fragment::FRAGMENT_ID_LEN],
    total: u16,
    kind: u8,
    /// Bytes appended so far. Chunks are appended in arrival order and compacted into
    /// index order only when the set completes, because a fragment's chunk length is not
    /// known until it arrives (iOS sends 469-byte chunks, our own sender 64).
    written: usize,
    /// Where each index's chunk landed in `data`, and how long it was.
    offsets: [u16; MAX_FRAGMENTS],
    lens: [u16; MAX_FRAGMENTS],
    /// Which indices have arrived, so an out-of-order or repeated fragment is handled.
    got: [bool; MAX_FRAGMENTS],
    received: u16,
    started_ms: u64,
    data: [u8; MAX_FRAME],
}

impl Slot {
    const fn empty() -> Self {
        Self {
            id: [0; fragment::FRAGMENT_ID_LEN],
            total: 0,
            kind: 0,
            written: 0,
            offsets: [0; MAX_FRAGMENTS],
            lens: [0; MAX_FRAGMENTS],
            got: [false; MAX_FRAGMENTS],
            received: 0,
            started_ms: 0,
            data: [0; MAX_FRAME],
        }
    }
}

/// The completed frame, copied out for the caller.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Complete {
    /// The frame type the sender claims this reassembles to.
    pub kind: u8,
    pub len: usize,
}

pub struct Reassembler {
    slots: [Slot; MAX_CONCURRENT],
    used: [bool; MAX_CONCURRENT],
    /// Fragments that were duplicates, for the log: a peer stuck in a resend loop shows up
    /// here and nowhere else.
    duplicates: u32,
    /// Assemblies abandoned on timeout or on eviction.
    abandoned: u32,
}

impl Default for Reassembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Reassembler {
    pub const fn new() -> Self {
        Self {
            slots: [Slot::empty(); MAX_CONCURRENT],
            used: [false; MAX_CONCURRENT],
            duplicates: 0,
            abandoned: 0,
        }
    }

    pub fn active(&self) -> usize {
        self.used.iter().filter(|used| **used).count()
    }

    pub fn duplicates(&self) -> u32 {
        self.duplicates
    }

    pub fn abandoned(&self) -> u32 {
        self.abandoned
    }

    /// Drop assemblies that have gone quiet past [`TIMEOUT_MS`].
    pub fn expire(&mut self, now_ms: u64) {
        for i in 0..MAX_CONCURRENT {
            if self.used[i] && now_ms.saturating_sub(self.slots[i].started_ms) > TIMEOUT_MS {
                self.used[i] = false;
                self.abandoned = self.abandoned.saturating_add(1);
            }
        }
    }

    /// Hand one fragment payload to the reassembler.
    ///
    /// `out` receives the frame when this fragment completes an assembly; the returned
    /// [`Complete`] says how much of `out` is valid.
    pub fn accept(
        &mut self,
        payload: &[u8],
        now_ms: u64,
        out: &mut [u8],
    ) -> Result<Option<Complete>, Error> {
        self.expire(now_ms);

        let parsed = fragment::parse(payload).map_err(|e| match e {
            fragment::Error::Truncated => Error::Truncated,
            fragment::Error::BadIndex { .. } => Error::BadIndex,
            fragment::Error::BufferTooSmall => Error::TooLarge,
        })?;
        if parsed.total as usize > MAX_FRAGMENTS {
            return Err(Error::TooLarge);
        }

        // Chunks are appended in arrival order; index order is restored on completion.
        // Placing by `index * chunk_len` instead would need the chunk length up front,
        // which is exactly what a peer does not have to tell us.
        let chunk_len = parsed.chunk.len();

        let slot_index = match self.find_or_allocate(&parsed, now_ms)? {
            Some(index) => index,
            // No slot for this ID and every slot is taken. A fragment with index > 0 whose
            // set we do not hold can never complete (its earlier pieces are gone), and the
            // app sends first fragments first, so dropping it costs nothing — the set is
            // re-sent. Evicting here instead would let the tail of a second-fragment wave
            // destroy the surviving first-fragment sets one by one and complete nothing
            // (observed on the air, `docs/bringup-log.md` §6z). Only a first fragment may
            // evict, which keeps the denial-of-service bound: a flood of first fragments
            // still recycles the oldest set instead of blocking for TIMEOUT_MS.
            None => {
                self.duplicates = self.duplicates.saturating_add(1);
                return Ok(None);
            }
        };
        let slot = &mut self.slots[slot_index];

        if slot.got[parsed.index as usize] {
            // A resend: count it, do not corrupt the buffer, and let the set still finish.
            self.duplicates = self.duplicates.saturating_add(1);
            return Ok(None);
        }
        if slot.written + chunk_len > MAX_FRAME {
            // The set can never complete inside the buffer, so the slot is handed back rather
            // than held until [`TIMEOUT_MS`]: four such fragments would otherwise occupy every
            // assembly and stop the node reassembling anything for thirty seconds, which is a
            // denial of service for the price of four writes.
            self.used[slot_index] = false;
            self.abandoned = self.abandoned.saturating_add(1);
            return Err(Error::TooLarge);
        }
        let at = slot.written;
        slot.data[at..at + chunk_len].copy_from_slice(parsed.chunk);
        slot.offsets[parsed.index as usize] = at as u16;
        slot.lens[parsed.index as usize] = chunk_len as u16;
        slot.got[parsed.index as usize] = true;
        slot.received += 1;
        slot.written += chunk_len;
        let total = slot.total;
        let kind = slot.kind;

        if slot.received < total {
            return Ok(None);
        }

        // Complete: compact the chunks into index order, which is the frame as it was
        // fragmented (the whole frame, header included).
        let needed: usize = slot.lens[..total as usize]
            .iter()
            .map(|len| *len as usize)
            .sum();
        if out.len() < needed {
            self.used[slot_index] = false;
            return Err(Error::TooLarge);
        }
        let mut at = 0usize;
        for i in 0..total as usize {
            let from = slot.offsets[i] as usize;
            let len = slot.lens[i] as usize;
            out[at..at + len].copy_from_slice(&slot.data[from..from + len]);
            at += len;
        }
        self.used[slot_index] = false;
        Ok(Some(Complete { kind, len: at }))
    }

    /// Find the slot for this fragment ID, or start one. A second assembly claiming the
    /// same ID with a different total is a protocol violation and is refused rather than
    /// mixed with the first.
    fn find_or_allocate(
        &mut self,
        parsed: &fragment::Fragment<'_>,
        now_ms: u64,
    ) -> Result<Option<usize>, Error> {
        let mut id = [0u8; fragment::FRAGMENT_ID_LEN];
        id.copy_from_slice(parsed.id);

        for i in 0..MAX_CONCURRENT {
            if self.used[i] && self.slots[i].id == id {
                if self.slots[i].total != parsed.total || self.slots[i].kind != parsed.original_type
                {
                    return Err(Error::BadIndex);
                }
                return Ok(Some(i));
            }
        }
        for i in 0..MAX_CONCURRENT {
            if !self.used[i] {
                self.slots[i] = Slot {
                    id,
                    total: parsed.total,
                    kind: parsed.original_type,
                    written: 0,
                    offsets: [0; MAX_FRAGMENTS],
                    lens: [0; MAX_FRAGMENTS],
                    got: [false; MAX_FRAGMENTS],
                    received: 0,
                    started_ms: now_ms,
                    data: [0; MAX_FRAME],
                };
                self.used[i] = true;
                return Ok(Some(i));
            }
        }

        // Every slot is taken and this fragment starts a set we do not hold. Only a first
        // fragment reaches here and may evict: a later fragment for an unknown ID is dropped
        // by the caller instead (see `accept`). Reclaiming is how a peer with no ack cannot
        // deadlock us: it retries a set we already hold half of, that half never completes
        // (the piece we are missing is the one it will not resend until it sees a reply), and
        // a full table of such sets would stop all reassembly for `TIMEOUT_MS`. A set is
        // therefore reclaimed instead — bounded work, no growth, and the frame it was building
        // is lost either way. But not any set: a stock app completes XX as initiator by
        // *writing* message 3 and never resends it, then immediately floods its queued
        // encrypted frames, so an unlucky eviction of the handshake's set leaves us without a
        // session forever while every `0x11` behind it is `NoSession` (`docs/bringup-log.md`
        // §6u). Handshake sets are therefore evicted only when every slot holds one;
        // otherwise the oldest non-handshake set goes first.
        if parsed.index > 0 {
            return Ok(None);
        }
        let victim = (0..MAX_CONCURRENT)
            .filter(|i| self.slots[*i].kind != crate::node::TYPE_NOISE_HANDSHAKE)
            .min_by_key(|i| self.slots[*i].started_ms)
            .or_else(|| (0..MAX_CONCURRENT).min_by_key(|i| self.slots[*i].started_ms))
            .unwrap_or(0);
        let oldest = victim;
        self.used[oldest] = false;
        self.abandoned = self.abandoned.saturating_add(1);
        self.slots[oldest] = Slot {
            id,
            total: parsed.total,
            kind: parsed.original_type,
            written: 0,
            offsets: [0; MAX_FRAGMENTS],
            lens: [0; MAX_FRAGMENTS],
            got: [false; MAX_FRAGMENTS],
            received: 0,
            started_ms: now_ms,
            data: [0; MAX_FRAME],
        };
        self.used[oldest] = true;
        Ok(Some(oldest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The golden split from `wire-format-test-vectors.json`: a 150-byte frame at 64 bytes
    /// per fragment, into three payloads.
    const FRAGMENTS: [&str; 3] = [
        "010203040506070800000003020102050000019ad20f280000008011223344556677886b43fc37730dbd2bc289426b306a1059fe6f3fcfbf56cc201cc698a223103fc1a7683b420627a0e47bbf",
        "010203040506070800010003026367ab84830f3ea8769cc9f7e6b0327e775665ca3f0b7ffa9c5dbe2bd2d536dcdb9ea8190f69b6394261ed26d4bd30f4b37dcca5ae307fb5429a2f47343b0e59",
        "01020304050607080002000302d65b3870036c0926dfff3997079771e260c59e7bdca6",
    ];
    const FRAME_HEX: &str = "0102050000019ad20f280000008011223344556677886b43fc37730dbd2bc289426b306a1059fe6f3fcfbf56cc201cc698a223103fc1a7683b420627a0e47bbf6367ab84830f3ea8769cc9f7e6b0327e775665ca3f0b7ffa9c5dbe2bd2d536dcdb9ea8190f69b6394261ed26d4bd30f4b37dcca5ae307fb5429a2f47343b0e59d65b3870036c0926dfff3997079771e260c59e7bdca6";

    fn hex(hex: &str) -> std::vec::Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn the_golden_split_reassembles_to_the_golden_frame() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        let mut complete = None;
        for (i, payload) in FRAGMENTS.iter().enumerate() {
            let result = reassembler
                .accept(&hex(payload), 1000 + i as u64, &mut out)
                .expect("accepted");
            if i < 2 {
                assert!(result.is_none(), "fragment {i} must not complete the set");
            }
            complete = result.or(complete);
        }
        let complete = complete.expect("third fragment completes the set");
        assert_eq!(complete.kind, 0x02, "original type carried in the header");
        assert_eq!(complete.len, 150);
        assert_eq!(&out[..complete.len], &hex(FRAME_HEX)[..]);
        assert_eq!(reassembler.active(), 0, "the slot is freed on completion");
    }

    #[test]
    fn out_of_order_fragments_still_complete() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        assert!(
            reassembler
                .accept(&hex(FRAGMENTS[2]), 1, &mut out)
                .unwrap()
                .is_none()
        );
        assert!(
            reassembler
                .accept(&hex(FRAGMENTS[0]), 2, &mut out)
                .unwrap()
                .is_none()
        );
        let complete = reassembler
            .accept(&hex(FRAGMENTS[1]), 3, &mut out)
            .unwrap()
            .expect("completed");
        assert_eq!(&out[..complete.len], &hex(FRAME_HEX)[..]);
    }

    #[test]
    fn a_repeated_fragment_is_counted_and_ignored() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        reassembler.accept(&hex(FRAGMENTS[0]), 1, &mut out).unwrap();
        assert!(
            reassembler
                .accept(&hex(FRAGMENTS[0]), 2, &mut out)
                .unwrap()
                .is_none()
        );
        assert_eq!(reassembler.duplicates(), 1);
        // Still completes: a resend must not poison the assembly.
        reassembler.accept(&hex(FRAGMENTS[1]), 3, &mut out).unwrap();
        assert!(
            reassembler
                .accept(&hex(FRAGMENTS[2]), 4, &mut out)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn an_impossible_index_is_refused() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        // index 3 of 3 cannot exist.
        let mut payload = hex(FRAGMENTS[0]);
        payload[8..10].copy_from_slice(&3u16.to_be_bytes());
        assert_eq!(
            reassembler.accept(&payload, 1, &mut out).unwrap_err(),
            Error::BadIndex
        );
    }

    #[test]
    fn a_total_beyond_the_bookkeeping_is_refused() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        let mut payload = hex(FRAGMENTS[0]);
        payload[10..12].copy_from_slice(&(MAX_FRAGMENTS as u16 + 1).to_be_bytes());
        assert_eq!(
            reassembler.accept(&payload, 1, &mut out).unwrap_err(),
            Error::TooLarge
        );
    }

    /// Nothing is handed over until every index has arrived: the caller must never see a
    /// frame with a hole in it.
    #[test]
    fn a_missing_fragment_never_completes() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        for (i, payload) in FRAGMENTS.iter().enumerate().take(2) {
            assert!(
                reassembler
                    .accept(&hex(payload), 1 + i as u64, &mut out)
                    .unwrap()
                    .is_none(),
                "two of three fragments is not a frame"
            );
        }
        assert_eq!(reassembler.active(), 1, "the set is still assembling");
    }

    /// `index` can only be larger than the per-index bookkeeping together with a `total` that
    /// is larger too, and `total` is checked against [`MAX_FRAGMENTS`] before `index` is used
    /// to address `got`/`offsets`/`lens`. This is the test that keeps that ordering honest —
    /// indexing first would be a panic on data from the radio (AGENTS.md §4).
    #[test]
    fn an_index_beyond_the_bookkeeping_is_refused_before_it_is_used() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        let mut payload = hex(FRAGMENTS[0]);
        payload[8..10].copy_from_slice(&300u16.to_be_bytes());
        payload[10..12].copy_from_slice(&301u16.to_be_bytes());
        assert_eq!(
            reassembler.accept(&payload, 1, &mut out).unwrap_err(),
            Error::TooLarge
        );
        assert_eq!(
            reassembler.active(),
            0,
            "and no slot is held by the attempt"
        );

        // The same with `total` at the u16 ceiling, which is what a hostile peer sends. The
        // index has to stay below `total` or `fragment::parse` refuses it first.
        let mut payload = hex(FRAGMENTS[0]);
        payload[8..10].copy_from_slice(&(u16::MAX - 1).to_be_bytes());
        payload[10..12].copy_from_slice(&u16::MAX.to_be_bytes());
        assert_eq!(
            reassembler.accept(&payload, 2, &mut out).unwrap_err(),
            Error::TooLarge
        );
    }

    /// A single fragment whose chunk alone would overrun the assembly buffer is refused: the
    /// bound is the buffer, not what the peer claims the frame will be.
    #[test]
    fn a_chunk_that_would_overrun_the_buffer_is_refused() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        let mut payload = std::vec::Vec::new();
        payload.extend_from_slice(&hex(FRAGMENTS[2])[..fragment::FRAGMENT_HEADER_LEN]);
        payload[8..10].copy_from_slice(&0u16.to_be_bytes());
        payload[10..12].copy_from_slice(&1u16.to_be_bytes());
        payload.resize(fragment::FRAGMENT_HEADER_LEN + MAX_FRAME + 1, 0x5a);
        assert_eq!(
            reassembler.accept(&payload, 1, &mut out).unwrap_err(),
            Error::TooLarge
        );
        assert_eq!(reassembler.active(), 0);
    }

    /// A set that completes but does not fit the caller's buffer is refused and the slot is
    /// freed, so a caller with a small buffer cannot be made to hold an assembly open.
    #[test]
    fn a_caller_buffer_too_small_is_refused_and_frees_the_slot() {
        let mut reassembler = Reassembler::new();
        let mut small = [0u8; 16];
        reassembler
            .accept(&hex(FRAGMENTS[0]), 1, &mut small)
            .unwrap();
        reassembler
            .accept(&hex(FRAGMENTS[1]), 2, &mut small)
            .unwrap();
        assert_eq!(
            reassembler
                .accept(&hex(FRAGMENTS[2]), 3, &mut small)
                .unwrap_err(),
            Error::TooLarge,
            "150 bytes of frame cannot go into 16"
        );
        assert_eq!(reassembler.active(), 0, "the slot is released, not leaked");
    }

    #[test]
    fn silent_assemblies_time_out_and_are_counted() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        reassembler.accept(&hex(FRAGMENTS[0]), 1, &mut out).unwrap();
        assert_eq!(reassembler.active(), 1);
        reassembler.expire(1 + TIMEOUT_MS + 1);
        assert_eq!(reassembler.active(), 0);
        assert_eq!(reassembler.abandoned(), 1);
    }

    #[test]
    fn a_fifth_assembly_reclaims_the_oldest_instead_of_growing() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];
        // Each assembly is one fragment of the golden set, with a distinct ID and a distinct
        // start time so "oldest" is well defined.
        for i in 0..MAX_CONCURRENT {
            let mut payload = hex(FRAGMENTS[0]);
            payload[0] = i as u8;
            reassembler
                .accept(&payload, 100 + i as u64, &mut out)
                .unwrap();
        }
        assert_eq!(reassembler.active(), MAX_CONCURRENT);

        let mut extra = hex(FRAGMENTS[0]);
        extra[0] = 0xEE;
        // Accepted, not refused: a peer that retries a set we cannot finish must not be able to
        // stop all reassembly for the timeout. Still bounded — one slot, one set.
        reassembler.accept(&extra, 200, &mut out).unwrap();
        assert_eq!(reassembler.active(), MAX_CONCURRENT, "slots stay finite");
        assert_eq!(reassembler.abandoned(), 1, "the oldest set was reclaimed");

        // The reclaimed slot really did start over: the oldest ID is no longer held, and the
        // newest is halfway through its own set rather than mixing with the old one.
        let mut oldest = hex(FRAGMENTS[0]);
        oldest[0] = 0;
        assert_eq!(
            reassembler.accept(&oldest, 300, &mut out).unwrap(),
            None,
            "a fragment of the reclaimed set starts it again"
        );
        assert_eq!(reassembler.abandoned(), 2);
    }

    /// A stock app completes XX as initiator by *writing* message 3 (never resent), then
    /// floods its queued encrypted frames — each a fragment set of its own. With every slot
    /// taken, the handshake's set must not be the one evicted, or the session never establishes
    /// and every `0x11` behind the flood is `NoSession` (`docs/bringup-log.md` §6u).
    #[test]
    fn a_handshake_set_is_not_evicted_by_a_flood_of_encrypted_sets() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];

        fn frag(id: u8, index: u16, total: u16, kind: u8, chunk: &[u8]) -> std::vec::Vec<u8> {
            let mut buf = std::vec![0u8; fragment::FRAGMENT_HEADER_LEN + chunk.len()];
            let n = fragment::write(&mut buf, &[id; 8], index, total, kind, chunk).unwrap();
            buf.truncate(n);
            buf
        }

        // Message 3's first fragment parks a handshake set.
        let hs0 = frag(0x01, 0, 2, crate::node::TYPE_NOISE_HANDSHAKE, &[0xA0; 100]);
        assert!(reassembler.accept(&hs0, 1000, &mut out).unwrap().is_none());
        assert_eq!(reassembler.active(), 1);

        // The encrypted flood: more sets than there are slots, each older than the last.
        for i in 0..(MAX_CONCURRENT + 8) {
            let f = frag(0x40 + i as u8, 0, 2, 0x11, &[0xB0; 100]);
            reassembler.accept(&f, 1001 + i as u64, &mut out).unwrap();
        }
        assert_eq!(reassembler.active(), MAX_CONCURRENT, "still bounded");

        // The handshake set survived and its second fragment completes it.
        let hs1 = frag(0x01, 1, 2, crate::node::TYPE_NOISE_HANDSHAKE, &[0xA1; 50]);
        let complete = reassembler
            .accept(&hs1, 2000, &mut out)
            .unwrap()
            .expect("the handshake set must still be parked");
        assert_eq!(complete.kind, crate::node::TYPE_NOISE_HANDSHAKE);
        assert_eq!(complete.len, 150);
        assert_eq!(&out[..100], &[0xA0; 100]);
        assert_eq!(&out[100..150], &[0xA1; 50]);
    }

    /// The on-air pattern that starved the four-slot reassembler (`docs/bringup-log.md` §6z):
    /// a stock app sends a whole wave of first fragments, then the wave of second fragments,
    /// and re-sends queued messages with fresh fragment IDs each round. With more first
    /// fragments in the wave than slots, the *oldest* sets are evicted, but the newest
    /// `MAX_CONCURRENT` survive to meet their second fragments and complete byte-identically.
    #[test]
    fn a_wave_of_first_fragments_still_lets_the_newest_sets_complete() {
        let mut reassembler = Reassembler::new();
        let mut out = [0u8; MAX_FRAME];

        fn frag(id: u8, index: u16, total: u16, kind: u8, chunk: &[u8]) -> std::vec::Vec<u8> {
            let mut buf = std::vec![0u8; fragment::FRAGMENT_HEADER_LEN + chunk.len()];
            let n = fragment::write(&mut buf, &[id; 8], index, total, kind, chunk).unwrap();
            buf.truncate(n);
            buf
        }

        let wave = MAX_CONCURRENT + 4;
        // First-fragment wave, like the phone's: 205-byte chunks, all index 0.
        for i in 0..wave {
            let f = frag(i as u8, 0, 2, 0x11, &[i as u8; 205]);
            assert!(
                reassembler
                    .accept(&f, 1000 + i as u64, &mut out)
                    .unwrap()
                    .is_none()
            );
        }
        assert_eq!(reassembler.active(), MAX_CONCURRENT, "slots are bounded");
        assert!(reassembler.abandoned() >= 4, "the oldest sets went");

        // Second-fragment wave, same order. Every surviving set completes with the right
        // bytes; the evicted ones re-park as one-sided and simply time out.
        let mut completed = 0;
        for i in 0..wave {
            let f = frag(i as u8, 1, 2, 0x11, &[0xEE; 51]);
            if let Some(done) = reassembler.accept(&f, 2000 + i as u64, &mut out).unwrap() {
                assert_eq!(done.kind, 0x11);
                assert_eq!(done.len, 256);
                assert_eq!(&out[..205], &[i as u8; 205]);
                assert_eq!(&out[205..256], &[0xEE; 51]);
                completed += 1;
            }
        }
        assert_eq!(completed, MAX_CONCURRENT, "the newest wave-half completes");
    }
}
