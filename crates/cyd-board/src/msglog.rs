//! The message log: an append-only **ring of records** over a flash region, sized for
//! message histories.
//!
//! [`store::Store`] is the wrong shape for messages twice over: its two-sector compaction
//! caps a payload at 77 bytes (a message is up to 255), and reclaiming space rewrites every
//! live key — the wrong wear shape for append-mostly traffic whose old records simply die of
//! age. This module is the same idea with the opposite trade: records are appended in place,
//! sectors are reclaimed oldest-first as a ring, and nothing is ever rewritten. Depth comes
//! from the region: a 64 KiB region of 4 KiB sectors holds ~190 records of 318 bytes, and a
//! sector is erased only when the ring wraps around to it.
//!
//! # Record layout
//!
//! The store's record shape, reused byte for byte (the commit byte is the torn-write
//! detector, the CRC closes what it covers, the sequence number orders records across
//! sectors):
//!
//! ```text
//! offset  size  field
//! 0       1     kind     0x01; 0xFF is an erased byte, so a blank sector reads as nothing
//! 1       2     len      u16 LE payload length (a message record is ~307 bytes)
//! 3       4     seq      u32 LE; strictly increasing across the whole log
//! 7       1     commit   0xA5; written LAST, so a torn record fails the CRC or the commit
//! 8       len   payload
//! 8+len   4     crc32    u32 LE over bytes 0..8+len, commit byte included
//! ```
//!
//! A record never spans a sector: a payload that does not fit the active sector's remainder
//! moves the append point to the next sector (erasing it — in a ring written strictly in
//! order, that is the oldest data), and one that does not fit a whole sector is refused.
//!
//! # Reclaim and wear
//!
//! A sector is erased only when the append point wraps into it, so wear per sector is
//! `messages_per_fill / records_per_sector` erase cycles. The firmware writes at message
//! rate; even a busy room (10 messages/minute sustained, 13 records per sector) erases each
//! sector ~55 times a day against the ESP32's ~100k flash endurance — years of life, and
//! realistic traffic is orders of magnitude below that.
//!
//! # What mount tolerates
//!
//! A power loss can leave a torn record (the CRC refuses it), a half-programmed commit byte
//! (refused), or an erased sector mid-ring (the scan stops there). Every record that
//! verifies survives; the log resumes appending after the newest record, erasing the next
//! sector when it wraps. Sequence numbers never reset within a mounted region — `append`
//! always allocates above the newest one seen, so readers can order and dedup by `seq`
//! across reboots.

use crate::store::{Flash, crc32};

/// The ESP32 erase block; the log's unit of reclaim.
pub const MSG_SECTOR_LEN: usize = 4096;

/// The record's constant `kind` byte. A whole erased sector is `0xFF` everywhere; a record
/// starts with `0x01`, so a scan never confuses blank space with data.
const MSG_KIND: u8 = 0x01;

const MSG_KEY_LEN: usize = 1;
/// Two bytes, little-endian: a one-byte length caps a payload at 255, and a message record
/// is ~307 bytes of metadata + text (the overflow this format's first draft had: a 410-byte
/// payload's length byte wrapped to 154 and the scan refused everything).
const MSG_LEN_LEN: usize = 2;
const MSG_SEQ_LEN: usize = 4;
const MSG_COMMIT_LEN: usize = 1;
const MSG_CRC_LEN: usize = 4;

/// `kind | len | seq | commit`.
const MSG_HEADER_LEN: usize = MSG_KEY_LEN + MSG_LEN_LEN + MSG_SEQ_LEN + MSG_COMMIT_LEN;

/// The commit byte's offset — the store's `COMMIT_AT`: everything before it is programmed
/// first, the commit byte last (the torn-write detector).
const MSG_COMMIT_AT: usize = MSG_KEY_LEN + MSG_LEN_LEN + MSG_SEQ_LEN;

/// The commit byte: programmed last, and part of the CRC.
const MSG_COMMIT: u8 = 0xA5;

/// The largest payload one record carries. A message's durable fields are ~307 bytes (flags,
/// target, peer, seq, timestamp, message id, text); one sector must hold several for the ring
/// to be worth erasing, so this is also the sanity bound that keeps the geometry honest.
pub const MSG_PAYLOAD_MAX: usize = 512;

