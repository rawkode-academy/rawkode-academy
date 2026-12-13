// Transpiles an extension package's component.wasm with jco into `<out>/<name>.js` and its core
// modules, and copies its manifest and migrations beside them.
//
//   node transpile-extension.mjs <jco install prefix> <package dir> <out dir> <name>
import { cp, mkdir, readFile, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [prefix, pkg, out, name] = process.argv.slice(2);
const require = createRequire(path.join(prefix, "package.json"));
const { transpile } = await import(pathToFileURL(require.resolve("@bytecodealliance/jco-transpile")).href);

const { files } = await transpile(path.join(pkg, "component.wasm"), {
	name,
	outDir: out,
	// Core modules are compiled asynchronously (browsers refuse large synchronous compiles);
	// the exports themselves are synchronous, as the world is.
	instantiation: { tag: "async" },
	noTypescript: true,
	noNodejsCompat: true,
	base64Cutoff: 0,
	minify: true,
});
await mkdir(out, { recursive: true });
for (const [file, data] of Object.entries(files)) {
	await mkdir(path.dirname(file), { recursive: true });
	await writeFile(file, data);
}
await cp(path.join(pkg, "tartan.json"), path.join(out, "tartan.json"));
const manifest = JSON.parse(await readFile(path.join(pkg, "tartan.json"), "utf8"));
if (manifest.storage?.migrations?.length) {
	await cp(path.join(pkg, "migrations"), path.join(out, "migrations"), { recursive: true });
}
