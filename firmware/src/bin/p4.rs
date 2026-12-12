//! Phase P4 self-test: does the *board* produce the same bytes the host does?
//!
//! The cases live in `bitchat-proto`'s `selftest` module so that this binary and
//! `cargo test -p bitchat-proto --features selftest` run the *same* code over the *same*
//! vector bytes. What differs is only who reports: here the results leave UART0 at
//! 115200, one `P4 PASS`/`P4 FAIL` line per case, then a summary.
//!
//! Why on target at all: the host is `std` on a 64-bit little-endian CPU, the board is
//! `no_std` on a 32-bit Xtensa. `u64` timestamps, big-endian `u16` fragment fields, shifts,
//! `usize` width and alignment are exactly what a host test cannot prove for the target.
//!
//! Flash and read it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/p4 ./flash-host.sh
//!   ./dev.sh monitor
//!
//! The last two lines are `P4 summary: n/m passed` and a verdict. Anything but `OK` means
//! the codec must not be trusted on target even though the host is green — investigate
//! before moving on to P5.

#![no_std]
#![no_main]

use esp_hal::main;

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("P4 panic: {info}");
    loop {
        core::hint::spin_loop();
    }
}

#[main]
fn main() -> ! {
    esp_println::println!("P4 bitchat codec self-test on target");
    esp_println::println!(
        "P4 firmware {} {}",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    );

    let (passed, total) = bitchat_proto::selftest::run(|name, outcome| match outcome {
        Ok(()) => esp_println::println!("P4 PASS {name}"),
        Err(failure) => esp_println::println!(
            "P4 FAIL {name}: first difference at byte {}: got 0x{:02x} want 0x{:02x}",
            failure.offset,
            failure.got,
            failure.want
        ),
    });

    esp_println::println!("P4 summary: {passed}/{total} passed");
    if passed == total {
        esp_println::println!("P4 RESULT: OK - board codec matches upstream vectors");
    } else {
        esp_println::println!("P4 RESULT: FAILED - do not trust the codec on target");
    }
    esp_println::println!("P4 done - RESET to run again");

    loop {
        core::hint::spin_loop();
    }
}
