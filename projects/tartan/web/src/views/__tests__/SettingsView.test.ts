import { afterEach, expect, test, vi } from "vitest";
import { sampleOwner, sampleReader } from "../../lib/sandbox.ts";
import { as, mountAt, settle } from "../../test-utils.ts";

test("settings have tokens, signing and sessions, and no admin token", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	const text = wrapper.text();
	expect(text).toContain("Access tokens");
	expect(text).toContain("Signing");
	expect(text).toContain("Sessions");
	expect(text).not.toContain("Admin token");
	expect(wrapper.find("#token").exists()).toBe(false);
});

test("sessions are listed with their kind and device", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	const sessions = wrapper.find("[data-session-list]").text();
	expect(sessions).toContain("Firefox on Linux");
	expect(sessions).toContain("this browser");
	expect(sessions).toContain("tt (CLI)");
	expect(sessions).toContain("laptop");
});

test("signing instructions name this forge and the person's DID", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	const signing = wrapper.find("[data-signing]").text();
	expect(signing).toContain(`tt login --forge ${globalThis.location.origin}`);
	expect(signing).toContain("tt git setup --global");
	expect(signing).toContain("user.signingKey=did:plc:a7lic3a7lic3a7lic3a7lic3");
	expect(signing).toContain("gpg.x509.program=tt");
	expect(signing).toContain("tt git setup --hook");
	expect(signing).toContain("tt signature revoke");
});

test("a created token's secret is shown once and gone after the dialog closes", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	await wrapper.find("input[maxlength='100']").setValue("ci");
	await wrapper.find("form").trigger("submit");
	await settle();
	const dialog = wrapper.find("[data-token-secret]");
	expect(dialog.text()).toContain("tartan_pat_");
	expect(dialog.text()).toContain("cannot be retrieved later");
	expect(dialog.find("button[aria-label='Copy the token']").exists()).toBe(true);
	expect(wrapper.find("[data-token-list]").text()).toContain("ci");
	await dialog.findAll("button").at(-1)!.trigger("click");
	await settle();
	expect(wrapper.find("[data-token-secret]").exists()).toBe(false);
	expect(wrapper.html()).not.toContain("tartan_pat_");
});

test("an owner may give a token every scope", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	const scopes = wrapper.findAll("[data-scopes] input").map((i) => (i.element as HTMLInputElement).value);
	expect(scopes).toEqual(["read", "write", "admin"]);
});

test("a non-owner is offered the scopes some repository may allow", async () => {
	as(sampleReader());
	const { wrapper } = await mountAt("/-/settings");
	const scopes = wrapper.findAll("[data-scopes] input").map((i) => (i.element as HTMLInputElement).value);
	expect(scopes).toEqual(["read", "write"]);
	expect(wrapper.text()).toContain("at most what you can do there");
});

test("somebody whose username the forge knows has nothing to send", async () => {
	as({ ...sampleOwner(), username: "alice-l" });
	const { wrapper } = await mountAt("/-/settings");
	await settle();
	expect(wrapper.find("[data-access-username]").text()).toContain("alice-l");
	expect(wrapper.find("[data-access-line]").exists()).toBe(false);
});

test("the account card shows the provider identity and the linked ATProto account", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	await settle();
	const card = wrapper.find("[data-identities]");
	expect(card.text()).toContain("acct_01jdzx3v6q8k9m2n4p5r7sa1ce");
	expect(card.find("[data-oidc-identity]").text()).toContain("alice@devnet.test");
	expect(card.find("[data-access-line] code").exists()).toBe(true);
	expect(card.find("[data-access-line]").text()).toMatch(/alice\S*: identity: "\S+:sub:\S+"/);
	expect(card.find("[data-atproto-identity]").text()).toContain("@alice.test");
	await card.find("[data-unlink]").trigger("click");
	await settle();
	const form = wrapper.find("[data-link-form]");
	expect(form.attributes("action")).toBe("/-/auth/atproto/link");
	expect(form.find("input[name=return_to]").element.getAttribute("value")).toBe("/-/settings");
	expect(wrapper.find("[data-link-first]").exists()).toBe(true);
});

test("a failed link comes back to settings with its message", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings?problem=already_linked");
	expect(wrapper.find("[data-identities] [data-problem]").text()).toContain("linked to someone else");
});

test("a production build neither shows nor uses the Git host token", async () => {
	vi.stubEnv("DEV", false);
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	expect(wrapper.find("[data-git-token]").exists()).toBe(false);
	const { gitHostToken } = await import("../../lib/settings.ts");
	expect(gitHostToken()).toBe("");
});

test("a development build offers the Git host token", async () => {
	as(sampleOwner());
	const { wrapper } = await mountAt("/-/settings");
	expect(wrapper.find("[data-git-token]").exists()).toBe(true);
});

afterEach(() => {
	vi.unstubAllEnvs();
});
