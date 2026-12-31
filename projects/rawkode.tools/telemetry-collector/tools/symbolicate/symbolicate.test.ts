import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gunzipSync, gzipSync } from "node:zlib";
import { errorRow } from "../../src/rows";
import { lookupBreakpadAddress, parseBreakpadSym } from "./breakpad";
import { buildSymbolKey } from "./keys";
import { InMemoryR2Store, LocalDirR2Store, SigV4R2Store } from "./r2";
import { Symbolicator } from "./symbolicate";
import { prepareJsSourceMap, prepareNativeSym, uploadSymbol } from "./upload";

const JS_DEBUG_ID = "0F9E8D7C-1111-4222-8333-444455556666";
const JS_DEBUG_ID_LOWER = JS_DEBUG_ID.toLowerCase();
const NATIVE_DEBUG_ID_RAW = "ABCDEF0123456789ABCDEF01234567891A";
const NATIVE_DEBUG_ID_LOWER = "abcdef01-2345-6789-abcd-ef0123456789-1a";

// Minimal valid v3 source map mapping generated (line 1, col 0) -> src/worker.ts:1:0 (name: handleRequest).
const SAMPLE_SOURCE_MAP = {
	version: 3,
	file: "worker.js",
	sources: ["src/worker.ts"],
	sourcesContent: ["export function handleRequest() { const secret = 'hunter2'; return secret; }"],
	names: ["handleRequest"],
	mappings: "AAAAA",
	debugId: JS_DEBUG_ID,
};

const SAMPLE_BREAKPAD_SYM = [
	`MODULE Linux x86_64 ${NATIVE_DEBUG_ID_RAW} tartan-gateway`,
	"INFO CODE_ID 1234567890",
	"FILE 0 /home/builder/repo/src/main.rs",
	"FILE 1 /home/builder/repo/src/gateway.rs",
	"FUNC m 2400 80 0 <tartan::Layer as tower::Service<Req>>::call",
	"2400 10 42 0",
	"2410 30 88 1",
	"2440 40 91 1",
	"PUBLIC 5000 0 tartan_panic_hook",
	"FUNC ffffffffffffff00 10 0 high_addr_fn",
	"ffffffffffffff00 10 7 1",
	"",
].join("\n");

test("buildSymbolKey validates segments and blocks traversal, zero IDs, and bad chars", () => {
	const jsOk = buildSymbolKey({
		kind: "js",
		project: "star-catcher",
		release: "cuenv@0.94.0+abc123",
		debug_id: JS_DEBUG_ID,
	});
	expect(jsOk).toEqual({
		ok: true,
		kind: "js",
		project: "star-catcher",
		release: "cuenv@0.94.0+abc123",
		debug_id: JS_DEBUG_ID_LOWER,
		key: `js/star-catcher/cuenv@0.94.0+abc123/${JS_DEBUG_ID_LOWER}.map.gz`,
	});

	const nativeOk = buildSymbolKey({
		kind: "native",
		project: "tartan",
		release: "1.2.3",
		debug_id: NATIVE_DEBUG_ID_LOWER,
	});
	expect(nativeOk).toEqual({
		ok: true,
		kind: "native",
		project: "tartan",
		release: "1.2.3",
		debug_id: NATIVE_DEBUG_ID_LOWER,
		key: `native/tartan/1.2.3/${NATIVE_DEBUG_ID_LOWER}.sym.gz`,
	});

	const invalidCases = [
		{ kind: "wasm", project: "tartan", release: "1.0.0", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "../other", release: "1.0.0", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "Bad_Name", release: "1.0.0", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "star-catcher", release: "..", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "star-catcher", release: "../etc", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "star-catcher", release: "1.0..2", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "star-catcher", release: "1.0/2", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "star-catcher", release: "1.0%2e%2e", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "star-catcher", release: "1.0\n2", debug_id: JS_DEBUG_ID },
		{ kind: "js", project: "star-catcher", release: "1.0.0", debug_id: "----------------" },
		{
			kind: "js",
			project: "star-catcher",
			release: "1.0.0",
			debug_id: "00000000-0000-0000-0000-000000000000",
		},
		{ kind: "js", project: "star-catcher", release: "1.0.0", debug_id: "0".repeat(32) },
		{ kind: "js", project: "star-catcher", release: "1.0.0", debug_id: `${JS_DEBUG_ID}\n` },
		{ kind: "js", project: "star-catcher", release: "1.0.0", debug_id: "../secret" },
	];
	for (const input of invalidCases) {
		expect(buildSymbolKey(input).ok).toBe(false);
	}
});

