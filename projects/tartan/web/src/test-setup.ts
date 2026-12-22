/**
 * Every test starts with no caller known, no people cached and the in-memory gateway as
 * `fetch`, so no test reaches the network; a test that needs another gateway stubs `fetch`
 * itself.
 */

import { enableAutoUnmount } from "@vue/test-utils";
import { afterEach, beforeEach, vi } from "vitest";
import { setAccount } from "./lib/account.ts";
import { registry } from "./lib/client.ts";
import { resetPeople } from "./lib/people.ts";
import { createSandboxFetch } from "./lib/sandbox.ts";

enableAutoUnmount(afterEach);

// happy-dom has no workers, so tests convert AsciiDoc in place.
vi.mock("./lib/asciidoc-worker.ts", async () => {
	const { convertAsciidoc } = await import("./lib/asciidoc-convert.ts");
	return { convertInWorker: convertAsciidoc };
});

beforeEach(() => {
	vi.unstubAllGlobals();
	vi.stubGlobal("fetch", createSandboxFetch());
	setAccount(null, "unknown");
	resetPeople();
	registry.clear();
});
