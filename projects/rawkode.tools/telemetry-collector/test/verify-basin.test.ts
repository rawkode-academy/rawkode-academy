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
	expectedTables?: string,
): ParserResult {
	const args = expectedTables === undefined
		? ["source \"$1\"; parse_response \"$2\" \"$3\"", "_", SCRIPT_PATH, name, checkZeroHits]
		: [
				"source \"$1\"; parse_response \"$2\" \"$3\" \"$4\"",
				"_",
				SCRIPT_PATH,
				name,
				checkZeroHits,
				expectedTables,
			];
	const proc = Bun.spawnSync(["bash", "-euo", "pipefail", "-c", ...args], {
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

	test("passes chinstrap_never_send_scan when errors and spans both report 0 hits", () => {
		const res = invokeParser(
			"chinstrap_never_send_scan",
			"1",
			JSON.stringify({
				success: true,
				result: {
					rows: [
						{ tbl: "errors", hits: 0 },
						{ tbl: "spans", hits: "0" },
					],
				},
			}),
			200,
			"errors,spans",
		);
		expect(res.exitCode).toBe(0);
		expect(res.json.ok).toBe(true);
		expect(res.json.pii_hits).toBe(0);
		expect(res.json.pii_clean).toBe(true);
	});

	test.each([
		["errors hit", [{ tbl: "errors", hits: 1 }, { tbl: "spans", hits: 0 }]],
		["spans hit", [{ tbl: "errors", hits: 0 }, { tbl: "spans", hits: 1 }]],
	])("fails chinstrap_never_send_scan on %s", (_label, rows) => {
		const res = invokeParser(
			"chinstrap_never_send_scan",
			"1",
			JSON.stringify({ success: true, result: { rows } }),
			200,
			"errors,spans",
		);
		expect(res.exitCode).toBe(1);
		expect(res.json.ok).toBe(true);
		expect(res.json.pii_hits).toBe(1);
		expect(res.json.pii_clean).toBe(false);
	});

	test.each([
		["missing result.rows", JSON.stringify({ success: true, result: {} })],
		[
			"missing hits column",
			JSON.stringify({
				success: true,
				result: { rows: [{ tbl: "errors", count: 0 }, { tbl: "spans", hits: 0 }] },
			}),
		],
		[
			"missing spans row",
			JSON.stringify({ success: true, result: { rows: [{ tbl: "errors", hits: 0 }] } }),
		],
		[
			"missing errors row",
			JSON.stringify({ success: true, result: { rows: [{ tbl: "spans", hits: 0 }] } }),
		],
		[
			"unexpected logs row",
			JSON.stringify({
				success: true,
				result: {
					rows: [
						{ tbl: "errors", hits: 0 },
						{ tbl: "logs", hits: 0 },
						{ tbl: "spans", hits: 0 },
					],
				},
			}),
		],
	])("fails closed in chinstrap_never_send_scan on %s", (_label, body) => {
		const res = invokeParser(
			"chinstrap_never_send_scan",
			"1",
			body,
			200,
			"errors,spans",
		);
		expect(res.exitCode).toBe(1);
		expect(res.json.ok).toBe(false);
		expect(res.json.http_status).toBe(200);
	});

	test.each([
		["explicit empty string", ""],
		["whitespace-only", " , "],
	])("fails closed on %s expected_tables even for 3-row payload", (_label, expectedTables) => {
		const res = invokeParser(
			"chinstrap_never_send_scan",
			"1",
			JSON.stringify({
				success: true,
				result: {
					rows: [
						{ tbl: "errors", hits: 0 },
						{ tbl: "logs", hits: 0 },
						{ tbl: "spans", hits: 0 },
					],
				},
			}),
			200,
			expectedTables,
		);
		expect(res.exitCode).toBe(1);
		expect(res.json.ok).toBe(false);
		expect(res.json.http_status).toBe(200);
		expect(res.json.errors).toEqual(["expected_tables must not be empty"]);
	});

	test("run_query fails closed when explicit empty expected_tables is passed", () => {
		const binDir = mkdtempSync(join(tmpdir(), "verify-basin-rq-mock-"));
		const mockCurl = join(binDir, "curl");
		const mockScript = [
			"#!/usr/bin/env python3",
			"import json, sys",
			"sys.stdin.read()",
			"body = {'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 0}, {'tbl': 'logs', 'hits': 0}, {'tbl': 'spans', 'hits': 0}]}}",
			"sys.stdout.write(json.dumps(body) + '\\n200')",
		].join("\n");
		try {
			writeFileSync(mockCurl, `${mockScript}\n`, { mode: 0o755 });
			chmodSync(mockCurl, 0o755);
			const proc = Bun.spawnSync(
				[
					"bash",
					"-euo",
					"pipefail",
					"-c",
					'source "$1"; run_query "https://example.invalid/query" "$BASIN_SQL_TOKEN" "chinstrap_never_send_scan" "SELECT 1" 1 ""',
					"_",
					SCRIPT_PATH,
				],
				{
					env: {
						PATH: `${binDir}:${process.env.PATH ?? ""}`,
						BASIN_SQL_TOKEN: CANARY_TOKEN,
					},
				},
			);
			const stdout = proc.stdout.toString("utf8");
			const stderr = proc.stderr.toString("utf8");
			expect(stdout).not.toContain(CANARY_TOKEN);
			expect(stderr).not.toContain(CANARY_TOKEN);
			expect(proc.exitCode).toBe(1);
			const parsed = JSON.parse(stdout) as Record<string, unknown>;
			expect(parsed.ok).toBe(false);
			expect(parsed.errors).toEqual(["expected_tables must not be empty"]);
		} finally {
			rmSync(binDir, { recursive: true, force: true });
		}
	});

	test.each([
		["chinstrap_never_send_errors_paths", "errors"],
		["chinstrap_never_send_spans_paths_core", "spans"],
	] as const)("passes and fails closed on single-table %s (%s)", (queryName, table) => {
		const okRes = invokeParser(
			queryName,
			"1",
			JSON.stringify({ success: true, result: { rows: [{ tbl: table, hits: 0 }] } }),
			200,
			table,
		);
		expect(okRes.exitCode).toBe(0);
		expect(okRes.json).toMatchObject({ ok: true, pii_hits: 0, pii_clean: true });

		const hitRes = invokeParser(
			queryName,
			"1",
			JSON.stringify({ success: true, result: { rows: [{ tbl: table, hits: 1 }] } }),
			200,
			table,
		);
		expect(hitRes.exitCode).toBe(1);
		expect(hitRes.json).toMatchObject({ ok: true, pii_hits: 1, pii_clean: false });

		const wrongTable = table === "errors" ? "spans" : "errors";
		const badRes = invokeParser(
			queryName,
			"1",
			JSON.stringify({ success: true, result: { rows: [{ tbl: wrongTable, hits: 0 }] } }),
			200,
			table,
		);
		expect(badRes.exitCode).toBe(1);
		expect(badRes.json.ok).toBe(false);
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

		for (const qName of [
			"q1",
			"q1_fallback",
			"q2",
			"q3",
			"q4",
			"q5",
			"q6",
			"q7",
			"q8a",
			"q8b",
			"q8c",
			"q8d",
			"q8e",
			"q9",
			"q10",
			"q11",
		]) {
			const match = new RegExp(`local ${qName}="([\\s\\S]*?)"`).exec(script);
			expect(match, `missing ${qName}`).not.toBeNull();
			expect(match![1]).not.toContain(";");
			const boolOps = (match![1].match(/\b(?:AND|OR|NOT)\b/gi) ?? []).length;
			expect(boolOps, `${qName} boolean operator count ${boolOps} exceeds 50`).toBeLessThanOrEqual(50);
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

		const q6Match = /local q6="([\s\S]*?)"/.exec(script);
		expect(q6Match).not.toBeNull();
		const q6 = q6Match![1];
		expect(q6).toContain("FROM telemetry.errors");
		expect(q6).toContain("WHERE project = 'chinstrap' AND environment = 'staging'");
		expect(q6).toContain("ORDER BY received_at DESC");
		expect(q6).toContain("LIMIT 10");
		for (const col of [
			"event_id",
			"occurred_at",
			"received_at",
			"project",
			"environment",
			"release",
			"platform",
			"level",
			"handled",
			"exception_type",
			"exception_value",
			"trace_id",
			"span_id",
			"service",
			"frames",
		]) {
			expect(q6).toContain(col);
		}

		const q7Match = /local q7="([\s\S]*?)"/.exec(script);
		expect(q7Match).not.toBeNull();
		const q7 = q7Match![1];
		expect(q7).toContain("FROM telemetry.spans");
		expect(q7).toContain("WHERE project = 'chinstrap' AND environment = 'staging'");
		expect(q7).toContain("ORDER BY received_at DESC");
		expect(q7).toContain("LIMIT 20");
		for (const col of [
			"trace_id",
			"span_id",
			"parent_span_id",
			"project",
			"service",
			"environment",
			"release",
			"name",
			"kind",
			"started_at",
			"received_at",
			"duration_ms",
			"status",
			"status_message",
			"attributes",
			"events",
		]) {
			expect(q7).toContain(col);
		}

		const q8Specs: Array<{ name: string; table: string }> = [
			{ name: "q8a", table: "telemetry.errors" },
			{ name: "q8b", table: "telemetry.errors" },
			{ name: "q8c", table: "telemetry.spans" },
			{ name: "q8d", table: "telemetry.spans" },
			{ name: "q8e", table: "telemetry.spans" },
		];
		for (const { name, table } of q8Specs) {
			const match = new RegExp(`local ${name}="([\\s\\S]*?)"`).exec(script);
			expect(match, `missing ${name}`).not.toBeNull();
			const sql = match![1];
			expect(sql).not.toContain("UNION ALL");
			expect(sql).toContain(`FROM ${table}`);
			expect(sql).toContain("WHERE project = 'chinstrap'");
			expect(sql.toLowerCase()).not.toContain("'%transcript%'");
			expect(sql).not.toContain("LIKE '%window_title%'");
		}

		const q9Match = /local q9="([\s\S]*?)"/.exec(script);
		expect(q9Match).not.toBeNull();
		const q9 = q9Match![1];
		expect(q9).toContain("FROM telemetry.errors");
		expect(q9).toContain("WHERE project = 'tartan' AND environment = 'staging'");
		expect(q9).toContain("ORDER BY received_at DESC");
		expect(q9).toContain("LIMIT 10");
		for (const col of [
			"event_id",
			"occurred_at",
			"received_at",
			"project",
			"environment",
			"release",
			"platform",
			"level",
			"handled",
			"exception_type",
			"exception_value",
			"trace_id",
			"span_id",
			"service",
			"http_status",
			"method",
			"url_path",
			"frames",
		]) {
			expect(q9).toContain(col);
		}

		const q10Match = /local q10="([\s\S]*?)"/.exec(script);
		expect(q10Match).not.toBeNull();
		const q10 = q10Match![1];
		expect(q10).toContain("FROM telemetry.spans s");
		expect(q10).toContain("INNER JOIN");
		expect(q10).toContain("FROM telemetry.errors");
		expect(q10).toContain(
			"WHERE project = 'tartan' AND environment = 'staging' AND trace_id <> ''",
		);
		expect(q10).toContain("ON s.project = e.project AND s.trace_id = e.trace_id");
		expect(q10).toContain("WHERE s.project = 'tartan'");
		expect(q10).toContain("ORDER BY s.started_at");
		expect(q10).toContain("LIMIT 100");
		for (const col of [
			"s.trace_id",
			"s.span_id",
			"s.parent_span_id",
			"s.project",
			"s.service",
			"s.environment",
			"s.release",
			"s.name",
			"s.kind",
			"s.started_at",
			"s.received_at",
			"s.duration_ms",
			"s.status",
			"s.status_message",
			"s.attributes",
			"s.events",
		]) {
			expect(q10).toContain(col);
		}

		const q11Match = /local q11="([\s\S]*?)"/.exec(script);
		expect(q11Match).not.toBeNull();
		const q11 = q11Match![1];
		expect(q11).toContain("FROM telemetry.spans");
		expect(q11).toContain("WHERE project = 'tartan' AND trace_id <> '' AND span_id <> ''");
		expect(q11).toContain("LIMIT 1");
		expect(q11.toUpperCase()).not.toContain("ORDER BY");
		for (const col of [
			"trace_id",
			"span_id",
			"service",
			"name",
			"started_at",
			"received_at",
		]) {
			expect(q11).toContain(col);
		}

		// Verify no PUBLIC_PROJECTS key value from wrangler.jsonc is hardcoded in verify-basin.sh.
		const wranglerPath = join(import.meta.dir, "../wrangler.jsonc");
		const wrangler = JSON.parse(
			readFileSync(wranglerPath, "utf8").replace(/^\s*\/\/.*$/gm, ""),
		) as { vars?: { PUBLIC_PROJECTS?: Array<{ keys?: Array<{ value: string }> }> } };
		for (const proj of wrangler.vars?.PUBLIC_PROJECTS ?? []) {
			for (const key of proj.keys ?? []) {
				expect(script).not.toContain(key.value);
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
	type Q8Mode =
		| "ok"
		| "error_home_hit"
		| "error_probe_hit"
		| "span_window_title_hit"
		| "span_probe_hit"
		| "missing_rows"
		| "missing_hits"
		| "wrong_table";

	function likePatternToRegExp(sqlPattern: string): RegExp {
		let re = "^";
		for (let i = 0; i < sqlPattern.length; i++) {
			const ch = sqlPattern[i]!;
			if (ch === "\\" && i + 1 < sqlPattern.length) {
				re += sqlPattern[i + 1]!.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
				i += 1;
			} else if (ch === "%") {
				re += "[\\s\\S]*";
			} else if (ch === "_") {
				re += "[\\s\\S]";
			} else {
				re += ch.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
			}
		}
		re += "$";
		return new RegExp(re);
	}

	function runMainWithMockCurl(
		q1Mode: "schema_400" | "http_500" | "syntax_400" | "ok",
		q8Mode: Q8Mode = "ok",
	) {
		const binDir = mkdtempSync(join(tmpdir(), "verify-basin-mock-"));
		const mockCurl = join(binDir, "curl");
		const capturedPath = join(binDir, "captured-sql.json");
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
			"captured_path = os.environ['CAPTURED_SQL_PATH']",
			"captured = json.load(open(captured_path)) if os.path.exists(captured_path) else []",
			"captured.append(sql)",
			"with open(captured_path, 'w') as fh:",
			"    json.dump(captured, fh)",
			"mode = os.environ['MOCK_Q1_MODE']",
			"q8_mode = os.environ['MOCK_Q8_MODE']",
			"def emit(body, status):",
			"    sys.stdout.write(json.dumps(body) + '\\n' + str(status))",
			"if 'span_id, service, http_status' in sql and \"project = 'star-catcher'\" in sql:",
			"    if mode == 'schema_400':",
			"        emit({'success': False, 'errors': [{'message': \"invalid query: No field named span_id. Did you mean 'telemetry.errors.event_id'?\"}]}, 400)",
			"    elif mode == 'http_500':",
			"        emit({'success': False, 'errors': [{'message': 'internal failure'}]}, 500)",
			"    elif mode == 'syntax_400':",
			"        emit({'success': False, 'errors': [{'message': 'syntax error near FROM'}]}, 400)",
			"    else:",
			"        emit({'success': True, 'result': {'rows': [{'event_id': 'evt-1', 'project': 'star-catcher', 'environment': 'staging'}]}}, 200)",
			"elif 'span_id, service, http_status' in sql and \"project = 'tartan'\" in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
			"elif 'GROUP BY project, environment' in sql:",
			"    emit({'success': True, 'result': {'rows': [{'project': 'star-catcher', 'environment': 'staging', 'n': 1, 'last_seen': '2027-01-01T17:30:00Z'}]}}, 200)",
			"elif 'INNER JOIN' in sql and \"project = 'star-catcher'\" in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
			"elif 'INNER JOIN' in sql and \"project = 'tartan'\" in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
			"elif 'FROM telemetry.spans' in sql and \"project = 'tartan'\" in sql and 'LIMIT 1' in sql and 'ORDER BY' not in sql:",
			"    emit({'success': True, 'result': {'rows': [{'trace_id': 'a' * 32, 'span_id': 'b' * 16, 'service': 'tartan-gateway', 'name': 'GET /api', 'started_at': '2027-01-02T00:00:00Z', 'received_at': '2027-01-02T00:00:01Z'}]}}, 200)",
			"elif 'FROM telemetry.logs' in sql and 'WHERE project =' in sql and 'LIKE' not in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
			"elif 'AS hits' in sql and 'FROM telemetry.errors' in sql and \"project = 'chinstrap'\" in sql and '/home/' in sql:",
			"    if q8_mode == 'error_home_hit':",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 1}]}}, 200)",
			"    elif q8_mode == 'missing_rows':",
			"        emit({'success': True, 'result': {}}, 200)",
			"    else:",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 0}]}}, 200)",
			"elif 'AS hits' in sql and 'FROM telemetry.errors' in sql and \"project = 'chinstrap'\" in sql and 'jane.doe@example.com' in sql:",
			"    if q8_mode == 'error_probe_hit':",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 1}]}}, 200)",
			"    elif q8_mode == 'missing_hits':",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'errors'}]}}, 200)",
			"    else:",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 0}]}}, 200)",
			"elif 'AS hits' in sql and 'FROM telemetry.spans' in sql and \"project = 'chinstrap'\" in sql and '/home/' in sql and 'status_message LIKE' in sql:",
			"    if q8_mode == 'span_window_title_hit':",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'spans', 'hits': 2}]}}, 200)",
			"    else:",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'spans', 'hits': 0}]}}, 200)",
			"elif 'AS hits' in sql and 'FROM telemetry.spans' in sql and \"project = 'chinstrap'\" in sql and '/home/' in sql and 'attributes LIKE' in sql:",
			"    if q8_mode == 'wrong_table':",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 0}]}}, 200)",
			"    else:",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'spans', 'hits': 0}]}}, 200)",
			"elif 'AS hits' in sql and 'FROM telemetry.spans' in sql and \"project = 'chinstrap'\" in sql and 'jane.doe@example.com' in sql:",
			"    if q8_mode == 'span_probe_hit':",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'spans', 'hits': 1}]}}, 200)",
			"    else:",
			"        emit({'success': True, 'result': {'rows': [{'tbl': 'spans', 'hits': 0}]}}, 200)",
			"elif 'AS hits' in sql:",
			"    emit({'success': True, 'result': {'rows': [{'tbl': 'errors', 'hits': 0}, {'tbl': 'logs', 'hits': 0}, {'tbl': 'spans', 'hits': 0}]}}, 200)",
			"elif \"'logs' AS tbl\" in sql:",
			"    emit({'success': True, 'result': {'rows': [{'tbl': 'logs', 'project': 'star-catcher', 'n': 2, 'last_seen': '2027-01-01T17:30:00Z'}, {'tbl': 'spans', 'project': 'tartan', 'n': 10, 'last_seen': '2027-01-01T17:30:00Z'}]}}, 200)",
			"elif 'FROM telemetry.errors' in sql and \"project = 'chinstrap'\" in sql and 'LIMIT 10' in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
			"elif 'FROM telemetry.spans' in sql and \"project = 'chinstrap'\" in sql and 'LIMIT 20' in sql:",
			"    emit({'success': True, 'result': {'rows': []}}, 200)",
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
					MOCK_Q8_MODE: q8Mode,
					CAPTURED_SQL_PATH: capturedPath,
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
			const capturedSql = JSON.parse(readFileSync(capturedPath, "utf8")) as string[];
			return { exitCode: proc.exitCode, stderr, lines, capturedSql };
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

	test("passes cleanly with logs coverage, chinstrap queries, and no fallback when all queries succeed", () => {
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
			"chinstrap_errors_staging",
			"chinstrap_correlated_spans",
			"chinstrap_never_send_errors_paths",
			"chinstrap_never_send_errors_probes",
			"chinstrap_never_send_spans_paths_core",
			"chinstrap_never_send_spans_paths_json",
			"chinstrap_never_send_spans_probes",
			"tartan_errors_staging",
			"tartan_correlated_spans",
			"tartan_recent_span_sample",
		]);
		const coverage = res.lines.find((row) => row.query === "sender_class_coverage");
		const rows = coverage?.rows as Array<Record<string, unknown>>;
		expect(rows.some((r) => r.tbl === "logs" && r.project === "star-catcher")).toBe(true);
		for (const qName of [
			"chinstrap_never_send_errors_paths",
			"chinstrap_never_send_errors_probes",
			"chinstrap_never_send_spans_paths_core",
			"chinstrap_never_send_spans_paths_json",
			"chinstrap_never_send_spans_probes",
		]) {
			const qRes = res.lines.find((row) => row.query === qName);
			expect(qRes).toMatchObject({ ok: true, pii_hits: 0, pii_clean: true });
		}
		for (const qName of [
			"tartan_errors_staging",
			"tartan_correlated_spans",
			"tartan_recent_span_sample",
		]) {
			const qRes = res.lines.find((row) => row.query === qName);
			expect(qRes).toMatchObject({ ok: true });
		}
		const q11Res = res.lines.find((row) => row.query === "tartan_recent_span_sample");
		expect(q11Res?.row_count).toBe(1);

		// Permanent guard: every query sent by main() must stay well under Basin SQL's 64-operator cap.
		expect(res.capturedSql).toHaveLength(15);
		for (let i = 0; i < res.capturedSql.length; i++) {
			const sql = res.capturedSql[i]!;
			const boolOps = (sql.match(/\b(?:AND|OR|NOT)\b/gi) ?? []).length;
			expect(
				boolOps,
				`${names[i]} boolean operator count ${boolOps} exceeds 50`,
			).toBeLessThanOrEqual(50);
		}
		expect(res.capturedSql[14]!.toUpperCase()).not.toContain("ORDER BY");

		// Validate combined runtime q8a-q8e SQL predicates under DataFusion LIKE semantics (backslash escapes).
		const q8aSql = res.capturedSql[7]!;
		const q8bSql = res.capturedSql[8]!;
		const q8cSql = res.capturedSql[9]!;
		const q8dSql = res.capturedSql[10]!;
		const q8eSql = res.capturedSql[11]!;
		for (const sql of [q8aSql, q8cSql, q8dSql]) {
			expect(sql).toContain("LIKE '%window\\_title%'");
		}
		for (const sql of [q8aSql, q8bSql, q8cSql, q8dSql, q8eSql]) {
			expect(sql.toLowerCase()).not.toContain("'%transcript%'");
			expect(sql).not.toContain("LIKE '%window_title%'");
		}
		const tableSpecs: Array<{ sqlParts: string[]; cols: string[]; jsonCols: string[] }> = [
			{
				sqlParts: [q8aSql, q8bSql],
				cols: ["exception_type", "exception_value", "frames"],
				jsonCols: ["frames"],
			},
			{
				sqlParts: [q8cSql, q8dSql, q8eSql],
				cols: ["name", "attributes", "events", "status_message"],
				jsonCols: ["attributes", "events"],
			},
		];
		const forbiddenSamples = [
			"/home/alice/a.rs",
			"/Users/alice/a.rs",
			"C:\\Users\\alice\\a.rs",
			"/build/source/src/lib.rs",
			"alice@example.com",
			"Bearer tok",
			"X-Sentry-Auth",
			"X-Telemetry-Key",
			"secret-token-probe",
			"198.51.100.42",
			"window_title",
			"glossary",
			"screenshot",
			"jane.doe@example.com",
			"203.0.113.77",
			"hunter2hunter2",
			"s3cr3t-session-cookie",
			"s3cr3tval",
			"Secret Window Title",
			"private-recording-folder",
			"secret glossary term",
			"private transcript words",
		];
		const cleanSamples = [
			"transcription.job",
			'{"stage":"transcription.job","duration":"42ms"}',
			"windowXtitle",
		];

		for (const { sqlParts, cols, jsonCols } of tableSpecs) {
			const patternsByCol = new Map<string, RegExp[]>();
			for (const part of sqlParts) {
				const likeRe = /([a-z_]+) LIKE '([^']*)'/g;
				for (let m = likeRe.exec(part); m !== null; m = likeRe.exec(part)) {
					expect(m[2]!.toLowerCase()).not.toBe("%transcript%");
					const list = patternsByCol.get(m[1]!) ?? [];
					list.push(likePatternToRegExp(m[2]!));
					patternsByCol.set(m[1]!, list);
				}
			}
			for (const col of cols) {
				const regexes = patternsByCol.get(col) ?? [];
				for (const sample of forbiddenSamples) {
					expect(
						regexes.some((re) => re.test(sample)),
						`${col} should match ${sample}`,
					).toBe(true);
				}
				if (jsonCols.includes(col)) {
					const jsonWinPath = JSON.stringify("C:\\Users\\alice\\a.rs");
					expect(
						regexes.some((re) => re.test(jsonWinPath)),
						`${col} should match JSON-escaped ${jsonWinPath}`,
					).toBe(true);
				}
				for (const clean of cleanSamples) {
					expect(
						regexes.some((re) => re.test(clean)),
						`${col} must not false-positive on ${clean}`,
					).toBe(false);
				}
			}
		}
	});

	test.each([
		["error_home_hit", "chinstrap_never_send_errors_paths"],
		["error_probe_hit", "chinstrap_never_send_errors_probes"],
		["span_window_title_hit", "chinstrap_never_send_spans_paths_core"],
		["span_probe_hit", "chinstrap_never_send_spans_probes"],
	] as const)("fails closed in main() when %s hits %s", (mode, queryName) => {
		const res = runMainWithMockCurl("ok", mode);
		expect(res.exitCode).toBe(1);
		expect(res.stderr).toBe("");
		const qRes = res.lines.find((row) => row.query === queryName);
		expect(qRes?.ok).toBe(true);
		expect(qRes?.pii_clean).toBe(false);
		expect(Number(qRes?.pii_hits)).toBeGreaterThanOrEqual(1);
	});

	test.each([
		["missing_rows", "chinstrap_never_send_errors_paths"],
		["missing_hits", "chinstrap_never_send_errors_probes"],
		["wrong_table", "chinstrap_never_send_spans_paths_json"],
	] as const)("fails closed in main() when response has %s on %s", (mode, queryName) => {
		const res = runMainWithMockCurl("ok", mode);
		expect(res.exitCode).toBe(1);
		expect(res.stderr).toBe("");
		const qRes = res.lines.find((row) => row.query === queryName);
		expect(qRes?.ok).toBe(false);
	});
});
