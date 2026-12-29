import { readdirSync, readFileSync } from "node:fs";

// A composed schema can still route requests to the wrong Worker. Check the
// public service declarations against the gateway's actual transport map.
export function verifyBindings(
	schemas: string[],
	transport: Record<string, string>,
	services: { binding: string; service: string }[],
) {
	const names = Object.keys(transport).sort();
	const workers = services.filter(({ service }) =>
		service.endsWith("-read-model"),
	);
	if (
		names.length === 0 ||
		names.length !== workers.length ||
		JSON.stringify(names.map((name) => `${name}.graphql`).sort()) !==
			JSON.stringify([...schemas].sort())
	) {
		throw new Error("Collected schemas and gateway subgraphs differ");
	}
	for (const name of names) {
		const matches = services.filter(
			({ binding }) => binding === transport[name],
		);
		if (
			matches.length !== 1 ||
			matches[0].service !== `platform-${name}-read-model`
		) {
			throw new Error(`Unexpected Worker binding for ${name}`);
		}
	}
	return names.length;
}

if (import.meta.main) {
	const { SUBGRAPH_BINDING_MAP } = await import(
		"../../projects/rawkode.academy/api/src/transport/service-binding"
	);
	const { services } = Bun.JSONC.parse(readFileSync("wrangler.jsonc", "utf8"));
	const count = verifyBindings(
		readdirSync("schemas"),
		SUBGRAPH_BINDING_MAP,
		services,
	);
	console.log(`Verified ${count} subgraph bindings`);
}
