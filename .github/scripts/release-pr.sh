#!/usr/bin/env bash
# release-pr.sh — open or update the release PR after every push to main.
#
# Triggered by .github/workflows/release-pr.yml. The full flow is documented in
# docs/releases.md §"The automated release flow"; in short:
#
#   main push → this script collects every PR merged since the last v-tag, computes
#   the beta semver bump (any feature PR → MINOR, otherwise PATCH), writes the new
#   CHANGELOG.md section, bumps firmware's version, and opens/updates the `release/next`
#   PR. A human merges that PR when they want a release — nothing is cut automatically.
#
#   release/next merged → release-publish.sh (release-publish.yml) tags v<X.Y.Z>,
#   builds the flashable image + ELF and publishes the GitHub release with the notes
#   from the changelog section.
#
# Overrides for local testing (no network side effects are skipped by them — use with care):
#   RELEASE_RANGE="<git range>"   the commit range to summarise instead of <last-tag>..HEAD
#   RELEASE_LAST_TAG="<tag>"      pretend this is the last tag ("" = never released)
#   DRY_RUN=1                     do everything but push/create/edit remote objects
set -euo pipefail

MANIFEST="firmware/Cargo.toml"
BRANCH="release/next"
LABEL="release"
BOT_NAME="github-actions[bot]"
BOT_EMAIL="41898282+github-actions[bot]@users.noreply.github.com"

: "${GH_TOKEN:?GH_TOKEN must be set (the workflow passes github.token)}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY must be set}"
date="$(date -u +%Y-%m-%d)"

# --- 1. Never act on a release commit: release-publish.sh owns that push -------------
case "$(git log -1 --format='%s' HEAD)" in
  release:*) echo "HEAD is a release commit — the publish workflow handles it"; exit 0 ;;
esac

# --- 2. The range: every change since the last tag -----------------------------------
if [ -n "${RELEASE_RANGE:-}" ]; then
  RANGE="$RELEASE_RANGE"
  LAST_TAG="${RELEASE_LAST_TAG-}"
elif LAST_TAG="$(git describe --tags --abbrev=0 2>/dev/null)"; then
  RANGE="${LAST_TAG}..HEAD"
else
  RANGE="HEAD"   # no tag yet: the first release summarises the whole history
  LAST_TAG=""
fi

merges="$(git log --format='%H' --first-parent --merges "$RANGE")"
# `|| true` on the pipe: with pipefail, a grep that filters out every line (a pure
# merge range has no first-parent non-merge commits except HEAD) must not abort here.
directs="$(git log --format='%H' --first-parent --no-merges "$RANGE" | grep -v "$(git rev-parse HEAD)" || true)"
if [ -z "$merges" ] && [ -z "$directs" ]; then
  echo "no commits since ${LAST_TAG:-the first commit}; nothing to release"
  exit 0
fi

# --- 3. Collect one (title, kind, number) per change ---------------------------------
# kind: feat → MINOR + "Added"; fix → "Fixed"; everything else → "Changed".
# A PR title ending in "(#N)" keeps its own reference and does not get a second one.
entries=""
minor="no"

add_entry() { # $1 title  $2 kind  $3 pr-number-or-empty
  local title="$1" kind="$2" num="${3:-}" ref=""
  case "$title" in release:*|"Merge pull request"*) return 0 ;; esac
  if [ -n "$num" ]; then
    case "$title" in
      *"#$num)") ;;              # title already carries its own reference
      *) ref=" (#$num)" ;;
    esac
  fi
  title="$(printf '%s' "$title" | sed -E 's/^(feat|fix|docs|chore|proto|mesh|ui|board|node|noise|p[0-9]+|firmware|release)(\([^)]*\))?: //')"
  # Every #N reference becomes a markdown link to the issue (issues and PRs share one
  # numbering space; /issues/N redirects to /pull/N for PRs). The number stays the
  # link text — no title preview, per the owner rule (2026-12-17).
  line="$(printf '%s' "$title$ref" | sed -E "s@#([0-9]+)@[#\1](https://github.com/$repo/issues/\1)@g")"
  entries+="$kind"$'\t'"$(printf '%s' "$line" | tr -d '\n')"$'\n'
  [ "$kind" = feat ] && minor="yes"
  return 0
}

for c in $merges; do
  num="$(git log -1 --format='%s' "$c" | sed -n 's/[^#]*#\([0-9][0-9]*\).*/\1/p' | head -1)"
  if [ -n "$num" ]; then
    info="$(gh pr view "$num" --repo "$repo" --json title,labels --jq '.title + "|" + ([.labels[].name] | join(","))')"
    title="${info%%|*}"; labels="${info#*|}"
  else
    title="$(git log -1 --format='%s' "$c")"; labels=""
  fi
  case "$title|$labels" in
    feat:*|*feat*|*enhancement*) add_entry "$title" feat "$num" ;;
    fix:*|*bug*)                 add_entry "$title" fix "$num" ;;
    *)                           add_entry "$title" chore "$num" ;;
  esac
done

for c in $directs; do
  title="$(git log -1 --format='%s' "$c")"
  case "$title" in
    feat:*|*feat*) add_entry "$title" feat "" ;;
    fix:*|*bug*)   add_entry "$title" fix "" ;;
    *)             add_entry "$title" chore "" ;;
  esac
