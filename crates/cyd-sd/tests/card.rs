//! These tests need the mock card — run with `--features mock` (CI does; a plain
//! `cargo test -p cyd-sd` compiles this file empty).
#![cfg(feature = "mock")]

//! The SD protocol core against the mock card: init, timeouts as byte budgets, the
//! write-completion sequence, and the typed errors. These tests pin the sequence
//! `probe21` proved on the bench so a refactor cannot silently re-break it
//! (bringup-log §6zz-3).

use cyd_sd::mock::{MockCard, MockCs};
use cyd_sd::sd::{BLOCK_LEN, Card, SdError};

fn healthy() -> Card<MockCard, MockCs> {
    // The mock is both the bus and the chip select: one struct implements both traits,
    // and the card's `selected` flag is exactly what CS controls.
    let mut bus = MockCard::new();
    bus.blocks[7] = core::array::from_fn(|i| (i % 251) as u8); // known content, block 7
    Card::new(bus, MockCs)
}

#[test]
fn init_identifies_an_sdhc_card() {
    let mut card = healthy();
    let info = card.init().expect("init on a healthy mock");
    assert!(info.sdhc);
    assert_eq!(info.capacity_bytes, 32 * 1024); // the mock's v1 CSD says 32 KiB
    assert_eq!(card.capacity_bytes(), info.capacity_bytes);
}

#[test]
fn init_without_a_card_is_no_card() {
    let mut bus = MockCard::new();
    bus.present = false;
    let mut card = Card::new(bus, MockCs);
    assert_eq!(card.init(), Err(SdError::NoCard));
}

#[test]
fn init_retries_cmd0_within_the_round_budget() {
    let mut bus = MockCard::new();
    bus.cmd0_rounds_needed = 50; // a slow power-up: 50 rounds of silence first
    let mut card = Card::new(bus, MockCs);
    let info = card.init().expect("init survives a slow start");
    assert!(info.sdhc);
}

#[test]
fn an_sd_v1_card_is_reported_not_sd() {
    let mut bus = MockCard::new();
    bus.v1_card = true; // CMD8 answered with the illegal-command bit
    let mut card = Card::new(bus, MockCs);
    assert_eq!(card.init(), Err(SdError::NotSd));
}

#[test]
fn a_v2_csd_declares_its_capacity_the_v2_way() {
    // Parse-only (see csd_v2_512kib): pins the v2 capacity formula the bench cards use.
    let bus = MockCard::new().with_csd(cyd_sd::mock::csd_v2_512kib());
    let mut card = Card::new(bus, MockCs);
    let info = card.init().expect("init");
    assert!(info.sdhc);
    assert_eq!(info.capacity_bytes, 512 * 1024);
}

#[test]
fn a_bad_voltage_echo_is_typed() {
    let mut bus = MockCard::new();
    bus.bad_voltage_echo = true;
    let mut card = Card::new(bus, MockCs);
    assert_eq!(card.init(), Err(SdError::VoltageMismatch));
}

#[test]
fn a_written_block_roundtrips_byte_for_byte() {
    let mut card = healthy();
    card.init().expect("init");

    let mut block = [0u8; BLOCK_LEN];
    for (i, slot) in block.iter_mut().enumerate() {
        *slot = (i * 7 + 13) as u8;
    }
    card.write_block(3, &block).expect("write");
    let mut back = [0u8; BLOCK_LEN];
    card.read_block(3, &mut back).expect("read back");
    assert_eq!(back, block);
    // And the mock's array really holds it (the read did not answer from thin air).
    assert_eq!(card.bus().blocks[3], block);
}

#[test]
fn a_rejected_write_carries_the_card_token() {
    let mut bus = MockCard::new();
    bus.reject_writes = true; // mock answers the data-response token with 0x0B
    let mut card = Card::new(bus, MockCs);
    card.init().expect("init");
    let block = [0xAB; BLOCK_LEN];
    assert_eq!(
        card.write_block(2, &block),
        Err(SdError::WriteRejected { token: 0x0B })
    );
}

#[test]
fn a_silent_card_times_out_a_read_within_the_byte_budget() {
    let mut bus = MockCard::new();
    bus.eat_reads = true; // CMD17 answered, then no data token, ever
    let mut card = Card::new(bus, MockCs);
    card.init().expect("init");
    let mut block = [0u8; BLOCK_LEN];
    assert_eq!(card.read_block(1, &mut block), Err(SdError::ReadTimeout));
    // The bound is a byte count, not wall time: the read must have given up after the
    // token budget, not spun forever. Slack covers the command framing itself.
    let spent = card.bus().bytes_seen;
    assert!(spent < 8192 + 512, "read gave up after {spent} bytes");
}

#[test]
fn a_read_waits_out_busy_from_a_previous_write() {
    let mut bus = MockCard::new();
    bus.read_busy_bytes = 1024; // the card holds DAT0 low for 1024 bytes first
    bus.blocks[5] = core::array::from_fn(|i| (i % 199) as u8);
    let mut card = Card::new(bus, MockCs);
    card.init().expect("init");
    let mut back = [0u8; BLOCK_LEN];
    card.read_block(5, &mut back).expect("busy waited out");
    assert_eq!(back, card.bus().blocks[5]);
}

#[test]
fn a_read_past_capacity_is_refused_before_the_bus_sees_it() {
    let mut card = healthy();
    card.init().expect("init");
    let before = card.bus().bytes_seen;
    let mut block = [0u8; BLOCK_LEN];
    assert_eq!(
        card.read_block(1_000_000, &mut block),
        Err(SdError::AddressOutOfRange { index: 1_000_000 })
    );
    assert_eq!(card.bus().bytes_seen, before, "no bus traffic");
}

#[test]
fn erase_blocks_clears_the_range_only() {
    let mut card = healthy();
    card.init().expect("init");
    card.erase_blocks(2, 5).expect("erase");
    for index in 2..=5 {
        let mut block = [0u8; BLOCK_LEN];
        card.read_block(index, &mut block).expect("read erased");
        assert_eq!(block, [0xFF; BLOCK_LEN], "block {index} erased");
    }
    // Neighbours untouched (the mock starts erased; write a mark first to prove it).
    let mark = [0x5A; BLOCK_LEN];
    card.write_block(6, &mark).expect("write neighbour");
    card.erase_blocks(2, 5).expect("erase again");
    let mut block = [0u8; BLOCK_LEN];
    card.read_block(6, &mut block).expect("read neighbour");
    assert_eq!(block, mark);
}
