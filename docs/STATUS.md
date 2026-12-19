# STATUS — read this first

**Last updated:** 2026-12-19 (session: **both WiFi features tabled by owner decision —
internet chatting (#163) and OTA updates (#171); findings recorded, no code changed**).
The owner asked whether OTA is possible and whether full Nostr (option A of `research/12`)
is realistic; the session answered both from in-tree evidence and parked both features.
**Findings, now in the research docs:** (1) `docs/research/13-ota-firmware-updates.md`
(new, indexed in `docs/README.md`) — OTA **is feasible**: the `esp-bootloader-esp-idf`
0.7.0 we already pin ships `ota.rs`/`ota_updater.rs` plus a working slot-switch example in
`.research/esp-hal/examples/ota/update/`, and the release `.bin` (`espflash save-image`)
is already the format that example writes into slots; the hard parts are the partition
migration — the standard `otadata` offset 0xD000–0xEFFF **collides with our identity log
(0xD000) and group store (0xE000)** per `bringup-log.md` §6zf, so a custom offset or log
relocation is required and NVS survival is UNVERIFIED — plus WiFi DRAM (sidestepped for
OTA by a dedicated update mode with BLE off, so `coex` does not apply), TLS (skippable:
plain HTTP + Ed25519 verify-before-switch per #171's own security note), the rollback gap
(the espflash-written bootloader lacks `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE`), and the
credentials-UX owner call. A de-risked 4-step order is recorded there.
(2) `docs/research/12-wifi-and-internet.md` §7 (addendum) — option A (Nostr) **does not
close on this board**: ~7 KB heap free vs tens of KB needed (TLS alone ~23–30 KB per
session in ecosystem field reports, UNVERIFIED on our stack); realistic shapes are a
WiFi-first separate bin, duty-cycled roles, or different hardware (the original S3 target
has 512 KB SRAM). Both issues stay open and unclaimed; resuming either is a fresh owner
decision. Work landed on branch `docs/wifi-features-tabled` (local commit, not pushed;
CI unavailable this session — docs-only change, no gates to run).

**Last updated:** 2026-12-19 (session: **the bench moved to TRNG identities — the #23
dev-seed gate is no longer in the way**). The user reported secure chat failing with
both boards; root cause was not firmware currency (both run v0.3.0, latest release)
but the parked owner decision from 2026-12-16: both boards still held **dev-seed
identities** in NVS, and the v0.3.0 release build does not set `ALLOW_DEV_IDENTITY=1`,
so every XX was refused (`noise: dev-seed identity — refusing XX … #23`). The owner
chose the NVS erase: `uvx --from esptool esptool.py --port … erase_region 0x9000
0x6000` on both boards (esptool 5.7.0, was not installed in the sandbox — uvx pulls
it ephemeral; `espflash` has no region erase). Both boards rebooted into fresh TRNG
identities, persisted on first boot and confirmed loaded on the second
(`nvs: identity loaded from flash`, **no dev-seed warning**), nicknames `c1`/`c2` from
the build-time defaults. Proof: XX `established=yes sessions=1` with the phone on
**both** boards (`logs/trng-c1.log` line 168, `logs/trng-c2.log` line 173). Expected
fallout, all benign: the boards have **new peer IDs** (the phone sees them as new
contacts; old chat threads don't match), the phone's frames sent under the pre-erase
session key were dropped by the #100 stale-session guard (`predates the fresh
session`) until re-handshake, and stored group keys/favourites/peer names are gone
with the NVS. c1↔c2 did not establish during the 75 s window (each board held only
the phone session) — normal for the two-board dance, re-check next bench round.

**Last updated:** 2026-12-17 (session: **v0.3.0 cut and bench-verified**). The
release was cut by the automated flow after two `release-publish.sh` fixes: the
gate now reads a *dated* changelog heading (`## [X.Y.Z] - DATE` — prefix match;
the old exact-line awk match broke the moment dates were added), and the script
installs `espflash` itself (the ~1 GB esp toolchain it downloads does not include
it — the first attempt failed `espflash: command not found` after the image had
already built). Both boards were flashed with the released `bydchat-v0.3.0.bin`
(`write-bin 0x10000` — the saved image carries its own partition headers;
`espflash flash` refuses it with `Unknown file magic`) and verified: banner
`firmware=v0.3.0`, correct per-board identity, radio up. **#152 is fully done**:
repo renamed, binary renamed, changelog section cut by the automation, the stale
`/work/bitchat-cyd.elf` deleted. Note for future releases: the `release-publish`
gate now accepts **both** a `release:`-subjected HEAD commit and a merge commit
whose second parent is a `release:` commit — a UI merge of the release PR cuts the
release with no hand-pushed trigger commit (fixed in PR #172).

**Last updated:** 2026-12-17 (session: **#159 bench round attempted, on-glass check
still open**; the console tooling it forced into existence is now permanent:
`./bench-mon.py`, AGENTS.md §2). Both boards were reflashed with current `main`
(`394b47c`, `BITCHAT_UI=1 ALLOW_DEV_IDENTITY=1`, image 845,888 B = 20.49 %): c1 (USB1,
`ec:…`) and c2 (USB0, `c0:…` — ports swapped again, MAC check done). The #159 code
itself is merged (PR #161 + follow-up #162); what the round was for is the on-glass
name-row proof. Result: the c1↔c2 link came up and c1 accepted three console `pub`
messages (digest-only, per the public-emissions rule), but the link then churned
(dial retries, `links=0` stretches — the two-board-only dance, no phone) and no
received-message render is captured in the logs; **#159 stays open** until a session
with the phone (or a stable c1↔c2 link) shows a received multi-party message on the
glass. The bench's serial lessons are the session's real yield and they are written
down: a pyserial-style open resets the board (RTS is EN), bytes sent before
`console: ready` vanish silently (three console sends read as a dead board before this was root-caused), raw termios
+ immediate RTS-clear does not reset, and a deliberate reboot needs RTS held ≥0.3 s.
All of it is encoded in `./bench-mon.py` (monitor, `--send "SECONDS:CMD"`, `--reset`,
log tee to `logs/`).

**Last updated:** 2026-12-16 (session: rule fixes, v0.2.0 bench-verified, **the
firmware is `bydchat`** — #152, PR in flight). **Rules:** `AGENTS.md` §2 now says
**verify the USB ports, never assume no hardware** — both boards are attached to the
sandbox (`/dev/ttyUSB0`/`USB1` behind CH340s; `espflash` flashes and monitors from
here; a stdlib RTS-reset reader, `/tmp/mon.py`, replaces `espflash --monitor`, which
needs a TTY); §7a says **a claimed issue is marked in progress** (assignee + the
`in progress` label) the moment work starts. **Bench:** the tagged `v0.2.0` image was
flashed and verified on **both** boards (banner `firmware=v0.2.0`, radio up, c1↔c2
link, msglog restored; §6zz-6). Both still hold **dev-seed identities**, so a release
build refuses sessions/DMs by design (#23) — moving the bench to TRNG identities needs
an NVS erase (`esptool.py erase_region 0x9000 0x6000`): owner decision. **The rename**
(#152): the flashed product is `firmware/src/bin/bydchat.rs` → bin `bydchat`; the P0
skeleton bin is now `p0` (explicit `[[bin]]`, it used to be named after the package);
compose project/container/image names, `dev.sh`/`flash-host.sh` defaults and CI's bin
list follow; the `bitchat-*` protocol crates keep their names (they name the wire
format), and the dev-seed domain constants (`b"p5/cyd-…"`) are untouched — they are
baked into past bench replays. **The repo-name rename is the owner's step** (API 403
from the sandbox token); old URLs redirect after it, so doc links need no edit.

**Last updated:** 2026-12-16 (session: releases automated, Dependabot on, #83 closed,
v0.2.0 cut). **#83 closed** by PR #150: root `README.md` is the user front page, root
`USAGE.md` is the public flash/usage guide, `docs/README.md` is the developer handbook
(getting started / hardware and pins / bins / crates / testing / protocol), root
`LICENSE` = MIT OR Apache-2.0. **v0.2.0, the first tagged release, is cut** (PR #151,
tag on `e8e3119`, GitHub release with `.bin` + `.elf`, image 843,216 / 4,128,768 =
20.42 %; the banner prints `firmware=v…` now) — **not yet bench-verified on the tagged
build; flash it and confirm banner + radio before announcing.** **The release flow is
automated** (PR #153 + the #155 fix): every push to `main` opens/updates the
`release/next` PR (changelog from PR titles, beta semver bump), merging it tags and
publishes — full detail in `docs/releases.md`. **One owner step pending:** the first
live `release-pr` run built and pushed `release/next` correctly but could not create the
PR — GitHub blocks GITHUB_TOKEN PR creation until Settings → Actions → General →
"Allow GitHub Actions to create and approve pull requests" is on (the sandbox token
cannot flip it); the next merge to `main` (or a `release-pr` rerun) will then open the
0.3.0 PR, whose content is already proven on the pushed branch. **Dependabot** is live
(cargo + github-actions, weekly, minor+patch grouped) and already opened #154
(actions/checkout 4 → 7 — a major, needs the firmware job green). **#152** tracks the
product rename to **bydchat** (repo, `p5` → `bydchat` binary, banner, docs; the
`bitchat-*` protocol crates keep their names).

**Last updated:** 2026-12-17 (**#83 in progress**: the docs split, on branch
`docs/83-split-docs-license`). The repository now has two audiences, restructured after
owner feedback the same day: the root `README.md` is **the end user's front page** (what
this is, what it does today, hardware, flash-it, usage, interop honesty) and links the
public path (`USAGE.md`, `CHANGELOG.md`, `docs/releases.md`, `LICENSE`) plus a small
developer section; the **developer documentation is `docs/README.md`**, restructured into
numbered sections — getting started (read order, toolchain with the `cargo +esp` /
`RUSTUP_TOOLCHAIN=stable` / `CARGO_TARGET_DIR` traps, repo layout), hardware and pins
(board variants, the §4b pin-map summary, touch calibration), firmware binaries, the
seven-crate map, testing and CI, protocol and upstream, and the full file index. The dev
content the old README carried (fork analysis, pin tables, toolchain flow, test matrix,
layout) moved there, nothing was dropped. Root `LICENSE` added (dual MIT OR Apache-2.0
notice, copyright MadOrkestra to match `LICENSE-MIT`, no per-file SPDX headers — a
deliberate choice recorded in the notice). Host counts re-measured 2026-12-17 (proto 131,
mesh 53, noise 25, node 80, cyd-board 67, cyd-ui 35, cyd-sd 12); CI green at the #149
merge. **The release flow is now exercised end to end: `v0.2.0` is tagged** (first tagged
release; `CHANGELOG.md` carries the full 0.2.0 section, the release image is 843,216 /
4,128,768 bytes = 20.42 % of the app partition, built `BITCHAT_UI=1 --release --locked`,
all gates green locally), `p5`'s banner prints `firmware=v…` (the last open item in
`docs/releases.md`), and the GitHub release carries the flashable `.bin` + the ELF.
Residual: the release was **not flashed to the bench boards** — no board is attached to
the sandbox, so the per-board boot-log verification step of `docs/releases.md` §5 is the
owner's; flash the tagged image and confirm the banner + radio before announcing it
anywhere.

**Last updated:** 2026-12-16 (**#76 closed** by `feat/76-lazy-sessions`, PR #135, merged
`713e7d1`; the known-limitations sweep is `docs/KNOWN-LIMITATIONS.md`, PR #136). Sessions
are now lazy: the board no longer opens XX with every peer it meets (`INITIATE_XX = false`
— `sessions=0` held for a whole boot window on both boards), the first DM to a sessionless
peer parks in the outbox and fires `maybe_begin_xx` (retry-gapped, dev-seed-refusing,
clock-gated), and the session-just-up flush sends the parked text. `MAX_SESSIONS = 4`
stays by owner decision; `store()` now evicts the **stalest** session, not the first slot.
Bench round also caught and fixed a real bug (777ce4a): a *relayed* announce (c1's announce
riding the phone's link) overwrote the direct last-heard entry in `PEER_LINK`, so when the
phone hung up, `link_carrying` returned None for a peer still connected on its own link and
the first lazy DM parked forever — `PEER_LINK` now keeps two grades (direct, any) and tries
each candidate. Bench: `logs/monitor-76fix-c{1,2}.log` (**port-labelled, correct this
time**: ttyUSB0 = c2, ttyUSB1 = c1; the MAC check is the only truth — `espflash` reports
`c0:cd:d6:85:75:9c` on USB0 = c2's gen-4 identity). Full lazy chain verified live: park →
XX msg1 on the direct link → established → parked DM sent → delivered receipt retired it →
c1 displayed it once.

**Last updated:** 2026-12-16 (soak done: **#16 closed** by `fix/16-dial-arbitration-and-cadence`,
PR #133, merged `4276ad2`). The old regime — the phone killing board-dialled links every
15–30 s, continuously, sometimes leaving the board mute — is gone: the dial arbitration
(the lower-peer-id rule upstream uses for handshakes) now also decides who *BLE-dials*,
so the phone only ever connects to us as central (the role never once dropped in any
run), and sessioned links announce every 10 s (upstream's recent-traffic pace) while
sessionless peers keep the 30 s rate-budget floor. Soak (12 min, app in use): 2
phone-initiated drops per board around screen-off/BT events, each reconnected within
10 s into the next peripheral slot, links=2 continuous, ~80 announces on cadence, sync
requests decoded and answered throughout (#108's confirmation), DMs + receipts flowing,
zero mute. `dial_arb_skips` stayed 0 (the phone's linked-state advertisement carries no
service UUID — the gate is armed for the discoverable state). Upstream source facts the
fix rests on: the peripheral manager has no disconnect API; `cancelStaleConnection`
recycles only the app's own central links. Bench data: `logs/monitor-16-c*.log`
(port-labelled — the ports swapped, `-c1` holds the c2 board's output). See
`bringup-log.md` §6zz-2.

**Last updated:** 2026-12-15 (bench session #2: #126 merged — #120 closed; #113 and #109
verified on hardware and closed by `docs/113-109-bench-proofs`). #113: with the phone
direct on peripheral0 **and** c2 up, a DM queued and left on the phone's link, delivered
receipt retired the outbox copy (fix was `96a04bd`). #109: the issue's own regression test
ran green repeatedly — phone on slot 0 + c2 on slot 1, the phone's link drops, and
`adv: advertising for peripheral slot 0 (links=1 …)` fires while c2 is still served; the
phone reconnects into the offered slot (fix was `83b883b`). Logs: `logs/monitor-113a-c1.log`,
`bringup-log.md` §6zy/§6zz. New bench tool: `/tmp/monitor-in.py` (not in the repo) is a
stdin-forwarding serial monitor — one process holds the port, commands go to its stdin, and
no RTS toggle means driving the console no longer reboots the board. Next in the queue:
#74 (USERS row, the peer-name cache from #120 is its foundation),
#16 (phone kills links — today's logs again show it terminating the peripheral link every
few minutes on its own), #24 (group keys in plaintext flash), #76/#78/#83. #108's mesh fix
is MERGED (#129): requestSync is a known type (`Outcome::SyncRequest` /
`Ignored::SyncNotLinkLocal`, parsed and logged on every arrival); both boards run it and
the monitors are live — the on-glass confirmation (the phone's 0x21 variants logging as
"sync: request") lands the next time the phone's app is open.

**Last updated:** 2026-12-15 (bench session: #120's feature is done and its three bench
bugs are fixed and hardware-verified — `feat/120-offline-rooms`, PR #126). The feature:
offline favourites and DM recents stay in the room list (peer-name cache in the NVS store,
`Key::PeerName0..15`; rooms() appends offline favourites with an "offline" detail and the
log's newest DM partners with a "recent" one). The bugs, all found while verifying it:
a DM parked while the peer was offline rode out the re-handshake on a STALE session
(outbox now flushes at session-up and re-seals fresh), the outbox is at-least-once
(entries retire on the delivered receipt, re-sends reuse the id so the peer's dedupe
swallows them), a sent DM restored three times after a reboot (restore deduped by the
log's header seq instead of the line's own — receipt bumps re-append), the scrollback's
flash index was empty after every boot (`ix.1` never published), and conversations
ordered by arrival instead of send time (received DMs now stamp the frame's send time;
rings and history ranks order by (send time, seq)). Bench proof in
`logs/monitor-120g-*.log` + `logs/monitor-120h-c1-*.log`: c1 held offline, c2's DM parks,
c1 released → session-up flush → delivered → shown once → unread noted. A `seqs` console
command dumps the ring's seqs for the next ordering question. See `bringup-log.md` §6zx.

**Last updated:** 2026-12-17 (bench session: the scrollback hardening arc is done and
verified on hardware — PR #118, `fix/117-drag-oom`, twelve commits). The arc, in order:
#117 (drag OOM → window-only drawing), #119 (rank underflow guard), the scroll window
re-anchored to its BOTTOM, the scroll-chasing fix, #123 round 1 (the page badge
vanishing after the first drag step: the scroll cap's `usize::MAX` "no cap yet" sentinel
survived every `max()` update and `cap + 1` wrapped to zero pages in release) and #123
round 2 (the page count now measured from the FIRST page — the oldest messages that fill
one band — and the page numbering counts positions, `pages - scroll`, so no page is
skipped and the scroll stops exactly at the oldest message). Verified on c1: the badge
walks every page and the drag clamps at the oldest-at-top view. Both boards flashed with
`51b3947` + `BITCHAT_UI=1 ALLOW_DEV_IDENTITY=1` (`logs/flash-123-fix2-c*.log`,
`logs/monitor-123b-c*.log`); the page math is host-tested in
`crates/cyd-ui/tests/scroll_pages.rs`. See `bringup-log.md` §6zw.

**Last updated:** 2026-12-17 (host + bench session: #80 step 2 — message persistence — AND
#79 scrollback implemented, hardware-verified on c1, PRs #115/#116 open). `main` now carries
the outbox (#114/#80 step 1), the advertise-stall fix (#111/#109) and the last-heard link fix
(#112/#110). **In flight:** `feat/80-msglog` (PR #115) appends every shown line to a CRC'd
two-phase-commit ring in the flash's last 64 KiB (`0x3F0000`) and restores the newest twelve
lines + receipt states at boot; `feat/79-scrollback` (PR #116, stacked, contains #115 plus
the hardware fixes — **merge #116 first**) adds drag scrollback over the flash log with a
chevron+count hint. 53 host tests green; on hardware: c1 reset round-trip `6 indexed / 6
verified, restored 6 lines`, no guard trip after the heap 28→26 KiB stack refill, heap peak
17.3K/26.6K, mesh roles as configured (c1 relay with phone+c2, c2 dial-only to c1). On-glass
scroll-drag still needs the owner's hands. Open after merge: #108 (0x21 sync variants), #113
(residual: session dying between queue and send), #76, #16, #78, #83, #24; #109 stays open
until the phone both-slots regression round (today's session re-ran the shape: phone on slot
0 while c1↔c2 linked — held).

**Last updated:** 2026-12-16 (receipt arc done end to end on hardware; PRs #90–#104 merged into

`main`, boards flashed with it). The checkmark system is final: ONE checkmark beside the HH:MM
stamp, colour = state — dark grey sent, white delivered, green read; `screen_viewing()` decides
receipts/arrival per #88's owner rule. **The phone → board read receipt works** once the phone's
Settings → "Send Read Receipts" is on in Everyday Mode (Stealth Mode silently forces it off; the
delivered ACK is not gated — see `docs/bringup-log.md` §6zt and issue #106, closed as
phone-settings, and `docs/research/03` §8). #98 (failed send wipes compose) is the oldest open UI
bug; #74 (USERS row) is next after it.

# STATUS — read this first

**Last updated:** 2026-12-15 (host session: three UI fixes PR'd, boards flashed UI-off for
the night). **Both boards run `main` @ `5d7c43a` built without `BITCHAT_UI`** (glass dark
by design, `ALLOW_DEV_IDENTITY=1` bench gate open so sessions keep working) — c1+c2
flashed 02:12/02:13 UTC, boot verified past `node:` with the persisted identities
(`logs/flash-noui-c*.log`, `logs/monitor-noui-c1-*.log`). Two stale `espflash --monitor`
sessions from earlier bench runs held both serial ports and had to be stopped first —
worth a `fuser /dev/ttyUSB*` before flashing. Three UI fixes are **open PRs, not merged**:
#84 (dropdown restore uses the geometry recorded at draw time — the bench's "48 rows
restored" was a recomputed 2-row panel under a 9-row drawn one: the room list shrank
while the dropdown sat open, which the capacity-clamping theory in #73 alone does not
explain), #85 (read receipts require actual presence: touch-latch + settings flag +
`cyd_ui::arrival_decision`; a UI-off build therefore never claims "read"), #86 (header
count flush right, mark left of it, `peer_counts` in every view). #85/#86 reported CI
`UNSTABLE` but the sandbox token cannot read check rollups (403) — needs eyes on the
Actions tab. On-glass verification of all three waits for a daytime UI flash. #74
(USERS row) is next after #84 lands (its geometry pattern is the template); #79
(scrollback) still needs an owner decision on memory budget.

**Last updated:** 2026-12-14 22:00 (**#65 regression fixed and verified on hardware**).
**The phone↔board handshake is back.** Root cause of the #65 regression: the #35 HW-SHA
wrapper (`bitchat_proto::sha256::sha256_parts`, commit `e88da7b` 11:24 — after the last
verified phone handshake) discarded esp-hal `ShaDigest::update`'s returned remainder, so
every hash whose input crossed the engine's 64-byte chunk inside one `update()` lost its
tail. In the XX responder's message 2 that is exactly `mix_hash` of the encrypted static
key (`hash(h(32) || ct(48))`), so the transcript hash broke and our message 2's final tag
was wrong — a correct peer (the stock app) rejects it and retries message 1 forever.
**c1↔c2 kept working only because both boards compute the identical wrong transcript**
(two wrongs cancel); announce signatures kept verifying because Ed25519 uses
curve25519-dalek's SHA-512, not this wrapper. Proven by replaying all 22 captured
message-2 transmissions on the host (dev-seed identity ⇒ keys derivable): all 22 match a
host replay for bytes 0..80 and diverge at exactly byte 80. **Fix:** feed the remainder
back until the part is consumed; boot self-test now covers the failing shape (32+48-byte
parts) with a known-answer vector. **Verified on hardware 21:49–22:00:** phone→c1 XX
`established=yes` + `SESSION UP` with no app-side cache clearing (the #65 stale-key
hypothesis is disproven — the app re-learns keys from announces), c1→phone DM answered
with a delivered receipt, c1↔c2 XX re-established post-flash. #65 closed; new issues:
#66 (the `dev_seed_identity()` gate is dead code — found during this dig, unrelated to
the regression), #67 (unknown frame type 0x21 from the phone after session setup).

**Last updated:** 2026-12-14 (#20/#31/#36 session, host-verified). **Fuzz-lite landed**
(`bitchat-proto/tests/fuzz_lite.rs` + the earlier router-level `bitchat-node` suite): every
truncation, every single-byte flip and 256 seeded random mutations per seed across
`frame::decode`, `fragment`, `inner`, `private_message`, `tlv` readers, capabilities and
inflate — 2,390 cases, no panic, runs in CI as an ordinary test (#20). **Panel identified
functionally as ST7789** (#31): RDDID (0x04) with CS properly toggled returns garbage on
both boards (never `85 85 52`; MISO unreliable on these clones), so the boot log says so
honestly — `docs/bringup-log.md` §6zq. **Ed25519 basepoint table decision** (#36): the
`fast` feature's 30,720 B table stays — dropping it saves only 39,824 B of ELF (~1 % of
the 4 MB part) and host verify is just ~13 % slower without it; confirmed in `.rodata`,
not DRAM. All host suites (20 test binaries, 6 crates), fmt, host clippy, esp clippy
`-D warnings` and the `--locked` p5 build are green.

**Last updated:** 2026-12-14 (NVS identity persistence, #22 — hardware-verified). **The
identity is no longer compiled in**: Noise static key, Ed25519 seed and nickname live in two
sectors of the `nvs` partition (0xC000–0xDFFF) via `cyd_board::store`'s host-tested
append-only log over esp-storage 0.11; first boot generates them from the TRNG and persists
them (permanent #23 fix — dev seeds only with `ALLOW_DEV_IDENTITY=1` and an empty store, and
gated). Nickname edits persist on the status tick. **Proven on hardware 2026-12-14:** c1
flashed twice + rebooted → `nvs: identity loaded from flash at 0xc000` and the same peer ID
(`ed13dfd8ce30ca6c`) every boot; c2 → `cb521c9d98e1dd6c`; c1↔c2 announce + Noise XX
`established=yes sessions=1` both ways with the persisted identities; both paint
(`ui: panel init Cyd2Usb`, `BITCHAT_UI=1`). esp-storage note: without its `bytewise-read`
feature, `read_nor`/`write_nor` refuse unaligned offsets/lengths, so the adapter works word
by word (read-modify-write, `current & new`); the log's sector erases are already aligned.
Layout note: nvs sectors 0x9000–0xC000 hold vendor WiFi data — the
log treats 0xC000 as a dirty sector and appends/compacts on the 0xD000 side. **Proven on
hardware 2026-12-14 (#24):** the group store also lives on this log now (keys 4–7, 77-byte
records: id+key+epoch+name), the legacy raw sector at 0xE000 is migrated once and erased.
**Proven on hardware 2026-12-14 (#22):** favourites live on the log too (key 8, count+4×8-byte
peer ids, console `fav`/`unfav`/`favs`, room list marks them "favourite"). Message history
stays a capped RAM ring **by design** (`05` §2.1: no PSRAM; a flash record would compact the
12 KiB log sector every ~30 messages — flash wear), so no history record key.

**Last updated:** 2026-12-14 (group store + favourites on the NVS log, #24/#22, hardware-verified). **Creator-signed group invites/key
updates (inner `0x06`/`0x07`) are now verified before the key table is touched — issues #17/#18
closed** (session peer must be the named signer; stored-admin + pinned-key rules for held
groups; Ed25519 over the v1/v2(/v3) content; creator pin and no epoch regression; `0x25` senders
must be on the stored roster). Host-proven with forged-update/regression/non-member tests; esp
build, clippy `-D warnings`, fmt and all host suites green. Node grew to 14,696 B (budget now
15 KiB). See the group-invite paragraph below.

**Last updated:** 2026-12-14 (issue-clearing session). PRs: #40 (one-row repaint, double-echo,
relayed-announce link hang-up), #41 (audit fixes #4/#6/#7/#12), #42 (changelog/releases docs),
#43 (mesh/node relay+dedup #8/#9/#11/#14/#5), #44 (freshness/signed-leave/XX throttle
#25/#26/#19), #45 (group-store debounce #13), #46 (licenses #33, stripped ELF #39, fuzz-lite
#20), #48 (word-wrap #30), #49 (display SPI 40 MHz, repaint 168->106 ms #38),
#50 (panel RDDID boot log #31), #51 (stack buffers right-sized #37:
on_group payload copy gone, OUT_BUF 1088->680 pinned to the 673 B worst
case), #52 (all SHA-256 on the ESP32 hw accelerator #35, sha2 unlinked,
ELF -11 KB, boot KAT + c1<->c2 XX session verified). 39 audit issues filed
and labelled on GitHub. **Boards healthy on the final build.** **Boot halt,
duplicate-link hang-up and double-echo all fixed and hardware-verified.** The relayed-announce
bug: an announce *relayed* by the phone (c1's, arriving on the phone's link to c2) condemned
that link as a "duplicate" and hung it up mid-XX, so c2 never verified with the phone —
duplicate detection now requires the announce sender to be the link's own session peer
(`SESSION_PEERS`). UI: incoming message in the open chat repaints one row instead of the log
band (9dc2c17), and a touchscreen send echoes once, not twice (6b32e80 — `ui_send` no longer
pushes to `UI_LOG` itself, the `console_*` path already echoes). Audit agents filed the
repaint-path, ordering, security and open-items findings as GitHub issues (#1, #2, …). The
boot halt is fixed. The group-flash
persistence had put `group_store_load()` inside `node_init()` (12 KiB `Node` temporary in that
frame) on top of esp-storage 0.11's always-on-stack 4 KiB sector buffer — both boards died at
the stack guard right after `boot: esp-hal init ok`. The load now runs from `main` after
`node_init` returns, and the sector buffer is a word-aligned static read/written via
`read_nor`/`write_nor`, which take the direct path with no stack buffer (`bringup-log.md` §6ze).
Build, clippy `-D warnings`, fmt and all host suites verified in the sandbox 2026-12-14; the
next flash should boot both boards past the `node:` line. **Proven on hardware 2026-12-14
(night):** both boards boot past `node:`, bring the radio up, link to each other (`sessions=1`
each way) and table the phone's announce — the 4 KiB sector static was shrinking the main stack
30,688 → 34,464 bytes was the fix's second half (`GROUP_STORE_USED` = 324 B, only the erase
covers the sector). With `BITCHAT_UI=1` both paint (`ui: panel init Cyd2Usb`, `ui: repaint
168 ms`); without that flag the boot log is healthy but the glass stays dark — build flag, not a
fault. **Displays, board-to-board link and DMs all work on the bench.** The white screens were a build-flag mistake, now structural: the panel init is
in the per-MAC `BOARDS` table (`Panel::Cyd2Usb` for green and black, `Ili9341` for yellow), so
one binary cannot be built with the wrong panel any more — measured on the glass with
`ui_demo`, both CYD2USB boards paint with the `Cyd2Usb` start-up and stay white under the
generic ILI9341 sequence (`bringup-log.md` §6ze).

**c1 ↔ c2 now link directly and exchange encrypted DMs.** Verified on hardware 2026-12-14:
`dmto` on c1 sealed an 84-byte `0x11`, c2 decrypted it (`pm: … text="hello-from-c1"`), answered
with the delivered receipt, and its screen repainted immediately (`ui: repaint` right after the
`pm:` line — the new-message repaint is driven by a `UI_GEN` counter the BLE tasks bump, so the
open chat updates without a tap). Three transport bugs were behind the old "NoSession" DMs:
the XX tie-break starved the board whose peer id sorts highest (it never dialled, so it never
had a session); the phone's rotating BLE address defeated the address-keyed link table, so a
second link to the same peer took both controller slots; and a dial that never completes wedged
the central role forever. All three are fixed in `p5` (identity dedupe by peer id, a discovery
table `SEEN` because the scan reports each address only once, a 10 s dial timeout, advertising
withdrawn while an initiator is armed — the ESP32 controller asserts in `llc.c` otherwise).
Retransmitted DMs are shown once (`SEEN_DM` ring of (sender, message id)); the delivered receipt
still goes out on every copy.

**Group invites are now verified, not just decoded (2026-12-14, issues #17/#18 closed).** The
inner `0x06`/`0x07` group state is fully parsed (`group::decode_state`: roster blob, creator and
signer fingerprints, admin list, legacy + v3 signatures) and checked the way upstream's
`ChatGroupCoordinator.applyGroupState` checks it (`group::verify_state`): the Noise session peer's
fingerprint must equal the state's `signerFingerprint`; for a held group the signer must be a
stored admin and match the pinned stored signing key; the creator/admin Ed25519 signature must
verify over the v1/v2 content (v3 when member routing is present); the creator pin (fingerprint
AND key) must not change and the epoch must not regress (equal-epoch tie-break on the smaller
key). Only then does the key/roster land in the table. Opened `0x25` messages are additionally
checked against the stored roster: a message whose inner `senderSigningKey` is not a member is
dropped (`Ignored::NotGroupMember`) even though its AEAD tag and inner signature are valid. A
forged key update over a valid session is refused and the stored key is untouched (host-proven:
forged update, forged signer attribution, tampered signature, epoch regression, non-member
sender — `crates/bitchat-node/tests/loopback.rs`). Limits: roster storage is capped at
`MAX_MEMBERS_PER_GROUP` = 6 per group (Node budget; a bigger group is accepted but only the first
6 members pass the `0x25` check), wire admin lists at 8, and a key-only `gjoin` group has no
roster, so it accepts no invite and skips the `0x25` membership check. Upstream's removal branch
(a signed roster that drops us) is not implemented. The name still lands in the firmware-side
label table, so the dropdown shows `#yolo` instead of `=7A7A`.

Group invites are confirmed on hardware now: the phone's re-invite arrived as
`group: invite … epoch=10 name="yolo"`, and a post in #yolo arrived as three fragments, was
reassembled, decrypted and shown (`group: from=… nick="anon3095" text="ey"` + repaint). One bug
was found in the label path: `remember_group_name` filled a free row's name but not its id, so the
lookup never matched and the dropdown kept the id-derived `#341C`; fixed and re-flashed.

Two smaller fixes the same night: a console send (`dm`/`dmto`/`pub`/`gdm`) now echoes into the
sender's own log (`console_echo` — before, only the on-screen SEND did, so a `dmto` was invisible
on the sending board); and a new message in a conversation that is *not* on screen repaints only
the header band (plus the dropdown if open) instead of the whole frame — a full repaint for an
unread dot was a visible flash (`UI_FULL` vs `UI_GEN`, log line `ui: mark-only repaint`).

Open: the phone's own link to a board still drops within ~30 s when both boards are in the room
(the app reports the board "reachable on mesh" but unverified until an XX with it completes);
long messages elide instead of wrapping. **Unread counts are numbers now (2026-12-14, #29):**
the dropdown shows the per-conversation count where the asterisk was; the header keeps its dot.
The room list sorts newest-activity-first (#PUBLIC pinned on top), and the header, compose strip
and keyboard keys carry the dropdown's 1 px ACCENT frame.

**The per-`inflated`-frame heap growth is root-caused (2026-12-14, #15):** not a leak in our
code. `bitchat-node`/`bitchat-mesh`/`bitchat-proto` are `#![no_std]` and allocator-free, so
`Node::inflate_frame` physically cannot allocate; the p5 rx → relay → send path uses only task
stack arrays and single static slots (`RELAY`, `STASH`, `OUTBOUND`), and trouble-host 0.8 takes
its packets from a static pool. The log data agrees: `heap_used` steps up 32–380 B per burst and
*decreases* again sometimes (`logs/fix-c1-20261214T024107Z.log`: 17,440 → 17,060 at t=140 s), i.e.
high-water creep of transient allocations, not monotonic growth — +224 B over 133 rx frames on
c1, +96 B on c2, flat 14,784 B in the idle `hw-*` runs. The transient allocator is the classic
ESP32 BT binary blob inside esp-radio 1.0.0-rc.0, which mallocs HCI buffers from the same DRAM
heap; it is outside this repo. Peak observed 17,440 of 32,768 B — ~15 KiB headroom — so the
practical risk is low; watch `heap_used` in the status line and revisit if esp-radio ships a
fixed RC. Host guard: `repeated_compressed_frames_are_inflated_but_delivered_once` pins that
the inflate path retains nothing per frame.

**Last updated:** 2026-12-14 (late session). **The P7 UI is rebuilt and in the live client.**
`crates/cyd-ui` now owns the whole screen — layout table, hit-testing, drawing — on
proportional U8g2 fonts (Boutique Bitmap 9×9, chosen on the glass from an eight-font sheet),
and `p5` draws nothing itself any more. The locked design: header = current room/chat/group
name plus a chevron that drops a conversation list; messages as bubbles with 4 px padding on
all four sides; an empty input line with a blinking caret that raises the keyboard only when
tapped; SPACE/SEND on the bottom row. Full repaint 108–140 ms, keypress one key + the input
line, caret 58–72 µs. Two bugs died on the way: `fill_contiguous` wrote pixels without
opening a window (that is what "still scrambled" was), and the old bottom row was *computed*
instead of tabulated. See `bringup-log.md` §6zd. Both bench boards run this build.
The design system is written down in [`design-ui.md`](design-ui.md). Follow-ups landed the same
day: the dropdown now repaints only itself (open) or the log rows it covered (close) instead of
the frame; groups are *discovered* from the cleartext ID in a `0x25` envelope, so a room we hold
no key for is listed as `no key` rather than hidden (`Node::seen_group_ids`); and bench-only
behaviour such as the automatic `ack:` reply moved behind `BITCHAT_DEV=1`.
**Identity is derived from the board's MAC** (`bringup-log.md` §6zc2): one binary now gives
green `c1`/generation 3 and black `c2`/generation 4, each with its own peer ID, key pair and
touch calibration; both boards had been flashed with the same compiled-in identity, which is
why each listed the other as `cyd2` and the app showed one contact. The boot log prints
`board: mac=… nickname=… generation=…` so the mistake is visible before the radio starts.
`design-ui.md` also answers "how do I know a message arrived": the header's right-hand slot
carries an **unread dot** (it held a chevron before; a dot is the only thing the user cannot
infer), and the dropdown marks the individual conversation with `*`. Opening a conversation
clears its mark. Only a mark, no counts — a number in a 22 px row costs the name its width.
Open in P7: no word-wrap (long messages elide), a new message repaints the screen instead of
shifting the log by one row, and a discovered group stays unreadable until the inner `0x06`
invite is decoded.

**Last updated:** 2026-12-14 (late session). **Display solved for all three boards**: the
green (`ec:64:c9:90:f9:28`) and black (`c0:cd:d6:85:75:9c`) boards are the **CYD2USB**
flavour — same pins as the yellow board but an **ST7789** panel that needs the CYD2USB
start-up (`BITCHAT_PANEL=cyd2usb`) or it stays white. Their touch is the XPT2046 and works;
each board carries its own calibration (`BITCHAT_CAL=x_min,x_max,y_min,y_max`, measured by
`p2`). All three now run the P7 UI with touch. See `bringup-log.md` §1c/§1e/§2. P0–P7 are implemented and hardware-tested:
`p5` links to the phone and to a second board at once (two peripheral slots), Noise XX
completes, DMs/receipts/queued-offline all work board-to-board, public flooding and
`#channels` work, group chats (frame `0x25`, ChaCha20-Poly1305) work board-to-board, and
the P7 touch UI runs on the primary board. Touch edge dead zone fixed 2026-12-14
(`Calibration::extend_to_edges` — the panel never had a dead zone, the mapper's raw clamp
manufactured one) and **confirmed fixed by the owner on hardware**. Board variants are
documented in `bringup-log.md` §1c: only the primary `6c:c8:40:5c:54:fc` has a working
display+touch; both secondary boards are white-screen radio-only nodes. Remaining open
work is P8: NVS persistence, sending invite/key-update frames (verification is done, #17/#18),
settings screen (landed in f525cea), fuzzing, and the
phone's ~25–30 s central-link drops (**RESOLVED 2026-12-16, #16 closed: dial arbitration +
10 s sessioned announce cadence — see the top of this file**). The 2026-12-13 text below is kept
for provenance. P0/P0.5/P1/P2/P3/P4 pass on hardware; `p5` is a real
bitchat peer over BLE: it links to the phone, syncs the clock, announces, answers
`requestSync`, receives public messages, and **Noise XX completes with the stock app**
(`established=yes`). The one missing piece — a private message decrypted on the board (`pm:`
line) — has now been **root-caused from source, not from the board**: a stock app does not use
plain Noise transport framing for `0x11` packets. Its post-handshake ciphers run with
`useExtractedNonce: true` (`NoiseSession.completeHandshake` → `getTransportCiphers(useExtractedNonce:
true)`, upstream `bitchat/Noise/NoiseSession.swift:127` / `NoiseProtocol.swift:476,749` at pinned
commit `669d5ea1`, also in released tag `v2.2.1`), so every `noiseEncrypted` payload is
`[4-byte big-endian nonce][ciphertext][16-byte tag]` (20 bytes overhead) with empty AD, and the
receiver reads the nonce from the payload behind a 1,024-message replay window. Our
`bitchat-noise` transport implemented only the spec framing (implicit nonce), which the official
cacophony/snow vectors prove — so no `0x11` payload from the app could ever decrypt here, and ours
could never decrypt on the app. **Fixed**: `HandshakeState::into_transport_bitchat()`
(`crates/bitchat-noise/src/transport.rs`), used by `bitchat-node`'s sessions; host-pinned against
the cacophony transcript (`bitchat_transport_is_the_vector_ciphertext_with_a_nonce_prefix`:
bitchat message = `BE32(nonce) ++` the vector's spec ciphertext, byte for byte) plus replay-window
and out-of-order tests; all 223 host tests, `fmt`, clippy `-D warnings` and
`cargo +esp build --release --locked` pass (2026-12-13). CI was red on 2026-12-13 (runs
49171136317, 49173359623: `clippy (node)` failed on `too_many_arguments (8/7)` in the
`group.rs` test helper `seal_one`); fixed by passing a `SealInput` instead of eight loose
arguments, and every CI gate is green locally again (2026-12-13).
**Next action:** reflash `p5` (`ELF_REL=/target/xtensa-esp32-none-elf/release/p5
./flash-host.sh`, app open, capture > 90 s) and send a private message from the app — including the
pending-message case: leave a message queued while the board is off, then boot it. The full loop
works on the board (§6y run: `pm: text="hey"` → `ack: hey` → the app's delivered receipt back).
Stale-session recovery added since: after a phone-side link drop the app re-handshakes into a new
session whose message 3 can be lost to us; we now drop our stale session on `DecryptFailed` and
re-open XX (throttled), so backlogged DMs decrypt and get answered once the sessions converge.
All suites, `cargo +esp build`, clippy `-D warnings`, fmt green (2026-12-13).
**Update, late 2026-12-13 (§6zc):** the mesh is no longer one-link-per-role — `p5` serves two
peripheral slots, c1↔c2 DMs work with the phone connected, every text DM is answered with a
delivered receipt (inner `0x03`, body = the sender's message id) so pending messages stop
misaligning in the app, queued frames leave on the next 200 ms tick, and the `0x21`/`0x04`/`0x23`
payload codecs are implemented in `bitchat-proto` (30 new host tests; 235 host tests total, golden
vectors untouched). **Next action:** with the app in the foreground, send a DM from a board to the
phone (`dmto e0abb195b8fc219b …` on a board that has a session with it) and confirm the message
and its receipt in the app; then the P6 items — channel selection and group chats (`05` §3 P6 row,
§4 item 6 below).

This file is the handoff. `AGENTS.md` holds the standing rules; this file holds the
*state*: what exists, what has been proven, what has not, and what to do next.
Update it at the end of every session; keep it short.

---

## 1. Project in one paragraph

A from-scratch **Rust** port of **bitchat** (serverless BLE mesh messenger) to the
**board already on the desk**: `espflash board-info` says **classic ESP32, revision
v3.1, 4 MB flash, no PSRAM**, behind a CH340 bridge — a Sunton `ESP32-2432S028`-style CYD
with a 2.8" 240×320 panel and an XPT2046 resistive touchscreen, **not** the ESP32-S3 the
original research assumed. The dev setup is **one board (MAC `6c:c8:40:5c:54:fc`, the
touch unit) plus a phone running the official bitchat app** — that phone is the only
peer, and the only reference implementation we can talk to. Plan of record:
`docs/research/05-port-architecture-and-roadmap.md`, with the classic-ESP32 deltas in
`docs/research/08-classic-esp32-retarget.md`.

## 2. What exists

| Path | State |
|---|---|
| `README.md` | project overview, quickstart, honest interop caveats |
| `AGENTS.md` | standing rules for agents (layers, codec, sources, secrets, commits) |
| `docs/` | `README.md` index, `STATUS.md` (this file), `bringup-log.md` (§1 identity, §2 display, §3 touch, §4a candidates, §4b **confirmed pin map**, §6 sequence log), `research/01`–`08` |
| `crates/cyd-board` | board support: confirmed pin map, `geom` (host-tested), `font` (5×7, const-fn compiled), `display` (chunked, no framebuffer — 153.6 KB does not fit), `touch` (host-tested rail filter, median, calibration), `xpt2046` (hardware feature) |
| `crates/bitchat-noise` | `#![no_std]`, `forbid(unsafe_code)`, no allocator: Noise `XX_25519_ChaChaPoly_SHA256` per spec §5.2/§5.3 — symmetric state, handshake with prologue and transactional rollback, typed errors only. Two transport framings: `into_transport()` is the bare spec (implicit nonce; what the official vectors prove) and `into_transport_bitchat()` is what a stock app speaks — `[4-byte BE nonce][ciphertext][16-byte tag]`, empty AD, 1,024-message sliding replay window on receive (`useExtractedNonce: true`; see `docs/research/03` §7 point 8). 25 host tests, including upstream's own `NoiseTestVectors.json` cases (cacophony and snow transcripts) reproduced byte for byte, handshake lengths 32/96/64, and a cross-check that a bitchat-mode message is `BE32(nonce) ++` the vector's spec ciphertext. Ephemeral keys are injected, not generated: the TRNG is the caller's job |
| `crates/bitchat-mesh` | the layer above the codec, `no_std` and allocator-free: `dedup` (upstream's key, 64 entries, 300 s), `reassembly` (4 concurrent, 30 s, 1 KB ceiling — twice the largest frame a 512-byte GATT value can carry), `peer` (announce → table, sender must equal `SHA-256(noise key)[0..8]`), `node` (dedup → signature check → announce/message/fragment/unknown → relay-or-drop, TTL decremented in place, counters). **Signature enforcement lives here**: an announce is verified against the key it carries, other types against the author's key from the table, and a forgery is dropped and *not* relayed. 45 host tests; the golden fragment split reassembles byte-identically, a rebuilt frame is refused if it is itself a fragment (one level of reassembly, §4 decision 5), and a fragment index/total beyond the buffer is a typed error |
| `crates/bitchat-node` | the glue, `no_std` and allocator-free: `identity` (X25519 static + Ed25519 seed + nickname → the two public keys and the peer ID), `session` (one established Noise session: `seal`/`open`, peer ID from the authenticated static key), `node` (frame router: announce → mesh, `0x10` → one XX step, `0x11` → decrypt → inner type, everything else → mesh; 2 handshake slots, 4 sessions; a frame the mesh rebuilt from fragments goes back through the router, so it is verified, tabled, decrypted and delivered like a whole one). 11 unit + 9 `tests/loopback.rs` host tests, including **two nodes completing XX and exchanging private messages on the host** and a fragmented announce, private message and relay each landing exactly once |
| `crates/bitchat-proto` | `no_std` wire format: `frame`, `padding`, `tlv` (announce), `peer_id` (SHA-256), `fragment`, `inner`, `private_message`, `file`, `peer_state`, `signing` (the preimage), `ed25519` (sign and verify, two dependencies: `sha2`, `ed25519-dalek`), `selftest`. 80 host tests including the upstream conformance gate; see its README |
| `firmware/src/main.rs` | P0 skeleton: boot banner + 500 ms tick, GPIO4 heartbeat |
| `firmware/src/bin/probe.rs` | P0.5 probe (one-shot scripted steps 0–8) — found the pin map |
| `firmware/src/bin/p1.rs` | P1 acceptance: fills, six colour bars, border, text, counter |
| `firmware/src/bin/p2.rs` | P2 acceptance: four-corner calibration, error report, live dots |
| `firmware/src/bin/p3.rs` | P3 BLE spike: advertise + scan + accept one link, log the link, the MTU and the head of the first packets a real app writes. **Measured once on the board** (`bringup-log.md` §6b): one peripheral link from the phone app, MTU 251 |
| `firmware/src/bin/p4.rs` | P4 self-test: replays `bitchat-proto`'s `selftest` cases on target, `P4 PASS/FAIL` per case over UART0 |
| `firmware/src/bin/bydchat.rs` | P5 node: `p3`'s BLE stack wired to `bitchat-node`. 512-byte characteristic, signed announce on link-up, one bitchat frame per write/notification, `bitchat_proto::fragment::write_frame` for frames bigger than one ATT write (complete `0x20` frames with the recipient preserved — §6s), node `Event`s on the log, `p3`'s 10 s status line plus the node's counters. **flashed thirteen times** (2026-12-13, §6c–§6s). Sessions use the bitchat extracted-nonce transport (`into_transport_bitchat`); handshake frames go out bare. Image ~600 KB, and DRAM is the constraint (heap 36 KiB, 46,624-byte main stack) |
| `dev.sh` | `agent / shell / build / flash / board / monitor / test / secrets / forget-creds` |
| `flash-host.sh` | builds in the container, copies the ELF out, flashes on the host (`ELF_REL=` picks the binary) |
| `docker/` | `Dockerfile`, `entrypoint.sh` (PATH ordering, `cargo +esp` assert, writable `CARGO_TARGET_DIR`), credential helper, udev rules |
| workspace | `Cargo.toml` members `firmware` and the four `crates/*`; `.cargo/config.toml` pins `xtensa-esp32-none-elf` for firmware, `.github/workflows/ci.yml` runs the host suite on stable; `Cargo.lock` committed and built `--locked` |

## 3. Proven vs assumed

**Verified on hardware (the board, 2026-12-12):**
- **P0**: flashed through the bridge, tick visible in `espflash monitor` at 115200. The
  build → flash → monitor loop works end to end.
- **P4 on target (2026-12-13)**: `P4 summary: 11/11 passed` on the board, including the
  Ed25519 case — curve arithmetic, the signing preimage and a full frame
  sign→encode→decode→verify, on 32-bit little-endian Xtensa (`logs/flash-p4-*.log`).
- **P0.5**: display and touch pin map measured. LCD SCLK 14 / MOSI 13 / CS 15 / DC 2,
  backlight 21 (inferred from a two-candidate sweep: 21 lit the panel, 27 did not), LED 4.
  Touch is **XPT2046 over SPI3**: SCLK 25 / MOSI 32 / MISO 39 / CS 33 / PENIRQ 36, no
  reset lines. No I²C device on 16/17 or 22/23, so it is resistive, not capacitive.
- **P1**: six colour bars in the right order, font readable → RGB order and MADCTL 0x48
  correct; `Config::inverted = false` (INVOFF) is the right default; the panel honours
  INVON when asked. Panel *model* still unidentified (no ID register read) and not needed.
- **P2 done.** Two calibration runs on the board (2026-12-12) agree within ~90 raw counts;
  the transform is in `bringup-log.md` §3 (x 549…3519 counting *down* to the right,
  y 495…3390, no swap). The final run's button phase hit **12/12 buttons on a 3×4 grid of
  64 px targets**, worst offset from centre 13 px — a fingertip comfortably hits the size
  of target the chat UI will use. Two earlier "failures" were demo bugs, both fixed and
  now covered by host tests: inset crosshairs treated as panel edges (systematic 24 px
  inward error) and taps accepted for a target that had just replaced another (aiming lag;
  the demo now arms after 400 ms and rejects a pass whose taps do not map back).
- **P3 measured (2026-12-13).** On the board, `p3` brought up `esp-hal` 1.3.0 → `esp-radio` 1.0.0-rc.0 → `trouble-host` 0.8, advertised
  the real bitchat service UUID (21 of 31 adv bytes), scanned at 100 % duty at the same
  time, accepted a stock bitchat app as a peripheral link, negotiated **ATT MTU 251**, and
  received **13 writes / 1645 bytes** of real packets (168-byte announces, then 104–108-byte
  frames) while using 14,752 of 73,728 bytes of heap.
- **P5 over the air, seven flashes (2026-12-13, `bringup-log.md` §6c–§6j).** The board is a
  bitchat peer the stock app talks to: it scans, links as **central**, finds the app's
  characteristic (`0x0043`, `props=0x9e`), subscribes, writes a signed announce into it, and
  **Noise XX completes** (`noise: handshake … established=yes sessions=1`) — the session
  needed the hand-written DEFLATE decoder (`inflated=1`), because the app compresses its
  handshake fragments. The app's announces, `requestSync` and public messages are accepted,
  and the app writes back our announces. Costs measured on the board: node 9,680 bytes of
  static RAM, 14,752 of 49,152 bytes of heap in use, image 596,528 bytes (14.45 %).
  Not yet seen: a `pm:` line — the private message is the one path still unproven.
- **Two boards, and the app lists both (2026-12-13, `bringup-log.md` §6za).** A second CYD
  (`00:70:07:81:4b:ec`) runs the same `p5` with its own identity generation, so the bench now
  has **c1** and **c2** as two distinct peers (`BITCHAT_IDENTITY_GEN` / `BITCHAT_NICKNAME`, both
  build-time). Fixing that exposed the real reason the app said "nobody around": the announce was
  built at link-up, before any frame arrived, so its stamp was our uptime (~1970) and the app
  dropped it; the 30 s refresh that would have corrected it usually never ran, because the phone
  ends central-role links at 25–30 s. `p5` now re-announces on the tick that follows the clock
  being adopted — both boards appear in the app after that. **Proven since (2026-12-13, §6zc): a
  c1↔c2 link *with the phone in the room*** — `p5` serves two peripheral slots at once, c2 held
  `peripheral0` (c1) and `peripheral1` (phone) simultaneously with `sessions=2`, and a console DM
  from c1 reached c2 over the direct link and was answered. Delivered receipts (inner `0x03`) are
  now sent for every text DM, so a stock app no longer shows our answers as unrelated pending
  messages.
- **Touch quality is not the risk it looks like.** 15.3 counts/px horizontally and
  11.1 vertically means the controller resolves ~1/15 of a pixel, so the fingertip is the
  only error source; 64 px buttons are comfortable. Freehand drawing was dropped from the
  acceptance demo on purpose: it measured penmanship, not tap accuracy. `p2` now ends with
  a 3×4 grid of 64 px buttons and reports hits.
- The display backlight goes on and off correctly (owner-confirmed).

**Verified in the sandbox (no board):**
- `cargo +esp build --release --locked` builds every bin, and `cargo +esp clippy --release
  --locked -- -D warnings` is clean for the whole workspace. `cargo
  +stable test` is green for all five host crates: `cyd-board` 38, `bitchat-proto` 80
  (`--features selftest` adds the on-target case, 81), `bitchat-mesh` 45, `bitchat-noise`
  25, `bitchat-node` 30 (11 unit + 19 loopback).
- The **upstream conformance gate passes**: every section of
  `crates/bitchat-proto/tests/data/wire-format-test-vectors.json` that this port claims to
  implement decodes, agrees with its stated fields, and re-encodes byte-identically.
- `sha2` builds `no_std` for `xtensa-esp32-none-elf`; it is the crate's only runtime
  dependency (peer IDs *are* a SHA-256 prefix).
- `espflash save-image --chip esp32 --flash-size 4mb` accepts the ELF (85 KB app at P0).
- **`compose.macos.yaml`'s `!reset` tags parse**: owner-reported on macOS 2026-12-14 with
  Docker Compose **v5.8.1** (`docker compose version`; ≥ 2.24 required — #32 closed).

**Assumed, not verified (do not build on these silently):**
- ~~`p4` has never run on target~~ — it has, 11/11 on 2026-12-13.
- **Two simultaneous links are unproven and untestable here.** One link plus a 100 %-duty
  scan works; nothing shows the controller holding a central *and* a peripheral link at
  once, and with one board and one phone there is no way to find out. Do not depend on it.
- `esp-radio`'s BLE for `esp32` works: it is what `p3` runs on, and it has been flashed and
  run. What it has *not* been asked to do is hold two links at once (decision 0a).
- The panel controller is still unknown; nothing needs it, but a future panel-specific init
  sequence would.

## 4. Open decisions

0. **Target chip — resolved.** Classic ESP32 only: the board, `esp32` v3.1, 4 MB flash, no
   PSRAM, BLE 4.2, CH340 bridge. No S3 support, no chip-selection feature, no second CI
   target. The PSRAM/8 MB assumptions in `05` §2.1 are
   void; `08` §3 replaces them with a stripe budget.
0a. **BLE on the classic ESP32 controller — answered for what this hardware can test.**
   The first `p3` run (2026-12-13, `bringup-log.md` §6b) proved the stack boots, advertises
   *and* scans at once, accepts the real bitchat app as a **peripheral**, and settles at an
   **ATT MTU of 251**. The run's negative signal was a spike bug, not a controller limit:
   BLE allows one ACL per peer and the scan side was dialling the phone it was already
   connected to (`Connection Already Exists`); `p3` now remembers its linked peers.
   **Two simultaneous links are now proven on hardware (2026-12-13, §6zc):** the controller
   allows 2 ACLs and `p5` serves two peripheral slots concurrently — c2 held a link to c1 *and*
   a link to the phone at the same time, both with Noise sessions (`links=2 … sessions=2`,
   `disconnects=0` for minutes). **Relay is now verified on air (2026-12-15, §6zs):** with c2
   forced mesh-only (`BITCHAT_DIAL_ONLY`), a phone↔c2 DM relayed phone → c1 → c2 and the
   delivered receipt returned the same way; the Noise *handshake itself* also established over
   the relay — nothing in the design requires two links any more.
1. **Noise implementation — resolved.** Hand-rolled `no_std` XX in `crates/bitchat-noise`
   (RustCrypto primitives, no allocator, ephemerals injected by the caller). The tie-breaker
   was conformance, not taste: it reproduces upstream's `NoiseTestVectors.json` byte for
   byte, so "battle-tested" is a test result rather than a dependency. `snow` stays the
   reference implementation to diff against when a vector disagrees.
2. **Persistence — identity and nickname done 2026-12-14 (#22, hardware verification pending).**
   The log format is host-tested (`crates/cyd-board/src/store.rs`: append-only records over a
   `Flash` trait, two 4 KiB sectors, CRC-32/ISO-HDLC, commit byte programmed last, 17 tests),
   and is now wired to the board: `p5` keeps the identity log in sectors 0xC000–0xDFFF of the
   unused `nvs` partition through a bounds-checked `store::Region` window over esp-storage
   0.11 (`firmware/src/bin/bydchat.rs` `identity_init`). First boot with an empty store generates
   both secrets from the TRNG and persists them — the permanent fix for #23; the compiled-in
   dev seeds are used only when the store is empty AND `ALLOW_DEV_IDENTITY=1`, and such a
   boot is gated (`dev_seed_identity`) and warned about. A persisted identity survives reboot
   *and* reflash. The nickname (settings screen) is persisted the same way, debounced on the
   status tick. **Keys at rest are plaintext (open, #24):** the remaining half of #24 is ESP32
   flash encryption (eFuse `FLASH_CRYPT_CNT`/`FLASH_CRYPT_CONFIG`) — the only mechanism that
   fits (NVS encryption doesn't apply to our raw esp-storage sectors; per-boot keys break
   persistence). Deliberately NOT burned on the dev boards yet: they run dev-seed identities
   (public by construction, gated by #23), so encrypting them protects nothing, and the eFuse
   burn is irreversible — espflash 4.7.0 also can't flash encrypted images, so this needs
   espefuse/esp-idf tooling plus an encryption-enabled bootloader build. Sequenced for
   deployment day after #16/#28 and moving off dev seeds; plan written up on #24 (2026-12-14).
   **Proven on hardware 2026-12-14 (#24):** `gnew`/`gjoin`/invites persist on the
   status tick to the NVS log and reload on boot (incl. across reflash); the legacy 0xE000
   sector is migrated once, then erased. Group names from invites display as `#name` in the
   room list and survive reboot. **Favourites persist the same way (key 8, #22 remainder,
   hardware-verified 2026-12-14).** Message history remains a RAM ring by design (see the
   layout note above).
3. **License files:** MIT OR Apache-2.0; still not added, and the repo now has code, so
   this is overdue before the repo is ever made public.
4. **Compressed payloads — answered (2026-12-13), by the wire rather than by preference.**
   The question was whether to inflate at all; the fourth `p5` run (`bringup-log.md` §6f)
   showed a stock app sending its **noiseHandshake fragments** with the `isCompressed` flag —
   one compressed, one not — so refusing compressed frames would have meant never completing
   XX with that peer. `crates/bitchat-proto/src/inflate.rs` is a hand-written RFC 1951 decoder
   (no `no_std` dependency, no allocator, the caller's output buffer *is* the back-reference
   dictionary, which is what avoids miniz's 32 KiB LZ table), pinned by real `zlib` vectors
   including the 218-byte padding-heavy payload that shape produced, plus truncation and
   single-byte-corruption sweeps. `Node::inflate_frame` expands a compressed frame in place and
   clears the flag before anything else sees it, so fragments, announces and messages all take
   the uncompressed path — `docs/research/03` §3.3 bit `0x04`, §3.1 for the original-length
   prefix (2 bytes v1, 4 v2, skipped rather than trusted).
5. **A reassembled fragment set — answered (2026-12-13).** A `0x20` set is rebuilt inside
   `bitchat_node::Node::on_frame`, copied into the caller's receive buffer, and re-entered
   through the same router a whole frame takes, so a fragmented announce, message or
   handshake is verified, tabled, decrypted, delivered and relayed by the code an
   unfragmented one uses. What constrains code:
   * **TTL is one hop, not one per fragment.** The rebuilt frame keeps the TTL the sender
     put *inside* it (the fragment envelopes carry their own, and they governed the
     fragments, which are gone); a relay decrements that byte once, exactly as for a whole
     frame. Upstream is silent on whether a sender decrements the inner TTL before
     fragmenting — this port assumes it does not, because the inner frame is what a receiver
     would have got unfragmented and the signature deliberately excludes TTL (`03` §3.4).
   * **Dedup sees the frame, not the fragments.** The fragment envelopes are keyed as they
     arrive (a resent fragment is stopped before the reassembler); the rebuilt frame then
     earns its own key, so a second completion of the same set — or the same frame arriving
     whole — is `Ignored::Duplicate` and is neither delivered nor relayed twice.
   * **One level of reassembly.** A rebuilt frame that is itself a `0x20` frame is refused
     (`Ignored::FragmentRejected`). Upstream never fragments a fragment (`03` §3.5); here the
     rule also bounds the caller's re-entry to a single pass, which is what keeps it from
     recursing on hostile input.
   * **The rebuilt frame must fit two buffers.** The reassembler's scratch (`out`, `MAX_FRAME`
     the crate) and the caller's receive buffer, because the router needs the frame and its
     output to be different buffers. `Node::on_frame` therefore takes the received length
     next to the buffer: `buf[..received]` is the frame, the rest is capacity for a rebuilt
     one. A frame that fits neither is `Event::Unusable`, never truncated — `p5` sizes
     `FRAME_BUF` and `OUT_BUF` at 576 for exactly this reason.
   * **The status quo for relaying is unchanged and asymmetric, on purpose.** `Outcome::Relay`
     is forwarded (with the rebuilt length), but an announce or a public message that is
     *for us* is still delivered without a relay event, i.e. `bitchat-node` floods neither.
     That is pre-existing for whole frames and was not extended here.
   Tests: `crates/bitchat-mesh` (`a_rebuilt_frame_produces_the_same_outcome_as_a_whole_one_exactly_once`,
   `a_forged_announce_in_fragments_is_dropped_and_not_relayed`,
   `a_rebuilt_frame_loses_exactly_one_hop`, `a_rebuilt_frame_that_is_itself_a_fragment_is_refused`)
   and `crates/bitchat-node/tests/loopback.rs` (five `fragment`/`reassembl` cases).

6. **The last three P4 payloads are implemented (2026-12-13).** `0x21 requestSync`
   (`crates/bitchat-proto/src/request_sync.rs`), `0x04 courierEnvelope` (`src/courier.rs`) and
   `0x23 boardPost` (`src/board.rs`), all 2-byte-length TLVs, formats pinned from upstream
   `669d5ea1` and cited per module. Behaviours are deliberately *not* "fixed", and said out loud
   in the module docs: duplicates are **not** rejected (upstream lets the later value win, in all
   three codecs — rejecting would drop traffic a stock peer accepts), and unknown tags are

7. **P6 scope — channel selection and group chats are in P6** (owner requirement,
   2026-12-13; recorded in `docs/research/05` §3 P6 row). Public messages (`0x02`) are raw
   UTF-8 text, signed, with **no channel field in the payload** (`03` §7 [S35]) — the channel
   is a hashtag *in the text* (`mesh #bluetooth` is the local mesh, `03` §6), so channel
   selection = choosing the hashtag a post carries, and receiving = parsing it out of the body
   to attribute the message to a channel. Group chats are `0x25 groupMessage` frames
   (cleartext group ID + ChaCha20-Poly1305 body, sender Ed25519 signature inside the
   ciphertext, `03` §6 [S35]) with keys handed out over sessions as inner `0x06`/`0x07`;
   the port needs a ChaCha20-Poly1305 codec (reusable from `bitchat-noise`) and a group-key
   table before that works. Until then, boards keep posting **digests only** on public
   channels (owner rule, 2026-12-13).

8. **P4 sender-side compression: never emitted, by decision (2026-12-13).** We decode
   `IS_COMPRESSED` because a stock peer sends it (§4 item 4); we never set it because the
   receiver must accept uncompressed frames anyway and a compressor costs RAM the CYD does not
   have. Recorded at the top of `frame.rs` and in `inflate.rs`.

## 5. Immediate next actions

0. **#16's phone-teardown chain is fixed and bench-proven (2026-12-15, `bringup-log.md`
   §6zs); the one open root cause is an esp-radio 1.0.0-rc.0 resource leak.** Measured:
   after each phone-initiated teardown ("Remote User Terminated", ~25–30 s) the alloc heap
   climbs ~37 B/s, the rescan wedges (`scan: no scan session after 30s` repeating), and
   eventually the internal BLE heap bottoms out —
   `panicked at esp-radio …/ble/mod.rs:328: BLE: out of memory, cannot allocate a received
   HCI packet of 31 bytes (2456 bytes of internal heap free)` — the board halts until
   reflashed. Our mitigations (scan-start timeout + restart, send livelock and queue fixes)
   are in and verified; the permanent fix is an esp-radio upgrade past rc.0 (known issue
   family: unbounded HCI receive queues, panic-on-OOM) or a stack reinit on the OOM
   signature. Next action: check esp-radio releases for the leak fix, then flash and soak.

1. **P3 is measured; the next step is to carry it into the node, not to flash again.**
   `p3` ran once on the board (2026-12-13, `bringup-log.md` §6b): `esp-hal` 1.3.0 →
   `esp-radio` 1.0.0-rc.0 BTDM → `esp-rtos` → `trouble-host` 0.8 boots on the classic ESP32,
   the 128-bit service UUID fits a legacy advertisement (21 of 31 bytes), advertising and a
   100 %-duty scan run together, the phone's bitchat app connects as the **peripheral** link,
   that link settles at **ATT MTU 251**, and the app writes real packets into the
   characteristic (168-byte announces, then 104–108-byte frames).

   What has to come out of it for the real node: a GATT table with a ≥512-byte
   characteristic value plus notifications (the app writes 168 bytes to our 32-byte value
   today), 247-byte payloads as the unit of transmission, and a node loop that assumes **one
   link at a time** — a relay between two peers is not testable with one board and a phone.

   **`bydchat` (then `p5`) is that binary and it exists** (`firmware/src/bin/bydchat.rs`, `firmware/README.md`
   "The P5 node"): 512-byte value, signed announce on link-up (notification when we are the
   peripheral, write when we are the central), one frame per write/notification into
   `bitchat_node::Node`, fragments at `limit − 43`, `Event`s logged as `P5 ` lines, plus the
   10 s status line with the node's `frames`/`verified`/`bad_signatures`/`unverified`. It
   builds, `fmt`/`clippy -D warnings` are clean, the image is 596,640 of 4,128,768 bytes and
   **flashed once, fixed**: the first run died before the radio because the node's own
   construction needed a 22.9 KB stack temporary (`bringup-log.md` §6c). The node is now
   9,688 bytes, it is built first in `main`, and a host test guards the budget. To flash it:
   `ELF_REL=/target/xtensa-esp32-none-elf/release/p5 ./flash-host.sh`, with the bitchat app
   open on the phone. Then read, in this order:

   1. `P5 link up: role=central …` then `P5 mtu: central link negotiated att_mtu=251` — the
      board found the phone and linked to it (as central: the scan finds the app, the app
      does not scan for us).
   2. `P5 clock: adopted the peer's time, offset … ms` — the phone stamped a frame and our
      timestamps are now inside its ±120 s window (`clock=synced` in the status line).
      **2026-12-14 (#28):** the clock is also persisted to the NVS log (`Key::Clock`, saved on
      the status tick, restored at boot), so a reboot starts synced instead of at ~1970;
      announces and XX initiation are gated on `clock=synced`. Hardware-verified: reflash
      boots with `nvs: clock restored from the log … — synced`. Long power-off still needs
      RTC/SNTP (no RTC on this board) — the residual downtime error is corrected by the first
      peer sample.
   3. `P5 noise: starting XX with …` then `P5 noise: handshake role=central step=2 …
      established=yes sessions=1` — **XX completed and a session exists.** `step=3` is the
      same thing when the *app* opens the handshake and we answer; `step=1` means we answered
      its message 1 and are waiting for message 3.
   4. `P5 peer: … new=yes` — *their* announce verified here (the phone's log is its own).
   5. Send a private message from the app → `P5 pm: from=… kind=0x01 len=… text="…"`. The `0x11`
      payload is `[4-byte BE nonce][ciphertext][16-byte tag]` — the extracted-nonce transport
      framing a stock app uses (`useExtractedNonce: true`, upstream `NoiseProtocol.swift` at
      `669d5ea1` and in tag `v2.2.1`); `bitchat-noise` implements it as `into_transport_bitchat`
      since 2026-12-13, so this path is now expected to work. The public chat was proven on an
      earlier flash.
   6. If an encrypted frame arrives and does not open, the log names the step:
      `reason=NoSession` (no session for that sender), `reason=DecryptFailed` (the ciphertext
      will not open — key, direction or framing), `reason=BadInner` (opened, but the inside is
      not an inner payload). Anything else: `P5 gatt: write handle=… bitchat_char=yes|no` and
      the CCCD line (`subscribed=yes`) say whether the app reached us at all.

   The known gaps (compiled-in identity secrets, no WiFi so no real clock beyond the peer's,
   one link so a relay is dropped) are listed in the bin's module docs and the README.

2. **~~First target run of the codec self-test~~ — done 2026-12-13, 11/11 on the board.**

   ```sh
   ELF_REL=/target/xtensa-esp32-none-elf/release/p4 ./flash-host.sh
   ./dev.sh monitor
   ```

   Expected: eleven `P4 PASS` lines, then `P4 summary: 11/11 passed` and
   `P4 RESULT: OK`. Anything else names the case and the first differing byte.
3. **~~Wire the three stacks together~~ — done 2026-12-13.** `crates/bitchat-node` drives the
   handshake, keeps the sessions, and routes frames into the mesh; two nodes complete XX and
   exchange private messages *on the host* (`tests/loopback.rs`), which is P6 minus the
   radio. What remains for P6 is the transport and persistence, below.
4. **~~P4 remainder~~ — done 2026-12-13.** The three remaining payloads (`0x21 requestSync`,
   `0x04 courierEnvelope`, `0x23 boardPost`) are implemented and host-tested in
   `crates/bitchat-proto` (§4 item 6); the compressed-payload decision is closed both ways
   (decode yes, emit no — §4 item 8).
5. **P6 — done 2026-12-13** (commits eccad91, 25f6abf): relay/flooding of announces and public
   messages (Event::Peer/Public now carry the relay TTL and p5 forwards them — verified on air:
   c1 `pub #bench …` → c2 logged it and relayed the frame to the phone's link), channel
   selection (`pub [#channel] <text>` posts the SHA-256 digest with the hashtag in front;
   received posts log `channel=#…`), and group chats (`0x25` frames with a ChaCha20-Poly1305
   envelope and Ed25519 signatures inside, shared-key table, `gnew`/`gjoin`/`gdm` — verified
   board-to-board: c2 decrypted c1's group message). Still owed by P6/P8: persistence (NVS
   identity, group keys, favourites) — the invite/key-update (inner 0x06/0x07) path is now
   signature-verified (#17/#18, see the group-invite paragraph at the top of this file), and the
   console `gjoin` stands in for *sending* invites.
6. **P7 — done 2026-12-13** (commit after that): the touch UI behind `BITCHAT_UI=1` — peer
   list, message log, on-screen keyboard, SND sends a DM to the tapped peer or a public digest.
   Boots clean with the mesh live; heap lowered to 32 KiB because the UI future shares the main
   stack (the 36 KiB build tripped the stack guard). Remaining for a real product UI: channel
   picker, group picker, settings screen, and NVS persistence so identity survives a reboot.
6. **Link stability + proactive XX, done 2026-12-13** (`bringup-log.md` §6z): the phone was
   recycling our central-role link every ~15–30 s because we kept advertising while linked and
   its scheduler answers a re-discovered peer with `cancelStaleConnection`; the peripheral role
   now advertises only while `links == 0` (the accept wait drops the advertiser within 500 ms
   of a link coming up). `INITIATE_XX` is on again so we send XX message 1 as soon as we meet a
   peer with no session — the app's initiator ID (`e0ab…`) sorts below ours (`fad8…`), so a
   crossed initiation is arbitrated by the app and both paths converge on one session. Next
   flash should show a stable link and `sessions=1` within the first seconds of each window.
   Follow-up from the 19:08 flash (`bringup-log.md` §6z continued): the phone sends fragments in
   waves (all `index: 0`s, then all `index: 1`s), which starved the 4-slot reassembler —
   fixed with 8 slots × 512 B and "a later fragment for an unknown ID never evicts"; pending
   DMs now reassemble and decrypt. Central-role links are still terminated by the phone every
   ~25–30 s (cause UNVERIFIED); `p5` now pauses dialing 8 s after such a drop so the phone can
   connect to us instead. 19:22 flash (`bringup-log.md` §6z second addendum): links stable
   (peripheral role, 0 drops in 130 s), in-session DMs answered; remaining gap was
   offline-queued messages landing in the no-session window — fixed by parking undecryptable
   `0x11` frames (4×512 B stash, nonce-deduplicated) and replaying them when a handshake reports
   `established`.

## 6. Traps already paid for (do not rediscover)

- **A big array in the receive path is stack, not future.** `esp-rtos` runs the embassy executor
  on the main task stack, and the linker gives that stack whatever `.bss` leaves (`.stack` is
  46,624 bytes with the heap at 36 KiB; check with `llvm-size -A`). Two overflows so far: the
  node's own construction (`bringup-log.md` §6c) and 4 KB of signing-preimage scratch reserved
  for *every* frame on the peripheral route (§6l). The verify path now materialises one
  preimage at a time and only for signed frames.

- **Session state outlives the link; the link↔peer map does not.** A Noise session survives
  link drops (and, on the phone, *reboots* of ours), while any one-peer-per-link slot map is
  lossy: one link can carry two sessions (a handshake relayed through the peer), and a link's
  slot can be empty while its handshake re-runs. Send/relay decisions must consult the node's
  session table, never a per-link slot alone — three bench bugs in one day (2026-12-15,
  `bringup-log.md` §6zs-a/b) came from trusting the slot.
- **`BITCHAT_DIAL_ONLY` takes an EFUSE MAC, but boards advertise the static-random form** —
  the controller forces the top two bits of the last byte (`0x28` → `0xe8`). `parse_mac`
  derives the bit now; without it the policy silently filtered *everything* (§6zs-d).

- The ESP32-C6 reference firmware is **not** wire-compatible with current apps; its
  `0x01 = message` matches no upstream version. Use upstream vectors (`04` §4.2).
- Padding applies to **Noise frames only**, 256-byte stride; not to every packet.
- `payload_len` from the wire must be validated before parsing (the C firmware does not,
  and can read past its buffer).
- **Three different TLV length widths exist**, and the width belongs to the codec (or to
  the tag), not to "TLV" in general: announce and private message use 1 byte, file and
  request-sync use 2, and the file *content* tag alone uses 4. A generic parser with one
  width silently mis-parses the others.
- **Frame types and Noise inner types are different tables.** `0x20` is a fragment in a
  frame header and a private file inside a Noise session; `0x22` is a file transfer in one
  and a Nostr route exchange in the other.
- The prerelease private-file inner type `0x09` must be decoded and **never emitted**
  (upstream #1434); canonicalise on read, preserve the wire byte on relay.
- **Fragment chunk sizes differ by platform**: iOS sends 469/500 (482 under a tight link
  limit), Android 469; the vector uses 64. Never assume a chunk size when parsing.
- `esp-radio`'s BLE is a pre-release (`1.0.0-rc.0`) and the API moves between RCs, so pin
  exact versions and keep `Cargo.lock` committed; do not take a version from memory.
- GPIO0/3/45/46 are strapping pins; the rejected S3 candidate put DC and backlight there.
  The confirmed classic-CYD map does not touch them.
- `brltty` and `ModemManager` grab USB-serial ports on desktop Linux; if `espflash` sees no
  port, that is the usual culprit.
- **`cargo +esp` needs rustup's shim first on `PATH`.** The esp toolchain ships a real
  `cargo` that ignores `+toolchain` and `rust-toolchain.toml`; with it ahead of
  `/opt/cargo/bin` every firmware build dies with `error: no such command: '+esp'`.
  `docker/entrypoint.sh` now orders `PATH` and asserts `cargo +esp --version` at startup.
- **The cargo build dir must live outside the bind mount.** Docker creates the
  `target-cache` volume root-owned and cargo runs unprivileged, so builds died with
  `error: failed to create directory '/work/target/release'`; no `chown` on the host helps
  because the container never sees that directory. `CARGO_TARGET_DIR=/target`, created and
  chowned in the image. Symptom of a stale volume: the entrypoint warns;
  `docker volume rm bitchat-cyd_target-cache` fixes it.
- **A signature covers the sender field.** Rewriting `sender` on a signed frame fails
  verification before the announce's own id check (`sender == SHA-256(noise key)[0..8]`) is
  reached, so those two checks reject different forgery classes: the id check catches an
  *unsigned* identity claim, verification catches a tampered one.
- **BLE allows one ACL per peer.** "Connection Already Exists" when dialling a peer we are
  already linked to (in either role) is normal, not a verdict about link count; a node must
  remember its links before it decides to dial. The first `p3` run burned its verdict on it.
- The CH340 bridge enumerates as `/dev/cu.usbserial-21440`; that string identifies the
  bridge chip, not the device, so confirm the MAC with `board-info` before trusting a
  session to be the board you think it is.
- **`target/` in the sandbox is root-owned**: always build with
  `CARGO_TARGET_DIR=/tmp/<something>` here.
- Commit messages go through a file (`git commit -F /tmp/msg.txt`), never inline `-m` with
  backticks: shell interpolation mangled messages once and history had to be rewritten.

## 7. Environment notes

- The `vb` sandbox has **no Docker daemon and no board**: flashing and `board-info` happen
  on the host through `./dev.sh` / `./flash-host.sh`. The sandbox *does* have the esp
  toolchain (`cargo 1.100.0` nightly, `espflash 4.7.0`, `rust-lld`), so builds, clippy and
  host tests are verifiable agent-side; only touching the board is out of reach.
- Host-side commands need the stable toolchain and the host triple:
  `PATH=/opt/cargo/bin:$PATH cargo +stable test -p bitchat-proto --target aarch64-unknown-linux-gnu --features selftest`.
- Credentials persist in the `vibe-secrets` volume (`~/.secrets/env`, 0600); repo `.env`
  files are masked with `/dev/null`. `./dev.sh secrets` shows key names only. Never print,
  log or commit `MISTRAL_API_KEY`, `GH_TOKEN` or `GITHUB_TOKEN`.
- `.research/` holds scratch clones of the upstream repos (git-ignored, deletable) — this
  is where `MessageType.swift`, `Packets.swift`, `TLVCoding.swift` and `Fragmentation.swift`
  were read.
- The repo has commits on `main` (private `MadOrkestra/bitchat-cyd`). Every push needs
  explicit owner authorization; `fetch` + fast-forward check + secret scan first.
- **The GH token needs two scopes to do CI work**: `workflow` (write) to push
  `.github/workflows/` at all, and `Actions: Read` to see results. Both are granted now
  (2026-12-13); without the read scope `gh run list` answers
  `403 Resource not accessible by personal access token`, which is not a workflow bug.
