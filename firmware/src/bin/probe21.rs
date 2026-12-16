//! Throwaway P0.5 probe (`probe21`): **SD card bring-up over bit-banged SPI**.
//!
//! First hardware step of the SD-card work (issues #138/#139; the design is
//! `docs/research/10-sd-card.md`). The slot is documented on the CYD two-USB variant as
//! CS 5 / CLK 18 / MOSI 23 / MISO 19 — SPI3's native IOMUX pads — but `bringup-log.md`
//! §4b's SD row is still blank, and both general-purpose SPI controllers are already
//! taken (SPI2 display, SPI3 touch). This probe therefore bit-bangs the SD card's SPI
//! mode on those four GPIOs, which conflicts with nothing and is exactly fast enough:
//! card identification must run at ≤ 400 kHz anyway (SD spec part 1 §7).
//!
//! What it does, in order, each step printed with a `P-SD` prefix:
//!   1. ≥ 74 idle clocks with the card deselected (spec: 74+ while CS high);
//!   2. CMD0 → R1=0x01 (go idle; retries ~1 s, else "no card");
//!   3. CMD8 0x1AA → SDv2 if the echo returns; SDv1 path otherwise (ACMD41 arg 0);
//!   4. ACMD41 with HCS until ready (~1.5 s timeout);
//!   5. CMD58 → OCR, CCS decides SDHC (block addressing) vs SDSC (byte addressing);
//!   6. CMD10 / CMD9 → CID and CSD, printed raw with the product name and capacity;
//!   7. erase a 16-block test region (CMD32/33/38), write a deterministic pattern into
//!      8 of its blocks (CMD24), read it back block by block (CMD17) and verify —
//!      this is the "access" proof. It deliberately does NOT touch block 0 (the MBR /
//!      any filesystem) and does NOT create a filesystem: a real format is the storage
//!      layer's job (#139, `docs/research/10-sd-card.md` §4). The test region sits
//!      4 MiB in so a card that already carries data is only touched there.
//!   8. `P-SD RESULT: OK` or `P-SD RESULT: FAIL <step>`, then idle.
//!
//! No card data is trusted: every response is checked, every timeout is bounded, and
//! nothing panics on card input (AGENTS.md §4). Both boards run the same binary —
//! the probe is identity-free.
//!
//! Flash it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/probe21 ./flash-host.sh
//!
//! Sources (read 2026-12-16): SD Physical Layer Simplified Spec 6.0 §7 (SPI mode),
//! `docs/research/10-sd-card.md` §2–§4.

#![no_std]
#![no_main]

use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::main;
use esp_hal::time::{Duration, Instant};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("P-SD panic: {info}");
    halt();
}

/// The slot's documented wiring (bringup-log §4a candidate B, research/10 §2). These
/// constants document the claim; the pins are taken from the peripherals struct below,
/// so a wiring change is a compile-visible edit in `main` first.
const SD_TEST_BLOCK: u32 = 0x2000; // 4 MiB in (8192 × 512 B) — past any old partition table
const TEST_BLOCKS: usize = 8;
const ERASE_BLOCKS: usize = 16; // erased region covers the written blocks with margin

/// Idle forever after the probe is done or has failed: sleep between ticks like the
/// other probes do (clippy's `empty_loop` is right — a bare spin loop burns CPU for
/// nothing).
fn halt() -> ! {
    loop {
        hold(1000);
    }
}

/// Busy-wait at least `us` microseconds (p2's `hold`, which ran on this board).
fn hold(us: u32) {
    let start = Instant::now();
    let want = Duration::from_micros(us as u64);
    while start.elapsed() < want {}
}

/// Errors are typed and printed, never panicked on — the card is untrusted input.
/// (The probe's fatal steps — no card, init/voltage timeouts — print their own
/// `P-SD RESULT: FAIL` line directly; these are the errors the library-style paths
/// propagate.)
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum SdError {
    /// A data token (0xFE) never arrived.
    ReadTimeout,
    /// The card rejected a write (data response token not 0bxxx00101).
    WriteRejected { token: u8 },
    /// A command that must answer R1=0 answered something else (printed with its R1).
    CommandRejected { cmd: u8, r1: u8 },
    /// The card stayed busy after a write/erase past the busy timeout.
    BusyTimeout,
}

