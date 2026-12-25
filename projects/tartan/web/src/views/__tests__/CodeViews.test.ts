import { beforeAll, expect, test, vi } from "vitest";
import { setAccount } from "../../lib/account.ts";
import { sampleOwner, sampleState } from "../../lib/sandbox.ts";
import { SAMPLE_COMMITS, SAMPLE_CONFLICTED, SAMPLE_EARLIER_REVISION } from "../../lib/sandbox/code.ts";
import { appRouter, gateway, loadTestRoute, mountAt, settleUntil } from "../../test-utils.ts";

const [tip, middle] = SAMPLE_COMMITS;

beforeAll(() => loadTestRoute("/acme/api/-/tree"));

test("the Code tab lists the default branch's root, with its README and latest change", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/tree");
	await settleUntil(() => wrapper.find("[aria-label=Directory]").exists() && wrapper.find("[data-testid=code-tree]").exists());
	const listing = wrapper.find("[aria-label=Directory]").text();
	expect(listing).toContain("docs");
	expect(listing).toContain("Cargo.toml");
	expect(listing).toContain("Document the layout");
	expect(wrapper.find("[aria-label=README]").text()).toContain("The sample service");
	expect(wrapper.find("[data-testid=code-tree]").exists()).toBe(true);
	expect(calls).toContain("GET /-/api/tree/acme/api/-/code/resolve/");
	expect(calls.filter((call) => call.includes("/code/tree/"))).toEqual(["GET /-/api/tree/acme/api/-/code/tree/HEAD"]);
});

