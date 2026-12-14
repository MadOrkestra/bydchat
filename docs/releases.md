# Releases and versioning (firmware)

Recorded 2026-12-14. The firmware binaries under `firmware/src/bin/` are versioned with
**semantic versioning** (semver 2.0.0); the changelog is [`CHANGELOG.md`](../CHANGELOG.md)
(Keep a Changelog format). The host crates in `crates/*` keep their own versions in their
`Cargo.toml` and are not covered by this scheme.

## What a version means for a flashed image

The version identifies the **wire behaviour and the boot behaviour** of the image, because
that is what two boards and the phone must agree on.

**The project is in beta: versions start at `0.1.0` and stay in `0.x` until the wire format
is stable against the stock app.** Per semver, anything MAY change in a `0.x` release, so
while beta the mapping is:

| Bump | When |
|---|---|
| **MINOR** (`0.X.0`) | New capability (new packet types handled, UI screens, group invites, persistence, new console commands), **and** wire-format changes that may break interop with the stock bitchat app or with boards on the previous `0.x` (frame layout, Noise handshake/transport framing, signature or peer-ID rules, fragment format) — in beta these are MINOR bumps, not MAJOR. |
| **PATCH** (`0.x.Z`) | Bug fixes that change nothing on the air: boot/stack fixes, link-stability fixes, UI redraw fixes. |

`1.0.0` is declared when the wire format has been stable against the stock app across a
release cycle; from then on MAJOR is the interop-breaking bump. A board should not run a
different wire-breaking `0.X` than the peers it talks to; PATCH mixes are always fine
(unknown packet types are parsed, ignored and counted by design).

## Release process

1. Make sure the gates are green: `cargo +stable test` for all host crates (CI does this),
   `cargo +esp build --release --locked`, `cargo +esp clippy --release --locked -- -D warnings`,
   `cargo fmt --all --check`.
2. Move the entries from `CHANGELOG.md` `[Unreleased]` into a new `[X.Y.Z] - YYYY-MM-DD`
   section (Added / Changed / Fixed / Removed), keeping the `[Unreleased]` heading on top.
3. Commit the changelog (`docs: changelog for vX.Y.Z`), then tag:
   `git tag -a vX.Y.Z -m "vX.Y.Z — <one line>"`.
4. Build the release images exactly as documented in `firmware/README.md` — for `p5` that
   means `BITCHAT_UI=1 cargo +esp build --release --locked --bin p5` — and record the image
   size (`llvm-size`/`readelf`) in the changelog entry.
5. Flash the release to every bench board (`espflash flash --port /dev/ttyUSBx <elf>`), capture
   a boot log per board into `logs/`, and confirm the banner prints and the radio comes up
   before announcing the release. Hardware verification beats a green build: the 2026-12-14
   boot halt was invisible to every host gate.
6. Push only with the owner's authorization (`git push` + `git push --tags`); each push runs
   the full CI (host suite + esp32 firmware job). Releases are announced after CI is green.

## Version in the boot banner

`p5` prints its identity line at boot (`board: mac=… nickname=… generation=…`). The crate
version (`env!("CARGO_PKG_VERSION")`) should be printed next to it so a log line names the
exact release — tracked as an open issue until wired in.
