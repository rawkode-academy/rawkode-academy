# Agent notes rollout and reconciliation

Use Python 3.11 or later and Git. Rehearse with an isolated bare copy of one
repository and an offline SQLite export of its **repository-level** pulls
installation. Keep exports and reviewed mappings outside the repository.
No command here publishes a ref or modifies the source database.

## Activation and upgrade order

The operator switch `TARTAN_AGENT_NOTES` is off by default. Only the exact
value `1` opts in. Restart gateways and actors to change it. Neither the
release build nor the installation settings turn it on. While off, the
gateway ignores MCP client metadata, emits no connection ID or push marker,
and publishes no opening or push notes. The host skips note reads and
the pulls extension retains its generic Agent label and stored attribution,
even if its cleanup setting is supplied. Keep the notes namespace reserved.

Upgrade all hosts first so they provide the new Git import before installing
pulls 0.6.0. The prior pulls version can run on upgraded hosts. It returns
no creation flag, so the gateway never reconstructs an opening from a retry.
Leave both switches off during rolling upgrades. For a rollback, restore
the prior guest before rolling back the host. Before any approved rollout,
exercise both modes on disposable infrastructure. The separate
`mcp_openings_in_notes` setting must stay off until every migration gate below
is met. Neither switch authorizes deleting data.

## Reading observations

The host writes one JSON blob per exact SHA-1 under
`refs/notes/tartan/agent`. A schema 1 document has `commit` and an ordered
`events` array. Each event has `kind`, `id`, `at_ms`, `source`, `client`
and `version`. A missing client or version is JSON null. Times are Unix
milliseconds. Group within one repository by (commit, kind, id).

* `push_tip` identifies a branch tip accepted in a WalGit push sequence.
  Its timestamp is when the authenticated gateway forwarded the push.
  Two branches in that push reaching the same SHA count once. Two pushes
  reaching the same SHA count twice. Only accepted MCP Git pushes are in
  this population. Do not divide by all commits or infer who authored them.
* `pull_open` identifies a repository PR number on its exact opening SHA.
  Its timestamp comes from the opening. A replay returning an existing PR,
  a later push, landing, or reopening provides no new opening evidence.
  A proposal with no local opening SHA remains unresolved.
* `mcp_oauth` records the authenticated channel. The product and release
  come from self-reported initialize metadata bound to the connection
  under that grant. A missing, evicted, unsupported or unrecognized client
  stays unknown. `legacy_agent` is a separately counted historical source.
  Neither source attests a model or a human author.

Fast-forward preserves the same object. Rebase and squash produce new
objects and receive no inherited claim. Notes do not retain target objects
against garbage collection. Preserve an offline archive of historical
objects before backfill. Never use Git notes rewrite or prune for this ref.

Ordinary clones usually omit notes. WalGit may hide refs in default listings.
Repository readers can request all refs. Treat every byte as public, including
PR numbers and timing, even for a repository that is currently private.
Tartan's remote push and import paths select heads and tags. External
mirror clones and pushes can include notes. Audit mirror configuration and
repository visibility before enabling writes. Restrict direct WalGit writes
to the service and trusted administrators.

```sh
git -C copy.git fetch --server-option=ref-view=all origin refs/notes/tartan/agent:refs/notes/tartan/agent
git -C copy.git notes --ref=tartan/agent show "$sha"
python3 scripts/agent_notes.py copy.git --start 0 --end 1800000000000
```

The report uses a half-open interval and groups by kind, source and client.
Skip the initial fetch only after confirming the remote ref does not exist.

## Migration gates

1. Back up the notes tip, installation export and object store. Verify
   repository and installation identity. Stop if the ref has untrusted
   pre-existing contents. Check that the actor and the pulls extension
   have both been upgraded before testing a fresh opening.
2. Supply a private JSON object mapping independently verified historic
   agent labels to approved public product names. Never map the shared
   `token:tartan-mcp` or infer from account, email, branch or current tip.
   Unresolved historic labels and missing opening SHAs block cleanup.
3. Run the dry run, inspect the resulting counts after local application,
   then verify an identical rerun changes zero commits. Validate the badge,
   timeline, authenticated account, retries, blocked pushes and CI trust
   against disposable infrastructure. Check pending opening timers and
   deferral warnings. A retry must never relabel a PR.
4. Only after verification generate a new copy. This removes precisely
   `pulls.snapshot.author.agent` and the matching `opened` entry's
   `entries.author.agent`. Accounts and later actions, including approvals
   and merge actors, remain. There is no standalone agent-label table.
   This rehearsal leaves dual writes enabled. A live cutover requires
   verified parity, a coordinated write freeze, and operator approval. Only then enable
   `mcp_openings_in_notes` to stop duplicating the shared MCP marker on
   new same-repository openings. Keep it off if any opening path lacks
   confirmed coverage or recovery. Remote proposals and other agent
   labels retain the original fallback. Keep the original
   export for rollback. Never replace a running actor's database.

```sh
python3 scripts/agent_notes.py copy.git --pulls export.db --labels reviewed.json
python3 scripts/agent_notes.py copy.git --pulls export.db --labels reviewed.json --apply
python3 scripts/agent_notes.py copy.git --pulls export.db --labels reviewed.json --clean-copy verified.db
```

### Delivery and recovery

Upgrade all hosts before enabling capture. Do not downgrade a host while
opening deliveries remain pending. Older timer handlers cannot publish them.

The host stages the exact opening observation in the installation's existing
timer queue in the same transaction as the PR. Only a fresh local creation
from authenticated MCP can stage it. The gateway never supplies an opening
from a replay. The first render may still show the generic badge while the
worker publishes. The badge and statistics read only Git.

The scheduler receives an opaque key and generation. A failed write defers
the same payload for 30 seconds. Actor startup checks pending or missing
schedules. A lost acknowledgement replays the identical event. The worker
removes the timer only after Git accepts or already contains that event.
Turning capture off pauses publication. Never purge outstanding deliveries.
Check each installation's offline snapshot with
`SELECT count(*) FROM _tartan_timers WHERE opening IS NOT NULL` before
reconciliation or retirement. Investigate persistent deferrals, especially
conflicting observations, before proceeding.

### Recovering a missed opening

A failure to publish the note leaves the PR open. Check the original
`opened` entry and the notes ref on the authoritative host. A successful
write whose acknowledgement was lost can already be present. Inspect by
opening SHA **and** PR number, even if the branch has moved since.

For historical gaps without a pending delivery, if the original authenticated
event is still available, retry that exact
event. The writer accepts an identical event once and refuses conflicting
content. Do not repeat the PR request to reconstruct the event. The reply
to an existing PR cannot identify its opening client. If only the shared
token remains in the export, the rehearsal above recovers a generic legacy
opening. It preserves stronger matching MCP evidence already on the ref.
If neither piece of evidence survives, leave a gap and block retirement.
No background process reconstructs a lost product label after a crash.

Exercise both cases locally from the Tartan root with
`cargo test --locked -p tartan --lib rejected_opening_is_recoverable`
and `python3 -B -m unittest discover -s scripts -p test_agent_notes.py`.