impl SdError {
    fn describe(self) -> &'static str {
        match self {
            SdError::ReadTimeout => "data token never arrived",
            SdError::WriteRejected { .. } => "write rejected by card",
            SdError::CommandRejected { .. } => "command rejected",
            SdError::BusyTimeout => "card stayed busy after write/erase",
        }
    }
}

/// The bit-banged SPI bus. SPI mode 0: drive MOSI before the rising edge, sample MISO
/// while SCK is high. No clock pin is free to measure here, so the "frequency" is
/// expressed as spin loops per half-bit; the log prints the phase so a too-fast guess
/// is visible in the failure step rather than hidden.
struct SoftSpi<'d> {
    sck: Output<'d>,
    mosi: Output<'d>,
    miso: Input<'d>,
    cs: Output<'d>,
    /// Spin iterations per half-bit (0 = as fast as the GPIO calls go).
    half_bit_spins: u32,
}

fn spin(count: u32) {
    for _ in 0..count {
        core::hint::spin_loop();
    }
}

impl<'d> SoftSpi<'d> {
    fn half_bit(&self) {
        if self.half_bit_spins > 0 {
            spin(self.half_bit_spins);
        }
    }

    /// Shift one byte out and one byte in, full duplex (SD always reads while writing).
    fn xfer(&mut self, out: u8) -> u8 {
        let mut rx = 0u8;
        for bit in (0..8).rev() {
            if (out >> bit) & 1 == 1 {
                self.mosi.set_high();
            } else {
                self.mosi.set_low();
            }
            self.half_bit();
            self.sck.set_high();
            rx = (rx << 1) | (self.miso.is_high() as u8);
            self.half_bit();
            self.sck.set_low();
        }
        rx
    }

    fn deselect(&mut self) {
        self.cs.set_high();
        // One idle byte after releasing CS: the card finishes its internal state on it.
        let _ = self.xfer(0xFF);
    }

    /// Send a command with its 7-bit CRC (SPI mode ignores CRCs other than CMD0/CMD8
    /// unless CMD59 enabled them; the end bit 0x01 is always set).
    fn cmd(&mut self, index: u8, arg: u32) -> u8 {
        let crc: u8 = match index {
            0 => 0x95,
            8 => 0x87,
            _ => 0x01,
        };
        self.cs.set_low();
        let _ = self.xfer(0xFF); // one idle byte with CS low before the command
        let _ = self.xfer(0x40 | index);
        let _ = self.xfer((arg >> 24) as u8);
        let _ = self.xfer((arg >> 16) as u8);
        let _ = self.xfer((arg >> 8) as u8);
        let _ = self.xfer(arg as u8);
        let _ = self.xfer(crc | 0x01);
        // R1 is 0x0rrrrrrr with bit 7 clear; the card answers inside 8 bytes.
        let mut r1 = 0xFF;
        for _ in 0..8 {
            r1 = self.xfer(0xFF);
            if r1 & 0x80 == 0 {
                break;
            }
        }
        r1
    }

    /// R1 followed by `n` payload bytes (R7 for CMD8).
    fn cmd_r7(&mut self, index: u8, arg: u32) -> (u8, [u8; 4]) {
        let r1 = self.cmd(index, arg);
        let mut rest = [0u8; 4];
        for b in rest.iter_mut() {
            *b = self.xfer(0xFF);
        }
        (r1, rest)
    }

    /// Wait for a data-block token (0xFE) with a bounded timeout, then read `buf`
    /// bytes plus the two CRC bytes the card appends.
    fn read_block(&mut self, buf: &mut [u8]) -> Result<(), SdError> {
        let start = Instant::now();
        loop {
            let b = self.xfer(0xFF);
            if b == 0xFE {
                break;
            }
            if b != 0xFF {
                // A data-error token (0b0000xxxx, bits 4..0 set per spec §7.3.3.2):
                // report it as a read timeout — the block is not coming.
                esp_println::println!("P-SD data-error token {b:#04x} while waiting");
            }
            if start.elapsed() > Duration::from_millis(200) {
                return Err(SdError::ReadTimeout);
            }
        }
        for slot in buf.iter_mut() {
            *slot = self.xfer(0xFF);
        }
        let _crc0 = self.xfer(0xFF);
        let _crc1 = self.xfer(0xFF);
        let _ = self.xfer(0xFF); // trailing idle byte
        Ok(())
    }

