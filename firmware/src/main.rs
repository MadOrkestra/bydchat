//! Phase P0 skeleton: prove the flash + monitor loop works.
//!
//! Nothing here is bitchat yet. The only job is to answer one question on real
//! hardware: does the binary we build in the container start, run, and say so?
//! Acceptance (docs/research/05 §3, P0): the log appears in `espflash monitor`.
//!
//! Target: **classic ESP32** (espflash board-info, 2026-12-12: "esp32 (revision
//! v3.1)", 4 MB flash, no PSRAM) — not the ESP32-S3 the research assumed. Logs
//! therefore go over UART0 through the board's USB-serial bridge, not USB-Serial-JTAG.
//!
//! Deliberately absent: display, touch, BLE, protocol. The pin map is still
//! unconfirmed (docs/bringup-log.md), so this touches exactly one GPIO whose
//! function is known to be harmless under the remaining pin candidate.

#![no_std]
#![no_main]

use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::time::{Duration, Instant};

// The ESP-IDF bootloader validates an application descriptor; espflash needs it too.
esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // A silent panic on a bare-metal target looks exactly like a dead board.
    // Print where it happened, then halt instead of resetting in a loop.
    esp_println::println!("PANIC: {info}");
    loop {}
}

/// Heartbeat pin.
///
/// The board identifies itself as a classic ESP32 CYD, whose pin map
/// (docs/bringup-log.md §4a candidate B) puts one of the discrete RGB LEDs on
/// GPIO4. Candidate A was an ESP32-S3 map and is ruled out by board-info, so
/// GPIO4 is now simply "the red LED" until P0.5 confirms it electrically.
///
/// Keeping a single GPIO here is the point: before the pin map exists, every pin
/// we drive is a guess that can fight the panel or the touch controller.
const HEARTBEAT_GPIO: u32 = 4;

const TICK: Duration = Duration::from_millis(500);

#[main]
fn main() -> ! {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    // Only GPIO4 is wired up; adding more pins means adding match arms here so the
    // constant and the peripheral can never drift apart.
    let mut heartbeat = match HEARTBEAT_GPIO {
        4 => Output::new(peripherals.GPIO4, Level::Low, OutputConfig::default()),
        _ => unreachable!(),
    };

    esp_println::println!();
    esp_println::println!("bitchat-cyd P0 skeleton v{}", env!("CARGO_PKG_VERSION"));
    esp_println::println!("chip: classic ESP32 (4 MB flash, no PSRAM)");
    esp_println::println!("heartbeat GPIO{} every {:?}", HEARTBEAT_GPIO, TICK);
    esp_println::println!("if you can read this, flashing and monitor work");

    let mut ticks: u32 = 0;
    loop {
        heartbeat.toggle();
        // Tick numbers are monotonic per boot: watching them restart is how we tell
        // "the app reset" from "the monitor reconnected".
        esp_println::println!("tick {}", ticks);
        ticks = ticks.wrapping_add(1);

        let start = Instant::now();
        while start.elapsed() < TICK {}
    }
}
