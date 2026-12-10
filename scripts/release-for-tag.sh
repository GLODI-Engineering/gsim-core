#!/usr/bin/env bash
# Attach the built wheels to the release for a tag, creating the release if nothing has yet.
#
#   scripts/release-for-tag.sh <tag> <asset-dir>                       # does it
#   scripts/release-for-tag.sh <tag> <asset-dir> --dry-run             # says what it would do
#   scripts/release-for-tag.sh <tag> <asset-dir> --dry-run --as-if-unreleased
#
# Needs `gh` with a token that can read and write releases (GH_TOKEN), and GITHUB_REPOSITORY
# (`owner/name`), which a workflow sets and a shell can export.
#
# Why this exists (gsim-core#148): `wheels.yml` used to end with `gh release upload`, which
# cannot create the release it uploads to, and nothing here created one. A bare tag push built
# five platforms' wheels and then failed with `release not found`; it only ever worked because
# the release was made by hand while the matrix was still building. So: upload when the release
# is there, create it when it is not. This is gsim-tools#21's fix, carried across with what
# gsim-tools#24 learnt about reading the annotation (below).
#
# `--dry-run` makes no write. It prints the decision and the command it would run, and the
# release body it would use, so the logic can be exercised on a workflow-dispatch run against a
# tag that already exists without publishing anything. `--as-if-unreleased` takes the "no
# release yet" path even when one exists, which is the only way to exercise the create path
# against a real tag without making one; it is refused without `--dry-run`.
set -euo pipefail

tag="${1:?usage: release-for-tag.sh <tag> <asset-dir> [--dry-run [--as-if-unreleased]]}"
assets="${2:?usage: release-for-tag.sh <tag> <asset-dir> [--dry-run [--as-if-unreleased]]}"
shift 2
dry_run=0
as_if_unreleased=0
for flag in "$@"; do
  case "$flag" in
    --dry-run) dry_run=1 ;;
    --as-if-unreleased) as_if_unreleased=1 ;;
    *) echo "unknown flag: $flag" >&2; exit 2 ;;
  esac
done
if [ "$as_if_unreleased" = 1 ] && [ "$dry_run" = 0 ]; then
  echo "--as-if-unreleased only makes sense with --dry-run" >&2
  exit 2
fi
repo="${GITHUB_REPOSITORY:?set GITHUB_REPOSITORY to owner/name}"

# Run a write, or in a dry run say what it would have been.
run() {
  if [ "$dry_run" = 1 ]; then
    printf 'would run:'
    printf ' %q' "$@"
    printf '\n'
  else
    "$@"
  fi
}

shopt -s nullglob
files=("$assets"/*)
if [ "${#files[@]}" -eq 0 ]; then
  echo "no assets in $assets" >&2
  exit 1
fi

if [ "$as_if_unreleased" = 0 ] && gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
  # --clobber so re-running the workflow on an existing tag replaces the assets instead of
  # failing on a name that is already there.
  echo "Release $tag exists; uploading ${#files[@]} asset(s) to it."
  run gh release upload "$tag" "${files[@]}" --clobber --repo "$repo"
  exit 0
fi

# The body is the tag's annotation. Annotated-ness is asked of the tag *object*: for a
# lightweight tag `%(contents)` falls back to the commit message, so testing the text alone
# would publish a commit message and never reach the generated-notes fallback.
#
# And it is asked of the GitHub API, not of the checked-out git. `actions/checkout` re-fetches
# an annotated tag's ref as the bare commit whatever `fetch-depth`/`fetch-tags` says, so
# `git cat-file -t` answers `commit` on the runner for a properly annotated tag. gsim-tools#24
# found that in a run log; this is its fix, unchanged.
echo "No release for $tag yet; creating it."
ref_api="repos/$repo/git/ref/tags/$tag"
# `|| kind=unknown`, not `|| echo unknown`: on an HTTP error `gh api` prints the error JSON on
# stdout, which a fallback inside the substitution would keep as the "type".
kind="$(gh api "$ref_api" --jq '.object.type' 2>/dev/null)" || kind=unknown
notes=""
if [ "$kind" = "tag" ]; then
  tag_sha="$(gh api "$ref_api" --jq '.object.sha')"
  notes="$(gh api "repos/$repo/git/tags/$tag_sha" --jq '.message')"
fi

if [ "$kind" = "tag" ] && [ -n "${notes//[[:space:]]/}" ]; then
  notes_file="$(mktemp)"
  printf '%s\n' "$notes" >"$notes_file"
  echo "Body: the annotation of $tag."
  if [ "$dry_run" = 1 ]; then
    sed 's/^/  | /' "$notes_file"
  fi
  run gh release create "$tag" "${files[@]}" --repo "$repo" --title "$tag" \
    --notes-file "$notes_file"
else
  echo "Tag $tag is not an annotated tag with a message (the API says: $kind); using generated notes."
  run gh release create "$tag" "${files[@]}" --repo "$repo" --title "$tag" --generate-notes
fi
