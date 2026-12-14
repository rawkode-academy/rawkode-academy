import { createEventEnvelope, createTransport } from "@sentry/core";
import {
	exceptionType,
	mime,
	path,
	projects,
	type Project,
	validRelease,
} from "./projects";

export interface Pilot {
	ERRORS?: Pick<Fetcher, "fetch">;
	ERROR_RELEASE?: string;
}

// No global SDK state, DSN, network transport, ambient scope or instrumentation.
async function send(id: Project, env: Pilot, error: unknown) {
	const binding = env.ERRORS;
	if (!binding || !validRelease(env.ERROR_RELEASE)) return;
	const url = "https://errors.invalid" + path(id);
	const transport = createTransport(
		{ recordDroppedEvent: () => {} },
		async ({ body }) => {
			const response = await binding.fetch(url, {
				method: "POST",
				redirect: "manual",
				headers: { "content-type": mime },
				body,
			});
			return {
				statusCode: response.status,
				headers: {
					"retry-after": response.headers.get("retry-after"),
					"x-sentry-rate-limits": null,
				},
			};
		},
	);
	// Only a known handler identifier crosses the binding. Never inspect stack or message.
	await transport.send(
		createEventEnvelope({
			event_id: crypto.randomUUID().replaceAll("-", ""),
			timestamp: Date.now() / 1000,
			release: env.ERROR_RELEASE,
			level: "error",
			platform: "javascript",
			exception: {
				values: [
					{
						type: exceptionType(error instanceof Error ? error.name : null),
						stacktrace: {
							frames: [{ function: projects[id].frame, in_app: true }],
						},
					},
				],
			},
		}),
	);
}

export function capture(
	id: Project,
	env: Pilot,
	ctx: Pick<ExecutionContext, "waitUntil">,
	error: unknown,
) {
	try {
		ctx.waitUntil(send(id, env, error).catch(() => {}));
	} catch {
		/* context already closed */
	}
}

export async function observe<T>(
	id: Project,
	env: Pilot,
	ctx: Pick<ExecutionContext, "waitUntil">,
	run: () => Promise<T>,
) {
	try {
		return await run();
	} catch (error) {
		capture(id, env, ctx, error);
		throw error;
	}
}