test("JS source map upload strips sourcesContent, enforces remap, and resolves ErrorRow frames", async () => {
	const store = new InMemoryR2Store();
	const result = await uploadSymbol(store, {
		kind: "js",
		project: "star-catcher",
		release: "1.0.0+deadbeef",
		input: JSON.stringify(SAMPLE_SOURCE_MAP),
	});
	expect(result.key).toBe(`js/star-catcher/1.0.0+deadbeef/${JS_DEBUG_ID_LOWER}.map.gz`);

	const stored = store.objects.get(result.key)!;
	expect(stored.contentType).toBe("application/json");
	const unpacked = gunzipSync(Buffer.from(stored.body)).toString("utf8");
	expect(unpacked).not.toContain("sourcesContent");
	expect(unpacked).not.toContain("hunter2");
	const parsed = JSON.parse(unpacked) as Record<string, unknown>;
	expect("sourcesContent" in parsed).toBe(false);
	expect(Object.keys(parsed).sort()).toEqual(
		["debugId", "file", "mappings", "names", "sources", "version"],
	);

	// Unremapped local source path is rejected until --remap-path-prefix is supplied.
	const withLocalPath = JSON.stringify({
		...SAMPLE_SOURCE_MAP,
		sources: ["/home/dev/secret/src/worker.ts"],
	});
	expect(() => prepareJsSourceMap(withLocalPath)).toThrow(/--remap-path-prefix/);
	const remapped = JSON.parse(
		prepareJsSourceMap(withLocalPath, { remaps: [["/home/dev/secret/", ""]] }).sanitizedJson,
	) as { sources: string[] };
	expect(remapped.sources).toEqual(["src/worker.ts"]);

	// Indexed source maps also strip sourcesContent from nested sections.
	const indexed = prepareJsSourceMap(
		JSON.stringify({
			version: 3,
			debugId: JS_DEBUG_ID,
			sections: [
				{
					offset: { line: 0, column: 0 },
					map: { ...SAMPLE_SOURCE_MAP },
				},
			],
		}),
	);
	expect(indexed.sanitizedJson).not.toContain("sourcesContent");
	expect(indexed.sanitizedJson).not.toContain("hunter2");

	// Symbolicate an ErrorRow produced by collector errorRow().
	const row = await errorRow(
		{
			event_id: "1".repeat(32),
			platform: "javascript",
			release: "1.0.0+deadbeef",
			exception: {
				values: [
					{
						type: "TypeError",
						value: "boom",
						stacktrace: {
							frames: [
								{
									filename: "worker.js",
									function: "a",
									lineno: 1,
									colno: 1,
									in_app: true,
									debug_id: JS_DEBUG_ID,
								},
							],
						},
					},
				],
			},
		},
		"star-catcher",
		Date.now(),
	);
	const symbolicator = new Symbolicator(store);
	const out = await symbolicator.symbolicateError({
		event_id: row!.event_id,
		project: row!.project,
		release: row!.release,
		frames: row!.frames,
	});
	expect(out.frames).toEqual([
		{
			status: "resolved",
			file: "src/worker.ts",
			fn: "handleRequest",
			line: 1,
			col: 1,
			in_app: true,
			debug_id: JS_DEBUG_ID_LOWER,
		},
	]);
});

test("native Breakpad .sym upload rejects unremapped local paths and resolves ASLR rel_addr via errorRow", async () => {
	expect(() => prepareNativeSym(SAMPLE_BREAKPAD_SYM)).toThrow(/--remap-path-prefix/);

	const store = new InMemoryR2Store();
	const upload = await uploadSymbol(store, {
		kind: "native",
		project: "tartan",
		release: "cuenv@0.94.0+abc",
		input: SAMPLE_BREAKPAD_SYM,
		remaps: [["/home/builder/repo/", ""]],
	});
	expect(upload.key).toBe(`native/tartan/cuenv@0.94.0+abc/${NATIVE_DEBUG_ID_LOWER}.sym.gz`);
	const unpacked = gunzipSync(Buffer.from(store.objects.get(upload.key)!.body)).toString("utf8");
	expect(unpacked).not.toContain("/home/builder/repo/");
	expect(unpacked).toContain("FILE 1 src/gateway.rs");

	// Feed real ASLR-normalized ErrorRow frames into Symbolicator.
	const row = await errorRow(
		{
			event_id: "2".repeat(32),
			platform: "rust",
			release: "cuenv@0.94.0+abc",
			debug_meta: {
				images: [
					{
						debug_id: NATIVE_DEBUG_ID_LOWER.toUpperCase(),
						image_addr: "0x55a000",
						image_size: 1048576,
					},
					{
						debug_id: NATIVE_DEBUG_ID_LOWER.toUpperCase(),
						image_addr: "0x0",
						image_size: "0xffffffffffffffff",
					},
				],
			},
			exception: {
				values: [
					{
						type: "Panic",
						value: "boom",
						stacktrace: {
							frames: [
								{ instruction_addr: "0x55c420", in_app: true, vars: { secret: "SECRET" } },
								{ instruction_addr: "0x55f050", in_app: false },
								{ instruction_addr: "0x55c480", in_app: true },
								{ instruction_addr: "0xffffffffffffff08", in_app: true },
							],
						},
					},
				],
			},
		},
		"tartan",
		Date.now(),
	);
	const frames = JSON.parse(row!.frames) as Array<Record<string, unknown>>;
	expect(frames[0]).toMatchObject({ rel_addr: "0x2420", debug_id: NATIVE_DEBUG_ID_LOWER });
	// Force the 64-bit frame to test >2^53 BigInt binary search directly.
	frames[3] = {
		file: "",
		fn: "",
		line: null,
		col: null,
		in_app: true,
		debug_id: NATIVE_DEBUG_ID_LOWER,
		rel_addr: "0xffffffffffffff08",
	};
	const symbolicator = new Symbolicator(store);
	const out = await symbolicator.symbolicateError({
		event_id: row!.event_id,
		project: "tartan",
		release: "cuenv@0.94.0+abc",
		frames,
	});

	expect(out.frames[0]).toMatchObject({
		status: "resolved",
		fn: "<tartan::Layer as tower::Service<Req>>::call",
		file: "src/gateway.rs",
		line: 88,
		rel_addr: "0x2420",
	});
	// Falls back to PUBLIC symbol when outside FUNC ranges.
	expect(out.frames[1]).toMatchObject({
		status: "resolved",
		fn: "tartan_panic_hook",
		file: "",
		rel_addr: "0x5050",
	});
	// Half-open [start, start + size) boundary: 0x2480 is past FUNC end (0x2400 + 0x80) and before PUBLIC 0x5000.
	expect(out.frames[2]).toMatchObject({
		status: "unresolved",
		reason: "no_match",
		rel_addr: "0x2480",
	});
	// >2^53 BigInt address lookup succeeds.
	expect(out.frames[3]).toMatchObject({
		status: "resolved",
		fn: "high_addr_fn",
		file: "src/gateway.rs",
		line: 7,
		rel_addr: "0xffffffffffffff08",
	});
	// All 4 frames shared one debug_id -> single cached R2 fetch.
	expect(store.getCalls).toBe(1);
});

