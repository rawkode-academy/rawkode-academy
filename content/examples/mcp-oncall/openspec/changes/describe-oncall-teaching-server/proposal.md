## Why

The MCP series links to four Deno entry points. They share one teaching directory. The on-call server’s diagnostic messages describe the in-memory example. No request is sent to production paging or monitoring systems.

## What Changes

Record the current behaviour of `content/examples/mcp-oncall` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`oncall-teaching-server`](specs/oncall-teaching-server/spec.md) — Demonstrate MCP discovery, tools, resources, prompts, notifications and confirmation using fictional incidents in a local Deno process.
- [`shift-handover-and-board`](specs/shift-handover-and-board/spec.md) — Exercise questions, paged shift history, a small embedded board and replayable incident events with local example data.

## Impact

Documentation only. No runtime or deployment changes.
