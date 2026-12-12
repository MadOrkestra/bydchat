//! Phase P2 acceptance demo: tap the four corners, then chase a dot.
//!
//! Acceptance (docs/research/05 §3): "tap coordinates map to drawn buttons within
//! tolerance; multi-touch ignored cleanly". The XPT2046 is single-point hardware, so the
//! second half is a non-issue by construction; the first half is what this measures.
//!
//! Flow:
//!   1. ask for four corner taps and record the median raw value of each;
//!   2. derive swap/invert/range from those taps instead of assuming the wiring;
//!   3. ask for the same four corners again and print the pixel error — that is the
//!      tolerance check;
//!   4. live mode: draw where you touch and print the mapped coordinates.
//!
//! Everything is printed with a `P2` prefix so the numbers can be pasted into
//! `docs/bringup-log.md` §3, which still owes a coordinate-transform row.
//!
//! Flash it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/p2 ./flash-host.sh

#![no_std]
#![no_main]

use cyd_board::display::{Config, Display};
use cyd_board::geom::Rect;
use cyd_board::touch::{Calibration, Raw};
use cyd_board::xpt2046::Touch;
use cyd_board::{PANEL_H, PANEL_W};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("P2 panic: {info}");
    loop {}
}

const WHITE: u16 = 0xFFFF;
const BLACK: u16 = 0x0000;
const RED: u16 = 0xF800;
const GREEN: u16 = 0x07E0;
const YELLOW: u16 = 0xFFE0;
const BLUE: u16 = 0x001F;

/// Corner target centres, inset from the edges so the target is fully visible.
const CORNERS: [(u16, u16, &str); 4] = [
    (24, 24, "TOP LEFT"),
    (PANEL_W - 24, 24, "TOP RIGHT"),
    (24, PANEL_H - 24, "BOTTOM LEFT"),
    (PANEL_W - 24, PANEL_H - 24, "BOTTOM RIGHT"),
];

fn hold(ms: u32) {
    let start = Instant::now();
    let want = Duration::from_millis(ms as u64);
    while start.elapsed() < want {}
}

fn draw_target(display: &mut Display<'_>, x: u16, y: u16) {
    // A 20x20 crosshair: a filled square with a hollow centre is easy to aim at.
    let _ = display.fill(Rect::new(x - 10, y - 10, 20, 20), WHITE);
    let _ = display.fill(Rect::new(x - 6, y - 6, 12, 12), BLACK);
    let _ = display.fill(Rect::new(x - 2, y - 2, 4, 4), RED);
}

/// Block until a touch is seen, return the median raw reading of it, wait for release.
fn wait_for_tap(touch: &mut Touch<'_>, label: &str) -> Option<Raw> {
    esp_println::println!("P2 {label}: waiting for touch");
    let taken = 'tap: {
        loop {
            if touch.pressed() {
                // A few attempts: the first samples of a press are often junk, and a rail
                // rejection here would otherwise lose the tap entirely.
                for _ in 0..10 {
                    if let Some(raw) = touch.read_raw() {
                        break 'tap Some(raw);
                    }
                    hold(10);
                }
            }
            hold(20);
        }
    };
    // Wait for release so one tap cannot satisfy two requests.
    while touch.pressed() {
        hold(10);
    }
    match taken {
        Some(raw) => esp_println::println!("P2 {label}: raw=({}, {})", raw.x, raw.y),
        None => esp_println::println!("P2 {label}: no plausible reading"),
    }
    taken
}

