# AGENTS.md — working in this repository

Instructions for any agent (or human) editing this repo. Read before changing code
or docs.

## 1. What this project is

A from-scratch **Rust** port of **bitchat** (BLE mesh messenger) to a **classic
ESP32 CYD** with a 240×320 SPI touchscreen — not the ESP32-S3 the first research
assumed (`docs/research/08` holds the retarget; `docs/bringup-log.md` §4b is the
only authority for pin numbers).

**The hardware is two boards plus a phone.** Two classic-ESP32 CYD boards behind CH340
bridges — c1 (MAC `6c:c8:40:5c:54:fc`, `/dev/ttyUSB0`) and c2 (MAC `00:70:07:81:4b:ec`,
`/dev/ttyUSB1`, mapped as `ESPFLASH_PORT_2` in `compose.yaml`) — plus a phone running the
official bitchat app, which remains the reference implementation. The two boards run the same
`bydchat` binary with different build-time identities (`BITCHAT_IDENTITY_GEN` 3/4, `BITCHAT_NICKNAME`
`c1`/`c2`; see `docs/bringup-log.md` §6za). Two simultaneous links per board are proven on
hardware (two peripheral slots, §6zc), so a relay test with our own nodes is now possible —
but there is still no third board, so three-hop relays stay untestable; do not write acceptance
criteria that assume one.

