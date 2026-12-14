// Test-only TLS ingress in front of the disposable Tartan gateway. Emulate
// network-secret substitution. The Git subprocess only receives a placeholder.
import { execFileSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { request } from "node:http";
import { createServer } from "node:https";
import { join } from "node:path";
import { buffer } from "node:stream/consumers";
import { setDefaultCACertificates } from "node:tls";
import { listen, repository } from "./harness.js";

export async function ingress(root, upstream) {
	const key = join(root, "test-key.pem");
	const cert = join(root, "test-ca.pem");
	execFileSync(
		"openssl",
		[
			"req",
			"-x509",
			"-newkey",
			"rsa:2048",
			"-nodes",
			"-days",
			"1",
			"-subj",
			"/CN=127.0.0.1",
			"-addext",
			"subjectAltName=IP:127.0.0.1",
			"-keyout",
			key,
			"-out",
			cert,
		],
		{ stdio: "ignore" },
	);
	setDefaultCACertificates([readFileSync(cert, "utf8")]);
	const runnerKey = "tartan_runner_" + randomBytes(32).toString("hex");
	const fingerprint = createHash("sha256").update(runnerKey).digest("hex");
	const placeholder = "placeholder-" + randomBytes(16).toString("hex");
	const server = createServer(
		{ key: readFileSync(key), cert: readFileSync(cert) },
		(req, res) => {
			const headers = { ...req.headers, host: new URL(upstream).host };
			if (headers.authorization === "Bearer " + placeholder)
				headers.authorization = "Bearer " + runnerKey;
			const outgoing = request(
				upstream + req.url,
				{ method: req.method, headers },
				async (response) => {
					if (
						req.url === "/-/api/tree/" + repository &&
						response.statusCode === 200
					) {
						// The in-process forge advertises its HTTP listener. Represent
						// the external public_url as it would be behind TLS termination.
						const node = JSON.parse(await buffer(response));
						if (node.clone_url === upstream + "/" + repository + ".git")
							node.clone_url = origin + "/" + repository + ".git";
						return res.end(JSON.stringify(node));
					}
					res.writeHead(response.statusCode, response.headers);
					response.pipe(res);
				},
			);
			outgoing.on("error", () => res.writeHead(502).end());
			req.pipe(outgoing);
		},
	);
	const origin = (await listen(server)).replace("http:", "https:");
	return {
		origin,
		fingerprint,
		close: () => server.close(),
		env: {
			TARTAN_ORIGIN: origin,
			TARTAN_REPO: repository,
			TARTAN_RUNNER_KEY: placeholder,
			GIT_SSL_CAINFO: cert,
		},
	};
}