test("a push between the default tree and ref reads falls back to the resolved commit", async () => {
	const { fetch, calls } = gateway();
	const answer = fetch.getMockImplementation()!;
	fetch.mockImplementation(async (input, init) => {
		if (String(input).endsWith("/code/tree/HEAD")) {
			return Response.json({ sha: middle!.sha, entries: [], readme: { name: "README.md", contents: "Stale" } });
		}
		return answer(input, init);
	});
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api");
	await settleUntil(() => wrapper.text().includes("The sample service"));
	expect(wrapper.text()).toContain("The sample service");
	expect(wrapper.text()).not.toContain("Stale");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/tree/${tip!.sha}`);
});

test("the overview and Code share a verified root while resolving the branch on every visit", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper, router } = await mountAt("/acme/api");
	await settleUntil(() => wrapper.text().includes("The sample service"));
	await router.push("/acme/api/-/tree");
	await settleUntil(() => wrapper.find("[aria-label=Directory]").exists());
	expect(wrapper.text()).toContain("The sample service");
	expect(calls).toContain("GET /-/api/tree/acme/api/-/code/resolve/");
	expect(calls.filter((call) => call.includes("/code/tree/"))).toHaveLength(1);
});

test("changing accounts drops the previous caller's root listing", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper, router } = await mountAt("/acme/api");
	await settleUntil(() => wrapper.text().includes("The sample service"));
	setAccount(null, "unknown");
	setAccount(sampleOwner());
	await router.push("/acme/api/-/tree");
	await settleUntil(() => wrapper.find("[aria-label=Directory]").exists());
	expect(calls.filter((call) => call.includes("/code/tree/"))).toHaveLength(2);
});

test("leaving a route cancels the reads its view never claimed", async () => {
	const { fetch } = gateway();
	setAccount(sampleOwner());
	const router = appRouter();
	await router.push("/acme/api/-/tree");
	const reads = fetch.mock.calls.filter(([url]) => String(url).includes("/code/"));
	expect(reads).toHaveLength(2);
	await router.push("/-/settings");
	for (const [, init] of reads) expect(init?.signal?.aborted).toBe(true);
});

test("a branch whose name holds a slash resolves, and its file opens", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/blob/feature/routes/src/lib.rs");
	await settleUntil(() => wrapper.find("[data-testid=code-file]").exists());
	expect(wrapper.find("[aria-label='lib.rs']").exists()).toBe(true);
	expect(wrapper.find("nav[aria-label=Path]").text()).toContain("lib.rs");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/blob/${middle!.sha}/src/lib.rs`);
	// The tree lists the root and the file's directory.
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/tree/${middle!.sha}/src`);
});

test("a narrow screen skips the hidden file tree and all parent directory requests", async () => {
	const media = vi.spyOn(globalThis, "matchMedia").mockImplementation(
		(query) => ({ matches: false, media: query }) as MediaQueryList,
	);
	try {
		const { calls } = gateway();
		setAccount(sampleOwner());
		const { wrapper } = await mountAt("/acme/api/-/blob/main/src/lib.rs");
		await settleUntil(() => wrapper.find("[data-testid=code-file]").exists());
		expect(wrapper.find("[data-testid=code-file]").exists()).toBe(true);
		expect(wrapper.find("[data-testid=code-tree]").exists()).toBe(false);
		expect(calls.some((call) => call.includes("/code/tree/"))).toBe(false);
	} finally {
		media.mockRestore();
	}
});

test("the file is readable before the sidebar finishes listing its parent", async () => {
	const { fetch } = gateway();
	const answer = fetch.getMockImplementation()!;
	const pending = Promise.withResolvers<void>();
	fetch.mockImplementation(async (input, init) => {
		if (String(input).includes(`/code/tree/${tip!.sha}/src`)) await pending.promise;
		return answer(input, init);
	});
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/blob/main/src/lib.rs");
	try {
		await settleUntil(() => wrapper.find("[data-testid=code-file]").exists());
		expect(wrapper.find("[aria-label='lib.rs']").exists()).toBe(true);
		expect(wrapper.find("[data-testid=code-tree]").exists()).toBe(false);
	} finally {
		pending.resolve();
	}
	await settleUntil(() => wrapper.find("[data-testid=code-tree]").exists());
	expect(wrapper.find("[data-testid=code-tree]").exists()).toBe(true);
});

test("sibling files share directory reads only at the same commit", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper, router } = await mountAt("/acme/api/-/blob/main/src/lib.rs");
	await settleUntil(() => wrapper.find("[data-testid=code-tree]").exists());
	await router.push("/acme/api/-/blob/main/src/main.rs");
	await settleUntil(() => wrapper.find("[aria-label='main.rs']").exists());
	expect(calls.filter((call) => call.includes("/code/tree/"))).toHaveLength(2);
	expect(calls.some((call) => call.endsWith("/code/refs"))).toBe(false);
	await router.push("/acme/api/-/blob/feature/routes/src/lib.rs");
	await settleUntil(() => wrapper.find("[aria-label='lib.rs']").exists());
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/tree/${middle!.sha}/src`);
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/blob/${middle!.sha}/src/lib.rs`);
});

test("a missing path says what the forge said", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/blob/main/nope.rs");
	await settleUntil(() => wrapper.text().includes("blob nope.rs"));
	expect(wrapper.text()).toContain("blob nope.rs");
});

test("Changes lists history by day, leading with change ids", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/changes");
	await settleUntil(() => wrapper.findAll("[data-testid=change-row]").length === 3);
	const rows = wrapper.findAll("[data-testid=change-row]").map((row) => row.text());
	expect(calls.filter((call) => call.endsWith("/code/commits"))).toHaveLength(1);
	expect(rows[0]).toContain("Document the layout");
	expect(rows[0]).toContain("–");
	expect(rows[1]).toContain(middle!.change_id!.slice(0, 8));
});

test("a change shows its description and one diff per touched file", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${middle!.sha}`);
	await settleUntil(() => wrapper.findAll("[data-testid=diff-file]").length === 2);
	expect(wrapper.text()).toContain("List the routes at start-up");
	expect(wrapper.text()).toContain("2 files changed");
	expect(wrapper.findAll("[data-testid=diff-file]").map((f) => f.attributes("aria-label"))).toEqual([
		"src/lib.rs",
		"src/main.rs",
	]);
});

test("the overview leads with recent changes and the README, and folds the setup steps once configured", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api");
	await settleUntil(() =>
		wrapper.findAll("[data-testid=recent-change]").length === 3 &&
		wrapper.find("[aria-label=README]").text().includes("The sample service")
	);
	expect(wrapper.findAll("[data-testid=recent-change]")[0]!.text()).toContain("Document the layout");
	expect(wrapper.find("[aria-label=README]").text()).toContain("The sample service");
	await settleUntil(() => wrapper.find("[aria-controls=setup-steps]").exists());
	expect(wrapper.find("#setup-steps").isVisible()).toBe(false);
	await wrapper.find("[aria-controls=setup-steps]").trigger("click");
	expect(wrapper.find("#setup-steps").isVisible()).toBe(true);
	const setup = wrapper.get("#setup-steps");
	expect(setup.text()).not.toContain("reviews.tartan.rawkode.academy");
	await setup.get('input[type="checkbox"]').setValue(true);
	expect(setup.text()).toContain("reviews.tartan.rawkode.academy");
	expect(setup.text()).toContain("delivery.tartan.rawkode.academy");
	await setup.get('input[type="checkbox"]').setValue(false);
	expect(setup.text()).not.toContain("delivery.tartan.rawkode.academy");
});

