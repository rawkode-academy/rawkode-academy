import { flushPromises, mount } from "@vue/test-utils";
import { computed, ref } from "vue";
import { afterEach, expect, it, vi } from "vitest";
import { setAccount } from "../../lib/account.ts";
import { client } from "../../lib/client.ts";
import { repoContextKey } from "../../lib/repo-context.ts";
import MarkdownView from "../issues/MarkdownView.vue";

const link = "/other/wiki/-/p/docs/x/issues.tartan.rawkode.academy/1";

afterEach(() => {
	vi.restoreAllMocks();
	setAccount(null, "unknown");
});

it("drops private links on sign-out and rejects late answers after navigating", async () => {
	const repo = ref("store");
	const lookup = vi.spyOn(client, "issueReferences").mockResolvedValueOnce({ "WEB-1": link }).mockResolvedValue({});
	setAccount({
		account: "reader", name: null, did: null, handle: null, identities: [], owner: false,
		kind: "browser", rights: ["read"], dev_identity: false,
	});
	const wrapper = mount(MarkdownView, {
		props: { source: "other/wiki#WEB-1" },
		global: { provide: { [repoContextKey]: { org: computed(() => "acme"), repo } } },
	});
	try {
		await flushPromises();
		expect(wrapper.get("a").attributes("href")).toBe(link);
		setAccount({ anonymous: true, dev_identity: false });
		await flushPromises();
		expect(wrapper.find("a").exists()).toBe(false);
		expect(wrapper.text()).toBe("other/wiki#WEB-1");
		let finish!: (links: Record<string,string>) => void;
		lookup.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
		await wrapper.setProps({source: "WEB-1"});
		const pending = lookup.mock.calls.at(-1)!;
		expect(pending[0]).toBe("acme/store");
		repo.value = "fork";
		finish({ "WEB-1": "/acme/store/-/p/site/x/issues.tartan.rawkode.academy/1" });
		await flushPromises();
		expect(pending[2]?.aborted).toBe(true);
		expect(lookup.mock.calls.at(-1)?.[0]).toBe("acme/fork");
		expect(wrapper.find("a").exists()).toBe(false);
	} finally {
		wrapper.unmount();
	}
});
