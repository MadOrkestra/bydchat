//! On-target self-test for the SD storage layer (issue #139): the card core
//! (`cyd_sd::sd::Card`) driving the bit-banged bus (`cyd_sd::spi`), the `Flash`
//! adapter (`cyd_board::sd_flash::SdFlash`) and the node's record log
//! (`cyd_board::store::Store`) running **on the card**.
//!
//! Steps, each printed with an `SD-T` prefix, fail-fast to `SD-T RESULT: FAIL <step>`:
//!   1. card init (CMD0/CMD8/ACMD41/CMD58) + CID + capacity;
//!   2. erase a two-sector window 4 MiB in (the probe's test region, block 0 untouched);
//!   3. mount the store log in that window;
//!   4. write `Key::Clock`, read back, rewrite, read back (newest wins);
//!   5. remount from flash and read again — the record survived the "power cycle";
//!   6. `SD-T RESULT: OK`, then idle.
//!
//! The window is erased to 0xFF first (the software-erase the adapter implements), so
//! the log mounts clean exactly as it would on a fresh region.
//!
//! Flash it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/sdtest ./flash-host.sh

#![no_std]
#![no_main]

use cyd_board::sd_flash::SdFlash;
use cyd_board::store::{CLOCK_RECORD_LEN, Flash, Key, Region, SECTOR_LEN, Store};
use cyd_sd::sd::Card;
use cyd_sd::spi::{BitBangSpi, CsOut};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Output, OutputConfig, Pull};
use esp_hal::main;

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("SD-T panic: {info}");
    loop {}
}

fn halt() -> ! {
    loop {
        // Idle after the verdict: sleep between ticks, like every other probe.
        let start = esp_hal::time::Instant::now();
        let want = esp_hal::time::Duration::from_millis(1000);
        while start.elapsed() < want {}
    }
}

/// The store window: the probe's test region, 4 MiB in (8192 × 512 B), two sectors.
const WINDOW_BASE: usize = 8192 * 512;
const WINDOW_LEN: usize = 2 * SECTOR_LEN;

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_println::println!("SD-T sdtest: SD storage-layer self-test (issue #139)");

    // The slot's confirmed wiring (bringup-log §4b): CS 5 / CLK 18 / MOSI 23 / MISO 19.
    let bus = BitBangSpi::new(
        Output::new(p.GPIO18, esp_hal::gpio::Level::Low, OutputConfig::default()),
        Output::new(p.GPIO23, esp_hal::gpio::Level::Low, OutputConfig::default()),
        Input::new(p.GPIO19, InputConfig::default().with_pull(Pull::Up)),
    );
    let cs = CsOut::new(Output::new(
        p.GPIO5,
        esp_hal::gpio::Level::High,
        OutputConfig::default(),
    ));

    // 1. Identify the card.
    let mut card = Card::new(bus, cs);
    let info = match card.init() {
        Ok(info) => info,
        Err(e) => {
            esp_println::println!("SD-T RESULT: FAIL init ({:?} — {})", e, e.describe());
            halt();
        }
    };
    let cid = card.cid().unwrap_or([0; 16]);
    esp_println::println!(
        "SD-T card: sdhc={} capacity={} MiB mid={:#04x} name={:?}",
        info.sdhc,
        info.capacity_bytes / (1024 * 1024),
        cid[0],
        core::str::from_utf8(&cid[3..9]).unwrap_or("non-utf8")
    );

    // 2. Erase the window (software 0xFF fill over the blocks, NOR semantics).
    let mut flash = SdFlash::new(card);
    if let Err(e) = flash.erase(WINDOW_BASE, WINDOW_LEN) {
        esp_println::println!("SD-T RESULT: FAIL erase-window ({e:?})");
        halt();
    }

    // 3. Mount the record log in the window.
    let region = Region::new(flash, WINDOW_BASE, WINDOW_LEN);
    let mut store = match Store::mount(region) {
        Ok(store) => store,
        Err(e) => {
            esp_println::println!("SD-T RESULT: FAIL mount ({e:?})");
            halt();
        }
    };
    esp_println::println!(
        "SD-T store mounted in the window ({} sectors)",
        WINDOW_LEN / SECTOR_LEN
    );

    // 4. Write, read back, rewrite, read back — newest wins.
    let stamp: [u8; CLOCK_RECORD_LEN] = core::array::from_fn(|i| (i * 11 + 5) as u8);
    if let Err(e) = store.write(Key::Clock, &stamp) {
        esp_println::println!("SD-T RESULT: FAIL store-write ({e:?})");
        halt();
    }
    let mut back = [0u8; CLOCK_RECORD_LEN];
    match store.read_into(Key::Clock, &mut back) {
        Ok(n) if n == CLOCK_RECORD_LEN && back == stamp => {
            esp_println::println!("SD-T store round-trip ok ({} bytes)", n);
        }
        Ok(n) => {
            esp_println::println!("SD-T RESULT: FAIL store-read (len {n}, wrong bytes)");
            halt();
        }
        Err(e) => {
            esp_println::println!("SD-T RESULT: FAIL store-read ({e:?})");
            halt();
        }
    }
    let stamp2: [u8; CLOCK_RECORD_LEN] = core::array::from_fn(|i| (i * 13 + 1) as u8);
    if let Err(e) = store.write(Key::Clock, &stamp2) {
        esp_println::println!("SD-T RESULT: FAIL store-rewrite ({e:?})");
        halt();
    }
    match store.read_into(Key::Clock, &mut back) {
        Ok(n) if n == CLOCK_RECORD_LEN && back == stamp2 => {
            esp_println::println!("SD-T store rewrite ok — newest record wins");
        }
        _ => {
            esp_println::println!("SD-T RESULT: FAIL store-rewrite-read");
            halt();
        }
    }

    // 5. Remount from the card: the record survived the "power cycle".
    let sdflash = store.into_inner().into_inner();
    let region = Region::new(sdflash, WINDOW_BASE, WINDOW_LEN);
    let mut store2 = match Store::mount(region) {
        Ok(store) => store,
        Err(e) => {
            esp_println::println!("SD-T RESULT: FAIL remount ({e:?})");
            halt();
        }
    };
    match store2.read_into(Key::Clock, &mut back) {
        Ok(n) if n == CLOCK_RECORD_LEN && back == stamp2 => {
            esp_println::println!("SD-T remount ok — the record is on the card, not in RAM");
        }
        _ => {
            esp_println::println!("SD-T RESULT: FAIL remount-read");
            halt();
        }
    }

    esp_println::println!("SD-T RESULT: OK");
    esp_println::println!(
        "SD-T done — record the lines in docs/bringup-log.md §6zz-4 (issue #139), then idle"
    );
    halt();
}
