import { Database } from "bun:sqlite";
import { spawnSync } from "node:child_process";
import {
	copyFileSync,
	existsSync,
	lstatSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

function check(ok: unknown, message: string): asserts ok {
	if (!ok) throw new Error(message);
}

// Wrangler also creates SQLite files for its own state. Find the migration
// ledger by schema and require a single, complete and ordered history.
function verifyHistory(path: string, expected: string[]) {
	let found = false;
	for (const file of readdirSync(path, { recursive: true, encoding: "utf8" })) {
		if (!file.endsWith(".sqlite")) continue;
		check(lstatSync(join(path, file)).isFile(), "Unsafe local database");
		const db = new Database(join(path, file), { readonly: true });
		try {
			if (
				!db
					.query(
						"select 1 from sqlite_schema where type='table' and name='d1_migrations'",
					)
					.get()
			)
				continue;
			check(!found, "Multiple migration histories");
			const rows = db
				.query("select name from d1_migrations order by id")
				.values();
			check(
				rows.length === expected.length &&
					rows.every(([name], i) => name === expected[i]),
				"Incomplete migration history",
			);
			check(
				db.query("pragma integrity_check").values()[0]?.[0] === "ok",
				"Local D1 integrity check failed",
			);
			found = true;
		} finally {
			db.close();
		}
	}
	check(found, "Missing migration history");
}

export function rehearse(root: string, mode: string) {
	const model = join(root, "data-model");
	const config = join(model, "wrangler.jsonc");
	const migrations = join(model, "migrations");
	if (mode === "none") {
		check(
			!existsSync(config) && !existsSync(migrations),
			"Unexpected migration inputs",
		);
		return 0;
	}
	check(mode === "migrate", "Unknown migration mode");
	check(
		lstatSync(model).isDirectory() && lstatSync(config).isFile(),
		"Missing generated configuration",
	);
	const generated = JSON.parse(readFileSync(config, "utf8"));
	const binding = generated.d1_databases?.[0];
	check(
		generated.d1_databases?.length === 1 &&
			binding.binding === "DB" &&
			binding.migrations_dir === "./migrations" &&
			!("migrations_table" in binding) &&
			lstatSync(migrations).isDirectory(),
		"Unexpected generated migration configuration",
	);
	return replay(root, migrations, generated.compatibility_date, "DB");
}

// Both services and Rawkode Dev use Wrangler’s default history table.
// Keep local IDs, CLI state, credentials and SQL output out of the checkout.
export function replay(
	root: string,
	migrations: string,
	date: string,
	binding: "DB" | "ALTERAN_DB",
) {
	check(/^\d{4}-\d{2}-\d{2}$/.test(date), "Invalid compatibility date");
	check(lstatSync(migrations).isDirectory(), "Unsafe migrations directory");
	const files = readdirSync(migrations)
		.filter((name) => name.endsWith(".sql"))
		.sort();
	check(
		files.length > 0 &&
			files.every((name) => lstatSync(join(migrations, name)).isFile()),
		"Missing or unsafe SQL files",
	);

	const temp = mkdtempSync(join(tmpdir(), "academy-d1-"));
	try {
		// Keep only the migration settings. No account IDs, database IDs,
		// service bindings, repository dotfiles or existing database state.
		const dest = join(temp, "migrations");
		mkdirSync(dest);
		for (const name of files)
			copyFileSync(join(migrations, name), join(dest, name));
		writeFileSync(
			join(temp, "wrangler.jsonc"),
			JSON.stringify({
				name: "local-migrations",
				compatibility_date: date,
				d1_databases: [
					{
						binding,
						database_name: "local-only",
						migrations_dir: "./migrations",
					},
				],
			}),
		);
		const db = join(temp, "state");
		const result = spawnSync(
			join(root, "node_modules/.bin/wrangler"),
			[
				"d1",
				"migrations",
				"apply",
				binding,
				"--local",
				"--config",
				"wrangler.jsonc",
				"--persist-to",
				db,
			],
			{
				cwd: temp,
				env: {
					PATH: process.env.PATH,
					HOME: temp,
					TMPDIR: temp,
					CI: "true",
					WRANGLER_SEND_METRICS: "false",
					WRANGLER_LOAD_DOT_ENV: "false",
				},
				stdio: "ignore",
				timeout: 120_000,
			},
		);
		check(
			!result.error && result.status === 0,
			"Local Wrangler migration failed",
		);
		verifyHistory(db, files);
		return files.length;
	} finally {
		rmSync(temp, { recursive: true, force: true });
	}
}

if (import.meta.main) {
	try {
		const count = rehearse(process.cwd(), process.argv[2]);
		if (count)
			console.log(
				`Verified ${count} local D1 migrations and database integrity`,
			);
	} catch {
		// Never log SQL, configuration contents or command output.
		console.error(
			"D1 rehearsal failed. Check the generated binding and replay the migrations locally.",
		);
		process.exitCode = 1;
	}
}
