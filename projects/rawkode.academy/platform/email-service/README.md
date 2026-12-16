# email-service

The platform's email RPC worker (`platform-email-service-rpc`). It sends mail through Cloudflare Email Service and checks each member's preferences first. Other workers bind to it by name.

## Development

```bash
bun install
bun x cf dev          # run locally
bun x vitest run      # tests
```

## Deployment

CI deploys from `main` with `bun x cf deploy --no-provision` (see `env.cue`). To check the config and build without uploading:

```bash
bun x cf deploy --no-provision --dry-run
```
