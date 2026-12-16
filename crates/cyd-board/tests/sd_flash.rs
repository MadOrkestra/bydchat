//! The `Flash`-over-SD adapter: byte addressing with NOR semantics on a block device.
//! Everything here runs on the scripted mock card (`cyd-sd`'s `mock` feature) — the
//! same card implementation the protocol-core tests assert against.

use cyd_board::sd_flash::SdFlash;
use cyd_board::store::{Error, Flash, Key, Region, Store};
use cyd_sd::mock::{MockCard, MockCs};
use cyd_sd::sd::Card;

fn flash() -> SdFlash<MockCard, MockCs> {
    let bus = MockCard::new();
    SdFlash::new(Card::new(bus, MockCs))
}

#[test]
fn repeated_reads_within_a_block_cost_one_card_read() {
    let mut f = flash();
    f.init().expect("init");
    f.write(0, &[0x11; 600]).expect("two blocks written");
    let mut buf = [0u8; 8];
    f.read(0, &mut buf).expect("first read");
    let after_first = f.card().bus().bytes_seen;
    f.read(4, &mut buf).expect("second read, same block");
    let after_second = f.card().bus().bytes_seen;
    assert_eq!(after_second, after_first, "cache hit: no card traffic");
    f.read(600, &mut buf).expect("third read, other block");
    assert!(
        f.card().bus().bytes_seen > after_second,
        "a different block goes to the card"
    );
}

#[test]
fn a_write_invalidates_the_cached_block() {
    let mut f = flash();
    f.init().expect("init");
    f.write(0, &[0x11; 16]).expect("seed");
    let mut buf = [0u8; 16];
    f.read(0, &mut buf).expect("cache the block");
    f.write(4, &[0x22; 4]).expect("patch through the cache");
    f.read(0, &mut buf).expect("read back after write");
    assert_eq!(&buf[..4], &[0x11; 4]);
    assert_eq!(&buf[4..8], &[0x22; 4]);
    assert_eq!(&buf[8..], &[0x11; 8]);
}

#[test]
fn init_reports_the_mock_capacity() {
    let mut f = flash();
    // The mock's CSD declares 1 MiB — the card's declared capacity, not the mock's
    // block array size (the two are deliberately different: the adapter must trust the
    // CSD, and the array only has to cover the blocks a test actually touches).
    assert_eq!(f.init().expect("init"), 32 * 1024);
    assert_eq!(f.len(), 32 * 1024);
}

#[test]
fn a_write_straddling_blocks_patches_only_the_target_bytes() {
    let mut f = flash();
    f.init().expect("init");
    // A write from 500 to 599 crosses the block 0/1 boundary.
    let payload: Vec<u8> = (0..100).map(|i| (i * 3) as u8).collect();
    f.write(500, &payload).expect("write");

    let mut back = vec![0u8; 100];
    f.read(500, &mut back).expect("read back");
    assert_eq!(back, payload);

    // Neighbours inside both blocks keep the erased state.
    let mut before = [0u8; 500];
    f.read(0, &mut before).expect("read head");
    assert_eq!(before, [0xFF; 500]);
    let mut after = [0u8; 412];
    f.read(600, &mut after).expect("read tail");
    assert_eq!(after, [0xFF; 412]);
}

#[test]
fn erase_reads_back_as_ff_and_keeps_the_neighbours() {
    let mut f = flash();
    f.init().expect("init");
    f.write(0, &[0x11; 2048]).expect("fill first four blocks");
    // Erase the middle of blocks 1 and 2 (not block-aligned on either side).
    f.erase(700, 500).expect("erase");
    let mut mid = [0u8; 500];
    f.read(700, &mut mid).expect("read erased");
    assert_eq!(mid, [0xFF; 500]);
    // Bytes just outside the erased range keep their value.
    let mut edges = [0u8; 701];
    f.read(0, &mut edges).expect("read head");
    assert_eq!(edges[..699], [0x11; 699]);
    let mut tail = [0u8; 848];
    f.read(1200, &mut tail).expect("read tail");
    assert_eq!(tail, [0x11; 848]);
}

#[test]
fn out_of_range_offsets_are_refused_before_the_bus_is_touched() {
    let mut f = flash();
    f.init().expect("init");
    let mut buf = [0u8; 8];
    let past_end = 32 * 1024 - 4; // past the CSD-declared capacity
    assert_eq!(f.read(past_end, &mut buf), Err(Error::Flash));
    assert_eq!(f.write(past_end, &[0; 8]), Err(Error::Flash));
    assert_eq!(f.erase(past_end, 8), Err(Error::Flash));
}

/// The actual payoff: the node's record log mounts on an SD window and round-trips a
/// key, including the compaction path (write twice, read the newest).
#[test]
fn the_store_log_mounts_on_an_sd_window_and_roundtrips_a_key() {
    let mut f = flash();
    f.init().expect("init"); // the adapter refuses everything until the card is up
    // A two-sector window 8 KiB into the card — away from block 0 by convention.
    let region = Region::new(f, 8 * 1024, 2 * cyd_board::store::SECTOR_LEN);
    let mut store = Store::mount(region).expect("mount on SD");

    let stamp: [u8; cyd_board::store::CLOCK_RECORD_LEN] =
        core::array::from_fn(|i| (i * 11 + 5) as u8);
    store.write(Key::Clock, &stamp).expect("write clock");
    let mut back = [0u8; cyd_board::store::CLOCK_RECORD_LEN];
    let n = store.read_into(Key::Clock, &mut back).expect("read clock");
    assert_eq!(n, cyd_board::store::CLOCK_RECORD_LEN);
    assert_eq!(back, stamp);

    // A second write of the same key: the log appends, compacts, and the newest wins.
    let stamp2: [u8; cyd_board::store::CLOCK_RECORD_LEN] =
        core::array::from_fn(|i| (i * 13 + 1) as u8);
    store.write(Key::Clock, &stamp2).expect("rewrite clock");
    let n = store
        .read_into(Key::Clock, &mut back)
        .expect("read clock 2");
    assert_eq!(n, cyd_board::store::CLOCK_RECORD_LEN);
    assert_eq!(back, stamp2);

    // Remount on the same card (the log's own remount pattern): the record survives the
    // "power cycle" — the data is on the (mock) card, not in RAM.
    let mut store2 = Store::mount(store.into_inner()).expect("remount on SD");
    let mut back2 = [0u8; cyd_board::store::CLOCK_RECORD_LEN];
    let n = store2
        .read_into(Key::Clock, &mut back2)
        .expect("read clock after remount");
    assert_eq!(n, cyd_board::store::CLOCK_RECORD_LEN);
    assert_eq!(back2, stamp2);
}

/// The mock card's fault injection reaches through the adapter: a card that rejects
/// writes surfaces as the store's `Error::Flash`, exactly the contract the log treats
/// as "device refused".
#[test]
fn a_rejected_write_surfaces_as_flash_error() {
    let mut bus = MockCard::new();
    bus.reject_writes = true;
    let mut f = SdFlash::new(Card::new(bus, MockCs));
    f.init().expect("init");
    assert_eq!(f.write(0, &[0x01; 16]), Err(Error::Flash));
}
