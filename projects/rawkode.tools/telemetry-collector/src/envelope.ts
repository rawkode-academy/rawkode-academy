// Sentry envelope: a JSON header line, then items. Each item is a JSON header
// line followed by a payload of `length` bytes (or up to the next newline).
// Only event and log items are read. Every other item type is counted and
// dropped, so traces, sessions and attachments never reach storage.
export const limit = 262144;
const maxDropped = 15;

export class Reject extends Error {
	constructor(
		readonly status: number,
		readonly dropped = 0,
	) {
		super();
	}
}

export async function read(request: Request, max = limit, gzip = false) {
	if (!request.body) throw new Reject(400);
	if (Number(request.headers.get("content-length")) > max) throw new Reject(413);
	const bytes = new Uint8Array(max);
	const body: ReadableStream<Uint8Array> = gzip
		? request.body.pipeThrough(new DecompressionStream("gzip"))
		: request.body;
	const reader = body.getReader();
	let size = 0;
	while (true) {
		const { value, done } = await reader.read();
		if (done) break;
		if (size + value.length > max) {
			void reader.cancel().catch(() => {});
			throw new Reject(413);
		}
		bytes.set(value, size);
		size += value.length;
	}
	return bytes.subarray(0, size);
}

export interface Parsed {
	events: Record<string, unknown>[];
	logs: Record<string, unknown>[];
	dropped: number;
}

export function parse(bytes: Uint8Array): Parsed {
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
		const value = JSON.parse(decoder.decode(part));
		if (!value || typeof value !== "object" || Array.isArray(value))
			throw new Reject(400);
		return value;
	}
	object(take());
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
			parsed.events.push(object(part));
		} else if (type === "log") {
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
