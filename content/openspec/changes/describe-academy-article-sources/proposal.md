## Why

The content tree is an input to the Academy site with its own authoring contract. The current tree contains 51 MDX articles, four WebP assets, one PNG and one series document. Fifteen articles belong to Understanding MCP. Its Deno examples are separate from the website build. Platform-managed news, courses and videos have different sources of truth.

## What Changes

Record the current behaviour of `content` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`academy-article-sources`](specs/academy-article-sources/spec.md) — Turn reviewed repository articles and series into the website's static content collections.

## Impact

Documentation only. No runtime or deployment changes.
