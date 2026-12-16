import { expect, test } from "vitest";
import { sampleReader } from "../../lib/sandbox.ts";
import { as, mountAt, settleUntil } from "../../test-utils.ts";

test("a reader opens the installed OpenSpec tab and follows a proposed change", async () => {
	as(sampleReader());
	const { wrapper, router } = await mountAt("/acme/api/-/openspec");
	await settleUntil(() => wrapper.text().includes("Report service availability"));
	expect(wrapper.text()).toContain("The service is ready");
	await wrapper.findAll("nav[aria-label=Collections] a").find(a => a.text() === "Changes")!.trigger("click");
	await settleUntil(() => wrapper.text().includes("Separate readiness from health"));
	await wrapper.findAll("nav[aria-label=Documents] a").find(a => a.text() === "health")!.trigger("click");
	await settleUntil(() => wrapper.text().includes("Signal readiness"));
	expect(wrapper.text()).toContain("Signal readiness");
	expect(router.currentRoute.value.query.file).toBe("specs/health/spec.md");
	expect(wrapper.find("aside nav [aria-label='1 of 2 tasks done']").exists()).toBe(true);

	await wrapper.findAll("nav[aria-label=Collections] a").find(a => a.text() === "Design decisions")!.trigger("click");
	await settleUntil(() => wrapper.text().includes("Readiness is a separate endpoint"));
	await wrapper.findAll("section li a").find(a => a.text() === "Readiness is a separate endpoint")!.trigger("click");
	await settleUntil(() => wrapper.text().includes("Health stays cheap"));
	expect(router.currentRoute.value.query).toMatchObject({ folder: "add-readiness", file: "design.md" });
});
