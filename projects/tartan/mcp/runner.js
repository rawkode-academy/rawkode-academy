#!/usr/bin/env node
// Install this standalone script outside the checkout. Its only destination
// comes from trusted job configuration. No remote, credential or URL arguments.
import { spawnSync } from "node:child_process";

function run() {
	const [grant, operation, branch, ...extra] = process.argv.slice(2);
	const {
		TARTAN_ORIGIN: origin,
		TARTAN_REPO: repo,
		TARTAN_RUNNER_KEY: key,
	} = process.env;
	if (
		!/^https:\/\//.test(origin) ||
		new URL(origin).origin !== origin ||
		!repo ||
		repo.length > 1024 ||
		!repo
			.split("/")
			.every((p) => /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/.test(p)) ||
		!key ||
		/[\s\x00-\x1f\x7f]/.test(key) ||
		!/^[a-f0-9]{64}$/.test(grant) ||
		extra.length ||
		!["clone", "fetch", "push"].includes(operation) ||
		(operation === "push"
			? !branch ||
				branch.length > 255 ||
				!/^[a-zA-Z0-9_][a-zA-Z0-9_.\/-]*$/.test(branch)
			: branch !== undefined)
	)
		throw new Error("invalid configuration");
	const url = origin + "/" + repo + ".git";
	const header = "http." + url + ".extraHeader";
	const args =
		operation === "push"
			? ["push", "--", url, "HEAD:refs/heads/" + branch]
			: [operation, "--", url];
	// A Cloud network secret is a placeholder until the outbound HTTPS proxy.
	// Keep even the placeholder out of argv, Git config files and the remote.
	const env = {
		...process.env,
		GIT_TERMINAL_PROMPT: "0",
		TARTAN_AUTH_HEADER: "Authorization: Bearer " + key,
	};
	delete env.TARTAN_RUNNER_KEY;
	delete env.GIT_SSL_NO_VERIFY;
	env.GIT_ALLOW_PROTOCOL = "https";
	for (const name of Object.keys(env)) {
		if (name.startsWith("GIT_TRACE") || name === "GIT_CURL_VERBOSE")
			delete env[name];
	}
	const result = spawnSync(
		"git",
		[
			"-c",
			"credential.helper=",
			"-c",
			"http." + url + ".followRedirects=false",
			"-c",
			"http." + url + ".sslVerify=true",
			"-c",
			header + "=",
			"-c",
			header + "=X-Tartan-Grant: " + grant,
			"--config-env=" + header + "=TARTAN_AUTH_HEADER",
			...args,
		],
		{ env, stdio: "inherit" },
	);
	return result.status ?? 1;
}

try {
	process.exitCode = run();
} catch {
	console.error(
		"Check trusted Tartan settings and usage: tartan-runner <grant_id> clone | fetch | push <branch>",
	);
	process.exitCode = 2;
}
