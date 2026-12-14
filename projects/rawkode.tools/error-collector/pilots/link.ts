import worker from "../../../rawkode.link/src/index";
import { observe, type Pilot } from "../src/producer";
export default {
	fetch(
		request: Request,
		env: Parameters<typeof worker.fetch>[1] & Pilot,
		ctx: ExecutionContext,
	) {
		return observe("1", env, ctx, () => worker.fetch(request, env, ctx));
	},
};
