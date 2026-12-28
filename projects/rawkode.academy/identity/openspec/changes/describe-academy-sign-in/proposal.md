## Why

Different client applications rely on different identity facts. A session may still exist when a GitHub login cannot be confirmed or a native authorization request is invalid.

## What Changes

Record the current behaviour of `rawkode-academy-identity` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`academy-sign-in`](specs/academy-sign-in/spec.md) — Provide GitHub-backed sessions, OpenID Connect client sign-in and a separate mobile session endpoint.
- [`academy-access-grants`](specs/academy-access-grants/spec.md) — Manage application-specific access and organisation membership and expose the resulting claims to consumers.

## Impact

Documentation only. No runtime or deployment changes.
