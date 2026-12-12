//! Phase P0.5 throwaway probe: turn "a Sunton-style CYD" into a pin map.
//!
//! It flashes, prints a report over UART0 at 115200, and asks the human to look at
//! the panel. Nothing here is bitchat and nothing here ships: the roadmap deletes it
//! once `docs/bringup-log.md` §2–§4b are filled in.
//!
//! What it answers, in order:
//!   1. is anything on I²C (a capacitive touch controller) and at which address;
//!   2. does lighting the backlight candidates 21 then 27 change the panel;
//!   3. does a generic ILI9341/ST7789 init on the classic-CYD SPI pins draw a fill
//!      (and is it inverted, i.e. ST7789 rather than ILI9341);
//!   4. do the RGB primaries come out in the right order (BGR swap).
//!
//! Every result is printed as a single `PROBE` line so the serial log can be pasted
//! into the bring-up log verbatim. The library-free busy-wait is deliberate:
//! `esp_hal::delay` is behind esp-hal's `unstable` feature, which this phase does not
//! want to enable.
//!
//! Not measured here: free DRAM. That needs an allocator and belongs with the BLE
//! heap at P3 (see docs/research/08 §3).

#![no_std]
#![no_main]

use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PROBE panic: {info}");
    loop {}
}

fn delay_ms(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

const PANEL_W: u16 = 240;
const PANEL_H: u16 = 320;

/// Scan one I²C pin pair and print every address that acknowledges.
///
/// A device answers only if it ACKs both the address and the register byte, so this
/// is a real presence test, not a bus-clearance test.
fn scan(sda: u8, scl: u8, i2c: &mut I2c<'_, esp_hal::Blocking>) {
    let mut found = 0;
    for addr in 0x08u8..=0x77 {
        let mut scratch = [0u8; 1];
        if i2c.write_read(addr, &[0x00], &mut scratch).is_ok() {
            esp_println::println!("PROBE i2c sda={sda} scl={scl} addr=0x{addr:02x} ACK");
            found += 1;
        }
    }
    if found == 0 {
        esp_println::println!("PROBE i2c sda={sda} scl={scl} result=no-devices");
    }
}

fn cmd(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, byte: u8) {
    dc.set_low();
    let _ = spi.write(&[byte]);
}

fn data(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, bytes: &[u8]) {
    dc.set_high();
    let _ = spi.write(bytes);
}

/// Fill the whole panel with one RGB565 colour.
///
/// Chunked on the stack: 60 pixels × 2 bytes = 120 B, small enough that this probe
/// never needs a framebuffer (there is no PSRAM to put one in).
fn fill(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, rgb565: u16) {
    let [hi, lo] = rgb565.to_be_bytes();
    let mut chunk = [0u8; 120];
    for px in chunk.as_chunks_mut::<2>().0 {
        px[0] = hi;
        px[1] = lo;
    }

    let (x1, y1) = (PANEL_W - 1, PANEL_H - 1);
    cmd(spi, dc, 0x2A); // column address set: x0 = 0, x1 = W-1
    data(spi, dc, &[0, 0, (x1 >> 8) as u8, x1 as u8]);
    cmd(spi, dc, 0x2B); // row address set: y0 = 0, y1 = H-1
    data(spi, dc, &[0, 0, (y1 >> 8) as u8, y1 as u8]);
    cmd(spi, dc, 0x2C); // memory write

    let total = PANEL_W as u32 * PANEL_H as u32 * 2;
    let mut written = 0;
    while written < total {
        let n = core::cmp::min(chunk.len() as u32, total - written) as usize;
        data(spi, dc, &chunk[..n]);
        written += n as u32;
    }
}

/// Generic init that both ILI9341 and ST7789 accept. `inverted` picks INVON (typical
/// for an IPS ST7789) or INVOFF (typical for an ILI9341).
fn init_panel(spi: &mut Spi<'_, esp_hal::Blocking>, dc: &mut Output<'_>, inverted: bool) {
    delay_ms(20);
    cmd(spi, dc, 0x01); // software reset
    delay_ms(150);
    cmd(spi, dc, 0x11); // sleep out
    delay_ms(150);

    cmd(spi, dc, 0x3A); // pixel format
    data(spi, dc, &[0x55]); // 16 bit/px
    delay_ms(10);

    cmd(spi, dc, 0x36); // MADCTL: MX | BGR
    data(spi, dc, &[0x48]);

    cmd(spi, dc, if inverted { 0x21 } else { 0x20 }); // INVON / INVOFF
    delay_ms(10);

    cmd(spi, dc, 0x29); // display on
    delay_ms(50);
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());

    esp_println::println!();
    esp_println::println!("PROBE start: classic-CYD pin candidates, board C");
    esp_println::println!("PROBE note: watch the panel; every change is announced below");

    // --- 1. I²C scan, before any pin is claimed by the LCD ---------------------
    // Two pin pairs, chosen not to collide with the classic-CYD SPI/backlight pins. A hit means
    // a capacitive controller (FT6x36 0x38, CST8xx 0x15, GT911 0x5d/0x14); silence
    // points at the resistive XPT2046 on SPI, which this phase then assumes.
    {
        let mut i2c = match I2c::new(
            p.I2C0,
            I2cConfig::default().with_frequency(Rate::from_khz(100)),
        ) {
            Ok(bus) => bus,
            Err(e) => {
                esp_println::println!("PROBE i2c init failed: {e:?}");
                loop {
                    delay_ms(1000);
                }
            }
        };
        // Pins picked to avoid every pin the LCD and backlight sections claim, so a
        // scan cannot make a later pin unavailable.
        i2c = i2c.with_sda(p.GPIO16).with_scl(p.GPIO17);
        scan(16, 17, &mut i2c);
        // Second pair: candidate A's touch bus minus the LCD conflict.
        let i2c2 = match I2c::new(
            p.I2C1,
            I2cConfig::default().with_frequency(Rate::from_khz(100)),
        ) {
            Ok(bus) => bus,
            Err(_) => {
                esp_println::println!("PROBE i2c1 unavailable");
                loop {
                    delay_ms(1000);
                }
            }
        };
        let mut i2c2 = i2c2.with_sda(p.GPIO22).with_scl(p.GPIO23);
        scan(22, 23, &mut i2c2);
    }

    // --- 2. backlight candidates ----------------------------------------------
    // Held low first so the panel starts dark; any light afterwards is attributable.
    let mut bl21 = Output::new(p.GPIO21, Level::Low, OutputConfig::default());
    let mut bl27 = Output::new(p.GPIO27, Level::Low, OutputConfig::default());
    esp_println::println!("PROBE backlight candidate GPIO21 -> HIGH for 3 s (watch the panel)");
    bl21.set_high();
    delay_ms(3000);
    bl21.set_low();
    esp_println::println!("PROBE backlight candidate GPIO27 -> HIGH for 3 s");
    bl27.set_high();
    delay_ms(3000);
    bl27.set_low();
    esp_println::println!("PROBE backlight: report which pin lit the panel, or none");
    // Leave 21 on: it is the documented classic-CYD backlight.
    bl21.set_high();

    // --- 3. panel on the classic-CYD SPI pins ----------------------------------
    let mut dc = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let mut cs = Output::new(p.GPIO15, Level::High, OutputConfig::default());
    // 10 MHz: slow enough to survive a long jumper or a wrong-but-close pin, fast
    // enough that a full 240x320 fill takes ~130 ms.
    let spi_config = SpiConfig::default().with_frequency(Rate::from_mhz(10));
    let mut spi = match Spi::new(p.SPI2, spi_config) {
        Ok(spi) => spi.with_sck(p.GPIO14).with_mosi(p.GPIO13),
        Err(e) => {
            esp_println::println!("PROBE spi init failed: {e:?}");
            loop {
                delay_ms(1000);
            }
        }
    };

    let mut attempt = 0u32;
    loop {
        attempt += 1;
        let inverted = attempt.is_multiple_of(2);
        esp_println::println!(
            "PROBE panel attempt={attempt} init=generic inverted={inverted} pins sclk=14 mosi=13 cs=15 dc=2"
        );
        cs.set_low();
        init_panel(&mut spi, &mut dc, inverted);

        // Magenta first: if any colour reaches the panel, this one is unmissable.
        fill(&mut spi, &mut dc, 0xF81F);
        esp_println::println!("PROBE panel filled MAGENTA for 5 s");
        delay_ms(5000);

        // Then the primaries, to expose a BGR swap or a stuck channel.
        for (name, colour) in [
            ("RED", 0xF800u16),
            ("GREEN", 0x07E0),
            ("BLUE", 0x001F),
            ("WHITE", 0xFFFF),
        ] {
            fill(&mut spi, &mut dc, colour);
            esp_println::println!("PROBE panel filled {name} for 3 s");
            delay_ms(3000);
        }
        cs.set_high();

        esp_println::println!(
            "PROBE panel attempt={attempt} done: garbled=wrong pins/clock, inverted colours=toggle attempt 2, blank=wrong controller or no backlight"
        );
        delay_ms(4000);
    }
}
