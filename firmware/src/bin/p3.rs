//! Phase P3 BLE bring-up spike: **can the classic ESP32 hold a central link and a
//! peripheral link at the same time?**
//!
//! That question (docs/research/08 §4, first row of the table) decides the
//! architecture: bitchat is a symmetric mesh node that must scan/connect *while*
//! it advertises/accepts. If this chip cannot do both at once, the fallback is
//! role time-slicing (advertise N seconds, scan M seconds), which is wire
//! compatible but adds discovery latency.
//!
//! What this binary does, in order:
//!   1. bring the radio + BLE controller up (`esp-radio` feature `ble`, BTDM);
//!   2. run a GAP peripheral that advertises the **real bitchat service UUID**
//!      (`F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C`, mainnet — the testnet `…4B5A`
//!      build is not used) in a connectable legacy advertisement, and serves a
//!      GATT table with one characteristic (`A1B2C3D4-E5F6-4A5B-8C9D-0E1F2A3B4C5D`,
//!      read/write/write-without-response/notify, as upstream has it);
//!   3. at the same time run a GAP central that scans for that same 128-bit
//!      service and connects to the first peer that advertises it;
//!   4. log, one line at a time and always prefixed `P3 `, every advertising
//!      report, every connection, every disconnection, the negotiated ATT MTU on
//!      each link, and the running number of simultaneous links;
//!   5. keep running forever, printing a periodic status line (links, MTUs,
//!      packets, free heap).
//!
//! The setup this runs in is **one board and one phone**, so the useful answers
//! are "does a stock bitchat app connect to us, and at what ATT MTU" plus "do
//! advertising and scanning really run at once". A second *link* would need a
//! second peer, which this desk does not have; `P3 dual-role:` still prints `2`
//! if that ever happens, but nothing here depends on it. The per-link MTU comes
//! from the ATT exchange (`Connection::att_mtu` after it completes), so 23 means
//! "no exchange happened", not "23 by design".
//!
//! Where the initialisation order comes from: esp-hal at tag
//! `esp-radio-v1.0.0-rc.0`,
//! `examples/ble/bas_peripheral/src/main.rs` (allocator → scheduler → controller →
//! host stack → runner task) with the scanning half taken from
//! `examples/ble/scanner/src/main.rs`. That order is *copied*, not invented; the
//! places where this file deviates are marked `DEVIATION:` and listed in the
//! phase report.
//!
//! Build it with (see the note below — the plain two-word command does not work
//! for this binary):
//!
//! ```text
//! cargo +esp build --release --locked --bin p3
//! ```
//!
//! No extra flags: `p3-ble` is a *default* feature, and `.cargo/config.toml`
//! builds `alloc` from source alongside `core` because this binary links it
//! (through esp-radio, esp-alloc and trouble-host). `./dev.sh build` and
//! `./flash-host.sh` therefore produce this bin like any other.
//!
//! Flash it with:
//!   ELF_REL=/target/xtensa-esp32-none-elf/release/p3 ./flash-host.sh

#![no_std]
#![no_main]

use bt_hci::param::FilterDuplicates;
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Timer};
use esp_alloc as _;
use esp_hal::clock::{ClockConfig, CpuClock, ll::BleLpClkConfig};
use esp_hal::timer::timg::TimerGroup;
use esp_radio::ble::controller::BleConnector;
use esp_sync::NonReentrantMutex;
use trouble_host::prelude::*;

esp_bootloader_esp_idf::esp_app_desc!();

// ---------------------------------------------------------------------------
// bitchat's real GATT identifiers (upstream `BLE/BLEService.swift`, mainnet).
// ---------------------------------------------------------------------------

/// Service UUID as a string, for the `#[gatt_service]` attribute.
const SERVICE_UUID_STR: &str = "f47b5e2d-4a9e-4c5a-9b3f-8e1d2c3a4b5c";

/// The same UUID in BLE air order (little endian: the byte order the
/// advertisement and the ATT tables use on the wire), so the advertisement can
/// be built byte-for-byte. Derived by hand from `F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C`.
const SERVICE_UUID_LE: [u8; 16] = [
    0x5c, 0x4b, 0x3a, 0x2c, 0x1d, 0x8e, 0x3f, 0x9b, 0x5a, 0x4c, 0x9e, 0x4a, 0x2d, 0x5e, 0x7b, 0xf4,
];

/// Characteristic UUID as a string, for the `#[characteristic]` attribute.
const CHAR_UUID_STR: &str = "a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d";

