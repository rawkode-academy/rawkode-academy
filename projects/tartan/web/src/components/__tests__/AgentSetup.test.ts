import { mount } from "@vue/test-utils";
import { expect, test, vi } from "vitest";
import { client } from "../../lib/client.ts";
import { settings } from "../../lib/settings.ts";
import { as, settle } from "../../test-utils.ts";
import { sampleOwner, sampleReader } from "../../lib/sandbox.ts";
import { Select } from "../ds/index.ts";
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
const claim = {
	extension: "delivery.example", version: "1.0.0", pin: "install.digest", name: "claim",
	access: "write", description: "Claim an issue", input: {}, output: {},
} as const;

test("owners can issue one pinned mutation for a single project and the secret never enters MCP configuration", async () => {
	as(sampleOwner());
	const tools = vi.spyOn(client, "listTools").mockResolvedValue([claim]);
	const create = vi.spyOn(client, "createToken").mockImplementation(async (request) => ({
		token: { ...request, id: "token", account: "alice", created_at: 0, expires_at: 1, last_used_at: null, revoked_at: null, revoked_by: null },
		secret: "this-is-secret",
	}));
	const wrapper = mount(AgentSetup, {
		props: { org: "acme", repo: "mono", project: "web" }, attachTo: document.body,
	});
	try {
		await wrapper.get("button").trigger("click");
		await settle();
		const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
		const config = () => JSON.parse(dialog.querySelector("pre code")!.textContent!).mcpServers.tartan;
		const toggle = dialog.querySelector<HTMLInputElement>("input[type=checkbox]")!;
		toggle.click();
		await settle();
		expect(config().args).not.toContain("--allow-write");
		expect(dialog.querySelector("[data-testid=create-agent-grant]")).toBeNull();
		wrapper.getComponent({ name: "Select" }).vm.$emit("update:modelValue", "delivery.example/claim");
		await settle();
		expect(create).not.toHaveBeenCalled();
		expect(config().args.slice(-2)).toEqual(["--allow-write", "delivery.example/claim"]);
		expect(dialog.textContent).toContain("This token reads the whole repository");
		dialog.querySelector<HTMLButtonElement>("[data-testid=create-agent-grant]")!.click();
		await settle();
		expect(create).toHaveBeenCalledWith({
			name: "MCP web · claim", scopes: ["read"], repos: ["acme/mono"], expires_in_days: 1,
			tool_grant: { project: "web", extension: "delivery.example", tool: "claim", pin: "install.digest" },
		});
		expect(dialog.querySelector("[data-token-secret]")!.textContent).toContain("this-is-secret");
		expect(JSON.stringify(config())).not.toContain("this-is-secret");
		await wrapper.setProps({ project: "api" });
		await settle();
		expect(config().args).not.toContain("--allow-write");
		expect(dialog.textContent).not.toContain("this-is-secret");
	} finally {
		wrapper.unmount();
		tools.mockRestore();
		create.mockRestore();
	}
});

test("a reader never gets grant controls even if the catalogue mentions a write tool", async () => {
	as(sampleReader());
	const tools = vi.spyOn(client, "listTools").mockResolvedValue([claim]);
	const wrapper = mount(AgentSetup, { props: { org: "", repo: "mono", project: null }, attachTo: document.body });
	try {
		await wrapper.get("button").trigger("click");
		await settle();
		const dialog = document.querySelector<HTMLElement>("[role=dialog]")!;
		dialog.querySelector<HTMLInputElement>("input[type=checkbox]")!.click();
		await settle();
		expect(wrapper.findComponent(Select).exists()).toBe(false);
		expect(dialog.textContent).not.toContain("delivery.example/claim");
	} finally {
		wrapper.unmount();
		tools.mockRestore();
	}
});
