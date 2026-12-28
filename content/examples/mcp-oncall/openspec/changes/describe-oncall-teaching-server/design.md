## Context

Source snapshot for `content/examples/mcp-oncall` at `cf7fec96fddcd92c5b5d90cafdc97c8854d676fc`. The evidence below describes the checkout, without a production check.

## Decisions

### Run one process per exercise

Deno loads the pinned MCP server and Zod packages. Standard I/O is the default and status messages go to standard error. The HTTP alternative needs loopback network permission, binds 127.0.0.1 port 3001, checks Host and Origin and dispatches /mcp. Both use the process incident map, so HTTP callers share changes until restart. Without `--auth` no per-user boundary separates HTTP callers. The incident map is shared even in authenticated mode. Unknown options and `--auth` without HTTP exit 2. Inside the checkout Deno uses `--no-config` to ignore the workspace.

### Treat the demo issuer as a teaching dependency

The HTTP server with `--auth` advertises resource metadata and requires `incidents:read` to reach MCP. Write tools ask for `incidents:write`. The example issuer on port 3002 has a name picker for people, a separate read-only program client, a transient signing key and no refresh tokens. A resource token must match the issuer, audience and required claims. The server distinguishes verification errors from an unavailable key service. Only fictional data belongs in this exercise.

### Give a diagnostic a limited lifetime

A negotiated Tasks extension lets `run_diagnostics` return immediately. The in-memory record contains a task ID, a suggested five-second poll interval and a one-hour lifetime. With elicitation the task can pause for an optional simulated traffic check. The state belongs to the authenticated subject, or the shared anonymous context. Expiry aborts and forgets the task. A restart also clears it.

### Expose incidents as tools and resources

The default list returns open incidents as text and structured summaries. Reads by ID include the timeline. The incident URI template lists open records but can read an existing resolved record. The schedule, service runbooks, PNG graph and incident-update prompt provide other views. Diagnostics simulate checks and send progress when a token is supplied. Opening announces a list change. Acknowledgement and resolution announce an updated resource. Older stdio clients subscribe by URI.

### Use different entry points for different exercises

`handover.ts` asks for a handover form and can ask for a second confirmation if the person already covers another service. The HTTP-only pager exercise links to a separate local form. The simulated log export can report progress and reacts to an abort. `wallboard.ts` provides an in-memory handover skill and reference, a board resource and incident events. Neither persists data across restarts.

### The host mediates board actions

On loopback `/host` the host reads tool metadata and the UI resource, loads a sandboxed iframe and records the messages it exchanges with that frame. It checks app visibility before forwarding tool calls. `take_item` is marked for the app. That visibility is guidance to the host, not server-side authorization. This page demonstrates the protocol and omits production host isolation and consent policy.

## Operational limits and recovery

A missing incident is a tool error on get and a resource-not-found error on resource read. Confirmation uses the client's elicitation capability. Without it the tested SDK returned protocol error -32021. Restart resets all acknowledgements and synthetic incidents. Use read-only mode to omit incident writes and keep the example on loopback. The separate servers that use port 3001 are alternatives. Stop one before starting the next.

Shift pagination rejects unknown cursors. In contrast a wallboard cursor from another process starts at zero with a truncation flag. Polls default to 50 matches and suggest waiting five seconds. Streaming can emit heartbeats. HTTP event requests check the event name header. The examples keep log output separate from standard I/O protocol replies.

## Evidence

- [`server.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/examples/mcp-oncall/server.ts)
- [`auth.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/examples/mcp-oncall/auth.ts)
- [`/content/articles/4-authorization/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/4-authorization/index.mdx)
- [`/content/articles/10-tasks/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/10-tasks/index.mdx)
- [`/content/articles/14-login-without-a-person/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/14-login-without-a-person/index.mdx)
- [`/content/articles/1-tools/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/1-tools/index.mdx)
- [`/content/articles/2-resources/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/2-resources/index.mdx)
- [`/content/series/understanding-mcp.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/series/understanding-mcp.md)
- [`handover.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/examples/mcp-oncall/handover.ts)
- [`wallboard.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/examples/mcp-oncall/wallboard.ts)
- [`/content/articles/5-questions-and-forms/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/5-questions-and-forms/index.mdx)
- [`/content/articles/6-lists-and-labels/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/6-lists-and-labels/index.mdx)
- [`/content/articles/7-progress-and-cancellation/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/7-progress-and-cancellation/index.mdx)
- [`/content/articles/11-skills/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/11-skills/index.mdx)
- [`/content/articles/12-mcp-apps/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/12-mcp-apps/index.mdx)
- [`/content/articles/13-events/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/13-events/index.mdx)
