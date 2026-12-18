/**
 * Lightweight W3C Trace Context propagation and optional OTLP/HTTP JSON browser tracing for the
 * Tartan web UI.
 *
 * Every gateway API request carries a W3C `traceparent` header (`00-<traceId>-<spanId>-01`) so
 * browser interactions correlate end-to-end with gateway, actor, extension, and CI traces.
 *
 * OTLP span export is strictly opt-in: unless an OTLP endpoint is configured via
 * `configureTelemetry({ otlpEndpoint })` or `<meta name="tartan-otlp-endpoint" content="...">`,
 * zero network traffic is emitted for telemetry.
 */

export interface WebTelemetryConfig {
	/** Base OTLP/HTTP collector URL (e.g. `https://otel.example.com`). Unset disables export. */
	otlpEndpoint?: string | null;
	/** OpenTelemetry `service.name` resource attribute (defaults to `"tartan-web"`). */
	serviceName?: string;
	/** Optional custom fetch implementation for OTLP export (primarily for tests). */
	exportFetch?: typeof globalThis.fetch;
}

export interface RequestSpan {
	readonly traceId: string;
	readonly spanId: string;
	readonly traceparent: string;
	readonly startTimeUnixNano: string;
	end: (outcome: { status?: number; error?: string }) => void;
}

const TRACEPARENT_RE = /^00-([0-9a-f]{32})-([0-9a-f]{16})-([0-9a-f]{2})$/;
const ZERO_TRACE_ID = "0".repeat(32);
const ZERO_SPAN_ID = "0".repeat(16);

let activeConfig: {
	otlpEndpoint: string | null;
	serviceName: string;
	exportFetch?: typeof globalThis.fetch;
} = {
	otlpEndpoint: null,
	serviceName: "tartan-web",
};

const bytesToHex = (bytes: Uint8Array): string => {
	let out = "";
	for (const byte of bytes) {
		out += byte.toString(16).padStart(2, "0");
	}
	return out;
};

const randomNonZeroHex = (byteLength: number): string => {
	const buf = new Uint8Array(byteLength);
	for (let attempt = 0; attempt < 4; attempt++) {
		globalThis.crypto.getRandomValues(buf);
		if (buf.some((b) => b !== 0)) {
			return bytesToHex(buf);
		}
	}
	buf[byteLength - 1] = 1;
	return bytesToHex(buf);
};

/** Generates a W3C-compliant non-zero 16-byte lowercase hex trace ID. */
export const generateTraceId = (): string => randomNonZeroHex(16);

/** Generates a W3C-compliant non-zero 8-byte lowercase hex span ID. */
export const generateSpanId = (): string => randomNonZeroHex(8);

/** Validates a W3C Trace Context v00 `traceparent` header value. */
export const isValidTraceparent = (value: string): boolean => {
	const match = TRACEPARENT_RE.exec(value.trim());
	if (!match) return false;
	return match[1] !== ZERO_TRACE_ID && match[2] !== ZERO_SPAN_ID;
};

/** Builds a W3C Trace Context v00 `traceparent` string. */
export const createTraceparent = (
	traceId: string = generateTraceId(),
	spanId: string = generateSpanId(),
	sampled = true,
): string => `00-${traceId}-${spanId}-${sampled ? "01" : "00"}`;

/** Configures optional browser OTLP export; call with `{ otlpEndpoint: null }` to disable. */
export const configureTelemetry = (config: WebTelemetryConfig): void => {
	const endpoint = config.otlpEndpoint?.trim().replace(/\/+$/, "") || null;
	activeConfig = {
		otlpEndpoint: endpoint,
		serviceName: config.serviceName?.trim() || "tartan-web",
		exportFetch: config.exportFetch,
	};
};

/** Reads the configured OTLP endpoint, falling back to `<meta name="tartan-otlp-endpoint">`. */
export const resolvedOtlpEndpoint = (): string | null => {
	if (activeConfig.otlpEndpoint) return activeConfig.otlpEndpoint;
	if (typeof document !== "undefined") {
		const meta = document.querySelector<HTMLMetaElement>('meta[name="tartan-otlp-endpoint"]');
		const content = meta?.content?.trim().replace(/\/+$/, "");
		if (content) return content;
	}
	return null;
};

/** Injects a valid W3C `traceparent` header into `headers` unless one is already set. */
export const injectTraceHeaders = (
	headers: Record<string, string>,
	traceparent?: string,
): string => {
	const existing = headers.traceparent ?? headers.Traceparent;
	if (existing && isValidTraceparent(existing)) {
		return existing;
	}
	const value = traceparent && isValidTraceparent(traceparent) ? traceparent : createTraceparent();
	headers.traceparent = value;
	return value;
};

const nowUnixNano = (): string => {
	const ms = Date.now();
	return `${BigInt(Math.trunc(ms)) * 1_000_000n}`;
};

/**
 * Starts a client span for an outgoing API request, injecting its W3C `traceparent` into
 * `headers`. Calling `span.end(...)` exports the span via OTLP/HTTP JSON only when an OTLP
 * endpoint is configured.
 */
export const startRequestSpan = (
	method: string,
	path: string,
	headers: Record<string, string>,
): RequestSpan => {
	const traceId = generateTraceId();
	const spanId = generateSpanId();
	const traceparent = injectTraceHeaders(headers, createTraceparent(traceId, spanId, true));
	const startTimeUnixNano = nowUnixNano();
	let ended = false;

	return {
		traceId,
		spanId,
		traceparent,
		startTimeUnixNano,
		end: ({ status, error }) => {
			if (ended) return;
			ended = true;
			const endpoint = resolvedOtlpEndpoint();
			if (!endpoint) return;

			const attributes: { key: string; value: { stringValue?: string; intValue?: string } }[] = [
				{ key: "http.request.method", value: { stringValue: method } },
				{ key: "url.path", value: { stringValue: path } },
			];
			if (status !== undefined) {
				attributes.push({
					key: "http.response.status_code",
					value: { intValue: String(status) },
				});
			}

			const payload = {
				resourceSpans: [
					{
						resource: {
							attributes: [
								{
									key: "service.name",
									value: { stringValue: activeConfig.serviceName },
								},
							],
						},
						scopeSpans: [
							{
								scope: { name: "tartan-web" },
								spans: [
									{
										traceId,
										spanId,
										name: `${method} ${path}`,
										kind: 3, // SPAN_KIND_CLIENT
										startTimeUnixNano,
										endTimeUnixNano: nowUnixNano(),
										attributes,
										status: error
											? { code: 2, message: error }
											: status !== undefined && status >= 500
												? { code: 2, message: `HTTP ${status}` }
												: { code: 1 },
									},
								],
							},
						],
					},
				],
			};

			const exporterFetch = activeConfig.exportFetch ?? globalThis.fetch;
			if (typeof exporterFetch !== "function") return;
			void Promise.resolve(
				exporterFetch(`${endpoint}/v1/traces`, {
					method: "POST",
					headers: { "content-type": "application/json" },
					body: JSON.stringify(payload),
					keepalive: true,
				}),
			).catch(() => {
				// Telemetry export failures must never disrupt UI requests.
			});
		},
	};
};
