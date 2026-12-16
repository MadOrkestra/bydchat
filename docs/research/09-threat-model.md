# Threat model: the dev-seed bench identities (issue #23)

**Status:** written 2026-12-14. Applies until NVS-persisted, TRNG-generated identities
land (#22). Sources: `firmware/src/bin/p5.rs` identity derivation, `AGENTS.md` §1 (the
bench MACs are public).

## What the dev seeds are

Both bench boards derive their long-term keys from public constants plus a generation
byte derived from the board's MAC (`generation_seed(b"p5/cyd-noise-static-dev-seed-32b", g)`
and the Ed25519 seed analogue; the MACs and generations of c1/c2 are in `AGENTS.md`). No
secret enters the computation that is not in this repository.

## Who can exploit it, and how

Anyone who can read this public repo can compute both boards' X25519 static private keys
and Ed25519 seeds. With those they can, without any radio-range advantage beyond normal:

- complete a Noise XX handshake *as* the board and decrypt every `0x11` private message
  addressed to it;
- sign announces, public messages and leaves that are indistinguishable from the real
  board's (the Ed25519 seed is public), so impersonation is total;
- relay or forge anything the peer table trusts from that peer id.

## What is *not* affected

- Traffic between the boards and a stock phone is safe as long as the *phone's* keys are
  secret: XX gives the phone forward secrecy against a passive reader, but an active
  attacker with the board's static key can MITM the board side of any session.
- The public-channel digest rule (SHA-256 only, no content) is orthogonal and unaffected.

## The runtime gate (implemented 2026-12-14)

A binary built without `ALLOW_DEV_IDENTITY=1` refuses to start or answer XX handshakes and
logs `dev-seed identity — refusing …` instead, so a leaked dev-seed build cannot silently
become someone's real identity. `dev.sh` sets the flag for bench builds (default `1`);
CI and release builds do not. This is a seatbelt, not a fix: the keys are still in the
image, and anything that reads flash or the repo can still impersonate the board *in
protocols it initiates toward others who don't check* — the gate only stops the board
from opening sessions.

## The real fix

First boot: generate both secrets from the TRNG, store them in a dedicated flash
partition (the `storage` partition plan on #24), never print them. Until then, treat the
bench boards as publicly impersonable by anyone who has seen this repo.

## #24, resolved in three parts (2026-12-16)

**1. The store's boot-halt and corruption vectors — fixed in the NVS-log rewrite.** The
group table no longer lives in a hand-rolled sector at 0xE000 (shared with `nvs`, FNV-1a
checksum, `name_len` used unchecked as a slice length — a corrupt record with
`name_len > 24` panned the board at boot). It now holds `Key::GroupN` records in the same
append-only CRC'd log as the identity (`crates/cyd-board/src/store.rs`): CRC-32, two-phase
commit (commit byte last — a torn write is never handed out as data), fixed-width records,
`name_len` bounds-checked before any slice (`group_record_decode` — a corrupt record is
skipped, never a panic; firmware/src/bin/p5.rs), and the legacy 0xE000 sector is migrated
once and erased. Host-tested in `crates/cyd-board/src/store.rs`
(`a_corrupted_record_is_skipped_and_the_older_value_remains`,
`a_record_that_rots_after_mount_is_corrupt_not_stale`) and the firmware's decode.

**2. The shared-partition risk — reduced, not eliminated.** The group records share the
NVS log with the identity and the peer names, all owned by this firmware — no other NVS
consumer can namespace-collide with them; a reflash still erases them only when the
partition layout itself changes (which erases everything anyway).

**3. Plaintext keys at rest — accepted for this hardware, documented rather than
papered over.** Group keys sit in flash next to the identity's Noise static, which is
itself plaintext: encrypting the group keys under a device key stored in the same flash
protects nothing against the physical-access reader — the circularity is the point. The
mitigation ladder, in honesty order:

- This bench runs **dev-seed identities** (#23, above): the keys are publicly derivable
  from this repo, so at-rest encryption on the bench boards defends exactly nothing.
- The real fix for a production board is **ESP32 flash encryption** (eFuse-keyed AES-XTS,
  configured at first boot) — a device decision with brick/recovery tradeoffs and an
  esp-hal support question, which is why it is not snuck in here.
- `console gnew` still prints a new group's key over UART0: a bench diagnostic for dev
  identities, and the logs directory is git-ignored. On a production identity that print
  must go the same way the dev-seed gate went.

Nothing in this list is UNVERIFIED: it is an assessment, and the flash layout facts are in
the store's source and the partition table.