done

# --- 4. The version: beta semver from firmware's manifest ----------------------------
ver="$(awk -F'"' '/^version = /{print $2; exit}' "$MANIFEST")"
[ -n "$ver" ] || { echo "no version in $MANIFEST"; exit 1; }
maj="${ver%%.*}"; rest="${ver#*.}"; min="${rest%%.*}"; pat="${rest#*.}"
if [ "$minor" = yes ]; then new="$maj.$((min + 1)).0"; else new="$maj.$min.$((pat + 1))"; fi
tag="v$new"
echo "release: $ver → $new ($([ "$minor" = yes ] && echo MINOR || echo PATCH))"

# --- 5. The changelog section ---------------------------------------------------------
group() { # $1 kind-header, $2 kind-token
  local body
  body="$(printf '%s' "$entries" | awk -F'\t' -v k="$2" '$1 == k {print $2}' | sort -u | sed 's/^/- /')"
  [ -n "$body" ] || return 0
  printf '### %s\n\n%s' "$1" "$body"
}

section="## [$new] - $date"
for g in "Added:feat" "Fixed:fix" "Changed:chore"; do
  part="$(group "${g%%:*}" "${g##*:}")"
  [ -n "$part" ] && section+=$'\n\n'"$part"
done
case "$section" in
  *$'\n'*) ;;
  *) echo "nothing to summarise (no feature/fix/chore changes); nothing to release"; exit 0 ;;
esac

# --- 6. Write it: CHANGELOG.md, the manifest, the lock file --------------------------
git config user.name "$BOT_NAME"
git config user.email "$BOT_EMAIL"
git switch -C "$BRANCH"

awk -v sec="$section" '
  {
    if (!done && $0 ~ /^## \[Unreleased\]/) {
      print $0; print ""; printf "%s\n", sec
      skip = 1; done = 1
      next
    }
    if (skip) {
      if ($0 == "") next
      skip = 0
      if ($0 ~ /^## \[/) { print ""; print $0; next }
    }
    print
  }
' CHANGELOG.md > CHANGELOG.md.new && mv CHANGELOG.md.new CHANGELOG.md

if [ -n "$LAST_TAG" ]; then
  cmp_link="[$new]: https://github.com/$repo/compare/${LAST_TAG}...${tag}"
else
  cmp_link="[$new]: https://github.com/$repo/releases/tag/${tag}"
fi
sed -i "s#^\[Unreleased\]: .*#[Unreleased]: https://github.com/$repo/compare/${tag}...HEAD#" CHANGELOG.md
sed -i "/^\[Unreleased\]: /a ${cmp_link}" CHANGELOG.md

sed -i "0,/^version = /s/^version = \"[^\"]*\"/version = \"$new\"/" "$MANIFEST"
export RUSTUP_TOOLCHAIN=stable
# No --offline: a runner has no registry cache, and offline resolution then fails on
# any indirect dependency it has never seen. `update -w` only re-locks the workspace
# members' own versions; the dependency versions in Cargo.lock are untouched.
cargo update -w

# --- 7. Commit, push, open or update the PR -------------------------------------------
git add CHANGELOG.md "$MANIFEST" Cargo.lock
# Env vars, not `-c`: a GIT_AUTHOR_NAME in the environment would override config.
GIT_AUTHOR_NAME="$BOT_NAME" GIT_AUTHOR_EMAIL="$BOT_EMAIL" \
GIT_COMMITTER_NAME="$BOT_NAME" GIT_COMMITTER_EMAIL="$BOT_EMAIL" \
git commit -m "release: $tag

Generated by the release workflow (release-pr.yml); see docs/releases.md.

Generated by Mistral Vibe.
Co-Authored-By: Mistral Vibe <vibe@mistral.ai>"

notes="$(awk -v v="$new" '
  $0 == "## [" v "]" { insec = 1; next }
  insec && /^## \[/ { exit }
  insec { print }
' CHANGELOG.md)"

body="Merging this PR cuts the release: it tags \`$tag\`, builds the flashable image and the ELF, and publishes the GitHub release with the notes below. The PR is opened and kept current by the \`release-pr\` workflow on every push to \`main\` — do not push to \`$BRANCH\` directly; the next merge to \`main\` rewrites it. Nothing is released until a human merges this.

<details><summary>Changelog: $tag</summary>

$notes
</details>

Generated by Mistral Vibe."

if [ "${DRY_RUN:-0}" = 1 ]; then
  echo "DRY_RUN: not pushing $BRANCH"; echo "--- section ---"; echo "$section"
  exit 0
fi

git push --force origin "$BRANCH"

existing="$(gh pr list --repo "$repo" --head "$BRANCH" --state open --json number --jq '.[0].number' || true)"
if [ -n "$existing" ]; then
  gh pr edit "$existing" --repo "$repo" --title "release: $tag" --body "$body"
  echo "updated release PR #$existing"
else
  gh label create "$LABEL" --repo "$repo" --description "cut by the release workflow when merged" --color 5319e2 2>/dev/null || true
  gh pr create --repo "$repo" --head "$BRANCH" --base main --title "release: $tag" --label "$LABEL" --body "$body"
  echo "opened release PR for $tag"
fi
