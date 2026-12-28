import { Database } from "bun:sqlite";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeAll, describe, expect, it } from "bun:test";
import { graphql } from "graphql";
import { getSchema } from "../read-model/schema";

// A small D1 stand-in over bun:sqlite: enough for drizzle's select queries.
const d1 = (db: Database) => {
	const prepare = (sql: string, params: unknown[] = []) => ({
		bind: (...values: unknown[]) => prepare(sql, values),
		all: async () => ({ results: db.query(sql).all(...(params as never[])) }),
		raw: async () => db.query(sql).values(...(params as never[])),
		run: async () => ({ results: db.query(sql).run(...(params as never[])) }),
	});
	return { prepare } as never;
};

const db = new Database(":memory:");
const migration = readFileSync(
	join(import.meta.dir, "../data-model/migrations/0000_lovely_omega_sentinel.sql"),
	"utf8",
);
for (const statement of migration.split("--> statement-breakpoint")) {
	if (statement.trim()) db.run(statement);
}

const ada = "user-ada";
const grace = "user-grace";

beforeAll(() => {
	const insert = db.prepare(
		"INSERT INTO watch_history (user_id, video_id, position_seconds, updated_at) VALUES (?, ?, ?, ?)",
	);
	insert.run(ada, "video-a", 120, 1_700_000_000);
	insert.run(grace, "video-g", 300, 1_700_000_100);
});

const run = (source: string, userId: string | null, variableValues?: Record<string, unknown>) =>
	graphql({
		schema: getSchema({ DB: d1(db) }),
		source,
		variableValues,
		contextValue: { userId },
	});

const CONTINUE = `query ($as: String, $limit: Int) { continueWatching(userId: $as, limit: $limit) { videoId positionSeconds } }`;
const POSITION = `query ($as: String, $video: String!) { getWatchPosition(userId: $as, videoId: $video) { videoId positionSeconds } }`;

describe("watch history", () => {
	it("returns the caller's own history", async () => {
		const result = await run(CONTINUE, ada);
		expect(result.errors).toBeUndefined();
		expect(result.data?.continueWatching).toEqual([{ videoId: "video-a", positionSeconds: 120 }]);
	});

	it("ignores another member's id passed as an argument", async () => {
		const result = await run(CONTINUE, ada, { as: grace });
		expect(result.errors).toBeUndefined();
		expect(result.data?.continueWatching).toEqual([{ videoId: "video-a", positionSeconds: 120 }]);
	});

	it("does not return another member's position for a video", async () => {
		const result = await run(POSITION, ada, { as: grace, video: "video-g" });
		expect(result.errors).toBeUndefined();
		expect(result.data?.getWatchPosition).toBeNull();
	});

	it("refuses a signed-out caller, with or without an id", async () => {
		for (const variables of [undefined, { as: ada }]) {
			const result = await run(CONTINUE, null, variables);
			expect(result.errors?.[0]?.extensions?.code).toBe("UNAUTHENTICATED");
			expect(result.data?.continueWatching ?? null).toBeNull();
		}
		const position = await run(POSITION, null, { as: grace, video: "video-g" });
		expect(position.errors?.[0]?.extensions?.code).toBe("UNAUTHENTICATED");
	});
});
