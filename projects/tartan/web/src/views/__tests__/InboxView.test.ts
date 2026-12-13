import { expect, test } from "vitest";
import { setAccount } from "../../lib/account.ts";
import App from "../../components/App.vue";
import { inbox } from "../../lib/notifications.ts";
import { sampleOwner } from "../../lib/sandbox.ts";
import { SAMPLE_COMMITS } from "../../lib/sandbox/code.ts";
import { gateway, mountAt, settleUntil } from "../../test-utils.ts";

const [tip] = SAMPLE_COMMITS;

test("the inbox lists the caller's notifications newest first, unread ones counted in the header", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/-/inbox", App);
	await settleUntil(() => wrapper.findAll("[data-testid=notification]").length === 3);
	const rows = wrapper.findAll("[data-testid=notification]");
	expect(rows.map((row) => row.attributes("data-reason"))).toEqual(["signature_failed", "named", "config_applied"]);
	expect(rows[0]!.text()).toContain("Your push failed the signature check on");
	expect(rows[0]!.text()).toContain("main");
	expect(rows[0]!.text()).toContain("1 commit is not signed");
	expect(rows[0]!.text()).toContain("acme/api");
	expect(rows[0]!.find(`a[href$="/acme/api/-/change/${tip!.sha}"]`).exists()).toBe(true);
	expect(rows[1]!.text()).toContain("Assigned you issue #1");
	expect(rows[2]!.attributes("data-read")).toBe("true");
	expect(calls.filter((c) => c === "GET /-/api/notifications")).toHaveLength(1);
	await settleUntil(() => wrapper.find("[data-testid=unread-count]").exists());
	expect(wrapper.find("[data-testid=unread-count]").text()).toBe("2");
	expect(wrapper.find("[data-testid=inbox-link]").attributes("aria-label")).toBe("Inbox, 2 unread");
	wrapper.unmount();
});

test("opening a notification marks it read, and Mark all read clears the count", async () => {
	const { calls, state } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/-/inbox");
	await settleUntil(() => wrapper.findAll("[data-testid=notification]").length === 3);
	await wrapper.find("[data-testid=notification] a").trigger("click");
	await settleUntil(() => state.notifications.find((n) => n.n === 3)?.read === true);
	expect(calls).toContain("POST /-/api/notifications/read");
	expect(inbox.unread).toBe(1);

	const { wrapper: again } = await mountAt("/-/inbox");
	await settleUntil(() => again.findAll("[data-testid=notification]").length === 3);
	await again.find("[data-testid=mark-all-read]").trigger("click");
	await settleUntil(() => inbox.unread === 0);
	expect(state.notifications.every((n) => n.read)).toBe(true);
	await settleUntil(() => !again.find("[data-testid=unread-count]").exists());
	expect(again.findAll("[data-testid=notification]").every((row) => row.attributes("data-read") === "true")).toBe(true);
	wrapper.unmount();
	again.unmount();
});

test("Unread only leaves out what was read", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/-/inbox");
	await settleUntil(() => wrapper.findAll("[data-testid=notification]").length === 3);
	await wrapper.find("[data-testid=only-unread]").setValue(true);
	await settleUntil(() => wrapper.findAll("[data-testid=notification]").length === 2);
	expect(wrapper.findAll("[data-testid=notification]").map((row) => row.attributes("data-reason"))).toEqual([
		"signature_failed",
		"named",
	]);
	wrapper.unmount();
});
