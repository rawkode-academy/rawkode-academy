## Context

Source snapshot for `projects/rawkode.academy/infrastructure/cosmo` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Keep the local router scoped to its recipe

`just router` checks the container command and YAML file. It can derive missing default YAML from a local ConfigMap file that is absent from this checkout. It accepts a JSON execution config or optionally fetches one under `.runtime` when all three Cosmo variables are present. Existing configs are mounted read-only. The YAML selects debug logs, Zitadel JWKS and Authorization propagation. An optional environment file passes container credentials. No Cuenv project or deployment is defined here.

## Operational limits and recovery

The default image tag is latest, dev mode defaults on and the container listens on all interfaces. The recipe body maps ports with the shell variable `${PORT}` (Justfile lines 97 and 116) and never interpolates the `{{PORT}}` parameter, so the positional port is ignored and a `PORT` that is not exported leaves the variable unset under `set -u`. The default container port is 3002. If an execution file path is given but missing, the container still launches without the execution-config mount, and a note is printed only when neither `ROUTER_TOKEN` nor `COSMO_API_KEY` is set. Neither router startup nor provider connectivity was tested.

## Evidence

- [`Justfile`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/infrastructure/cosmo/Justfile)
- [`router.config.yaml`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/infrastructure/cosmo/router.config.yaml)
- [`/projects/rawkode.academy/api/src/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/src/index.ts)
- [`/projects/rawkode.academy/api/scripts/compose.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/api/scripts/compose.ts)
