import type { BucketLike, MultipartLike, ObjectLike } from "../src/gateway.ts";

// An in-memory bucket with R2's binding semantics that matter here: ranged
// reads report the range they served, multipart parts are kept until complete.

interface Stored {
	bytes: Buffer;
	contentType?: string;
}

const collect = async (body: ReadableStream | ArrayBuffer | Uint8Array | string | Blob | null): Promise<Buffer> => {
	if (body === null) return Buffer.alloc(0);
	if (typeof body === "string") return Buffer.from(body);
	if (body instanceof ArrayBuffer) return Buffer.from(body);
	if (body instanceof Uint8Array) return Buffer.from(body);
	if (body instanceof Blob) return Buffer.from(await body.arrayBuffer());
	return Buffer.from(await new Response(body).arrayBuffer());
};

export class FakeBucket implements BucketLike {
	readonly objects = new Map<string, Stored>();
	private readonly uploads = new Map<string, { key: string; contentType?: string; parts: Map<number, Buffer> }>();
	puts = 0;

	seed(key: string, bytes: Buffer | string, contentType?: string): void {
		this.objects.set(key, { bytes: Buffer.from(bytes), ...(contentType ? { contentType } : {}) });
	}

	keys(): string[] {
		return [...this.objects.keys()].sort();
	}

	private describe(key: string, stored: Stored) {
		return { size: stored.bytes.length, etag: `etag-${key}-${stored.bytes.length}`, ...(stored.contentType ? { httpMetadata: { contentType: stored.contentType } } : {}) };
	}

	async head(key: string) {
		const stored = this.objects.get(key);
		return stored ? this.describe(key, stored) : null;
	}

	async get(key: string, options?: { range?: { offset: number; length?: number } | { suffix: number } }): Promise<ObjectLike | null> {
		const stored = this.objects.get(key);
		if (!stored) return null;
		const size = stored.bytes.length;
		let range: { offset: number; length: number } | undefined;
		if (options?.range) {
			const r = options.range;
			const offset = "suffix" in r ? Math.max(0, size - r.suffix) : r.offset;
			const length = "suffix" in r ? size - offset : Math.min(r.length ?? size - offset, size - offset);
			range = { offset, length };
		}
		const slice = range ? stored.bytes.subarray(range.offset, range.offset + range.length) : stored.bytes;
		return { ...this.describe(key, stored), body: new Response(new Uint8Array(slice)).body!, ...(range ? { range } : {}) };
	}

	async put(key: string, body: ReadableStream | ArrayBuffer | string | null, options?: { httpMetadata?: { contentType?: string } }) {
		this.puts++;
		this.objects.set(key, { bytes: await collect(body), ...(options?.httpMetadata?.contentType ? { contentType: options.httpMetadata.contentType } : {}) });
	}

	async createMultipartUpload(key: string, options?: { httpMetadata?: { contentType?: string } }): Promise<MultipartLike> {
		const uploadId = `upload-${this.uploads.size + 1}`;
		this.uploads.set(uploadId, { key, ...(options?.httpMetadata?.contentType ? { contentType: options.httpMetadata.contentType } : {}), parts: new Map() });
		return this.resumeMultipartUpload(key, uploadId);
	}

	resumeMultipartUpload(key: string, uploadId: string): MultipartLike {
		const upload = this.uploads.get(uploadId);
		return {
			uploadId,
			uploadPart: async (partNumber, body) => {
				if (!upload || upload.key !== key) throw new Error("no such upload");
				upload.parts.set(partNumber, await collect(body));
				return { partNumber, etag: `part-${partNumber}` };
			},
			complete: async (parts) => {
				if (!upload || upload.key !== key) throw new Error("no such upload");
				const bytes = Buffer.concat(parts.map((part) => upload.parts.get(part.partNumber) ?? Buffer.alloc(0)));
				this.objects.set(key, { bytes, ...(upload.contentType ? { contentType: upload.contentType } : {}) });
				this.uploads.delete(uploadId);
			},
			abort: async () => {
				this.uploads.delete(uploadId);
			},
		};
	}

	openUploads(): number {
		return this.uploads.size;
	}
}
