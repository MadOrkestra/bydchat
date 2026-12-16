//! `store::Flash` over an SD card: the adapter that lets the node's proven record log
//! (`crate::store`) run on the microSD slot (issue #139; the decision is recorded in
//! `docs/research/10-sd-card.md` §4 — raw blocks, not a filesystem).
//!
//! Semantics, matched to what the log expects of NOR flash:
//!
//! - **read** — whole-block reads assembled into the caller's slice; the log asks for
//!   record-sized slices at arbitrary offsets, the card only speaks 512-byte blocks.
//! - **write** — read-modify-write per covering block: SD writes are block-granular and
//!   the log patches arbitrary byte ranges.
//! - **erase** — a **software 0xFF fill**, never CMD38: the log's records treat 0xFF as
//!   "erased" (commit byte last, tombstones, compaction staging), and an SD card's
//!   post-erase read state is implementation-defined. The card's FTL absorbs the write
//!   amplification; our concern is the semantics.
//!
//! The adapter carries a **one-block read cache**, and the cache doubles as the
//! write's read-modify-write scratch — one 512-byte buffer total, no allocation, and
//! no 4 KiB sector static (SD needs no erase-before-write). The cache exists because
//! the log scans step through records that share a block, and over the bit-banged bus
//! (~300-500 kbit/s, bringup-log §6zz-3) every repeated block read costs ~10-20 ms:
//! it turns a sector's ~50-record scan from ~50 block reads into ~9. One block, no
//! policy: any write or erase that touches the cached block drops it.

use crate::store::{Error, Flash};
use cyd_sd::sd::{BLOCK_LEN, Card, CsPin, SdError, SpiByte};

/// An SD card presenting [`Flash`] semantics: byte-addressed, erased = 0xFF.
pub struct SdFlash<S: SpiByte, C: CsPin> {
    card: Card<S, C>,
    /// Block-granular cache and RMW scratch in one buffer.
    cache: [u8; BLOCK_LEN],
    /// The block held in `cache`; `usize::MAX` = nothing cached.
    cached_at: usize,
}

impl<S: SpiByte, C: CsPin> SdFlash<S, C> {
    pub fn new(card: Card<S, C>) -> Self {
        Self {
            card,
            cache: [0; BLOCK_LEN],
            cached_at: usize::MAX,
        }
    }

    /// Read one whole block into the cache (a hit is a copy-free no-op); the caller
    /// then reads `self.cache`. Disjoint field borrows keep this E0499-free.
    fn cache_block(&mut self, block: usize) -> Result<(), Error> {
        if self.cached_at != block {
            self.card
                .read_block(block as u32, &mut self.cache)
                .map_err(Self::flash_err)?;
            self.cached_at = block;
        }
        Ok(())
    }

    /// The cache is stale for `block` after the card's copy of it changed.
    fn drop_cache_for(&mut self, block: usize) {
        if self.cached_at == block {
            self.cached_at = usize::MAX;
        }
    }

    /// Patch `cache[start..end]` and write the block back to the card.
    fn write_back(
        &mut self,
        block: usize,
        start: usize,
        end: usize,
        data: &[u8],
    ) -> Result<(), Error> {
        self.cache[start..end].copy_from_slice(data);
        self.card
            .write_block(block as u32, &self.cache)
            .map_err(Self::flash_err)?;
        self.drop_cache_for(block);
        Ok(())
    }

    /// Initialise the card (idempotent) and report its capacity — a caller that wants
    /// to size its `Region` window from the real card.
    pub fn init(&mut self) -> Result<u64, SdError> {
        let info = self.card.init()?;
        Ok(info.capacity_bytes)
    }

    /// The underlying card, for a caller that needs more than the `Flash` surface.
    pub fn card(&mut self) -> &mut Card<S, C> {
        &mut self.card
    }

    /// The card back out of the adapter (tests remount a log over the same card).
    pub fn into_inner_card(self) -> Card<S, C> {
        self.card
    }

    /// `Flash::Error::Flash` for every card error: the store's contract is that any
    /// refusal is [`Error::Flash`] (crate::store §Flash) — the specific `SdError` is for
    /// the log line a caller prints at the failure site.
    fn flash_err(e: SdError) -> Error {
        let _ = e; // callers who want the detail call the card API directly
        Error::Flash
    }
}

impl<S: SpiByte, C: CsPin> Flash for SdFlash<S, C> {
    fn read(&mut self, offset: usize, buf: &mut [u8]) -> Result<(), Error> {
        if offset + buf.len() > self.card.capacity_bytes() as usize {
            return Err(Error::Flash);
        }
        let mut done = 0;
        while done < buf.len() {
            let at = offset + done;
            let block = at / BLOCK_LEN;
            let inside = at % BLOCK_LEN;
            let take = (BLOCK_LEN - inside).min(buf.len() - done);
            self.cache_block(block)?;
            buf[done..done + take].copy_from_slice(&self.cache[inside..inside + take]);
            done += take;
        }
        Ok(())
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), Error> {
        if offset + data.len() > self.card.capacity_bytes() as usize {
            return Err(Error::Flash);
        }
        let mut done = 0;
        while done < data.len() {
            let at = offset + done;
            let block = at / BLOCK_LEN;
            let inside = at % BLOCK_LEN;
            let take = (BLOCK_LEN - inside).min(data.len() - done);
            self.cache_block(block)?;
            self.write_back(block, inside, inside + take, &data[done..done + take])?;
            done += take;
        }
        Ok(())
    }

    fn erase(&mut self, offset: usize, len: usize) -> Result<(), Error> {
        if offset + len > self.card.capacity_bytes() as usize {
            return Err(Error::Flash);
        }
        let first = offset / BLOCK_LEN;
        let last = (offset + len - 1) / BLOCK_LEN;
        for block in first..=last {
            let start = if block == first {
                offset % BLOCK_LEN
            } else {
                0
            };
            let end = if block == last {
                (offset + len - 1) % BLOCK_LEN + 1
            } else {
                BLOCK_LEN
            };
            if start == 0 && end == BLOCK_LEN {
                self.card
                    .write_block(block as u32, &[0xFF; BLOCK_LEN])
                    .map_err(Self::flash_err)?;
                self.drop_cache_for(block);
            } else {
                self.cache_block(block)?;
                self.write_back(block, start, end, &[0xFF; BLOCK_LEN][..end - start])?;
            }
        }
        Ok(())
    }

    fn len(&self) -> usize {
        self.card.capacity_bytes() as usize
    }
}
