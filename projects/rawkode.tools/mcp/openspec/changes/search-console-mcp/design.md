## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. Where do the tools live? | **B**: a Worker with no public route behind `rawkode-tools-mcp` | It repeats what the Video module does with `platform-video-updates` and what `get_stream_key` does with `rawkode-academy-youtube-sync`. Sign-in, consent and the connector already exist. |
| 2. How does the Worker sign in to Google? | A service account with `webmasters.readonly` | No person's login is involved, so nothing breaks when a session or password changes. |
| 3. Who can use the tools? | Operators only, scope `seo:read`, granted when a client asks for no specific scope like the other read-only modules | Query data must not be public, and guests and hosts have no reason to see site-wide queries. |
| 4. Which property? | Configuration, `SEARCH_CONSOLE_SITE`, confirmed by `search_console_sites` before the first query | We don't know yet whether it is `sc-domain:rawkode.academy` or a URL prefix. |

## Where it lives: A or B

| | A. Separate MCP Worker | B. Worker behind the existing MCP server |
|---|---|---|
| Shape | New Worker with its own MCP endpoint | New Worker holds the credential and has no public route. `rawkode-tools-mcp` calls its RPC entrypoint through a service binding and exposes the tools |
| For | Fully independent | Reuses sign-in, consent, role checks and the connector. The Google key is reachable only by one Worker, and that Worker answers only its binding |
| Against | Its own OAuth provider, KV and identity client, which is a second copy of `src/oauth.ts`, and a second connector to add | Changes two Workers, and a bug in the module can be a bug in a Worker that also serves video and handle writes |

The source confirms the issue's reading. `rawkode-tools-mcp` registers modules in `src/tools/index.ts`, each with a scope, an audience and a read-only flag, and its README says a module that needs another Worker takes a service binding to that Worker's RPC entrypoint. `rawkode-academy-youtube-sync` exports `StreamKeys` as a `WorkerEntrypoint` for exactly that. The new Worker does the same with a `SearchConsole` entrypoint.

**B is the suggestion.** A is justified only if the tools should be usable by people or agents who must not hold any other Tools scope. Scopes already do that, so it doesn't pay for a second OAuth server.

## Signing in to Google

The Worker signs a JWT (RS256, Web Crypto) with the service account's key, exchanges it at `https://oauth2.googleapis.com/token` for an access token with scope `https://www.googleapis.com/auth/webmasters.readonly`, and caches the token in memory until about five minutes before it expires. No refresh token, no person.

Fallback, only if the Google Cloud organisation blocks service account keys: a refresh token held as secrets, as `rawkode-academy-youtube-analytics` does. The YouTube token is not reused without checking its scopes, because it was consented for YouTube.

The key is one Worker secret, `SEARCH_CONSOLE_SERVICE_ACCOUNT`, stored in Infisical at `/projects/rawkode-tools/search-console` (the path mirrors the directory) and deployed from CI on main as `rawkode-tools-mcp` does with `--secrets-file`.

## Setup only David can do

1. In a Google Cloud project, enable the Google Search Console API.
2. Create a service account and a JSON key. It needs no Google Cloud roles.
3. In Search Console, as an owner of the property, open Settings > Users and permissions and add the service account's email address. Try Restricted first and move to Full if a call is refused.
4. Put the key in Infisical at the path above. Never in an issue, a pull request or the repository.

None of this blocks the spec. Until it is done the Worker deploys and answers every call with `not_configured`.

## Numbers

- The API returns top rows and doesn't promise all of them, so a sum over queries can be lower than a page's total. Page totals come from a request without the `query` dimension. The tool description says so.
- A request returns at most 25,000 rows, and 1,000 by default. The tool takes `startRow` and reports `hasMore` when the rows returned equal the limit.
- Dates are Pacific Time. `dataState` defaults to `final`, so partial recent days don't look like a drop. `all` can be asked for.
- Position is an average and lower is better. The tool never averages it across rows. If asked to group, it returns impressions with it so callers can weight.
- Quotas are 1,200 queries a minute per site, far above what we need, so there is no cache.

## Tool shapes

`search_console_sites` takes nothing and returns `[{ siteUrl, permissionLevel }]`.

`search_console_query` takes `startDate`, `endDate` (YYYY-MM-DD), `dimensions` (`date`, `page`, `query`, `country`, `device`, at most four), `filters` (dimension, operator `equals`, `contains`, `notEquals`, `notContains`, `includingRegex`, `excludingRegex`, expression), `searchType` (`web` default, `image`, `video`, `news`, `discover`, `googleNews`), `dataState`, `rowLimit` (default 1000, at most 25,000), `startRow`, and optionally `site`. It returns `rows: [{ keys, clicks, impressions, ctr, position }]`, `hasMore`, `site` and the dates actually used.

Neither tool can write. Both are annotated read-only.
