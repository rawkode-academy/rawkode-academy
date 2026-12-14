// Test-only TLS ingress in front of the disposable gateway.
import { execFileSync } from "node:child_process";

import { readFileSync } from "node:fs";
import { request } from "node:http";
import { createServer } from "node:https";
import { join } from "node:path";

import { setDefaultCACertificates } from "node:tls";
import { once } from "node:events";
import { repository } from "./harness.js";

export async function ingress(root) {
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
			"subjectAltName=DNS:localhost",
			"-keyout",
			key,
			"-out",
			cert,
		],
		{ stdio: "ignore" },
	);
	setDefaultCACertificates([readFileSync(cert, "utf8")]);
	let upstream;
	const server = createServer(
		{ key: readFileSync(key), cert: readFileSync(cert) },
		(req, res) => {
			const headers = { ...req.headers, host: new URL(upstream).host };
			const outgoing = request(
				upstream + req.url,
				{ method: req.method, headers },
				async (response) => {
					res.writeHead(response.statusCode, response.headers);
					response.pipe(res);
				},
			);
			outgoing.on("error", () => res.writeHead(502).end());
			req.pipe(outgoing);
		},
	);
	server.listen(443, "127.0.0.1");
	await once(server, "listening");
	const origin = "https://localhost";
	return {
		origin,
		forward(target) {
			upstream = target;
		},
		close() {
			server.close();
			server.closeAllConnections();
		},
		env: {
			TARTAN_ORIGIN: origin,
			TARTAN_REPO: repository,
			NODE_EXTRA_CA_CERTS: cert,
			GIT_SSL_CAINFO: cert,
		},
	};
}
