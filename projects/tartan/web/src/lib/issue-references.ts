/** Link only complete issue keys in sanitised Markdown. A broken qualified reference
 * must never be retried against the repository that owns the text. */
import { openOutside } from "./html.ts";

type Resolve = (path: string, keys: string[], signal: AbortSignal) => Promise<Record<string, string>>;

// Delimiters exclude path segments, identifiers, URLs and fragments. Check the
// complete path and number before asking the gateway about a destination.
const candidate = /(?:^|(?<=[\s([{"'“‘]))(?:([a-z0-9/-]{1,1024})#)?([A-Z][A-Z0-9]{0,9}-([1-9][0-9]{0,9}))(?=$|[\s)\]}"'”’,!?;:]|\.(?=\s|$|[)"'”’\]]))/gu;
const slug = /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/;
const route = /^([a-z0-9][a-z0-9._-]{0,99})\/x\/issues\.tartan\.rawkode\.academy\/([1-9][0-9]*)$/;
const batchSize = 20;

interface Mention {
	start: number;
	text: string;
	path: string;
	key: string;
	number: string;
}

function* mentions(text: string, repo: string): Generator<Mention> {
	for (const match of text.matchAll(candidate)) {
		const [, target, key, number] = match;
		if (Number(number) > 2147483647 || (target && !target.split("/").every((s) => slug.test(s)))) continue;
		yield { start: match.index, text: match[0], path: target ?? repo, key: key!, number: number! };
	}
}

/** No results outlive a render or cross account boundaries. A lookup failure only
 * affects its own batch. Always show the author's original spelling. */
export async function linkIssueReferences(html: string, repo: string, resolve: Resolve, signal: AbortSignal): Promise<string> {
	const template = document.createElement("template");
	template.innerHTML = html;
	const walker = document.createTreeWalker(template.content, NodeFilter.SHOW_TEXT);
	const nodes = new Map<Text, Mention[]>();
	const targets = new Map<string, Set<string>>();
	let node: Node | null;
	while ((node = walker.nextNode())) {
		if (node.parentElement?.closest("a,code,pre,kbd,samp,textarea,svg,math")) continue;
		const found = [...mentions(node.textContent ?? "", repo)];
		if (!found.length) continue;
		nodes.set(node as Text, found);
		for (const { path, key } of found) {
			if (!targets.has(path)) targets.set(path, new Set());
			targets.get(path)!.add(key);
		}
	}
	if (!nodes.size) return html;
	const links = new Map<string, string>();
	const batches = [...targets].flatMap(([path, set]) => {
		const keys = [...set];
		return Array.from({ length: Math.ceil(keys.length / batchSize) }, (_, i) => ({
			path, keys: keys.slice(i * batchSize, (i + 1) * batchSize),
		}));
	});
	// Bound concurrent reads even for long documents referencing many repositories.
	for (let i = 0; i < batches.length && !signal.aborted; i += 4) {
		await Promise.all(batches.slice(i, i + 4).map(async ({ path, keys }) => {
			try {
				const result = await resolve(path, keys, signal);
				for (const key of keys) {
					if (typeof result[key] === "string") links.set(path + "#" + key, result[key]!);
				}
			} catch { /* Missing, unreadable and offline targets all stay as written. */ }
		}));
	}
	if (signal.aborted || !links.size) return html;
	for (const [node, occurrences] of nodes) {
		const original = node.data;
		const fragment = document.createDocumentFragment();
		let cursor = 0;
		for (const { start, text, path, key, number } of occurrences) {
			const href = links.get(path + "#" + key);
			const base = "/" + path + "/-/p/";
			if (!href?.startsWith(base) || route.exec(href.slice(base.length))?.[2] !== number) continue;
			const anchor = document.createElement("a");
			anchor.textContent = text;
			anchor.setAttribute("href", href);
			openOutside(anchor);
			fragment.append(original.slice(cursor, start), anchor);
			cursor = start + text.length;
		}
		if (cursor) {
			fragment.append(original.slice(cursor));
			node.replaceWith(fragment);
		}
	}
	return template.innerHTML;
}
