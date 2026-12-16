# KNOWN LIMITATIONS

Every caveat, ceiling and accepted trade-off in this firmware, in one place. Anything
listed here is **known, deliberate (or at least accepted), and tracked** — it is not a bug
report, and it is not an invitation to "fix" it without reading the tracking issue first.
Each entry names where the truth lives (source, issue, or bench log) and what changing it
would take.

Last swept: 2026-12-16 (#76's close-out). When a new limitation is accepted — in an issue,
a bench round or a design decision — add it here in the same commit.

---

## Sessions and the mesh

### The session table holds 4 simultaneous DM partners
`MAX_SESSIONS = 4` (`crates/bitchat-node/src/node.rs`) — a deliberate ceiling, not a
leftover: each `Session` lives inside the node's fixed 12 KiB stack temporary and the RAM
budget (`research/05` §2.1) is what bounds it. A fifth DM partner evicts the **stalest**
session (least recently used, `Node::store`), never an arbitrary live one; the evicted
partner re-establishes lazily on its next DM (the same path that created it). Raising it
needs a re-measured budget, not a one-line change. (#76, owner decision 2026-12-16: "stick
to 4".)

### Sessions are established lazily — the first DM to a new peer waits for a handshake
The board does not open XX with every peer it meets (`INITIATE_XX = false`, #76): the
first private payload to a peer without a session parks in the outbox and triggers XX
(`maybe_begin_xx`); the session-just-up flush sends the parked text. The first DM to a
newly met peer therefore costs a handshake round trip (~1–3 s) before it leaves — accepted
by the owner (upstream behaves the same, and the pro-active dial burned the phone's shared
handshake rate budget on bystanders).

### The outbox is RAM-only — rebooting the SENDER drops parked DMs
Parked DMs (the at-least-once copy every outgoing DM gets) live in the retrying outbox
(#114) and die with a reboot — *displayed* history persists to flash (#115/#116), the
outbox does not. A rebooting *receiver* is fully covered (the sender's outbox re-sends);
rebooting the *sender* between queue and successful send loses that message (#113's
residual window, accepted when #113 closed).

### One queued outbound frame at a time
`OUTBOUND` holds ONE frame (the console is a human typing, not a producer); a deeper queue
needs a drop policy that does not exist yet. A busy moment serializes sends; the outbox
parks what does not fit (`#81`'s fan-out sends one frame per link from the same slot).

### A re-handshake while a frame waits leaves the frame's seal stale
The queued frame is sealed against the session that existed when it was queued; a peer
that re-handshakes before the frame leaves makes the seal undecryptable — the phone's
decrypt fails and the content is lost (the "Known limit" note on `take_outbound`;
#99/#100's refused frames are the measured shape). The thorough fix is re-sealing at send
time. DMs are *not* subject to this — they park as plaintext in the outbox and re-seal
fresh on every attempt (#120).

### No store-and-forward for DMs
A relay forwards live frames; a peer that is unreachable now waits for its return. There
is no Nostr/courier fallback (upstream has both) — a session that evaporates makes the
peer unreachable until a fresh handshake succeeds. (#76's consequence 3.)

### Board-dialled links to the phone do not exist — by design
The dial arbitration (`should_dial`, extended to the BLE dial in #133) never opens a link
to a peer whose id ranks below ours: the phone (e0ab…) only ever connects to us as
central. The phone's own links still drop occasionally (screen-off, BT events) and
reconnect within seconds. The `dial_arb_skips` gate is armed but was not exercised in the
closing soak — the phone's linked-state advertisement carries no service UUID
(`logs/monitor-16-c*.log`, `bringup-log.md` §6zz-2).

---

## BLE and the radio

### Two simultaneous links — the third peer waits
The ESP32 classic's controller takes 2 connections (`CONNECTIONS_MAX`); a third peer's
connection is refused (`link_refused_full`) and it retries. There is no third bench board,
so three-hop relays are untested by construction (`AGENTS.md` §1).

### esp-radio 1.0.0-rc.0 BLE internal-heap leak across teardown cycles
Repeated link up/down cycles leak internal BLE heap until the board OOM-panics. OPEN as
#78; likely upstream-bound. Related instability family: BLE-controller asserts in the ROM
(`lld_evt.c` 2411, `llc.c` — §6zo) that halt the controller; not our code, distinct
signatures.

### The scanner can wedge after a remote disconnect
Mitigated (the scan start is raced with `SCAN_START_TIMEOUT_SECS` and restarted, 2026-12-15),
but the underlying esp-radio behaviour — a `scan()` that never returns after the phone
tears a link down — remains in the stack.

### An announce waits for the ATT MTU exchange
At the 23-byte default MTU nothing of ours fits; the first announce leaves only after the
peer's MTU exchange (measured: the stock app always sends one; `research/03` §8).

### The phone's linked-state advertisement carries no bitchat service UUID
A phone whose link is up advertises 18 bytes that do not match (`adv_match` only counts
service-carrying adverts). Discovery of a phone therefore happens when the phone wants to
be found — the boards never dial it anyway (see the mesh section).

---

## Secrets and storage

### Group keys and the identity sit in plaintext flash
Accepted for this hardware (2026-12-16, #24 closed): encrypting group keys under a device
key that itself lives in plaintext flash protects nothing — the circularity is the point.
The production fix is ESP32 flash encryption (eFuse-keyed AES-XTS at first boot) — a
device decision with brick/recovery tradeoffs. The corruption vectors around the store
(boot-halt via `name_len`, FNV-1a, the shared 0xE000 sector) ARE fixed and host-tested;
`research/09` carries the threat model.

### The bench boards' identities are publicly derivable
Dev-seed identities (#23): anyone who has seen this repo can derive the boards' keys and
impersonate them. `ALLOW_DEV_IDENTITY=1` gates *our* sessions, not theirs. Do not treat a
bench board as a real identity. `console gnew` also prints a new group's key over UART0 —
a bench diagnostic; the logs directory is git-ignored, and the print must go on a
production identity.

### The message log is a bounded ring: 12 RAM lines, 16 flash sectors, 64 index slots
`UI_LOG` keeps 12 lines in RAM (all conversations share it); the flash ring
(`0x3F0000`, 16 × 4 KiB) holds the history the scrollback reads; the resident index caps
at 64 records. Older history is gone — upstream keeps 1337 messages per room (#80). Three
consecutive append failures disable persistence for the session (`MSGLOG_FAULTS`).

### Displayed text is ASCII-only, truncated at 255 bytes
The on-screen text sanitiser keeps printable ASCII (`research/03` §7 — the font's glyph
coverage); a message's standard content caps at 255 bytes (`private_message::MAX_CONTENT`)
and extended content beyond that is truncated, with the length printed beside it.

---

## Build and environment

### `cargo` alone fails — the repo pins the `esp` toolchain channel
`rust-toolchain.toml` pins `channel = "esp"` for the whole repository: firmware builds use
`cargo +esp`, host crates use `RUSTUP_TOOLCHAIN=stable cargo … --target
x86_64-unknown-linux-gnu` (CI encodes both). A fresh checkout where the `esp` toolchain is
not installed builds nothing (`AGENTS.md` §2).

### A build without `BITCHAT_UI=1` boots healthy with a dark glass
Which reads as "the flash failed" from the bench. The UI, the console and the mesh all
work either way; only the display is gated (`bringup-log.md` §6zw).

### The UI sends over the outbox path — a reboot mid-conversation loses unsent compose text
The compose buffer is RAM; nothing persists it. (Part of the same persistence story as the
outbox, #80 step 2.)

---

## Unfinished

### The licence story and the docs split are open (#83)
The repo quotes upstream source (Unlicense) and vendor documentation; what this repo's own
licence is, and which docs are development-internal vs public, is an open owner decision.

### Read receipts toward the phone depend on the phone's settings
The phone emits 0x02 read receipts only with its "Send Read Receipts" on (Everyday Mode;
Stealth forces it off) — #106 closed as phone-settings. A missing green mark on the
phone→board direction is a settings check, not a firmware bug.
