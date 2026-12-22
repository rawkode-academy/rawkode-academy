/**
 * Converts one AsciiDoc document away from the page: no access to it, no network, and
 * `asciidoc-worker.ts` can stop it. The page reads the files it asks for.
 */

import { convertAsciidoc } from "./asciidoc-convert.ts";
import type { FromWorker, ToWorker } from "./asciidoc-worker.ts";

// Asciidoctor fetches some files itself, such as inline SVGs. Nothing here may.
globalThis.fetch = () => Promise.reject(new TypeError("documents cannot load anything"));

const send = (message: FromWorker) => globalThis.postMessage(message);
const waiting = new Map<string, (text: string | undefined) => void>();
const read = (path: string) =>
	new Promise<string | undefined>((resolve) => {
		waiting.set(path, resolve);
		send({ kind: "read", path });
	});

globalThis.addEventListener("message", ({ data }: MessageEvent<ToWorker>) => {
	if (data.kind === "file") {
		waiting.get(data.path)?.(data.text);
		waiting.delete(data.path);
		return;
	}
	convertAsciidoc(data.source, data.path, read).then(
		(html) => send({ kind: "done", html }),
		() => send({ kind: "failed" }),
	);
});
