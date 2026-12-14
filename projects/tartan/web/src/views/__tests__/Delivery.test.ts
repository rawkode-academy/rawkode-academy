import { expect, test } from "vitest";
import { sampleOwner, sampleReader } from "../../lib/sandbox.ts";
import { as, mountAt, settleUntil } from "../../test-utils.ts";

test("an issue's delivery panel opens the linked work item, including its plan and history", async () => {
	as(sampleReader());
	const { wrapper, router } = await mountAt("/acme/api/-/issues/2");
	const panel = 'section[aria-label="Delivery"]';
	await settleUntil(() => wrapper.find(panel).exists() && wrapper.find(panel).text().includes("Plan and history"));
	const link = wrapper.get(panel).get("a");
	expect(link.attributes("href")).toBe("/acme/api/-/delivery/issue/2");
	await link.trigger("click");
	await settleUntil(() => wrapper.text().includes("updated the plan"));
	expect(router.currentRoute.value.path).toBe("/acme/api/-/delivery/issue/2");
	expect(wrapper.text()).toContain("Waiting for a migration plan");
	expect(wrapper.text()).toContain("Board launch");
	expect(wrapper.text()).not.toContain("Save plan");
});

test("writers can select a pushed branch and ask for review inside the forge", async () => {
	as(sampleOwner());
	const { wrapper, router } = await mountAt("/acme/api/-/reviews");
	const byText = (text: string) => wrapper.findAll("a").find((a) => a.text() === text);
	await settleUntil(() => Boolean(byText("Request review")));
	await byText("Request review")!.trigger("click");
	await settleUntil(() => Boolean(byText("release/1.0")));
	await byText("release/1.0")!.trigger("click");
	await settleUntil(() => wrapper.find("form input").exists());
	const form = wrapper.get("form");
	const [title, number] = form.findAll("input");
	await title!.setValue("Review the release notes");
	await number!.setValue("2");
	await form.trigger("submit");
	await settleUntil(() => wrapper.text().includes("Withdraw request"));
	expect(wrapper.text()).toContain("Review the release notes");
	expect(wrapper.text()).toContain("A different account must decide");
	expect(router.currentRoute.value.path).toMatch(/^\/acme\/api\/-\/reviews\/[a-zA-Z0-9]+$/);
});
