import { open, stat } from "node:fs/promises";

// The container's side of src/gateway.ts: how a job reads and writes the content
// bucket. Every call goes to the gateway URL (http://content.r2 in production, a
// local server in tests) and is retried, because it crosses a Worker.

const TYPES: Record<string, string> = {
	".m3u8": "application/vnd.apple.mpegurl",
	".ts": "video/mp2t",
	".mkv": "video/x-matroska",
	".mp3": "audio/mpeg",
	".json": "application/json",
};

export const contentTypeOf = (path: string): string => TYPES[path.slice(path.lastIndexOf("."))] ?? "application/octet-stream";

/** Larger files go up as a multipart upload in parts of this size (R2 wants every part but the last to be equal). */
export const PART_BYTES = 64 * 1024 ** 2;

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export interface Gateway {
	url(key: string): string;
	/** Uploads a local file. */
	putFile(key: string, path: string): Promise<void>;
	/** Copies an object to another key inside the bucket without it passing through the container. */
	copy(from: string, to: string): Promise<void>;
	/** Tells the Durable Object how the job ended. */
	finish(report: { ok: boolean; error?: string }): Promise<void>;
}

export const createGateway = (base: string, { retries = 4, backoffMs = 1000 }: { retries?: number; backoffMs?: number } = {}): Gateway => {
	const url = (key: string) => `${base}/${key.split("/").map(encodeURIComponent).join("/")}`;

	const call = async (what: string, make: () => Promise<Response>): Promise<Response> => {
		let last = "";
		for (let attempt = 0; attempt <= retries; attempt++) {
			if (attempt > 0) await sleep(backoffMs * attempt);
			try {
				const response = await make();
				if (response.ok) return response;
				last = `HTTP ${response.status} ${(await response.text()).slice(0, 200)}`;
				// A refusal or a missing object will not change on a retry.
				if (response.status >= 400 && response.status < 500 && response.status !== 429) break;
			} catch (error) {
				last = error instanceof Error ? error.message : String(error);
			}
		}
		throw new Error(`${what} failed: ${last}`);
	};

	const readSlice = async (path: string, offset: number, length: number): Promise<Buffer> => {
		const file = await open(path, "r");
		try {
			const buffer = Buffer.alloc(length);
			let filled = 0;
			while (filled < length) {
				const { bytesRead } = await file.read(buffer, filled, length - filled, offset + filled);
				if (bytesRead === 0) break;
				filled += bytesRead;
			}
			return buffer.subarray(0, filled);
		} finally {
			await file.close();
		}
	};

	return {
		url,

		async putFile(key, path) {
			const { size } = await stat(path);
			const type = contentTypeOf(path);
			if (size <= PART_BYTES) {
				const body = await readSlice(path, 0, size);
				await call(`PUT ${key}`, () => fetch(url(key), { method: "PUT", headers: { "content-type": type, "content-length": String(size) }, body: body as unknown as BodyInit }));
				return;
			}
			const started = await call(`start the upload of ${key}`, () => fetch(`${url(key)}?uploads`, { method: "POST", headers: { "content-type": type } }));
			const { uploadId } = (await started.json()) as { uploadId: string };
			try {
				const parts: { partNumber: number; etag: string }[] = [];
				for (let offset = 0, partNumber = 1; offset < size; offset += PART_BYTES, partNumber++) {
					const body = await readSlice(path, offset, Math.min(PART_BYTES, size - offset));
					const response = await call(`PUT part ${partNumber} of ${key}`, () => fetch(`${url(key)}?uploadId=${encodeURIComponent(uploadId)}&partNumber=${partNumber}`, { method: "PUT", headers: { "content-length": String(body.length) }, body: body as unknown as BodyInit }));
					parts.push((await response.json()) as { partNumber: number; etag: string });
				}
				await call(`complete the upload of ${key}`, () => fetch(`${url(key)}?uploadId=${encodeURIComponent(uploadId)}`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ parts }) }));
			} catch (error) {
				await fetch(`${url(key)}?uploadId=${encodeURIComponent(uploadId)}`, { method: "DELETE" }).catch(() => undefined);
				throw error;
			}
		},

		async copy(from, to) {
			await call(`copy ${from} to ${to}`, () => fetch(`${url(to)}?copyFrom=${encodeURIComponent(from)}`, { method: "POST" }));
		},

		async finish(report) {
			await call("report the outcome", () => fetch(`${base}/__job/finished`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(report) }));
		},
	};
};
