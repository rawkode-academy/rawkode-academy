import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { checkBindings } from "./dev";

const dev = resolve(import.meta.dir, "../../../projects/rawkode.dev");

function fixture() {
	const temp = mkdtempSync(join(tmpdir(), "preview-input-"));
	const app = JSON.parse(readFileSync(join(dev, "wrangler.jsonc"), "utf8"));
	const setup = JSON.parse(
		readFileSync(join(dev, "wrangler.preview-migrations.jsonc"), "utf8"),
	);
	const save = () => {
		writeFileSync(join(temp, "wrangler.jsonc"), JSON.stringify(app));
		writeFileSync(
			join(temp, "wrangler.preview-migrations.jsonc"),
			JSON.stringify(setup),
		);
	};
	save();
	return {
		temp,
		app,
		setup,
		save,
		cleanup: () => rmSync(temp, { recursive: true, force: true }),
	};
}

test("production, preview and local migration targets must remain distinct", () => {
	expect(checkBindings(dev)).toBeDefined();
	for (const edit of [
		({ app }) => {
			app.previews.d1_databases = app.d1_databases;
		},
		({ app }) => {
			app.d1_databases[0].database_id =
				app.previews.d1_databases[0].database_id;
		},
		({ app }) => {
			app.previews.kv_namespaces = app.kv_namespaces;
		},
		({ app }) => {
			app.previews.r2_buckets = app.r2_buckets;
		},
		({ app }) => {
			app.previews.kv_namespaces[0].preview_id = app.kv_namespaces[0].id;
		},
		({ app }) => {
			app.previews.d1_databases[0].remote = true;
		},
		({ app }) => {
			app.previews.secrets_store_secrets = app.secrets_store_secrets;
		},
		({ app }) => {
			app.previews.durable_objects.bindings[0].script_name = app.name;
		},
		({ app }) => {
			app.previews.vars.REPO_KEM_KEY = "unapproved";
		},
		({ app, setup }) => {
			setup.d1_databases[0].database_name = app.d1_databases[0].database_name;
		},
		({ setup }) => {
			setup.d1_databases[0].remote = true;
		},
		({ setup }) => {
			setup.d1_databases[0].migrations_dir = "../../unexpected";
		},
	] satisfies ((sample: ReturnType<typeof fixture>) => void)[]) {
		const f = fixture();
		try {
			edit(f);
			f.save();
			expect(() => checkBindings(f.temp)).toThrow();
		} finally {
			f.cleanup();
		}
	}
});

test("use the existing build and keep the credentialed preview commands separate", () => {
	const { scripts } = JSON.parse(
		readFileSync(join(dev, "package.json"), "utf8"),
	);
	expect(scripts.build).toBe(
		"bun run codegen && bun run generate-og && astro build",
	);
	const check = readFileSync(join(import.meta.dir, "dev.sh"), "utf8");
	expect(
		check
			.split("\n")
			.filter((s) => s.startsWith("bun run ") || s.includes(".bin/wrangler")),
	).toEqual([
		"bun run build",
		'node_modules/.bin/wrangler deploy --dry-run --outdir "$work/bundle"',
	]);
	expect(check).toContain("--dns-result-order=ipv4first");
	expect(check).toContain("./.wrangler/deploy/config.json");
	expect(check).toContain("../../dist/server/wrangler.json");
	expect(check).not.toContain("--config");
	expect(check).not.toContain("--remote");
	expect(check).not.toContain("wrangler preview");
});