/// How many records the scan index can hold: every record a full ring can carry, bounded
/// by one record per (sector, header). A 64 KiB / 16-sector region holds ~190.
const RECORD_INDEX_MAX: usize = 256;

/// Header + payload + CRC.
const MSG_RECORD_MAX: usize = MSG_HEADER_LEN + MSG_PAYLOAD_MAX + MSG_CRC_LEN;

/// Errors, mirroring [`crate::store::Error`]'s shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MsgError {
    /// The flash refused a read, write or erase.
    Flash,
    /// The payload does not fit one sector's record.
    TooBig,
    /// The region cannot hold two sectors (a ring of one cannot reclaim).
    TooSmall,
}

/// One record found by a scan.
#[derive(Clone, Copy)]
pub struct MsgRecord<'a> {
    pub seq: u32,
    pub payload: &'a [u8],
}

/// Where one record lives, for on-demand reads without a full rescan: `index` hands these
/// out, `read_at` reads one back (CRC-checked). The caller that keeps an index across the
/// session (the firmware's scrollback) indexes straight into its own static — the scan
/// allocates nothing of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordLoc {
    pub seq: u32,
    /// Record header's absolute offset within the region.
    pub at: u32,
    pub len: u16,
}

/// The append-only message ring. Owns its flash window; one instance per region.
pub struct MsgLog<F: Flash> {
    flash: F,
    sector_len: usize,
    sector_count: usize,
    /// Sector the next record goes to.
    active: usize,
    /// Offset of the next record inside `active`.
    append: usize,
    /// Sequence number the next record carries; always above every number in the log.
    next_seq: u32,
}

impl<F: Flash> MsgLog<F> {
    /// Mount over a region of `sector_len`-sized sectors: scan every sector, find the newest
    /// record, and resume appending after it. The region must hold at least two sectors — a
    /// ring of one cannot reclaim without erasing live data.
    pub fn mount(mut flash: F, sector_len: usize) -> Result<Self, MsgError> {
        let len = flash.len();
        if sector_len < 2 * (MSG_HEADER_LEN + MSG_CRC_LEN + 64) || len < 2 * sector_len {
            return Err(MsgError::TooSmall);
        }
        let sector_count = len / sector_len;
        // Find the sector holding the newest record and where its log ends.
        let mut best: Option<(usize, u32, usize)> = None; // (sector, newest seq, top offset)
        for sector in 0..sector_count {
            // `offset` is sector-relative; `step` sees it region-absolute.
            let base = sector * sector_len;
            let mut newest: Option<(u32, usize)> = None;
            let mut offset = 0;
            loop {
                match Self::step(&mut flash, base + sector_len, base + offset) {
                    Step::Record { seq, len } => {
                        newest = Some((seq, offset + MSG_HEADER_LEN + len + MSG_CRC_LEN));
                        offset += MSG_HEADER_LEN + len + MSG_CRC_LEN;
                    }
                    Step::Skip(step) => offset += step,
                    Step::Stop => break,
                }
                if offset + MSG_HEADER_LEN > sector_len {
                    break;
                }
            }
            if let Some((seq, top)) = newest
                && best.is_none_or(|(_, best_seq, _)| seq > best_seq)
            {
                best = Some((sector, seq, top));
            } else if newest.is_none() {
                // No record shaped bytes in this sector. If it is not blank either, it is
                // junk from before this log existed (the bench's flash holds old images'
                // remnants): the region was never erased, and a first append writing over
                // junk through NOR's clear-only programming would corrupt its own record.
                // A record-free sector is by definition not part of the valid ring, so
                // erasing it cannot cost data — do it now, once, at mount.
                let mut probe = [0u8; 16];
                if flash.read(base, &mut probe).is_ok() && probe.iter().any(|&b| b != 0xFF) {
                    flash.erase(base, sector_len).map_err(|_| MsgError::Flash)?;
                }
            }
        }
        let (active, next_seq, append) = match best {
            Some((sector, seq, top)) => (sector, seq + 1, top),
            // A blank region: everything reads as erased. The scan of a blank sector steps
            // nothing, so `best` stayed None — start at sector 0.
            None => (0, 1, 0),
        };
        Ok(Self {
            flash,
            sector_len,
            sector_count,
            active,
            append,
            next_seq,
        })
    }