Seven crates exist and are host-tested (`bitchat-proto` wire format, `bitchat-noise`
the XX handshake, `bitchat-mesh` the mesh rules above them, `bitchat-node` the glue that
makes them a conversation, `cyd-board` display and touch, `cyd-ui` the P7 chat UI,
`cyd-sd` bit-banged SD access); the firmware bins under `firmware/src/bin/` are the
per-phase acceptance demos plus `bydchat`, the node the boards actually run. P0–P7 are
implemented and hardware-verified (the last bench proof is the #76 lazy-session chain);
the compressed-payload decision is closed (decode yes, emit no). Current open work lives
in `docs/STATUS.md` §5 — read it, do not assume this file is current.

**Read `docs/STATUS.md` first** — it carries the current state (what is proven,
what is assumed, the next actions) and is rewritten at the end of every session.
This file only holds the rules that outlive a session. The plan of record is
`docs/research/05-port-architecture-and-roadmap.md`. Its phase order is the
default, but hardware-free phases may run early and deliberately: P4 (codec) and
P5 (Noise) were built while the board was idle, because they are proven on the
host. Do not start UI work before the wire format passes conformance.

## 2. Environment facts (verified, do not re-litigate)

- **Boards: verify, never assume.** Before claiming you cannot flash or verify on
  hardware, **look at the USB ports** — `ls /dev/ttyUSB* /dev/ttyACM*`, `lsusb | grep -i
  serial` (the CH340s are `1a86:7523`) and `espflash board-info`. The current setup
  **does** attach both bench boards (c2 `c0:cd:d6:85:75:9c` and c1 `ec:64:c9:90:f9:28`
  behind CH340 bridges, usually `/dev/ttyUSB0` and `/dev/ttyUSB1` — the ports swap
  between sessions, so the MAC check is the only truth). What hardware is present
  changes between environments and sessions: 2026-12-13's sandbox had none, today's has
  both, and a session that "knows" either fact without checking gets it wrong. Flashing
  and monitoring the dev boards from the sandbox works (`espflash flash --port …`,
  `espflash monitor`).
- The `vb` sandbox has **no Docker daemon**, so you cannot build images or run
  containers. It *does* have the Espressif Rust fork, `espflash`, and (since
  2026-12-13) network access, so `cargo +esp build`, `cargo +esp clippy`, host
  `cargo test` and dependency fetches all work here — which is why every claim in a
  commit must have been checked that way.
- `rust-toolchain.toml` pins `channel = "esp"` for the whole repository, so plain
  `cargo` fails anywhere that toolchain is not installed (CI, a fresh checkout).
  Use `cargo +esp` for firmware and `RUSTUP_TOOLCHAIN=stable cargo ...` — or
  `cargo +stable ...` — for the host crates.
- `/work/target` is root-owned in the sandbox: always set
  `CARGO_TARGET_DIR=/tmp/<something>` when building here.
- Building and flashing happen through `./dev.sh` on the host:
  `./dev.sh build`, `./dev.sh flash`, `./dev.sh test`, `./dev.sh board`; on macOS
  the flash goes through `./flash-host.sh` (`ELF_REL=` picks the bin).
- **Ask for a log path, not a paste.** `./flash-host.sh` writes every board
  interaction to `logs/<command>-<UTC>.log` (git-ignored), so `logs/flash-p3-…`
  is readable from the sandbox exactly like any other file in the working
  directory. When the owner reports "it printed X", the first move is to read
  the newest file in `logs/`.
- **Drive the boards' console with `./bench-mon.py`, not raw serial code.**
  `espflash monitor` needs a TTY this sandbox does not have; `bench-mon.py` is
  the stdlib-only replacement (monitor, scheduled commands, log tee — see its
  header for usage). The serial rules it encodes were measured on hardware
  (2026-12-17): a pyserial-style open asserts RTS/ DTR and **resets the
  board**, so open once and hold the port for the whole session — a second
  opener resets it again; bytes written before the `console: ready` banner are
  **lost silently** (a `help` sent 1 s after open gets no answer and only
  looks like a broken console) — never send into the boot sequence; a raw
  termios open that clears RTS immediately does **not** reset the board; and
  deliberate reboots are `--reset` (RTS asserted ≥0.3 s then released — a
  0.1 s pulse is lost in the EN capacitor and the board never reboots).
- The toolchain image is `docker/Dockerfile` + `compose.yaml`; credentials persist
  in the `vibe-secrets` volume. `compose.yaml` masks repo `.env` files with
  `/dev/null`, so reading a `.env` inside the container yields nothing — by design.
- Only touch files under the repository root. Never write outside it.

## 3. Sources of truth

| Question | Authority |
|---|---|
| bitchat wire format | upstream `permissionlesstech/bitchat` at a pinned commit (`MessageType.swift`, `Packets.swift`, `BitFoundation` tests, `docs/wire-format-test-vectors.json`) |
| Hardware pins | the vendor wiki/schematic for **your** board variant, recorded in `docs/bringup-log.md` |
| Rust API | docs.rs for the exact pinned version, never memory |
| This repo's plan | `docs/research/05-port-architecture-and-roadmap.md` |

Do **not** use `hackerhouse-opensource/bitchat-esp32` as a wire-format authority:
its type table, sender IDs, timestamps, padding, signatures and fragments all
diverge (`docs/research/04` explains each one). It is a good reference for Zephyr
BLE plumbing and product features only.

## 4. Code rules

- Crates: `crates/bitchat-proto`, `crates/bitchat-noise` and `crates/bitchat-mesh`
  are `#![no_std]` and allocator-free; they `cargo test` on the host (integration
  tests are ordinary `std` crates, unit tests use `#[cfg(test)] extern crate std`).
  All protocol, crypto and mesh-rule correctness is proven off-target; the board
  only runs it.
- Never trust a length from the wire. Validate `payload_len`, TLV lengths, offsets
  and fragment indices against the actual buffer before parsing — the ESP32-C6
  reference gets this wrong (`04` §7) and we must not inherit it.
- No `panic!`/`unwrap()` on data that came from a radio. Return typed errors;
  unknown packet types are parsed, ignored and counted.
- Memory: packet buffers stay in internal RAM; PSRAM is for framebuffers, fonts
  and history. Respect the budget table in `05` §2.1.
- Conformance gate: any change to the codec runs the upstream golden vectors and
  must round-trip byte-identically. A codec change without a vector test is not
  done.
- **Public traffic carries digests, never content.** A public frame is a
  broadcast: anyone in radio range receives it and any peer may relay it, so our
  boards publish `SHA-256(content)` as lowercase hex (64 characters) and nothing
  else — no message text, no device or person names, no description of what is
  being tested. Use `bitchat_node::Digest` (`Digest::of(content)`); it has no
  constructor that accepts a body without hashing it, and `Digest::parse` is the
  inbound check. A peer that was told what to expect can still verify the hash,
  which is the point. This constrains what *we* emit, not what we accept: a stock
  app may publish anything and we still display it. The same rule covers the
  nickname, which travels in the announce and is equally public — `c1`/`c2` are
  fine, a person or place is not. A public-channel change without a test is not
  done.
- `cargo fmt` + `cargo clippy -D warnings` before proposing a change; `defmt` for
  logs, not `println`.

## 5. Documentation rules

- Research lives in `docs/research/NN-topic.md`, numbered, one topic per file, and
  is indexed in `docs/README.md` (update the index when you add a file).
- Every non-obvious claim gets a source. Sources are listed per document and URL
  links must resolve; mark anything you could not confirm as **UNVERIFIED** rather
  than writing it as fact.
- Record dates and versions ("esp-hal 1.3.0, read 2026-12-12"). This ecosystem
  moves weekly; an undated version claim is a future lie.
- Design decisions that constrain code (padding stride, peer-ID derivation, MTU
  assumption) get a line in `05` and a test, not just a comment.

## 6. Secrets and safety

- Never print, log, echo or commit credentials. `MISTRAL_API_KEY`, `GH_TOKEN`,
  `GITHUB_TOKEN` and any `.env` are off-limits to `read_file`/`cat`.
- Do not add secrets to `compose.yaml`, the Dockerfile or the repo. Tokens enter
  as environment variables and persist only in the `vibe-secrets` volume.
- Destructive or shared-state actions need explicit user authorization: `git push`,
  `docker volume rm` (`./dev.sh forget-creds`), erasing board flash, deleting
  branches. Compiling, flashing your own dev board and running tests do not.
- Run `git status` before committing and keep `.gitignore` covering `.vb/`,
  `.research/`, `.env*`, `target/`, `*.bin`, `*.elf`.

## 7. Commits

Conventional, present tense, one logical change:

```
proto: enforce payload_len against buffer before TLV parse
docs: add bring-up log for Waveshare 2.8" (ST7789 + CST328)
```

Every commit ends with the generated-by trailer Vibe uses:

```
Generated by Mistral Vibe.
Co-Authored-By: Mistral Vibe <vibe@mistral.ai>
```

**Do not push per commit.** Commits stay local; they are pushed when the owner asks for a
push, or when a batch of work is finished and the owner has already said to push it. Each push
starts a full CI run (host job plus the esp32 firmware job), and a session that commits six
times to push six runs spends minutes of CI on states nobody will look at. The local gate in
§8.3 is what decides whether a change is good; CI is the backstop, not the loop.

## 7a. Branches and pull requests

These rules exist because of 2026-12-15's session, where a private-chat fix was merged into a
settings branch instead of `main` (invisible on GitHub for a day) and a UI build was flashed
from a stale target directory. Do not repeat either.

- **A change gets its own branch off `main`**, named for the change (`fix/…`, `feat/…`,
  `docs/…`). Before committing, check `git branch --show-current`: if the checkout is on a
  branch that belongs to other work, `git switch` to the right branch (or cut one) first.
- **Never merge a PR before its CI has finished — green.** A merge that outruns CI spends
  the run's whole point: the local §8.3 gate is the working check, CI is the backstop, and
  a red or unfinished backstop must be seen before the change lands on `main`. Only
  exception: documentation-only changes. (`gh pr checks <nr>` is the way to wait; if the
  token cannot read the check rollup, poll `gh run list --branch <branch>` instead.)
  Since #173, `ci` runs on **pull_request only**: merges to `main` and docs-only PRs
  run no ci job at all (the release workflows keep their own push gates), and a push
  that lands mid-run cancels the superseded run. A direct push to `main` therefore
  gets no CI — another reason the PR flow is the rule, not a suggestion.
- **One change set per pull request.** Never push a commit into an open PR that the PR was not
  opened for; that hides the commit from the PR the reviewer expects and mixes change sets.
  If the checkout sits on an open PR's branch and new unrelated work starts, cut a fresh
  branch off `main` for it.
- **Batch related issues into one pull request.** Unless the owner asks for one PR per
  issue, group work that lands together (same feature, same sweep, or a stack of small
  fixes) into a single PR: the branch is named for the batch, the PR body lists each
  issue it resolves (`Fixes #A, fixes #B`), and each issue is closed only after the
  batch merges. CI runs once per PR, not once per issue — a 3-issue batch is one CI
  wait, not three.
- **Claim an issue before working on it.** The moment work on a GitHub issue starts,
  the issue is marked **in progress**: assign yourself and add the `in progress` label
  (`gh issue edit <nr> --add-assignee @me --add-label "in progress"`). An issue that
  silently becomes a branch is invisible to the other side and invites duplicate work.
  If the work is abandoned or the issue is closed without a fix, say so on the issue
  rather than leaving it claimed.
- **The PR's base is `main`.** After `gh pr create`, read back the PR with
  `gh pr view --json baseRefName` and fix it (`gh pr edit --base main`) when it is not.
  `gh` may suggest the *parent* branch as base when the head was cut from one — that
  suggestion is how the #68 mistake happened; `main` wins unless the owner says otherwise.
- **Verify the merge state after pushing.** `gh pr view --json mergeable,mergeStateStatus` —
  if `CONFLICTING`, resolve locally (merge `main` into the branch, re-run the §8.3 gates,
  push). A merged PR must be on `main`: check `git log origin/main` or
  `gh pr view --json state,baseRefName` after the merge, not just the PR's `MERGED` state.
- **Flash only a binary you just built from HEAD.** Check the build artefact's mtime against
  the newest commit (`stat` the ELF) before `espflash`; a stale build makes the bench show
  bugs you already fixed (and hide ones you have not).
- **Delete the branch once its PR is merged.** A merged branch is dead weight: it clutters
  `git branch -a`, it can be re-pointed by mistake, and its existence suggests the work is
  still open. Verify `origin/main` carries the merge first, then
  `git push origin --delete <branch>` and prune locally (`git branch -d`).
- **Close what the PR resolved, after the PR is merged.** Issues the PR fixes are closed only
  once the merge has actually landed on `main` — with the PR number in the closing comment.
  Do not close them at PR-open time: if the PR is reworked or not merged, the issue was
  never resolved.

## 7b. Releases and dependencies are automated (2026-12-16)

- **Releases are prepared automatically, cut by a human.** Every push to `main` makes
  `release-pr` (`.github/workflows/release-pr.yml`) open or update the `release/next`
  PR containing **all** changes since the last `v` tag: a new `CHANGELOG.md` section, a
  `firmware/Cargo.toml` + `Cargo.lock` version bump (beta semver — any `feat` PR is a
  MINOR bump, everything else PATCH). Merging that PR makes `release-publish`
  (`.github/workflows/release-publish.yml`) tag `vX.Y.Z`, build
  `BITCHAT_UI=1 cargo +esp build --release --locked`, and publish the GitHub release
  with the changelog section as notes and the `.bin`/`.elf` as assets. Full detail and
  the bench-verification caveat: `docs/releases.md`.
- **Therefore: PR titles are the changelog.** Write them as conventional one-liners
  (`feat: …`, `fix: …`, `docs: …`); `release-pr.sh` turns them into the section bullets
  verbatim.
- **Never push to `release/next`** or open PRs onto it — the next merge to `main`
  force-updates that branch and would discard anything hand-placed there.
- **Dependabot** (`.github/dependabot.yml`) opens weekly `cargo` and `github-actions`
  update PRs (minor+patch grouped). Treat them like any PR: CI decides, and a bump that
  the firmware job fails must not be merged (`channel = "esp"` means a crate can be
  host-green and Xtensa-red). A major bump in a wire-format-adjacent crate
  (`chacha20poly1305`, `ed25519-dalek`, `x25519-dalek`, `sha2`) also needs a bench round
  before its release PR is merged, because those gate the upstream conformance vectors.


## 8. Definition of done for a task

1. The change is in the right layer (codec vs transport vs UI) and the layer
   boundaries in `05` §2 still hold.
2. Host tests cover the new behaviour; wire-format changes pass the upstream
   vectors.
3. `./dev.sh build` (or `./dev.sh test`) was actually run and its output read —
   never claim a check that did not run.
4. Docs updated: index, dates, UNVERIFIED marks, and the bring-up log if hardware
   behaviour was observed.
5. Nothing outside the repo was touched, and no secret was exposed.
