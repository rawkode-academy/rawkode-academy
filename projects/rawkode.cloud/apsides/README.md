# Apsides programs

[rocko/](rocko) declares Rocko's ExternalSecret, ModelConfig, two Agents and Deployment as an [Apsides](https://github.com/rawkode/apsides) program. Flux still applies the same objects from [projects/rocko/gitops](../../rocko/gitops). **Nothing deploys the program yet**, so change both copies together until the handover.

## Check a change

Put `aps` (built from Apsides 9b77bba) and Deno 2.9.5 on your `PATH`, then:

```sh
cd rocko
./prepare.sh
aps lock --source program.tsx --modules images.ts,.aps/crds/agent.ts,.aps/crds/external-secret.ts,.aps/crds/model-config.ts
aps compile --source program.tsx --output /tmp/rocko-compiled # Must not exist yet
bun parity.ts /tmp/rocko-compiled/ir.json
```

`parity.ts` fails if an object differs from the Flux copy. It ignores image versions, because Apsides pins digests in [images.ts](rocko/images.ts) and the release workflow pins tags.

## Hand Rocko over from Flux

Only one of them may own an object, and Flux deletes what leaves its bundle when pruning is on. In order:

1. Set up Apsides on the cluster: a signed release, its trust policy, permission ceiling, deployer identity and persistent inventory.
2. Update `images.ts` to the running images.
3. Annotate the five objects in `projects/rocko/gitops` with `kustomize.toolkit.fluxcd.io/prune: disabled`, publish, and wait for Flux to apply them.
4. Remove them from the Flux bundle, publish, and confirm that they still exist.
5. Approve their adoption and run `aps deploy`.

The namespaces, ServiceAccount, Role and RoleBinding stay with Flux.

## What stays on Flux and Helm

Apsides manages ConfigMaps, ClusterIP Services, a restricted Deployment and namespaced custom resources, all in one namespace. Checked against 9b77bba:

| What | Why it can't move yet |
|---|---|
| Academy roles | ClusterRole and ClusterRoleBinding are cluster-scoped |
| External Secrets chart | CRDs, cluster roles, webhooks, a Secret, ServiceAccounts, and Deployment fields Apsides rejects |
| Cilium chart | DaemonSets, cluster roles and Jobs, and it must run before any controller can |
| Tartan | Its Deployment needs a persistent volume, an init container and the `Recreate` strategy, and Apsides can't manage the PersistentVolumeClaim |
