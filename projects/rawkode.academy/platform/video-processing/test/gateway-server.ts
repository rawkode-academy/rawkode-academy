import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { Readable } from "node:stream";
import type { Permissions } from "../src/contracts.ts";
import { handleGateway, type JobReport } from "../src/gateway.ts";
import type { FakeBucket } from "./fake-bucket.ts";

// Serves src/gateway.ts over real HTTP on localhost so the container code can be
// run against it the way it runs against content.r2.

export interface TestGateway {
	url: string;
	reports: JobReport[];
	close(): Promise<void>;
}

export const serveGateway = async (bucket: FakeBucket, permissions: Permissions): Promise<TestGateway> => {
	const reports: JobReport[] = [];
	const server: Server = createServer(async (incoming, outgoing) => {
		const headers = new Headers();
		for (const [name, value] of Object.entries(incoming.headers)) if (value !== undefined) headers.set(name, Array.isArray(value) ? value.join(", ") : value);
		const hasBody = incoming.method !== "GET" && incoming.method !== "HEAD";
		const request = new Request(`http://content.r2${incoming.url}`, { method: incoming.method, headers, ...(hasBody ? { body: Readable.toWeb(incoming) as ReadableStream, duplex: "half" } : {}) } as RequestInit);
		const response = await handleGateway(request, { bucket, permissions, finished: async (report) => void reports.push(report) });
		outgoing.writeHead(response.status, Object.fromEntries(response.headers));
		if (response.body) Readable.fromWeb(response.body as never).pipe(outgoing);
		else outgoing.end();
	}).listen(0, "127.0.0.1");
	await new Promise((resolve) => server.once("listening", resolve));
	return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, reports, close: () => new Promise((resolve) => server.close(() => resolve())) };
};
