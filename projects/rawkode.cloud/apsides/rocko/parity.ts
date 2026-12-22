// Compares a compiled ir.json with the manifests Flux still applies from projects/rocko/gitops.
// Usage: bun parity.ts <compile output>/ir.json
import { deepEquals } from "bun";
import { join } from "node:path";

type Manifest = {
	kind: string;
	metadata: { name: string; namespace?: string };
};

// Apsides pins image digests. The release workflow pins tags in the Flux copy.
const withoutImageVersions = (value: unknown) =>
	JSON.parse(
		JSON.stringify(value).replace(
			/(ghcr\.io\/rawkode-academy\/[a-z-]+)(:[\w.-]+|@sha256:[0-9a-f]{64})/g,
			"$1",
		),
	);

const key = ({ kind, metadata }: Manifest) =>
	`${kind} ${metadata.namespace ?? ""}/${metadata.name}`;

const gitops = join(import.meta.dir, "../../../rocko/gitops");
const read = async (file: string) =>
	Bun.YAML.parse(await Bun.file(join(gitops, file)).text());

const { resources } = (await read("kustomization.yaml")) as {
	resources: string[];
};
const flux = new Map<string, Manifest>();
for (const file of resources) {
	for (const manifest of [await read(file)].flat() as Manifest[]) {
		flux.set(key(manifest), manifest);
	}
}

const irPath = process.argv[2];
if (!irPath) throw new Error("usage: bun parity.ts <ir.json>");
const ir = (await Bun.file(irPath).json()) as {
	resources: { desired: Manifest }[];
};

let failed = false;
for (const { desired } of ir.resources) {
	const name = key(desired);
	const same = deepEquals(
		withoutImageVersions(desired),
		withoutImageVersions(flux.get(name) ?? null),
		true,
	);
	console.log(`${same ? "same     " : "DIFFERENT"} ${name}`);
	failed ||= !same;
	flux.delete(name);
}
for (const name of flux.keys()) console.log(`Flux only ${name}`);
process.exit(failed ? 1 : 0);