    /// Wait out the card's busy (DAT0/MISO held low) with a bounded timeout.
    fn wait_ready(&mut self) -> Result<(), SdError> {
        let start = Instant::now();
        while self.xfer(0xFF) == 0x00 {
            if start.elapsed() > Duration::from_millis(500) {
                return Err(SdError::BusyTimeout);
            }
        }
        Ok(())
    }

    /// Single-block write (CMD24): token, payload, two dummy CRCs, then the data
    /// response token whose low nibble must be 0b0101 (accepted).
    fn write_block(&mut self, address: u32, data: &[u8; 512]) -> Result<(), SdError> {
        let r1 = self.cmd(24, address);
        if r1 != 0x00 {
            self.deselect();
            return Err(SdError::CommandRejected { cmd: 24, r1 });
        }
        let _ = self.xfer(0xFF);
        let _ = self.xfer(0xFE);
        for b in data.iter() {
            let _ = self.xfer(*b);
        }
        let _ = self.xfer(0xFF); // dummy CRC low
        let _ = self.xfer(0xFF); // dummy CRC high
        let token = self.xfer(0xFF);
        self.deselect();
        if token & 0x1F != 0x05 {
            return Err(SdError::WriteRejected { token });
        }
        self.cs.set_low();
        let ready = self.wait_ready();
        self.deselect();
        ready
    }

    /// Erase a range of blocks (CMD32/33/38). The card may erase in allocation-unit
    /// granularity, which is fine for a probe: the write that follows re-programs the
    /// region it checks anyway.
    fn erase_range(&mut self, first_block: u32, last_block: u32) -> Result<(), SdError> {
        let r1 = self.cmd(32, first_block);
        if r1 != 0x00 {
            self.deselect();
            return Err(SdError::CommandRejected { cmd: 32, r1 });
        }
        self.deselect();
        let r1 = self.cmd(33, last_block);
        if r1 != 0x00 {
            self.deselect();
            return Err(SdError::CommandRejected { cmd: 33, r1 });
        }
        self.deselect();
        let r1 = self.cmd(38, 0);
        if r1 != 0x00 {
            self.deselect();
            return Err(SdError::CommandRejected { cmd: 38, r1 });
        }
        self.cs.set_low();
        let ready = self.wait_ready();
        self.deselect();
        ready
    }

    /// Read one block after selecting the addressing mode the card reported.
    fn read_data_block(&mut self, address: u32, sdhc: bool, buf: &mut [u8]) -> Result<(), SdError> {
        let address = if sdhc { address } else { address * 512 };
        let r1 = self.cmd(17, address);
        if r1 != 0x00 {
            self.deselect();
            return Err(SdError::CommandRejected { cmd: 17, r1 });
        }
        let read = self.read_block(buf);
        self.deselect();
        read
    }
}

/// Deterministic pattern for test block `i`, byte `j`: an ASCII marker in the first
/// block, then a position- and block-dependent ramp so a slipped block or bit error
/// is named exactly by the verify step.
fn pattern_byte(block: usize, offset: usize) -> u8 {
    const MARKER: &[u8] = b"P-SD/probe21";
    if offset < MARKER.len() {
        MARKER[offset]
    } else {
        (block.wrapping_mul(7))
            .wrapping_add(offset)
            .wrapping_mul(31) as u8
    }
}