test("symbolicator blocks traversal with zero R2 calls, scrubs fallback PII, and degrades gracefully", async () => {
	const store = new InMemoryR2Store();
	const symbolicator = new Symbolicator(store);

	const badRelease = await symbolicator.symbolicateFrame("tartan", "..", {
		debug_id: JS_DEBUG_ID_LOWER,
		file: "/u/jane.doe@example.com/app.js",
		fn: "call password=hunter2hunter2",
		line: 1,
		col: 1,
	});
	const badDebugId = await symbolicator.symbolicateFrame("tartan", "1.0.0", {
		debug_id: "----------------",
		file: "app.js",
		fn: "foo",
		line: 1,
		col: 1,
	});
	const badRelAddr = await symbolicator.symbolicateFrame("tartan", "1.0.0", {
		debug_id: JS_DEBUG_ID_LOWER,
		rel_addr: "not-hex",
		file: "app.js",
		fn: "bar",
	});
	expect(badRelease.status).toBe("unresolved");
	expect(badRelease.reason).toBe("invalid_key");
	expect(badRelease.file).not.toContain("jane.doe@example.com");
	expect(badRelease.fn).not.toContain("hunter2hunter2");
	expect(badDebugId.reason).toBe("invalid_key");
	expect(badRelAddr.reason).toBe("invalid_rel_addr");
	expect(store.getCalls).toBe(0);

	// Valid debug_id missing from R2 -> unresolved:missing_artifact.
	const missing = await symbolicator.symbolicateFrame("tartan", "1.0.0", {
		debug_id: JS_DEBUG_ID_LOWER,
		file: "/api/12345/handler.js",
		fn: "token=SUPERSECRET",
		line: 5,
		col: 2,
	});
	expect(missing.status).toBe("unresolved");
	expect(missing.reason).toBe("missing_artifact");
	expect(missing.fn).toBe("token=[redacted]");
	expect(store.getCalls).toBe(1);

	// Corrupt gzip payload -> unresolved:invalid_artifact without throwing.
	const corruptKey = buildSymbolKey({
		kind: "js",
		project: "tartan",
		release: "1.0.0",
		debug_id: "11111111-2222-3333-4444-555555555555",
	});
	expect(corruptKey.ok).toBe(true);
	if (corruptKey.ok) {
		await store.put(corruptKey, new Uint8Array([0xde, 0xad, 0xbe, 0xef]), "application/json");
	}
	const corrupt = await symbolicator.symbolicateFrame("tartan", "1.0.0", {
		debug_id: "11111111-2222-3333-4444-555555555555",
		line: 1,
		col: 1,
	});
	expect(corrupt.status).toBe("unresolved");
	expect(corrupt.reason).toBe("invalid_artifact");

	// PII in resolved symbol name is scrubbed.
	const piiKey = buildSymbolKey({
		kind: "native",
		project: "tartan",
		release: "1.0.0",
		debug_id: NATIVE_DEBUG_ID_LOWER,
	});
	expect(piiKey.ok).toBe(true);
	if (piiKey.ok) {
		const symWithPii = [
			`MODULE Linux x86_64 ${NATIVE_DEBUG_ID_RAW} app`,
			"FILE 0 src/jane.doe@example.com.rs",
			"FUNC 100 20 0 handle_user_jane.doe@example.com_password=hunter2hunter2",
			"100 20 12 0",
		].join("\n");
		await store.put(piiKey, new Uint8Array(gzipSync(Buffer.from(symWithPii))), "text/plain");
	}
	const scrubbedResolved = await symbolicator.symbolicateFrame("tartan", "1.0.0", {
		debug_id: NATIVE_DEBUG_ID_LOWER,
		rel_addr: "0x104",
	});
	expect(scrubbedResolved.status).toBe("resolved");
	expect(JSON.stringify(scrubbedResolved)).not.toContain("jane.doe@example.com");
	expect(JSON.stringify(scrubbedResolved)).not.toContain("hunter2hunter2");
});

