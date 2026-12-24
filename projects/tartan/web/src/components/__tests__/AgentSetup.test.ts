import { mount } from "@vue/test-utils";
import { expect, test, vi } from "vitest";
import { settings } from "../../lib/settings.ts";
import { settle } from "../../test-utils.ts";
import AgentSetup from "../AgentSetup.vue";

test("connect shows the hosted MCP URL on this origin, with no secrets, and checks it only when opened", async () => {
	const probe = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("{}", { status: 200 }));
	const oldGateway = settings.gatewayAddress;
	settings.gatewayAddress = "http://registry.example";
	const wrapper = mount(AgentSetup, {
		props: { org: "acme/platform", repo: "mono", project: "web" },
		attachTo: document.body,
	});
	try {
		expect(probe).not.toHaveBeenCalled();
		await wrapper.get("button").trigger("click");
		await settle();
		expect(probe).toHaveBeenCalledWith("/.well-known/oauth-protected-resource/mcp", expect.anything());
		const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
		const config = JSON.parse(dialog.querySelector("pre code")!.textContent!).mcpServers.tartan;
		expect(config).toEqual({ type: "http", url: `${location.origin}/mcp` });
		expect(dialog.textContent).toContain(`codex mcp add tartan --url ${location.origin}/mcp`);
		expect(dialog.textContent).toContain("acme/platform/mono");
		expect(dialog.textContent).toContain("web");
		expect(dialog.textContent).not.toContain("registry.example");
		expect(dialog.textContent).not.toContain("isn’t enabled");
	} finally {
		wrapper.unmount();
		settings.gatewayAddress = oldGateway;
		probe.mockRestore();
	}
});

test("connect says when the forge has not enabled MCP", async () => {
	const probe = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("", { status: 404 }));
	const wrapper = mount(AgentSetup, { props: { org: "", repo: "mono", project: null }, attachTo: document.body });
	try {
		await wrapper.get("button").trigger("click");
		await settle();
		expect(document.querySelector("[role=dialog]")!.textContent).toContain("isn’t enabled");
	} finally {
		wrapper.unmount();
		probe.mockRestore();
	}
});
