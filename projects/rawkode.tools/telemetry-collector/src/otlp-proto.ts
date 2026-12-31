import { Reject } from "./envelope";

// Zero-dependency, static, zero-eval proto3 wire decoder for OTLP
// ExportTraceServiceRequest and ExportMetricsServiceRequest.
//
// Emits canonical OTLP/JSON objects with decimal strings for all 64-bit integer
// fields (intValue, asInt, count, bucketCounts, timestamps) and omits empty
// point.attributes so metric point_id matches OTLP/JSON across transports.

const maxNestingDepth = 16;
const maxRepeatedNumbers = 128;
const maxAttrsPerMessage = 512;
const maxEventsPerSpan = 128;
const maxContainerValues = 512;
const minEntriesBudget = 4_096;
const entriesHeadroom = 1_024;
const maxEntriesBudget = 65_536;
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

interface Budget {
	seen: number;
	max: number;
	entries: number;
	maxEntries: number;
}

function makeBudget(maxItems: number): Budget {
	return {
		seen: 0,
		max: maxItems,
		entries: 0,
		maxEntries: Math.min(
			maxEntriesBudget,
			Math.max(minEntriesBudget, maxItems * 32 + entriesHeadroom),
		),
	};
}

function chargeEntry(budget: Budget): void {
	if (++budget.entries > budget.maxEntries) throw new Reject(413);
}
const hexDigits = "0123456789abcdef";
const b64Alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

function toHex(bytes: Uint8Array): string {
	let out = "";
	for (let i = 0; i < bytes.byteLength; i++) {
		const b = bytes[i]!;
		out += hexDigits[b >>> 4]! + hexDigits[b & 0x0f]!;
	}
	return out;
}

function toBase64(bytes: Uint8Array): string {
	let out = "";
	const len = bytes.byteLength;
	for (let i = 0; i < len; i += 3) {
		const b0 = bytes[i]!;
		const b1 = i + 1 < len ? bytes[i + 1]! : 0;
		const b2 = i + 2 < len ? bytes[i + 2]! : 0;
		const triplet = (b0 << 16) | (b1 << 8) | b2;
		out += b64Alphabet[(triplet >>> 18) & 0x3f]!;
		out += b64Alphabet[(triplet >>> 12) & 0x3f]!;
		out += i + 1 < len ? b64Alphabet[(triplet >>> 6) & 0x3f]! : "=";
		out += i + 2 < len ? b64Alphabet[triplet & 0x3f]! : "=";
	}
	return out;
}

interface Range {
	start: number;
	end: number;
}

class Reader {
	pos: number;
	readonly view: DataView;

	constructor(
		readonly bytes: Uint8Array,
		readonly end: number,
		start = 0,
	) {
		this.pos = start;
		this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
	}

	readVarint64(): bigint {
		let result = 0n;
		for (let i = 0; i < 10; i++) {
			if (this.pos >= this.end) throw new Reject(400);
			const byte = this.bytes[this.pos++]!;
			// On the 10th byte, only bit 63 (0x01) is valid for a 64-bit varint.
			if (i === 9 && byte > 0x01) throw new Reject(400);
			result |= BigInt(byte & 0x7f) << BigInt(i * 7);
			if ((byte & 0x80) === 0) return result;
		}
		throw new Reject(400);
	}

	readTag(): { fieldNumber: number; wireType: number } {
		const tag = this.readVarint64();
		if (tag === 0n) throw new Reject(400);
		const wireType = Number(tag & 0x7n);
		const fieldNumberBig = tag >> 3n;
		if (fieldNumberBig === 0n || fieldNumberBig > 0x1fffffffn) throw new Reject(400);
		if (wireType !== 0 && wireType !== 1 && wireType !== 2 && wireType !== 5) {
			throw new Reject(400);
		}
		return { fieldNumber: Number(fieldNumberBig), wireType };
	}

	readLength(): number {
		const len = this.readVarint64();
		if (len > BigInt(this.end - this.pos)) throw new Reject(400);
		return Number(len);
	}

	readRange(): Range {
		const len = this.readLength();
		const start = this.pos;
		const end = start + len;
		this.pos = end;
		return { start, end };
	}

	readBytes(): Uint8Array {
		const range = this.readRange();
		return this.bytes.subarray(range.start, range.end);
	}

	readString(): string {
		try {
			return utf8.decode(this.readBytes());
		} catch {
			throw new Reject(400);
		}
	}

