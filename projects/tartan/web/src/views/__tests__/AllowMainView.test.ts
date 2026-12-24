import { expect, test } from "vitest";
import { sampleOwner, sampleState } from "../../lib/sandbox.ts";
import { as, gateway, mountAt, settle } from "../../test-utils.ts";

const path = "/-/allow-main?request=sandbox";

test.each([
	["Allow", true, "Allowed"],
	["Don't allow", false, "Not allowed"],
])("%s answers the request and says what happened", async (label, allow, said) => {
	const { fetch } = as(sampleOwner());
	const { wrapper } = await mountAt(path);
	await settle();
	expect(wrapper.find("[data-question]").text()).toContain(
		"Allow Git on laptop to push to main of acme/platform/api for 10 minutes?",
	);
	await wrapper.findAll("button").find((button) => button.text() === label)!.trigger("click");
	await settle();
	const answer = fetch.mock.calls.find(([url]) => String(url) === "/-/auth/allow-main/answer")!;
	expect(JSON.parse(String(answer[1]!.body))).toEqual({ request: "sandbox", allow });
	expect(wrapper.find("[role=status]").text()).toContain(said);
	expect(wrapper.find("[data-question]").exists()).toBe(false);
});

test("a request that is not open offers nothing to allow", async () => {
	const { calls } = as(sampleOwner());
	const { wrapper } = await mountAt("/-/allow-main?request=gone");
	await settle();
	expect(wrapper.find("[data-question]").exists()).toBe(false);
	expect(wrapper.find("[role=alert]").text()).toContain("Run tt allow-main again");
	expect(calls).not.toContain("POST /-/auth/allow-main/answer");
});

test("a signed-out visit goes to sign-in and comes back to the request", async () => {
	const state = sampleState();
	state.me = { anonymous: true, dev_identity: false };
	gateway(state);
	const { router } = await mountAt(path);
	expect(router.currentRoute.value.name).toBe("sign-in");
	expect(router.currentRoute.value.query.return_to).toBe(path);
});