test("SigV4R2Store signs PUT/GET requests offline and never leaks secretAccessKey on errors", async () => {
	const seen: Array<{ method: string; url: string; headers: Headers }> = [];
	const secretAccessKey = "SUPER_SECRET_R2_KEY_VALUE";
	const store = new SigV4R2Store({
		endpoint: "https://acct.r2.cloudflarestorage.com",
		bucket: "rawkode-telemetry-symbols",
		accessKeyId: "AKIDTEST",
		secretAccessKey,
		now: () => new Date("2026-12-31T12:00:00Z"),
		fetchImpl: async (input, init) => {
			const headers = new Headers(init?.headers);
			seen.push({ method: init?.method ?? "GET", url: String(input), headers });
			if (init?.method === "PUT") return new Response(null, { status: 200 });
			if (String(input).includes("missing")) return new Response(null, { status: 404 });
			if (String(input).includes("boom")) return new Response("error", { status: 500 });
			return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
		},
	});
	const key = buildSymbolKey({
		kind: "js",
		project: "star-catcher",
		release: "1.0.0",
		debug_id: JS_DEBUG_ID_LOWER,
	});
	expect(key.ok).toBe(true);
	if (!key.ok) return;

	await store.put(key, new Uint8Array([1, 2, 3]), "application/json");
	expect(seen[0]!.method).toBe("PUT");
	expect(seen[0]!.url).toBe(
		`https://acct.r2.cloudflarestorage.com/rawkode-telemetry-symbols/${key.key}`,
	);
	expect(seen[0]!.headers.get("authorization")).toMatch(
		/^AWS4-HMAC-SHA256 Credential=AKIDTEST\/20261231\/auto\/s3\/aws4_request, SignedHeaders=[^,]+, Signature=[0-9a-f]{64}$/,
	);
	expect(seen[0]!.headers.get("x-amz-date")).toBe("20261231T120000Z");
	expect(seen[0]!.headers.get("x-amz-content-sha256")).toMatch(/^[0-9a-f]{64}$/);
	expect(seen[0]!.headers.get("content-encoding")).toBe("gzip");

	expect(await store.get(key)).toEqual(new Uint8Array([1, 2, 3]));
	const missingKey = buildSymbolKey({
		kind: "js",
		project: "missing-proj",
		release: "1.0.0",
		debug_id: JS_DEBUG_ID_LOWER,
	});
	expect(missingKey.ok && (await store.get(missingKey))).toBeNull();

	const boomKey = buildSymbolKey({
		kind: "js",
		project: "boom-proj",
		release: "1.0.0",
		debug_id: JS_DEBUG_ID_LOWER,
	});
	if (boomKey.ok) {
		let errText = "";
		try {
			await store.get(boomKey);
		} catch (e) {
			errText = e instanceof Error ? e.message : String(e);
		}
		expect(errText).toContain("HTTP 500");
		expect(errText).not.toContain(secretAccessKey);
		expect(errText).not.toContain("AWS4-HMAC-SHA256");
	}
});

