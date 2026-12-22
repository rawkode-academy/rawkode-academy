import { WorkerEntrypoint } from "cloudflare:workers";
import { ingest, ingestOtlp, type Env } from "./collector";

// Producers bind to this with props: { project: "<their name>" }.
export class Ingest extends WorkerEntrypoint<Env, { project?: string }> {
	fetch(request: Request) {
		return ingest(request, this.env, this.ctx.props?.project);
	}
}

// telemetry.rawkode.tools: OpenTelemetry from services outside Cloudflare.
export default {
	fetch: (request, env) => ingestOtlp(request, env),
} satisfies ExportedHandler<Env>;