fn fill_pattern(buf: &mut [u8; 512], block: usize) {
    for (offset, slot) in buf.iter_mut().enumerate() {
        *slot = pattern_byte(block, offset);
    }
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_println::println!("P-SD probe21: SD card bring-up over bit-banged SPI");

    let mut spi = SoftSpi {
        sck: Output::new(p.GPIO18, Level::Low, OutputConfig::default()),
        mosi: Output::new(p.GPIO23, Level::Low, OutputConfig::default()),
        miso: Input::new(p.GPIO19, InputConfig::default().with_pull(Pull::Up)),
        cs: Output::new(p.GPIO5, Level::High, OutputConfig::default()),
        half_bit_spins: 80, // identification phase: spec caps this at 400 kHz
    };

    // 1. ≥ 74 idle clocks with CS high and MOSI high (spec §7.2.1).
    spi.mosi.set_high();
    for _ in 0..12 {
        let _ = spi.xfer(0xFF);
    }

    // 2. CMD0: go idle. Retries give the card ~1 s to power up.
    let mut r1 = 0xFF;
    let start = Instant::now();
    while r1 != 0x01 {
        r1 = spi.cmd(0, 0);
        spi.deselect();
        if r1 == 0x01 {
            break;
        }
        if start.elapsed() > Duration::from_millis(1000) {
            esp_println::println!("P-SD RESULT: FAIL no-card (CMD0 r1={r1:#04x})");
            halt();
        }
    }
    esp_println::println!("P-SD CMD0 ok (r1=0x01) — card is idle in SPI mode");

    // 3. CMD8 0x1AA: voltage check. Echo 0xAA ⇒ SDv2; illegal command ⇒ SDv1.
    let (r1, r7) = spi.cmd_r7(8, 0x1AA);
    spi.deselect();
    let sdhc_capable = if r1 == 0x01 {
        if r7[3] != 0xAA {
            esp_println::println!("P-SD RESULT: FAIL voltage-mismatch (echo={:#04x})", r7[3]);
            halt();
        }
        esp_println::println!("P-SD CMD8 ok — SD v2, echo 0xAA");
        true
    } else {
        esp_println::println!("P-SD CMD8 rejected (r1={r1:#04x}) — treating as SD v1");
        false
    };

    // 4. ACMD41 until ready. HCS only for v2-capable cards.
    let arg = if sdhc_capable { 1 << 30 } else { 0 };
    let mut r1 = 0xFF;
    let start = Instant::now();
    while r1 != 0x00 {
        let _ = spi.cmd(55, 0); // APP_CMD
        spi.deselect();
        r1 = spi.cmd(41, arg);
        spi.deselect();
        if r1 == 0x00 {
            break;
        }
        if r1 & 0x04 != 0 {
            // Illegal command: an SDv1 card rejects CMD41 with HCS? No — CMD55+41 is
            // legal for SDv1 too; HCS=1 in the arg is what v1 ignores. A rejection here
            // means this is not an SD card at all (e.g. MMC).
            esp_println::println!(
                "P-SD RESULT: FAIL init-timeout (ACMD41 r1={r1:#04x} — not an SD card?)"
            );
            halt();
        }
        if start.elapsed() > Duration::from_millis(1500) {
            esp_println::println!("P-SD RESULT: FAIL init-timeout (ACMD41 never went ready)");
            halt();
        }
    }
    esp_println::println!("P-SD ACMD41 ok — card ready");

    // 5. CMD58: OCR. CCS=1 ⇒ SDHC/SDXC, addressed in 512-byte blocks.
    let (r1, ocr) = spi.cmd_r7(58, 0);
    spi.deselect();
    if r1 != 0x00 {
        esp_println::println!("P-SD RESULT: FAIL command-rejected (CMD58 r1={r1:#04x})");
        halt();
    }
    let sdhc = sdhc_capable && (ocr[0] & 0x40 != 0);
    esp_println::println!(
        "P-SD OCR {ocr:#04x?} — addressing {}",
        if sdhc {
            "512-byte blocks (SDHC/SDXC)"
        } else {
            "bytes (SDSC)"
        }
    );

    // 6. CID and CSD. Buffers on the stack: 16 bytes each, no allocator involved.
    let mut cid = [0u8; 16];
    let r1 = spi.cmd(10, 0);
    if r1 != 0x00 {
        spi.deselect();
        esp_println::println!("P-SD RESULT: FAIL command-rejected (CMD10 r1={r1:#04x})");
        halt();
    }
    if let Err(e) = spi.read_block(&mut cid) {
        spi.deselect();
        esp_println::println!("P-SD RESULT: FAIL {} (CID read: {e:?})", e.describe());
        halt();
    }
    spi.deselect();
    let name = core::str::from_utf8(&cid[3..9]).unwrap_or("non-utf8");
    esp_println::println!(
        "P-SD CID mid={:#04x} oid={:?} name={:?} psn={:#010x} mdt={:#04x}",
        cid[0],
        &cid[1..3],
        name,
        u32::from_be_bytes([cid[9], cid[10], cid[11], cid[12]]),
        u16::from_be_bytes([cid[13], cid[14]])
    );

    let mut csd = [0u8; 16];
    let r1 = spi.cmd(9, 0);
    if r1 != 0x00 {
        spi.deselect();
        esp_println::println!("P-SD RESULT: FAIL command-rejected (CMD9 r1={r1:#04x})");
        halt();
    }
    if let Err(e) = spi.read_block(&mut csd) {
        spi.deselect();
        esp_println::println!("P-SD RESULT: FAIL {} (CSD read: {e:?})", e.describe());
        halt();
    }
    spi.deselect();
    let capacity_bytes: u64 = if csd[0] >> 6 == 0 {
        // CSD v1: capacity = (C_SIZE+1) << (C_SIZE_MULT + 2 + READ_BL_LEN)
        let read_bl_len = (csd[5] & 0x0F) as u32;
        let c_size =
            (((csd[6] & 0x03) as u32) << 10) | ((csd[7] as u32) << 2) | ((csd[8] >> 6) as u32);
        let c_size_mult = (((csd[9] & 0x03) as u32) << 1) | ((csd[10] >> 7) as u32);
        u64::from(c_size + 1) << (c_size_mult + 2 + read_bl_len)
    } else {
        // CSD v2: capacity = (C_SIZE+1) × 512 KiB
        let c_size = (((csd[7] & 0x3F) as u32) << 16) | ((csd[8] as u32) << 8) | (csd[9] as u32);
        u64::from(c_size + 1) * 512 * 1024
    };
    esp_println::println!(
        "P-SD CSD v{} — capacity {} MiB",
        if csd[0] >> 6 == 0 { "1" } else { "2" },
        capacity_bytes / (1024 * 1024)
    );

    // 7. Speed up: identification is done, transfers may run at the card's rated clock.
    // Bit-banged, "fast" just means no spin padding beyond the GPIO overhead (~2 MHz
    // worst case at 240 MHz — well inside the 25 MHz SPI-mode ceiling).
    spi.half_bit_spins = 0;

    // Erase a 16-block region, then write 8 pattern blocks into it and read back.
    esp_println::println!(
        "P-SD erasing {} blocks at block {} (offset {} KiB)",
        ERASE_BLOCKS,
        SD_TEST_BLOCK,
        SD_TEST_BLOCK / 2
    );
    if let Err(e) = spi.erase_range(SD_TEST_BLOCK, SD_TEST_BLOCK + ERASE_BLOCKS as u32 - 1) {
        esp_println::println!(
            "P-SD warn: erase failed ({:?} — {}) continuing with write anyway",
            e,
            e.describe()
        );
    }

    let mut block_buf = [0u8; 512];
    for i in 0..TEST_BLOCKS {
        fill_pattern(&mut block_buf, i);
        if let Err(e) = spi.write_block(SD_TEST_BLOCK + i as u32, &block_buf) {
            esp_println::println!(
                "P-SD RESULT: FAIL {} (write block {} + {i}: {e:?})",
                e.describe(),
                SD_TEST_BLOCK
            );
            halt();
        }
    }
    esp_println::println!("P-SD wrote {TEST_BLOCKS} pattern blocks — verifying read-back");

    for i in 0..TEST_BLOCKS {
        fill_pattern(&mut block_buf, i);
        let mut read_back = [0u8; 512];
        if let Err(e) = spi.read_data_block(SD_TEST_BLOCK + i as u32, sdhc, &mut read_back) {
            esp_println::println!(
                "P-SD RESULT: FAIL {} (read block {} + {i}: {e:?})",
                e.describe(),
                SD_TEST_BLOCK
            );
            halt();
        }
        if read_back != block_buf {
            let mut first = None;
            for (offset, (got, want)) in read_back.iter().zip(block_buf.iter()).enumerate() {
                if got != want {
                    first = Some(offset);
                    break;
                }
            }
            esp_println::println!(
                "P-SD RESULT: FAIL verify-mismatch (block {} + {i}, first bad byte {:?})",
                SD_TEST_BLOCK,
                first
            );
            halt();
        }
    }
    esp_println::println!("P-SD read-back verified: {TEST_BLOCKS}/512-byte blocks byte-identical");

    esp_println::println!("P-SD RESULT: OK");
    esp_println::println!(
        "P-SD done — record the CID/CSD lines in docs/bringup-log.md §4b (issue #138), then idle"
    );
    loop {
        hold(1000);
    }
}
