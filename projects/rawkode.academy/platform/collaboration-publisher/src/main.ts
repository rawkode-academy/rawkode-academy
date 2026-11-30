import { WorkflowEntrypoint, type WorkflowEvent, type WorkflowSleepDuration, type WorkflowStep, type WorkflowStepConfig } from "cloudflare:workers";
import { NonRetryableError } from "cloudflare:workflows";
import { type Bucket, type Params, type PublishEnv, type Step, type UploadResult, dispatch, publish } from "./publish.js";

export interface Env extends Omit<PublishEnv, "DRAFTS" | "CONTENT" | "YOUTUBE" | "EMAIL"> {
	DRAFTS: R2Bucket;
	CONTENT: R2Bucket;
	YOUTUBE: Service & { upload(input: unknown): Promise<UploadResult> };
	EMAIL: Service & { sendServiceEmail(options: unknown): Promise<{ success: boolean; error?: string }> };
	ANALYTICS: Service;
	PUBLISH: Workflow<Params>;
}

// R2 stores a stream only when it knows its length.
const fixedLength = (body: ReadableStream, size: number) => {
	const fixed = new FixedLengthStream(size);
	body.pipeTo(fixed.writable).catch(() => {});
	return fixed.readable;
};

const publishEnv = (env: Env): PublishEnv => ({
	...env,
	DRAFTS: env.DRAFTS as unknown as Bucket,
	CONTENT: env.CONTENT as unknown as Bucket,
	YOUTUBE: env.YOUTUBE,
	EMAIL: env.EMAIL,
});

// One approved cut's publication. Instances are named publish-<review>-<attempt>.
export class PublishReviewWorkflow extends WorkflowEntrypoint<Env, Params> {
	async run(event: WorkflowEvent<Params>, step: WorkflowStep) {
		const steps: Step = {
			do: (name, config, run) => step.do(name, config as WorkflowStepConfig, run as () => Promise<never>),
			sleep: (name, duration) => step.sleep(name, duration as WorkflowSleepDuration),
			sleepUntil: (name, at) => step.sleepUntil(name, at),
		};
		await publish(publishEnv(this.env), steps, { fail: (message) => new NonRetryableError(message), fixedLength }, event.payload);
	}
}

export default {
	async scheduled(_controller, env, ctx) {
		ctx.waitUntil(
			dispatch(env).then(
				(started) => {
					if (started.length) console.log(JSON.stringify({ operation: "dispatch", started }));
				},
				(error) => console.error(JSON.stringify({ operation: "dispatch", error: error instanceof Error ? error.message : "unknown" })),
			),
		);
	},
	async fetch() {
		return new Response("Not found", { status: 404 });
	},
} satisfies ExportedHandler<Env>;