test.each([
	["commits", "The sample service", "Document the layout"],
	["tree", "Document the layout", "The sample service"],
])("the overview shows available content before %s finishes loading", async (slow, first, second) => {
	const { calls, fetch } = gateway();
	const answer = fetch.getMockImplementation()!;
	let release = () => {};
	const pending = new Promise<void>((resolve) => { release = resolve; });
	fetch.mockImplementation(async (input, init) => {
		const path = new URL(String(input), "http://forge.invalid").pathname;
		if (path.includes(`/code/${slow}`)) await pending;
		return answer(input, init);
	});
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api");
	try {
		await settleUntil(() => wrapper.text().includes(first));
		expect(wrapper.text()).toContain(first);
		expect(wrapper.text()).not.toContain(second);
		expect(calls.filter((call) => call.endsWith("/-/code/refs"))).toHaveLength(1);
	} finally {
		release();
	}
	await settleUntil(() => wrapper.text().includes(second));
	expect(wrapper.text()).toContain(second);
});

test("a change links to affected projects and shows files outside their roots", async () => {
	const state = sampleState();
	state.orgs.get("acme")!.repos.get("api")!.projects = ["docs", "src"].map((root) => ({
		name: root, displayName: root.toUpperCase(), group: "Academy", root, sha: tip!.sha, installations: [],
	}));
	const { calls } = gateway(state);
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${tip!.sha}`);
	await settleUntil(() => wrapper.find("[data-testid=project-impact]").exists());
	const impact = wrapper.get("[data-testid=project-impact]");
	expect(impact.text()).toContain("DOCS");
	expect(impact.text()).not.toContain("SRC");
	expect(impact.text()).toContain("1 outside projects");
	expect(impact.get("a").attributes("href")).toBe("/acme/api/-/p/docs");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/commits/${tip!.sha}/impact`);
	wrapper.unmount();
});

test("a project overview scopes the files and history to its current directory", async () => {
	const state = sampleState();
	state.orgs.get("acme")!.repos.get("api")!.projects = ["docs", "src"].map((root) => ({
		name: root, root, sha: tip!.sha, installations: [],
	}));
	const { calls, fetch } = gateway(state);
	setAccount(sampleOwner());
	const { wrapper, router } = await mountAt("/acme/api/-/p/docs");
	for (const root of ["docs", "src"]) {
		if (root !== "docs") await router.push(`/acme/api/-/p/${root}`);
		const text = `No README in ${root} on main`;
		await settleUntil(() => wrapper.text().includes(text));
		expect(wrapper.text()).toContain(text);
		const browse = wrapper.find("[aria-label=README]").find(`a[href="/acme/api/-/tree/main/${root}"]`);
		expect(browse.text()).toContain("Browse code");
		expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/tree/${tip!.sha}/${root}`);
		expect(fetch.mock.calls.some(([input]) => {
			const url = new URL(String(input), "http://forge.invalid");
			return url.pathname.endsWith("/code/commits") && url.searchParams.get("path") === root;
		})).toBe(true);
	}
	wrapper.unmount();
});

test("a change lists its revisions, and compares with an earlier one", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${middle!.sha}`);
	await settleUntil(() => wrapper.findAll("[data-testid=revision]").length === 2);
	const rows = wrapper.findAll("[data-testid=revision]");
	expect(rows[1]!.attributes("aria-current")).toBe("true");
	expect(wrapper.text()).not.toContain("A newer revision exists");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/revisions/${middle!.change_id}`);

	const compared = await mountAt(`/acme/api/-/change/${middle!.sha}?since=${SAMPLE_EARLIER_REVISION.sha}`);
	await settleUntil(() => compared.wrapper.find("[data-testid=interdiff-summary]").exists() && compared.wrapper.findAll("[data-testid=diff-file]").length > 0);
	expect(compared.wrapper.find("[data-testid=interdiff-summary]").text()).toContain("since revision 1");
	expect(compared.wrapper.findAll("[data-testid=diff-file]").map((f) => f.attributes("aria-label"))).toEqual(["src/lib.rs"]);
});

test("an earlier revision points at the latest", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${SAMPLE_EARLIER_REVISION.sha}`);
	await settleUntil(() => wrapper.text().includes("A newer revision exists"));
	expect(wrapper.find("[aria-label='Compare with revision 2']").exists()).toBe(false);
});

