#!/bin/sh
# Create, update, or delete this pull request's Cloudflare Worker Preview.
# Run by the cuenv tasks previews.deploy and previews.delete (env.cue).
#
#   sh scripts/preview.sh migrate  # applies Alteran migrations to the preview D1
#   sh scripts/preview.sh deploy   # prints wrangler's JSON, including preview_urls
#   sh scripts/preview.sh delete
#
# On pull_request runs, migrate and deploy only act for pull requests from a
# branch of this repository opened by its owners, members or collaborators.
# Others (forks, Dependabot) are skipped with a notice and exit 0. GitHub
# already withholds secrets from forks; this keeps those runs green.
#
# On pull_request runs GITHUB_REF_NAME is "<number>/merge", which names the
# Preview "pr-<number>". Elsewhere wrangler defaults to the current git branch.
set -eu

name=""
case "${GITHUB_REF_NAME:-}" in
  */merge) name="pr-${GITHUB_REF_NAME%%/*}" ;;
esac

# Prints why this pull request gets no Preview, or nothing when it does.
untrusted_reason() {
  [ "${GITHUB_EVENT_NAME:-}" = "pull_request" ] || return 0
  bun -e '
    const event = await Bun.file(process.env.GITHUB_EVENT_PATH).json();
    const pullRequest = event.pull_request;
    const trusted = ["OWNER", "MEMBER", "COLLABORATOR"];
    if (pullRequest.head.repo?.full_name !== process.env.GITHUB_REPOSITORY) {
      console.log("it comes from a fork");
    } else if (!trusted.includes(pullRequest.author_association)) {
      console.log(`its author is ${pullRequest.author_association}, not an owner, member or collaborator`);
    }
  '
}

case "${1:-}" in
  migrate|deploy)
    reason=$(untrusted_reason)
    if [ -n "$reason" ]; then
      echo "::notice::No Preview for this pull request: $reason."
      exit 0
    fi
    ;;
esac

case "${1:-}" in
  migrate)
    exec bun x wrangler d1 migrations apply ALTERAN_DB --remote --config wrangler.preview-migrations.jsonc
    ;;
  deploy)
    if [ -n "$name" ]; then
      out=$(bun x wrangler preview --name "$name" --json)
    else
      out=$(bun x wrangler preview --json)
    fi
    printf '%s\n' "$out"
    # A Preview with no URL is unreachable; fail instead of reporting success.
    if ! printf '%s' "$out" | tr -d ' \n' | grep -q '"urls":\["https://'; then
      echo "error: the Preview deployed but Cloudflare returned no URL." >&2
      echo "Enable Preview URLs for the rawkode-dev Worker: deploy with" >&2
      echo "\"preview_urls\": true in wrangler.jsonc, or turn on Domains > Worker URL > Preview in the dashboard." >&2
      exit 1
    fi
    ;;
  delete)
    if [ -n "$name" ]; then
      exec bun x wrangler preview delete --name "$name" --skip-confirmation
    fi
    exec bun x wrangler preview delete --skip-confirmation
    ;;
  *)
    echo "usage: sh scripts/preview.sh migrate|deploy|delete" >&2
    exit 64
    ;;
esac