/// How the spike is sized.
///
/// Two links, because the question is exactly two: one we accept, one we
/// initiate. The controller is configured for the same number, so a third
/// (a phone) would be rejected at the controller and the log would say so.
const CONNECTIONS_MAX: usize = 2;
/// L2CAP channels: ATT + signal per connection, so 2 per link. Two links = 4.
const L2CAP_CHANNELS_MAX: usize = 4;
/// HCI command slots in flight. The two examples use 1; with two roles running
/// concurrently (scan-enable from the central task while the peripheral task
/// issues adv-enable) one slot would serialise them and risk starvation, so this
/// spike asks for 4.  DEVIATION from the examples, on purpose.
const HCI_SLOTS: usize = 4;
/// Heap in internal DRAM. `heap_allocator!` puts the backing array in `.bss`,
/// i.e. internal RAM — this board has no PSRAM, and `psram_allocator!` would not
/// link. 72 KiB is what both esp-hal BLE examples use; the status line prints
/// how much of it is actually live so the next phase can trim or grow it with a
/// measurement instead of a guess.
const HEAP_BYTES: usize = 72 * 1024;
/// Status line cadence.
const STATUS_PERIOD: Duration = Duration::from_secs(10);
/// How often the central task looks for a discovered candidate.
const POLL_PERIOD: Duration = Duration::from_millis(200);

/// The HCI controller type: esp-radio's `BleConnector` (BTDM on esp32) plus the
/// bt-hci 0.10 `ExternalController` adapter that trouble-host drives.
type Hci = ExternalController<BleConnector<'static>, HCI_SLOTS>;
/// The host stack type. The lifetime is the borrow of the `HostResources`.
type BtStack<'a> = Stack<'a, Hci, DefaultPacketPool>;

// ---------------------------------------------------------------------------
// Shared state. Every task writes here; nothing is held across an `.await`, so
// a non-reentrant mutex (the same primitive esp-radio uses for its own HCI
// state) is enough and needs no async machinery.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Stats {
    /// Advertising reports the host handed us.
    adv_reports: u32,
    /// Reports that carried our 128-bit service UUID.
    adv_matches: u32,
    /// Link-role bookkeeping: is a link up in each role, and what MTU did it get.
    central_up: bool,
    central_mtu: u16,
    peripheral_up: bool,
    peripheral_mtu: u16,
    /// Connect attempts and their outcome.
    connects: u32,
    connect_failures: u32,
    disconnects: u32,
    /// GATT writes received on the peripheral link (data packets from a peer).
    gatt_writes: u32,
    gatt_write_bytes: u32,
    /// HCI ACL packets the controller reported as sent.
    packets_completed: u32,
    /// Highest number of links seen up at once — the answer to the question.
    peak_links: u8,
    /// Peers that already have a link, in either role. BLE allows one ACL per
    /// peer, so dialling an address that is already connected fails with
    /// "Connection Already Exists" — a property of the controller, not a
    /// dual-role failure. The first flash run did exactly that and spent 30 s
    /// retrying the phone that was already connected to us as a peripheral.
    linked: [Option<Address>; CONNECTIONS_MAX],
    /// Discovery reports ignored because that peer is already linked.
    linked_skips: u32,
    /// Address of the first matching advertiser, waiting for the central task.
    candidate: Option<Address>,
    /// Our own BLE address, so a scan report of ourselves is not mistaken for a peer.
    self_addr: Option<Address>,
}

impl Stats {
    const fn new() -> Self {
        Self {
            adv_reports: 0,
            adv_matches: 0,
            central_up: false,
            central_mtu: 0,
            peripheral_up: false,
            peripheral_mtu: 0,
            connects: 0,
            connect_failures: 0,
            disconnects: 0,
            gatt_writes: 0,
            gatt_write_bytes: 0,
            packets_completed: 0,
            peak_links: 0,
            linked: [None; CONNECTIONS_MAX],
            linked_skips: 0,
            candidate: None,
            self_addr: None,
        }
    }

    const fn links(&self) -> u8 {
        self.central_up as u8 + self.peripheral_up as u8
    }
}

static STATS: NonReentrantMutex<Stats> = NonReentrantMutex::new(Stats::new());

fn stats<R>(f: impl FnOnce(&mut Stats) -> R) -> R {
    STATS.with(f)
}

/// Remember that this peer now has a link, so the scan side stops dialling it.
fn mark_linked(addr: Address) {
    stats(|s| {
        for slot in s.linked.iter_mut() {
            if *slot == Some(addr) {
                return;
            }
            if slot.is_none() {
                *slot = Some(addr);
                return;
            }
        }
    });
}

