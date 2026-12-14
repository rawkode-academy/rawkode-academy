import { mount } from "@vue/test-utils";
import { expect, test, vi } from "vitest";
import { client } from "../../lib/client.ts";
import { settings } from "../../lib/settings.ts";
import { settle } from "../../test-utils.ts";
import AgentSetup from "../AgentSetup.vue";

test("connect only discovers reads when opened, scopes the agent and keeps secrets out of the config", async () => {
	const common = { version: "1.0.0", extension: "example.test", input: {}, output: {}, pin: "some.digest" };
	const tools = vi.spyOn(client, "listTools").mockResolvedValue([
		{ ...common, name: "list", description: "Read the queue", access: "read" },
		{ ...common, name: "edit", description: "Edit the queue", access: "write" },
	]);
	const oldGateway = settings.gatewayAddress;
	settings.gatewayAddress = "http://registry.example";
	const wrapper = mount(AgentSetup, {
		props: { org: "acme/platform", repo: "mono", project: "web" },
		attachTo: document.body,
	});
	try {
		expect(tools).not.toHaveBeenCalled();
		await wrapper.get("button").trigger("click");
		await settle();
		expect(tools).toHaveBeenCalledOnce();
		expect(tools).toHaveBeenCalledWith("acme/platform", "mono/-/p/web", expect.anything());
		const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
		const config = () => JSON.parse(dialog.querySelector("pre code")!.textContent!).mcpServers.tartan;
		const args = ["mcp", "acme/platform/mono", "--forge", location.origin, "--project", "web"];
		expect(config()).toEqual({ command: "tt", args });
		expect(dialog.textContent).toContain("example.test/list");
		expect(dialog.textContent).not.toContain("example.test/edit");
		dialog.querySelector<HTMLInputElement>("input[type=checkbox]")!.click();
		await settle();
		expect(config()).toEqual({ command: "tt", args: [...args, "--token-env", "TARTAN_TOKEN"] });
	} finally {
		wrapper.unmount();
		settings.gatewayAddress = oldGateway;
		tools.mockRestore();
	}
});
