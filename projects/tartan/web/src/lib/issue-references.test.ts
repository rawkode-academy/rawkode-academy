import { describe, expect, it, vi } from "vitest";
import { renderMarkdown } from "./markdown.ts";
import { linkIssueReferences } from "./issue-references.ts";

const link = (path: string, number: string) => "/" + path + "/-/p/" + (path === "acme/store" ? "site" : "docs") + "/x/issues.tartan.rawkode.academy/" + number;
const read = (path: string, keys: string[]) => Promise.resolve(Object.fromEntries(keys.map((key) => [key, link(path, key.split("-")[1]!)])));
const render = (text: string, lookup = read, signal = new AbortController().signal) =>
	linkIssueReferences(renderMarkdown(text), "acme/store", lookup, signal);

describe("issue links", () => {
	it("resolves one spelling against two independent owners and keeps punctuation outside", async () => {
		const lookup = vi.fn(read);
		const source = "See (WEB-1), then other/team/wiki#WEB-1. Revisit WEB-1.";
		const html = await render(source, lookup);
		const doc = document.createElement("div");
		doc.innerHTML = html;
		expect(doc.textContent?.trim()).toBe(source);
		expect([...doc.querySelectorAll("a")].map(a => [a.textContent, a.getAttribute("href")])).toEqual([
			["WEB-1", link("acme/store","1")],
			["other/team/wiki#WEB-1", link("other/team/wiki","1")],
			["WEB-1", link("acme/store","1")],
		]);
		expect(lookup).toHaveBeenCalledTimes(2);
		expect(doc.querySelector("a")?.getAttribute("rel")).toBe("noopener noreferrer");
	});

	it("leaves existing markup, names, malformed paths, partial keys and URLs alone", async () => {
		const lookup = vi.fn(read);
		const source = "web-1 WEB-01 WEB-0 WEB-+3 WEB-2147483648 WEB-1-abc bad//repo#WEB-1 other//WEB-1 #1 site#1 [WEB-1](https://example.org) ![WEB-1](https://example.org/a.png) https://example.org/#WEB-1 `WEB-1`\n\n```\nWEB-1\n```";
		expect(await render(source, lookup)).toBe(renderMarkdown(source));
		expect(lookup).not.toHaveBeenCalled();
	});

	it("hides a missing or inaccessible destination without retrying its key locally", async () => {
		const lookup = vi.fn(async () => { throw new Error("not found"); });
		const text = "other/wiki#WEB-1";
		expect(await render(text, lookup)).toBe(renderMarkdown(text));
		expect(lookup).toHaveBeenCalledExactlyOnceWith("other/wiki", ["WEB-1"], expect.any(AbortSignal));
	});

	it("only links the expected same-origin numeric issue path", async () => {
		for (const value of ["javascript:alert(1)", "https://example.com", link("other/wiki","1"), link("acme/store","2")]) {
			expect(await render("WEB-1", async () => ({"WEB-1":value}))).toBe(renderMarkdown("WEB-1"));
		}
	});

	it("discards stale results and limits batch size", async () => {
		const source = Array.from({length:45},(_,n) => "X-" + (n+1)).join(" ");
		const lookup = vi.fn(read);
		const ctrl = new AbortController();
		const pending = render(source, lookup, ctrl.signal);
		ctrl.abort();
		expect(await pending).toBe(renderMarkdown(source));
		expect(lookup.mock.calls.map(([,keys])=>keys.length)).toEqual([20,20,5]);
	});
});
