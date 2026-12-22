/**
 * Editing in place and composing: a sidebar property saved on its own and shown at once, a
 * heading renamed in place, a comment composer that empties once posted, a composer that
 * posts what changed and stays open to create more, and a link that opens its page in a
 * dialog from a key.
 */
import { flushPromises } from "@vue/test-utils";
import { afterEach, describe, expect, test, vi } from "vitest";
import { closePageDialog, pageDialog } from "../../../lib/page-dialog.ts";
import type { UiNode } from "../../../lib/tartan-ui.ts";
import { fakeContext, renderDoc } from "./context.ts";

const update = { id: "update", payload: { number: 5 } };

afterEach(() => {
	closePageDialog();
});

describe("a sidebar property editor", () => {
	const node: UiNode = {
		t: "propertyEditor",
		layout: "sidebar",
		defs: [
			{ name: "blocked", kind: "boolean", label: "Blocked" },
			{ name: "status", kind: "select", label: "Status", options: ["todo", "done"] },
		],
		values: { blocked: false, status: "todo" },
		onChange: update,
	};

	test("saves one property as it changes and shows it at once", async () => {
		let finish: () => void = () => undefined;
		const ctx = fakeContext({ run: vi.fn(() => new Promise((resolve) => (finish = () => resolve({ v: 2 })))) as never });
		const w = renderDoc(node, ctx);
		expect(w.find("[data-property-sidebar]").text()).toContain("Status");
		const toggle = w.find("[data-property=blocked] [role=switch]");
		await toggle.trigger("click");
		expect(ctx.run).toHaveBeenCalledWith(update, { number: 5, properties: { blocked: true } });
		// Shown before the action answers.
		expect(w.find("[data-property=blocked] [role=switch]").attributes("aria-checked")).toBe("true");
		finish();
		await flushPromises();
	});

	test("goes back to the saved value when the save fails", async () => {
		const ctx = fakeContext({ run: vi.fn(async () => Promise.reject(new Error("refused"))) as never });
		const w = renderDoc(node, ctx);
		await w.find("[data-property=blocked] [role=switch]").trigger("click");
		await flushPromises();
		expect(w.find("[data-property=blocked] [role=switch]").attributes("aria-checked")).toBe("false");
	});

	test("is read only without the right", () => {
		const w = renderDoc(node, fakeContext({ may: () => false }));
		expect(w.find("[data-read-only-properties]").exists()).toBe(true);
		expect(w.find("[data-property=blocked] [role=switch]").attributes("disabled")).toBeDefined();
	});
});

describe("a heading edited in place", () => {
	test("posts the new text under its name", async () => {
		const ctx = fakeContext();
		const w = renderDoc({ t: "heading", text: "Crash on push", subtitle: "#5", name: "title", onSave: update }, ctx);
		expect(w.text()).toContain("#5");
		await w.find("[data-editable-heading] [role=button]").trigger("click");
		const field = w.find("[data-editable-heading] input, [data-editable-heading] textarea");
		await field.setValue("Crash on push over HTTP/2");
		await field.trigger("keydown", { key: "Enter" });
		await flushPromises();
		expect(ctx.run).toHaveBeenCalledWith(update, { number: 5, title: "Crash on push over HTTP/2" });
		expect(w.text()).toContain("Crash on push over HTTP/2");
	});

	test("is a plain heading without the right", () => {
		const w = renderDoc({ t: "heading", text: "Crash", name: "title", onSave: update }, fakeContext({ may: () => false }));
		expect(w.find("[data-editable-heading]").exists()).toBe(false);
		expect(w.find("h2").text()).toBe("Crash");
	});
});

describe("a comment composer", () => {
	test("posts the text and empties", async () => {
		const ctx = fakeContext();
		const comment = { id: "comment", payload: { number: 5 } };
		const w = renderDoc({ t: "markdownEditor", name: "body", value: "", variant: "composer", submitText: "Comment", onSave: comment }, ctx);
		const area = w.find("[data-composer] textarea");
		await area.setValue("Same here");
		await w.findAll("button").find((b) => b.text() === "Comment")!.trigger("click");
		await flushPromises();
		expect(ctx.run).toHaveBeenCalledWith(comment, { number: 5, body: "Same here" });
		expect((w.find("[data-composer] textarea").element as HTMLTextAreaElement).value).toBe("");
	});

	test("shows nothing to those who may not comment", () => {
		const w = renderDoc(
			{ t: "markdownEditor", name: "body", value: "", variant: "composer", onSave: { id: "comment" } },
			fakeContext({ may: () => false }),
		);
		expect(w.find("[data-composer]").exists()).toBe(false);
	});
});

describe("a composer", () => {
	const create = { id: "create" };
	const node: UiNode = {
		t: "compose",
		title: { name: "_title", placeholder: "Issue title" },
		body: { name: "_body" },
		defs: [{ name: "blocked", kind: "boolean", label: "Blocked" }],
		values: {},
		submit: { text: "Create issue", action: create },
		more: "Create more",
	};

	test("posts the title, body and the properties set, and follows the result", async () => {
		const ctx = fakeContext();
		const w = renderDoc(node, ctx);
		await w.find("[data-compose-title]").setValue("Crash");
		await w.find("[data-property=blocked] [role=switch]").trigger("click");
		await w.find("form[data-compose]").trigger("submit");
		await flushPromises();
		expect(ctx.run).toHaveBeenCalledWith(create, { _title: "Crash", _body: "", properties: { blocked: true } }, { follow: true });
	});

	test("asks for a title first", async () => {
		const ctx = fakeContext();
		const w = renderDoc(node, ctx);
		await w.find("form[data-compose]").trigger("submit");
		expect(ctx.run).not.toHaveBeenCalled();
		expect(w.text()).toContain("Give it a title.");
	});

	test("stays open and empties to create more", async () => {
		const ctx = fakeContext();
		const w = renderDoc(node, ctx);
		const more = w.findAll("[role=switch]").find((s) => !s.element.closest("[data-property]"))!;
		await more.trigger("click");
		await w.find("[data-compose-title]").setValue("One");
		await w.find("form[data-compose]").trigger("keydown", { key: "Enter", ctrlKey: true });
		await flushPromises();
		expect(ctx.run).toHaveBeenCalledWith(create, { _title: "One", _body: "" }, { follow: false });
		expect((w.find("[data-compose-title]").element as HTMLTextAreaElement).value).toBe("");
	});
});

describe("a link to a dialog", () => {
	test("opens its page in the dialog on a click or its key", async () => {
		const w = renderDoc({ t: "link", text: "New issue", href: "new", variant: "primary", icon: "plus", dialog: true, shortcut: "c" });
		const link = w.find("a");
		expect(link.attributes("href")).toBe("/acme/api/test/new");
		expect(link.attributes("aria-keyshortcuts")).toBe("c");
		const go = vi.spyOn(w.vm.$router, "push");
		await link.trigger("click", { button: 0 });
		expect(pageDialog.path).toBe("/acme/api/test/new");
		expect(go, "the page behind the dialog stays").not.toHaveBeenCalled();
		closePageDialog();
		document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "c", bubbles: true }));
		expect(pageDialog.path).toBe("/acme/api/test/new");
		closePageDialog();
		// Not while typing.
		const input = document.createElement("input");
		document.body.append(input);
		input.dispatchEvent(new KeyboardEvent("keydown", { key: "c", bubbles: true }));
		expect(pageDialog.path).toBeNull();
		input.remove();
		w.unmount();
	});
});
