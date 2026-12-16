//! A scripted mock SD card: an honest-enough implementation of the SPI-mode protocol
//! for the host tests to assert the core against (`tests/card.rs` here, the
//! `Flash`-adapter tests in `cyd-board`).
//!
//! "Honest-enough" means it parses the byte stream the way a real card does — commands
//! recognised from `0x40|idx` framing, responses queued as a card would emit them,
//! data blocks consumed after the 0xFE token, busy phases modelled as a run of 0x00
//! bytes — not that it validates CRCs (the core never enables CRC checking, so the mock
//! doesn't model them either). Fault injection is explicit: no card, slow init, bad
//! voltage echo, rejected writes, reads that never return a token, and busy lines of
//! configurable length. All buffers are fixed-size: the crate is `no_std`.

use crate::sd::{CsPin, SpiByte};

/// The mock card's block count: 64 blocks = 32 KiB — deliberately equal to the capacity
/// the default CSD (v1, small) declares, so an address the core accepts is also one the
/// array actually backs (a CSD that promises more than the array holds would turn every
/// out-of-window write into a silent drop, the one bug a mock must never have). A test
/// that overrides the CSD (`with_csd`) must not write past the array.
pub const MOCK_BLOCK_COUNT: usize = 64;

/// One CSD v1 register describing this 32 KiB card:
/// capacity = (C_SIZE+1) << (C_SIZE_MULT + 2 + READ_BL_LEN) = 16 << 11.
pub fn csd_v1_small() -> [u8; 16] {
    let mut csd = [0u8; 16];
    csd[0] = 0x00; // CSD structure v1
    csd[5] = 0x09; // READ_BL_LEN = 9 (512-byte blocks)
    // C_SIZE = 15 lives in bytes 6..=8 (low 2 of 6, all of 7, top 2 of 8).
    csd[7] = 0x03; // << 2 → 12
    csd[8] = 0xC0; // >> 6 → 3 → C_SIZE = 15
    // C_SIZE_MULT = 0: bytes 9 (low 2) and 10 (top bit) zero.
    csd
}

/// One CSD v2 register describing a 512 KiB card (C_SIZE = 0 ⇒ (0+1) × 512 KiB).
/// Parse-only: a card claiming 512 KiB is NOT backed by the 64-block array, so tests
/// using this may only init and read the capacity, never touch a block past 64.
pub fn csd_v2_512kib() -> [u8; 16] {
    let mut csd = [0u8; 16];
    csd[0] = 0x40; // CSD structure v2; C_SIZE = 0 lives in bytes 7..=9, all zero here.
    csd
}

/// One CID register with a manufacturer ID the tests can check for.
pub fn cid_with_mid(mid: u8) -> [u8; 16] {
    let mut cid = [0u8; 16];
    cid[0] = mid;
    cid[3..9].copy_from_slice(b"MOCK01");
    cid
}

#[derive(Default)]
struct CmdBuf {
    bytes: [u8; 6],
    seen: usize,
}

enum WriteState {
    /// Waiting for the 0xFE start token (the idle byte before it is swallowed).
    AwaitToken,
    /// Collecting 512 data bytes + 2 CRC bytes.
    Collecting,
}

/// A data read in flight: busy bytes first (a run of 0x00), then the 0xFE token, then
/// `len` data bytes and two CRC bytes — streamed one byte per xfer, because a block
/// does not fit any sane response queue. `len` is 16 for the registers (CSD/CID) and
/// 512 for a block: the card sends exactly as many bytes as the register holds.
struct ReadStream {
    busy_left: usize,
    block: [u8; 512],
    len: usize,
    /// Bytes served after the token: 1..=len data, then the two CRC bytes.
    served: usize,
}

/// The mock card. Everything defaults to a healthy SDHC card that answers immediately.
pub struct MockCard {
    pub blocks: [[u8; 512]; MOCK_BLOCK_COUNT],
    selected: bool,
    cmd: Option<CmdBuf>,
    write: Option<WriteState>,
    write_index: usize,
    write_buf: Option<[u8; 512]>,
    write_got: usize,
    read_stream: Option<ReadStream>,
    resp: [u8; 40],
    resp_at: usize,
    resp_len: usize,
    /// The CSD the mock answers CMD9 with.
    csd: [u8; 16],
    // Fault knobs.
    pub present: bool,
    pub cmd0_rounds_needed: usize,
    cmd0_rounds_seen: usize,
    pub v1_card: bool,
    pub bad_voltage_echo: bool,
    pub reject_writes: bool,
    pub eat_reads: bool,
    /// Bytes of 0x00 (busy) the card holds before a data token on reads.
    pub read_busy_bytes: usize,
    /// Bytes of 0x00 (busy) the card holds after a write's response token.
    pub write_busy_bytes: usize,
    /// Total bytes transferred — the tests assert the core's byte-based timeouts.
    pub bytes_seen: usize,
}

