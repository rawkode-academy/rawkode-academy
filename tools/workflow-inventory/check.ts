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

const attemptColumns = "evidence\ttarget\ttrigger\tref\tattempt\tstate\texit\tcompletedUTC";
// The Tartan ledger uses lower-case ULIDs for both runs and attempts.
const ulid = "[0-7][0-9a-hjkmnp-tv-z]{25}";
const attemptPattern = new RegExp("^att_" + ulid + "$");
const setupTasks = new Set(["workspace", "siteWorkspace", "bundleWorkspace"]);
type Attempt = { target: string; trigger: string; ref: string; tasks: Set<string> };

// The same attempt can cover multiple former workflows, but one run only
// belongs to one project, pipeline and revision. Keep the evidence outside
// the inventory so the row can be checked against each recorded attempt.
function parseAttempts(tsv: string, scope: "native" | "moved") {
	const [header, ...lines] = tsv.trimEnd().split("\n");
	const local = scope === "native";
	const columns = local ? attemptColumns + "\trunner\tcuenv\ttasks" : attemptColumns;
	if (header !== columns) throw new Error("Unexpected " + scope + " attempt columns");
	const repository = local ? "" : "[a-z0-9-]+/[a-z0-9-]+:";
	const evidencePattern = new RegExp("^" + repository + "run_" + ulid + "@[a-f0-9]{40}$");
	const attempts = new Set<string>();
	const runs = new Set<string>();
	const records = new Map<string, Attempt>();
	for (const line of lines) {
		const fields = line.split("\t");
		const [evidence, target, trigger, ref, attempt, state, exit, completed, runner, cuenv, selected] = fields;
		const id = evidence.split("@")[0];
		const tasks = selected?.split(",") ?? [];
		if (fields.length !== (local ? 11 : 8) || !evidencePattern.test(evidence)
			|| !/^[a-z0-9-]+\/[a-zA-Z0-9_-]+$/.test(target) || !/^(push|manual|schedule)$/.test(trigger)
			|| !/^refs\/[^\s]+$/.test(ref) || !attemptPattern.test(attempt)
			|| state !== "passed" || exit !== "0" || !Number.isFinite(Date.parse(completed))
			|| new Date(completed).toISOString() !== completed
			|| runs.has(id) || attempts.has(attempt))
			throw new Error("Invalid or duplicate " + scope + " attempt");
		if (local && (!/^[a-z0-9._/-]+(:[a-zA-Z0-9._-]+|@sha256:[0-9a-f]{64})$/.test(runner)
			|| !/^\d+\.\d+\.\d+$/.test(cuenv) || !tasks.length || new Set(tasks).size !== tasks.length
			|| tasks.some(name => setupTasks.has(name) || !/^[a-zA-Z0-9_-]+$/.test(name))))
			throw new Error("Invalid native attempt metadata");
		runs.add(id);
		attempts.add(attempt);
		records.set(evidence, { target, trigger, ref, tasks: new Set(tasks) });
	}
	return records;
}

export const parseMoved = (tsv: string) => parseAttempts(tsv, "moved");
export const parseNative = (tsv: string) => parseAttempts(tsv, "native");
const attempts = parseMoved(readFileSync(join(import.meta.dir, "moved.tsv"), "utf8"));
const native = parseNative(readFileSync(join(import.meta.dir, "native.tsv"), "utf8"));

function moved(row: Row) {
	const targets = new Set(row.target.split(","));
	const records = row.evidence.split(",");
	const covered = new Set(records.map(entry => attempts.get(entry)?.target));
	return new Set(records).size === records.length && targets.size === covered.size
		&& [...targets].every(target => target.startsWith(row.project + "/") && covered.has(target));
}

