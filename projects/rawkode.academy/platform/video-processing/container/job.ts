import { mkdir, readdir, rm } from "node:fs/promises";
import type { JobSpec } from "../src/contracts.ts";
import { createGateway, type Gateway } from "./gateway.ts";
import { extractMp3 } from "./mp3.ts";
import { transcode } from "./transcode.ts";

// The container entry point. The Durable Object that owns this container gives
// it, in its environment, the job (JOB_SPEC) and the gateway to the content
// bucket (GATEWAY_URL). It does the job, tells the Durable Object how it went,
// and exits. It holds no credentials and has no other network.

export const runJob = async (spec: JobSpec, gateway: Gateway, workDir: string): Promise<void> => {
	await rm(workDir, { recursive: true, force: true }).catch(() => undefined);
	await mkdir(workDir, { recursive: true });
	try {
		if (spec.kind === "mp3") await extractMp3(gateway, spec.sourceKey, spec.outputKey, workDir);
		else await transcode(gateway, spec, workDir);
	} finally {
		await Promise.all((await readdir(workDir).catch(() => [])).map((name) => rm(`${workDir}/${name}`, { recursive: true, force: true })));
	}
};

if (import.meta.main) {
	const given = JSON.parse(process.env.JOB_SPEC ?? "null") as JobSpec | null;
	const base = process.env.GATEWAY_URL;
	if (!given || !base) {
		throw new Error("JOB_SPEC and GATEWAY_URL are required");
	}
	const spec: JobSpec = given;
	const gateway = createGateway(base);
	console.log(`${spec.jobId}: starting a ${spec.kind} job`);
	try {
		await runJob(spec, gateway, process.env.WORK_DIR ?? "/work");
		await gateway.finish({ ok: true });
	} catch (error) {
		const message = error instanceof Error ? error.message : String(error);
		console.error(`${spec.jobId}: failed: ${message}`);
		await gateway.finish({ ok: false, error: message }).catch((reportError) => console.error("Could not report the failure", reportError));
		process.exit(1);
	}
}
