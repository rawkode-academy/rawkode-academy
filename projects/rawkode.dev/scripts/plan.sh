#!/bin/sh
# Show what a production deploy would change without changing anything:
# the D1 migrations still to apply, then the bundle and bindings Wrangler would
# upload (`--dry-run` uploads nothing).
set -eu

bunx wrangler d1 migrations list ALTERAN_DB --remote --config wrangler.jsonc
bunx wrangler deploy --dry-run
