//! Throwaway P0.5 probe (`probe15`): the capacitive-CYD (`ESP32-2432S028C`) settings.
//!
//! Sources read 2026-12-14 (lcdwizard.com board presets, cross-checked against
//! witnessmenow/ESP32-Cheap-Yellow-Display):
//!   - `ESP32-2432S028C` = capacitive CYD: same ILI9341 display pins, but the panel is
//!     **RGB colour order with inversion OFF**, and the touch is a **CST820 at I²C 0x15
//!     on SDA 33 / SCL 32** (CST820 RESET 25), polled because GPIO21 drives the backlight.
//!   - `ESP32-2432S028` two-USB ILI9341 preset: display 14/13/12, CS 15, DC 2, BL 21.
//!
//! Everything tried so far sent MADCTL 0x48 (MX|BGR) and INVON/INVOFF toggles, so this
//! probe paints with the capacitive variant's own colour setting and then looks for a
//! CST820 on I²C:
//!   RED   ILI9341 minimal, MADCTL 0x40 (MX, RGB), inversion off
//!   GREEN ILI9341 minimal, MADCTL 0x00 (no MX, RGB), inversion off
//!   BLUE  ILI9341 minimal, MADCTL 0x48 (MX|BGR) — the control we have always used
//! then it scans 0x15 / 0x38 / 0x48 / 0x5D on SDA 33 / SCL 32 and on 27 / 22.

#![no_std]
#![no_main]

use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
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

const PANEL_W: u16 = 240;
const PANEL_H: u16 = 320;

const RED: u16 = 0xF800;
const GREEN: u16 = 0x07E0;
const BLUE: u16 = 0x001F;
const MAGENTA: u16 = 0xF81F;

fn pin(n: u8) -> esp_hal::gpio::AnyPin<'static> {
    unsafe { esp_hal::gpio::AnyPin::steal(n) }
}

fn cmd(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, byte: u8) {
    dc.set_low();
    let _ = spi.write(&[byte]);
}

fn data(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, bytes: &[u8]) {
    dc.set_high();
    let _ = spi.write(bytes);
}

/// Minimal ILI9341 init with a caller-chosen MADCTL and inversion state.
fn init_ili9341(
    spi: &mut Spi<'_, esp_hal::Blocking>,
    dc: &mut Output<'_>,
    madctl: u8,
    inverted: bool,
) {
    cmd(spi, dc, 0x01);
    hold(120);
    cmd(spi, dc, 0x11);
    hold(120);
    cmd(spi, dc, 0x3A);
    data(spi, dc, &[0x55]);
    cmd(spi, dc, 0x36);
    data(spi, dc, &[madctl]);
    cmd(spi, dc, if inverted { 0x21 } else { 0x20 });
    hold(10);
    cmd(spi, dc, 0x29);
    hold(40);
}

fn fill(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, rgb565: u16) {
    let [hi, lo] = rgb565.to_be_bytes();
    let mut chunk = [0u8; 120];
    for px in chunk.as_chunks_mut::<2>().0 {
        px[0] = hi;
        px[1] = lo;
    }
    let (x1, y1) = (PANEL_W - 1, PANEL_H - 1);
    cmd(spi, dc, 0x2A);
    data(spi, dc, &[0, 0, (x1 >> 8) as u8, x1 as u8]);
    cmd(spi, dc, 0x2B);
    data(spi, dc, &[0, 0, (y1 >> 8) as u8, y1 as u8]);
    cmd(spi, dc, 0x2C);
    let total = PANEL_W as u32 * PANEL_H as u32 * 2;
    let mut written = 0;
    while written < total {
        let n = core::cmp::min(chunk.len() as u32, total - written) as usize;
        data(spi, dc, &chunk[..n]);
        written += n as u32;
    }
}

#[main]
fn main() -> ! {
    let _p = esp_hal::init(esp_hal::Config::default());

    let mut bl21 = Output::new(pin(21), Level::High, OutputConfig::default());
    bl21.set_high();
    let mut bl27 = Output::new(pin(27), Level::High, OutputConfig::default());
    bl27.set_high();

    for (label, madctl, inverted, colour) in [
        ("RED madctl=0x40 rgb inv-off", 0x40u8, false, RED),
        ("GREEN madctl=0x00 rgb inv-off", 0x00, false, GREEN),
        ("BLUE madctl=0x48 bgr inv-off", 0x48, false, BLUE),
    ] {
        unsafe {
            let p = Peripherals::steal();
            let mut dc = Output::new(pin(2), Level::Low, OutputConfig::default());
            let mut cs = Output::new(pin(15), Level::High, OutputConfig::default());
            let mut spi = Spi::new(
                p.SPI2,
                SpiConfig::default().with_frequency(Rate::from_mhz(10)),
            )
            .unwrap()
            .with_sck(pin(14))
            .with_mosi(pin(13))
            .with_miso(pin(12));
            cs.set_low();
            init_ili9341(&mut spi, &mut dc, madctl, inverted);
            fill(&mut spi, &mut dc, colour);
            cs.set_high();
            esp_println::println!("PROBE15 {label} done");
        }
        hold(8000);
    }

    // CST820 / GT911 / FT6x36 addresses on the capacitive CYD's touch pins, then the CN1 pair.
    for (sda, scl) in [(33u8, 32u8), (27, 22)] {
        unsafe {
            let p = Peripherals::steal();
            let mut bus = match I2c::new(
                p.I2C0,
                I2cConfig::default().with_frequency(Rate::from_khz(400)),
            ) {
                Ok(bus) => bus.with_sda(pin(sda)).with_scl(pin(scl)),
                Err(_) => continue,
            };
            let mut any = false;
            for addr in [0x15u8, 0x38, 0x48, 0x5D] {
                let mut scratch = [0u8; 1];
                if bus.write_read(addr, &[0x00], &mut scratch).is_ok() {
                    esp_println::println!("PROBE15 i2c sda={sda} scl={scl} addr=0x{addr:02x} ACK");
                    any = true;
                }
            }
            if !any {
                esp_println::println!("PROBE15 i2c sda={sda} scl={scl} none");
            }
        }
    }

    // Hold something unmistakable.
    unsafe {
        let p = Peripherals::steal();
        let mut dc = Output::new(pin(2), Level::Low, OutputConfig::default());
        let mut cs = Output::new(pin(15), Level::High, OutputConfig::default());
        let mut spi = Spi::new(
            p.SPI2,
            SpiConfig::default().with_frequency(Rate::from_mhz(10)),
        )
        .unwrap()
        .with_sck(pin(14))
        .with_mosi(pin(13))
        .with_miso(pin(12));
        cs.set_low();
        init_ili9341(&mut spi, &mut dc, 0x40, false);
        loop {
            fill(&mut spi, &mut dc, MAGENTA);
            hold(2000);
            fill(&mut spi, &mut dc, RED);
            hold(2000);
        }
    }
}