/// The peer's link is gone; it is diallable again.
fn unmark_linked(addr: Address) {
    stats(|s| {
        for slot in s.linked.iter_mut() {
            if *slot == Some(addr) {
                *slot = None;
            }
        }
    });
}

fn is_linked(addr: Address) -> bool {
    stats(|s| s.linked.contains(&Some(addr)))
}

/// Snapshot of the bookkeeping the status line needs, taken in one lock.
struct Snapshot {
    links: u8,
    peak_links: u8,
    central_up: bool,
    central_mtu: u16,
    peripheral_up: bool,
    peripheral_mtu: u16,
    adv_reports: u32,
    adv_matches: u32,
    linked_skips: u32,
    connects: u32,
    connect_failures: u32,
    disconnects: u32,
    gatt_writes: u32,
    gatt_write_bytes: u32,
    packets_completed: u32,
}

fn snapshot() -> Snapshot {
    stats(|s| Snapshot {
        links: s.links(),
        peak_links: s.peak_links,
        central_up: s.central_up,
        central_mtu: s.central_mtu,
        peripheral_up: s.peripheral_up,
        peripheral_mtu: s.peripheral_mtu,
        adv_reports: s.adv_reports,
        adv_matches: s.adv_matches,
        linked_skips: s.linked_skips,
        connects: s.connects,
        connect_failures: s.connect_failures,
        disconnects: s.disconnects,
        gatt_writes: s.gatt_writes,
        gatt_write_bytes: s.gatt_write_bytes,
        packets_completed: s.packets_completed,
    })
}

/// Record a link going up/down and return the new link count.
fn set_link(role: LinkRole, up: bool, mtu: u16) -> u8 {
    stats(|s| {
        match role {
            LinkRole::Central => {
                s.central_up = up;
                s.central_mtu = if up { mtu } else { 0 };
            }
            LinkRole::Peripheral => {
                s.peripheral_up = up;
                s.peripheral_mtu = if up { mtu } else { 0 };
            }
        }
        let links = s.links();
        if up && links > s.peak_links {
            s.peak_links = links;
        }
        links
    })
}

fn set_mtu(role: LinkRole, mtu: u16) {
    stats(|s| match role {
        LinkRole::Central => s.central_mtu = mtu,
        LinkRole::Peripheral => s.peripheral_mtu = mtu,
    });
}

#[derive(Clone, Copy)]
enum LinkRole {
    Central,
    Peripheral,
}

// ---------------------------------------------------------------------------
// Logging. Every line starts with `P3 ` so the wiring can be grepped out of an
// `espflash monitor` session.
// ---------------------------------------------------------------------------

macro_rules! p3 {
    ($($arg:tt)*) => {
        esp_println::println!("P3 {}", format_args!($($arg)*))
    };
}

/// Scan AD structures for a 128-bit service UUID list (0x06 incomplete / 0x07
/// complete). The host gives us the raw advertisement payload and does not
/// filter, so this is where "does the peer speak bitchat" is decided.
fn adv_has_service(data: &[u8], uuid: &[u8; 16]) -> bool {
    let mut i = 0usize;
    while i + 1 < data.len() {
        let len = data[i] as usize;
        if len == 0 {
            break;
        }
        // len counts the type byte plus payload.
        if i + 1 + len > data.len() {
            break;
        }
        let ad_type = data[i + 1];
        let payload = &data[i + 2..i + 1 + len];
        if ad_type == 0x06 || ad_type == 0x07 {
            let mut j = 0usize;
            while j + 16 <= payload.len() {
                if payload[j..j + 16] == *uuid {
                    return true;
                }
                j += 16;
            }
        }
        i += 1 + len;
    }
    false
}

/// Drains advertising reports: logs every discovery, remembers the first peer
/// advertising bitchat's service so the central task can connect to it.
struct Events;

