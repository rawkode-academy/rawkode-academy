import { expect, it } from "bun:test";
import { problemWith } from "../scripts/monitor.ts";

const clean = { rollbackFailed: 0, stuck: 0, failedLast24h: 0, unpublishedEvents: 0 };

it("clean counts are healthy, and a Worker that isn't live yet is not an alert", () => {
  expect(problemWith(clean)).toBeUndefined();
  expect(problemWith(undefined)).toBeUndefined();
  expect(problemWith({})).toBeUndefined();
});

it("reports the worst problem first", () => {
  expect(problemWith({ ...clean, rollbackFailed: 1, stuck: 2, failedLast24h: 3 })).toMatch(/could not be rolled back/);
  expect(problemWith({ ...clean, stuck: 2, failedLast24h: 3 })).toMatch(/2 video update\(s\) have been queued or running for over 30 minutes/);
  expect(problemWith({ ...clean, unpublishedEvents: 1, failedLast24h: 3 })).toMatch(/never published their event/);
  expect(problemWith({ ...clean, failedLast24h: 3 })).toMatch(/3 video update\(s\) failed in the last 24 hours/);
});