	readFixed64(): bigint {
		if (this.end - this.pos < 8) throw new Reject(400);
		const val = this.view.getBigUint64(this.pos, true);
		this.pos += 8;
		return val;
	}

	readSfixed64(): bigint {
		if (this.end - this.pos < 8) throw new Reject(400);
		const val = this.view.getBigInt64(this.pos, true);
		this.pos += 8;
		return val;
	}

	readDouble(): number {
		if (this.end - this.pos < 8) throw new Reject(400);
		const val = this.view.getFloat64(this.pos, true);
		this.pos += 8;
		return val;
	}

	skipField(wireType: number): void {
		switch (wireType) {
			case 0:
				this.readVarint64();
				return;
			case 1:
				if (this.end - this.pos < 8) throw new Reject(400);
				this.pos += 8;
				return;
			case 2:
				this.readRange();
				return;
			case 5:
				if (this.end - this.pos < 4) throw new Reject(400);
				this.pos += 4;
				return;
			default:
				throw new Reject(400);
		}
	}
}

function expectWire(wireType: number, expected: number): void {
	if (wireType !== expected) throw new Reject(400);
}

function enterDepth(depth: number): number {
	const next = depth + 1;
	if (next > maxNestingDepth) throw new Reject(400);
	return next;
}

type Obj = Record<string, unknown>;

function decodeArrayValue(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
	target: Obj,
): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const values = Array.isArray(target.values) ? (target.values as Obj[]) : [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			if (values.length >= maxContainerValues) throw new Reject(413);
			chargeEntry(budget);
			const item: Obj = {};
			decodeAnyValue(bytes, r.readRange(), d, budget, item);
			values.push(item);
		} else {
			r.skipField(wireType);
		}
	}
	target.values = values;
}

function decodeKeyValueList(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
	target: Obj,
): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const values = Array.isArray(target.values) ? (target.values as Obj[]) : [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			if (values.length >= maxContainerValues) throw new Reject(413);
			chargeEntry(budget);
			values.push(decodeKeyValue(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	target.values = values;
}

function clearOtherAnyValues(target: Obj, keep: string): void {
	for (const key of Object.keys(target)) {
		if (key !== keep) delete target[key];
	}
}

function decodeAnyValue(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
	target: Obj,
): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		switch (fieldNumber) {
			case 1:
				expectWire(wireType, 2);
				clearOtherAnyValues(target, "stringValue");
				target.stringValue = r.readString();
				break;
			case 2:
				expectWire(wireType, 0);
				clearOtherAnyValues(target, "boolValue");
				target.boolValue = r.readVarint64() !== 0n;
				break;
			case 3:
				expectWire(wireType, 0);
				clearOtherAnyValues(target, "intValue");
				target.intValue = BigInt.asIntN(64, r.readVarint64()).toString();
				break;
			case 4:
				expectWire(wireType, 1);
				clearOtherAnyValues(target, "doubleValue");
				target.doubleValue = r.readDouble();
				break;
			case 5: {
				expectWire(wireType, 2);
				chargeEntry(budget);
				const prev =
					target.arrayValue && typeof target.arrayValue === "object"
						? (target.arrayValue as Obj)
						: {};
				clearOtherAnyValues(target, "arrayValue");
				decodeArrayValue(bytes, r.readRange(), d, budget, prev);
				target.arrayValue = prev;
				break;
			}
			case 6: {
				expectWire(wireType, 2);
				chargeEntry(budget);
				const prev =
					target.kvlistValue && typeof target.kvlistValue === "object"
						? (target.kvlistValue as Obj)
						: {};
				clearOtherAnyValues(target, "kvlistValue");
				decodeKeyValueList(bytes, r.readRange(), d, budget, prev);
				target.kvlistValue = prev;
				break;
			}
			case 7:
				expectWire(wireType, 2);
				clearOtherAnyValues(target, "bytesValue");
				target.bytesValue = toBase64(r.readBytes());
				break;
			default:
				r.skipField(wireType);
		}
	}
}

function decodeKeyValue(bytes: Uint8Array, range: Range, depth: number, budget: Budget): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	let key = "";
	const value: Obj = {};
	let hasValue = false;
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			key = r.readString();
		} else if (fieldNumber === 2) {
			expectWire(wireType, 2);
			if (hasValue) chargeEntry(budget);
			hasValue = true;
			decodeAnyValue(bytes, r.readRange(), d, budget, value);
		} else {
			r.skipField(wireType);
		}
	}
	return hasValue ? { key, value } : { key, value: {} };
}

