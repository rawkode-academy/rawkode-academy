import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, relative, sep } from "node:path";

export const CODEGEN_INSTALL_SCRUBBED_ENV_KEYS = [
	"CLOUDFLARE_API_TOKEN",
	"IP_HASH_SALT",
	"CF_OTLP_TOKENS",
	"BASIN_CATALOG_TOKEN",
	"TARTAN_ID_TOKEN_SECRET",
	"TARTAN_ID_TOKEN_URL",
] as const;

export const WRANGLER_SCRUBBED_ENV_KEYS = [
	"IP_HASH_SALT",
	"CF_OTLP_TOKENS",
	"BASIN_CATALOG_TOKEN",
	"TARTAN_ID_TOKEN_SECRET",
	"TARTAN_ID_TOKEN_URL",
] as const;

interface CommandOptions {
	cwd: string;
	env: Record<string, string | undefined>;
	captureStdout?: boolean;
	suppressStdout?: boolean;
}

interface CommandResult {
	status: number;
	stdout: string;
}

export type CommandRunner = (
	command: string,
	args: readonly string[],
	options: CommandOptions,
) => CommandResult;

interface WorkerSecrets {
	IP_HASH_SALT: string;
	CF_OTLP_TOKENS: string;
}

interface DeployOptions {
	env?: Readonly<Record<string, string | undefined>>;
	projectDir?: string;
	wranglerArgs?: readonly string[];
	tmpBaseDir?: string;
	runCommand?: CommandRunner;
}

const IP_HASH_SALT_ERROR = "IP_HASH_SALT must be set to a non-empty string";
const CF_OTLP_TOKENS_ERROR =
	"CF_OTLP_TOKENS must be valid JSON encoding a non-empty array of 1 to 2 non-empty strings";

export function scrubEnv(
	env: Readonly<Record<string, string | undefined>>,
	keys: readonly string[],
): Record<string, string | undefined> {
	const copy: Record<string, string | undefined> = { ...env };
	for (const key of keys) {
		delete copy[key];
	}
	return copy;
}

export function validateWorkerSecrets(
	env: Readonly<Record<string, string | undefined>>,
): WorkerSecrets {
	const rawSalt = env.IP_HASH_SALT;
	if (typeof rawSalt !== "string") {
		throw new Error(IP_HASH_SALT_ERROR);
	}
	const ipHashSalt = rawSalt.trim();
	if (ipHashSalt.length === 0) {
		throw new Error(IP_HASH_SALT_ERROR);
	}

	const rawTokens = env.CF_OTLP_TOKENS;
	if (typeof rawTokens !== "string" || rawTokens.trim().length === 0) {
		throw new Error(CF_OTLP_TOKENS_ERROR);
	}

	let parsed: unknown;
	try {
		parsed = JSON.parse(rawTokens);
	} catch {
		// Discard SyntaxError because parsers may include secret input fragments.
		throw new Error(CF_OTLP_TOKENS_ERROR);
	}

	if (
		!Array.isArray(parsed) ||
		parsed.length < 1 ||
		parsed.length > 2 ||
		!parsed.every(
			(token): token is string =>
				typeof token === "string" && token.trim().length > 0,
		)
	) {
		throw new Error(CF_OTLP_TOKENS_ERROR);
	}

	return {
		IP_HASH_SALT: ipHashSalt,
		CF_OTLP_TOKENS: JSON.stringify(parsed),
	};
}

function defaultRunCommand(
	command: string,
	args: readonly string[],
	options: CommandOptions,
): CommandResult {
	const stdio: ("inherit" | "pipe" | "ignore")[] | "inherit" = options.captureStdout
		? ["inherit", "pipe", "inherit"]
		: options.suppressStdout
			? ["inherit", "ignore", "inherit"]
			: "inherit";
	const result = spawnSync(command, args, {
		cwd: options.cwd,
		env: options.env as NodeJS.ProcessEnv,
		encoding: "utf8",
		stdio,
	});
	if (result.error) {
		const code =
			"code" in result.error && typeof result.error.code === "string"
				? result.error.code
				: "unknown";
		console.error(`Failed to execute ${command}: ${code}`);
		return { status: 1, stdout: "" };
	}
	return {
		status: result.status ?? 1,
		stdout: typeof result.stdout === "string" ? result.stdout : "",
	};
}

export function deployTelemetryCollector(options: DeployOptions = {}): number {
	const env = options.env ?? process.env;
	const projectDir = options.projectDir ?? process.cwd();
	const wranglerArgs = options.wranglerArgs ?? [];
	const tmpBaseDir = options.tmpBaseDir ?? tmpdir();
	const runCommand = options.runCommand ?? defaultRunCommand;

	for (const arg of wranglerArgs) {
		if (arg === "--secrets-file" || arg.startsWith("--secrets-file=")) {
			throw new Error("Do not pass --secrets-file; it is managed automatically");
		}
	}

	const secrets = validateWorkerSecrets(env);
	const codegenInstallEnv = scrubEnv(env, CODEGEN_INSTALL_SCRUBBED_ENV_KEYS);
	const wranglerEnv = scrubEnv(env, WRANGLER_SCRUBBED_ENV_KEYS);

	const gitRoot = runCommand("git", ["rev-parse", "--show-toplevel"], {
		cwd: projectDir,
		env: codegenInstallEnv,
		captureStdout: true,
	});
	const repoRoot = gitRoot.stdout.trim();
	if (gitRoot.status !== 0 || repoRoot.length === 0) {
		return gitRoot.status !== 0 ? gitRoot.status : 1;
	}

	const relProject = relative(repoRoot, projectDir).split(sep).join("/");
	if (
		relProject.length === 0 ||
		relProject === ".." ||
		relProject.startsWith("../") ||
		isAbsolute(relProject)
	) {
		throw new Error("Project directory must live inside the git repository");
	}

	const codegen = runCommand("cuenv", ["sync", "codegen", "-A"], {
		cwd: repoRoot,
		env: codegenInstallEnv,
		suppressStdout: true,
	});
	if (codegen.status !== 0) {
		return codegen.status;
	}

	const installArgs = [
		"install",
		"--frozen-lockfile",
		"--ignore-scripts",
		"--filter",
		`./${relProject}`,
	];
	const alsoInstall = codegenInstallEnv.ALSO_INSTALL?.trim();
	if (alsoInstall) {
		installArgs.push("--filter", `./${alsoInstall}`);
	}
	const install = runCommand("bun", installArgs, {
		cwd: repoRoot,
		env: codegenInstallEnv,
	});
	if (install.status !== 0) {
		return install.status;
	}

	const tempDir = mkdtempSync(join(tmpBaseDir, "telemetry-collector-secrets-"));
	try {
		chmodSync(tempDir, 0o700);
		const secretsPath = join(tempDir, "secrets.json");
		writeFileSync(secretsPath, JSON.stringify(secrets), {
			mode: 0o600,
			flag: "wx",
		});
		chmodSync(secretsPath, 0o600);
		const deploy = runCommand(
			"bun",
			["x", "wrangler", "deploy", ...wranglerArgs, "--secrets-file", secretsPath],
			{
				cwd: projectDir,
				env: wranglerEnv,
			},
		);
		return deploy.status;
	} finally {
		rmSync(tempDir, { recursive: true, force: true });
	}
}

if (import.meta.main) {
	try {
		const exitCode = deployTelemetryCollector({
			wranglerArgs: process.argv.slice(2),
		});
		if (exitCode !== 0) process.exit(exitCode);
	} catch (error) {
		console.error(
			error instanceof Error ? error.message : "Deployment script failed",
		);
		process.exit(1);
	}
}
