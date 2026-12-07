// Post-deploy check for the production PDS: /health answers, and the did:web
// document publishes the ATProto Spaces KEM key as a Multikey.
// Run with: bun scripts/verify.ts

const origin = "https://rawkode.dev";
const did = "did:web:rawkode.dev";
const kemId = `${did}#atproto_kem`;
const attempts = 10;
const delayMs = 6_000;
const requestTimeoutMs = 10_000;

type VerificationMethod = { readonly id: string; readonly type: string };

const isVerificationMethod = (value: unknown): value is VerificationMethod =>
	typeof value === "object" && value !== null &&
	typeof (value as Record<string, unknown>).id === "string" &&
	typeof (value as Record<string, unknown>).type === "string";

// did:web methods may use relative ids ("#atproto_kem").
const methodId = (id: string) => (id.startsWith("#") ? `${did}${id}` : id);

async function checkHealth(): Promise<string | undefined> {
	const response = await fetch(`${origin}/health`, {
		signal: AbortSignal.timeout(requestTimeoutMs),
	});
	await response.body?.cancel();
	return response.ok ? undefined : `/health returned ${response.status}`;
}

async function checkKem(): Promise<string | undefined> {
	const response = await fetch(`${origin}/.well-known/did.json`, {
		signal: AbortSignal.timeout(requestTimeoutMs),
	});
	if (!response.ok) {
		await response.body?.cancel();
		return `/.well-known/did.json returned ${response.status}`;
	}
	const document: unknown = await response.json();
	const methods = (document as { verificationMethod?: unknown })
		.verificationMethod;
	const kem = Array.isArray(methods)
		? methods.filter(isVerificationMethod).find((method) =>
			methodId(method.id) === kemId
		)
		: undefined;
	if (!kem) return `/.well-known/did.json has no ${kemId}`;
	if (kem.type !== "Multikey") {
		return `${kemId} is ${kem.type}, expected Multikey`;
	}
	return undefined;
}

// A fresh deploy can take a few seconds to reach every edge location.
for (let attempt = 1; attempt <= attempts; attempt++) {
	// Network errors are retried like failed checks: the edge may still be
	// rolling out the new version.
	const failure = await checkHealth()
		.then((health) => health ?? checkKem())
		.catch((error: unknown) => `request failed: ${String(error)}`);
	if (!failure) {
		console.log(`✓ ${origin} is healthy and publishes ${kemId} (Multikey)`);
		process.exit(0);
	}
	console.error(`attempt ${attempt}/${attempts}: ${failure}`);
	if (attempt < attempts) {
		await new Promise((resolve) => setTimeout(resolve, delayMs));
	}
}
process.exit(1);