function decodeResource(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
	target: Obj,
): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const attributes = Array.isArray(target.attributes) ? (target.attributes as Obj[]) : [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			if (attributes.length >= maxAttrsPerMessage) throw new Reject(413);
			chargeEntry(budget);
			attributes.push(decodeKeyValue(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	if (attributes.length > 0) target.attributes = attributes;
}

function decodeScope(bytes: Uint8Array, range: Range, depth: number, target: Obj): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			target.name = r.readString();
		} else {
			r.skipField(wireType);
		}
	}
}

function decodeStatus(bytes: Uint8Array, range: Range, depth: number, target: Obj): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 2) {
			expectWire(wireType, 2);
			target.message = r.readString();
		} else if (fieldNumber === 3) {
			expectWire(wireType, 0);
			target.code = Number(r.readVarint64());
		} else {
			r.skipField(wireType);
		}
	}
}

function decodeSpanEvent(bytes: Uint8Array, range: Range, depth: number, budget: Budget): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const out: Obj = {};
	const attributes: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 1);
			out.timeUnixNano = r.readFixed64().toString();
		} else if (fieldNumber === 2) {
			expectWire(wireType, 2);
			out.name = r.readString();
		} else if (fieldNumber === 3) {
			expectWire(wireType, 2);
			if (attributes.length >= maxAttrsPerMessage) throw new Reject(413);
			chargeEntry(budget);
			attributes.push(decodeKeyValue(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	if (attributes.length > 0) out.attributes = attributes;
	return out;
}

function decodeSpan(bytes: Uint8Array, range: Range, depth: number, budget: Budget): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const out: Obj = {};
	const attributes: Obj[] = [];
	const events: Obj[] = [];
	let status: Obj | undefined;
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		switch (fieldNumber) {
			case 1:
				expectWire(wireType, 2);
				out.traceId = toHex(r.readBytes());
				break;
			case 2:
				expectWire(wireType, 2);
				out.spanId = toHex(r.readBytes());
				break;
			case 4:
				expectWire(wireType, 2);
				out.parentSpanId = toHex(r.readBytes());
				break;
			case 5:
				expectWire(wireType, 2);
				out.name = r.readString();
				break;
			case 6:
				expectWire(wireType, 0);
				out.kind = Number(r.readVarint64());
				break;
			case 7:
				expectWire(wireType, 1);
				out.startTimeUnixNano = r.readFixed64().toString();
				break;
			case 8:
				expectWire(wireType, 1);
				out.endTimeUnixNano = r.readFixed64().toString();
				break;
			case 9:
				expectWire(wireType, 2);
				if (attributes.length >= maxAttrsPerMessage) throw new Reject(413);
				chargeEntry(budget);
				attributes.push(decodeKeyValue(bytes, r.readRange(), d, budget));
				break;
			case 11:
				expectWire(wireType, 2);
				if (events.length >= maxEventsPerSpan) throw new Reject(413);
				chargeEntry(budget);
				events.push(decodeSpanEvent(bytes, r.readRange(), d, budget));
				break;
			case 15:
				expectWire(wireType, 2);
				if (status) chargeEntry(budget);
				status = status ?? {};
				decodeStatus(bytes, r.readRange(), d, status);
				break;
			default:
				r.skipField(wireType);
		}
	}
	if (attributes.length > 0) out.attributes = attributes;
	if (events.length > 0) out.events = events;
	if (status) out.status = status;
	return out;
}