impl EventHandler for Events {
    fn on_adv_reports(&self, mut reports: LeAdvReportsIter<'_>) {
        let me = stats(|s| s.self_addr);
        while let Some(Ok(report)) = reports.next() {
            let addr = Address::new(report.addr_kind, report.addr);
            if me == Some(addr) {
                // Should not happen (a controller does not report its own
                // advertisement), but if it does the central task must not try to
                // connect to this board.
                p3!("adv-report: ignoring our own address {:?}", addr);
                continue;
            }
            let matches = adv_has_service(report.data, &SERVICE_UUID_LE);

            let (first_match, seen) = stats(|s| {
                s.adv_reports += 1;
                if !matches {
                    return (false, s.adv_reports);
                }
                s.adv_matches += 1;
                // One ACL per peer: dialling a peer we are already linked to
                // (in either role) always fails, so it is never a candidate.
                if s.linked.contains(&Some(addr)) {
                    s.linked_skips += 1;
                    return (false, s.adv_reports);
                }
                // First match wins; later ones are logged but not queued, so a
                // second identical board does not make the central task chase
                // a moving target.
                let first = s.candidate.is_none();
                if first {
                    s.candidate = Some(addr);
                }
                (first, s.adv_reports)
            });

            p3!(
                "adv-report #{}: addr={:?} rssi={}dBm match={} adv_len={}",
                seen,
                addr,
                report.rssi,
                if matches { "yes" } else { "no" },
                report.data.len()
            );

            if first_match {
                p3!(
                    "discovery: peer advertising bitchat service uuid (addr={:?}) -> queued for connect",
                    addr
                );
            }
        }
    }

    fn on_packets_completed(&self, num_completed: usize) {
        stats(|s| s.packets_completed += num_completed as u32);
    }
}

static EVENTS: Events = Events;

// ---------------------------------------------------------------------------
// GATT table: bitchat's service and characteristic, so a stock phone sees the
// same shape it sees from an iPhone or the Android client.
// ---------------------------------------------------------------------------

#[gatt_server]
struct Server {
    bitchat: BitchatService,
}

#[gatt_service(uuid = "f47b5e2d-4a9e-4c5a-9b3f-8e1d2c3a4b5c")]
struct BitchatService {
    #[characteristic(
        uuid = "a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d",
        read,
        write,
        write_without_response,
        notify,
        value = [0u8; 32]
    )]
    packet: [u8; 32],
}

// ---------------------------------------------------------------------------
// Entry point.
//
// Initialisation order copied from examples/ble/bas_peripheral/src/main.rs:
//   esp_hal::init (with `ble_lp_clk`) -> allocator -> scheduler -> controller
//   -> HCI transport -> host stack (+ resources) -> runner task + role tasks.
// The `ble_lp_clk = Xtal` line is copied from that example. The example calls
// `Xtal` the default and a safe choice; it is repeated here so the choice is
// visible, because this board has no 32 kHz crystal and light sleep is therefore
// NOT enabled (modem sleep stays off, `esp_rtos::start` is used without an idle
// hook). If a later phase wants the power saving, that is the knob and the
// prerequisite.
// ---------------------------------------------------------------------------

