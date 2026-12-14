import { WorkerEntrypoint } from "cloudflare:workers";
import { ingest, type Env } from "./collector";

export class Links extends WorkerEntrypoint<Env> {
	fetch(request: Request) {
		return ingest(request, this.env, "1");
	}
}
export class Stars extends WorkerEntrypoint<Env> {
	fetch(request: Request) {
		return ingest(request, this.env, "2");
	}
}
export default {
	fetch() {
		return new Response(null, { status: 404 });
	},
};