    /// Append one record. Erases the next sector first when the payload does not fit the
    /// active one — in a ring written strictly in order, that is the oldest data. Returns
    /// where the record landed, so a caller keeping a RAM index can extend it without a
    /// rescan.
    pub fn append(&mut self, payload: &[u8]) -> Result<RecordLoc, MsgError> {
        if payload.len() > MSG_PAYLOAD_MAX {
            return Err(MsgError::TooBig);
        }
        let record_len = MSG_HEADER_LEN + payload.len() + MSG_CRC_LEN;
        if MSG_HEADER_LEN + payload.len() + MSG_CRC_LEN > self.sector_len {
            return Err(MsgError::TooBig);
        }
        if self.append + record_len > self.sector_len {
            // Advance the ring: the next sector holds the oldest data — erase it and write
            // there. A sequence number is allocated per record, and this one is still
            // `next_seq`: the erased sector's records are older by construction.
            self.active = (self.active + 1) % self.sector_count;
            let base = self.active * self.sector_len;
            self.flash
                .erase(base, self.sector_len)
                .map_err(|_| MsgError::Flash)?;
            self.append = 0;
        }
        let base = self.active * self.sector_len + self.append;
        let seq = self.next_seq;
        let mut record = [0u8; MSG_RECORD_MAX];
        record[0] = MSG_KIND;
        record[1..3].copy_from_slice(&(payload.len() as u16).to_le_bytes());
        record[3..7].copy_from_slice(&seq.to_le_bytes());
        record[7] = MSG_COMMIT;
        record[MSG_HEADER_LEN..MSG_HEADER_LEN + payload.len()].copy_from_slice(payload);
        let body = MSG_HEADER_LEN + payload.len();
        let crc = crc32(&record[..body]);
        record[body..body + MSG_CRC_LEN].copy_from_slice(&crc.to_le_bytes());
        // The store's two-phase commit, reused: header+payload+CRC first, the commit byte
        // last. A power loss inside the first write leaves `commit == 0xFF` — the scan
        // refuses it; inside the second, the CRC refuses it. Either way nothing torn is
        // ever handed out as data.
        self.flash
            .write(base, &record[..MSG_HEADER_LEN - MSG_COMMIT_LEN])
            .map_err(|_| MsgError::Flash)?;
        self.flash
            .write(
                base + MSG_HEADER_LEN,
                &record[MSG_HEADER_LEN..body + MSG_CRC_LEN],
            )
            .map_err(|_| MsgError::Flash)?;
        self.flash
            .write(
                base + MSG_COMMIT_AT,
                &record[MSG_COMMIT_AT..MSG_COMMIT_AT + 1],
            )
            .map_err(|_| MsgError::Flash)?;
        self.next_seq = seq.wrapping_add(1);
        self.append += record_len;
        Ok(RecordLoc {
            seq,
            at: base as u32,
            len: payload.len() as u16,
        })
    }