function decodeScopeSpans(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	let scope: Obj | undefined;
	const spans: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			scope = scope ?? {};
			decodeScope(bytes, r.readRange(), d, scope);
		} else if (fieldNumber === 2) {
			expectWire(wireType, 2);
			if (++budget.seen > budget.max) throw new Reject(413);
			spans.push(decodeSpan(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	return { ...(scope ? { scope } : {}), spans };
}

function decodeResourceSpans(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	let resource: Obj | undefined;
	const scopeSpans: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			resource = resource ?? {};
			decodeResource(bytes, r.readRange(), d, budget, resource);
		} else if (fieldNumber === 2) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			scopeSpans.push(decodeScopeSpans(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	return { ...(resource ? { resource } : {}), scopeSpans };
}

export function decodeOtlpTracesProto(bytes: Uint8Array, maxSpans: number): Obj {
	const r = new Reader(bytes, bytes.byteLength, 0);
	const budget = makeBudget(maxSpans);
	const resourceSpans: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			resourceSpans.push(decodeResourceSpans(bytes, r.readRange(), 0, budget));
		} else {
			r.skipField(wireType);
		}
	}
	return { resourceSpans };
}

function decodeNumberDataPoint(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const out: Obj = {};
	const attributes: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		switch (fieldNumber) {
			case 2:
				expectWire(wireType, 1);
				out.startTimeUnixNano = r.readFixed64().toString();
				break;
			case 3:
				expectWire(wireType, 1);
				out.timeUnixNano = r.readFixed64().toString();
				break;
			case 4:
				expectWire(wireType, 1);
				delete out.asInt;
				out.asDouble = r.readDouble();
				break;
			case 6:
				expectWire(wireType, 1);
				delete out.asDouble;
				out.asInt = r.readSfixed64().toString();
				break;
			case 7:
				expectWire(wireType, 2);
				if (attributes.length >= maxAttrsPerMessage) throw new Reject(413);
				chargeEntry(budget);
				attributes.push(decodeKeyValue(bytes, r.readRange(), d, budget));
				break;
			default:
				r.skipField(wireType);
		}
	}
	// Omit empty attributes so JSON and protobuf point_id hashes agree.
	if (attributes.length > 0) out.attributes = attributes;
	return out;
}

function decodeHistogramDataPoint(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const out: Obj = { count: "0" };
	const attributes: Obj[] = [];
	const bucketCounts: string[] = [];
	const explicitBounds: number[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		switch (fieldNumber) {
			case 2:
				expectWire(wireType, 1);
				out.startTimeUnixNano = r.readFixed64().toString();
				break;
			case 3:
				expectWire(wireType, 1);
				out.timeUnixNano = r.readFixed64().toString();
				break;
			case 4:
				expectWire(wireType, 1);
				out.count = r.readFixed64().toString();
				break;
			case 5:
				expectWire(wireType, 1);
				out.sum = r.readDouble();
				break;
			case 6:
				if (wireType === 2) {
					const packed = r.readRange();
					if ((packed.end - packed.start) % 8 !== 0) throw new Reject(400);
					for (
						let off = packed.start;
						off < packed.end && bucketCounts.length < maxRepeatedNumbers;
						off += 8
					) {
						bucketCounts.push(r.view.getBigUint64(off, true).toString());
					}
				} else if (wireType === 1) {
					const val = r.readFixed64();
					if (bucketCounts.length < maxRepeatedNumbers) bucketCounts.push(val.toString());
				} else {
					throw new Reject(400);
				}
				break;
			case 7:
				if (wireType === 2) {
					const packed = r.readRange();
					if ((packed.end - packed.start) % 8 !== 0) throw new Reject(400);
					for (
						let off = packed.start;
						off < packed.end && explicitBounds.length < maxRepeatedNumbers;
						off += 8
					) {
						explicitBounds.push(r.view.getFloat64(off, true));
					}
				} else if (wireType === 1) {
					const val = r.readDouble();
					if (explicitBounds.length < maxRepeatedNumbers) explicitBounds.push(val);
				} else {
					throw new Reject(400);
				}
				break;
			case 9:
				expectWire(wireType, 2);
				if (attributes.length >= maxAttrsPerMessage) throw new Reject(413);
				chargeEntry(budget);
				attributes.push(decodeKeyValue(bytes, r.readRange(), d, budget));
				break;
			case 11:
				expectWire(wireType, 1);
				out.min = r.readDouble();
				break;
			case 12:
				expectWire(wireType, 1);
				out.max = r.readDouble();
				break;
			default:
				r.skipField(wireType);
		}
	}
	if (bucketCounts.length > 0) out.bucketCounts = bucketCounts;
	if (explicitBounds.length > 0) out.explicitBounds = explicitBounds;
	if (attributes.length > 0) out.attributes = attributes;
	return out;
}

