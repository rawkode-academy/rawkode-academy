import { describe, expect, test } from "bun:test";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const SCRIPT_PATH = join(import.meta.dir, "../scripts/verify-basin.sh");
const CANARY_TOKEN = "canary_basin_sql_token_never_log_me_9f2a7c";

interface ParserResult {
	exitCode: number;
	stdout: string;
	stderr: string;
	json: Record<string, unknown>;
}

function invokeParser(
	name: string,
	checkZeroHits: "0" | "1",
	body: string,
	httpStatus = 200,
): ParserResult {
	const proc = Bun.spawnSync(
		[
			"bash",
			"-euo",
			"pipefail",
			"-c",
			'source "$1"; parse_response "$2" "$3"',
			"_",
			SCRIPT_PATH,
			name,
			checkZeroHits,
		],
		{
			stdin: new TextEncoder().encode(`${body}\n${httpStatus}`),
			env: {
				PATH: process.env.PATH ?? "",
				BASIN_SQL_TOKEN: CANARY_TOKEN,
			},
		},
	);
	const stdout = proc.stdout.toString("utf8");
	const stderr = proc.stderr.toString("utf8");
	expect(stdout).not.toContain(CANARY_TOKEN);
	expect(stderr).not.toContain(CANARY_TOKEN);
	return {
		exitCode: proc.exitCode,
		stdout,
		stderr,
		json: JSON.parse(stdout) as Record<string, unknown>,
	};
}