#[esp_hal::main]
async fn main(_spawner: Spawner) {
    let mut clock = ClockConfig::from(CpuClock::max());
    clock.ble_lp_clk = Some(BleLpClkConfig::Xtal);
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(clock));

    // Printed before the heap, the scheduler and the radio: if this line is
    // missing from the monitor, nothing below it ran and the problem is the
    // console/toolchain, not BLE.
    p3!("boot: esp-hal init ok (cpu 240MHz, ble_lp_clk=Xtal)");

    // 1. Allocator first: the controller, the HCI transport and trouble-host all
    //    allocate, so the heap must exist before the radio is touched.
    esp_alloc::heap_allocator!(size: HEAP_BYTES);

    // 2. Scheduler next: esp-radio's controller drives its own task through
    //    esp-radio-rtos-driver, which esp-rtos implements. TIMG0 is the tick
    //    source in both examples.
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    p3!("bitchat-cyd P3 BLE dual-role spike");
    p3!(
        "heap: {} bytes in internal DRAM (no PSRAM on this board)",
        HEAP_BYTES
    );

    // Static random address derived from the EFUSE MAC.  DEVIATION: the examples
    // hardcode one address, which makes every copy of the firmware indistinguishable
    // to a peer; deriving it from the chip keeps flashed builds distinct.
    let mac = esp_hal::efuse::base_mac_address();
    let mut addr_bytes = [0u8; 6];
    addr_bytes.copy_from_slice(mac.as_bytes());
    // A static random address has the two most significant bits set.
    addr_bytes[5] |= 0xc0;
    let address = Address::random(addr_bytes);
    stats(|s| s.self_addr = Some(address));
    p3!("hw: efuse mac={:?} ble_addr={:?}", mac.as_bytes(), address);

    // 3. Controller. `max_connections(2)` covers the case a phone connects to us
    //    while we are also dialling it (one accepted, one initiated); with one
    //    phone, BLE refuses the second link with `Connection Already Exists`, which
    //    is why the scan side now skips peers it already has a link to. The
    //    controller's own default is CONFIG_BTDM_CTRL_BLE_MAX_CONN_EFF = 3
    //    (esp-wifi-sys-esp32 0.4.0) and the accepted range is 1..=9, so 2 is a
    //    floor, not a ceiling. Modem sleep stays off: it needs a 32 kHz crystal on
    //    this chip.
    let connector = match BleConnector::new(
        peripherals.BT,
        esp_radio::ble::Config::default().with_max_connections(CONNECTIONS_MAX as u8),
    ) {
        Ok(connector) => connector,
        Err(e) => {
            p3!("fatal: BleConnector::new failed: {:?}", e);
            halt().await
        }
    };
    // 4. HCI transport adapter: the controller is driven as an "external"
    //    controller with HCI_SLOTS command slots in flight.
    let controller: Hci = ExternalController::new(connector);
    p3!(
        "radio: BLE controller up (esp32 BTDM, max_connections={}, hci_slots={})",
        CONNECTIONS_MAX,
        HCI_SLOTS
    );

    // 5. Host stack: central + peripheral + GATT server in ONE `Stack`, which is
    //    the whole point — one host, one address, two roles.
    let mut resources: HostResources<DefaultPacketPool, CONNECTIONS_MAX, L2CAP_CHANNELS_MAX> =
        HostResources::new();
    let stack: BtStack<'_> = trouble_host::new(controller, &mut resources)
        .set_random_address(address)
        .build();
    let mut runner = stack.runner();
    p3!(
        "host: trouble-host 0.8 up (conns={}, l2cap_channels={})",
        CONNECTIONS_MAX,
        L2CAP_CHANNELS_MAX
    );
    p3!(
        "gatt: characteristic uuid {} (r/w/wr-no-rsp/notify, 32-byte value)",
        CHAR_UUID_STR
    );
    p3!(
        "hint: open the bitchat app on the phone — the board advertises as a bitchat peer and will accept its link"
    );

    // 6. Runner + both roles + status line, all forever.
    let _ = join(
        runner.run_with_handler(&EVENTS),
        join(
            peripheral_role(&stack),
            join(central_role(&stack), status_loop()),
        ),
    )
    .await;

    // Unreachable: every branch above loops forever.
    p3!("fatal: the host runner stopped; BLE is down");
    halt().await
}

async fn halt() -> ! {
    loop {
        Timer::after(Duration::from_secs(3600)).await;
    }
}

// ---------------------------------------------------------------------------
// Peripheral role: advertise the service, accept a connection, serve it.
// Copied from examples/ble/bas_peripheral/src/main.rs (`advertise` +
// `gatt_events_task`), with the advertisement payload carrying bitchat's
// 128-bit UUID instead of a 16-bit one.
// ---------------------------------------------------------------------------

