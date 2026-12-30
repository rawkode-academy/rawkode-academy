import { readFileSync } from "node:fs";
import { join } from "node:path";
import { replay } from "../migrations";

const directory = "./node_modules/@alteran-social/astro/migrations";
const binding = "ALTERAN_DB";

function check(ok: unknown): asserts ok {
	if (!ok)
		throw new Error("Unexpected preview configuration or migration result");
}

function distinct(a: unknown, b: unknown) {
	check(typeof a === "string" && typeof b === "string" && a.trim() && b.trim());
	check(a.trim().toLowerCase() !== b.trim().toLowerCase());
}

// Only inspect the generated public resource references. Never pass the
// application's account, store, database or route settings to D1.
export function checkBindings(root: string) {
	const config = (file: string) =>
		JSON.parse(readFileSync(join(root, file), "utf8"));
	const app = config("wrangler.jsonc");
	const preview = app.previews;
	const setup = config("wrangler.preview-migrations.jsonc");
	check(app.name === "rawkode-dev" && app.name === setup.name);
	check(
		Object.keys(preview).sort().join() ===
			"d1_databases,durable_objects,kv_namespaces,r2_buckets,vars",
	);
	for (const [kind, key, field] of [
		["d1_databases", binding, "database_name"],
		["kv_namespaces", "SESSION", "id"],
		["r2_buckets", "ALTERAN_BLOBS", "bucket_name"],
	] as const) {
		check(preview[kind].length === 1 && app[kind].length === 1);
		const [live] = app[kind];
		const [candidate] = preview[kind];
		check(live.binding === key && candidate.binding === key);
		distinct(live[field], candidate[field]);
		check(
			!("remote" in candidate) &&
				!("preview_id" in candidate) &&
				!("preview_database_id" in candidate),
		);
	}
	check(
		Object.keys(preview.vars).sort().join() ===
			"PDS_CONTACT_EMAIL,PDS_CORS_ORIGIN,PDS_DID,PDS_EMAIL,PDS_HANDLE,PDS_HOSTNAME",
	);
	const db = preview.d1_databases[0];
	check(db.database_name === "rawkode-dev-pds-preview");
	check(preview.r2_buckets[0].bucket_name === "rawkode-dev-pds-preview");
	check(typeof db.database_id === "string" && db.database_id.trim());
	if (app.d1_databases[0].database_id !== undefined) {
		distinct(app.d1_databases[0].database_id, db.database_id);
	}
	const [migration] = setup.d1_databases;
	check(
		setup.d1_databases.length === 1 &&
			migration.binding === binding &&
			migration.database_name === db.database_name &&
			migration.migrations_dir === directory &&
			app.d1_databases[0].migrations_dir === directory &&
			!("database_id" in migration) &&
			!("migrations_table" in migration) &&
			!("remote" in migration),
	);
	check(
		preview.durable_objects.bindings.length === 1 &&
			preview.durable_objects.bindings[0].name === "ALTERAN_SEQUENCER" &&
			preview.durable_objects.bindings[0].class_name === "Sequencer" &&
			Object.keys(preview.durable_objects.bindings[0]).sort().join() ===
				"class_name,name",
	);
	check(setup.compatibility_date === app.compatibility_date);
	return setup.compatibility_date as string;
}

if (import.meta.main) {
	try {
		const root = process.cwd();
		const date = checkBindings(root);
		const count = replay(root, join(root, directory), date, binding);
		console.log(
			`Verified separate preview bindings and ${count} local Alteran migrations`,
		);
	} catch {
		console.error(
			"Check preview isolation, generated config and the local Alteran migration history.",
		);
		process.exitCode = 1;
	}
}
