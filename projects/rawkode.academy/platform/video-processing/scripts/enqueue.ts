// Sends processing jobs to the queue through the Cloudflare API, for a backfill
// or a one-off. Needs CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN, which
// `cuenv exec -e production -- ...` provides.
//
//   npm run enqueue -- mp3 <videoId>...
//   npm run enqueue -- transcode <videoId>... [--format webm] [--source-key K] [--output-prefix videos/x/]
//   npm run enqueue -- mp3 <videoId> --source-key K --output-key K   (one video, explicit keys)
//
// Each message is a job with its own id, so sending it twice is two jobs; pass
// --job-id to make a retry the same job.

import { parseRequest, type ProcessingRequest } from "../src/contracts.ts";

const QUEUE = "platform-video-processing";

const args = process.argv.slice(2);
const flag = (name: string): string | undefined => {
	const at = args.indexOf(`--${name}`);
	if (at < 0) return undefined;
	const [, value] = args.splice(at, 2);
	return value;
};

const jobId = flag("job-id");
const sourceKey = flag("source-key");
const outputKey = flag("output-key");
const outputPrefix = flag("output-prefix");
const format = flag("format");
const [kind, ...videoIds] = args;
if ((kind !== "mp3" && kind !== "transcode") || videoIds.length === 0) {
	console.error("usage: enqueue (mp3|transcode) <videoId>... [--job-id id] [--source-key key] [--output-key key] [--output-prefix prefix] [--format mkv|mp4|webm]");
	process.exit(2);
}
if (videoIds.length > 1 && (jobId || sourceKey || outputKey || outputPrefix)) {
	console.error("--job-id and explicit keys are for one video");
	process.exit(2);
}

const account = process.env.CLOUDFLARE_ACCOUNT_ID;
const token = process.env.CLOUDFLARE_API_TOKEN;
if (!account || !token) {
	console.error("CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN are required");
	process.exit(2);
}

const api = async <T>(path: string, init?: RequestInit): Promise<T> => {
	const response = await fetch(`https://api.cloudflare.com/client/v4/accounts/${account}${path}`, { ...init, headers: { authorization: `Bearer ${token}`, "content-type": "application/json" } });
	const body = (await response.json()) as { success: boolean; result: T; errors?: { message: string }[] };
	if (!response.ok || !body.success) throw new Error(`${path}: ${response.status} ${body.errors?.map((e) => e.message).join("; ")}`);
	return body.result;
};

const requests: ProcessingRequest[] = videoIds.map((videoId) =>
	parseRequest({
		kind,
		jobId: jobId ?? `${kind}-${videoId}-${Date.now().toString(36)}`,
		videoId,
		...(sourceKey ? { sourceKey } : {}),
		...(outputKey ? { outputKey } : {}),
		...(outputPrefix ? { outputPrefix } : {}),
		...(format ? { sourceFormat: format } : {}),
	}),
);

const queues = await api<{ queue_id: string; queue_name: string }[]>("/queues");
const queue = queues.find((q) => q.queue_name === QUEUE);
if (!queue) throw new Error(`queue ${QUEUE} does not exist yet: it is created by the first deploy`);
for (let i = 0; i < requests.length; i += 100) {
	await api(`/queues/${queue.queue_id}/messages/batch`, { method: "POST", body: JSON.stringify({ messages: requests.slice(i, i + 100).map((body) => ({ body })) }) });
}
for (const request of requests) console.log(`queued ${request.kind} ${request.videoId} as ${request.jobId}`);