/// Distance without libm: no `f32::sqrt` in core, so use the octagonal approximation,
/// which is within a few percent of Euclid — plenty for a pixel tolerance check.
fn approx_distance(dx: i32, dy: i32) -> u32 {
    let (ax, ay) = (dx.unsigned_abs(), dy.unsigned_abs());
    let (hi, lo) = (ax.max(ay), ax.min(ay));
    hi + (lo * 3) / 8
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    let _bl = Output::new(p.GPIO21, Level::High, OutputConfig::default());

    // Display: HSPI (SPI2), the confirmed pins.
    let dc = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let cs = Output::new(p.GPIO15, Level::High, OutputConfig::default());
    let lcd_spi = match Spi::new(
        p.SPI2,
        SpiConfig::default().with_frequency(Rate::from_mhz(10)),
    ) {
        Ok(spi) => spi.with_sck(p.GPIO14).with_mosi(p.GPIO13),
        Err(e) => {
            esp_println::println!("P2 display spi init failed: {e:?}");
            loop {
                hold(1000);
            }
        }
    };
    let mut display = Display::new(lcd_spi, dc, cs);
    display.init(&Config::default());

    // Touch: VSPI (SPI3), its own bus — see bringup-log §4b.
    let t_cs = Output::new(p.GPIO33, Level::High, OutputConfig::default());
    let t_irq = Input::new(p.GPIO36, InputConfig::default().with_pull(Pull::Up));
    let t_spi = match Spi::new(
        p.SPI3,
        SpiConfig::default().with_frequency(Rate::from_khz(1000)),
    ) {
        Ok(spi) => spi
            .with_sck(p.GPIO25)
            .with_mosi(p.GPIO32)
            .with_miso(p.GPIO39),
        Err(e) => {
            esp_println::println!("P2 touch spi init failed: {e:?}");
            loop {
                hold(1000);
            }
        }
    };
    let mut touch = Touch::new(t_spi, t_cs, t_irq);

    esp_println::println!();
    esp_println::println!("P2 touch demo: XPT2046 on SPI3, panel {PANEL_W}x{PANEL_H}");

    display.fill_screen(BLACK);
    display.draw_text(20, 40, "P2 TOUCH", WHITE, BLACK);
    display.draw_text(20, 40 + 9, "TAP 4 CORNERS", YELLOW, BLACK);
    display.draw_text(20, 40 + 18, "THEN A DOT", GREEN, BLACK);
    esp_println::println!("P2 splash: tap the four corners when they appear");
    hold(3000);

    // --- 1. corner calibration ------------------------------------------------
    let mut raws: [Option<Raw>; 4] = [None; 4];
    for (i, (x, y, name)) in CORNERS.iter().enumerate() {
        display.fill_screen(BLACK);
        draw_target(&mut display, *x, *y);
        display.draw_text(20, PANEL_H / 2, name, WHITE, BLACK);
        raws[i] = wait_for_tap(&mut touch, name);
    }

    let (Some(tl), Some(tr), Some(bl), Some(br)) = (raws[0], raws[1], raws[2], raws[3]) else {
        esp_println::println!("P2 calibration failed: missing corner reading, reflash to retry");
        display.fill_screen(BLACK);
        display.draw_text(20, 40, "CAL FAILED", RED, BLACK);
        loop {
            hold(1000);
        }
    };

    let cal = Calibration::from_corners(tl, tr, bl, br);
    esp_println::println!(
        "P2 calibration: x_min={} x_max={} y_min={} y_max={} swap={} invert_x={} invert_y={}",
        cal.x_min,
        cal.x_max,
        cal.y_min,
        cal.y_max,
        cal.swap,
        cal.invert_x,
        cal.invert_y
    );

    // --- 2. tolerance check on the same four corners --------------------------
    display.fill_screen(BLACK);
    display.draw_text(20, 40, "NOW TAP THEM AGAIN", WHITE, BLACK);
    esp_println::println!("P2 check: same four corners again, errors are printed");
    hold(2500);

    let mut worst = 0u32;
    for (i, (tx, ty, name)) in CORNERS.iter().enumerate() {
        display.fill_screen(BLACK);
        draw_target(&mut display, *tx, *ty);
        display.draw_text(20, PANEL_H / 2, name, WHITE, BLACK);
        if let Some(raw) = wait_for_tap(&mut touch, name) {
            match cal.map(raw, PANEL_W, PANEL_H) {
                Some((x, y)) => {
                    let dx = x as i32 - *tx as i32;
                    let dy = y as i32 - *ty as i32;
                    let err = approx_distance(dx, dy);
                    worst = worst.max(err);
                    esp_println::println!(
                        "P2 check {name}: target=({tx},{ty}) got=({x},{y}) dx={dx} dy={dy} err={err}px"
                    );
                    let _ = display.fill(Rect::new(x, y, 5, 5), GREEN);
                    hold(600);
                }
                None => esp_println::println!("P2 check {name}: reading rejected by the filter"),
            }
        }
        let _ = i;
    }
    esp_println::println!("P2 tolerance: worst corner error {worst}px (accept if under 25)");

    // --- 3. live dots ---------------------------------------------------------
    display.fill_screen(BLACK);
    display.draw_text(20, 12, "DRAW WITH FINGER", YELLOW, BLACK);
    esp_println::println!("P2 live: draw on the panel, coordinates are printed");
    loop {
        if let Some((x, y)) = touch.read_panel(&cal) {
            let _ = display.fill(
                Rect::new(x.saturating_sub(2), y.saturating_sub(2), 5, 5),
                BLUE,
            );
            esp_println::println!("P2 live: ({x}, {y})");
            hold(40);
        } else {
            hold(20);
        }
    }
}