async fn peripheral_role(stack: &BtStack<'_>) {
    let server = match Server::new_with_config(GapConfig::default("bitchat-p3")) {
        Ok(server) => server,
        Err(e) => {
            p3!("fatal: GATT server build failed: {}", e);
            halt().await
        }
    };
    let mut peripheral = stack.peripheral();

    // 31-byte legacy advertisement: flags (3 bytes) + complete 128-bit service
    // list (18 bytes) = 21 bytes. bitchat's own advertisement carries only the
    // service UUID and no local name, which is exactly why it fits.
    let mut adv_data = [0u8; 31];
    let adv_len = match AdStructure::encode_slice(
        &[
            AdStructure::Flags(LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED),
            AdStructure::CompleteServiceUuids128(&[SERVICE_UUID_LE]),
        ],
        &mut adv_data,
    ) {
        Ok(len) => len,
        Err(e) => {
            p3!("fatal: adv data encoding failed: {:?}", e);
            halt().await
        }
    };
    p3!(
        "gap: service uuid {} (bitchat mainnet, 128-bit), adv payload {} of 31 bytes",
        SERVICE_UUID_STR,
        adv_len
    );

    loop {
        let advertiser = match peripheral
            .advertise(
                &AdvertisementParameters::default(),
                Advertisement::ConnectableScannableUndirected {
                    adv_data: &adv_data[..adv_len],
                    scan_data: &[],
                },
            )
            .await
        {
            Ok(advertiser) => advertiser,
            Err(e) => {
                p3!("adv: start failed: {:?}; retrying in 1s", e);
                Timer::after(Duration::from_secs(1)).await;
                continue;
            }
        };
        p3!("adv: advertising, connectable (PEER: this board is discoverable now)");

        let connection = match advertiser.accept().await {
            Ok(connection) => connection,
            Err(e) => {
                p3!("adv: accept ended: {:?}; re-advertising", e);
                continue;
            }
        };
        // The MTU on a peripheral link is whatever the central asks for; it is
        // 23 until the peer sends ATT_EXCHANGE_MTU_REQ, so this first print is
        // "before", and the status line shows the settled value.
        let peer = connection.peer_address();
        mark_linked(peer);
        let links = set_link(LinkRole::Peripheral, true, connection.att_mtu());
        p3!(
            "link up: role=peripheral peer={:?} mtu={} (ATT default until the peer exchanges) links={}",
            peer,
            connection.att_mtu(),
            links
        );
        announce_dual_role(links);

        let conn = match connection.with_attribute_server(&server) {
            Ok(conn) => conn,
            Err(e) => {
                p3!("gatt: attaching the server to the link failed: {:?}", e);
                set_link(LinkRole::Peripheral, false, 0);
                continue;
            }
        };

        // Serve until the peer goes away.
        //
        // The timer is not decoration: the peripheral link's ATT MTU only moves
        // when the *peer* sends ATT_EXCHANGE_MTU_REQ, and trouble-host 0.8
        // surfaces no event for that exchange, so the value is re-read on a tick
        // rather than waiting for the next write to arrive. `conn.next()` is
        // cancel-safe (a poll_receive over an embassy queue), so dropping it on
        // the timer tick loses nothing.
        let mut mtu_seen = conn.raw().att_mtu();
        let reason = loop {
            let event = select(conn.next(), Timer::after(Duration::from_secs(1))).await;

            let mtu = conn.raw().att_mtu();
            if mtu != mtu_seen {
                mtu_seen = mtu;
                set_mtu(LinkRole::Peripheral, mtu);
                p3!("mtu: peripheral link negotiated att_mtu={}", mtu);
            }

            let event = match event {
                Either::First(event) => event,
                Either::Second(()) => continue,
            };

            match event {
                GattConnectionEvent::Disconnected { reason } => break reason,
                GattConnectionEvent::Gatt { event } => {
                    match &event {
                        GattEvent::Write(write) => {
                            let packet_handle = server.bitchat.packet.handle;
                            let to_packet = write.handle() == packet_handle;
                            write.with_data(|offset, data| {
                                let n = stats(|s| {
                                    s.gatt_writes += 1;
                                    s.gatt_write_bytes += data.len() as u32;
                                    s.gatt_writes
                                });
                                p3!(
                                    "gatt: write handle=0x{:04x} offset={} len={} bitchat_char={}",
                                    write.handle(),
                                    offset,
                                    data.len(),
                                    if to_packet { "yes" } else { "no" }
                                );
                                // The first few packets from a real app are the
                                // only real-world wire bytes this project sees: dump
                                // their heads so the codec can be checked against a
                                // live peer later.
                                if to_packet && n <= 5 {
                                    let head = &data[..data.len().min(32)];
                                    p3!("gatt: write #{} head: {:02x?}", n, head);
                                }
                            });
                        }
                        GattEvent::Read(read) => {
                            p3!("gatt: read handle=0x{:04x}", read.handle());
                        }
                        GattEvent::NotAllowed(other) => {
                            p3!("gatt: request not allowed handle=0x{:04x}", other.handle());
                        }
                        GattEvent::Other(_other) => {
                            // OtherEvent exposes no handle accessor in
                            // trouble-host 0.8; accepting it is what matters.
                            p3!("gatt: other request (no handle accessor in 0.8)");
                        }
                    }
                    // Always answer: an unanswered ATT request stalls the peer's
                    // stack (trouble-host's own example does the same).
                    match event.accept() {
                        Ok(reply) => reply.send().await,
                        Err(e) => p3!("gatt: could not reply: {:?}", e),
                    }
                }
                GattConnectionEvent::DataLengthUpdated {
                    max_tx_octets,
                    max_rx_octets,
                    ..
                } => {
                    p3!(
                        "link: data length updated (peripheral) tx_octets={} rx_octets={}",
                        max_tx_octets,
                        max_rx_octets
                    );
                }
                GattConnectionEvent::ConnectionParamsUpdated {
                    conn_interval,
                    peripheral_latency,
                    supervision_timeout,
                } => {
                    p3!(
                        "link: conn params (peripheral) interval={:?} latency={} timeout={:?}",
                        conn_interval,
                        peripheral_latency,
                        supervision_timeout
                    );
                }
                GattConnectionEvent::PhyUpdated { tx_phy, rx_phy } => {
                    p3!("link: phy (peripheral) tx={:?} rx={:?}", tx_phy, rx_phy);
                }
                GattConnectionEvent::RequestConnectionParams(request) => {
                    // Accept whatever the peer asked for; the spike is not about
                    // link policy.  (Only a central receives this, but matching
                    // exhaustively keeps the arm honest if that changes.)
                    match request.accept(None, stack).await {
                        Ok(()) => p3!("link: accepted peer connection-param request"),
                        Err(e) => p3!("link: connection-param accept failed: {:?}", e),
                    }
                }
                _ => {
                    // GattConnectionEvent has no Debug impl in 0.8, so this arm
                    // cannot print the payload (subrating/frame-space/rate
                    // events land here; none of them matter for the spike).
                    p3!("link: event (peripheral) (unprintable in trouble-host 0.8)");
                }
            }
        };

        let links = set_link(LinkRole::Peripheral, false, 0);
        unmark_linked(peer);
        stats(|s| s.disconnects += 1);
        p3!(
            "link down: role=peripheral peer={:?} reason={:?} links={}",
            peer,
            reason,
            links
        );
    }
}

