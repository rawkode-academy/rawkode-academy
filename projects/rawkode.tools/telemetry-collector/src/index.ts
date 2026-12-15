import { WorkerEntrypoint } from "cloudflare:workers";
import { ingest, type Env } from "./collector";

// Producers bind to this with props: { project: "<their name>" }.
export class Ingest extends WorkerEntrypoint<Env, { project?: string }> {
	fetch(request: Request) {
		return ingest(request, this.env, this.ctx.props?.project);
	}
}

export default {
	fetch() {
		return new Response(null, { status: 404 });
	},
};
