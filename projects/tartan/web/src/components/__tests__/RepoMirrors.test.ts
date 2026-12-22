import { mount } from "@vue/test-utils";
import { afterEach, describe, expect, test, vi } from "vitest";
import { sampleOwner, sampleParticipant, sampleReader } from "../../lib/sandbox.ts";
import type { MirrorStatus } from "../../lib/types.ts";
import { as, mountAt, settle, settleUntil } from "../../test-utils.ts";
import RepoMirrors from "../RepoMirrors.vue";

const mirror = (overrides: Partial<MirrorStatus> = {}): MirrorStatus => ({
	name: "github",
	url: "git@github.com:acme/api.git",
	public_key: "",
	force: false,
	prune: false,
	state: "pending",
	updated: 0,
	...overrides,
});

afterEach(() => {
	vi.restoreAllMocks();
	vi.unstubAllGlobals();
});

describe("RepoMirrors", () => {
	test("renders Generate deploy key when unprovisioned and updates the card after POST", async () => {
		const provisionedKey = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAItestkey tartan mirror github";
		const fetchStub = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
			const url = String(input);
			const method = init?.method ?? "GET";
			if (method === "GET" && url === "/-/api/tree/acme/api/-/mirrors") {
				return Response.json([mirror({ public_key: "" })]);
			}
			if (method === "POST" && url === "/-/api/tree/acme/api/-/mirrors/github/key") {
				return Response.json(mirror({ public_key: provisionedKey }));
			}
			return new Response(JSON.stringify({ error: `unexpected ${method} ${url}` }), { status: 500 });
		});
		vi.stubGlobal("fetch", fetchStub);

		const wrapper = mount(RepoMirrors, {
			props: { org: "acme", repo: "api" },
			attachTo: document.body,
		});
		try {
			await settleUntil(() => wrapper.find("[data-testid=mirror]").exists());
			const button = wrapper.get("[data-testid=generate-deploy-key]");
			expect(button.text()).toContain("Generate deploy key");
			expect(wrapper.find("[data-testid=mirror] code").exists()).toBe(false);

			await button.trigger("click");
			await settleUntil(() => wrapper.find("[data-testid=mirror] code").exists());

			expect(wrapper.get("[data-testid=mirror] code").text()).toBe(provisionedKey);
			expect(wrapper.find("[data-testid=generate-deploy-key]").exists()).toBe(false);
			expect(wrapper.find("button[aria-label='Copy the deploy key of github']").exists()).toBe(true);
			expect(fetchStub).toHaveBeenCalledWith(
				"/-/api/tree/acme/api/-/mirrors/github/key",
				expect.objectContaining({ method: "POST", credentials: "same-origin" }),
			);
		} finally {
			wrapper.unmount();
		}
	});

	test("shows an error alert when key provisioning fails and allows retry", async () => {
		const provisionedKey = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIretrykey tartan mirror github";
		let postAttempts = 0;
		const fetchStub = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
			const url = String(input);
			const method = init?.method ?? "GET";
			if (method === "GET" && url === "/-/api/tree/acme/api/-/mirrors") {
				return Response.json([mirror({ public_key: "" })]);
			}
			if (method === "POST" && url === "/-/api/tree/acme/api/-/mirrors/github/key") {
				postAttempts += 1;
				if (postAttempts === 1) {
					return Response.json({ error: "secret store unavailable" }, { status: 503 });
				}
				return Response.json(mirror({ public_key: provisionedKey }));
			}
			return new Response(JSON.stringify({ error: `unexpected ${method} ${url}` }), { status: 500 });
		});
		vi.stubGlobal("fetch", fetchStub);

		const wrapper = mount(RepoMirrors, {
			props: { org: "acme", repo: "api" },
			attachTo: document.body,
		});
		try {
			await settleUntil(() => wrapper.find("[data-testid=generate-deploy-key]").exists());
			await wrapper.get("[data-testid=generate-deploy-key]").trigger("click");
			await settleUntil(() => wrapper.text().includes("secret store unavailable"));
			expect(wrapper.find("[data-testid=generate-deploy-key]").exists()).toBe(true);

			await wrapper.get("[data-testid=generate-deploy-key]").trigger("click");
			await settleUntil(() => wrapper.find("[data-testid=mirror] code").exists());
			expect(wrapper.get("[data-testid=mirror] code").text()).toBe(provisionedKey);
		} finally {
			wrapper.unmount();
		}
	});

	test("renders an already-provisioned deploy key directly without a generate button", async () => {
		const existingKey = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIexisting tartan mirror github";
		vi.stubGlobal(
			"fetch",
			vi.fn(async () => Response.json([mirror({ public_key: existingKey, state: "synced" })])),
		);

		const wrapper = mount(RepoMirrors, {
			props: { org: "acme", repo: "api" },
			attachTo: document.body,
		});
		try {
			await settleUntil(() => wrapper.find("[data-testid=mirror]").exists());
			expect(wrapper.get("[data-testid=mirror] code").text()).toBe(existingKey);
			expect(wrapper.find("[data-testid=generate-deploy-key]").exists()).toBe(false);
		} finally {
			wrapper.unmount();
		}
	});
});