function decodeGauge(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
	target: Obj,
): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const dataPoints = Array.isArray(target.dataPoints) ? (target.dataPoints as Obj[]) : [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			if (++budget.seen > budget.max) throw new Reject(413);
			dataPoints.push(decodeNumberDataPoint(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	target.dataPoints = dataPoints;
}

function decodeSum(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
	target: Obj,
): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const dataPoints = Array.isArray(target.dataPoints) ? (target.dataPoints as Obj[]) : [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			if (++budget.seen > budget.max) throw new Reject(413);
			dataPoints.push(decodeNumberDataPoint(bytes, r.readRange(), d, budget));
		} else if (fieldNumber === 2) {
			expectWire(wireType, 0);
			target.aggregationTemporality = Number(r.readVarint64());
		} else if (fieldNumber === 3) {
			expectWire(wireType, 0);
			target.isMonotonic = r.readVarint64() !== 0n;
		} else {
			r.skipField(wireType);
		}
	}
	target.dataPoints = dataPoints;
}

function decodeHistogram(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
	target: Obj,
): void {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const dataPoints = Array.isArray(target.dataPoints) ? (target.dataPoints as Obj[]) : [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			if (++budget.seen > budget.max) throw new Reject(413);
			dataPoints.push(decodeHistogramDataPoint(bytes, r.readRange(), d, budget));
		} else if (fieldNumber === 2) {
			expectWire(wireType, 0);
			target.aggregationTemporality = Number(r.readVarint64());
		} else {
			r.skipField(wireType);
		}
	}
	target.dataPoints = dataPoints;
}

function decodeMetric(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	const out: Obj = {};
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		switch (fieldNumber) {
			case 1:
				expectWire(wireType, 2);
				out.name = r.readString();
				break;
			case 3:
				expectWire(wireType, 2);
				out.unit = r.readString();
				break;
			case 5: {
				expectWire(wireType, 2);
				chargeEntry(budget);
				const prev = out.gauge && typeof out.gauge === "object" ? (out.gauge as Obj) : {};
				delete out.sum;
				delete out.histogram;
				decodeGauge(bytes, r.readRange(), d, budget, prev);
				out.gauge = prev;
				break;
			}
			case 7: {
				expectWire(wireType, 2);
				chargeEntry(budget);
				const prev = out.sum && typeof out.sum === "object" ? (out.sum as Obj) : {};
				delete out.gauge;
				delete out.histogram;
				decodeSum(bytes, r.readRange(), d, budget, prev);
				out.sum = prev;
				break;
			}
			case 9: {
				expectWire(wireType, 2);
				chargeEntry(budget);
				const prev =
					out.histogram && typeof out.histogram === "object" ? (out.histogram as Obj) : {};
				delete out.gauge;
				delete out.sum;
				decodeHistogram(bytes, r.readRange(), d, budget, prev);
				out.histogram = prev;
				break;
			}
			case 10:
			case 11:
				expectWire(wireType, 2);
				chargeEntry(budget);
				delete out.gauge;
				delete out.sum;
				delete out.histogram;
				r.skipField(wireType);
				break;
			default:
				r.skipField(wireType);
		}
	}
	return out;
}

function decodeScopeMetrics(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	let scope: Obj | undefined;
	const metrics: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			scope = scope ?? {};
			decodeScope(bytes, r.readRange(), d, scope);
		} else if (fieldNumber === 2) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			metrics.push(decodeMetric(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	return { ...(scope ? { scope } : {}), metrics };
}

function decodeResourceMetrics(
	bytes: Uint8Array,
	range: Range,
	depth: number,
	budget: Budget,
): Obj {
	const d = enterDepth(depth);
	const r = new Reader(bytes, range.end, range.start);
	let resource: Obj | undefined;
	const scopeMetrics: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			resource = resource ?? {};
			decodeResource(bytes, r.readRange(), d, budget, resource);
		} else if (fieldNumber === 2) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			scopeMetrics.push(decodeScopeMetrics(bytes, r.readRange(), d, budget));
		} else {
			r.skipField(wireType);
		}
	}
	return { ...(resource ? { resource } : {}), scopeMetrics };
}

export function decodeOtlpMetricsProto(bytes: Uint8Array, maxPoints: number): Obj {
	const r = new Reader(bytes, bytes.byteLength, 0);
	const budget = makeBudget(maxPoints);
	const resourceMetrics: Obj[] = [];
	while (r.pos < r.end) {
		const { fieldNumber, wireType } = r.readTag();
		if (fieldNumber === 1) {
			expectWire(wireType, 2);
			chargeEntry(budget);
			resourceMetrics.push(decodeResourceMetrics(bytes, r.readRange(), 0, budget));
		} else {
			r.skipField(wireType);
		}
	}
	return { resourceMetrics };
}
