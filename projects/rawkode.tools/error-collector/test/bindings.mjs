import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { build } from "esbuild";
import { Miniflare } from "miniflare";

const config = JSON.parse(readFileSync("wrangler.jsonc", "utf8"));
assert.equal(config.workers_dev, false);
assert.equal(config.preview_urls, false);
assert.deepEqual(config.routes, []);
const release = "a".repeat(40);
const rows = [];
const outbound = [];
async function bundle(contents) {
	return (
		await build({
			stdin: { contents, resolveDir: process.cwd(), loader: "ts" },
			bundle: true,
			write: false,
			format: "esm",
			platform: "browser",
			external: ["cloudflare:workers"],
		})
	).outputFiles[0].text;
}
const common = {
	modules: true,
	compatibilityDate: config.compatibility_date,
	outboundService: async (request) => {
		outbound.push(request.url);
		return new Response("SECRET");
	},
};
const workers = [];
for (const [pilot, entrypoint, trigger] of [
	[
		"link",
		"Links",
		'worker.fetch({get url(){throw new TypeError("SECRET")}},env,ctx)',
	],
	["stars", "Stars", "worker.scheduled({},env,ctx)"],
]) {
	workers.push({
		...common,
		name: pilot,
		bindings: { ERROR_RELEASE: release },
		serviceBindings: { ERRORS: { name: config.name, entrypoint } },
		script: await bundle(`import worker from "./pilots/${pilot}";
 export default {async fetch(request,env,ctx){
 try{await ${trigger}}catch{return new Response("caught")}
 return new Response("missing failure")
 }}`),
	});
}
workers.push({
	...common,
	name: config.name,
	script: await bundle(`export {default,Links,Stars} from "${config.main}"`),
	bindings: {
		ENVIRONMENT: "test",
		LINK_RELEASE: release,
		STARS_RELEASE: release,
	},
	ratelimits: {
		QUOTA: { namespace_id: "1234", simple: { limit: 10, period: 60 } },
	},
	serviceBindings: { ERRORS: "sink" },
});
workers.push({
	...common,
	name: "sink",
	pipelines: { LOCAL: { stream: "errors_ingress_v1" } },
	script: `import {WorkerEntrypoint} from "cloudflare:workers";
 export default class Sink extends WorkerEntrypoint {
 async send(batch){await this.env.LOCAL.send(batch); await this.env.RECORD.fetch("https://record.invalid/",{method:"POST",body:JSON.stringify(batch)})}
 }`,
	serviceBindings: {
		RECORD: async (request) => {
			rows.push(...(await request.json()));
			return new Response();
		},
	},
});
const mf = new Miniflare({ workers, verbose: false });
try {
	for (const name of ["link", "stars"]) {
		const worker = await mf.getWorker(name);
		assert.equal(
			await (await worker.fetch("https://local.invalid/")).text(),
			"caught",
		);
	}
	for (let n = 0; n < 100 && rows.length < 2; n++)
		await new Promise((resolve) => setTimeout(resolve, 20));
	assert.deepEqual(rows.map((r) => r.value.project).sort(), [
		"rawkode-link",
		"star-catcher",
	]);
	assert(rows.every((r) => r.value.release === release));
	assert(!JSON.stringify(rows).includes("SECRET"));
	assert.deepEqual(outbound, [
		"https://api.github.com/repos/alteran-social/alteran",
	]);
	console.log(
		"Both pilot handlers reached their named service bindings and the local sink.",
	);
} finally {
	await mf.dispose();
}
