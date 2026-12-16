# Releases and versioning (firmware)

Recorded 2026-12-14; the process section rewritten for the automated flow 2026-12-16. The
firmware binaries under `firmware/src/bin/` are versioned with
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

## The automated release flow (2026-12-16)

Cutting a release is **automated, not automatic**: the workflows prepare and publish,
but only a human merge decides *when*.

```
merge to main ──► release-pr.yml ──► opens/updates the release/next PR
                    (release-pr.sh)     title "release: vX.Y.Z", label "release",
                                        CHANGELOG section + version bump inside
release/next merged ──► release-publish.yml ──► tags v<X.Y.Z>, builds the image,
                          (release-publish.sh)  publishes the GitHub release + assets
```

**`release-pr`** (`.github/workflows/release-pr.yml` → `.github/scripts/release-pr.sh`)
runs on every push to `main` and collects **all the changes since the last `v` tag**:
each first-parent merge commit's PR title and labels (direct pushes to `main` appear by
commit subject). Titles starting `feat` (or labelled `feat`/`enhancement`) go under
**Added** and force the MINOR bump; `fix`/`bug` goes under **Fixed**; everything else
under **Changed** — so **write PR titles as conventional one-liners** (`feat: …`,
`fix: …`, `docs: …`); the changelog is only as good as they are. It then bumps
`firmware/Cargo.toml` + `Cargo.lock` (`cargo update -w --offline`) and inserts the new
section under `[Unreleased]` with the compare links. The PR is force-updated on every
later merge to `main`, so it always carries everything unreleased. A push whose HEAD is
itself a `release:` commit is a no-op here (that is the publish path) — the loop
terminates.

**`release-publish`** (`.github/workflows/release-publish.yml` →
`.github/scripts/release-publish.sh`) fires on the same push but exits in a cheap gate
unless HEAD is an untagged `release:` commit — only then does it spend the esp toolchain
download. It extracts the release notes from the new `CHANGELOG.md` section, builds
`BITCHAT_UI=1 cargo +esp build --release --locked` (the code in it already passed CI on
the release PR), saves the flashable image, tags `vX.Y.Z` (annotated) and publishes the
GitHub release with the `.bin` and `.elf` as assets and the measured image size in the
notes. The changelog section itself no longer carries a hand-written size line; the
release notes do.

**Rules that outlive the automation:**

- **Prerequisite (one repo setting):** GITHUB_TOKEN-based PR creation needs
  Settings → Actions → General → **"Allow GitHub Actions to create and approve pull
  requests"**. Without it, `release-pr` builds and pushes `release/next` but cannot open
  the PR (found on the flow's first live run, 2026-12-16); once on, the next merge to
  `main` — or a rerun of the workflow — opens the pending release PR.
- **A release is still a human decision.** Merge the `release: vX.Y.Z` PR when the
  unreleased work deserves a version — never let a bot merge it.
- **Do not push to `release/next`** and do not open PRs onto it; the workflow rewrites
  the branch on every merge to `main` and would discard it.
- **The tag is cut from green CI, not from the bench.** The bench round (flash both
  boards with the tagged image, confirm banner + radio, capture a boot log per board
  into `logs/`) is still the owner's step and must happen before the release is
  *announced* anywhere. Hardware verification beats a green build: the 2026-12-14 boot
  halt was invisible to every host gate.
- **Wire-format-adjacent dependency majors** (the Noise/crypto crates) and any PR that
  changes what goes on the air need a bench round before their release PR is merged,
  same as before.

## Version in the boot banner

`bydchat` prints its identity line at boot with the crate version:
`board: mac=… nickname=… generation=… firmware=v0.2.0` — wired in with the 0.2.0
release, so a log line names the exact release.
