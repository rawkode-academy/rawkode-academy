import { canRead, canWrite, isSafeKey, type Permissions } from "./contracts.ts";

// The container has no bucket credentials and no network. Everything it reads
// or writes goes to the virtual host content.r2, which the Durable Object that
// owns the container routes here (worker.ts: interceptOutboundHttp). This
// handler runs in the Worker, where the bucket binding is, and checks every
// request against what the job is allowed to touch.
//
//   GET|HEAD /<key>                          read an object (Range supported)
//   PUT      /<key>                          write an object (Content-Length required)
//   POST     /<key>?uploads                  start a multipart upload   -> { uploadId }
//   PUT      /<key>?uploadId=&partNumber=    upload one part            -> { partNumber, etag }
//   POST     /<key>?uploadId=                complete it; body { parts: [{ partNumber, etag }] }
//   DELETE   /<key>?uploadId=                abort it
//   POST     /<key>?copyFrom=<key>           copy an object inside the bucket
//   POST     /__job/finished                 the job's outcome; body { ok, error? }

export interface ObjectLike {
	size: number;
	etag: string;
	httpEtag?: string;
	httpMetadata?: { contentType?: string };
	body: ReadableStream;
	range?: { offset: number; length: number };
}

export type HeadLike = Omit<ObjectLike, "body">;

export interface MultipartLike {
	uploadId: string;
	uploadPart(partNumber: number, body: ReadableStream | ArrayBuffer | Uint8Array | string | Blob): Promise<{ partNumber: number; etag: string }>;
	complete(parts: { partNumber: number; etag: string }[]): Promise<unknown>;
	abort(): Promise<void>;
}

export interface BucketLike {
	head(key: string): Promise<HeadLike | null>;
	get(key: string, options?: { range?: { offset: number; length?: number } | { suffix: number } }): Promise<ObjectLike | null>;
	put(key: string, body: ReadableStream | ArrayBuffer | string | null, options?: { httpMetadata?: { contentType?: string } }): Promise<unknown>;
	createMultipartUpload(key: string, options?: { httpMetadata?: { contentType?: string } }): Promise<MultipartLike>;
	resumeMultipartUpload(key: string, uploadId: string): MultipartLike;
}

export interface JobReport {
	ok: boolean;
	error?: string;
}

export interface GatewayDeps {
	bucket: BucketLike;
	permissions: Permissions;
	/** Called when the job reports its outcome. */
	finished(report: JobReport): Promise<void>;
}

/** The largest object a single put may carry; R2 allows 5 GiB, this stays under it. Larger writes use a multipart upload. */
export const MAX_SINGLE_PUT = 4 * 1024 ** 3;

/** The size of each part of a server-side copy. */
const COPY_PART_BYTES = 256 * 1024 ** 2;

const text = (status: number, message: string): Response => new Response(message, { status, headers: { "content-type": "text/plain" } });
const json = (value: unknown, status = 200): Response => new Response(JSON.stringify(value), { status, headers: { "content-type": "application/json" } });

const parseRange = (header: string | null): { offset: number; length?: number } | { suffix: number } | null | "invalid" => {
	if (!header) return null;
	const match = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
	if (!match || (!match[1] && !match[2])) return "invalid";
	if (!match[1]) return { suffix: Number(match[2]) };
	const offset = Number(match[1]);
	if (!match[2]) return { offset };
	const end = Number(match[2]);
	return end < offset ? "invalid" : { offset, length: end - offset + 1 };
};

const objectHeaders = (object: HeadLike): Headers => {
	const headers = new Headers({ "accept-ranges": "bytes", etag: object.httpEtag ?? `"${object.etag}"` });
	if (object.httpMetadata?.contentType) headers.set("content-type", object.httpMetadata.contentType);
	return headers;
};

const read = async (request: Request, key: string, deps: GatewayDeps): Promise<Response> => {
	if (!canRead(deps.permissions, key)) return text(403, `not allowed to read ${key}`);
	if (request.method === "HEAD") {
		const head = await deps.bucket.head(key);
		if (!head) return text(404, "not found");
		const headers = objectHeaders(head);
		headers.set("content-length", String(head.size));
		return new Response(null, { status: 200, headers });
	}
	const range = parseRange(request.headers.get("range"));
	if (range === "invalid") return text(416, "unsatisfiable range");
	const object = await deps.bucket.get(key, range ? { range } : undefined);
	if (!object) return text(404, "not found");
	const headers = objectHeaders(object);
	if (range && object.range) {
		const { offset, length } = object.range;
		headers.set("content-range", `bytes ${offset}-${offset + length - 1}/${object.size}`);
		headers.set("content-length", String(length));
		return new Response(object.body, { status: 206, headers });
	}
	headers.set("content-length", String(object.size));
	return new Response(object.body, { status: 200, headers });
};

