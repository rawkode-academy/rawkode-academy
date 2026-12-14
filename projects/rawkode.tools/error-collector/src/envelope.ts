const limit = 65536;
export class Reject extends Error {
	constructor(
		readonly status: number,
		readonly dropped = 0,
	) {
		super();
	}
}
export async function read(request: Request) {
	if (!request.body) throw new Reject(400);
	if (Number(request.headers.get("content-length")) > limit)
		throw new Reject(413);
	const bytes = new Uint8Array(limit);
	const reader = request.body.getReader();
	let size = 0;
	while (true) {
		const { value, done } = await reader.read();
		if (done) break;
		if (size + value.length > limit) {
			void reader.cancel().catch(() => {});
			throw new Reject(413);
		}
		bytes.set(value, size);
		size += value.length;
	}
	return bytes.subarray(0, size);
}

export function parse(bytes: Uint8Array) {
	const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
	let offset = 0;
	function take(length?: number) {
		const newline = bytes.indexOf(10, offset);
		const end =
			length === undefined
				? newline < 0
					? bytes.length
					: newline
				: offset + length;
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
	const header = object(take());
	let dropped = 0;
	let event: Record<string, unknown> | undefined;
	while (offset < bytes.length) {
		const { type, length } = object(take());
		if (
			typeof type !== "string" ||
			!type ||
			offset > bytes.length ||
			(length !== undefined &&
				(typeof length !== "number" ||
					!Number.isSafeInteger(length) ||
					length < 0))
		)
			throw new Reject(400);
		const part = take(length);
		if (type !== "event") {
			if (++dropped > 15) throw new Reject(413);
			continue;
		}
		if (event) throw new Reject(400);
		event = object(part);
	}
	if (!event) throw new Reject(dropped ? 422 : 400, dropped);
	if (
		typeof header.event_id !== "string" ||
		!/^[0-9a-f]{32}$/.test(header.event_id) ||
		header.event_id !== event.event_id
	)
		throw new Reject(400);
	return { event, id: header.event_id, dropped };
}
