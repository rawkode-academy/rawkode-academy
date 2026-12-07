import { describe, expect, test } from "vitest";
import { composePayload, draftProblem, emptyDraft } from "./compose.ts";
import type { ComposeNode } from "./tartan-ui.ts";

const node: ComposeNode = {
	t: "compose",
	title: { name: "_title", maxLength: 10 },
	body: { name: "_body" },
	defs: [
		{ name: "status", kind: "select", options: ["todo", "done"], default: "todo" },
		{ name: "tags", kind: "multiselect", options: ["a", "b"] },
		{ name: "estimate", kind: "number", max: 5 },
	],
	values: { status: "todo" },
	submit: { text: "Create issue", action: { id: "create", payload: { project: "web" } } },
};

describe("compose", () => {
	test("posts the title, body and only the properties changed from the defaults", () => {
		const draft = emptyDraft(node);
		draft.title = "  Crash ";
		draft.body = "steps";
		draft.values.tags = ["b"];
		expect(composePayload(node, draft)).toEqual({
			project: "web",
			_title: "Crash",
			_body: "steps",
			properties: { tags: ["b"] },
		});
		draft.values.status = "done";
		draft.values.tags = [];
		expect(composePayload(node, draft).properties).toEqual({ status: "done" });
		draft.values.status = null;
		expect(composePayload(node, draft)).not.toHaveProperty("properties");
	});

	test("explains what keeps it from being submitted", () => {
		const draft = emptyDraft(node);
		expect(draftProblem(node, draft)).toBe("Give it a title.");
		draft.title = "x".repeat(11);
		expect(draftProblem(node, draft)).toMatch(/at most 10/);
		draft.title = "ok";
		draft.values.estimate = 9;
		expect(draftProblem(node, draft)).toBe("estimate: At most 5.");
		draft.values.estimate = 3;
		expect(draftProblem(node, draft)).toBeNull();
	});

	test("a fresh draft does not share the node's values", () => {
		const draft = emptyDraft({ ...node, values: { tags: ["a"] } });
		(draft.values.tags as string[]).push("b");
		expect(emptyDraft({ ...node, values: { tags: ["a"] } }).values.tags).toEqual(["a"]);
	});
});
