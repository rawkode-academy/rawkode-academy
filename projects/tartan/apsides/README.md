# Tartan on Apsides

[program.tsx](program.tsx) declares everything Tartan runs on Rawkode Cloud. [Apsides](https://github.com/rawkode/apsides) compiles it into a controller that applies these objects and keeps them that way, and into `rbac.json`, the only access that controller gets.

**The cluster doesn't run this yet.** Flux still applies [../gitops](../gitops). Until that changes, edit both: CI compiles the program and fails when the two differ.

| File | Holds |
|---|---|
| `config.ts` | What differs between the rehearsal and the live forge: names, addresses, settings, secrets |
| `forge.tsx`, `engine.tsx`, `collector.tsx` | The three workloads, each with its services and network policy |
| `prepare.sh` | Writes the modules Git doesn't hold, from the pinned CRDs and the files in `../gitops` |
| `compare.ts` | Compares the compiled program with `../gitops` |

## Compile it

Install [Apsides 0.1.0-pre1](https://github.com/rawkode/apsides/releases/tag/0.1.0-pre1) with what it needs, `jq`, `kubectl` and Bun. Then, in this directory:

```sh
./prepare.sh
aps compile --source program.tsx --output out
bun compare.ts out
```

`aps compile` needs a directory that doesn't exist yet. Set `TARTAN_REVISION` for `prepare.sh` to pin the image to a commit.

## What works differently from Flux

- **Restarts.** Kustomize puts a hash in each config map's name. Here the names stay, and `rolloutOn` restarts the forge and the collector when their configuration changes. Apsides has no `rolloutOn` for stateful sets, so the engine's pods carry a fingerprint of theirs.
- **The namespace** has to exist before the controller does, so the cluster's own setup declares it.