// ---------------------------------------------------------------------------
// Central role: scan for the service, connect to the first match, hold it.
// From examples/ble/scanner/src/main.rs (Scanner::new + scan), extended with the
// connect half.
// ---------------------------------------------------------------------------

async fn central_role(stack: &BtStack<'_>) {
    let mut central = stack.central();

    // Continuous scan while advertising: the two together are the question.
    // Passive (active would add scan requests and their responses to the log)
    // and with duplicate filtering on, so one peer is one discovery line.
    let scan_config = ScanConfig {
        active: false,
        phys: PhySet::M1,
        interval: Duration::from_millis(100),
        window: Duration::from_millis(100),
        timeout: Duration::from_secs(0),
        filter_duplicates: FilterDuplicates::Enabled,
        filter_accept_list: &[],
    };

    loop {
        let mut scanner = Scanner::new(&mut central);
        let session = match scanner.scan(&scan_config).await {
            Ok(session) => session,
            Err(e) => {
                p3!("scan: start failed: {:?}; retrying in 1s", e);
                Timer::after(Duration::from_secs(1)).await;
                continue;
            }
        };
        p3!("scan: scanning for the bitchat service (1M phy, 100% duty, dup filter on)");

        // Wait for the event handler to queue a match. The handler runs inside
        // the host runner task, so this polls the shared state instead of
        // adding a channel — one less moving part in a bring-up spike.
        let candidate = loop {
            if let Some(candidate) = stats(|s| s.candidate) {
                break candidate;
            }
            Timer::after(POLL_PERIOD).await;
        };

        // Stop scanning before connecting: the controller needs the scan off to
        // start an initiator, and the spike should say so rather than rely on
        // the controller silently doing it.
        session.stop().await;
        p3!("scan: stopped to connect to {:?}", candidate);

        let connect_config = ConnectConfig {
            scan_config: ScanConfig {
                active: false,
                filter_accept_list: &[candidate],
                phys: PhySet::M1,
                interval: Duration::from_millis(100),
                window: Duration::from_millis(100),
                timeout: Duration::from_secs(0),
                filter_duplicates: FilterDuplicates::Disabled,
            },
            connect_params: RequestedConnParams::default(),
        };

        match central.connect(&connect_config).await {
            Ok(conn) => {
                let peer = conn.peer_address();
                let role = conn.role();
                stats(|s| {
                    s.connects += 1;
                    s.candidate = None;
                });
                mark_linked(peer);
                let links = set_link(LinkRole::Central, true, conn.att_mtu());
                p3!(
                    "link up: role=central peer={:?} our_role={:?} mtu={} (before exchange) links={}",
                    peer,
                    role,
                    conn.att_mtu(),
                    links
                );
                announce_dual_role(links);

                // Force the ATT MTU exchange: trouble-host only sends
                // ATT_EXCHANGE_MTU_REQ when a GattClient is created (gatt.rs,
                // `GattClient::new`), so without this the link would sit at the
                // default 23 and the "negotiated MTU" question would go
                // unanswered. Discovery is not needed by the spike, so the
                // client is dropped again right after the exchange.
                match GattClient::<Hci, DefaultPacketPool, 1>::new(stack, &conn).await {
                    Ok(_client) => {
                        let mtu = conn.att_mtu();
                        set_mtu(LinkRole::Central, mtu);
                        p3!(
                            "mtu: central link negotiated att_mtu={} (requested 251)",
                            mtu
                        );
                    }
                    Err(e) => p3!("mtu: exchange failed: {:?}", e),
                }

                // Hold the link and report what happens to it.
                loop {
                    match conn.next().await {
                        ConnectionEvent::Disconnected { reason } => {
                            let links = set_link(LinkRole::Central, false, 0);
                            unmark_linked(peer);
                            stats(|s| s.disconnects += 1);
                            p3!(
                                "link down: role=central peer={:?} reason={:?} links={}",
                                peer,
                                reason,
                                links
                            );
                            break;
                        }
                        ConnectionEvent::DataLengthUpdated {
                            max_tx_octets,
                            max_rx_octets,
                            ..
                        } => {
                            p3!(
                                "link: data length updated (central) tx_octets={} rx_octets={}",
                                max_tx_octets,
                                max_rx_octets
                            );
                        }
                        ConnectionEvent::ConnectionParamsUpdated {
                            conn_interval,
                            peripheral_latency,
                            supervision_timeout,
                        } => {
                            p3!(
                                "link: conn params (central) interval={:?} latency={} timeout={:?}",
                                conn_interval,
                                peripheral_latency,
                                supervision_timeout
                            );
                        }
                        ConnectionEvent::PhyUpdated { tx_phy, rx_phy } => {
                            p3!("link: phy (central) tx={:?} rx={:?}", tx_phy, rx_phy);
                        }
                        _ => {
                            p3!("link: event (central) (unprintable in trouble-host 0.8)");
                        }
                    }
                }
            }
            Err(e) => {
                stats(|s| {
                    s.connect_failures += 1;
                    // Drop the candidate so the next match can be tried: a peer
                    // that refuses us should not be retried forever.
                    s.candidate = None;
                });
                if is_linked(candidate) {
                    p3!(
                        "connect: {:?} is already linked in the other role — one ACL per peer, not a dual-role result",
                        candidate
                    );
                } else {
                    p3!("connect: failed to {:?}: {:?}", candidate, e);
                }
                // Cooldown, so a peer that refuses us (e.g. its own connection
                // slots are full because it is already linked to us in the other
                // role) is retried at a readable rate instead of spinning.
                Timer::after(Duration::from_secs(5)).await;
            }
        }
    }
}