test("a plain Git commit asks for no revisions", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${tip!.sha}`);
	await settleUntil(() => wrapper.findAll("[data-testid=diff-file]").length > 0);
	expect(calls.some((call) => call.includes("/code/revisions/"))).toBe(false);
	expect(wrapper.find("[data-testid=revision]").exists()).toBe(false);
});

test("an extension's file renderer shows matching files, beside the source, under its decorators", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/blob/main/Cargo.toml");
	await settleUntil(() => wrapper.find("[data-testid=file-renderer]").text().includes("Fixture file view"));
	expect(wrapper.find("[data-testid=file-renderer]").text()).toContain("Cargo.toml");
	await settleUntil(() => wrapper.find("[data-slot='file.decorator']").text().includes("Fixture decorator"));
	const code = wrapper.findAll("[aria-label=View] button").find((b) => b.text() === "Code");
	await code!.trigger("click");
	await settleUntil(() => wrapper.find("[data-testid=code-file]").exists());
	expect(wrapper.find("[data-testid=file-renderer]").exists()).toBe(false);
});

test("a file no renderer matches shows its source, still decorated", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/blob/main/src/main.rs");
	await settleUntil(() => wrapper.find("[data-testid=code-file]").exists());
	expect(wrapper.find("[aria-label=View]").exists()).toBe(false);
	await settleUntil(() => wrapper.find("[data-slot='file.decorator']").text().includes("src/main.rs"));
});

test("a change panel is told the change", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${middle!.sha}`);
	await settleUntil(() => wrapper.find("[data-slot='change.panel']").text().includes("Fixture change panel"));
	expect(wrapper.find("[data-slot='change.panel']").text()).toContain(`change:${middle!.change_id}`);
});

test("search finds file names and lines at the resolved commit, and links each line", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/search?q=routes");
	await settleUntil(() => wrapper.findAll("[data-testid=search-line]").length > 0);
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/search/${tip!.sha}`);
	const files = wrapper.findAll("[data-testid=search-file]").map((f) => f.find("a").text());
	expect(files).toContain("src/lib.rs");
	expect(files).toContain("src/main.rs");
	const line = wrapper.find("[aria-label='src/lib.rs line 2']");
	expect(line.attributes("href")).toBe(`/acme/api/-/blob/${tip!.sha}/src/lib.rs?L=2`);
	expect(wrapper.find("mark").text()).toBe("routes");
});

test("search matches case only when the query has capitals, and file names too", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/search?q=README");
	await settleUntil(() => wrapper.findAll("[data-testid=search-path]").length > 0);
	expect(wrapper.findAll("[data-testid=search-path]").map((p) => p.text())).toEqual(["README.md"]);
	const { wrapper: lower } = await mountAt("/acme/api/-/search?q=Nothing-Here");
	await settleUntil(() => lower.text().includes("Nothing found"));
});

test("search at a branch names that branch's commit", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/search?q=docs&ref=feature/routes");
	await settleUntil(() => calls.some((c) => c.includes("/code/search/")));
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/search/${middle!.sha}`);
	await settleUntil(() => !wrapper.find("[aria-busy=true]").exists());
});

test("Activity lists the repository's events newest first, a page at a time", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/activity");
	await settleUntil(() => wrapper.findAll("[data-testid=activity-row]").length > 0);
	const rows = wrapper.findAll("[data-testid=activity-row]");
	// The push record repeats its ref updates, so the feed leaves it out.
	expect(rows.map((r) => r.attributes("data-type"))).not.toContain("push.accepted");
	expect(rows[0]!.attributes("data-type")).toBe("ref.signatures.checked");
	expect(rows[0]!.text()).toContain("Signature check failed on");
	expect(rows[0]!.text()).toContain("1 commit is not signed");
	expect(rows[1]!.text()).toContain("pushed to");
	expect(rows[1]!.text()).toContain("main");
	expect(rows.at(-1)!.text()).toContain("Repository created");
	expect(calls).toContain("GET /-/api/tree/acme/api/-/activity");
	expect(wrapper.find("nav[aria-label=Repository] [aria-current=page]").text()).toContain("Activity");
});

