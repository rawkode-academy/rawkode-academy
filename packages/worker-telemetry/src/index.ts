import * as Sentry from "@sentry/cloudflare";
import type { ErrorEvent, ExhaustiveDataCollection, Log } from "@sentry/cloudflare";
import { normalizeDebugId, safeAttributes, scrubText, templatePath } from "./scrub";

// Needs a service binding named TELEMETRY to the collector, with the project
// name in its props:
//   { "binding": "TELEMETRY", "service": "rawkode-tools-telemetry-collector",
//     "entrypoint": "Ingest", "props": { "project": "star-catcher" } }
// and the CF_VERSION_METADATA binding, which supplies the release.
export interface TelemetryEnv {
	TELEMETRY?: Pick<Fetcher, "fetch">;
	CF_VERSION_METADATA?: { id: string };
	ENVIRONMENT?: string;
}

export interface TelemetryOptions {
	// Console levels forwarded as logs. Errors always become events when thrown.
	consoleLevels?: Array<"log" | "info" | "warn" | "error" | "debug">;
}

const maxDebugImages = 512;

// Drops everything an event carries except what the collector stores: the
// exception, a path template, the method and the trace. The collector applies
// the same rules again and rebuilds the row from an allowlist.
export function scrubEvent(event: ErrorEvent): ErrorEvent {
	const debugIdsByCodeFile = new Map<string, string>();
	const rawImages = (event as ErrorEvent & { debug_meta?: { images?: unknown } }).debug_meta?.images;
	if (Array.isArray(rawImages)) {
		for (const rawImg of rawImages.slice(0, maxDebugImages)) {
			if (!rawImg || typeof rawImg !== "object" || Array.isArray(rawImg)) continue;
			const img = rawImg as { code_file?: unknown; debug_id?: unknown };
			const debugId = normalizeDebugId(img.debug_id);
			if (debugId && typeof img.code_file === "string" && img.code_file.length > 0) {
				debugIdsByCodeFile.set(img.code_file, debugId);
			}
		}
	}
	const scrubbed: ErrorEvent = { ...event };
	delete scrubbed.user;
	delete scrubbed.server_name;
	delete scrubbed.breadcrumbs;
	delete scrubbed.extra;
	delete scrubbed.modules;
	delete scrubbed.tags;
	delete scrubbed.debug_meta;
	scrubbed.contexts = event.contexts?.trace
		? { trace: event.contexts.trace }
		: undefined;
	if (event.message) scrubbed.message = scrubText(event.message);
	if (event.request) {
		scrubbed.request = {
			method: event.request.method,
			url: templatePath(event.request.url),
		};
	}
	if (event.exception?.values) {
		scrubbed.exception = {
			values: event.exception.values.map((entry) => ({
				...entry,
				value: scrubText(entry.value),
				stacktrace: entry.stacktrace && {
					frames: entry.stacktrace.frames?.map((frame) => {
						const {
							vars: _vars,
							pre_context: _pre,
							post_context: _post,
							context_line: _line,
							debug_id: rawDebugId,
							...rest
						} = frame as typeof frame & { debug_id?: unknown };
						// Match debug_meta code_file before templating filename or clearing abs_path.
						const debugId =
							(typeof frame.abs_path === "string"
								? debugIdsByCodeFile.get(frame.abs_path)
								: undefined) ??
							(typeof frame.filename === "string"
								? debugIdsByCodeFile.get(frame.filename)
								: undefined) ??
							normalizeDebugId(rawDebugId);
						return {
							...rest,
							filename: templatePath(frame.filename ?? frame.abs_path),
							abs_path: undefined,
							...(debugId ? { debug_id: debugId } : {}),
						};
					}),
				},
			})),
		};
	}
	return scrubbed;
}

function safeLogMessage(value: unknown): string {
	if (typeof value === "string") return value;
	if (typeof value === "number" || typeof value === "boolean") return String(value);
	if (value === null || value === undefined) return "";
	try {
		return JSON.stringify(value) ?? "";
	} catch {
		return "";
	}
}

// Logs have no release or environment of their own, so they ride along as
// attributes. The collector reads them back out.
export function scrubLog(
	log: Log,
	origin: { release?: string; environment?: string } = {},
): Log {
	return {
		...log,
		message: scrubText(safeLogMessage(log.message)),
		attributes: {
			...safeAttributes(log.attributes),
			...(origin.release && { release: origin.release }),
			...(origin.environment && { environment: origin.environment }),
		},
	};
}

const noPiiDataCollection = {
	userInfo: false,
	cookies: false,
	httpHeaders: false,
	httpBodies: [],
	urlQueryParams: false,
	graphQL: { document: false, variables: false },
	genAI: { inputs: false, outputs: false },
	mcp: { inputs: false, outputs: false },
	databaseQueryData: false,
	queues: false,
	stackFrameVariables: false,
	frameContextLines: 0,
} satisfies ExhaustiveDataCollection;

export function buildTelemetryOptions(
	env: TelemetryEnv,
	options: TelemetryOptions = {},
): Sentry.CloudflareOptions | undefined {
	const binding = env.TELEMETRY;
	// Without the binding the SDK stays off, so a Worker deploys safely first.
	if (!binding) return undefined;
	const release = env.CF_VERSION_METADATA?.id;
	const environment = env.ENVIRONMENT ?? "production";
	// Omit both tracesSampleRate and tracesSampler so @sentry/cloudflare
	// inherits Cloudflare's native invocation trace_id.
	return {
		// Never contacted: the transport below sends over the binding. The path
		// is what the collector checks.
		dsn: "https://public@telemetry.invalid/1",
		transportOptions: {
			fetch: ((input: RequestInfo | URL, init?: RequestInit) =>
				binding.fetch(input, init)) as typeof fetch,
		},
		release,
		environment,
		// Each Worker invocation receives its own env.TELEMETRY service-binding
		// Fetcher plus release/environment metadata; disable cross-invocation
		// client caching so warm isolates never reuse stale closures.
		cacheClient: false,
		dataCollection: noPiiDataCollection,
		maxBreadcrumbs: 0,
		integrations: [
			Sentry.consoleLoggingIntegration({
				levels: options.consoleLevels ?? ["info", "warn", "error"],
			}),
		],
		beforeSend: scrubEvent,
		beforeSendLog: (log) => scrubLog(log, { release, environment }),
	};
}

export function withTelemetry<Env extends TelemetryEnv, T extends ExportedHandler<Env>>(
	handler: T,
	options: TelemetryOptions = {},
): T {
	return Sentry.withSentry<Env>(
		(env) => buildTelemetryOptions(env, options),
		handler as never,
	) as T;
}