impl Default for MockCard {
    fn default() -> Self {
        Self::new()
    }
}

impl MockCard {
    pub fn new() -> Self {
        Self {
            blocks: [[0xFF; 512]; MOCK_BLOCK_COUNT],
            // A bus mock is not wired to the CS object (Card takes separate bus and CS
            // values), so start selected: the core selects before every command anyway,
            // and a single-object mock (bus+CS in one) still exercises deselect via the
            // CsPin impl below.
            selected: true,
            cmd: None,
            write: None,
            write_index: 0,
            write_buf: None,
            write_got: 0,
            read_stream: None,
            resp: [0; 40],
            resp_at: 0,
            resp_len: 0,
            csd: csd_v1_small(),
            present: true,
            cmd0_rounds_needed: 0,
            cmd0_rounds_seen: 0,
            v1_card: false,
            bad_voltage_echo: false,
            reject_writes: false,
            eat_reads: false,
            read_busy_bytes: 0,
            write_busy_bytes: 3,
            bytes_seen: 0,
        }
    }

    /// The capacity the mock's CSD declares (decoded by the same formulas the core
    /// uses — the tests assert the two agree).
    pub fn capacity_bytes(&self) -> u64 {
        let csd = &self.csd;
        if csd[0] >> 6 == 0 {
            let read_bl_len = (csd[5] & 0x0F) as u32;
            let c_size =
                (((csd[6] & 0x03) as u32) << 10) | ((csd[7] as u32) << 2) | ((csd[8] >> 6) as u32);
            let c_size_mult = (((csd[9] & 0x03) as u32) << 1) | ((csd[10] >> 7) as u32);
            u64::from(c_size + 1) << (c_size_mult + 2 + read_bl_len)
        } else {
            let c_size =
                (((csd[7] & 0x3F) as u32) << 16) | ((csd[8] as u32) << 8) | (csd[9] as u32);
            u64::from(c_size + 1) * 512 * 1024
        }
    }

    /// Answer CMD9 with a different CSD register (see the `csd_v2_512kib` caveat).
    pub fn with_csd(mut self, csd: [u8; 16]) -> Self {
        self.csd = csd;
        self
    }

    /// Drop the block array — for a MockCard used only in the CS role, where the array
    /// would be dead weight on the test thread's stack.
    pub fn into_cs_only(self) -> MockCs {
        let _ = self;
        MockCs
    }

    fn queue(&mut self, bytes: &[u8]) {
        let room = self.resp.len() - self.resp_len;
        let n = bytes.len().min(room);
        self.resp[self.resp_len..self.resp_len + n].copy_from_slice(&bytes[..n]);
        self.resp_len += n;
    }

    fn finish_write(&mut self) {
        let reject = self.reject_writes;
        let index = self.write_index;
        let busy = self.write_busy_bytes;
        self.write = None;
        if !reject
            && let Some(bytes) = self.write_buf.take()
            && index < MOCK_BLOCK_COUNT
        {
            self.blocks[index] = bytes;
        }
        self.write_buf = None;
        self.queue(&[if reject { 0x0B } else { 0x05 }]);
        for _ in 0..busy {
            self.queue(&[0x00]);
        }
    }

