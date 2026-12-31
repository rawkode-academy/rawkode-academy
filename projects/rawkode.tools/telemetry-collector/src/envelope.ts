import { normalizeEventId } from "./rows";

// Sentry envelope: a JSON header line, then items. Each item is a JSON header
// line followed by a payload of `length` bytes (or up to the next newline).
// Only event (and log on private binding) items are read. Every other item
// type is counted and dropped, so traces, sessions and attachments never reach
// storage.
export const limit = 262144;
const defaultMaxDropped = 15;

export class Reject extends Error {
	constructor(
		readonly status: number,
		readonly dropped = 0,
	) {
		super();
	}
}

function concatChunks(chunks: Uint8Array[], totalSize: number): Uint8Array {
	const out = new Uint8Array(totalSize);
	let offset = 0;
	for (const chunk of chunks) {
		out.set(chunk, offset);
		offset += chunk.byteLength;
	}
	return out;
}

// Streaming byte-capped body reader. Enforces compressed and decompressed caps
// incrementally without trusting content-length as an upper bound, and preserves
// Reject(413) across workerd TransformStream -> DecompressionStream wrapping.
export async function read(
	request: Request,
	maxUnpacked = limit,
	gzip = false,
	maxCompressed = maxUnpacked,
): Promise<Uint8Array> {
	const effectiveCompressedMax = gzip ? maxCompressed : Math.min(maxUnpacked, maxCompressed);
	const rawContentLength = request.headers.get("content-length");
	if (rawContentLength !== null && Number(rawContentLength) > effectiveCompressedMax) {
		throw new Reject(413);
	}
	if (!request.body) {
		if (gzip) throw new Reject(400);
		return new Uint8Array(0);
	}
	if (!gzip) {
		const reader = request.body.getReader();
		const chunks: Uint8Array[] = [];
		let size = 0;
		try {
			while (true) {
				const { value, done } = await reader.read();
				if (done) break;
				if (size + value.byteLength > effectiveCompressedMax) {
					await reader.cancel().catch(() => {});
					throw new Reject(413);
				}
				chunks.push(value.slice());
				size += value.byteLength;
			}
		} catch (err) {
			await reader.cancel().catch(() => {});
			if (err instanceof Reject) throw err;
			throw new Reject(400);
		} finally {
			reader.releaseLock();
		}
		return concatChunks(chunks, size);
	}

	let compressedOverflow = false;
	let compressedBytes = 0;
	let unpackedBytes = 0;
	const chunks: Uint8Array[] = [];
	const counter = new TransformStream<Uint8Array, Uint8Array>({
		transform(chunk, controller) {
			compressedBytes += chunk.byteLength;
			if (compressedBytes > maxCompressed) {
				compressedOverflow = true;
				controller.error(new Reject(413));
				return;
			}
			controller.enqueue(chunk);
		},
	});
	const decompressor = new DecompressionStream("gzip");
	// Attach catch handlers to both pipes so early cancel/error produces no unhandled rejections.
	void request.body.pipeTo(counter.writable).catch(() => {});
	void counter.readable.pipeTo(decompressor.writable).catch(() => {});
	const reader = decompressor.readable.getReader();
	try {
		while (true) {
			const { value, done } = await reader.read();
			if (done) break;
			if (unpackedBytes + value.byteLength > maxUnpacked) {
				await reader.cancel().catch(() => {});
				throw new Reject(413);
			}
			chunks.push(value.slice());
			unpackedBytes += value.byteLength;
		}
	} catch (err) {
		await reader.cancel().catch(() => {});
		if (compressedOverflow) throw new Reject(413);
		if (err instanceof Reject) throw err;
		throw new Reject(400);
	} finally {
		reader.releaseLock();
	}
	if (compressedOverflow) throw new Reject(413);
	if (compressedBytes === 0) throw new Reject(400);
	return concatChunks(chunks, unpackedBytes);
}

export interface Parsed {
	events: Record<string, unknown>[];
	logs: Record<string, unknown>[];
	dropped: number;
}

export interface ParseOptions {
	allowLogs?: boolean;
	maxDropped?: number;
}

function hasOwnDefined(obj: Record<string, unknown>, key: string): boolean {
	return Object.prototype.hasOwnProperty.call(obj, key) && obj[key] !== undefined;
}

function resolveEventId(
	headerHas: boolean,
	headerId: string | null,
	payloadHas: boolean,
	payloadId: string | null,
): string {
	if (headerId && payloadId) {
		if (headerId !== payloadId) throw new Reject(400);
		return headerId;
	}
	if (headerId) {
		if (payloadHas) throw new Reject(400);
		return headerId;
	}
	if (payloadId) {
		if (headerHas) throw new Reject(400);
		return payloadId;
	}
	return "";
}

export function parse(bytes: Uint8Array, options: ParseOptions = {}): Parsed {
	const allowLogs = options.allowLogs ?? true;
	const maxDropped = options.maxDropped ?? defaultMaxDropped;
	const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
	let offset = 0;
	function take(length?: number) {
		const newline = bytes.indexOf(10, offset);
		const end =
			length === undefined ? (newline < 0 ? bytes.length : newline) : offset + length;
		if (end > bytes.length || (end < bytes.length && bytes[end] !== 10))
			throw new Reject(400);
		const part = bytes.subarray(offset, end);
		offset = end + 1;
		return part;
	}
	function object(part: Uint8Array): Record<string, unknown> {
		let value: unknown;
		try {
			value = JSON.parse(decoder.decode(part));
		} catch {
			throw new Reject(400);
		}
		if (!value || typeof value !== "object" || Array.isArray(value))
			throw new Reject(400);
		return value as Record<string, unknown>;
	}
	const header = object(take());
	const headerHasEventId = hasOwnDefined(header, "event_id");
	const headerEventId = normalizeEventId(header.event_id);
	const parsed: Parsed = { events: [], logs: [], dropped: 0 };
	while (offset < bytes.length) {
		const { type, length } = object(take());
		if (
			typeof type !== "string" ||
			!type ||
			(length !== undefined &&
				(typeof length !== "number" || !Number.isSafeInteger(length) || length < 0))
		)
			throw new Reject(400);
		const part = take(length as number | undefined);
		if (type === "event") {
			if (parsed.events.length >= 1) throw new Reject(400);
			const eventObj = object(part);
			const payloadHasEventId = hasOwnDefined(eventObj, "event_id");
			const payloadEventId = normalizeEventId(eventObj.event_id);
			const resolvedEventId = resolveEventId(
				headerHasEventId,
				headerEventId,
				payloadHasEventId,
				payloadEventId,
			);
			parsed.events.push({ ...eventObj, event_id: resolvedEventId });
		} else if (type === "log") {
			if (!allowLogs) {
				if (++parsed.dropped > maxDropped) throw new Reject(413);
				continue;
			}
			const items = object(part).items;
			if (!Array.isArray(items)) throw new Reject(400);
			for (const item of items) {
				if (item && typeof item === "object" && !Array.isArray(item))
					parsed.logs.push(item as Record<string, unknown>);
			}
		} else if (++parsed.dropped > maxDropped) {
			throw new Reject(413);
		}
	}
	if (!parsed.events.length && !parsed.logs.length)
		throw new Reject(parsed.dropped ? 422 : 400, parsed.dropped);
	return parsed;
}
