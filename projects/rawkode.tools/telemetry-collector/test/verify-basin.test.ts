import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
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

		for (const qName of ["q1", "q2", "q3", "q4", "q5"]) {
			const match = new RegExp(`local ${qName}="([\\s\\S]*?)"`).exec(script);
			expect(match, `missing ${qName}`).not.toBeNull();
			expect(match![1]).not.toContain(";");
		}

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
			for (const col of columns) {
				for (const marker of markers) {
					expect(branch).toContain(`${col} LIKE '%${marker}%'`);
				}
			}
		}
	});
});