    /// Walk every verifying record, **newest first** (by sequence number). The visitor
    /// returns false to stop early. Records are visited exactly once; torn or foreign bytes
    /// are skipped silently.
    pub fn scan_newest_first(&mut self, mut visitor: impl FnMut(MsgRecord<'_>) -> bool) -> usize {
        let mut index = [RecordLoc {
            seq: 0,
            at: 0,
            len: 0,
        }; RECORD_INDEX_MAX];
        let count = self.index(&mut index);
        let mut buffer = [0u8; MSG_PAYLOAD_MAX];
        let mut visited = 0;
        for loc in index[..count].iter().rev() {
            let Ok(loc) = self.read_at(loc.at, &mut buffer) else {
                continue;
            };
            visited += 1;
            if !visitor(MsgRecord {
                seq: loc.seq,
                payload: &buffer[..loc.len as usize],
            }) {
                break;
            }
        }
        visited
    }

    /// Index every record whose shape verifies, **ascending by seq**, into `out` — the
    /// oldest first, so a caller reading history walks `out` backwards. When `out` is
    /// smaller than the log, the *newest* records are kept (history truncates at its old
    /// end). Records are indexed by shape only; [`Self::read_at`] CRC-verifies on read.
    /// The scan allocates nothing: the sort happens in place in `out`, so the whole call
    /// is a few dozen bytes of frame — the firmware boots with this running on the one
    /// shared stack (the first draft held a four-field record array and came to ~5.6 KB,
    /// which tripped the stack guard on hardware).
    pub fn index(&mut self, out: &mut [RecordLoc]) -> usize {
        let mut count = 0;
        for sector in 0..self.sector_count {
            // `offset` is sector-relative; `step` sees it region-absolute.
            let base = sector * self.sector_len;
            let mut offset = 0;
            loop {
                match Self::step(&mut self.flash, base + self.sector_len, base + offset) {
                    Step::Record { seq, len } => {
                        let rec = RecordLoc {
                            seq,
                            at: (base + offset) as u32,
                            len: len as u16,
                        };
                        if count < out.len() {
                            out[count] = rec;
                            count += 1;
                        } else if rec.seq > out[0].seq {
                            // Full, and this record is newer than the oldest kept: evict
                            // the oldest (history truncates at its old end).
                            out.copy_within(1..count, 0);
                            out[count - 1] = rec;
                        }
                        offset += MSG_HEADER_LEN + len + MSG_CRC_LEN;
                    }
                    Step::Skip(step) => offset += step,
                    Step::Stop => break,
                }
                if offset + MSG_HEADER_LEN > self.sector_len {
                    break;
                }
            }
        }
        // Insertion sort ascending: the array is almost sorted after a scan (records sit
        // in seq order within sectors, sectors in ring order), so the sort is near-linear.
        for i in 1..count {
            let mut j = i;
            while j > 0 && out[j].seq < out[j - 1].seq {
                out.swap(j, j - 1);
                j -= 1;
            }
        }
        count
    }

    /// Index the newest records by walking at most `max_sectors` sectors, starting at
    /// the ring's active sector and moving backwards, then sorting ascending like
    /// [`Self::index`] (the same output shape, oldest first).
    ///
    /// Why it exists: [`Self::index`] walks the whole window, which is free on NOR
    /// flash and minutes on the SD card's bit-banged bus (~10-20 ms per block read,
    /// bringup-log §6zz-4) — and the boot restore only needs the newest records
    /// anyway. Records append in rising-seq order around the ring, so the active
    /// sector holds the newest records and each predecessor holds progressively older
    /// ones; a bounded backward walk yields the newest `out.len()` records provided
    /// they fit within `max_sectors` sectors.
    pub fn index_tail(&mut self, out: &mut [RecordLoc], max_sectors: usize) -> usize {
        let mut count = 0usize;
        let budget = max_sectors.min(self.sector_count);
        for back in 0..budget {
            let sector = (self.active + self.sector_count - back) % self.sector_count;
            let base = sector * self.sector_len;
            let mut offset = 0usize;
            loop {
                match Self::step(&mut self.flash, base + self.sector_len, base + offset) {
                    Step::Record { seq, len } => {
                        let rec = RecordLoc {
                            seq,
                            at: (base + offset) as u32,
                            len: len as u16,
                        };
                        if count < out.len() {
                            out[count] = rec;
                            count += 1;
                        } else {
                            // Full: keep the newest by seq (evict the smallest), the
                            // same newest-wins rule `index` applies at its old end.
                            let oldest = (0..count)
                                .reduce(|a, b| if out[b].seq < out[a].seq { b } else { a })
                                .unwrap_or(0);
                            if rec.seq > out[oldest].seq {
                                out[oldest] = rec;
                            }
                        }
                        offset += MSG_HEADER_LEN + len + MSG_CRC_LEN;
                    }
                    Step::Skip(step) => offset += step,
                    Step::Stop => break,
                }
                if offset + MSG_HEADER_LEN > self.sector_len {
                    break;
                }
            }
        }
        // The same ascending sort `index` does — the walk is newest-sector-first, so
        // this is where the order becomes the ascending one callers expect.
        for i in 1..count {
            let mut j = i;
            while j > 0 && out[j].seq < out[j - 1].seq {
                out.swap(j, j - 1);
                j -= 1;
            }
        }
        count
    }

    /// Read the record whose header sits at region-absolute offset `at` (as [`Self::index`]
    /// reported it) into `buf`, CRC-checked; returns its `(seq, payload len)`. A record that
    /// no longer verifies (erased, torn, CRC mismatch) is an error, never guessed data.
    pub fn read_at(&mut self, at: u32, buf: &mut [u8]) -> Result<RecordLoc, MsgError> {
        let at = at as usize;
        let mut head = [0u8; MSG_HEADER_LEN];
        if at + MSG_HEADER_LEN > self.sector_count * self.sector_len {
            return Err(MsgError::TooSmall);
        }
        self.flash
            .read(at, &mut head)
            .map_err(|_| MsgError::Flash)?;
        if head[0] != MSG_KIND || head[7] != MSG_COMMIT {
            return Err(MsgError::Flash);
        }
        let len = u16::from_le_bytes([head[1], head[2]]) as usize;
        if len > MSG_PAYLOAD_MAX || len > buf.len() {
            return Err(MsgError::TooBig);
        }
        let record_len = MSG_HEADER_LEN + len + MSG_CRC_LEN;
        if at + record_len > self.sector_count * self.sector_len {
            return Err(MsgError::Flash);
        }
        let mut body = [0u8; MSG_HEADER_LEN + MSG_PAYLOAD_MAX];
        body[..MSG_HEADER_LEN].copy_from_slice(&head);
        self.flash
            .read(at + MSG_HEADER_LEN, &mut body[MSG_HEADER_LEN..record_len])
            .map_err(|_| MsgError::Flash)?;
        let crc_stored = u32::from_le_bytes([
            body[record_len - 4],
            body[record_len - 3],
            body[record_len - 2],
            body[record_len - 1],
        ]);
        if crc32(&body[..record_len - MSG_CRC_LEN]) != crc_stored {
            return Err(MsgError::Flash);
        }
        buf[..len].copy_from_slice(&body[MSG_HEADER_LEN..record_len - MSG_CRC_LEN]);
        Ok(RecordLoc {
            seq: u32::from_le_bytes([head[3], head[4], head[5], head[6]]),
            at: at as u32,
            len: len as u16,
        })
    }

    /// Decode one record slot at `offset` in a sector: the record shape without the CRC
    /// check (the caller verifies when it hands the payload out).
    fn step(flash: &mut F, sector_end: usize, offset: usize) -> Step {
        // `offset` is region-absolute here; `sector_end` is the sector's absolute end. Both
        // shapes are checked so a scan can never read past its sector into the next one.
        let mut head = [0u8; MSG_HEADER_LEN];
        if offset + MSG_HEADER_LEN > sector_end || flash.read(offset, &mut head).is_err() {
            return Step::Stop;
        }
        if head[0] == 0xFF {
            // Erased space: the log ends here.
            return Step::Stop;
        }
        if head[0] != MSG_KIND {
            // Foreign or corrupted bytes: unsteppable — the scan stops rather than guessing.
            return Step::Stop;
        }
        let len = u16::from_le_bytes([head[1], head[2]]) as usize;
        if len > MSG_PAYLOAD_MAX || offset + MSG_HEADER_LEN + len + MSG_CRC_LEN > sector_end {
            return Step::Stop;
        }
        if head[7] != MSG_COMMIT {
            // Torn record (power lost mid-write): its length is plausible, so the scan can
            // step over it, but it is not data.
            return Step::Skip(MSG_HEADER_LEN + len + MSG_CRC_LEN);
        }
        Step::Record {
            seq: u32::from_le_bytes([head[3], head[4], head[5], head[6]]),
            len,
        }
    }
}

enum Step {
    Record { seq: u32, len: usize },
    Skip(usize),
    Stop,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Flash;

