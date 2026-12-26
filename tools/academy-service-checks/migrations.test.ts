import { expect, test } from "bun:test";
import {
	existsSync,
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { rehearse } from "./migrations";

function fixture() {
	const root = mkdtempSync(join(tmpdir(), "migration-test-"));
	const model = join(root, "data-model");
	const config = join(model, "wrangler.jsonc");
	const dir = join(model, "migrations");
	const bin = join(root, "node_modules/.bin");
	const mark = join(root, "work");
	mkdirSync(dir, { recursive: true });
	mkdirSync(bin, { recursive: true });
	const binding = {
		binding: "DB",
		database_id: "never-copy",
		database_name: "original",
		migrations_dir: "./migrations",
	};
	writeFileSync(
		config,
		JSON.stringify({
			compatibility_date: "2025-04-05",
			d1_databases: [binding],
		}),
	);
	writeFileSync(join(dir, "0001_second.sql"), "select 2;");
	writeFileSync(join(dir, "0000_first.sql"), "select 1;");

	// Model Wrangler's migration history plus a separate local cache.
	function executable(tail: string) {
		writeFileSync(
			join(bin, "wrangler"),
			`#!/usr/bin/env bun
import { Database } from "bun:sqlite";
import { mkdirSync,readFileSync,readdirSync,writeFileSync } from "node:fs";
import { strict as assert } from "node:assert";
const db = process.cwd()+"/state";
writeFileSync(${JSON.stringify(mark)}, process.cwd());
assert.deepEqual(process.argv.slice(2),["d1","migrations","apply","DB","--local","--config","wrangler.jsonc","--persist-to",db]);
assert.equal(process.env.HOME,process.cwd());
assert.equal(process.env.WRANGLER_SEND_METRICS,"false");
assert.equal(process.env.WRANGLER_LOAD_DOT_ENV,"false");
assert.equal(process.env.ACADEMY_FIXTURE_SENTINEL,undefined);
assert.deepEqual(JSON.parse(readFileSync("wrangler.jsonc","utf8")).d1_databases,[{binding:"DB",database_name:"local-only",migrations_dir:"./migrations"}]);
assert.deepEqual(readdirSync("migrations").sort(),["0000_first.sql","0001_second.sql"]);
mkdirSync(db);
new Database(db+"/cache.sqlite").close();
function write(name,names) {
  const file = new Database(db+"/"+name+".sqlite");
  file.run("create table d1_migrations(id integer primary key, name text)");
  for(const row of names)file.run("insert into d1_migrations(name) values(?)",row);
  file.close();
}
${tail}
`,
			{ mode: 0o755 },
		);
	}
	return {
		root,
		dir,
		model,
		config,
		mark,
		executable,
		work: () => readFileSync(mark, "utf8"),
		cleanup: () => rmSync(root, { recursive: true, force: true }),
	};
}

test("applies to disposable D1 with no inherited credentials or production IDs", () => {
	const f = fixture();
	const before = process.env.ACADEMY_FIXTURE_SENTINEL;
	try {
		process.env.ACADEMY_FIXTURE_SENTINEL = "sentinel";
		f.executable('write("db",["0000_first.sql","0001_second.sql"]);');
		expect(rehearse(f.root, "migrate")).toBe(2);
		const previous = f.work();
		expect(existsSync(previous)).toBeFalse();
		expect(rehearse(f.root, "migrate")).toBe(2);
		expect(f.work()).not.toBe(previous);
		expect(existsSync(f.work())).toBeFalse();
	} finally {
		if (before === undefined) delete process.env.ACADEMY_FIXTURE_SENTINEL;
		else process.env.ACADEMY_FIXTURE_SENTINEL = before;
		f.cleanup();
	}
});

test("rejects failed commands and missing, duplicate or incomplete local migration histories", () => {
	const f = fixture();
	try {
		for (const body of [
			"process.exit(1);",
			'write("db",["0000_first.sql"]);',
			'write("db",["0001_second.sql","0000_first.sql"]);',
			'write("db",["0000_first.sql","0001_second.sql"]); write("more",["0000_first.sql","0001_second.sql"]);',
			"",
		]) {
			f.executable(body);
			expect(() => rehearse(f.root, "migrate")).toThrow();
			expect(existsSync(f.work())).toBeFalse();
		}
	} finally {
		f.cleanup();
	}
});

test("a missing config cannot skip migrations and a stateless service cannot silently add them", () => {
	const f = fixture();
	try {
		expect(() => rehearse(f.root, "none")).toThrow();
		symlinkSync(f.config, join(f.dir, "0002_unsafe.sql"));
		expect(() => rehearse(f.root, "migrate")).toThrow("unsafe SQL");
		writeFileSync(f.config, JSON.stringify({ d1_databases: [] }));
		expect(() => rehearse(f.root, "migrate")).toThrow("configuration");
		rmSync(f.model, { recursive: true });
		expect(() => rehearse(f.root, "migrate")).toThrow();
		expect(rehearse(f.root, "none")).toBe(0);
		expect(() => rehearse(f.root, "unexpected")).toThrow();
		expect(existsSync(f.mark)).toBeFalse();
	} finally {
		f.cleanup();
	}
});
