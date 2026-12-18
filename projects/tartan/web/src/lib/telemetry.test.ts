import { afterEach, describe, expect, test, vi } from "vitest";
import { createClient } from "./api.ts";
import {
	configureTelemetry,
	createTraceparent,
	generateSpanId,
	generateTraceId,
	injectTraceHeaders,
	isValidTraceparent,
	startRequestSpan,
} from "./telemetry.ts";

afterEach(() => {
	configureTelemetry({ otlpEndpoint: null });
});

describe("web telemetry", () => {
	test("generates valid W3C traceparent headers", () => {
		const traceId = generateTraceId();
		const spanId = generateSpanId();
		expect(traceId).toMatch(/^[0-9a-f]{32}$/);
		expect(spanId).toMatch(/^[0-9a-f]{16}$/);
		const tp = createTraceparent(traceId, spanId);
		expect(tp).toBe(`00-${traceId}-${spanId}-01`);
		expect(isValidTraceparent(tp)).toBe(true);
		expect(isValidTraceparent("00-00000000000000000000000000000000-1111111111111111-01")).toBe(false);
		expect(isValidTraceparent("invalid")).toBe(false);
	});

	test("injects traceparent into API requests without emitting OTLP when unconfigured", async () => {
		const calls: { url: string; headers: Record<string, string> }[] = [];
		const fetch = vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
			calls.push({ url: String(url), headers: (init?.headers ?? {}) as Record<string, string> });
			return Response.json({ anonymous: true });
		}) as unknown as typeof globalThis.fetch;

		await createClient({ fetch }).me();
		expect(calls).toHaveLength(1);
		expect(calls[0]!.url).toBe("/-/api/me");
		expect(isValidTraceparent(calls[0]!.headers.traceparent ?? "")).toBe(true);
	});

	test("preserves caller-supplied traceparent header", () => {
		const existing = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
		const headers: Record<string, string> = { traceparent: existing };
		expect(injectTraceHeaders(headers)).toBe(existing);
		expect(headers.traceparent).toBe(existing);
	});

	test("exports OTLP JSON spans when an endpoint is configured", () => {
		const exportFetch = vi.fn(async () => new Response(null, { status: 200 }));
		configureTelemetry({
			otlpEndpoint: "https://otel.example.com/",
			serviceName: "tartan-web-test",
			exportFetch: exportFetch as unknown as typeof globalThis.fetch,
		});
		const headers: Record<string, string> = {};
		const span = startRequestSpan("GET", "/-/api/me", headers);
		expect(headers.traceparent).toBe(span.traceparent);
		span.end({ status: 200 });

		expect(exportFetch).toHaveBeenCalledOnce();
		const [url, init] = exportFetch.mock.calls[0] as unknown as [string, RequestInit];
		expect(url).toBe("https://otel.example.com/v1/traces");
		const payload = JSON.parse(String(init.body));
		const exportedSpan = payload.resourceSpans[0].scopeSpans[0].spans[0];
		expect(exportedSpan.traceId).toBe(span.traceId);
		expect(exportedSpan.spanId).toBe(span.spanId);
		expect(exportedSpan.name).toBe("GET /-/api/me");
	});
});