// Enforce git-check-ref-format(1) branch-ref hygiene and exclude main and main/*.
export function isNonMainBranchRef(ref: string): boolean {
	if (!ref.startsWith("refs/heads/")) return false;
	const branch = ref.slice("refs/heads/".length);
	if (!branch || branch === "main" || branch.startsWith("main/") || branch === "@") return false;
	if (branch.startsWith("/") || branch.endsWith("/") || branch.includes("//")
		|| branch.includes("..") || branch.includes("@{")
		|| /[\x00-\x20\x7f~^:?*[\\]/.test(branch)) return false;
	return branch.split("/").every(segment =>
		segment.length > 0 && !segment.startsWith(".") && !segment.endsWith(".") && !segment.endsWith(".lock"));
}

// Check the event classes represented by the inventory. Inspect inputs, path
// filters, real pull lifecycle, schedule and permission boundaries separately.
export function matchesTriggers(events: string, runs: Pick<Attempt, "trigger" | "ref">[]) {
	const pushes = runs.filter(run => run.trigger === "push").map(run => run.ref);
	// Tartan starts schedules and manual runs at the default branch head.
	const onMain = (trigger: string) => runs.some(run => run.trigger === trigger && run.ref === "refs/heads/main");
	return events.split(",").every(event => {
		if (/^workflow_dispatch(\(.+\))?$/.test(event)) return onMain("manual");
		if (event.startsWith("cron ")) return onMain("schedule");
		if (/^pull_request(\(.+\))?$/.test(event)) {
			const branch = pushes.some(isNonMainBranchRef);
			const proposal = pushes.some(ref => /^refs\/pulls\/[1-9]\d*\/checks$/.test(ref));
			return branch || proposal;
		}
		if (/^push\(main(\|\d+ path filters)?\)$/.test(event)) return pushes.includes("refs/heads/main");
		if (event === "push(dern-v*)") return pushes.some(ref => /^refs\/tags\/dern-v[^/]+$/.test(ref));
		return false;
	});
}

function recorded(row: Row) {
	const evidence = row.evidence.split(",");
	if (new Set(evidence).size !== evidence.length) return false;
	const runs: Attempt[] = [];
	for (const key of evidence) {
		const run = native.get(key);
		if (!run) return false;
		runs.push(run);
	}
	const used = new Set<Attempt>();
	const targets = row.target.split(",");
	if (new Set(targets).size !== targets.length) return false;
	for (const target of targets) {
		// One selected task can be a filtered subset of a larger pipeline.
		// Even a single-task run must name the work this row claims.
		const match = /^([^ ]+) \(([a-zA-Z0-9_-]+)\)$/.exec(target);
		if (!match) return false;
		const [, pipeline, task] = match;
		const relevant = runs.filter(run => run.target === pipeline && run.tasks.has(task));
		// A selected task may not borrow a missing event from a different task.
		if (!relevant.length || (row.removal === "removed" && !matchesTriggers(row.trigger, relevant))) return false;
		for (const run of relevant) used.add(run);
	}
	return used.size === runs.length;
}

// How a workflow may leave. Each needs its pull request, and a reader still
// has to open the runs and the note: this only checks that they are recorded.
const removals: Record<string, (row: Row, readme: string) => boolean> = {
	// Replaced here: native runs of this repository.
	removed: recorded,
	// Its project left: runs in the repository that has it now.
	moved,
	// Nothing replaces it, and the owner said so in a note in the README.
	"loss-accepted": (row, readme) => row.target === "-" && /^loss-[a-z0-9-]+$/.test(row.evidence)
		&& readme.includes("\n- `" + row.evidence + "` covers " + row.workflow + "."),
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
			if (row.blocker !== "-" || !/^[1-9]\d*(,[1-9]\d*)*$/.test(row.PR)
				|| !Object.hasOwn(removals, row.removal) || !removals[row.removal](row, readme))
				errors.push(row.workflow + " needs reviewed removal evidence");
			continue;
		}
		if (row.removal !== "retained") errors.push(row.workflow + " is still present");
		else if (row.evidence.startsWith("run_") && !recorded(row))
			errors.push(row.workflow + " cites a different or incomplete native check");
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
