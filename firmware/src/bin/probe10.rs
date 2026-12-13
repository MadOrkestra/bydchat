//! Throwaway P0.5 probe (`probe10`): broad **read-id** sweep, no human needed.
//!
//! The boards are labelled `ESP32-2432S028` and their seller demo drove display *and*
//! touch, but the textbook CYD map answers nothing (`probe4`/`probe5` covered 7 wirings
//! and 5 buses x 8 control pairs). This crosses many more (sclk, mosi, miso) buses with
//! many more (cs, dc) pairs and prints a line only when a controller answers a read-id
//! with something that is not 0x00/0xFF — so a hit is visible in the log without anyone
//! watching the panel, and a clean "0 hits" is just as conclusive.
//!
//! `PROBE10 HIT sclk=.. mosi=.. miso=.. cs=.. dc=.. id=..` on a hit, then
//! `PROBE10 sweep done, hits=N` either way.

#![no_std]
#![no_main]

use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::peripherals::Peripherals;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

fn hold(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

fn pin(n: u8) -> esp_hal::gpio::AnyPin<'static> {
    unsafe { esp_hal::gpio::AnyPin::steal(n) }
}

/// (sclk, mosi, miso) — the pin triples ESP32 display boards actually use.
const BUSES: &[(u8, u8, u8)] = &[
    (14, 13, 12), // classic CYD
    (13, 14, 12),
    (18, 23, 19), // VSPI
    (23, 18, 19),
    (25, 32, 39), // the CYD touch bus
    (32, 25, 39),
    (15, 2, 12),
    (2, 15, 12),
    (33, 32, 35),
    (26, 27, 25),
    (5, 18, 19),
    (27, 26, 25),
];

/// (cs, dc)
const CONTROLS: &[(u8, u8)] = &[
    (15, 2),
    (2, 15),
    (15, 4),
    (4, 5),
    (5, 4),
    (21, 22),
    (22, 21),
    (25, 26),
    (26, 27),
    (33, 25),
    (13, 15),
    (2, 4),
    (27, 33),
    (32, 33),
    (14, 15),
    (15, 14),
];

fn cmd(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, byte: u8) {
    dc.set_low();
    let _ = spi.write(&[byte]);
}

#[main]
fn main() -> ! {
    let _p = esp_hal::init(esp_hal::Config::default());

    let mut bl21 = Output::new(pin(21), Level::High, OutputConfig::default());
    bl21.set_high();

    let mut hits = 0;
    for &(sclk, mosi, miso) in BUSES {
        for &(cs_n, dc_n) in CONTROLS {
            if [sclk, mosi, miso].contains(&cs_n) || [sclk, mosi, miso].contains(&dc_n) {
                continue;
            }
            if cs_n == miso || dc_n == miso {
                continue;
            }
            unsafe {
                let p = Peripherals::steal();
                let mut dc = Output::new(pin(dc_n), Level::Low, OutputConfig::default());
                let mut cs = Output::new(pin(cs_n), Level::High, OutputConfig::default());
                let mut spi = match Spi::new(
                    p.SPI2,
                    SpiConfig::default().with_frequency(Rate::from_mhz(2)),
                ) {
                    Ok(spi) => spi
                        .with_sck(pin(sclk))
                        .with_mosi(pin(mosi))
                        .with_miso(pin(miso)),
                    Err(_) => continue,
                };

                cs.set_low();
                cmd(&mut spi, &mut dc, 0x01);
                hold(20);
                cmd(&mut spi, &mut dc, 0x11);
                hold(40);

                let mut best = [0u8; 4];
                for command in [0x04u8, 0xD3, 0xDA, 0x0B] {
                    cmd(&mut spi, &mut dc, command);
                    let mut b = [0u8; 4];
                    let _ = spi.transfer(&mut b);
                    if b.iter().any(|&v| v != 0x00 && v != 0xFF) {
                        best = b;
                        break;
                    }
                }
                cs.set_high();

                if best.iter().any(|&v| v != 0x00 && v != 0xFF) {
                    hits += 1;
                    esp_println::println!(
                        "PROBE10 HIT sclk={sclk} mosi={mosi} miso={miso} cs={cs_n} dc={dc_n} id={best:02x?}"
                    );
                }
            }
        }
    }

    esp_println::println!("PROBE10 sweep done, hits={hits}");
    loop {
        hold(1000);
    }
}
