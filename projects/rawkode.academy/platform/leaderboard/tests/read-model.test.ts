import { expect, test } from "bun:test";
import { mkdtemp, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { D1Database } from "@cloudflare/workers-types";
import { graphql } from "graphql";
import { getPlatformProxy } from "wrangler";
import { getSchema } from "../read-model/schema.ts";

// Exercise the checked-in migrations and the read model together. Use a
// private local binding so a developer's configured database is never used.
test("the migrated board and player queries agree on ties within one competition", async () => {
	const directory = await mkdtemp(join(tmpdir(), "leaderboard-"));
	try {
		const configPath = join(directory, "wrangler.json");
		await writeFile(
			configPath,
			JSON.stringify({
				name: "leaderboard-test",
				compatibility_date: "2025-04-05",
				d1_databases: [
					{
						binding: "DB",
						database_name: "scores",
						database_id: crypto.randomUUID(),
					},
				],
			}),
		);
		const local = await getPlatformProxy<{ DB: D1Database }>({
			configPath,
			envFiles: [],
			persist: false,
			remoteBindings: false,
		});
		try {
			await checkRanking(local.env.DB);
		} finally {
			await local.dispose();
		}
	} finally {
		await rm(directory, { recursive: true, force: true });
	}
});

async function checkRanking(DB: D1Database) {
	const migrations = join(import.meta.dir, "../data-model/migrations");
	for (const file of (await readdir(migrations))
		.filter((f) => f.endsWith(".sql"))
		.sort()) {
		const sql = await readFile(join(migrations, file), "utf8");
		for (const statement of sql.split("--> statement-breakpoint")) {
			if (statement.trim()) await DB.prepare(statement.trim()).run();
		}
	}

	await DB.prepare(`
		INSERT INTO leaderboard_entries
			(id, namespace, person_id, score_type, score_value, achieved_at)
		VALUES
			('1', 'quiz', 'a', 'points', 9, 100),
			('2', 'quiz', 'b', 'points', 9, 200),
			('3', 'quiz', 'c', 'points', 5, 300),
			('4', 'game', 'c', 'points', 40, 400),
			('5', 'quiz', 'd', 'rounds', 30, 500)
	`).run();

	const result = await graphql({
		schema: getSchema({ DB }),
		contextValue: {},
		source: `{
			board: leaderboard(namespace: "quiz", scoreType: "points") { score rank }
			tied: leaderboardEntry(namespace: "quiz", scoreType: "points", personId: "b") { score rank }
			third: leaderboardEntry(namespace: "quiz", scoreType: "points", personId: "c") { score rank }
			missing: leaderboardEntry(namespace: "quiz", scoreType: "points", personId: "d") { score rank }
		}`,
	});
	expect(result.errors).toBeUndefined();
	expect(result.data).toEqual({
		board: [
			{ score: 9, rank: 1 },
			{ score: 9, rank: 1 },
			{ score: 5, rank: 3 },
		],
		tied: { score: 9, rank: 1 },
		third: { score: 5, rank: 3 },
		missing: null,
	});
}
