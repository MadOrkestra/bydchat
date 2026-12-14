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
