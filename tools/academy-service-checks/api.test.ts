import { expect, test } from "bun:test";
import { verifyBindings } from "./api";
import { projectJSON } from "./test-project";

test("match a composed schema to one Worker and keep Identity separate", () => {
	const schemas = ["shows.graphql", "people-links.graphql"];
	const map = { shows: "SHOWS", "people-links": "PEOPLE_LINKS" };
	const services = [
		{ binding: "PEOPLE_LINKS", service: "platform-people-links-read-model" },
		{ binding: "SHOWS", service: "platform-shows-read-model" },
		{ binding: "IDENTITY", service: "rawkode-academy-identity" },
	];
	expect(verifyBindings(schemas, map, services)).toBe(2);
	for (const files of [
		[],
		["shows.graphql"],
		[...schemas, "old.graphql"],
		["old.graphql", "shows.graphql"],
	]) {
		expect(() => verifyBindings(files, map, services)).toThrow();
	}
	for (const bindings of [
		services.slice(1),
		[...services, { binding: "SHOWS", service: "wrong" }],
		[...services, { binding: "EXTRA", service: "platform-extra-read-model" }],
		[{ ...services[0], service: "platform-wrong-read-model" }, services[1]],
	]) {
		expect(() => verifyBindings(schemas, map, bindings)).toThrow();
	}
	expect(() => verifyBindings([], {}, [])).toThrow();
	expect(() =>
		verifyBindings(schemas, { ...map, shows: "IDENTITY" }, services),
	).toThrow();
});

test("the API check reuses the shared install and cannot publish", () => {
	const config = JSON.parse(projectJSON).ci.pipelines.check;
	const task = config.tasks.find(
		(t: { cuenvRef: { name: string } }) => t.cuenvRef.name === "apiGateway",
	);
	expect(config.providers).toEqual(["tartan"]);
	expect(config.environment).toBeUndefined();
	expect(task.env).toEqual({
		CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false",
		WRANGLER_SEND_METRICS: "false",
		WRANGLER_LOAD_DOT_ENV: "false",
	});
	expect(task.dependsOn).toHaveLength(1);
	expect(task.dependsOn[0].cuenvRef.name).toBe("workspace");
	expect(task.dependsOn[0].args).toContain(
		"projects/rawkode.academy/api:wrangler",
	);
	expect(
		task.args[3]
			.split("\n")
			.filter(
				(s: string) => s.startsWith("bun run ") || s.includes(" deploy "),
			),
	).toEqual([
		"bun run scripts/collect-schemas.ts",
		"bun run scripts/compose.ts",
		'./node_modules/.bin/wrangler deploy --dry-run --outdir "$work/bundle"',
	]);
	expect(task.inputs[0].paths).toEqual(
		expect.arrayContaining([
			"projects/rawkode.academy/platform/*/read-model/**",
			"projects/rawkode.academy/platform/*/data-model/schema.ts",
			"{projects/rawkode.academy/platform/env.cue,.github/workflows/rawkode-academy-api-default.yml}",
		]),
	);
}, 30_000);
