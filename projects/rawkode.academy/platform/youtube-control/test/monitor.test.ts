import assert from "node:assert/strict";
import { test } from "node:test";
import { driftProblem, syncProblem, type Status } from "../scripts/monitor.ts";

const healthy: Status = { sync: { status: "complete", reconcile: { persistentCount: 0, persistent: [] } }, backfill: { status: "complete" } };

test("a completed sync and backfill are healthy", () => {
  assert.equal(syncProblem(healthy), undefined);
  assert.equal(driftProblem(healthy), undefined);
});

test("an unreachable status, a failed sync and a failed backfill are sync problems", () => {
  assert.match(syncProblem(undefined)!, /status endpoint didn't answer/);
  assert.match(syncProblem({ sync: { status: "errored", error: "boom" } })!, /Today's sync is `errored`: boom/);
  assert.match(syncProblem({ sync: { status: "complete" }, backfill: { status: "terminated" } })!, /initial backfill is `terminated`/);
  assert.match(syncProblem({ sync: { status: "errored", error: "reauthorization_required: no" } })!, /cuenv task consent/);
});

test("persistent drift is reported against the count from three days earlier", () => {
  const problem = driftProblem({ ...healthy, sync: { status: "complete", reconcile: { persistentCount: 1, persistent: [{ videoId: "7FA9h9GC8Ws", lake: 40, youtube: 140 }] } } })!;
  assert.match(problem, /watch\?v=7FA9h9GC8Ws: lake 40, YouTube 140 three days earlier/);
});

test("a reconciliation that can't run, and videos YouTube never reports, are reported", () => {
  assert.match(driftProblem({ ...healthy, sync: { status: "complete", reconcile: { error: "no token" } } })!, /could not run: no token/);
  const problem = driftProblem({ ...healthy, sync: { status: "complete", reconcile: { unreportedPersistentCount: 1, unreportedPersistent: ["abcdefghijk"] } } })!;
  assert.match(problem, /missing from YouTube's own statistics[\s\S]*watch\?v=abcdefghijk/);
});

test("drift says nothing when the sync failed or the status is unreadable: the sync monitor reports those", () => {
  assert.equal(driftProblem(undefined), undefined);
  assert.equal(driftProblem({ sync: { status: "errored", reconcile: { persistentCount: 3 } } }), undefined);
});
