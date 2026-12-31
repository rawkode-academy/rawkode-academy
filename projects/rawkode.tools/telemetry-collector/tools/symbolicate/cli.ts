import { readFileSync } from "node:fs";
import { buildSymbolKey, type SymbolKind } from "./keys";
import {
	DEFAULT_R2_ENDPOINT,
	DEFAULT_SYMBOLS_BUCKET,
	LocalDirR2Store,
	SigV4R2Store,
	type R2Store,
} from "./r2";
import { Symbolicator, type ErrorRecord } from "./symbolicate";
import {
	prepareJsSourceMap,
	prepareNativeSym,
	uploadSymbol,
	type PathRemap,
} from "./upload";

const commandFlags = {
	resolve: {
		booleans: new Set(["--json", "--help", "-h"]),
		values: new Set(["--input", "--local-dir", "--project", "--release"]),
	},
	upload: {
		booleans: new Set(["--dry-run", "--help", "-h"]),
		values: new Set([
			"--kind",
			"--project",
			"--release",
			"--file",
			"--debug-id",
			"--remap-path-prefix",
			"--local-dir",
		]),
	},
} as const;

function parseArgs(argv: readonly string[]): {
	command: "resolve" | "upload";
	flags: Map<string, string[]>;
	booleans: Set<string>;
} {
	const args = [...argv];
	let command: "resolve" | "upload" = "resolve";
	if (args[0] !== undefined && !args[0].startsWith("-")) {
		if (args[0] === "resolve" || args[0] === "upload") {
			command = args.shift()! as "resolve" | "upload";
		} else {
			throw new Error(`Unknown command: ${args[0]}`);
		}
	}
	const allowed = commandFlags[command];
	const flags = new Map<string, string[]>();
	const booleans = new Set<string>();
	for (let i = 0; i < args.length; i++) {
		const arg = args[i]!;
		if (arg === "--help" || arg === "-h") {
			booleans.add(arg);
			continue;
		}
		if (!arg.startsWith("--")) {
			throw new Error(`Unexpected argument: ${arg}`);
		}
		const eq = arg.indexOf("=");
		if (eq >= 0) {
			const name = arg.slice(0, eq);
			if (!allowed.values.has(name)) {
				throw new Error(`Unknown flag for ${command}: ${name}`);
			}
			const val = arg.slice(eq + 1);
			const list = flags.get(name) ?? [];
			list.push(val);
			flags.set(name, list);
			continue;
		}
		if (allowed.booleans.has(arg)) {
			booleans.add(arg);
			continue;
		}
		if (!allowed.values.has(arg)) {
			throw new Error(`Unknown flag for ${command}: ${arg}`);
		}
		const next = args[++i];
		if (next === undefined) {
			throw new Error(`Missing value for flag ${arg}`);
		}
		const list = flags.get(arg) ?? [];
		list.push(next);
		flags.set(arg, list);
	}
	return { command, flags, booleans };
}

function getOne(flags: Map<string, string[]>, name: string): string | undefined {
	const values = flags.get(name);
	if (!values || values.length === 0) return undefined;
	if (values.length > 1) throw new Error(`Flag ${name} may only be specified once`);
	return values[0];
}

function parseRemaps(values: readonly string[]): PathRemap[] {
	return values.map((entry) => {
		const eq = entry.indexOf("=");
		if (eq <= 0) {
			throw new Error(`Invalid --remap-path-prefix "${entry}"; expected <from>=<to>`);
		}
		return [entry.slice(0, eq), entry.slice(eq + 1)] as const;
	});
}

function parseRecords(rawText: string): ErrorRecord[] {
	const trimmed = rawText.trim();
	if (!trimmed) return [];
	if (trimmed.startsWith("[")) {
		const arr = JSON.parse(trimmed) as unknown;
		if (!Array.isArray(arr)) throw new Error("Expected JSON array");
		return arr as ErrorRecord[];
	}
	try {
		const single = JSON.parse(trimmed) as unknown;
		if (single && typeof single === "object" && !Array.isArray(single)) {
			return [single as ErrorRecord];
		}
	} catch {
		// Fall through to JSONL parsing.
	}
	return trimmed
		.split(/\r?\n/)
		.map((line) => line.trim())
		.filter(Boolean)
		.map((line) => JSON.parse(line) as ErrorRecord);
}

