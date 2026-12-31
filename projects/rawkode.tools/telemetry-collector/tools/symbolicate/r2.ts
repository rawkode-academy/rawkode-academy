import { lstatSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { resolve, sep } from "node:path";
import { buildSymbolKey, type ValidatedSymbolKey } from "./keys";

export const DEFAULT_R2_ENDPOINT =
	"https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com";
export const DEFAULT_SYMBOLS_BUCKET = "rawkode-telemetry-symbols";
const DEFAULT_MAX_COMPRESSED_BYTES = 32 * 1024 * 1024;

async function cancelBody(res: Response): Promise<void> {
	await res.body?.cancel().catch(() => {});
}

function isInsideRoot(realRoot: string, target: string): boolean {
	const prefix = realRoot.endsWith(sep) ? realRoot : `${realRoot}${sep}`;
	return target.startsWith(prefix);
}

export interface R2Store {
	get(parts: ValidatedSymbolKey): Promise<Uint8Array | null>;
	put(parts: ValidatedSymbolKey, body: Uint8Array, contentType: string): Promise<void>;
}

function assertValidKey(parts: ValidatedSymbolKey): ValidatedSymbolKey {
	const check = buildSymbolKey({
		kind: parts.kind,
		project: parts.project,
		release: parts.release,
		debug_id: parts.debug_id,
	});
	if (!check.ok) {
		throw new Error(`Refusing invalid symbol key (${check.reason})`);
	}
	return check;
}

const encoder = new TextEncoder();

function toHex(bytes: ArrayBuffer | Uint8Array): string {
	const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
	return [...view].map((b) => b.toString(16).padStart(2, "0")).join("");
}

async function sha256Hex(data: string | Uint8Array): Promise<string> {
	const payload: BufferSource =
		typeof data === "string"
			? encoder.encode(data)
			: new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice();
	return toHex(await crypto.subtle.digest("SHA-256", payload));
}

async function hmacSha256(key: BufferSource, text: string): Promise<ArrayBuffer> {
	const imported = await crypto.subtle.importKey(
		"raw",
		key,
		{ name: "HMAC", hash: "SHA-256" },
		false,
		["sign"],
	);
	return crypto.subtle.sign("HMAC", imported, encoder.encode(text));
}

// RFC 3986 encoding required by AWS SigV4.
function uriEncode(value: string): string {
	return encodeURIComponent(value).replace(
		/[!'()*]/g,
		(c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`,
	);
}

function encodePath(path: string): string {
	return path.split("/").map(uriEncode).join("/");
}

function amzDate(now: Date): string {
	return now.toISOString().replace(/[-:]/g, "").replace(/\.\d{3}/, "");
}

type FetchLike = (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;

export interface SigV4R2Options {
	endpoint?: string;
	bucket?: string;
	region?: string;
	accessKeyId: string;
	secretAccessKey: string;
	fetchImpl?: FetchLike;
	now?: () => Date;
	maxBytes?: number;
}

export class SigV4R2Store implements R2Store {
	private readonly endpointUrl: URL;
	private readonly bucket: string;
	private readonly region: string;
	private readonly accessKeyId: string;
	private readonly secretAccessKey: string;
	private readonly fetchImpl: FetchLike;
	private readonly now: () => Date;
	private readonly maxBytes: number;

	constructor(options: SigV4R2Options) {
		if (!options.accessKeyId.trim() || !options.secretAccessKey.trim()) {
			throw new Error("R2 access key ID and secret access key are required");
		}
		this.endpointUrl = new URL(options.endpoint ?? DEFAULT_R2_ENDPOINT);
		if (this.endpointUrl.protocol !== "https:") {
			throw new Error("R2 endpoint must use https://");
		}
		this.bucket = options.bucket ?? DEFAULT_SYMBOLS_BUCKET;
		if (!/^[a-z0-9][a-z0-9-]{1,62}$/.test(this.bucket)) {
			throw new Error("Invalid R2 bucket name");
		}
		const maxBytes = options.maxBytes ?? DEFAULT_MAX_COMPRESSED_BYTES;
		if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0) {
			throw new Error("Invalid maxBytes limit");
		}
		this.region = options.region ?? "auto";
		this.accessKeyId = options.accessKeyId;
		this.secretAccessKey = options.secretAccessKey;
		this.fetchImpl = options.fetchImpl ?? fetch;
		this.now = options.now ?? (() => new Date());
		this.maxBytes = maxBytes;
	}

	private async signedFetch(
		method: "GET" | "PUT",
		key: string,
		body?: Uint8Array,
		extraHeaders: Record<string, string> = {},
	): Promise<Response> {
		const rawPath = `/${this.bucket}/${key}`;
		const encodedPath = encodePath(rawPath);
		const url = `${this.endpointUrl.origin}${encodedPath}`;
		const datetime = amzDate(this.now());
		const date = datetime.slice(0, 8);
		const payloadHash = await sha256Hex(body ?? new Uint8Array(0));
		const scope = `${date}/${this.region}/s3/aws4_request`;

		const headers: Record<string, string> = {
			host: this.endpointUrl.host,
			"x-amz-content-sha256": payloadHash,
			"x-amz-date": datetime,
		};
		for (const [name, value] of Object.entries(extraHeaders)) {
			headers[name.toLowerCase()] = value.trim();
		}
		const headerNames = Object.keys(headers).sort();
		const signedHeaders = headerNames.join(";");
		const canonicalHeaders = headerNames.map((n) => `${n}:${headers[n]}\n`).join("");
		const canonicalRequest = [
			method,
			encodedPath,
			"",
			canonicalHeaders,
			signedHeaders,
			payloadHash,
		].join("\n");
		const stringToSign = [
			"AWS4-HMAC-SHA256",
			datetime,
			scope,
			await sha256Hex(canonicalRequest),
		].join("\n");

		let signingKey: BufferSource = encoder.encode(`AWS4${this.secretAccessKey}`);
		for (const part of [date, this.region, "s3", "aws4_request"]) {
			signingKey = await hmacSha256(signingKey, part);
		}
		const signature = toHex(await hmacSha256(signingKey, stringToSign));

		const requestHeaders: Record<string, string> = {
			"x-amz-content-sha256": payloadHash,
			"x-amz-date": datetime,
			authorization: `AWS4-HMAC-SHA256 Credential=${this.accessKeyId}/${scope}, SignedHeaders=${signedHeaders}, Signature=${signature}`,
			...extraHeaders,
		};
		return this.fetchImpl(url, {
			method,
			headers: requestHeaders,
			body: body ? Buffer.from(body) : undefined,
			redirect: "manual",
			signal: AbortSignal.timeout(30_000),
		});
	}

	async get(parts: ValidatedSymbolKey): Promise<Uint8Array | null> {
		const valid = assertValidKey(parts);
		const res = await this.signedFetch("GET", valid.key);
		if (res.status === 404) {
			await cancelBody(res);
			return null;
		}
		if (!res.ok) {
			await cancelBody(res);
			throw new Error(`R2 GET failed for ${valid.key} with HTTP ${res.status}`);
		}
		const contentLength = res.headers.get("content-length");
		if (contentLength !== null) {
			const parsedLen = Number(contentLength);
			if (Number.isFinite(parsedLen) && parsedLen > this.maxBytes) {
				await cancelBody(res);
				throw new Error(
					`R2 GET exceeded max artifact size (${this.maxBytes} bytes) for ${valid.key}`,
				);
			}
		}
		if (!res.body) return new Uint8Array(0);
		const reader = res.body.getReader();
		const chunks: Uint8Array[] = [];
		let total = 0;
		while (true) {
			const { done, value } = await reader.read();
			if (done) break;
			if (!value) continue;
			total += value.byteLength;
			if (total > this.maxBytes) {
				await reader.cancel().catch(() => {});
				throw new Error(
					`R2 GET exceeded max artifact size (${this.maxBytes} bytes) for ${valid.key}`,
				);
			}
			chunks.push(value);
		}
		const out = new Uint8Array(total);
		let offset = 0;
		for (const chunk of chunks) {
			out.set(chunk, offset);
			offset += chunk.byteLength;
		}
		return out;
	}

	async put(parts: ValidatedSymbolKey, body: Uint8Array, contentType: string): Promise<void> {
		const valid = assertValidKey(parts);
		const res = await this.signedFetch("PUT", valid.key, body, {
			"content-type": contentType,
			"content-encoding": "gzip",
		});
		await cancelBody(res);
		if (!res.ok) {
			throw new Error(`R2 PUT failed for ${valid.key} with HTTP ${res.status}`);
		}
	}
}

export class LocalDirR2Store implements R2Store {
	private readonly root: string;

	constructor(rootDir: string) {
		this.root = resolve(rootDir);
	}

	async get(parts: ValidatedSymbolKey): Promise<Uint8Array | null> {
		const valid = assertValidKey(parts);
		let realRoot: string;
		try {
			realRoot = realpathSync(this.root);
		} catch (error) {
			if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
			throw error;
		}
		let current = realRoot;
		for (const segment of valid.key.split("/")) {
			current = resolve(current, segment);
			let stat;
			try {
				stat = lstatSync(current);
			} catch (error) {
				if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
				throw error;
			}
			if (stat.isSymbolicLink()) {
				throw new Error("Refusing symlink inside local symbol store");
			}
		}
		const realTarget = realpathSync(current);
		if (!isInsideRoot(realRoot, realTarget)) {
			throw new Error("Refusing path outside local symbol store root");
		}
		return new Uint8Array(readFileSync(realTarget));
	}

	async put(parts: ValidatedSymbolKey, body: Uint8Array, _contentType: string): Promise<void> {
		const valid = assertValidKey(parts);
		mkdirSync(this.root, { recursive: true });
		const realRoot = realpathSync(this.root);
		const segments = valid.key.split("/");
		let current = realRoot;
		for (const dirSegment of segments.slice(0, -1)) {
			current = resolve(current, dirSegment);
			let exists = false;
			try {
				const stat = lstatSync(current);
				if (stat.isSymbolicLink()) {
					throw new Error("Refusing symlink inside local symbol store");
				}
				if (!stat.isDirectory()) {
					throw new Error("Refusing non-directory segment inside local symbol store");
				}
				exists = true;
			} catch (error) {
				if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
			}
			if (!exists) mkdirSync(current);
		}
		const realParent = realpathSync(current);
		if (!isInsideRoot(realRoot, realParent)) {
			throw new Error("Refusing path outside local symbol store root");
		}
		const full = resolve(realParent, segments[segments.length - 1]!);
		try {
			const stat = lstatSync(full);
			if (stat.isSymbolicLink()) {
				throw new Error("Refusing symlink inside local symbol store");
			}
			if (stat.isDirectory()) {
				throw new Error("Refusing directory target inside local symbol store");
			}
		} catch (error) {
			if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
		}
		if (!isInsideRoot(realRoot, full)) {
			throw new Error("Refusing path outside local symbol store root");
		}
		writeFileSync(full, body);
	}
}

export class InMemoryR2Store implements R2Store {
	readonly objects = new Map<string, { body: Uint8Array; contentType: string }>();
	getCalls = 0;
	putCalls = 0;

	async get(parts: ValidatedSymbolKey): Promise<Uint8Array | null> {
		const valid = assertValidKey(parts);
		this.getCalls++;
		const entry = this.objects.get(valid.key);
		return entry ? new Uint8Array(entry.body) : null;
	}

	async put(parts: ValidatedSymbolKey, body: Uint8Array, contentType: string): Promise<void> {
		const valid = assertValidKey(parts);
		this.putCalls++;
		this.objects.set(valid.key, { body: new Uint8Array(body), contentType });
	}
}