const copy = async (key: string, from: string, deps: GatewayDeps): Promise<Response> => {
	if (!canRead(deps.permissions, from)) return text(403, `not allowed to read ${from}`);
	const source = await deps.bucket.head(from);
	if (!source) return text(404, `${from} not found`);
	const contentType = source.httpMetadata?.contentType;
	const options = contentType ? { httpMetadata: { contentType } } : undefined;
	if (source.size <= MAX_SINGLE_PUT) {
		const object = await deps.bucket.get(from);
		if (!object) return text(404, `${from} not found`);
		await deps.bucket.put(key, object.body, options);
		return json({ key, size: source.size });
	}
	const upload = await deps.bucket.createMultipartUpload(key, options);
	try {
		const parts: { partNumber: number; etag: string }[] = [];
		for (let offset = 0, number = 1; offset < source.size; offset += COPY_PART_BYTES, number++) {
			const length = Math.min(COPY_PART_BYTES, source.size - offset);
			const part = await deps.bucket.get(from, { range: { offset, length } });
			if (!part) throw new Error(`${from} disappeared during the copy`);
			parts.push(await upload.uploadPart(number, part.body));
		}
		await upload.complete(parts);
	} catch (error) {
		await upload.abort().catch(() => undefined);
		throw error;
	}
	return json({ key, size: source.size });
};

const write = async (request: Request, key: string, deps: GatewayDeps): Promise<Response> => {
	if (!canWrite(deps.permissions, key)) return text(403, `not allowed to write ${key}`);
	const url = new URL(request.url);
	const contentType = request.headers.get("content-type") ?? undefined;
	const options = contentType ? { httpMetadata: { contentType } } : undefined;

	if (request.method === "PUT") {
		const length = Number(request.headers.get("content-length"));
		const uploadId = url.searchParams.get("uploadId");
		if (uploadId) {
			const partNumber = Number(url.searchParams.get("partNumber"));
			if (!Number.isInteger(partNumber) || partNumber < 1 || partNumber > 10_000) return text(400, "partNumber must be 1-10000");
			if (!request.body) return text(400, "a part needs a body");
			return json(await deps.bucket.resumeMultipartUpload(key, uploadId).uploadPart(partNumber, request.body));
		}
		if (!Number.isFinite(length) || !request.headers.has("content-length")) return text(411, "Content-Length is required");
		if (length > MAX_SINGLE_PUT) return text(413, "too large for one PUT: use a multipart upload");
		await deps.bucket.put(key, length === 0 ? "" : request.body, options);
		return json({ key, size: length });
	}

	if (request.method === "POST") {
		const from = url.searchParams.get("copyFrom");
		if (from) return copy(key, from, deps);
		if (url.searchParams.has("uploads")) {
			const upload = await deps.bucket.createMultipartUpload(key, options);
			return json({ uploadId: upload.uploadId });
		}
		const uploadId = url.searchParams.get("uploadId");
		if (uploadId) {
			const body = (await request.json().catch(() => null)) as { parts?: { partNumber: number; etag: string }[] } | null;
			if (!body?.parts?.length) return text(400, "complete needs { parts: [{ partNumber, etag }] }");
			await deps.bucket.resumeMultipartUpload(key, uploadId).complete(body.parts);
			return json({ key });
		}
		return text(400, "unsupported POST");
	}

	if (request.method === "DELETE") {
		const uploadId = url.searchParams.get("uploadId");
		if (!uploadId) return text(400, "DELETE aborts a multipart upload: uploadId is required");
		await deps.bucket.resumeMultipartUpload(key, uploadId).abort();
		return json({ key });
	}

	return text(405, "method not allowed");
};

export const handleGateway = async (request: Request, deps: GatewayDeps): Promise<Response> => {
	const url = new URL(request.url);
	if (request.method === "POST" && url.pathname === "/__job/finished") {
		const report = (await request.json().catch(() => null)) as JobReport | null;
		if (!report || typeof report.ok !== "boolean") return text(400, "finished needs { ok, error? }");
		await deps.finished({ ok: report.ok, ...(report.error ? { error: String(report.error).slice(0, 6000) } : {}) });
		return json({ received: true });
	}
	let key: string;
	try {
		key = decodeURIComponent(url.pathname.slice(1));
	} catch {
		return text(400, "bad key encoding");
	}
	if (!isSafeKey(key)) return text(400, "not a safe object key");
	try {
		if (request.method === "GET" || request.method === "HEAD") return await read(request, key, deps);
		return await write(request, key, deps);
	} catch (error) {
		console.error(`gateway ${request.method} ${key}: ${error instanceof Error ? error.message : error}`);
		return text(502, "bucket error");
	}
};
