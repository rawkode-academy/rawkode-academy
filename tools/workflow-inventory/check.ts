import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dir, "../..");
const workflowDir = join(root, ".github/workflows");
const columns = [
	"workflow", "sha256", "trigger", "runner", "dependencies", "permissions",
	"credentials", "artifacts", "owner", "project", "result", "target", "PR",
	"evidence", "blocker", "removal",
] as const;

type Row = Record<(typeof columns)[number], string>;
type Job = {
	"runs-on": string;
	environment?: string | { name: string };
	permissions?: Record<string, string>;
	needs?: string | string[];
	strategy?: { matrix?: { include?: { runner: string }[] } };
	steps: { uses?: string; with?: { name?: string }; run?: string }[];
};
type Workflow = {
	on: Record<string, {
		branches?: string[];
		tags?: string[];
		types?: string[];
		inputs?: Record<string, unknown>;
		paths?: string[];
	} | { cron: string }[] | null>;
	permissions?: Record<string, string>;
	jobs: Record<string, Job>;
};

function summary(values: string[]) {
	return [...new Set(values)].sort().join(",") || "-";
}

// Only record names and permissions. Never copy command bodies, values,
// step output, manual input defaults or the job's environment variables.
export function describe(source: string) {
	const w = Bun.YAML.parse(source) as Workflow;
	const events = Object.entries(w.on).flatMap(([event, spec]) => {
		if (Array.isArray(spec)) {
			if (event !== "schedule") throw new Error("Unexpected list for " + event);
			return spec.map(({ cron }) => "cron " + cron);
		}
		if (event === "schedule") throw new Error("Expected a list of schedules");
		const detail = [
			...(spec?.branches ?? []), ...(spec?.tags ?? []), ...(spec?.types ?? []),
			...Object.keys(spec?.inputs ?? {}),
			...(spec?.paths ? [spec.paths.length + " path filters"] : []),
		];
		return [event + (detail.length ? "(" + detail.join("|") + ")" : "")];
	});
	const jobs = Object.values(w.jobs);
	const runners = jobs.flatMap(job => job["runs-on"] === "${{ matrix.runner }}"
		? job.strategy!.matrix!.include!.map(row => row.runner)
		: [job["runs-on"]]);
	const steps = jobs.flatMap(job => job.steps);
	const dependencies = steps.flatMap(step => {
		if (step.uses) return [step.uses.split("@")[0]];
		const cmd = step.run ?? "";
		const tools = ["bun", "cuenv", "nix", "cargo", "docker", "flutter", "gh", "flux", "jq"];
		const ci = cmd.match(/cuenv ci --pipeline ([^\s]+)/);
		return [
			...tools.filter(tool => new RegExp("\\b" + tool + "\\s").test(cmd)),
			...(ci ? ["pipeline=" + ci[1]] : []),
		];
	});
	const permissions = jobs.flatMap(job => Object.entries(job.permissions ?? w.permissions ?? {})
		.map(([name, access]) => name + "=" + access));
	const credentials = Array.from(source.matchAll(/\b(secrets|vars)\.([A-Z][A-Z0-9_]*)\b/g), match => match[0]);
	if (source.includes("github.token")) credentials.push("secrets.GITHUB_TOKEN");
	if (permissions.includes("id-token=write")) credentials.push("OIDC");
	for (const { environment } of jobs) {
		if (environment) credentials.push("env=" + (typeof environment === "string" ? environment : environment.name));
	}
	const artifacts = steps.flatMap(step => step.uses?.startsWith("actions/upload-artifact@")
		? [step.with?.name ?? "artifact"] : []);
	return {
		sha256: createHash("sha256").update(source).digest("hex"),
		trigger: summary(events), runner: summary(runners),
		dependencies: summary([...dependencies, ...jobs.flatMap(job => job.needs ?? []).map(id => "needs=" + id)]),
		permissions: summary(permissions), credentials: summary(credentials), artifacts: summary(artifacts),
	};
}

export function parse(tsv: string): Row[] {
	const [header, ...lines] = tsv.trimEnd().split("\n");
	if (header !== columns.join("\t")) throw new Error("Unexpected inventory columns");
	const seen = new Set<string>();
	return lines.map(line => {
		const fields = line.split("\t");
		const file = fields[0];
		if (fields.length !== columns.length || fields.some(field => !field.trim()))
			throw new Error("Missing inventory field for " + file);
		if (!/^[a-zA-Z0-9_.-]+\.ya?ml$/.test(file) || seen.has(file))
			throw new Error("Invalid or duplicate workflow " + file);
		seen.add(file);
		return Object.fromEntries(columns.map((key, i) => [key, fields[i]])) as Row;
	});
}

const run = "run_[a-z0-9]+@[a-f0-9]{40}";
const list = (item: string) => new RegExp(`^${item}(,${item})*$`);

// How a workflow may leave. Each needs its pull request, and a reader still
// has to open the runs and the note: this only checks that they are recorded.
const removals: Record<string, (row: Row, readme: string) => boolean> = {
	// Replaced here: native runs of this repository.
	removed: row => row.target !== "-" && list(run).test(row.evidence),
	// Its project left: runs in the repository that has it now.
	moved: row => row.target !== "-" && list(`[a-z0-9-]+/[a-z0-9-]+:${run}`).test(row.evidence),
	// Nothing replaces it, and the owner said so in a note in the README.
	"loss-accepted": (row, readme) => row.target === "-" && /^loss-[a-z0-9-]+$/.test(row.evidence)
		&& readme.includes("\n- `" + row.evidence + "` "),
};

export function audit(rows: Row[], files: Map<string, string>, readme = "") {
	const errors: string[] = [];
	const names = new Set(rows.map(row => row.workflow));
	for (const file of files.keys()) {
		if (!names.has(file)) errors.push(file + " is missing from the inventory");
	}
	for (const row of rows) {
		const source = files.get(row.workflow);
		if (source === undefined) {
			if (row.blocker !== "-" || !/^\d+(,\d+)*$/.test(row.PR) || !removals[row.removal]?.(row, readme))
				errors.push(row.workflow + " needs reviewed removal evidence");
			continue;
		}
		if (row.removal !== "retained") errors.push(row.workflow + " is still present");
		for (const [key, value] of Object.entries(describe(source))) {
			if (row[key as keyof Row] !== value) errors.push(row.workflow + " changed " + key);
		}
	}
	return errors;
}

if (import.meta.main) {
	const rows = parse(readFileSync(join(import.meta.dir, "inventory.tsv"), "utf8"));
	const names = existsSync(workflowDir) ? readdirSync(workflowDir) : [];
	const files = new Map(names.map(name => [name, readFileSync(join(workflowDir, name), "utf8")]));
	const errors = audit(rows, files, readFileSync(join(import.meta.dir, "README.md"), "utf8"));
	console.log(`${rows.length} inventoried, ${files.size} files remaining, ${errors.length} discrepancies`);
	for (const error of errors) console.error(error);
	if (errors.length) process.exitCode = 1;
}
