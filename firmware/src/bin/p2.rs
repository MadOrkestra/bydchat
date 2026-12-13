//! Phase P2 acceptance demo: tap the four corners, then chase a dot.
//!
//! Acceptance (docs/research/05 §3): "tap coordinates map to drawn buttons within
//! tolerance; multi-touch ignored cleanly". The XPT2046 is single-point hardware, so the
//! second half is a non-issue by construction; the first half is what this measures.
//!
//! Flow:
//!   1. ask for four corner taps and record the median raw value of each;
//!   2. derive swap/invert/range from those taps instead of assuming the wiring, anchored
//!      to the pixels the taps were aimed at;
//!   3. ask for the same four corners again and print the pixel error — the tolerance check;
//!   4. tap a grid of twelve buttons and report hits — the check that actually matters,
//!      because twelve buttons is what the UI is: if a tap lands on the button the user
//!      aimed at, the touch stack is finished. Freehand drawing is deliberately *not* a
//!      pass criterion: a resistive panel is for tapping targets, not for penmanship.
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
use cyd_board::touch::{self, Calibration, Raw};
use cyd_board::xpt2046::Touch;
use cyd_board::{PANEL_H, PANEL_W};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::main;
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::time::{Duration, Instant, Rate};

/// Which panel controller init to use — build-time, like the identity. The yellow board is
/// an ILI9341; the black/green CYD2USB boards are ST7789s that need the CYD2USB start-up
/// (`BITCHAT_PANEL=cyd2usb`), otherwise they stay white (bringup-log §2).
const PANEL: cyd_board::display::Panel = match option_env!("BITCHAT_PANEL") {
    Some(v) => {
        if matches!(v.as_bytes(), b"cyd2usb" | b"CYD2USB") {
            cyd_board::display::Panel::Cyd2Usb
        } else {
            cyd_board::display::Panel::Ili9341
        }
    }
    None => cyd_board::display::Panel::Ili9341,
};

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

/// How long a target is ignored after it appears, so a tap meant for the previous one
/// cannot land on it. 400 ms is longer than a human redirect and shorter than impatience.
const ARM_DELAY_MS: u32 = 400;

/// A corner pass whose four taps map further than this from the targets they aimed at is
/// not a calibration, it is a mis-aimed pass: ask again instead of computing nonsense.
const MAX_CALIBRATION_ERROR_PX: u32 = 40;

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
    // Disarm first: wait for any finger that is already down to leave, then ignore the
    // panel for a moment. Without this, a tap aimed at the *previous* target is recorded
    // against the new one — measured on the board on 2026-12-12: the tolerance pass recorded
    // TL's position twice and then TR's for BL, which read as a 344 px "error" that the
    // panel had nothing to do with.
    while touch.pressed() {
        hold(10);
    }
    hold(ARM_DELAY_MS);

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

/// Twelve buttons, 3 x 4, the size the chat UI will actually use: 64 px is roughly a
/// fingertip on a 2.8" panel, and 240x320 holds exactly twelve of them with margins.
const BUTTON_COUNT: usize = 12;
const BUTTON_COLS: u16 = 3;
const BUTTON_W: u16 = 64;
const BUTTON_H: u16 = 64;
const BUTTON_GAP: u16 = 8;
const BUTTON_MARGIN_X: u16 = 16;
const BUTTON_MARGIN_Y: u16 = 20;

const BUTTON_NAMES: [&str; BUTTON_COUNT] = [
    "BUTTON 1",
    "BUTTON 2",
    "BUTTON 3",
    "BUTTON 4",
    "BUTTON 5",
    "BUTTON 6",
    "BUTTON 7",
    "BUTTON 8",
    "BUTTON 9",
    "BUTTON 10",
    "BUTTON 11",
    "BUTTON 12",
];

/// Where button `index` is drawn. Kept as a function so the tap check and the drawing cannot
/// disagree about the geometry.
fn button_rect(index: usize) -> Rect {
    let col = (index as u16) % BUTTON_COLS;
    let row = (index as u16) / BUTTON_COLS;
    Rect::new(
        BUTTON_MARGIN_X + col * (BUTTON_W + BUTTON_GAP),
        BUTTON_MARGIN_Y + row * (BUTTON_H + BUTTON_GAP),
        BUTTON_W,
        BUTTON_H,
    )
}

