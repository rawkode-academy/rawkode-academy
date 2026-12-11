import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";
import { buildTranscodeStatus, GATEWAY_HOST, parseRequest, permissionsFor, resolveSpec, transcodeStatusKey, type JobKind, type JobSpec, type Permissions, type ProcessingRequest } from "./contracts.ts";
import { decide, MAX_ATTEMPTS, WATCH_MS, type JobState } from "./controller.ts";
import { handleGateway, type BucketLike, type JobReport } from "./gateway.ts";

// The Worker entry: a queue consumer and an RPC surface to start jobs, a Durable
// Object per job that owns its Cloudflare Container, and the gateway the
// container reaches the content bucket through. Nothing here talks to Google
// Cloud, and the container holds no credentials.

export interface Env {
	CONTENT: R2Bucket;
	MP3_JOB: DurableObjectNamespace<Mp3Job>;
	TRANSCODE_JOB: DurableObjectNamespace<TranscodeJob>;
}

type Namespace = "MP3_JOB" | "TRANSCODE_JOB";

interface GatewayProps {
	namespace: Namespace;
	/** The Durable Object that owns the container, called back with the job's outcome. */
	objectId: string;
	permissions: Permissions;
	[key: string]: unknown;
}

/** The content bucket as the container sees it. Each job's container gets one of these scoped to what that job may touch. */
export class ContentGateway extends WorkerEntrypoint<Env, GatewayProps> {
	override async fetch(request: Request): Promise<Response> {
		const { namespace, objectId, permissions } = this.ctx.props;
		return handleGateway(request, {
			bucket: this.env.CONTENT as unknown as BucketLike,
			permissions,
			finished: async (report) => {
				const objects = namespaceOf(this.env, namespace);
				await objects.get(objects.idFromString(objectId)).finished(report);
			},
		});
	}
}

const namespaceOf = (env: Env, name: Namespace) => env[name] as unknown as DurableObjectNamespace<JobObject>;

abstract class JobObject extends DurableObject<Env> {
	abstract readonly namespace: Namespace;

	/** Starts the job, or returns the one already started with this id. Safe to call any number of times. */
	async start(spec: JobSpec): Promise<JobState> {
		const existing = await this.ctx.storage.get<JobState>("job");
		if (existing) return existing;
		const state: JobState = { spec, status: "running", attempts: 0, startedAt: Date.now() };
		await this.ctx.storage.put("job", state);
		if (spec.kind === "transcode") await this.writeStatus(spec, "running");
		await this.launch(state);
		await this.ctx.storage.setAlarm(Date.now() + 1000);
		return state;
	}

	async state(): Promise<JobState | null> {
		return (await this.ctx.storage.get<JobState>("job")) ?? null;
	}

	/** The container's own report that it finished or failed. */
	async finished(report: JobReport): Promise<void> {
		const state = await this.ctx.storage.get<JobState>("job");
		if (!state || state.status !== "running" || state.report) return;
		state.report = report;
		await this.ctx.storage.put("job", state);
		await this.ctx.storage.setAlarm(Date.now());
	}

	override async alarm(): Promise<void> {
		const state = await this.ctx.storage.get<JobState>("job");
		if (!state) return;
		const container = this.ctx.container!;
		const step = decide(state, container.running, Date.now());
		switch (step.do) {
			case "none":
				return;
			case "wait":
				// Holding the alarm open on the container is what keeps this object (and so the container) alive.
				await Promise.race([container.monitor().catch(() => undefined), new Promise((resolve) => setTimeout(resolve, WATCH_MS))]);
				await this.ctx.storage.setAlarm(Date.now() + 1000);
				return;
			case "restart":
				console.warn(`${state.spec.jobId}: the container exited without finishing (attempt ${state.attempts} of ${MAX_ATTEMPTS}); starting it again`);
				await this.launch(state);
				await this.ctx.storage.put("job", state);
				await this.ctx.storage.setAlarm(Date.now() + 1000);
				return;
			case "complete":
				await this.settle(state, "complete");
				return;
			case "fail":
				await this.settle(state, "failed", step.error);
				return;
		}
	}

	private async launch(state: JobState): Promise<void> {
		const container = this.ctx.container;
		if (!container) throw new Error("No container is configured for this Durable Object");
		state.attempts += 1;
		const props: GatewayProps = { namespace: this.namespace, objectId: this.ctx.id.toString(), permissions: permissionsFor(state.spec) };
		// Every request the container makes to content.r2 comes to ContentGateway; nothing else can leave it.
		await container.interceptOutboundHttp(GATEWAY_HOST, (this.ctx.exports as unknown as Record<string, (options: { props: GatewayProps }) => Fetcher>).ContentGateway({ props }));
		container.start({
			env: { JOB_SPEC: JSON.stringify(state.spec), GATEWAY_URL: `http://${GATEWAY_HOST}` },
			enableInternet: false,
		});
	}

