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
//! The scratch buffer is one 512-byte block, owned by the adapter — no allocation, and
//! no 4 KiB sector static: SD needs no erase-before-write.

use crate::store::{Error, Flash};
use cyd_sd::sd::{BLOCK_LEN, Card, CsPin, SdError, SpiByte};

/// An SD card presenting [`Flash`] semantics: byte-addressed, erased = 0xFF.
pub struct SdFlash<S: SpiByte, C: CsPin> {
    card: Card<S, C>,
    scratch: [u8; BLOCK_LEN],
}

impl<S: SpiByte, C: CsPin> SdFlash<S, C> {
    pub fn new(card: Card<S, C>) -> Self {
        Self {
            card,
            scratch: [0; BLOCK_LEN],
        }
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
            self.card
                .read_block(block as u32, &mut self.scratch)
                .map_err(Self::flash_err)?;
            buf[done..done + take].copy_from_slice(&self.scratch[inside..inside + take]);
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
            self.card
                .read_block(block as u32, &mut self.scratch)
                .map_err(Self::flash_err)?;
            self.scratch[inside..inside + take].copy_from_slice(&data[done..done + take]);
            self.card
                .write_block(block as u32, &self.scratch)
                .map_err(Self::flash_err)?;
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
            } else {
                self.card
                    .read_block(block as u32, &mut self.scratch)
                    .map_err(Self::flash_err)?;
                self.scratch[start..end].fill(0xFF);
                self.card
                    .write_block(block as u32, &self.scratch)
                    .map_err(Self::flash_err)?;
            }
        }
        Ok(())
    }

    fn len(&self) -> usize {
        self.card.capacity_bytes() as usize
    }
}
