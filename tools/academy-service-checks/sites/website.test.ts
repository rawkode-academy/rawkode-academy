import { expect, test } from "bun:test";
import { execFileSync, spawnSync } from "node:child_process";
import {
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const relative = "projects/rawkode.academy/website";
const script = join(import.meta.dir, "website.sh");

test("credentials and local overrides stop the check before build tools run", () => {
	const dir = mkdtempSync(join(tmpdir(), "website-gate-"));
	try {
		execFileSync("git", ["init", "-q", dir]);
		const cwd = join(dir, relative);
		mkdirSync(cwd, { recursive: true });
		const gate = (env: Record<string, string>) =>
			spawnSync("bash", [script], {
				cwd,
				encoding: "utf8",
				env: { PATH: process.env.PATH, HOME: dir, ...env },
			});
		for (const name of [
			"CUENV_ENVIRONMENT",
			"CLOUDFLARE_API_TOKEN",
			"CLOUDFLARE_API_KEY",
			"CF_API_TOKEN",
			"CF_API_KEY",
			"OP_SERVICE_ACCOUNT_TOKEN",
			"INFISICAL_AUTH_JWT",
			"BASIN_SQL_TOKEN",
			"GRAFANA_SOURCEMAP_API_KEY",
			"CACHE_INVALIDATION_TOKEN",
			"TURNSTILE_SECRET_KEY",
			"TURNSTILE_SITE_KEY",
			"TARTAN_ID_TOKEN_SECRET",
		]) {
			const r = gate({ [name]: "fixture-value" });
			expect(r.status).toBe(1);
			expect(r.stderr.trim()).toBe(
				"Website checks must run without deployment credentials",
			);
			expect(r.stdout).toBe("");
		}
		for (const file of [".env", ".env.production", ".dev.vars", ".dev.vars.local"]) {
			const path = join(cwd, file);
			writeFileSync(path, "");
			const r = gate({});
			expect(r.status).toBe(1);
			expect(r.stderr.trim()).toBe(
				"Website checks require a clean environment",
			);
			expect(r.stdout).toBe("");
			rmSync(path);
		}
		for (const file of [".env.local", ".dev.vars"]) {
			const path = join(cwd, file);
			symlinkSync("missing-target", path);
			const r = gate({});
			expect(r.status).toBe(1);
			expect(r.stderr.trim()).toBe(
				"Website checks require a clean environment",
			);
			expect(r.stdout).toBe("");
			rmSync(path);
		}
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});

test("use the existing build and keep credentialed commands separate", () => {
	const check = readFileSync(script, "utf8");
	expect(
		check
			.split("\n")
			.filter((s) => s.startsWith("bun run ") || s.includes(".bin/wrangler")),
	).toEqual([
		"bun run build",
		'node_modules/.bin/wrangler deploy --dry-run --outdir "$work/bundle"',
	]);
	expect(check).toContain("--dns-result-order=ipv4first");
	expect(check).toContain("DISABLE_GAME_AUTH=false");
	expect(check).toContain("CLOUDFLARE_CF_FETCH_ENABLED=false");
	expect(check).toContain("./.wrangler/deploy/config.json");
	expect(check).toContain("../../dist/server/wrangler.json");
	expect(check).toContain("--dry-run --outdir");
	expect(check).not.toContain("nix shell");
	expect(check).not.toContain("--remote");
	expect(check).not.toContain("wrangler-deploy.ts");
	expect(check).not.toContain("wrangler preview");
});
