//! Phase P1 acceptance demo: does the display driver draw what it should?
//!
//! Acceptance (docs/research/05 §3): colours correct (no BGR swap), full-screen fill,
//! no tearing. This binary paints a known pattern once, then keeps a counter ticking in
//! place so a refresh artefact would show up as a smear.
//!
//! Flash it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/p1 ./flash-host.sh

#![no_std]
#![no_main]

use cyd_board::display::{Config, Display};
use cyd_board::geom::{LINE_ADVANCE, Rect};
use cyd_board::{PANEL_H, PANEL_W};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("P1 panic: {info}");
    loop {}
}

const WHITE: u16 = 0xFFFF;
const BLACK: u16 = 0x0000;
const RED: u16 = 0xF800;
const GREEN: u16 = 0x07E0;
const BLUE: u16 = 0x001F;
const CYAN: u16 = 0x07FF;
const MAGENTA: u16 = 0xF81F;
const YELLOW: u16 = 0xFFE0;

fn hold(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    // Backlight on first: an unlit panel looks exactly like a broken driver
    // (bringup-log §2 — GPIO21, active high, inferred from the probe sweep).
    let _bl = Output::new(p.GPIO21, Level::High, OutputConfig::default());

    let dc = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let cs = Output::new(p.GPIO15, Level::High, OutputConfig::default());
    let spi = match Spi::new(
        p.SPI2,
        SpiConfig::default().with_frequency(Rate::from_mhz(10)),
    ) {
        Ok(spi) => spi.with_sck(p.GPIO14).with_mosi(p.GPIO13),
        Err(e) => {
            esp_println::println!("P1 spi init failed: {e:?}");
            loop {
                hold(1000);
            }
        }
    };

    let mut display = Display::new(spi, dc, cs);
    esp_println::println!();
    esp_println::println!("P1 display demo: {PANEL_W}x{PANEL_H} RGB565, MADCTL 0x48");
    display.init(&Config::default());

    // 1. Full-screen fills, one colour at a time: wrong colours here mean BGR or a
    //    swapped channel pair, not a broken driver.
    for (name, colour) in [
        ("WHITE", WHITE),
        ("RED", RED),
        ("GREEN", GREEN),
        ("BLUE", BLUE),
        ("BLACK", BLACK),
    ] {
        display.fill_screen(colour);
        esp_println::println!("P1 fill {name}");
        hold(1200);
    }

    // 2. Six vertical bars: the classic channel check. A BGR swap turns bar 1 blue and
    //    bar 3 red.
    let bar_w = PANEL_W / 6;
    for (i, colour) in [RED, GREEN, BLUE, CYAN, MAGENTA, YELLOW].iter().enumerate() {
        let x = i as u16 * bar_w;
        let w = if i == 5 { PANEL_W - x } else { bar_w };
        display.fill(Rect::new(x, 0, w, PANEL_H), *colour);
    }
    display.border(2, WHITE);
    esp_println::println!("P1 bars: expect RED GREEN BLUE CYAN MAGENTA YELLOW, white border");

    // 3. Text: proves glyph plumbing and the 5x7 font end to end.
    let text_y = PANEL_H / 2 - 2 * LINE_ADVANCE;
    display.draw_text(20, text_y, "P1 OK", WHITE, BLACK);
    display.draw_text(20, text_y + LINE_ADVANCE, "CYD 240X320", WHITE, BLACK);
    esp_println::println!("P1 text drawn");

    // 4. Counter: content that changes in place, to expose smearing/tearing while the
    //    rest of the screen stays put.
    let mut ticks: u32 = 0;
    loop {
        display.draw_text(20, text_y + 3 * LINE_ADVANCE, "TICK", WHITE, BLACK);
        let mut digits = [b'0'; 5];
        let mut n = ticks;
        for slot in digits.iter_mut().rev() {
            *slot = b'0' + (n % 10) as u8;
            n /= 10;
        }
        let text = core::str::from_utf8(&digits).unwrap_or("?????");
        display.draw_text(20 + 5 * 6, text_y + 3 * LINE_ADVANCE, text, YELLOW, BLACK);
        esp_println::println!("P1 tick {ticks}");
        ticks = ticks.wrapping_add(1);
        hold(1000);
    }
}
