//! The SD card in SPI mode: init, block read/write, erase — the sequence `probe21`
//! proved on both bench boards (bringup-log §6zz-3), generic over the bus so it can be
//! host-tested against a mock card (`tests/card.rs`).
//!
//! Sources: SD Physical Layer Simplified Spec 6.0 §7 (SPI mode protocol); the bench
//! measurements cited inline. Wire decisions:
//!
//! - Only SDv2 (SDHC/SDXC) is fully driven; an SDv1 card (CMD8 illegal) is detected and
//!   reported as [`SdError::NotSd`] rather than half-supported — every card on the bench
//!   and any card bought this decade is v2, and carrying the SDSC byte-addressing path
//!   would be untested code (AGENTS.md §4: correctness is proven off-target or it does
//!   not ship).
//! - CRCs are never checked on received data (SPI mode has the CRC-off option disabled
//!   by default; we do not send CMD59), and dummy CRCs are sent on commands and writes.
//! - Timeouts are **byte counts**: [`R1_TRIES`], [`TOKEN_TRIES`], [`BUSY_TRIES`],
//!   [`IDLE_TRIES`] — generous against the bench's observed timings (a card answers R1
//!   within a byte, holds busy well under a thousand bytes at the honest clock) and
//!   deterministic under test.

/// One data block, the only size SDHC/SDXC speaks.
pub const BLOCK_LEN: usize = 512;

/// How many transferred bytes an R1 answer may take (spec: within 8; doubled for margin).
const R1_TRIES: usize = 16;

/// How many bytes the write data-response token may take to appear (bench: 1-2; Nwr is
/// unbounded in the spec, and a busy byte here is `0x00`, which does not match the token
/// shape, so polling is safe).
const DATA_RESP_TRIES: usize = 16;

/// How many bytes a data token (0xFE) may take to arrive — covers the card holding busy
/// from a previous write while it finishes programming (bench run 5/7 evidence).
const TOKEN_TRIES: usize = 8192;

/// How many bytes the busy line may be held after a write or erase (bench: well under
/// 1000; spec allows the program duration, which at the honest clock is far below this).
const BUSY_TRIES: usize = 16384;

/// How many idle bytes of clock bath + CMD0 retries the init may take (bench run 4: a
/// wedged card never answers, a healthy one answers on the first round).
const INIT_ROUNDS: usize = 250;

/// How many ACMD41 rounds until the card must leave the busy state (spec: 1 s window;
/// each round transfers ~30 bytes, so 250 rounds is far past any real card's need at the
/// honest clock).
const ACMD41_ROUNDS: usize = 250;

/// Errors are typed and printed by the caller, never panicked on: the card is untrusted
/// input and also removable media — nothing on it is worth halting the node for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SdError {
    /// CMD0 never returned idle: nothing in the slot, or the wiring is not as claimed.
    NoCard,
    /// CMD8's echo did not return 0xAA on a card that claimed v2.
    VoltageMismatch,
    /// An SDv1/MMC-shaped card (CMD8 illegal) — deliberately unsupported, see the module
    /// docs.
    NotSd,
    /// ACMD41 never brought the card to ready.
    InitTimeout,
    /// A command that must answer R1=0 answered something else.
    CommandRejected { cmd: u8, r1: u8 },
    /// A data token never arrived within the byte budget.
    ReadTimeout,
    /// The card's write data-response token was not "accepted" (0bxxx0101).
    WriteRejected { token: u8 },
    /// The card held the busy line past the byte budget after a write or erase.
    BusyTimeout,
    /// The block index is past the capacity the card reported.
    AddressOutOfRange { index: u32 },
}

impl SdError {
    /// A short human-readable phrase for log lines; the `Debug` payload carries details.
    pub fn describe(self) -> &'static str {
        match self {
            SdError::NoCard => "no card (CMD0 got no idle)",
            SdError::VoltageMismatch => "CMD8 echo mismatch",
            SdError::NotSd => "card is not SD v2 (SDv1/MMC unsupported)",
            SdError::InitTimeout => "card never left the busy state during init",
            SdError::CommandRejected { .. } => "command rejected",
            SdError::ReadTimeout => "data token never arrived",
            SdError::WriteRejected { .. } => "write rejected by card",
            SdError::BusyTimeout => "card stayed busy after write/erase",
            SdError::AddressOutOfRange { .. } => "block index past capacity",
        }
    }
}

