import { describe as group, expect, it } from "vitest";
import { describe, shortRef, shown, type ActivityEvent } from "./activity.ts";

const event = (type: string, data: Record<string, unknown>): ActivityEvent => ({ id: "e", seq: 1, type, at_ms: 0, data });
const zero = "0".repeat(40);
const sha = "a".repeat(40);

group("activity lines", () => {
	it("words branch and tag updates with who pushed", () => {
		const created = describe(event("ref.updated", { action: "create", ref_type: "branch", ref_name: "refs/heads/main", old: zero, new: sha, pusher: "acct_1" }));
		expect(created).toMatchObject({ text: "created branch", ref: "main", actor: "acct_1", sha });
		const pushed = describe(event("ref.updated", { action: "update", ref_name: "refs/heads/feature/x", old: sha, new: sha }));
		expect(pushed).toMatchObject({ text: "pushed to", ref: "feature/x", sha });
		const deleted = describe(event("ref.updated", { action: "delete", ref_name: "refs/tags/v1", old: sha, new: zero }));
		expect(deleted).toMatchObject({ text: "deleted tag", ref: "v1", gone: true });
		expect(deleted.sha).toBeUndefined();
	});

	it("explains a completed, partial or refused project index", () => {
		expect(describe(event("projects.indexed", { sha, count: 75 }))).toMatchObject({
			sha, tone: "success", text: "Indexed 75 cuenv projects",
		});
		expect(describe(event("projects.indexed", { sha, count: 1, problemCount: 2 }))).toMatchObject({
			sha, tone: "warning", detail: "2 problems during discovery or configuration",
		});
		expect(describe(event("projects.refused", { sha, problems: ["Bad module"] }))).toMatchObject({
			tone: "warning", detail: "Bad module",
		});
	});

	it("tones signature checks and configuration by outcome", () => {
		expect(describe(event("ref.signatures.checked", { ref_name: "refs/heads/main", compliant: true, objects_count: 2 }))).toMatchObject({
			tone: "success",
			text: "Signatures checked (2 commits) on",
		});
		expect(describe(event("ref.signatures.checked", { ref_name: "refs/heads/main", compliant: false, problem: "unsigned" }))).toMatchObject({
			tone: "danger",
			detail: "unsigned",
		});
		expect(describe(event("config.refused", { sha, problems: ["a", "b"] }))).toMatchObject({ tone: "warning", detail: "a; b" });
		expect(describe(event("config.applied", { sha, changes: [{}] })).text).toBe("Configuration applied: 1 extension changed");
		expect(describe(event("extension.installed", { extension_id: "issues" })).text).toBe("Extension issues installed");
		expect(describe(event("something.new", {})).text).toBe("something.new");
	});

	it("leaves out push records and shortens ref names", () => {
		expect(shown(event("push.accepted", {}))).toBe(false);
		expect(shown(event("ref.updated", {}))).toBe(true);
		expect(shortRef("refs/heads/a/b")).toBe("a/b");
	});
});
