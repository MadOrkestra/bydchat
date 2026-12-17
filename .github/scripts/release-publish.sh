#!/usr/bin/env bash
# release-publish.sh — tag and publish the release when the release PR merges.
#
# Triggered by .github/workflows/release-publish.yml on every push to main, but it acts
# only when the pushed HEAD is a `release:` commit whose version is not tagged yet —
# i.e. exactly when a human merged the `release/next` PR. It:
#
#   1. extracts the release notes from the CHANGELOG.md section of the new version,
#   2. builds the release image (`BITCHAT_UI=1 cargo +esp build --release --locked`,
#      the code in it already passed CI on the release PR),
#   3. tags v<X.Y.Z> (annotated) and pushes the tag,
#   4. creates the GitHub release with the .bin (flashable) and .elf assets.
#
# The esp toolchain must already be installed and `export-esp.sh` sourced — the
# workflow does that (and skips the ~1 GB download entirely for non-release pushes).
set -euo pipefail

MANIFEST="firmware/Cargo.toml"
BIN_NAME="${BIN_NAME:-bydchat}"

: "${GH_TOKEN:?GH_TOKEN must be set (the workflow passes github.token)}"
repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY must be set}"

# --- 1. Gate: fire when the pushed HEAD is a `release:` commit, or a merge whose
# ---    second parent is the release branch (a release PR merged through the UI).
head_subject="$(git log -1 --format='%s' HEAD)"
case "$head_subject" in
  release:*) ;;
  *)
    parents="$(git rev-list --parents -n 1 HEAD | wc -w)"
    [ "$parents" -ge 3 ] || exit 0
    second_parent="$(git rev-parse 'HEAD^2')"
    case "$(git log -1 --format='%s' "$second_parent")" in
      release:*) ;;
      *) exit 0 ;;
    esac
    ;;
esac

ver="$(awk -F'"' '/^version = /{print $2; exit}' "$MANIFEST")"
tag="v$ver"

git fetch --tags origin
if git tag -l | grep -qx "$tag"; then
  echo "$tag already exists; nothing to publish"; exit 0
fi

# --- 2. Notes straight from the changelog section --------------------------------------
notes="$(awk -v v="$ver" '
  substr($0, 1, 5 + length(v)) == "## [" v "]" { insec = 1; next }
  insec && /^## \[/ { exit }
  insec { print }
' CHANGELOG.md)"
[ -n "$notes" ] || { echo "no CHANGELOG.md section for [$ver]"; exit 1; }

# --- 3. Build the release image exactly as documented ---------------------------------
. "$HOME/export-esp.sh"
# espflash is not part of espup's toolchain — install it before save-image.
cargo install espflash --locked
BITCHAT_UI=1 cargo +esp build --release --locked --bin "$BIN_NAME"
elf="/tmp/target/xtensa-esp32-none-elf/release/$BIN_NAME"
espflash save-image --chip esp32 --flash-size 4mb "$elf" "/tmp/$BIN_NAME-$tag.bin"
size="$(stat -c %s "/tmp/$BIN_NAME-$tag.bin")"
echo "$tag image: $size bytes"
cp "$elf" "/tmp/$BIN_NAME-$tag.elf"

# --- 4. Tag and publish -----------------------------------------------------------------
git -c user.name="github-actions[bot]" -c user.email="41898282+github-actions[bot]@users.noreply.github.com" \
  tag -a "$tag" -m "$tag — released by release-publish.yml"
git push origin "$tag"
gh release create "$tag" "/tmp/$BIN_NAME-$tag.bin" "/tmp/$BIN_NAME-$tag.elf" \
  --repo "$repo" --verify-tag --title "$tag" --notes "$notes"
echo "published $tag"