    /// NOR flash over an array: erase sets bytes to 0xFF; writes may only clear bits.
    struct MemFlash<const N: usize> {
        data: [u8; N],
        /// Read operations counted — `index_tail`'s bound is a claim about I/O, not
        /// just output, so the tests assert it.
        reads: usize,
    }

    impl<const N: usize> MemFlash<N> {
        fn erased() -> Self {
            Self {
                data: [0xFF; N],
                reads: 0,
            }
        }
    }

    impl<const N: usize> Flash for MemFlash<N> {
        fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), crate::store::Error> {
            self.reads += 1;
            buf.copy_from_slice(&self.data[offset..offset + buf.len()]);
            Ok(())
        }

        fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), crate::store::Error> {
            for (i, &b) in data.iter().enumerate() {
                self.data[offset + i] &= b;
            }
            Ok(())
        }

        fn erase(&mut self, offset: usize, len: usize) -> Result<(), crate::store::Error> {
            self.data[offset..offset + len].fill(0xFF);
            Ok(())
        }

        fn len(&self) -> usize {
            N
        }
    }

    /// A small copied string, because this crate is no_std without alloc.
    struct Str {
        buf: [u8; 32],
        len: usize,
    }

    impl Str {
        fn new(bytes: &[u8]) -> Self {
            let n = bytes.len().min(32);
            let mut buf = [0u8; 32];
            buf[..n].copy_from_slice(&bytes[..n]);
            Self { buf, len: n }
        }

        fn as_str(&self) -> &str {
            core::str::from_utf8(&self.buf[..self.len]).unwrap()
        }
    }

    #[test]
    fn index_tail_returns_the_newest_records_bounded_by_sector_budget() {
        // ~73 bytes per record (9 overhead + 64 payload): 200 records span ~3.6 of the
        // four 4 KiB sectors, so the newest records live in the last three.
        let mut flash = MemFlash::<16384>::erased();
        let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("mount");
        for i in 0..200u32 {
            let mut payload = [0u8; 64];
            payload[..6].copy_from_slice(b"rec-00");
            payload[4] = b'0' + ((i / 10) % 10) as u8;
            payload[5] = b'0' + (i % 10) as u8;
            log.append(&payload).expect("append");
        }

        // Full index: the reference (all 200 fit the 256-slot index).
        let mut full = [RecordLoc {
            seq: 0,
            at: 0,
            len: 0,
        }; RECORD_INDEX_MAX];
        let total = log.index(&mut full);
        assert_eq!(total, 200);

        // Tail: the newest 8 records out of at most the 2 newest sectors — identical
        // to the full index's newest 8, ascending like it.
        let mut tail = [RecordLoc {
            seq: 0,
            at: 0,
            len: 0,
        }; 8];
        let n = log.index_tail(&mut tail, 2);
        assert_eq!(n, 8);
        assert_eq!(&tail[..n], &full[total - 8..total]);
    }

    #[test]
    fn index_tail_spends_reads_only_on_its_budget() {
        // The bound is a claim about I/O, not just output: walking 2 of 4 sectors must
        // not read the older ones at all. The log borrows the flash for its whole
        // life, so each measurement takes its own mount (the remount scan cost is the
        // same for both and cancels in the comparison).
        let mut flash = MemFlash::<16384>::erased();
        {
            let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("mount");
            for i in 0..120u32 {
                let mut payload = [0u8; 64];
                payload[..6].copy_from_slice(b"rec-00");
                payload[4] = b'0' + ((i / 10) % 10) as u8;
                payload[5] = b'0' + (i % 10) as u8;
                log.append(&payload).expect("append");
            }
        }
        let mut tail = [RecordLoc {
            seq: 0,
            at: 0,
            len: 0,
        }; 8];
        {
            let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("remount");
            let n = log.index_tail(&mut tail, 2);
            assert_eq!(n, 8);
        }
        let after_tail = flash.reads;
        {
            let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("remount 2");
            let mut full = [RecordLoc {
                seq: 0,
                at: 0,
                len: 0,
            }; RECORD_INDEX_MAX];
            let total = log.index(&mut full);
            assert!(total > 8);
        }
        // Both measurements include an identical remount scan, which cancels.
        let tail_spent = after_tail;
        let full_spent = flash.reads - after_tail;
        assert!(
            tail_spent < full_spent,
            "tail (incl. remount) spent {tail_spent} reads, full index (incl. remount) {full_spent}"
        );
    }

    #[test]
    fn index_tail_on_an_empty_log_returns_zero() {
        let mut flash = MemFlash::<8192>::erased();
        let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("mount");
        let mut tail = [RecordLoc {
            seq: 0,
            at: 0,
            len: 0,
        }; 8];
        assert_eq!(log.index_tail(&mut tail, 2), 0);
    }

    #[test]
    fn a_record_round_trips_through_mount_and_scan() {
        let mut flash = MemFlash::<8192>::erased();
        {
            let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("mount");
            log.append(b"hello one").expect("append 1");
            log.append(b"hello two").expect("append 2");
        }
        // Remount over the same flash: the log is found where it was left.
        let mut log2 = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("remount");
        let mut seen = [const {
            Str {
                buf: [0u8; 32],
                len: 0,
            }
        }; 4];
        let mut n = 0;
        log2.scan_newest_first(|record| {
            seen[n] = Str::new(record.payload);
            n += 1;
            true
        });
        assert_eq!(n, 2, "both records come back, newest first");
        assert_eq!(seen[0].as_str(), "hello two");
        assert_eq!(seen[1].as_str(), "hello one");
        // A new append continues above the restored sequence numbers.
        log2.append(b"hello three").expect("append 3");
        let mut first_seq = 0;
        log2.scan_newest_first(|record| {
            first_seq = record.seq;
            false
        });
        assert_eq!(
            first_seq, 3,
            "the new record's seq is above everything mounted"
        );
    }

    #[test]
    fn the_ring_erases_the_oldest_records_and_keeps_the_newest_contiguous() {
        let mut log = MsgLog::mount(MemFlash::<8192>::erased(), MSG_SECTOR_LEN).expect("mount");
        // Fill well past one wrap: 60 short records of ~19 bytes do not fill two 4 KiB
        // sectors, so make them big enough to force reclaims (~410 bytes each: 10 per
        // sector, 20 per fill).
        let payload = [0x61u8; 410];
        for i in 0..60 {
            let mut p = payload;
            p[0] = i as u8;
            log.append(&p).expect("append fits");
        }
        let mut newest = 0u32;
        let mut oldest_seen = u32::MAX;
        let mut count = 0;
        log.scan_newest_first(|record| {
            newest = newest.max(record.seq);
            oldest_seen = oldest_seen.min(record.seq);
            count += 1;
            true
        });
        assert!(count < 60, "a ring forgets: kept {count}");
        assert_eq!(newest, 60, "the newest record survives the wrap");
        // The kept records are the contiguous newest run.
        assert_eq!(
            count as u32,
            newest - oldest_seen + 1,
            "no gaps in the kept run"
        );
    }

    #[test]
    fn a_torn_record_is_skipped_and_does_not_poison_the_log() {
        let mut flash = MemFlash::<8192>::erased();
        {
            let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("mount");
            log.append(b"kept").expect("append");
            log.append(b"lost").expect("append");
            log.append(b"after").expect("append");
        }
        // Simulate a power loss inside the second record's commit program: clear its commit
        // byte. Find the record by walking the sector like the scan does.
        let mut offset = 0;
        let mut count = 0;
        let mut torn_at = None;
        while offset + MSG_HEADER_LEN <= MSG_SECTOR_LEN {
            if flash.data[offset] == 0xFF {
                break;
            }
            let len = flash.data[offset + 1] as usize;
            count += 1;
            if count == 2 {
                torn_at = Some(offset);
            }
            offset += MSG_HEADER_LEN + len + MSG_CRC_LEN;
        }
        let at = torn_at.expect("three records were appended");
        flash.data[at + MSG_COMMIT_AT] = 0xFF;

        let mut log = MsgLog::mount(&mut flash, MSG_SECTOR_LEN).expect("remount");
        let mut seen = [const {
            Str {
                buf: [0u8; 32],
                len: 0,
            }
        }; 4];
        let mut n = 0;
        log.scan_newest_first(|record| {
            seen[n] = Str::new(record.payload);
            n += 1;
            true
        });
        assert_eq!(n, 2, "the torn record is refused; the others survive");
        assert_eq!(seen[0].as_str(), "after");
        assert_eq!(seen[1].as_str(), "kept");
        // The log still appends after the tear.
        log.append(b"later").expect("append after a torn record");
        let mut first = Str::new(b"");
        log.scan_newest_first(|record| {
            first = Str::new(record.payload);
            false
        });
        assert_eq!(first.as_str(), "later");
    }

    #[test]
    fn an_oversized_payload_is_refused_without_touching_flash() {
        let mut log = MsgLog::mount(MemFlash::<8192>::erased(), MSG_SECTOR_LEN).expect("mount");
        let big = [0u8; MSG_PAYLOAD_MAX + 1];
        assert!(matches!(log.append(&big), Err(MsgError::TooBig)));
        // A payload that fits the constant but not the sector (small sectors) is refused too:
        // a 512-byte sector holds a record of at most 512 - 11 = 501 payload bytes.
        let mut small = MsgLog::mount(MemFlash::<8192>::erased(), 512).expect("mount");
        let payload = [0u8; 505];
        assert!(matches!(small.append(&payload), Err(MsgError::TooBig)));
        // Nothing was written: the region still mounts as blank.
        let mut again = MsgLog::mount(MemFlash::<8192>::erased(), MSG_SECTOR_LEN).expect("mount");
        let mut n = 0;
        again.scan_newest_first(|_| {
            n += 1;
            true
        });
        assert_eq!(n, 0);
    }

    #[test]
    fn a_one_sector_region_is_refused() {
        assert!(matches!(
            MsgLog::mount(MemFlash::<4096>::erased(), MSG_SECTOR_LEN),
            Err(MsgError::TooSmall)
        ));
    }

    #[test]
    fn the_index_and_point_read_agree_with_the_scan() {
        let mut log = MsgLog::mount(MemFlash::<16384>::erased(), MSG_SECTOR_LEN).expect("mount");
        let mut appends = 0;
        for i in 0..40u32 {
            let payload = [i as u8; 24];
            log.append(&payload).expect("append");
            appends += 1;
        }
        let mut index = [RecordLoc {
            seq: 0,
            at: 0,
            len: 0,
        }; 8];
        let kept = log.index(&mut index);
        // 40 records, 8 kept: the NEWEST eight, ascending (seqs start at 1).
        assert_eq!(kept, 8);
        assert_eq!(index[0].seq, (40 - 8 + 1) as u32);
        assert_eq!(index[7].seq, 40);
        // A point read returns the same payload the scan hands out, CRC-verified. The
        // payload of the i-th append (seq = i+1) is `[i; 24]`.
        let mut buf = [0u8; MSG_PAYLOAD_MAX];
        for loc in &index {
            let read = log.read_at(loc.at, &mut buf).expect("read_at");
            assert_eq!((read.seq, read.len as usize), (loc.seq, loc.len as usize));
            assert_eq!(buf[..read.len as usize], [(loc.seq - 1) as u8; 24]);
        }
        // An offset that is not a record header is refused, never guessed at.
        assert!(log.read_at(index[0].at + 1, &mut buf).is_err());
        // A buffer too small for the payload is refused before any write into it.
        let mut tiny = [0u8; 4];
        assert!(matches!(
            log.read_at(index[0].at, &mut tiny),
            Err(MsgError::TooBig)
        ));
    }

    #[test]
    fn append_reports_where_the_record_landed() {
        let mut log = MsgLog::mount(MemFlash::<8192>::erased(), MSG_SECTOR_LEN).expect("mount");
        let first = log.append(b"one").expect("append");
        let second = log.append(b"two").expect("append");
        assert_eq!(second.seq, first.seq + 1);
        assert!(second.at > first.at);
        let mut buf = [0u8; MSG_PAYLOAD_MAX];
        let read = log.read_at(first.at, &mut buf).expect("read_at");
        assert_eq!((read.seq, read.len as usize), (first.seq, 3));
        assert_eq!(&buf[..3], b"one");
    }

    #[test]
    fn mount_erases_junk_sectors_so_the_first_records_survive() {
        // A region that predates the log: garbage everywhere, nothing shaped like a record.
        // NOR programming can only clear bits, so appending over junk without an erase
        // would corrupt the very records the log exists to keep — mount cleans instead.
        let mut flash = MemFlash::<8192>::erased();
        flash.data[..4096].copy_from_slice(&[0x37; 4096]);
        flash.data[4096..4096 + 64].copy_from_slice(&[0x00; 64]);
        let mut log = MsgLog::mount(flash, MSG_SECTOR_LEN).expect("mount");
        let loc = log.append(b"survives").expect("append");
        // Remount: the record written over cleaned sectors verifies, byte for byte.
        let mut again = MsgLog::mount(log.flash, MSG_SECTOR_LEN).expect("remount");
        let mut buf = [0u8; MSG_PAYLOAD_MAX];
        let read = again.read_at(loc.at, &mut buf).expect("read_at");
        assert_eq!(&buf[..read.len as usize], b"survives");
    }
}
