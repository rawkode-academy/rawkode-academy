import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";

const infraCue = readFileSync(
	new URL("../infrastructure.cue", import.meta.url),
	"utf8",
);

function stripLineComments(source: string): string {
	let out = "";
	let inString = false;
	for (let i = 0; i < source.length; i++) {
		const ch = source[i];
		const next = source[i + 1];
		if (inString) {
			out += ch;
			if (ch === "\\" && next !== undefined) {
				out += next;
				i++;
			} else if (ch === '"') {
				inString = false;
			}
			continue;
		}
		if (ch === '"') {
			inString = true;
			out += ch;
			continue;
		}
		if (ch === "/" && next === "/") {
			while (i < source.length && source[i] !== "\n") {
				i++;
			}
			if (i < source.length) out += "\n";
			continue;
		}
		out += ch;
	}
	return out;
}

function findMatchingDelimiter(
	source: string,
	openIndex: number,
	openChar: string,
	closeChar: string,
): number {
	let depth = 0;
	let inString = false;
	for (let i = openIndex; i < source.length; i++) {
		const ch = source[i];
		if (inString) {
			if (ch === "\\" && i + 1 < source.length) {
				i++;
			} else if (ch === '"') {
				inString = false;
			}
			continue;
		}
		if (ch === '"') {
			inString = true;
			continue;
		}
		if (ch === openChar) depth++;
		else if (ch === closeChar) {
			depth--;
			if (depth === 0) return i;
		}
	}
	throw new Error(`Unmatched ${openChar} starting at index ${openIndex}`);
}

function extractBalancedBlock(
	source: string,
	marker: RegExp,
	openChar = "{",
	closeChar = "}",
): string {
	const match = marker.exec(source);
	if (!match) throw new Error(`Missing block matching ${marker}`);
	const openIndex = source.indexOf(openChar, match.index + match[0].length - 1);
	if (openIndex === -1) throw new Error(`Missing ${openChar} for ${marker}`);
	const closeIndex = findMatchingDelimiter(
		source,
		openIndex,
		openChar,
		closeChar,
	);
	return source.slice(openIndex, closeIndex + 1);
}

function extractRuleObjects(rulesArray: string): string[] {
	const rules: string[] = [];
	let inString = false;
	for (let i = 1; i < rulesArray.length - 1; i++) {
		const ch = rulesArray[i];
		if (inString) {
			if (ch === "\\" && i + 1 < rulesArray.length) {
				i++;
			} else if (ch === '"') {
				inString = false;
			}
			continue;
		}
		if (ch === '"') {
			inString = true;
			continue;
		}
		if (ch === "{") {
			const end = findMatchingDelimiter(rulesArray, i, "{", "}");
			rules.push(rulesArray.slice(i, end + 1));
			i = end;
		}
	}
	return rules;
}

function extractStringField(block: string, field: string): string {
	const re = new RegExp(`\\b${field}:\\s*("(?:\\\\.|[^"\\\\])*")`);
	const match = re.exec(block);
	if (!match) throw new Error(`Missing string field ${field}`);
	return JSON.parse(match[1]) as string;
}

describe("Cloudflare WAF rate-limit IaC contracts", () => {
	const code = stripLineComments(infraCue);

	test("imports cloudflare_zone and cloudflare_ruleset", () => {
		expect(code).toContain(
			'cloudflare_zone "registry.terraform.io/cloudflare/cloudflare/data/cloudflare_zone"',
		);
		expect(code).toContain(
			'cloudflare_ruleset "registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_ruleset"',
		);
	});

	test("rawkode_tools_zone looks up the active rawkode.tools zone", () => {
		const zoneBlock = extractBalancedBlock(
			code,
			/\brawkode_tools_zone:\s*cloudflare_zone\.#DataSource\s*&\s*\{/,
		);
		expect(zoneBlock).toMatch(/\baccount:\s*id:\s*_account\b/);
		expect(extractStringField(zoneBlock, "match")).toBe("all");
		expect(extractStringField(zoneBlock, "name")).toBe("rawkode.tools");
		expect(extractStringField(zoneBlock, "status")).toBe("active");
	});

	test("telemetry_collector_waf_ratelimit defines a single Free-plan http_ratelimit rule", () => {
		const rulesetBlock = extractBalancedBlock(
			code,
			/\btelemetry_collector_waf_ratelimit:\s*cloudflare_ruleset\.#Resource\s*&\s*\{/,
		);
		expect(rulesetBlock).toMatch(
			/\bzone_id:\s*infrastructure\.data\.rawkode_tools_zone\.outputs\.id\b/,
		);
		expect(extractStringField(rulesetBlock, "kind")).toBe("zone");
		expect(extractStringField(rulesetBlock, "phase")).toBe("http_ratelimit");

		expect(rulesetBlock).not.toMatch(/\baction_parameters\b/);
		expect(rulesetBlock).not.toMatch(/\brequests_to_origin\b/);
		expect(rulesetBlock).not.toContain("http.host");
		expect(rulesetBlock).not.toContain("http.request.full_uri");

		const rulesArray = extractBalancedBlock(
			rulesetBlock,
			/\brules:\s*\[/,
			"[",
			"]",
		);
		const rules = extractRuleObjects(rulesArray);
		expect(rules).toHaveLength(1);

		const rule = rules[0];
		expect(extractStringField(rule, "ref")).toBe(
			"telemetry_collector_ratelimit",
		);
		expect(extractStringField(rule, "action")).toBe("block");
		expect(rule).toMatch(/\benabled:\s*true\b/);

		const expression = extractStringField(rule, "expression");
		expect(expression).toBe(
			'(starts_with(http.request.uri.path, "/api/") or http.request.uri.path eq "/v1/traces")',
		);
		expect(expression).toContain('starts_with(http.request.uri.path, "/api/")');
		expect(expression).toContain('http.request.uri.path eq "/v1/traces"');
		expect(expression).not.toContain("http.host");
		expect(expression).not.toContain("http.request.full_uri");

		const ratelimitBlock = extractBalancedBlock(rule, /\bratelimit:\s*\{/);
		expect(ratelimitBlock).toMatch(
			/\bcharacteristics:\s*\["cf\.colo\.id",\s*"ip\.src"\]/,
		);
		expect(ratelimitBlock).toMatch(/\bperiod:\s*10\b/);
		expect(ratelimitBlock).toMatch(/\brequests_per_period:\s*30\b/);
		expect(ratelimitBlock).toMatch(/\bmitigation_timeout:\s*10\b/);
	});
});