/// What the card told us about itself, decoded from OCR/CSD.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CardInfo {
    /// SDHC/SDXC: addresses are 512-byte block indices (SDSC byte addressing is not
    /// supported, see the module docs).
    pub sdhc: bool,
    /// From CSD: (C_SIZE+1) × 512 KiB (v2) or the v1 formula, in bytes.
    pub capacity_bytes: u64,
}

/// The full-duplex byte transfer the bit-banged bus (and the tests' mock) provide.
/// SD-SPI is always full duplex: the card samples MOSI on the clock we generate while
/// shifting out MISO, so one byte in costs one byte out.
pub trait SpiByte {
    /// Shifts `out` out and one byte in, SPI mode 0 (sample on the rising edge).
    fn xfer(&mut self, out: u8) -> u8;
}

/// Chip select, kept as a trait so the host tests can observe selection changes.
pub trait CsPin {
    /// CS low: the card listens.
    fn select(&mut self);
    /// CS high: the card ignores the bus.
    fn deselect(&mut self);
}

/// An SD card in SPI mode, addressed in 512-byte blocks.
///
/// Generic over [`SpiByte`] and [`CsPin`]: on target these are the bit-banged GPIO
/// pair (`crate::spi`), in the host tests a scripted mock card.
pub struct Card<S: SpiByte, C: CsPin> {
    spi: S,
    cs: C,
    sdhc: bool,
    capacity_bytes: u64,
}

impl<S: SpiByte, C: CsPin> Card<S, C> {
    pub fn new(spi: S, cs: C) -> Self {
        Self {
            spi,
            cs,
            sdhc: false,
            capacity_bytes: 0,
        }
    }

    /// The card's capacity in bytes, valid after a successful [`Self::init`].
    pub fn capacity_bytes(&self) -> u64 {
        self.capacity_bytes
    }

    /// Read-only access to the bus — the tests assert on the mock's internal state
    /// (byte counters, block contents) through this.
    pub fn bus(&self) -> &S {
        &self.spi
    }

    /// One idle byte with the bus released (both lines idle-high).
    fn idle_byte(&mut self) -> u8 {
        self.spi.xfer(0xFF)
    }

    /// Release the card, with the trailing idle byte the spec wants after CS rises.
    fn release(&mut self) {
        self.cs.deselect();
        let _ = self.idle_byte();
    }

    /// Drain the busy line (card holds DAT0/MISO low) within [`BUSY_TRIES`] bytes.
    /// The caller owns CS.
    fn wait_ready(&mut self) -> Result<(), SdError> {
        for _ in 0..BUSY_TRIES {
            if self.idle_byte() != 0x00 {
                return Ok(());
            }
        }
        Err(SdError::BusyTimeout)
    }

    /// The state a failed call leaves the card in: drain busy, release CS. Every error
    /// path in this module goes through here — a card left mid-write by a board reset
    /// wedges until a power cycle (bench run 4), so the bus is always left clean.
    fn settle(&mut self) {
        self.cs.select();
        let _ = self.wait_ready();
        self.release();
    }

    /// Send a command (with its 7-bit CRC; SPI mode ignores CRCs other than CMD0/CMD8
    /// unless CMD59 enabled them — we never send it) and read the R1 answer.
    /// The caller owns chip select.
    fn cmd(&mut self, index: u8, arg: u32) -> u8 {
        let crc: u8 = match index {
            0 => 0x95,
            8 => 0x87,
            _ => 0x01,
        };
        let _ = self.idle_byte(); // one idle byte with CS low before the command
        let _ = self.spi.xfer(0x40 | index);
        let _ = self.spi.xfer((arg >> 24) as u8);
        let _ = self.spi.xfer((arg >> 16) as u8);
        let _ = self.spi.xfer((arg >> 8) as u8);
        let _ = self.spi.xfer(arg as u8);
        let _ = self.spi.xfer(crc | 0x01); // end bit set
        // R1 is 0x0rrrrrrr, bit 7 clear; the card answers within 8 bytes.
        let mut r1 = 0xFF;
        for _ in 0..R1_TRIES {
            r1 = self.idle_byte();
            if r1 & 0x80 == 0 {
                break;
            }
        }
        r1
    }

    /// Wait for a data-block token (0xFE) within [`TOKEN_TRIES`] bytes, then read `buf`
    /// plus the two CRC bytes the card appends. Anything that is not 0xFE is waited out:
    /// 0xFF is idle and 0x00 is the card holding busy (it may re-assert busy during the
    /// next command while a previous write finishes programming — bench run 5/7).
    fn read_data(&mut self, buf: &mut [u8]) -> Result<(), SdError> {
        for _ in 0..TOKEN_TRIES {
            if self.idle_byte() == 0xFE {
                for slot in buf.iter_mut() {
                    *slot = self.idle_byte();
                }
                let _crc0 = self.idle_byte();
                let _crc1 = self.idle_byte();
                let _ = self.idle_byte(); // trailing idle byte
                return Ok(());
            }
        }
        Err(SdError::ReadTimeout)
    }