describe("verify-basin.sh response parser", () => {
	test("accepts valid object rows, sanitizes control characters, and truncates long values", () => {
		const res = invokeParser(
			"errors_staging_19col",
			"0",
			JSON.stringify({
				success: true,
				result: {
					rows: [
						{
							event_id: "evt-1",
							project: "star-catcher",
							exception_value: `boom\x07\x1b${"a".repeat(2100)}`,
						},
					],
				},
			}),
		);
		expect(res.exitCode).toBe(0);
		expect(res.json.ok).toBe(true);
		expect(res.json.row_count).toBe(1);
		const rows = res.json.rows as Array<{ exception_value: string }>;
		expect(rows[0].exception_value.startsWith("boom")).toBe(true);
		expect(rows[0].exception_value).not.toContain("\x07");
		expect(rows[0].exception_value).not.toContain("\x1b");
		expect(rows[0].exception_value.endsWith("...[truncated]")).toBe(true);
	});

	test("zips array rows with schema columns for correlated spans and coverage queries", () => {
		const res = invokeParser(
			"spans_correlated_join",
			"0",
			JSON.stringify({
				result: {
					schema: [{ name: "project" }, "trace_id"],
					rows: [["star-catcher", "0123456789abcdef0123456789abcdef"]],
				},
			}),
		);
		expect(res.exitCode).toBe(0);
		expect(res.json.ok).toBe(true);
		expect(res.json.columns).toEqual(["project", "trace_id"]);
		expect(res.json.rows).toEqual([
			{
				project: "star-catcher",
				trace_id: "0123456789abcdef0123456789abcdef",
			},
		]);
	});

	test("passes zero-PII scan when errors, logs, and spans all report 0 hits", () => {
		const res = invokeParser(
			"zero_pii_marker_scan",
			"1",
			JSON.stringify({
				success: true,
				result: {
					rows: [
						{ tbl: "errors", hits: 0 },
						{ tbl: "logs", hits: "0" },
						{ tbl: "spans", hits: 0 },
					],
				},
			}),
		);
		expect(res.exitCode).toBe(0);
		expect(res.json.ok).toBe(true);
		expect(res.json.pii_hits).toBe(0);
		expect(res.json.pii_clean).toBe(true);
	});

	test("fails zero-PII scan when any table reports positive hits", () => {
		const res = invokeParser(
			"zero_pii_marker_scan",
			"1",
			JSON.stringify({
				success: true,
				result: {
					rows: [
						{ tbl: "errors", hits: 0 },
						{ tbl: "logs", hits: 0 },
						{ tbl: "spans", hits: 2 },
					],
				},
			}),
		);
		expect(res.exitCode).toBe(1);
		expect(res.json.ok).toBe(true);
		expect(res.json.pii_hits).toBe(2);
		expect(res.json.pii_clean).toBe(false);
	});

	test.each([
		["empty object", JSON.stringify({})],
		["missing result.rows", JSON.stringify({ success: true, result: {} })],
		["null result.rows", JSON.stringify({ result: { rows: null } })],
		["non-list result.rows", JSON.stringify({ result: { rows: {} } })],
		["null result", JSON.stringify({ success: true, result: null })],
	])("fails closed on %s", (_label, body) => {
		const res = invokeParser("errors_staging_19col", "0", body);
		expect(res.exitCode).toBe(1);
		expect(res.json.ok).toBe(false);
		expect(res.json.http_status).toBe(200);
		expect(JSON.stringify(res.json.errors)).toMatch(/result|rows/);
	});

	test.each([
		[
			"missing spans table",
			[
				{ tbl: "errors", hits: 0 },
				{ tbl: "logs", hits: 0 },
			],
		],
		[
			"duplicate errors table",
			[
				{ tbl: "errors", hits: 0 },
				{ tbl: "errors", hits: 0 },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"unexpected table name",
			[
				{ tbl: "errors", hits: 0 },
				{ tbl: "logs", hits: 0 },
				{ tbl: "metrics", hits: 0 },
			],
		],
		[
			"missing/renamed hits column",
			[
				{ tbl: "errors", count: 99 },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"boolean hits true",
			[
				{ tbl: "errors", hits: true },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"boolean hits false",
			[
				{ tbl: "errors", hits: false },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"null hits",
			[
				{ tbl: "errors", hits: null },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"negative numeric hits",
			[
				{ tbl: "errors", hits: -1 },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"negative string hits",
			[
				{ tbl: "errors", hits: "-1" },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"fractional float hits",
			[
				{ tbl: "errors", hits: 1.5 },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
		[
			"non-numeric string hits",
			[
				{ tbl: "errors", hits: "none" },
				{ tbl: "logs", hits: 0 },
				{ tbl: "spans", hits: 0 },
			],
		],
	])("fails closed in zero-PII scan on %s", (_label, rows) => {
		const res = invokeParser(
			"zero_pii_marker_scan",
			"1",
			JSON.stringify({ success: true, result: { rows } }),
		);
		expect(res.exitCode).toBe(1);
		expect(res.json.ok).toBe(false);
		expect(res.json.http_status).toBe(200);
		expect(JSON.stringify(res.json.errors)).not.toContain("HTTP status marker");
	});

	test("surfaces top-level string error and errors[].message while scrubbing secrets", () => {
		const topLevel = invokeParser(
			"sender_class_coverage",
			"0",
			JSON.stringify({ error: "rate limited" }),
			429,
		);
		expect(topLevel.exitCode).toBe(1);
		expect(topLevel.json.ok).toBe(false);
		expect(topLevel.json.http_status).toBe(429);
		expect(topLevel.json.errors).toEqual(["rate limited"]);

		const errList400 = invokeParser(
			"sender_class_coverage",
			"0",
			JSON.stringify({
				success: false,
				errors: [{ message: "unknown\x1b table" }],
			}),
			400,
		);
		expect(errList400.exitCode).toBe(1);
		expect(errList400.json.ok).toBe(false);
		expect(errList400.json.http_status).toBe(400);
		expect(errList400.json.errors).toEqual(["unknown table"]);

		const errList200 = invokeParser(
			"sender_class_coverage",
			"0",
			JSON.stringify({
				success: false,
				errors: [{ message: "query rejected" }],
			}),
			200,
		);
		expect(errList200.exitCode).toBe(1);
		expect(errList200.json.ok).toBe(false);
		expect(errList200.json.errors).toEqual(["query rejected"]);

		const nonJson = invokeParser(
			"sender_class_coverage",
			"0",
			"raw-upstream-body-never-emit",
			502,
		);
		expect(nonJson.exitCode).toBe(1);
		expect(nonJson.json.ok).toBe(false);
		expect(nonJson.json.http_status).toBe(502);
		expect(nonJson.stdout).not.toContain("raw-upstream-body-never-emit");
	});
});

describe("verify-basin.sh CLI config checks and SQL contracts", () => {
	test.each([
		[
			"invalid CLOUDFLARE_ACCOUNT_ID",
			{ CLOUDFLARE_ACCOUNT_ID: "not-hex", BASIN_SQL_TOKEN: CANARY_TOKEN },
		],
		[
			"missing BASIN_SQL_TOKEN",
			{ CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce" },
		],
		[
			"control char in BASIN_SQL_TOKEN",
			{
				CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce",
				BASIN_SQL_TOKEN: `${CANARY_TOKEN}\nX-Evil: 1`,
			},
		],
	])("exits non-zero before any network call on %s", (_label, envVars) => {
		const proc = Bun.spawnSync(["bash", SCRIPT_PATH], {
			env: { PATH: process.env.PATH ?? "", ...envVars },
		});
		expect(proc.exitCode).toBe(1);
		expect(proc.stdout.toString("utf8")).not.toContain(CANARY_TOKEN);
		expect(proc.stderr.toString("utf8")).not.toContain(CANARY_TOKEN);
	});

	test("q4 checks all 5 synthetic PII markers across all 7 text columns and script avoids jq and argv tokens", () => {
		const script = readFileSync(SCRIPT_PATH, "utf8");
		expect(script).toContain("-H @-");
		expect(script).not.toMatch(/\bjq\b/);

		for (const qName of ["q1", "q1_fallback", "q2", "q3", "q4", "q5"]) {
			const match = new RegExp(`local ${qName}="([\\s\\S]*?)"`).exec(script);
			expect(match, `missing ${qName}`).not.toBeNull();
			expect(match![1]).not.toContain(";");
		}

		const fallbackMatch = /local q1_fallback="([\s\S]*?)"/.exec(script);
		expect(fallbackMatch).not.toBeNull();
		expect(fallbackMatch![1]).toContain("FROM telemetry.errors");
		expect(fallbackMatch![1]).toContain("GROUP BY project, environment");
		expect(fallbackMatch![1]).toContain("ORDER BY project, environment");
		expect(fallbackMatch![1]).toContain("LIMIT 20");
		expect(fallbackMatch![1]).not.toContain("span_id");
		expect(fallbackMatch![1]).not.toContain("service");
		expect(fallbackMatch![1]).not.toContain("http_status");

		const q5Match = /local q5="([\s\S]*?)"/.exec(script);
		expect(q5Match).not.toBeNull();
		const q5Branches = q5Match![1].split(/\nUNION ALL\n/);
		expect(q5Branches).toHaveLength(3);
		expect(q5Branches[0]).toContain("FROM telemetry.errors");
		expect(q5Branches[1]).toContain("'logs' AS tbl");
		expect(q5Branches[1]).toContain("COUNT(*) AS n");
		expect(q5Branches[1]).toContain("MAX(received_at) AS last_seen");
		expect(q5Branches[1]).toContain("FROM telemetry.logs");
		expect(q5Branches[1]).toContain("GROUP BY project");
		expect(q5Branches[2]).toContain("FROM telemetry.spans");

		const q4Match = /local q4="([\s\S]*?)"/.exec(script);
		expect(q4Match).not.toBeNull();
		const branches = q4Match![1].split(/\nUNION ALL\n/);
		expect(branches).toHaveLength(3);

		const markers = [
			"jane.doe@example.com",
			"203.0.113.77",
			"hunter2hunter2",
			"s3cr3t-session-cookie",
			"s3cr3tval",
		];
		const expectedBranches: Array<{ table: string; columns: string[] }> = [
			{ table: "telemetry.errors", columns: ["exception_value", "frames"] },
			{ table: "telemetry.logs", columns: ["message", "attributes"] },
			{
				table: "telemetry.spans",
				columns: ["status_message", "attributes", "events"],
			},
		];

		for (let i = 0; i < expectedBranches.length; i++) {
			const { table, columns } = expectedBranches[i];
			const branch = branches[i];
			expect(branch).toContain(`FROM ${table}`);
			expect(branch).toContain(
				"WHERE project IN ('star-catcher', 'tartan', 'chinstrap')",
			);
			for (const col of columns) {
				for (const marker of markers) {
					expect(branch).toContain(`${col} LIKE '%${marker}%'`);
				}
			}
		}
	});
});

function invokeSchemaClassifier(jsonLine: string): number {
	const proc = Bun.spawnSync(
		[
			"bash",
			"-euo",
			"pipefail",
			"-c",
			'source "$1"; is_schema_error_result "$2"',
			"_",
			SCRIPT_PATH,
			jsonLine,
		],
		{
			env: {
				PATH: process.env.PATH ?? "",
				BASIN_SQL_TOKEN: CANARY_TOKEN,
			},
		},
	);
	expect(proc.stdout.toString("utf8")).not.toContain(CANARY_TOKEN);
	expect(proc.stderr.toString("utf8")).not.toContain(CANARY_TOKEN);
	return proc.exitCode;
}

describe("verify-basin.sh schema-error classifier", () => {
	test.each([
		[
			"HTTP 400 No field named span_id",
			JSON.stringify({
				query: "errors_staging_19col",
				ok: false,
				http_status: 400,
				errors: [
					"invalid query: No field named span_id. Did you mean 'telemetry.errors.event_id'?",
				],
			}),
			0,
		],
		[
			"HTTP 400 unknown column",
			JSON.stringify({
				query: "errors_staging_19col",
				ok: false,
				http_status: 400,
				errors: ["Schema error: unknown column service"],
			}),
			0,
		],
		[
			"HTTP 400 syntax error",
			JSON.stringify({
				query: "errors_staging_19col",
				ok: false,
				http_status: 400,
				errors: ["syntax error near FROM"],
			}),
			1,
		],
		[
			"HTTP 500 server error",
			JSON.stringify({
				query: "errors_staging_19col",
				ok: false,
				http_status: 500,
				errors: ["No field named span_id"],
			}),
			1,
		],
		[
			"HTTP 401 unauthorized",
			JSON.stringify({
				query: "errors_staging_19col",
				ok: false,
				http_status: 401,
				errors: ["unauthorized"],
			}),
			1,
		],
		[
			"ok true result",
			JSON.stringify({
				query: "errors_staging_19col",
				ok: true,
				http_status: 400,
				errors: ["No field named span_id"],
			}),
			1,
		],
		["invalid JSON", "{not-json", 1],
	])("%s -> exit %d", (_label, input, expected) => {
		expect(invokeSchemaClassifier(input)).toBe(expected);
	});
});

describe("verify-basin.sh main() schema fallback and logs coverage", () => {
	function runMainWithMockCurl(q1Mode: "schema_400" | "http_500" | "syntax_400" | "ok") {
		const binDir = mkdtempSync(join(tmpdir(), "verify-basin-mock-"));
		const mockCurl = join(binDir, "curl");
		const mockScript = [
			"#!/usr/bin/env python3",
			"import json, os, sys",
			"expected = os.environ['EXPECTED_TOKEN']",
			"argv = sys.argv[1:]",
			"assert all(expected not in a for a in argv), 'token leaked in argv'",
			"assert any(argv[i] == '-H' and argv[i + 1] == '@-' for i in range(len(argv) - 1)), 'missing -H @-'",
			"header = sys.stdin.read()",
			"assert header == f'Authorization: Bearer {expected}\\n', f'unexpected header: {header!r}'",
			"data_idx = argv.index('--data-raw') + 1",
			"sql = json.loads(argv[data_idx])['query']",
			"mode = os.environ['MOCK_Q1_MODE']",
			"def emit(body, status):",
			"    sys.stdout.write(json.dumps(body) + '\\n' + str(status))",
			"if 'span_id, service, http_status' in sql:",
			"    if mode == 'schema_400':",
			"        emit({'success': False, 'errors': [{'message': \"invalid query: No field named span_id. Did you mean 'telemetry.errors.event_id'?\"}]}, 400)",
			"    elif mode == 'http_500':",
			"        emit({'success': False, 'errors': [{'message': 'internal failure'}]}, 500)",
			"    elif mode == 'syntax_400':",
			"        emit({'success': False, 'errors': [{'message': 'syntax error near FROM'}]}, 400)",
			"    else:",
			"        emit({'success': True, 'result': {'rows': [{'event_id': 'evt-1', 'project': 'star-catcher', 'environment': 'staging'}]}}, 200)",
			"elif 'GROUP BY project, environment' in sql:",
			"    emit({'success': True, 'result': {'rows': [{'project': 'star-catcher', 'environment': 'staging', 'n': 1, 'last_seen': '2027-01-01T17:30:00Z'}]}}, 200)",
			"elif 'INNER JOIN' in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
			"elif 'FROM telemetry.logs' in sql and 'WHERE project =' in sql and 'LIKE' not in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
			"elif 'AS hits' in sql:",
			"    emit({'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 0}, {'tbl': 'logs', 'hits': 0}, {'tbl': 'spans', 'hits': 0}]}}, 200)",
			"elif \"'logs' AS tbl\" in sql:",
			"    emit({'success': True, 'result': {'rows': [{'tbl': 'logs', 'project': 'star-catcher', 'n': 2, 'last_seen': '2027-01-01T17:30:00Z'}, {'tbl': 'spans', 'project': 'tartan', 'n': 10, 'last_seen': '2027-01-01T17:30:00Z'}]}}, 200)",
			"else:",
			"    raise AssertionError(f'unexpected query: {sql}')",
		].join("\n");

		try {
			writeFileSync(mockCurl, `${mockScript}\n`, { mode: 0o755 });
			chmodSync(mockCurl, 0o755);
			const proc = Bun.spawnSync(["bash", SCRIPT_PATH], {
				env: {
					PATH: `${binDir}:${process.env.PATH ?? ""}`,
					CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce",
					BASIN_SQL_TOKEN: CANARY_TOKEN,
					EXPECTED_TOKEN: CANARY_TOKEN,
					MOCK_Q1_MODE: q1Mode,
				},
			});
			const stdout = proc.stdout.toString("utf8");
			const stderr = proc.stderr.toString("utf8");
			expect(stdout).not.toContain(CANARY_TOKEN);
			expect(stderr).not.toContain(CANARY_TOKEN);
			const lines = stdout
				.trim()
				.split("\n")
				.filter(Boolean)
				.map((line) => JSON.parse(line) as Record<string, unknown>);
			return { exitCode: proc.exitCode, stderr, lines };
		} finally {
			rmSync(binDir, { recursive: true, force: true });
		}
	}

	test("runs errors_schema_fallback on HTTP 400 schema error and still exits non-zero", () => {
		const res = runMainWithMockCurl("schema_400");
		expect(res.exitCode).toBe(1);
		expect(res.stderr).toBe("");
		const byQuery = new Map(res.lines.map((row) => [row.query, row]));
		expect(byQuery.get("errors_staging_19col")).toMatchObject({
			ok: false,
			http_status: 400,
		});
		expect(byQuery.get("errors_schema_fallback")).toMatchObject({
			ok: true,
			row_count: 1,
		});
		expect(byQuery.get("spans_correlated_join")).toMatchObject({ ok: true });
		expect(byQuery.get("logs_staging")).toMatchObject({ ok: true });
		expect(byQuery.get("zero_pii_marker_scan")).toMatchObject({
			ok: true,
			pii_clean: true,
		});
		const coverageRows = byQuery.get("sender_class_coverage")?.rows as Array<
			Record<string, unknown>
		>;
		expect(coverageRows.some((r) => r.tbl === "logs")).toBe(true);
	});

	test.each(["http_500", "syntax_400"] as const)(
		"skips errors_schema_fallback on %s while still exiting non-zero",
		(mode) => {
			const res = runMainWithMockCurl(mode);
			expect(res.exitCode).toBe(1);
			expect(res.stderr).toBe("");
			const names = res.lines.map((row) => row.query);
			expect(names).toContain("errors_staging_19col");
			expect(names).not.toContain("errors_schema_fallback");
			expect(names).toContain("sender_class_coverage");
		},
	);

	test("passes cleanly with logs coverage and no fallback when all queries succeed", () => {
		const res = runMainWithMockCurl("ok");
		expect(res.exitCode).toBe(0);
		expect(res.stderr).toBe("");
		const names = res.lines.map((row) => row.query);
		expect(names).toEqual([
			"errors_staging_19col",
			"spans_correlated_join",
			"logs_staging",
			"zero_pii_marker_scan",
			"sender_class_coverage",
		]);
		const coverage = res.lines.find((row) => row.query === "sender_class_coverage");
		const rows = coverage?.rows as Array<Record<string, unknown>>;
		expect(rows.some((r) => r.tbl === "logs" && r.project === "star-catcher")).toBe(true);
	});
});
