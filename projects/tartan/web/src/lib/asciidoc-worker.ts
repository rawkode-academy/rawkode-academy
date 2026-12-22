/** Runs the AsciiDoc converter in a worker of its own for each document, for a limited time. */

import type { ReadFile } from "./asciidoc-convert.ts";

export type ToWorker = { kind: "convert"; source: string; path: string } | { kind: "file"; path: string; text: string | undefined };
export type FromWorker = { kind: "read"; path: string } | { kind: "done"; html: string } | { kind: "failed" };

/** How long a document may take to convert, not counting the time its files take to arrive. */
const TIME_LIMIT_MS = 10_000;

export const convertInWorker = (source: string, path: string, read: ReadFile, signal?: AbortSignal): Promise<string> =>
	new Promise((resolve, reject) => {
		signal?.throwIfAborted();
		const worker = new Worker(new URL("./asciidoc.worker.ts", import.meta.url), { type: "module" });
		let timer: ReturnType<typeof setTimeout> | undefined;
		const settle = (finish: () => void) => {
			clearTimeout(timer);
			signal?.removeEventListener("abort", abort);
			worker.terminate();
			finish();
		};
		const fail = (message: string) => settle(() => reject(new Error(message)));
		const abort = () => settle(() => reject(signal?.reason));
		// The converter waits for each file before it goes on, so its time only runs in between.
		let left = TIME_LIMIT_MS;
		let since = 0;
		const send = (message: ToWorker) => {
			since = performance.now();
			timer = setTimeout(() => fail("This document takes too long to render. Its source is still readable."), left);
			worker.postMessage(message);
		};
		signal?.addEventListener("abort", abort);
		worker.addEventListener("error", () => fail("This document could not be rendered."));
		worker.addEventListener("message", ({ data }: MessageEvent<FromWorker>) => {
			clearTimeout(timer);
			left = Math.max(0, left - (performance.now() - since));
			if (data.kind === "done") return settle(() => resolve(data.html));
			if (data.kind === "failed") return fail("This document could not be rendered.");
			const file = data.path;
			read(file).then(
				(text) => {
					if (!signal?.aborted) send({ kind: "file", path: file, text });
				},
				(error: unknown) => settle(() => reject(error)),
			);
		});
		send({ kind: "convert", source, path });
	});
