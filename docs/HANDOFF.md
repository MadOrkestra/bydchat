# HANDOFF — encrypted 1:1 messaging with the stock bitchat iPhone app (2026-12-13, ~20:45)

Read `STATUS.md` first for the project state; this file is the specific handoff for the P5
private-messaging work. Latest commits: `b9e7e19` (p5 stash), `2942d8e` (reassembly waves),
`2abca82` (replay test). **Not pushed.**

## Where things stand — honestly

**Working on hardware** (log `logs/flash-p5-20261213T193837Z.log`, and `…T192251Z.log`):

- The phone connects to the board (`link up: role=peripheral`) and the link is **stable**
  (0 drops in 130+ s). Central-role links (board dials phone) are 100% remote-terminated by
  the phone within ~30 s in every log so far — treat peripheral role as the only good mode.
- Noise XX completes (`SESSION UP`), and in-session text DMs are answered:
  `pm: text="hmm"` → `ack: hmm`, etc. (4 replies in the 19:38 log: hmm, ok, test, hopp).
- Fragment-wave reassembly works for the sets that fit the 8 slots.
- Stale-session self-heal works (DecryptFailed → drop session → re-XX → recover).

**Still broken — the owner's report:** after the ESP32 is replugged, the phone's *queued
offline* message ("tester offline", sent 20:26:17 while the board was unplugged) **never gets
answered**. The board sent 5 replies after coming back up, none of them the pending message.
In the 19:38 log the text "tester" appears **nowhere**: the message never decrypted, so it
never reached `pm:` — the stash never saw it (no `stash:` retry lines either, i.e. the frame
was never even parked).

## Root-cause analysis (evidence-based)

The pending message is longer than a single BLE write, so the phone sends it as a **fragment
set** (observed: `total: 2` or `total: 3`, chunks 205+51+…). In the 19:38 log the phone floods
**waves of 30+ distinct `index: 0` fragments** (fresh fragment IDs per resend round) before the
matching `index: 1`s. With `MAX_CONCURRENT = 8` the tail of each wave survives, but a given
message's set only completes if its own fragments land within 8 newer sets — the pending
message's set keeps getting evicted, so it never reassembles, never decrypts, never gets
stashed, never gets a reply. The 4 replies that did go out were shorter messages that fit in
one write or whose sets happened to survive.

So the chain is: **reassembly capacity is still the bottleneck**, not the session, not the
stash. The stash only helps messages that *do* reassemble but arrive pre-session.

## What to try next (in order)

1. **Raise `MAX_CONCURRENT`** in `crates/bitchat-mesh/src/reassembly.rs` (8 → 16–24) and/or shrink
   `MAX_FRAME` (512 → 320) to keep `size_of::<Node>()` under the 12 KiB stack budget
   (`the_node_fits_the_stack_that_has_to_hold_a_temporary_of_it` in
   `crates/bitchat-node/tests/loopback.rs` — `.bss` and the main stack share one DRAM region;
   a static stash of 2 KiB already caused a stack-guard crash once, see bringup-log §6z
   addenda). Alternatively move the reassembler's slot buffers to the heap like the stash.
2. **Verify on the log**, not on assumptions: after the next flash, `grep -c "pm: from"` and
   check that the offline message's text appears. `stash: retrying` lines only appear if a
   *reassembled* 0x11 arrived pre-session.
3. If waves still exceed the slots: consider **deferring** — e.g. only start a new assembly
   when a slot is free, and drop unknown-index>0 fragments (already done); or dedup resend
   rounds earlier by parking on the *message id* after decrypt rather than pre-decrypt.

## Facts established (do not re-derive)

- `0x11` payload = `[4-byte BE nonce][ciphertext][16-byte tag]`, empty AD, 1024-msg replay
  window (upstream `NoiseProtocol.swift` at `669d5ea1`); implemented as
  `into_transport_bitchat` (`bitchat-noise`), host-tested against the cacophony vector.
- Stock app drops frames stamped >±120 s from its clock; app re-sends stored packets with
  **original** timestamps (hence the `Clock::observe` backward-jump guard).
- App initiates XX from noise paths; as initiator it establishes by *writing* msg3, which can be
  lost → the other side holds a stale session → `DecryptFailed`. We mirror the app's recovery:
  `drop_session` + re-open XX on NoSession/DecryptFailed.
- App fragments the **whole inner frame** (header included); fragment payload =
  `id(8) index(2 BE) total(2 BE) original_type(1) chunk…`; assembly key upstream includes the
  sender. Waves: all index-0s of a round, then the index-1s.
- Crossed XX initiation is safe: the app's initiator ID (`e0ab…`) sorts below ours (`fad8…`).
- Peripheral-role links never drop; central-role links always do (phone terminates).
- Build/test in the sandbox: `PATH=/opt/cargo/bin:$PATH`,
  `CARGO_TARGET_DIR=/tmp/... cargo +stable test -p … --target aarch64-unknown-linux-gnu`,
  `cargo +esp build --release --locked --target-dir /tmp/vibe-target-esp --bin p5`,
  clippy `-D warnings`, `cargo +stable fmt --all --check`. Flash on the host:
  `ELF_REL=/target/xtensa-esp32-none-elf/release/p5 ./flash-host.sh`; logs land in
  `logs/flash-p5-<UTC>.log` (newest = what to read).
