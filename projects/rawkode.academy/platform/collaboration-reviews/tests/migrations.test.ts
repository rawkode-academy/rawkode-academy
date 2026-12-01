import { describe, expect, it } from "bun:test";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { exec, migratedD1 } from "./d1";

const service = join(import.meta.dir, "..");

describe("0002: Datum reviews filed under WunderGraph", () => {
	it("moves only Datum's episode reviews from WunderGraph to Datum", async () => {
		const db = await migratedD1(service, "0001_cuts_approvals_publication.sql");
		const review = (id: string, collaborator: string, video: string) =>
			`INSERT INTO reviews (id, collaborator_id, organization_id, video_id, title, video_url, state, draft_version, due_at, created_at)
			 VALUES ('${id}', '${collaborator}', '${collaborator}', '${video}', 'x', '', 'in_review', 1, 0, 0)`;
		await exec(db.DB, review("iu28tk3y7hmtdt4qzomt4fy9", "wundergraph", "iu28tk3y7hmtdt4qzomt4fy9"));
		await exec(db.DB, review("exta4w6hzwcm0v4esbzwqtgz", "wundergraph", "exta4w6hzwcm0v4esbzwqtgz"));
		await exec(db.DB, review("wundergraph-cosmo", "wundergraph", "cosmo"));
		await exec(db.DB, review("ast4k0lzwqoniwlyj84x1pdd", "datum", "ast4k0lzwqoniwlyj84x1pdd"));

		const sql = await readFile(join(service, "data-model/migrations/0002_move_datum_reviews_from_wundergraph.sql"), "utf8");
		await exec(db.DB, sql);

		const { results } = await db.DB.prepare("SELECT id, collaborator_id, organization_id FROM reviews ORDER BY id").all();
		expect(results).toEqual([
			{ id: "ast4k0lzwqoniwlyj84x1pdd", collaborator_id: "datum", organization_id: "datum" },
			{ id: "exta4w6hzwcm0v4esbzwqtgz", collaborator_id: "datum", organization_id: "datum" },
			{ id: "iu28tk3y7hmtdt4qzomt4fy9", collaborator_id: "datum", organization_id: "datum" },
			{ id: "wundergraph-cosmo", collaborator_id: "wundergraph", organization_id: "wundergraph" },
		]);
		await db.dispose();
	});
});
