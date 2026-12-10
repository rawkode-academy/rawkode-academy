import assert from "node:assert/strict";
import { test } from "node:test";
import { decide, MAX_ATTEMPTS, MAX_RUNTIME_MS, type JobState } from "../src/controller.ts";

const state = (over: Partial<JobState> = {}): JobState => ({ spec: { kind: "mp3", jobId: "j", videoId: "v", sourceKey: "a", outputKey: "b" }, status: "running", attempts: 1, startedAt: 1_000, ...over });

test("a running container is left alone", () => {
	assert.deepEqual(decide(state(), true, 2_000), { do: "wait" });
});

test("the container's own report settles the job, running or not", () => {
	assert.deepEqual(decide(state({ report: { ok: true } }), true, 2_000), { do: "complete" });
	assert.deepEqual(decide(state({ report: { ok: true } }), false, 2_000), { do: "complete" });
	assert.deepEqual(decide(state({ report: { ok: false, error: "ffmpeg exited 1" } }), false, 2_000), { do: "fail", error: "ffmpeg exited 1" });
});

test("a container that vanished without reporting is started again, then given up on", () => {
	assert.deepEqual(decide(state({ attempts: 1 }), false, 2_000), { do: "restart" });
	assert.deepEqual(decide(state({ attempts: MAX_ATTEMPTS - 1 }), false, 2_000), { do: "restart" });
	const step = decide(state({ attempts: MAX_ATTEMPTS }), false, 2_000);
	assert.equal(step.do, "fail");
});

test("no job runs for ever", () => {
	assert.equal(decide(state(), true, 1_000 + MAX_RUNTIME_MS + 1).do, "fail");
	assert.equal(decide(state(), true, 1_000 + MAX_RUNTIME_MS - 1).do, "wait");
});

test("a settled job needs nothing more", () => {
	assert.deepEqual(decide(state({ status: "complete" }), false, 2_000), { do: "none" });
	assert.deepEqual(decide(state({ status: "failed" }), false, 2_000), { do: "none" });
});