    fn handle_command(&mut self, idx: u8, arg: u32) {
        if !self.present {
            return; // silence: every read is 0xFF
        }
        match idx {
            0 => {
                self.cmd0_rounds_seen += 1;
                if self.cmd0_rounds_seen > self.cmd0_rounds_needed {
                    self.queue(&[0x01]);
                } else {
                    self.queue(&[0xFF]); // still powering up / wedged
                }
            }
            8 => {
                if self.v1_card {
                    self.queue(&[0x05]); // illegal command
                } else {
                    let echo = if self.bad_voltage_echo { 0x55 } else { 0xAA };
                    self.queue(&[0x01, 0x00, 0x00, 0x01, echo]);
                }
            }
            9 => {
                let mut block = [0u8; 512];
                block[..16].copy_from_slice(&self.csd);
                self.queue(&[0x00]);
                self.read_stream = Some(ReadStream {
                    busy_left: self.read_busy_bytes,
                    block,
                    len: 16,
                    served: 0,
                });
            }
            10 => {
                let mut block = [0u8; 512];
                block[..16].copy_from_slice(&cid_with_mid(0x42));
                self.queue(&[0x00]);
                self.read_stream = Some(ReadStream {
                    busy_left: self.read_busy_bytes,
                    block,
                    len: 16,
                    served: 0,
                });
            }
            17 => {
                if self.eat_reads {
                    // R1 ok, then silence: the read never delivers a token.
                    self.queue(&[0x00]);
                    return;
                }
                let index = (arg as usize).min(MOCK_BLOCK_COUNT - 1);
                let block = self.blocks[index]; // copy out: queue borrows self.resp
                self.queue(&[0x00]);
                self.read_stream = Some(ReadStream {
                    busy_left: self.read_busy_bytes,
                    block,
                    len: 512,
                    served: 0,
                });
            }
            24 => {
                self.queue(&[0x00]);
                self.write_index = arg as usize;
                self.write = Some(WriteState::AwaitToken);
            }
            32 | 33 => {
                self.queue(&[0x00]);
            }
            38 => {
                self.queue(&[0x00]);
                for _ in 0..5 {
                    self.queue(&[0x00]); // busy
                }
            }
            55 => {
                self.queue(&[0x01]);
            }
            41 => {
                // Ready in one round; the core's retry loop tolerates the haste.
                self.queue(&[0x00]);
            }
            58 => {
                // OCR: CCS=1 (SDHC), 3.3 V window.
                self.queue(&[0x00, 0xC0, 0xFF, 0x80, 0x00]);
            }
            _ => {
                self.queue(&[0x05]); // illegal command bit
            }
        }
    }
}

impl SpiByte for MockCard {
    fn xfer(&mut self, out: u8) -> u8 {
        self.bytes_seen += 1;
        // A queued answer always goes out first — the card responds to clocks the host
        // spends waiting, regardless of what byte the host is sending.
        if self.resp_at < self.resp_len {
            let b = self.resp[self.resp_at];
            self.resp_at += 1;
            if self.resp_at == self.resp_len {
                self.resp_at = 0;
                self.resp_len = 0;
            }
            return b;
        }
        if self.read_stream.is_some() {
            let mut b = 0xFF;
            let mut done = false;
            if let Some(rs) = self.read_stream.as_mut() {
                if rs.busy_left > 0 {
                    // The card holds DAT0 low (busy) before the token when configured.
                    rs.busy_left -= 1;
                    return 0x00;
                }
                b = if rs.served == 0 {
                    0xFE
                } else if rs.served <= rs.len {
                    rs.block[rs.served - 1]
                } else {
                    0xFF // the two CRC bytes
                };
                rs.served += 1;
                done = rs.served > rs.len + 2;
            }
            if done {
                self.read_stream = None;
            }
            return b;
        }
        if !self.selected {
            return 0xFF;
        }
        if let Some(state) = &mut self.write {
            return match state {
                WriteState::AwaitToken => {
                    if out == 0xFE {
                        self.write = Some(WriteState::Collecting);
                        self.write_buf = Some([0u8; 512]);
                        self.write_got = 0;
                    }
                    0xFF
                }
                WriteState::Collecting => {
                    let g = self.write_got;
                    if g < 512
                        && let Some(buf) = &mut self.write_buf
                    {
                        buf[g] = out;
                    }
                    self.write_got = g + 1;
                    if self.write_got == 514 {
                        self.finish_write();
                    }
                    0xFF
                }
            };
        }
        // Command framing: 0x40|idx, 4 arg bytes, 1 CRC byte.
        match &mut self.cmd {
            None => {
                if out & 0xC0 == 0x40 {
                    let mut cb = CmdBuf::default();
                    cb.bytes[0] = out;
                    cb.seen = 1;
                    self.cmd = Some(cb);
                }
            }
            Some(cb) => {
                cb.bytes[cb.seen] = out;
                cb.seen += 1;
                if cb.seen == 6 {
                    let idx = cb.bytes[0] & 0x3F;
                    let arg =
                        u32::from_be_bytes([cb.bytes[1], cb.bytes[2], cb.bytes[3], cb.bytes[4]]);
                    self.cmd = None;
                    self.handle_command(idx, arg);
                }
            }
        }
        0xFF
    }
}

impl CsPin for MockCard {
    fn select(&mut self) {
        self.selected = true;
    }

    fn deselect(&mut self) {
        self.selected = false;
        self.cmd = None; // a real card drops a partial command when CS rises
    }
}

/// A chip-select with no storage: the CS role needs only the selected flag.
pub struct MockCs;

impl CsPin for MockCs {
    fn select(&mut self) {}

    fn deselect(&mut self) {}
}
