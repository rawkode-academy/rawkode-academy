import assert from "node:assert/strict";
import { test } from "node:test";
import { problemWith } from "../scripts/monitor.ts";

const now = new Date("2026-12-28T10:17:00Z");
const fresh = { createdAt: "2026-12-28T09:48:00Z", summary: { DRIFT: 0, ERROR: 0 } };

test("a current, clean plan is healthy; nothing is said before the first plan", () => {
  assert.equal(problemWith({ latestPlan: fresh, deadLetters: 0 }, now), undefined);
  assert.equal(problemWith({ latestPlan: null }, now), undefined);
  assert.equal(problemWith(undefined, now), undefined);
});

test("a plan older than 30 hours, drift, errors and dead letters are problems", () => {
  assert.match(problemWith({ latestPlan: { ...fresh, createdAt: "2026-12-27T01:00:00Z" } }, now)!, /over 30 hours ago/);
  assert.match(problemWith({ latestPlan: { ...fresh, summary: { DRIFT: 2, ERROR: 1 } } }, now)!, /2 video\(s\) edited in Studio.*1 error/);
  assert.match(problemWith({ latestPlan: fresh, deadLetters: 3 }, now)!, /3 video\(s\) failed to sync/);
});

test("a stale plan is reported before dead letters", () => {
  assert.match(problemWith({ latestPlan: { ...fresh, createdAt: "2026-12-26T00:00:00Z" }, deadLetters: 3 }, now)!, /over 30 hours/);
});
