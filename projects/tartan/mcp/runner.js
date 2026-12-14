#!/usr/bin/env node
// Install this standalone script outside the checkout. Its only destination
// comes from trusted job configuration. No remote, credential or URL arguments.
import { spawnSync } from "node:child_process";

async function run() {
	const [operation, repo, branch, ...extra] = process.argv.slice(2);
	const { TARTAN_ORIGIN: origin, TARTAN_REPO: restriction } = process.env;
	if (
		!/^https:\/\//.test(origin) ||
		new URL(origin).origin !== origin ||
		!repo ||
		(restriction && restriction !== repo) ||
		repo.length > 1024 ||
		!repo
			.split("/")
			.every((p) => /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/.test(p)) ||
		extra.length ||
		!["clone", "fetch", "push"].includes(operation) ||
		(operation === "push"
			? !branch ||
				branch.length > 255 ||
				!/^[a-zA-Z0-9_][a-zA-Z0-9_.\/-]*$/.test(branch)
			: branch !== undefined)
	)
		throw new Error("invalid configuration");
	// A local rewrite can silently replace an explicit command-line URL.
	// Refuse it before initiating any OAuth flow. Exit 1 means no matches.
	if (
		spawnSync(
			"git",
			["config", "--get-regexp", "^url\\..*\\.(insteadof|pushinsteadof)$"],
			{ stdio: "ignore" },
		).status !== 1
	)
		throw new Error();
	const url = origin + "/" + repo + ".git";
	async function oauth(endpoint, fields) {
		const response = await fetch(origin + "/-/oauth/" + endpoint, {
			method: "POST",
			redirect: "error",
			signal: AbortSignal.timeout(10000),
			body: new URLSearchParams({
				client_id: "tartan-git",
				resource: url,
				...fields,
			}),
		});
		const value = await response.json();
		if (!response.ok && value.error !== "authorization_pending")
			throw new Error();
		return value;
	}
	if (
		operation === "push" &&
		spawnSync("git", ["check-ref-format", "refs/heads/" + branch]).status !== 0
	)
		throw new Error();
	const push = operation === "push";
	const { device_code, user_code } = await oauth("device", {
		scope: push ? "repo:read repo:write" : "repo:read",
	});
	if (
		!/^[a-zA-Z0-9_-]{43}$/.test(device_code) ||
		!/^[a-zA-Z0-9_-]{16}$/.test(user_code)
	)
		throw new Error();
	console.log(
		JSON.stringify({
			repository: repo,
			access: push ? "push" : "read",
			user_code,
		}),
	);
	let key;
	const deadline = Date.now() + 180000;
	while (Date.now() < deadline) {
		await new Promise((resolve) => setTimeout(resolve, 2000));
		const result = await oauth("token", {
			grant_type: "urn:ietf:params:oauth:grant-type:device_code",
			device_code,
		});
		if (result.error === "authorization_pending") continue;
		key = result.access_token;
		break;
	}
	if (!/^tartan_oauth_git_[a-zA-Z0-9_-]{43}$/.test(key)) throw new Error();
	const header = "http." + url + ".extraHeader";
	const args =
		operation === "push"
			? ["push", "--", url, "HEAD:refs/heads/" + branch]
			: [operation, "--", url];
	// Keep OAuth credentials out of argv, config files and the remote.
	const env = {
		...process.env,
		GIT_TERMINAL_PROMPT: "0",
		TARTAN_AUTH_HEADER: "Authorization: Bearer " + key,
	};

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
			"core.hooksPath=/dev/null",
			"--config-env=" + header + "=TARTAN_AUTH_HEADER",
			...args,
		],
		{ env, stdio: "inherit" },
	);
	return result.status ?? 1;
}

try {
	process.exitCode = await run();
} catch {
	console.error(
		"Check trusted Tartan settings and usage: tartan-runner <clone|fetch|push> <repository> [branch]",
	);
	process.exitCode = 2;
}