test("a change with a Jujutsu conflict shows what each side did to the base", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${SAMPLE_CONFLICTED.sha}`);
	await settleUntil(() => wrapper.findAll("[data-testid=conflict-file]").length === 1);
	expect(wrapper.find("[data-testid=conflicted]").text()).toContain("Conflicted");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/conflicts/${SAMPLE_CONFLICTED.sha}`);
	const file = wrapper.find("[data-testid=conflict-file]");
	expect(file.attributes("aria-label")).toBe("README.md");
	expect(file.findAll("[data-testid=conflict-side]").map((s) => s.text())).toEqual(["Side 1", "Side 2"]);
	expect(wrapper.text()).toContain("1 file has an unresolved 2-sided conflict");
});

test("a change without a conflict never asks for one", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${middle!.sha}`);
	await settleUntil(() => wrapper.findAll("[data-testid=diff-file]").length === 2);
	expect(wrapper.find("[data-testid=conflicted]").exists()).toBe(false);
	expect(calls.some((c) => c.includes("/code/conflicts/"))).toBe(false);
});

test("changes carry their bookmarks and tags", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/changes");
	await settleUntil(() => wrapper.findAll("[data-testid=ref-label]").length >= 3);
	const rows = wrapper.findAll("[data-testid=change-row]");
	const labels = (i: number) => rows[i]!.findAll("[data-testid=ref-label]").map((l) => l.text());
	expect(labels(0)).toEqual(["main"]);
	expect(labels(1)).toEqual(["feature/routes"]);
	expect(labels(2)).toEqual(["v0.1.0"]);
	expect(rows[0]!.find("[data-testid=ref-label]").attributes("href")).toBe("/acme/api/-/changes?ref=main");
});

test("a conflicted change's diff leaves out Jujutsu's bookkeeping", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${SAMPLE_CONFLICTED.sha}`);
	await settleUntil(() => wrapper.findAll("[data-testid=conflict-file]").length === 1);
	// The only diffs are the conflict's own, one per side.
	const diffs = wrapper.findAll("[data-testid=diff-file]").map((f) => f.attributes("aria-label"));
	expect(diffs).toEqual(["README.md", "README.md"]);
	expect(wrapper.text()).not.toContain(".jjconflict");
	expect(wrapper.text()).toContain("Side 1: 0 files changed");
});

test("an AsciiDoc file shows its preview, with its includes, and its links stay in the app", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper, router } = await mountAt("/acme/api/-/blob/main/docs/handbook.adoc");
	await settleUntil(() => wrapper.find("[data-testid=asciidoc]").exists());
	const text = wrapper.find("[data-testid=asciidoc]").text();
	expect(text).toContain("The service has no authentication of its own.");
	expect(text).toContain("pub fn routes()");
	expect(text).not.toContain("mod tests");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/blob/${tip!.sha}/docs/parts/configuration.adoc`);
	await wrapper.find("[data-testid=asciidoc] a[data-repo-link]").trigger("click");
	await settleUntil(() => router.currentRoute.value.path !== "/acme/api/-/blob/main/docs/handbook.adoc");
	expect(router.currentRoute.value.path).toBe("/acme/api/-/blob/main/docs/guide.md");
});

test("an AsciiDoc README the Git host's listing leaves out is read and shown", async () => {
	const { fetch } = gateway();
	const answer = fetch.getMockImplementation()!;
	fetch.mockImplementation(async (input, init) => {
		const url = String(input);
		if (url.includes("/code/tree/")) {
			const entry = { name: "README.adoc", type: "blob", mode: "100644", size: 9, sha: "1" };
			return Response.json({ ref: "main", sha: tip!.sha, path: "", entries: [entry] });
		}
		if (url.includes(`/code/blob/${tip!.sha}/README.adoc`)) return Response.json({ contents: "Hello from *AsciiDoc*." });
		return answer(input, init);
	});
	setAccount(sampleOwner());
	for (const path of ["/acme/api", "/acme/api/-/tree"]) {
		const { wrapper } = await mountAt(path);
		await settleUntil(() => wrapper.find("[data-testid=asciidoc]").exists());
		expect(wrapper.find("[aria-label=README]").text()).toContain("README.adoc");
		expect(wrapper.find("[data-testid=asciidoc]").text()).toBe("Hello from AsciiDoc.");
		wrapper.unmount();
	}
});

test("a file address that names a directory opens the directory", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper, router } = await mountAt("/acme/api/-/blob/main/docs");
	await settleUntil(() => wrapper.find("[aria-label=Directory]").exists());
	expect(router.currentRoute.value.path).toBe("/acme/api/-/tree/main/docs");
	expect(wrapper.find("[aria-label=Directory]").text()).toContain("guide.md");
});