	private async settle(state: JobState, status: "complete" | "failed", error?: string): Promise<void> {
		state.status = status;
		state.finishedAt = Date.now();
		if (error) state.error = error;
		await this.ctx.storage.put("job", state);
		const container = this.ctx.container;
		if (container?.running) await container.destroy().catch(() => undefined);
		if (state.spec.kind === "transcode") await this.writeStatus(state.spec, status, error).catch((e) => console.error(`${state.spec.jobId}: writing the transcode status failed`, e));
		if (status === "failed") console.error(`${state.spec.jobId}: ${state.spec.kind} job failed: ${error}`);
		else console.log(`${state.spec.jobId}: ${state.spec.kind} job complete in ${Math.round((state.finishedAt - state.startedAt) / 1000)}s`);
	}

	private async writeStatus(spec: Extract<JobSpec, { kind: "transcode" }>, status: "running" | "complete" | "failed", error?: string): Promise<void> {
		const document = buildTranscodeStatus(spec, status, new Date(), error);
		await this.env.CONTENT.put(transcodeStatusKey(spec.outputPrefix), JSON.stringify(document, null, 2), { httpMetadata: { contentType: "application/json" } });
	}
}

/** Runs one MP3 extraction in a small container. */
export class Mp3Job extends JobObject {
	readonly namespace = "MP3_JOB" as const;
}

/** Runs one transcode in the largest container. */
export class TranscodeJob extends JobObject {
	readonly namespace = "TRANSCODE_JOB" as const;
}

const objectFor = (env: Env, kind: JobKind, jobId: string) => {
	const namespace = namespaceOf(env, kind === "mp3" ? "MP3_JOB" : "TRANSCODE_JOB");
	return namespace.get(namespace.idFromName(`${kind}:${jobId}`));
};

const exists = (env: Env) => async (key: string) => (await env.CONTENT.head(key)) !== null;

export interface JobSummary {
	jobId: string;
	kind: JobKind;
	status: JobState["status"];
	attempts: number;
	startedAt: string;
	finishedAt?: string;
	error?: string;
}

const summarise = (state: JobState): JobSummary => ({
	jobId: state.spec.jobId,
	kind: state.spec.kind,
	status: state.status,
	attempts: state.attempts,
	startedAt: new Date(state.startedAt).toISOString(),
	...(state.finishedAt ? { finishedAt: new Date(state.finishedAt).toISOString() } : {}),
	...(state.error ? { error: state.error } : {}),
});

/** The service other Workers bind to (`start`, `status`; a named export, which a service binding's `entrypoint` needs) and the consumer of the processing queue (the default export). */
export class VideoProcessing extends WorkerEntrypoint<Env> {
	/**
	 * Starts a job. A request whose jobId has already been started returns that job, so a caller may send it again after a timeout.
	 * Throws if the request is invalid or its source is missing.
	 */
	async start(request: ProcessingRequest): Promise<JobSummary> {
		const spec = await resolveSpec(parseRequest(request), exists(this.env));
		if (!(await this.env.CONTENT.head(spec.sourceKey))) throw new Error(`source not found: ${spec.sourceKey}`);
		return summarise(await objectFor(this.env, spec.kind, spec.jobId).start(spec));
	}

	async status(kind: JobKind, jobId: string): Promise<JobSummary | null> {
		const state = await objectFor(this.env, kind, jobId).state();
		return state ? summarise(state) : null;
	}

	override async queue(batch: MessageBatch<unknown>): Promise<void> {
		for (const message of batch.messages) {
			let request: ProcessingRequest;
			try {
				request = parseRequest(message.body);
			} catch (error) {
				// A message that can never be valid is not retried: it would fail the same way every time.
				console.error(`dropping an invalid processing request: ${error instanceof Error ? error.message : error}`);
				message.ack();
				continue;
			}
			try {
				const job = await this.start(request);
				console.log(`${request.jobId}: ${request.kind} ${job.status}`);
				message.ack();
			} catch (error) {
				console.error(`${request.jobId}: ${error instanceof Error ? error.message : error}`);
				message.retry({ delaySeconds: 60 });
			}
		}
	}
}

export default VideoProcessing;