function makeStore(mode: "read" | "write", localDir?: string): R2Store {
	if (localDir) return new LocalDirR2Store(localDir);
	const accessKeyId =
		mode === "read"
			? process.env.SYMBOLS_READ_ACCESS_KEY_ID
			: process.env.SYMBOLS_WRITE_ACCESS_KEY_ID;
	const secretAccessKey =
		mode === "read"
			? process.env.SYMBOLS_READ_SECRET_ACCESS_KEY
			: process.env.SYMBOLS_WRITE_SECRET_ACCESS_KEY;
	if (!accessKeyId || !secretAccessKey) {
		const prefix = mode === "read" ? "SYMBOLS_READ" : "SYMBOLS_WRITE";
		throw new Error(
			`Missing ${prefix}_ACCESS_KEY_ID or ${prefix}_SECRET_ACCESS_KEY (or pass --local-dir)`,
		);
	}
	return new SigV4R2Store({
		endpoint: process.env.R2_ENDPOINT || DEFAULT_R2_ENDPOINT,
		bucket: process.env.R2_BUCKET || DEFAULT_SYMBOLS_BUCKET,
		accessKeyId,
		secretAccessKey,
	});
}

function printUsage(): void {
	console.log(`Usage:
  symbolicate [resolve] [--input <file>] [--local-dir <dir>] [--project <p>] [--release <r>] [--json]
  symbolicate upload --kind <js|native> --project <p> --release <r> --file <path> [--debug-id <id>] [--remap-path-prefix <from>=<to>] [--local-dir <dir>] [--dry-run]`);
}

async function run(): Promise<void> {
	const { command, flags, booleans } = parseArgs(process.argv.slice(2));
	if (booleans.has("--help") || booleans.has("-h")) {
		printUsage();
		return;
	}

	if (command === "upload") {
		const kind = getOne(flags, "--kind");
		const project = getOne(flags, "--project");
		const release = getOne(flags, "--release");
		const filePath = getOne(flags, "--file");
		const debugId = getOne(flags, "--debug-id");
		const localDir = getOne(flags, "--local-dir");
		const remaps = parseRemaps(flags.get("--remap-path-prefix") ?? []);

		if ((kind !== "js" && kind !== "native") || !project || !release || !filePath) {
			throw new Error("upload requires --kind <js|native>, --project, --release, and --file");
		}
		const input = readFileSync(filePath, "utf8");
		if (booleans.has("--dry-run")) {
			const prepared =
				kind === "js"
					? prepareJsSourceMap(input, { debugId, remaps })
					: prepareNativeSym(input, { debugId, remaps });
			const validated = buildSymbolKey({
				kind,
				project,
				release,
				debug_id: prepared.debugId,
			});
			if (!validated.ok) throw new Error(`Invalid symbol key (${validated.reason})`);
			const rawBytes = Buffer.byteLength(
				kind === "js"
					? (prepared as { sanitizedJson: string }).sanitizedJson
					: (prepared as { sanitizedText: string }).sanitizedText,
				"utf8",
			);
			console.log(
				JSON.stringify({
					dry_run: true,
					key: validated.key,
					debug_id: validated.debug_id,
					raw_bytes: rawBytes,
					gzip_bytes: prepared.gzipped.byteLength,
				}),
			);
			return;
		}
		const store = makeStore("write", localDir);
		const result = await uploadSymbol(store, {
			kind: kind as SymbolKind,
			project,
			release,
			input,
			debugId,
			remaps,
		});
		console.log(
			JSON.stringify({
				key: result.key,
				debug_id: result.debugId,
				raw_bytes: result.rawBytes,
				gzip_bytes: result.gzipBytes,
			}),
		);
		return;
	}

	const inputPath = getOne(flags, "--input");
	const localDir = getOne(flags, "--local-dir");
	const projectOverride = getOne(flags, "--project");
	const releaseOverride = getOne(flags, "--release");
	const rawInput = inputPath
		? readFileSync(inputPath, "utf8")
		: await new Response(Bun.stdin.stream()).text();
	const records = parseRecords(rawInput);
	const symbolicator = new Symbolicator(makeStore("read", localDir));
	const results = [];
	for (const record of records) {
		results.push(
			await symbolicator.symbolicateError({
				...record,
				project: projectOverride ?? record.project,
				release: releaseOverride ?? record.release,
			}),
		);
	}
	if (booleans.has("--json")) {
		console.log(JSON.stringify(results.length === 1 ? results[0] : results, null, 2));
		return;
	}
	for (const entry of results) {
		console.log(
			`Event ${entry.event_id ?? "unknown"} (${entry.project} @ ${entry.release})`,
		);
		for (const frame of entry.frames) {
			const tag =
				frame.status === "resolved"
					? "[resolved]"
					: `[unresolved:${frame.reason ?? "unknown"}]`;
			const loc =
				frame.line !== null
					? `${frame.file}:${frame.line}${frame.col !== null ? `:${frame.col}` : ""}`
					: frame.file;
			console.log(`  ${tag} ${frame.fn || "<anonymous>"} (${loc})`);
		}
	}
}

if (import.meta.main) {
	run().catch((error: unknown) => {
		const message = error instanceof Error ? error.message : String(error);
		console.error(`symbolicate error: ${message}`);
		process.exit(1);
	});
}
