// Until the cluster runs what program.tsx compiles to, Flux applies ../gitops, so both have to say
// the same. Fails when they don't:
//
//   bun compare.ts <directory that `aps compile` wrote>
import { deepStrictEqual } from "node:assert";
import { join } from "node:path";

type Resource = {
	kind: string;
	metadata: { name: string; namespace?: string; labels?: object };
	[field: string]: any;
};

const gitops = join(import.meta.dir, "../gitops");
const rendered = await Bun.$`kubectl kustomize ${gitops}`.text();
const compiled = await Bun.file(join(Bun.argv[2] ?? "", "ir.json")).json();
const release = await import("./.aps/release.ts");

// Kustomize restarts pods by putting a hash in each config map's name. Apsides keeps the name, and
// restarts them with rolloutOn, or with an annotation on the engine's pods.
const unhashed = (value: unknown, names: string[]): any =>
	JSON.parse(
		names.reduce(
			(text, name) => text.replaceAll(JSON.stringify(name), JSON.stringify(name.replace(/-[a-z0-9]{10}$/, ""))),
			JSON.stringify(value),
		),
	);

const flux = (Bun.YAML.parse(rendered) as Resource[]).filter(
	// It has to exist before the controller does.
	(resource) => resource.kind !== "Namespace",
);
const hashed = flux.filter(({ kind }) => kind === "ConfigMap").map(({ metadata }) => metadata.name);
const byName = (resources: Resource[]) =>
	Object.fromEntries(resources.map((resource) => [`${resource.kind}/${resource.metadata.name}`, resource]).sort());

const expected = unhashed(flux, hashed);
for (const { kind, metadata, spec } of expected) {
	if (kind !== "Deployment" || metadata.name !== "tartan") continue;
	// What the release workflow does to deployment.yaml.
	for (const container of [...spec.template.spec.initContainers, ...spec.template.spec.containers]) {
		container.image = release.image;
		for (const variable of container.env ?? []) {
			if (variable.name === "TARTAN_REVISION") variable.value = release.revision;
		}
	}
}

const actual = compiled.resources.map(({ desired }: { desired: Resource }) => desired);
for (const { kind, spec } of actual) {
	if (kind === "StatefulSet") delete spec.template.metadata.annotations;
}

deepStrictEqual(byName(actual), byName(expected));
console.log(`${actual.length} resources, the same in both`);
