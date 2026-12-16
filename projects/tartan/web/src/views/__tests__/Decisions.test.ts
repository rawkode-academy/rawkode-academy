import { expect, test } from "vitest";
import { sampleReader } from "../../lib/sandbox.ts";
import { as, mountAt, settleUntil } from "../../test-utils.ts";

test("a reader finds the open decisions and follows one to the record that replaced it", async () => {
	as(sampleReader());
	const { wrapper, router } = await mountAt("/acme/api/-/decisions");
	await settleUntil(() => wrapper.text().includes("Store sessions in Redis"));
	expect(wrapper.text()).toContain("Ada Lovelace");
	await wrapper.findAll("button").find(b => b.text().startsWith("Proposed"))!.trigger("click");
	expect(wrapper.findAll("tbody a").map(a => a.text())).toEqual(["Store sessions in Redis"]);
	await wrapper.findAll("button").find(b => b.text().startsWith("All"))!.trigger("click");
	await wrapper.findAll("tbody a").find(a => a.text() === "Store sessions in memory")!.trigger("click");
	await settleUntil(() => wrapper.text().includes("Superseded by ADR-0003"));
	expect(router.currentRoute.value.path).toBe("/acme/api/-/decisions/2");
	expect(wrapper.text()).toContain("names no owner");
	await wrapper.findAll("a").find(a => a.text() === "ADR-0003 Store sessions in Redis")!.trigger("click");
	await settleUntil(() => wrapper.text().includes("A second instance behind the load balancer"));
	expect(router.currentRoute.value.path).toBe("/acme/api/-/decisions/3");
});