test("CLI subprocess upload and resolve round-trip via LocalDirR2Store", async () => {
	const dir = mkdtempSync(join(tmpdir(), "symbolicate-cli-"));
	try {
		const storeDir = join(dir, "store");
		const mapFile = join(dir, "worker.js.map");
		const eventFile = join(dir, "event.json");
		writeFileSync(mapFile, JSON.stringify(SAMPLE_SOURCE_MAP));
		writeFileSync(
			eventFile,
			JSON.stringify({
				event_id: "3".repeat(32),
				project: "star-catcher",
				release: "1.0.0",
				frames: JSON.stringify([
					{
						file: "worker.js",
						fn: "x",
						line: 1,
						col: 1,
						in_app: true,
						debug_id: JS_DEBUG_ID_LOWER,
					},
				]),
			}),
		);

		const uploadProc = Bun.spawnSync([
			"bun",
			"tools/symbolicate/cli.ts",
			"upload",
			"--kind",
			"js",
			"--project",
			"star-catcher",
			"--release",
			"1.0.0",
			"--file",
			mapFile,
			"--local-dir",
			storeDir,
		]);
		expect(uploadProc.exitCode).toBe(0);
		const uploadOut = JSON.parse(uploadProc.stdout.toString()) as { key: string };
		const stored = await new LocalDirR2Store(storeDir).get(
			buildSymbolKey({
				kind: "js",
				project: "star-catcher",
				release: "1.0.0",
				debug_id: JS_DEBUG_ID_LOWER,
			}) as Extract<ReturnType<typeof buildSymbolKey>, { ok: true }>,
		);
		expect(stored).not.toBeNull();
		expect(gunzipSync(Buffer.from(stored!)).toString("utf8")).not.toContain("sourcesContent");
		expect(uploadOut.key).toBe(`js/star-catcher/1.0.0/${JS_DEBUG_ID_LOWER}.map.gz`);

		const resolveProc = Bun.spawnSync([
			"bun",
			"tools/symbolicate/cli.ts",
			"resolve",
			"--input",
			eventFile,
			"--local-dir",
			storeDir,
			"--json",
		]);
		expect(resolveProc.exitCode).toBe(0);
		const resolved = JSON.parse(resolveProc.stdout.toString()) as {
			frames: Array<Record<string, unknown>>;
		};
		expect(resolved.frames[0]).toMatchObject({
			status: "resolved",
			file: "src/worker.ts",
			fn: "handleRequest",
			line: 1,
			col: 1,
		});
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});

test("IaC and Worker wrangler.jsonc static contracts for Phase 6", () => {
	const obsInfra = readFileSync("../observability-collector/infrastructure.cue", "utf8");
	expect(obsInfra).toContain('_symbolsBucket:        "rawkode-telemetry-symbols"');
	expect(obsInfra).toContain("_symbolsRetentionDays: 180");
	expect(obsInfra).toContain("telemetry_symbols_bucket: r2_bucket.#Resource");
	expect(obsInfra).toContain("telemetry_symbols_no_public_url: r2_managed_domain.#Resource");
	expect(obsInfra).toContain("enabled:     false");
	expect(obsInfra).toContain("telemetry_symbols_lifecycle: r2_bucket_lifecycle.#Resource");
	expect(obsInfra).toContain("bucket_name: _symbolsBucket");
	expect(obsInfra).toContain("telemetry_symbols_read_token: account_token.#Resource");
	expect(obsInfra).toContain("telemetry_symbols_write_token: account_token.#Resource");
	expect(obsInfra).toContain('name:  "SYMBOLS_READ_ACCESS_KEY_ID"');
	expect(obsInfra).toContain('name:  "SYMBOLS_READ_SECRET_ACCESS_KEY"');
	expect(obsInfra).toContain('name:  "SYMBOLS_WRITE_ACCESS_KEY_ID"');
	expect(obsInfra).toContain('name:  "SYMBOLS_WRITE_SECRET_ACCESS_KEY"');
	expect(obsInfra).toContain('"/projects/rawkode-tools/telemetry-symbols"');
	// rawkode-analytics must NEVER have an r2_bucket_lifecycle resource.
	const lifecycleMatches = obsInfra.match(/r2_bucket_lifecycle\.#Resource/g) ?? [];
	expect(lifecycleMatches).toHaveLength(1);
	expect(obsInfra).not.toMatch(/bucket_name:\s*(?:_bucket\b|"rawkode-analytics")/);

	const bootstrapInfra = readFileSync("../../../infrastructure/bootstrap/infrastructure.cue", "utf8");
	expect(bootstrapInfra).toContain('telemetrySymbols: "/projects/rawkode-tools/telemetry-symbols"');
	expect(bootstrapInfra).toContain("telemetry_symbols_folder: infisical_secret_folder.#Resource");
	expect(bootstrapInfra).toMatch(/_infrastructureWritePaths:.*_projectSecretPaths\.telemetrySymbols/);
	expect(bootstrapInfra).toMatch(/_infrastructureReadPaths:.*_projectSecretPaths\.telemetrySymbols/);

	const parseWrangler = (path: string) =>
		JSON.parse(readFileSync(path, "utf8").replace(/^\s*\/\/.*$/gm, "")) as {
			upload_source_maps?: boolean;
		};
	expect(parseWrangler("../star-catcher/wrangler.jsonc").upload_source_maps).toBe(true);
	expect(parseWrangler("wrangler.jsonc").upload_source_maps).toBe(true);
});

test("M1 + m1: upload rejects absolute/UNC/URL/scheme paths, trims leading-space FILE, caps sections, strips offset, disables cascading remaps, and folds sourceRoot", () => {
	const bypassedPaths = [
		"C:/Users/dev/a.ts",
		"C:\\Users\\dev\\a.ts",
		"\\\\server\\share\\a.ts",
		"//server/share/a.ts",
		"file://localhost/Users/dev/a.ts",
		"/users/dev/a.ts",
		"/private/tmp/a.ts",
		"/var/tmp/a.ts",
		"/etc/a.ts",
	];
	for (const badPath of bypassedPaths) {
		expect(() =>
			prepareJsSourceMap(
				JSON.stringify({ ...SAMPLE_SOURCE_MAP, sources: [badPath] }),
			),
		).toThrow(/--remap-path-prefix/);
		expect(() =>
			prepareNativeSym(
				[`MODULE Linux x86_64 ${NATIVE_DEBUG_ID_RAW} app`, `   FILE 0 ${badPath}`].join("\n"),
			),
		).toThrow(/--remap-path-prefix/);
	}

	// Leading-space Breakpad FILE line is matched, remapped, and trimmed.
	const trimmedSym = prepareNativeSym(
		[`MODULE Linux x86_64 ${NATIVE_DEBUG_ID_RAW} app`, "   FILE 0 /home/builder/src/a.rs"].join(
			"\n",
		),
		{ remaps: [["/home/builder/", ""]] },
	);
	expect(trimmedSym.sanitizedText).toContain("\nFILE 0 src/a.rs");
	expect(trimmedSym.sanitizedText).not.toContain("   FILE 0");

	// Indexed sections[].offset strips smuggled extra fields and rejects invalid offsets.
	const indexed = prepareJsSourceMap(
		JSON.stringify({
			version: 3,
			debugId: JS_DEBUG_ID,
			sections: [
				{
					offset: { line: 2, column: 4, evil: "SECRET_SMUGGLE" },
					map: { ...SAMPLE_SOURCE_MAP },
				},
			],
		}),
	);
	expect(indexed.sanitizedJson).not.toContain("SECRET_SMUGGLE");
	expect(JSON.parse(indexed.sanitizedJson).sections[0].offset).toEqual({ line: 2, column: 4 });
	for (const badOffset of [null, { line: -1, column: 0 }, { line: 1.5, column: 0 }, { line: 0 }]) {
		expect(() =>
			prepareJsSourceMap(
				JSON.stringify({
					version: 3,
					debugId: JS_DEBUG_ID,
					sections: [{ offset: badOffset, map: { ...SAMPLE_SOURCE_MAP } }],
				}),
			),
		).toThrow(/offset/);
	}

	// Depth <= 8 allowed; depth > 8 rejected.
	const makeNested = (levels: number) => {
		let cur: Record<string, unknown> = { ...SAMPLE_SOURCE_MAP };
		for (let i = 0; i < levels; i++) {
			cur = {
				version: 3,
				...(i === levels - 1 ? { debugId: JS_DEBUG_ID } : {}),
				sections: [{ offset: { line: 0, column: 0 }, map: cur }],
			};
		}
		return JSON.stringify(cur);
	};
	expect(() => prepareJsSourceMap(makeNested(8))).not.toThrow();
	expect(() => prepareJsSourceMap(makeNested(9))).toThrow(/nesting depth/);

	// Non-cascading longest-prefix remaps.
	expect(() =>
		prepareJsSourceMap(JSON.stringify({ ...SAMPLE_SOURCE_MAP, sources: ["/a/x.ts"] }), {
			remaps: [
				["/a/", "/b/"],
				["/b/", "rel/"],
			],
		}),
	).toThrow(/\/b\/x\.ts/);
	const longest = JSON.parse(
		prepareJsSourceMap(JSON.stringify({ ...SAMPLE_SOURCE_MAP, sources: ["/a/b/x.ts"] }), {
			remaps: [
				["/a/", "short/"],
				["/a/b/", "long/"],
			],
		}).sanitizedJson,
	) as { sources: string[] };
	expect(longest.sources).toEqual(["long/x.ts"]);

	// sourceRoot folding: absolute fails without remap, folds and omits sourceRoot when remapped.
	expect(() =>
		prepareJsSourceMap(
			JSON.stringify({ ...SAMPLE_SOURCE_MAP, sourceRoot: "/home/dev/repo", sources: ["src/a.ts"] }),
		),
	).toThrow(/--remap-path-prefix/);
	const foldedAbs = JSON.parse(
		prepareJsSourceMap(
			JSON.stringify({ ...SAMPLE_SOURCE_MAP, sourceRoot: "/home/dev/repo", sources: ["src/a.ts"] }),
			{ remaps: [["/home/dev/repo/", ""]] },
		).sanitizedJson,
	) as Record<string, unknown>;
	expect(foldedAbs.sources).toEqual(["src/a.ts"]);
	expect("sourceRoot" in foldedAbs).toBe(false);
	const foldedRel = JSON.parse(
		prepareJsSourceMap(
			JSON.stringify({ ...SAMPLE_SOURCE_MAP, sourceRoot: "pkg", sources: ["src/a.ts"] }),
		).sanitizedJson,
	) as Record<string, unknown>;
	expect(foldedRel.sources).toEqual(["pkg/src/a.ts"]);
	expect("sourceRoot" in foldedRel).toBe(false);
});

test("M2: Breakpad enforces PUBLIC non-eclipsing, duplicate-start/nested FUNC ranges, and 64-bit hex bounds", () => {
	const sym = [
		`MODULE Linux x86_64 ${NATIVE_DEBUG_ID_RAW} app`,
		"FILE 0 src/lib.rs",
		"PUBLIC 1000 0 early_pub",
		"FUNC 1100 100 0 mid_fn",
		"1100 100 10 0",
		"PUBLIC 1600 0 later_pub",
		"FUNC 2000 100 0 short_fn",
		"FUNC 2000 200 0 long_fn",
		"2000 200 20 0",
		"FUNC 3000 300 0 outer_fn",
		"FUNC 3100 100 0 inner_fn",
		// Malformed >16-hex, overflow, and zero-length records must be ignored cleanly.
		"FUNC 10000000000000000 10 0 huge_start",
		"FUNC ffffffffffffffff 2 0 overflow_end",
		"FUNC 4000 0 0 zero_len",
		"PUBLIC 10000000000000000 0 huge_pub",
		"4000 10 99 0",
	].join("\n");
	const table = parseBreakpadSym(new Uint8Array(gzipSync(Buffer.from(sym))));

	expect(lookupBreakpadAddress(table, "0x1050")).toEqual({
		fn: "early_pub",
		file: null,
		line: null,
	});
	expect(lookupBreakpadAddress(table, "0x1150")).toEqual({
		fn: "mid_fn",
		file: "src/lib.rs",
		line: 10,
	});
	// Must NOT eclipse past intervening FUNC 0x1100..0x1200 back to early_pub.
	expect(lookupBreakpadAddress(table, "0x1200")).toBeNull();
	expect(lookupBreakpadAddress(table, "0x1500")).toBeNull();
	expect(lookupBreakpadAddress(table, "0x1650")).toEqual({
		fn: "later_pub",
		file: null,
		line: null,
	});
	// Duplicate-start overlapping FUNCs keep widest end covering 0x2080 and 0x21ff.
	expect(lookupBreakpadAddress(table, "0x2080")?.fn).toBe("long_fn");
	expect(lookupBreakpadAddress(table, "0x21ff")?.fn).toBe("long_fn");
	// Nested FUNCs match innermost when inside, enclosing after nested end.
	expect(lookupBreakpadAddress(table, "0x3150")?.fn).toBe("inner_fn");
	expect(lookupBreakpadAddress(table, "0x3250")?.fn).toBe("outer_fn");
	// Ignored malformed records leave 0x4000 unmapped.
	expect(lookupBreakpadAddress(table, "0x4000")).toBeNull();
	expect(lookupBreakpadAddress(table, "0xffffffffffffffff")).toBeNull();
});

test("M3: CLI rejects unknown commands/flags strictly and sanitizes ANSI/control/PII metadata", async () => {
	const dir = mkdtempSync(join(tmpdir(), "symbolicate-m3-"));
	try {
		for (const args of [
			["upload", "--dry_run", "--local-dir", dir],
			["resolve", "--bogus", "1"],
			["upload", "--json", "--local-dir", dir],
			["resolve", "--dry-run", "--local-dir", dir],
			["bogus"],
		]) {
			const proc = Bun.spawnSync(["bun", "tools/symbolicate/cli.ts", ...args]);
			expect(proc.exitCode).toBe(1);
			expect(proc.stderr.toString()).toMatch(/Unknown (flag|command)/);
		}

		// ANSI / control-char / PII metadata scrubbed in JSON and text output with 0 R2 fetches.
		const store = new InMemoryR2Store();
		const symbolicator = new Symbolicator(store);
		const dirty = await symbolicator.symbolicateError({
			event_id: "\x1b[31mabc\r\njane.doe@example.com",
			project: "\x1b[32mevil\npassword=hunter2hunter2",
			release: "1.0\r\n../secret",
			frames: [{ debug_id: JS_DEBUG_ID_LOWER, file: "a.js", line: 1, col: 1 }],
		});
		expect(store.getCalls).toBe(0);
		expect(dirty.frames[0]?.reason).toBe("invalid_key");
		const serialized = JSON.stringify(dirty);
		expect(serialized).not.toContain("\x1b");
		expect(serialized).not.toContain("jane.doe@example.com");
		expect(serialized).not.toContain("hunter2hunter2");
		expect(dirty.event_id).toBe("[email]");
		expect(dirty.project).toBe("evilpassword=[redacted]");
		expect(dirty.release).toBe("1.0../secret");

		const eventFile = join(dir, "dirty.json");
		writeFileSync(
			eventFile,
			JSON.stringify({
				event_id: "\x1b[31mabc\r\njane.doe@example.com",
				project: "evil\npassword=hunter2hunter2",
				release: "1.0\x07",
				frames: [],
			}),
		);
		const textProc = Bun.spawnSync([
			"bun",
			"tools/symbolicate/cli.ts",
			"resolve",
			"--input",
			eventFile,
			"--local-dir",
			dir,
		]);
		expect(textProc.exitCode).toBe(0);
		const outText = textProc.stdout.toString();
		expect(outText).not.toContain("\x1b");
		expect(outText).not.toContain("jane.doe@example.com");
		expect(outText).not.toContain("hunter2hunter2");
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});

test("m2: SigV4R2Store caps streaming body size and cancels unread bodies; LocalDirR2Store blocks symlinks", async () => {
	const key = buildSymbolKey({
		kind: "js",
		project: "star-catcher",
		release: "1.0.0",
		debug_id: JS_DEBUG_ID_LOWER,
	});
	expect(key.ok).toBe(true);
	if (!key.ok) return;

	// Oversized content-length cancels unread body.
	let clCancelled = false;
	const clStore = new SigV4R2Store({
		endpoint: "https://acct.r2.cloudflarestorage.com",
		accessKeyId: "AKID",
		secretAccessKey: "SUPER_SECRET_VALUE",
		maxBytes: 64,
		fetchImpl: async () =>
			new Response(
				new ReadableStream({
					cancel() {
						clCancelled = true;
					},
				}),
				{ status: 200, headers: { "content-length": "1024" } },
			),
	});
	await expect(clStore.get(key)).rejects.toThrow(/max artifact size/);
	expect(clCancelled).toBe(true);

	// Chunked body without content-length cancels once bytes exceed maxBytes.
	let streamCancelled = false;
	let pulls = 0;
	const streamStore = new SigV4R2Store({
		endpoint: "https://acct.r2.cloudflarestorage.com",
		accessKeyId: "AKID",
		secretAccessKey: "SUPER_SECRET_VALUE",
		maxBytes: 64,
		fetchImpl: async () =>
			new Response(
				new ReadableStream({
					pull(controller) {
						pulls++;
						controller.enqueue(new Uint8Array(40));
						if (pulls >= 5) controller.close();
					},
					cancel() {
						streamCancelled = true;
					},
				}),
				{ status: 200 },
			),
	});
	await expect(streamStore.get(key)).rejects.toThrow(/max artifact size/);
	expect(streamCancelled).toBe(true);

	// 404 and 500 cancel unread response bodies without leaking secretAccessKey.
	let cancel404 = false;
	let cancel500 = false;
	const errStore = new SigV4R2Store({
		endpoint: "https://acct.r2.cloudflarestorage.com",
		accessKeyId: "AKID",
		secretAccessKey: "SUPER_SECRET_VALUE",
		fetchImpl: async (input) => {
			if (String(input).includes("missing")) {
				return new Response(
					new ReadableStream({ cancel: () => void (cancel404 = true) }),
					{ status: 404 },
				);
			}
			return new Response(
				new ReadableStream({ cancel: () => void (cancel500 = true) }),
				{ status: 500 },
			);
		},
	});
	const missingKey = buildSymbolKey({
		kind: "js",
		project: "missing-proj",
		release: "1.0.0",
		debug_id: JS_DEBUG_ID_LOWER,
	});
	expect(missingKey.ok && (await errStore.get(missingKey))).toBeNull();
	expect(cancel404).toBe(true);
	await expect(errStore.get(key)).rejects.toThrow(/HTTP 500/);
	expect(cancel500).toBe(true);

	// LocalDirR2Store rejects symlinked leaf files and symlinked directories.
	const dir = mkdtempSync(join(tmpdir(), "symbolicate-symlink-"));
	const outsideDir = mkdtempSync(join(tmpdir(), "symbolicate-outside-"));
	try {
		const outsideFile = join(outsideDir, "secret.txt");
		writeFileSync(outsideFile, "TOP_SECRET_OUTSIDE");
		const store = new LocalDirR2Store(dir);

		const leafDir = join(dir, "js", "star-catcher", "1.0.0");
		mkdirSync(leafDir, { recursive: true });
		symlinkSync(outsideFile, join(leafDir, `${JS_DEBUG_ID_LOWER}.map.gz`));
		await expect(store.get(key)).rejects.toThrow(/symlink/);
		await expect(store.put(key, new Uint8Array([1, 2, 3]), "application/json")).rejects.toThrow(
			/symlink/,
		);
		expect(readFileSync(outsideFile, "utf8")).toBe("TOP_SECRET_OUTSIDE");

		const dirLinkKey = buildSymbolKey({
			kind: "native",
			project: "linked-proj",
			release: "1.0.0",
			debug_id: NATIVE_DEBUG_ID_LOWER,
		});
		expect(dirLinkKey.ok).toBe(true);
		if (dirLinkKey.ok) {
			mkdirSync(join(dir, "native"), { recursive: true });
			symlinkSync(outsideDir, join(dir, "native", "linked-proj"));
			await expect(store.get(dirLinkKey)).rejects.toThrow(/symlink/);
			await expect(
				store.put(dirLinkKey, new Uint8Array([1, 2, 3]), "text/plain"),
			).rejects.toThrow(/symlink/);
		}
	} finally {
		rmSync(dir, { recursive: true, force: true });
		rmSync(outsideDir, { recursive: true, force: true });
	}
});
