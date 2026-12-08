// AWS Signature Version 4 query-string presigning, which R2's S3-compatible
// API accepts. A presigned URL carries its own short-lived authorisation, so
// the browser can read or write one object without the credentials.

export interface PresignInput {
	method: "GET" | "PUT" | "HEAD";
	host: string;
	/** The object's path, unencoded, starting with "/". */
	path: string;
	region: string;
	accessKeyId: string;
	secretAccessKey: string;
	expiresInSeconds: number;
	now: Date;
	/** Temporary credentials (R2 temp-access-credentials) carry a session token, signed into the URL. */
	sessionToken?: string;
	/** Headers the request must send exactly, such as content-type on an upload. */
	signedHeaders?: Record<string, string>;
}

const encoder = new TextEncoder();
const hex = (bytes: ArrayBuffer) => [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");
const sha256 = async (text: string) => hex(await crypto.subtle.digest("SHA-256", encoder.encode(text)));
const hmac = async (key: BufferSource, text: string) => {
	const imported = await crypto.subtle.importKey("raw", key, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
	return crypto.subtle.sign("HMAC", imported, encoder.encode(text));
};

/** RFC 3986 encoding, as SigV4 requires: only A-Z a-z 0-9 - _ . ~ stay as they are. */
export const uriEncode = (value: string) =>
	encodeURIComponent(value).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);

const encodePath = (path: string) => path.split("/").map(uriEncode).join("/");

// 20130524T000000Z
const amzDate = (now: Date) => now.toISOString().replace(/[-:]/g, "").replace(/\.\d{3}/, "");

export async function presign(input: PresignInput): Promise<string> {
	if (input.expiresInSeconds < 1 || input.expiresInSeconds > 604_800) throw new Error("A presigned URL lasts 1 second to 7 days");
	const datetime = amzDate(input.now);
	const date = datetime.slice(0, 8);
	const scope = `${date}/${input.region}/s3/aws4_request`;
	const headers: Record<string, string> = { host: input.host };
	for (const [name, value] of Object.entries(input.signedHeaders ?? {})) headers[name.toLowerCase()] = value.trim();
	const headerNames = Object.keys(headers).sort();
	const signedHeaders = headerNames.join(";");

	const query: [string, string][] = [
		["X-Amz-Algorithm", "AWS4-HMAC-SHA256"],
		["X-Amz-Credential", `${input.accessKeyId}/${scope}`],
		["X-Amz-Date", datetime],
		["X-Amz-Expires", String(input.expiresInSeconds)],
		["X-Amz-SignedHeaders", signedHeaders],
	];
	if (input.sessionToken) query.push(["X-Amz-Security-Token", input.sessionToken]);
	const canonicalQuery = query
		.map(([k, v]) => [uriEncode(k), uriEncode(v)] as const)
		.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
		.map(([k, v]) => `${k}=${v}`)
		.join("&");
	const canonicalRequest = [
		input.method,
		encodePath(input.path),
		canonicalQuery,
		headerNames.map((name) => `${name}:${headers[name]}\n`).join(""),
		signedHeaders,
		"UNSIGNED-PAYLOAD",
	].join("\n");
	const stringToSign = ["AWS4-HMAC-SHA256", datetime, scope, await sha256(canonicalRequest)].join("\n");

	let key: BufferSource = encoder.encode(`AWS4${input.secretAccessKey}`);
	for (const part of [date, input.region, "s3", "aws4_request"]) key = await hmac(key, part);
	const signature = hex(await hmac(key, stringToSign));

	return `https://${input.host}${encodePath(input.path)}?${canonicalQuery}&X-Amz-Signature=${signature}`;
}