/// Draw all twelve buttons, highlighting `highlight` in yellow.
fn draw_button_grid(display: &mut Display<'_>, highlight: usize) {
    display.fill_screen(BLACK);
    display.draw_text(8, 4, "TAP THE YELLOW BUTTON", WHITE, BLACK);
    for index in 0..BUTTON_COUNT {
        let rect = button_rect(index);
        let colour = if index == highlight { YELLOW } else { 0x2945 };
        let _ = display.fill(rect, colour);
    }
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
    display.init(&Config {
        panel: PANEL,
        ..Config::default()
    });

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
    display.draw_text(20, 40 + 18, "THEN 12 BUTTONS", GREEN, BLACK);
    esp_println::println!("P2 splash: tap the four corners, then twelve buttons");
    hold(3000);

    // --- 1. corner calibration ------------------------------------------------
    // Up to three attempts: a mis-aimed pass is a human-impatience artefact, not a fault,
    // and the alternative (trusting it) produces a transform that is wrong everywhere and
    // a demo that blames the hardware. Each attempt is checked by mapping the four taps
    // back onto the four targets before anything is believed.
    let mut cal: Option<Calibration> = None;
    for attempt in 1..=3u32 {
        let mut raws: [Option<Raw>; 4] = [None; 4];
        for (i, (x, y, name)) in CORNERS.iter().enumerate() {
            display.fill_screen(BLACK);
            draw_target(&mut display, *x, *y);
            display.draw_text(20, PANEL_H / 2, name, WHITE, BLACK);
            if attempt > 1 {
                display.draw_text(20, PANEL_H / 2 - 12, "TRY AGAIN", YELLOW, BLACK);
            }
            raws[i] = wait_for_tap(&mut touch, name);
        }

        let (Some(tl), Some(tr), Some(bl), Some(br)) = (raws[0], raws[1], raws[2], raws[3]) else {
            esp_println::println!("P2 calibration attempt {attempt}: missing corner reading");
            continue;
        };

        let targets = [
            (CORNERS[0].0, CORNERS[0].1),
            (CORNERS[1].0, CORNERS[1].1),
            (CORNERS[2].0, CORNERS[2].1),
            (CORNERS[3].0, CORNERS[3].1),
        ];
        let candidate = Calibration::from_targets(tl, tr, bl, br, targets);
        let worst =
            touch::worst_corner_error(&candidate, [tl, tr, bl, br], targets, (PANEL_W, PANEL_H));

        match worst {
            Some(err) if err <= MAX_CALIBRATION_ERROR_PX => {
                // The anchors are in the line on purpose: a calibration that treats inset
                // crosshairs as the panel edges is the one bug this phase produced, and the
                // anchors make that visible in the log instead of a mysterious offset.
                esp_println::println!(
                    "P2 calibration: x_min={} x_max={} y_min={} y_max={} x_at=({},{}) y_at=({},{}) swap={} invert_x={} invert_y={} self_check={}px",
                    candidate.x_min,
                    candidate.x_max,
                    candidate.y_min,
                    candidate.y_max,
                    candidate.x_at_min,
                    candidate.x_at_max,
                    candidate.y_at_min,
                    candidate.y_at_max,
                    candidate.swap,
                    candidate.invert_x,
                    candidate.invert_y,
                    err
                );
                cal = Some(candidate);
                break;
            }
            Some(err) => esp_println::println!(
                "P2 calibration attempt {attempt}: REJECTED, taps land {err}px from their targets (limit {MAX_CALIBRATION_ERROR_PX}px) - aim at the crosshair centre"
            ),
            None => esp_println::println!(
                "P2 calibration attempt {attempt}: REJECTED, readings could not be mapped"
            ),
        }
    }

    let Some(cal) = cal else {
        esp_println::println!("P2 calibration failed: three mis-aimed passes, RESET to retry");
        display.fill_screen(BLACK);
        display.draw_text(20, 40, "CAL FAILED", RED, BLACK);
        loop {
            hold(1000);
        }
    };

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
                    let err = touch::approx_distance(dx, dy);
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

    // --- 3. button taps: does a tap land on the button that was aimed at? -----
    display.fill_screen(BLACK);
    display.draw_text(8, 4, "TAP THE YELLOW BUTTON", WHITE, BLACK);
    esp_println::println!("P2 buttons: tap the yellow button each time it moves");

    let mut hits = 0usize;
    let mut worst = 0u32;
    for (i, name) in BUTTON_NAMES.iter().enumerate() {
        draw_button_grid(&mut display, i);
        let Some(raw) = wait_for_tap(&mut touch, name) else {
            esp_println::println!("P2 button {}/{}: no reading", i + 1, BUTTON_COUNT);
            continue;
        };
        match cal.map(raw, PANEL_W, PANEL_H) {
            Some((x, y)) => {
                let target = button_rect(i);
                let inside = x >= target.x
                    && x < target.x + target.w
                    && y >= target.y
                    && y < target.y + target.h;
                let cx = target.x + target.w / 2;
                let cy = target.y + target.h / 2;
                let err = touch::approx_distance(x as i32 - cx as i32, y as i32 - cy as i32);
                worst = worst.max(err);
                if inside {
                    hits += 1;
                }
                esp_println::println!(
                    "P2 button {}/{}: got=({x},{y}) centre=({cx},{cy}) err={err}px hit={}",
                    i + 1,
                    BUTTON_COUNT,
                    if inside { "yes" } else { "NO" }
                );
                let _ = display.fill(
                    Rect::new(x.saturating_sub(2), y.saturating_sub(2), 5, 5),
                    BLUE,
                );
                hold(300);
            }
            None => esp_println::println!("P2 button {}/{}: reading rejected", i + 1, BUTTON_COUNT),
        }
    }
    esp_println::println!(
        "P2 buttons: {hits}/{BUTTON_COUNT} hit, worst offset from a button centre {worst}px (accept if all hit)"
    );
    display.fill_screen(BLACK);
    if hits == BUTTON_COUNT {
        display.draw_text(8, 4, "P2 PASS", GREEN, BLACK);
        display.draw_text(8, 20, "TOUCH DONE", WHITE, BLACK);
        esp_println::println!("P2 RESULT: OK - every button was hit");
    } else {
        display.draw_text(8, 4, "P2 PARTIAL", RED, BLACK);
        esp_println::println!("P2 RESULT: {} button(s) missed", BUTTON_COUNT - hits);
    }
    esp_println::println!("P2 done - RESET to run again");

    loop {
        hold(1000);
    }
}
