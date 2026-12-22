import { describe, expect, test } from "vitest";
import { MAX_INCLUDES } from "./asciidoc-convert.ts";
import { renderAsciidoc } from "./asciidoc.ts";
import { readmeOf, resolveRepoPath, type TreeEntry, type TreeListing } from "./code.ts";

const render = async (source: string, files: Record<string, string> = {}, path = "docs/index.adoc") => {
	const reads: string[] = [];
	const html = await renderAsciidoc({
		source,
		path,
		read: async (file) => {
			reads.push(file);
			return files[file];
		},
		link: (file) => `/acme/api/-/blob/main/${file}`,
		raw: (file) => `/raw/${file}?raw`,
	});
	const page = document.createElement("div");
	page.innerHTML = html;
	return { page, reads, text: page.textContent ?? "" };
};

describe("includes", () => {
	test("read files relative to the file that includes them, and shift their headings", async () => {
		const { page, reads, text } = await render("= Guide\n\ninclude::parts/setup.adoc[leveloffset=+1]\n", {
			"docs/parts/setup.adoc": "= Setup\n\nInstall it.\n\ninclude::../../shared/end.adoc[]\n",
			"shared/end.adoc": "Done.\n",
		});
		expect(text).toContain("Guide");
		expect(page.querySelector("h2")?.textContent).toBe("Setup");
		expect(text).toContain("Done.");
		expect(reads).toEqual(["docs/parts/setup.adoc", "shared/end.adoc"]);
	});

	test("take the tags or lines asked for", async () => {
		const files = { "src/lib.rs": "use a;\n// tag::run[]\nfn run() {}\n// end::run[]\nfn other() {}\n" };
		const block = (attrs: string) => `----\ninclude::../src/lib.rs[${attrs}]\n----\n`;
		expect((await render(block("tag=run"), files)).text.trim()).toBe("fn run() {}");
		expect((await render(block("lines=1;5"), files)).text.trim()).toBe("use a;\nfn other() {}");
	});

	test("say so when a file is missing, unless it is optional", async () => {
		expect((await render("include::gone.adoc[]\n")).text).toContain("Unresolved directive in index.adoc - include::gone.adoc[]");
		expect((await render("Before.\n\ninclude::gone.adoc[opts=optional]\n")).text.trim()).toBe("Before.");
	});

	test("never leave the repository", async () => {
		const { page, reads, text } = await render(
			":allow-uri-read:\n:cache-uri!:\n\ninclude::../../secret.adoc[]\n\ninclude::file:///etc/passwd[]\n\ninclude::https://example.com/x.adoc[]\n",
		);
		expect(reads).toEqual([]);
		expect(text).toContain("Unresolved directive in index.adoc - include::../../secret.adoc[]");
		expect(page.querySelector("a")?.getAttribute("href")).toBe("https://example.com/x.adoc");
	});

	test("end when files include themselves", async () => {
		const loop = "x\n\ninclude::loop.adoc[]\n\ninclude::loop.adoc[]\n";
		const { page, reads } = await render(loop, { "docs/loop.adoc": loop });
		expect(reads).toEqual(["docs/loop.adoc"]);
		expect([...page.querySelectorAll("p")].filter((p) => p.textContent === "x").length).toBeLessThanOrEqual(MAX_INCLUDES + 1);
	});

	test("show in place that a file could not be read", async () => {
		const read = () => Promise.reject(new Error("offline"));
		const same = (path: string) => path;
		const html = await renderAsciidoc({ source: "Kept.\n\ninclude::a.adoc[]\n", path: "a/b.adoc", read, link: same, raw: same });
		expect(html).toContain("Kept.");
		expect(html).toContain("Unresolved directive");
	});
});

test("relative links and images lead into the repository; others open outside", async () => {
	const { page } = await render(
		"xref:other.adoc#part[Other] link:../src/[Source] link:/LICENSE[Licence] link:../../up[Up] https://example.com[Away] <<here>>\n\nimage::img/a%20b.png[]\n\nimage::https://example.com/c.png[]\n\n[#here]\nHere.\n",
	);
	expect([...page.querySelectorAll("a")].map((a) => [a.getAttribute("href"), a.getAttribute("target")])).toEqual([
		["/acme/api/-/blob/main/docs/other.adoc#part", null],
		["/acme/api/-/blob/main/src", null],
		["/acme/api/-/blob/main/LICENSE", null],
		[null, null],
		["https://example.com", "_blank"],
		["#here", null],
	]);
	expect([...page.querySelectorAll("img")].map((img) => img.getAttribute("src"))).toEqual([
		"/raw/docs/img/a b.png?raw",
		"https://example.com/c.png",
	]);
});

// happy-dom runs only part of DOMPurify, so this covers what the renderer adds to it.
test("a document runs no scripts", async () => {
	const { page } = await render("++++\n<p>ok</p><script>alert(1)</script>\n++++\n");
	expect(page.querySelector("script")).toBeNull();
	expect(page.textContent).toContain("ok");
});

test("attributes built from each other stop growing", async () => {
	const names = "abcdefghijklmnopqrstuvwxyz".split("");
	const source = [":a: xxxxxxxxxx", ...names.slice(1).map((name, i) => `:${name}: {${names[i]}}{${names[i]}}`), "", "{z}"].join("\n");
	expect((await render(source)).text.length).toBeLessThan(5000);
});

test("only pictures may come from other sites", async () => {
	const { page } = await render("video::https://example.com/v.mp4[]\n\nvideo::v.mp4[]\n\nimage::https://example.com/i.png[]\n");
	expect([...page.querySelectorAll("video")].map((video) => video.getAttribute("src"))).toEqual([null, "/raw/docs/v.mp4?raw"]);
	expect(page.querySelector("img")?.getAttribute("referrerpolicy")).toBe("no-referrer");
});

test("a code block keeps its language", async () => {
	const { page } = await render("[source,rust]\n----\nfn main() {}\n----\n");
	expect(page.querySelector("pre code")?.getAttribute("data-lang")).toBe("rust");
});

test("a path resolves from its directory, and never above the root", () => {
	expect(resolveRepoPath("docs/a", "../b.adoc")).toBe("docs/b.adoc");
	expect(resolveRepoPath("docs", "/x/./y")).toBe("x/y");
	expect(resolveRepoPath("docs", "../..")).toBeNull();
});

test("an AsciiDoc README comes after Markdown and before plain text", () => {
	const entry = (name: string): TreeEntry => ({ name, type: "blob", mode: "100644", size: 1, sha: "1" });
	const listing = (names: string[], readme?: string): TreeListing => ({
		ref: "main", sha: "1", path: "", entries: names.map(entry), readme: readme ? { name: readme, contents: "x" } : undefined,
	});
	expect(readmeOf(listing(["README.adoc"]))).toEqual({ name: "README.adoc" });
	expect(readmeOf(listing(["README.adoc", "README.md"], "README.md"))?.name).toBe("README.md");
	expect(readmeOf(listing(["readme.asciidoc", "README.txt"], "README.txt"))?.name).toBe("readme.asciidoc");
	expect(readmeOf(listing(["a.adoc"]))).toBeUndefined();
});