    /// Bring the card to idle and identify it. Idempotent; call before any block access.
    pub fn init(&mut self) -> Result<CardInfo, SdError> {
        // Idle-high bus, card deselected: the spec's ≥ 74-clock power-up bath, three
        // rounds of 10 bytes. A card left wedged by an earlier mid-write reset only
        // answers after this bath (bringup-log §6zz-3, run 4); a healthy card answers
        // on the first round regardless.
        for _ in 0..3 {
            self.cs.deselect();
            for _ in 0..10 {
                let _ = self.idle_byte();
            }
        }

        // CMD0: go idle. Retry the whole round until the card answers 0x01.
        let mut answered = false;
        for _ in 0..INIT_ROUNDS {
            self.cs.select();
            let r1 = self.cmd(0, 0);
            self.release();
            if r1 == 0x01 {
                answered = true;
                break;
            }
        }
        if !answered {
            self.settle();
            return Err(SdError::NoCard);
        }

        // CMD8 0x1AA: voltage check. Echo 0xAA ⇒ SDv2; illegal command ⇒ SDv1/MMC.
        self.cs.select();
        let r1 = self.cmd(8, 0x1AA);
        if r1 != 0x01 {
            self.release();
            self.settle();
            return Err(SdError::NotSd);
        }
        let mut r7 = [0u8; 4];
        for slot in r7.iter_mut() {
            *slot = self.idle_byte();
        }
        self.release();
        if r7[3] != 0xAA {
            self.settle();
            return Err(SdError::VoltageMismatch);
        }

        // ACMD41 (CMD55 + CMD41) with HCS until ready.
        let mut ready = false;
        for _ in 0..ACMD41_ROUNDS {
            self.cs.select();
            let _ = self.cmd(55, 0);
            self.release();
            self.cs.select();
            let r1 = self.cmd(41, 1 << 30);
            self.release();
            if r1 == 0x00 {
                ready = true;
                break;
            }
            if r1 & 0x04 != 0 {
                // Illegal command: not an SD card (e.g. MMC).
                self.settle();
                return Err(SdError::NotSd);
            }
        }
        if !ready {
            self.settle();
            return Err(SdError::InitTimeout);
        }

        // CMD58: OCR. CCS=1 ⇒ SDHC/SDXC, block addressing.
        self.cs.select();
        let r1 = self.cmd(58, 0);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 58, r1 });
        }
        let mut ocr = [0u8; 4];
        for slot in ocr.iter_mut() {
            *slot = self.idle_byte();
        }
        self.release();
        self.sdhc = ocr[0] & 0x40 != 0;

        // CMD9: CSD — capacity. (CMD10/CID is a bench-log nicety; callers who want the
        // CID can send it themselves via the public block-free path — not carried here
        // to keep this crate to what the stores need.)
        let mut csd = [0u8; 16];
        self.cs.select();
        let r1 = self.cmd(9, 0);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 9, r1 });
        }
        let decoded = self.read_data(&mut csd);
        self.release();
        decoded?;

        let capacity_bytes: u64 = if csd[0] >> 6 == 0 {
            // CSD v1: capacity = (C_SIZE+1) << (C_SIZE_MULT + 2 + READ_BL_LEN).
            // Untested on real hardware (both bench cards are v2) but pinned by the
            // host test against the spec formula.
            let read_bl_len = (csd[5] & 0x0F) as u32;
            let c_size =
                (((csd[6] & 0x03) as u32) << 10) | ((csd[7] as u32) << 2) | ((csd[8] >> 6) as u32);
            let c_size_mult = (((csd[9] & 0x03) as u32) << 1) | ((csd[10] >> 7) as u32);
            u64::from(c_size + 1) << (c_size_mult + 2 + read_bl_len)
        } else {
            // CSD v2: capacity = (C_SIZE+1) × 512 KiB.
            let c_size =
                (((csd[7] & 0x3F) as u32) << 16) | ((csd[8] as u32) << 8) | (csd[9] as u32);
            u64::from(c_size + 1) * 512 * 1024
        };
        self.capacity_bytes = capacity_bytes;

        Ok(CardInfo {
            sdhc: self.sdhc,
            capacity_bytes,
        })
    }

    /// Read the card identification register (CMD10) — the bench-log nicety (manufacturer
    /// ID, product name, serial). Not needed by the stores; cheap enough to call once.
    pub fn cid(&mut self) -> Result<[u8; 16], SdError> {
        self.cs.select();
        let r1 = self.cmd(10, 0);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 10, r1 });
        }
        let mut cid = [0u8; 16];
        let decoded = self.read_data(&mut cid);
        self.release();
        decoded?;
        Ok(cid)
    }

    /// Fill `CardInfo::mid` for a card already initialised — the probe-style log line.
    pub fn mid(&mut self) -> Result<u8, SdError> {
        Ok(self.cid()?[0])
    }

    fn check_address(&self, index: u32) -> Result<(), SdError> {
        let past_end = u64::from(index) * 512 >= self.capacity_bytes;
        if past_end || !self.sdhc {
            // Not SDHC ⇒ unsupported addressing (module docs); a non-initialised card
            // has capacity 0, which fails the same check.
            return Err(if self.sdhc {
                SdError::AddressOutOfRange { index }
            } else {
                SdError::NotSd
            });
        }
        Ok(())
    }

    /// Read one 512-byte block.
    pub fn read_block(&mut self, index: u32, buf: &mut [u8; BLOCK_LEN]) -> Result<(), SdError> {
        self.check_address(index)?;
        self.cs.select();
        let r1 = self.cmd(17, index);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 17, r1 });
        }
        let read = self.read_data(buf);
        self.release();
        if read.is_err() {
            self.settle();
        }
        read
    }

    /// Write one 512-byte block.
    ///
    /// The full completion sequence, which the bench proved matters end to end
    /// (bringup-log §6zz-3): data → dummy CRCs → data-response token (polled, shape
    /// `0bxxx0101` accepted) → **CS stays low through the whole busy phase** → 8
    /// trailing clocks with CS low → release.
    pub fn write_block(&mut self, index: u32, buf: &[u8; BLOCK_LEN]) -> Result<(), SdError> {
        self.check_address(index)?;
        self.cs.select();
        let r1 = self.cmd(24, index);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 24, r1 });
        }
        let _ = self.idle_byte();
        let _ = self.spi.xfer(0xFE); // start-of-block token
        for b in buf.iter() {
            let _ = self.spi.xfer(*b);
        }
        let _ = self.spi.xfer(0xFF); // dummy CRC low
        let _ = self.spi.xfer(0xFF); // dummy CRC high
        // The data-response token: bit 0 = 1 (end bit), bit 4 = 0; 0b00101 = accepted,
        // 0b01011 CRC error, 0b01101/0b01111 write error. Upper bits are undefined, so
        // poll on the shape, judge on the low five.
        let mut token = 0xFF;
        for _ in 0..DATA_RESP_TRIES {
            token = self.idle_byte();
            if token & 0x11 == 0x01 {
                break;
            }
        }
        if token & 0x1F != 0x05 {
            self.settle();
            return Err(SdError::WriteRejected { token });
        }
        // Accepted: CS stays LOW through the whole busy phase, then 8 trailing clocks
        // before release — both halves of this were measured as load-bearing.
        let ready = self.wait_ready();
        let _ = self.idle_byte();
        self.release();
        if ready.is_err() {
            self.settle();
        }
        ready
    }

    /// Erase a range of blocks with CMD32/33/38.
    ///
    /// Note for `Flash`-style users: the post-erase byte state of an SD card is
    /// implementation-defined (0x00 or 0xFF), so an adapter that must present NOR
    /// semantics ("erased reads as 0xFF") implements erase as a software 0xFF fill
    /// instead — see `cyd_board::sd_flash`.
    pub fn erase_blocks(&mut self, first: u32, last: u32) -> Result<(), SdError> {
        self.check_address(first)?;
        self.check_address(last)?;
        self.cs.select();
        let r1 = self.cmd(32, first);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 32, r1 });
        }
        self.release();
        self.cs.select();
        let r1 = self.cmd(33, last);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 33, r1 });
        }
        self.release();
        self.cs.select();
        let r1 = self.cmd(38, 0);
        if r1 != 0x00 {
            self.release();
            self.settle();
            return Err(SdError::CommandRejected { cmd: 38, r1 });
        }
        // CS low through the erase's busy, then the trailing clocks — same rule as the
        // write path.
        let ready = self.wait_ready();
        let _ = self.idle_byte();
        self.release();
        if ready.is_err() {
            self.settle();
        }
        ready
    }
}
