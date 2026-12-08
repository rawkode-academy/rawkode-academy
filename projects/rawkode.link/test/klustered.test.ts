import { describe, expect, it } from "vitest";
import worker, { withQuery } from "../src/index";

const run = async (url: string) => {
	const res = await worker.fetch(
		new Request(url),
		{ ANALYTICS: { fetch: async () => new Response("ok") } as unknown as Fetcher },
		{ waitUntil() {}, passThroughOnException() {} } as unknown as ExecutionContext,
	);
	return res.headers.get("location");
};

describe("klustered.live redirects", () => {
	it("sends schedule links to the season section and keeps the query", async () => {
		expect(await run("https://klustered.live/schedule?utm_source=x")).toBe(
			"https://rawkode.academy/shows/klustered?utm_source=x#season",
		);
		expect(await run("https://klustered.live/brackets")).toBe(
			"https://rawkode.academy/shows/klustered#season",
		);
	});
	it("keeps apply and the calendar working", async () => {
		expect(await run("https://klustered.live/apply?a=1")).toBe(
			"https://rawkode.academy/shows/klustered/apply?a=1",
		);
		expect(await run("https://klustered.live/schedule.ics")).toBe(
			"https://rawkode.academy/api/shows/klustered/schedule.ics",
		);
	});
	it("does not touch other domains", async () => {
		expect(withQuery("https://a.test/x?y=1", "?z=2")).toBe("https://a.test/x?y=1");
	});
});
