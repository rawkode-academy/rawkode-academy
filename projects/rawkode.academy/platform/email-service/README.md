# email-service

A platform service for the Rawkode Academy.

## Components

This service includes: http

## Development

```bash
# Install dependencies
bun install

# Run development server (read-model)
bun x cf dev -m read-model

# Generate database migrations
bunx drizzle-kit generate

# Apply migrations
bun x wrangler d1 migrations apply DB --local --config ./data-model/wrangler.jsonc
```

## Deployment

```bash
bun x cf deploy -m read-model
```