/// Print the link count after every change, and say plainly what one link means.
///
/// With one board and one phone there is exactly one peer, so `links` can only be
/// 0 or 1 here; 2 would mean the controller is holding a central and a peripheral
/// link at once, which only a second peer can show.
fn announce_dual_role(links: u8) {
    if links >= 2 {
        p3!(
            "dual-role: YES — central and peripheral links are up at the same time ({links} links)"
        );
    } else {
        p3!(
            "links: {} up (one peer = one link; a second link needs a second peer, which this setup does not have)",
            links
        );
    }
}

// ---------------------------------------------------------------------------
// Periodic status line.
// ---------------------------------------------------------------------------

async fn status_loop() {
    let start = Instant::now();
    loop {
        Timer::after(STATUS_PERIOD).await;
        let s = snapshot();
        let heap = esp_alloc::HEAP.stats();
        let heap_used = heap.current_usage;
        p3!(
            "status t={}s links={} (peak={}) central={}(mtu={}) peripheral={}(mtu={}) connects={} fails={} disconnects={} adv_seen={} adv_match={} linked_skips={} gatt_writes={} gatt_bytes={} pkts_completed={} heap_used={}/{}",
            start.elapsed().as_secs(),
            s.links,
            s.peak_links,
            if s.central_up { "up" } else { "down" },
            s.central_mtu,
            if s.peripheral_up { "up" } else { "down" },
            s.peripheral_mtu,
            s.connects,
            s.connect_failures,
            s.disconnects,
            s.adv_reports,
            s.adv_matches,
            s.linked_skips,
            s.gatt_writes,
            s.gatt_write_bytes,
            s.packets_completed,
            heap_used,
            heap.size,
        );
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // Never leave the owner guessing whether a hang was a panic: this line is
    // the difference between "the RF is broken" and "our code panicked".
    p3!("panic: {info}");
    loop {}
}