describe("repository Settings tab and direct navigation", () => {
	test("owner sees the Settings tab and can open repository settings", async () => {
		const { calls } = as(sampleOwner());
		const { wrapper } = await mountAt("/acme/api/-/settings");
		try {
			await settleUntil(() => wrapper.find("nav[aria-label=Repository]").exists());
			const tabHrefs = wrapper.findAll("nav[aria-label=Repository] a").map((a) => a.attributes("href"));
			expect(tabHrefs).toContain("/acme/api/-/settings");
			expect(wrapper.find("[data-testid=repo-settings-restricted]").exists()).toBe(false);
			expect(wrapper.text()).toContain("Mirrors");
			// What the repository's extensions show there comes first.
			await settleUntil(() => wrapper.text().includes("Fixture settings"));
			expect(wrapper.text()).toContain("Fixture settings");
			expect(calls).toContain("GET /-/api/tree/acme/api/-/mirrors");
		} finally {
			wrapper.unmount();
		}
	});

	test.each([
		["reader", sampleReader()],
		["participant", sampleParticipant()],
		["anonymous", { anonymous: true as const, dev_identity: true }],
	])("%s does not see the Settings tab and gets a graceful notice on direct navigation", async (_role, me) => {
		const { calls } = as(me);
		const { wrapper } = await mountAt("/acme/api/-/settings");
		try {
			await settleUntil(() => wrapper.find("nav[aria-label=Repository]").exists());
			await settle();
			const tabHrefs = wrapper.findAll("nav[aria-label=Repository] a").map((a) => a.attributes("href"));
			expect(tabHrefs).not.toContain("/acme/api/-/settings");
			expect(wrapper.find("[data-testid=repo-settings-restricted]").exists()).toBe(true);
			expect(wrapper.text()).toContain("owners only");
			expect(calls).not.toContain("GET /-/api/tree/acme/api/-/mirrors");
		} finally {
			wrapper.unmount();
		}
	});
	test("shows when the mirror last tried and synced, each refusal's time, and what the mirror said", async () => {
		const now = Date.now();
		vi.stubGlobal(
			"fetch",
			vi.fn(async () =>
				Response.json([
					mirror({
						public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAItestkey tartan mirror github",
						state: "blocked",
						at_ms: now - 60_000,
						synced_ms: now - 3 * 3_600_000,
						rejected: [
							{
								ref: "refs/heads/main",
								code: "declined",
								at_ms: now - 60_000,
								reason: "push declined due to repository rule violations",
							},
						],
						remote: ["error: GH013: Repository rule violations found for refs/heads/main.", "- Push cannot contain secrets"],
					}),
				]),
			),
		);
		const wrapper = mount(RepoMirrors, { props: { org: "acme", repo: "api" }, attachTo: document.body });
		try {
			await settleUntil(() => wrapper.find("[data-testid=mirror]").exists());
			const times = wrapper.get("[data-testid=mirror-times]").text();
			expect(times).toContain("Last attempt");
			expect(times).toContain("Last synced");
			expect(wrapper.get("[data-testid=mirror]").text()).toContain("blocked");
			const refused = wrapper.get("[data-testid=mirror-rejected]");
			expect(refused.text()).toContain("refs/heads/main");
			expect(refused.find("span[title]").exists()).toBe(true);
			expect(wrapper.get("[data-testid=mirror-remote]").text()).toContain("Push cannot contain secrets");
		} finally {
			wrapper.unmount();
		}
	});
});
