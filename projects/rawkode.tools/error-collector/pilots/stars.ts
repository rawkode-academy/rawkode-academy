import worker from "../../star-catcher/src/index";
import { observe, type Pilot } from "../src/producer";
export default {
	scheduled(
		controller: ScheduledController,
		env: Parameters<typeof worker.scheduled>[1] & Pilot,
		ctx: ExecutionContext,
	) {
		return observe("2", env, ctx, () => worker.scheduled(controller, env, ctx));
	},
};
